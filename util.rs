use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{anyhow, bail, Result};
use futures_util::stream::{self, StreamExt};
use serde::{de::DeserializeOwned, Serialize};
use sha2::Digest;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

// ---------------------------------------------------------------- Hashes

#[derive(Clone, Copy, Debug)]
pub enum HashKind {
    Sha1,
    Sha256,
    Sha512,
}

fn digest_reader<D: Digest>(f: &mut impl Read) -> Result<String> {
    let mut h = D::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn hash_file_sync(path: &Path, kind: HashKind) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    match kind {
        HashKind::Sha1 => digest_reader::<sha1::Sha1>(&mut f),
        HashKind::Sha256 => digest_reader::<sha2::Sha256>(&mut f),
        HashKind::Sha512 => digest_reader::<sha2::Sha512>(&mut f),
    }
}

pub async fn hash_file(path: &Path, kind: HashKind) -> Result<String> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || hash_file_sync(&p, kind)).await?
}

pub async fn file_matches(path: &Path, expected: &str, kind: HashKind) -> bool {
    if !path.is_file() {
        return false;
    }
    match hash_file(path, kind).await {
        Ok(h) => h.eq_ignore_ascii_case(expected),
        Err(_) => false,
    }
}

// ---------------------------------------------------------------- Pfade

/// Wandelt einen relativen Pfad aus dem Manifest in einen sicheren PathBuf um.
/// Verbietet absolute Pfade und "..".
pub fn safe_rel(p: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for c in Path::new(p).components() {
        match c {
            Component::Normal(s) => out.push(s),
            _ => bail!("Ungültiger Pfad: {p}"),
        }
    }
    if out.as_os_str().is_empty() {
        bail!("Leerer Pfad");
    }
    Ok(out)
}

/// Prüft, dass ein Name nur ein Dateiname ist (keine Verzeichnisse).
pub fn safe_name(name: &str) -> Result<&str> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        bail!("Ungültiger Dateiname: {name}");
    }
    Ok(name)
}

pub fn disabled_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".disabled");
    PathBuf::from(s)
}

// ---------------------------------------------------------------- JSON

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Option<T> {
    let s = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&s).ok()
}

pub fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, serde_json::to_vec_pretty(v)?)?;
    Ok(())
}

// ---------------------------------------------------------------- Fortschritt

#[derive(Serialize, Clone)]
struct ProgressPayload {
    label: String,
    current: u64,
    total: u64,
}

pub fn progress(app: &AppHandle, label: &str, current: u64, total: u64) {
    let _ = app.emit(
        "progress",
        ProgressPayload {
            label: label.to_string(),
            current,
            total,
        },
    );
}

// ---------------------------------------------------------------- Downloads

async fn download_once(client: &reqwest::Client, url: &str, tmp: &Path) -> Result<()> {
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let mut f = tokio::fs::File::create(tmp).await?;
    while let Some(chunk) = resp.chunk().await? {
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    Ok(())
}

/// Lädt eine Datei (bis zu 3 Versuche) und prüft optional die Prüfsumme.
pub async fn download(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    check: Option<(HashKind, &str)>,
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = PathBuf::from(format!("{}.part", dest.display()));
    let mut last_err = anyhow!("Download fehlgeschlagen: {url}");

    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(600 * attempt)).await;
        }
        if let Err(e) = download_once(client, url, &tmp).await {
            last_err = anyhow!("Download fehlgeschlagen ({url}): {e}");
            continue;
        }
        if let Some((kind, expected)) = check {
            let got = hash_file(&tmp, kind).await?;
            if !got.eq_ignore_ascii_case(expected) {
                let _ = tokio::fs::remove_file(&tmp).await;
                last_err = anyhow!("Falsche Prüfsumme bei {url}");
                continue;
            }
        }
        tokio::fs::rename(&tmp, dest).await?;
        return Ok(());
    }
    let _ = tokio::fs::remove_file(&tmp).await;
    Err(last_err)
}

pub struct Job {
    pub url: String,
    pub dest: PathBuf,
    /// Wird nach dem Download geprüft (und beim Überspringen, falls skip_size None ist).
    pub hash: Option<(HashKind, String)>,
    /// Wenn gesetzt: Datei gilt als vorhanden, sobald die Größe stimmt (schnell, ohne Hash).
    pub skip_size: Option<u64>,
}

async fn job_is_ok(job: &Job) -> bool {
    if let Some(size) = job.skip_size {
        return tokio::fs::metadata(&job.dest)
            .await
            .map(|m| m.is_file() && m.len() == size)
            .unwrap_or(false);
    }
    match &job.hash {
        Some((kind, h)) => file_matches(&job.dest, h, *kind).await,
        None => tokio::fs::metadata(&job.dest)
            .await
            .map(|m| m.is_file() && m.len() > 0)
            .unwrap_or(false),
    }
}

/// Führt viele Downloads parallel aus und meldet den Fortschritt an die Oberfläche.
pub async fn run_jobs(
    app: &AppHandle,
    client: &reqwest::Client,
    label: &str,
    jobs: Vec<Job>,
    concurrency: usize,
) -> Result<()> {
    let total = jobs.len() as u64;
    if total == 0 {
        return Ok(());
    }
    progress(app, label, 0, total);
    let done = Arc::new(AtomicU64::new(0));

    let results: Vec<Result<()>> = stream::iter(jobs)
        .map(|job| {
            let client = client.clone();
            let app = app.clone();
            let done = done.clone();
            let label = label.to_string();
            async move {
                if !job_is_ok(&job).await {
                    let check = job.hash.as_ref().map(|(k, h)| (*k, h.as_str()));
                    download(&client, &job.url, &job.dest, check).await?;
                }
                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                if n == total || n % 5 == 0 {
                    progress(&app, &label, n, total);
                }
                Ok::<(), anyhow::Error>(())
            }
        })
        .buffer_unordered(concurrency)
        .collect()
        .await;

    for r in results {
        r?;
    }
    Ok(())
}

// ---------------------------------------------------------------- ZIP

/// Entpackt ein ZIP-Archiv. Mit strip_top wird die oberste Ordnerebene weggelassen.
/// Einträge, deren Pfad mit einem Eintrag aus `skip_prefixes` beginnt, werden ignoriert.
pub fn extract_zip(
    zip_path: &Path,
    dest: &Path,
    strip_top: bool,
    skip_prefixes: &[&str],
) -> Result<()> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    std::fs::create_dir_all(dest)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(name) = entry.enclosed_name() else {
            continue;
        };
        let rel: PathBuf = if strip_top {
            name.components().skip(1).collect()
        } else {
            name.clone()
        };
        if rel.as_os_str().is_empty() {
            continue;
        }
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if skip_prefixes.iter().any(|p| rel_str.starts_with(p)) {
            continue;
        }
        let out = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
        }
    }
    Ok(())
}
