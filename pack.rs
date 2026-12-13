//! Modpack-Manifest laden und den Spielordner damit abgleichen.

use std::{collections::HashSet, path::PathBuf, time::Duration};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::{
    state::AppState,
    util::{self, HashKind, Job},
};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ServerInfo {
    pub name: String,
    pub address: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PackFile {
    pub path: String,
    pub url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
    /// Pflicht-Datei: kann nicht deaktiviert oder entfernt werden (z. B. die Anti-Cheat-Mod).
    #[serde(default)]
    pub locked: bool,
    /// Lokale Änderungen des Spielers behalten, wenn die Datei schon existiert.
    #[serde(default)]
    pub keep_local: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub changelog: String,
    pub minecraft: String,
    #[serde(default)]
    pub fabric_loader: Option<String>,
    #[serde(default)]
    pub server: Option<ServerInfo>,
    pub files: Vec<PackFile>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct InstalledFile {
    pub path: String,
    pub locked: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Installed {
    pub version: String,
    pub files: Vec<InstalledFile>,
}

#[derive(Serialize, Clone)]
pub struct PackInfo {
    pub name: String,
    pub version: String,
    pub installed_version: Option<String>,
    pub minecraft: String,
    pub fabric_loader: Option<String>,
    pub changelog: String,
    pub server: Option<ServerInfo>,
    pub offline: bool,
    pub update_available: bool,
}

fn installed_file(st: &AppState) -> PathBuf {
    st.root.join("installed.json")
}

fn cache_file(st: &AppState) -> PathBuf {
    st.root.join("manifest_cache.json")
}

pub fn installed(st: &AppState) -> Installed {
    util::read_json(&installed_file(st)).unwrap_or_default()
}

pub fn cached_manifest(st: &AppState) -> Option<Manifest> {
    util::read_json(&cache_file(st))
}

fn validate(m: &Manifest) -> Result<()> {
    for f in &m.files {
        util::safe_rel(&f.path)?;
        if !(f.url.starts_with("https://") || f.url.starts_with("http://")) {
            bail!("Ungültige URL im Manifest: {}", f.url);
        }
        if f.sha256.len() != 64 {
            bail!("Ungültige Prüfsumme für {}", f.path);
        }
    }
    Ok(())
}

/// Holt das Manifest aus dem Netz. Bei Fehlern wird das zuletzt gespeicherte benutzt.
/// Der Rückgabewert `true` bedeutet: Offline-Stand aus dem Cache.
pub async fn fetch_manifest(st: &AppState) -> Result<(Manifest, bool)> {
    let sep = if st.cfg.manifest_url.contains('?') {
        '&'
    } else {
        '?'
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let url = format!("{}{}t={}", st.cfg.manifest_url, sep, stamp);

    let remote: Result<Manifest> = async {
        let r = st
            .http
            .get(&url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        let m: Manifest = r.json().await.context("Manifest ist kein gültiges JSON")?;
        validate(&m)?;
        Ok(m)
    }
    .await;

    match remote {
        Ok(m) => {
            let _ = util::write_json(&cache_file(st), &m);
            Ok((m, false))
        }
        Err(e) => match cached_manifest(st) {
            Some(m) => Ok((m, true)),
            None => Err(e.context("Modpack-Manifest konnte nicht geladen werden")),
        },
    }
}

pub fn info(st: &AppState, m: &Manifest, offline: bool) -> PackInfo {
    let inst = installed(st);
    let installed_version = if inst.version.is_empty() {
        None
    } else {
        Some(inst.version.clone())
    };
    PackInfo {
        name: m.name.clone(),
        version: m.version.clone(),
        update_available: installed_version.as_deref() != Some(m.version.as_str()),
        installed_version,
        minecraft: m.minecraft.clone(),
        fabric_loader: m.fabric_loader.clone().filter(|s| !s.is_empty()),
        changelog: m.changelog.clone(),
        server: m.server.clone(),
        offline,
    }
}

/// Gleicht den Spielordner mit dem Manifest ab:
/// fehlende oder veränderte Dateien werden geladen, entfernte Pack-Dateien gelöscht.
/// Vom Spieler deaktivierte Mods (.disabled) bleiben deaktiviert, außer sie sind Pflicht.
pub async fn sync(app: &AppHandle, st: &AppState, m: &Manifest) -> Result<()> {
    let inst_dir = st.instance();
    tokio::fs::create_dir_all(&inst_dir).await?;
    let previous = installed(st);

    // Dateien entfernen, die nicht mehr zum Pack gehören
    let wanted: HashSet<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    for old in &previous.files {
        if !wanted.contains(old.path.as_str()) {
            if let Ok(rel) = util::safe_rel(&old.path) {
                let p = inst_dir.join(rel);
                let _ = tokio::fs::remove_file(&p).await;
                let _ = tokio::fs::remove_file(util::disabled_path(&p)).await;
            }
        }
    }

    util::progress(app, "Modpack wird geprüft…", 0, 0);

    let mut jobs: Vec<Job> = Vec::new();
    for f in &m.files {
        let target = inst_dir.join(util::safe_rel(&f.path)?);
        let off = util::disabled_path(&target);

        if f.keep_local && !f.locked && (target.exists() || off.exists()) {
            continue;
        }
        if util::file_matches(&target, &f.sha256, HashKind::Sha256).await {
            continue;
        }
        if off.exists() && util::file_matches(&off, &f.sha256, HashKind::Sha256).await {
            if f.locked {
                // Pflicht-Mod wurde deaktiviert: wieder aktivieren
                let _ = tokio::fs::remove_file(&target).await;
                tokio::fs::rename(&off, &target).await?;
            }
            continue;
        }
        // Muss geladen werden. War die Datei deaktiviert, bleibt sie es (außer Pflicht).
        let dest = if off.exists() && !f.locked {
            off
        } else {
            let _ = tokio::fs::remove_file(&off).await;
            target
        };
        jobs.push(Job {
            url: f.url.clone(),
            dest,
            hash: Some((HashKind::Sha256, f.sha256.clone())),
            skip_size: None,
        });
    }

    util::run_jobs(app, &st.http, "Modpack wird aktualisiert…", jobs, 6).await?;

    let state = Installed {
        version: m.version.clone(),
        files: m
            .files
            .iter()
            .map(|f| InstalledFile {
                path: f.path.clone(),
                locked: f.locked,
            })
            .collect(),
    };
    util::write_json(&installed_file(st), &state)?;
    Ok(())
}
