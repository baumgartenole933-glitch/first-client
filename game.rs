//! Minecraft + Fabric installieren (Libraries, Assets, Java) und das Spiel starten.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};

use crate::{
    auth::Account,
    pack::Manifest,
    settings::Settings,
    state::AppState,
    util::{self, HashKind, Job},
};

pub struct Plan {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

// ------------------------------------------------------------------ Plattform

fn os_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

fn arch_name() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_pointer_width = "32") {
        "x86"
    } else {
        "x86_64"
    }
}

fn cp_separator() -> &'static str {
    if cfg!(windows) {
        ";"
    } else {
        ":"
    }
}

/// Mojang-Regeln (rules) auswerten. Features (Demo, Auflösung, ...) gelten immer als aus.
fn rules_allow(rules: &Value) -> bool {
    let Some(arr) = rules.as_array() else {
        return true;
    };
    if arr.is_empty() {
        return true;
    }
    let mut allowed = false;
    for r in arr {
        let action_allow = r["action"].as_str() == Some("allow");
        let mut matches = true;
        if let Some(os) = r.get("os") {
            if let Some(n) = os["name"].as_str() {
                if n != os_name() {
                    matches = false;
                }
            }
            if let Some(a) = os["arch"].as_str() {
                if a != arch_name() {
                    matches = false;
                }
            }
        }
        if let Some(f) = r.get("features").and_then(|f| f.as_object()) {
            if !f.is_empty() {
                matches = false;
            }
        }
        if matches {
            allowed = action_allow;
        }
    }
    allowed
}

// ------------------------------------------------------------------ Versions-JSONs

async fn http_json(st: &AppState, url: &str) -> Result<Value> {
    Ok(st
        .http
        .get(url)
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("Anfrage fehlgeschlagen: {url}"))?
        .json()
        .await?)
}

async fn load_vanilla(st: &AppState, mc: &str) -> Result<Value> {
    let path = st.versions_dir().join(mc).join(format!("{mc}.json"));
    if let Some(v) = util::read_json::<Value>(&path) {
        return Ok(v);
    }
    let list = http_json(
        st,
        "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
    )
    .await?;
    let entry = list["versions"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["id"].as_str() == Some(mc)))
        .ok_or_else(|| anyhow!("Minecraft {mc} gibt es nicht"))?;
    let url = entry["url"]
        .as_str()
        .ok_or_else(|| anyhow!("Version ohne URL"))?;
    let sha1 = entry["sha1"].as_str();
    util::download(&st.http, url, &path, sha1.map(|h| (HashKind::Sha1, h))).await?;
    util::read_json(&path).ok_or_else(|| anyhow!("Versions-JSON von {mc} ist ungültig"))
}

/// Gibt (Versions-ID, Profil-JSON) des Fabric-Loaders zurück.
async fn load_fabric(st: &AppState, mc: &str, loader: Option<&str>) -> Result<(String, Value)> {
    let loader = match loader.filter(|l| !l.is_empty()) {
        Some(l) => l.to_string(),
        None => {
            let list = http_json(
                st,
                &format!("https://meta.fabricmc.net/v2/versions/loader/{mc}"),
            )
            .await?;
            list.as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|e| e["loader"]["stable"].as_bool() == Some(true))
                })
                .and_then(|e| e["loader"]["version"].as_str())
                .ok_or_else(|| anyhow!("Kein Fabric-Loader für Minecraft {mc} gefunden"))?
                .to_string()
        }
    };
    let id = format!("fabric-loader-{loader}-{mc}");
    let path = st.versions_dir().join(&id).join(format!("{id}.json"));
    if let Some(v) = util::read_json::<Value>(&path) {
        return Ok((id, v));
    }
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{loader}/profile/json");
    let text = st
        .http
        .get(&url)
        .send()
        .await?
        .error_for_status()
        .context("Fabric-Profil konnte nicht geladen werden")?
        .text()
        .await?;
    let v: Value = serde_json::from_str(&text)?;
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    tokio::fs::write(&path, text).await?;
    Ok((id, v))
}

// ------------------------------------------------------------------ Libraries

struct Dl {
    path: String,
    url: String,
    sha1: Option<String>,
    size: Option<u64>,
}

struct Lib {
    key: String,
    artifact: Option<Dl>,
    native: Option<Dl>,
}

fn lib_key(name: &str) -> String {
    let p: Vec<&str> = name.split(':').collect();
    match (p.first(), p.get(1), p.get(3)) {
        (Some(g), Some(a), Some(c)) => format!("{g}:{a}:{c}"),
        (Some(g), Some(a), None) => format!("{g}:{a}"),
        _ => name.to_string(),
    }
}

fn maven_path(name: &str) -> Option<String> {
    let p: Vec<&str> = name.split(':').collect();
    if p.len() < 3 {
        return None;
    }
    let (g, a, v) = (p[0], p[1], p[2]);
    let file = match p.get(3) {
        Some(c) => format!("{a}-{v}-{c}.jar"),
        None => format!("{a}-{v}.jar"),
    };
    Some(format!("{}/{a}/{v}/{file}", g.replace('.', "/")))
}

fn dl_from(v: &Value) -> Option<Dl> {
    Some(Dl {
        path: v["path"].as_str()?.to_string(),
        url: v["url"].as_str()?.to_string(),
        sha1: v["sha1"].as_str().map(String::from),
        size: v["size"].as_u64(),
    })
}

fn parse_lib(v: &Value) -> Option<Lib> {
    if let Some(rules) = v.get("rules") {
        if !rules_allow(rules) {
            return None;
        }
    }
    let name = v["name"].as_str()?;

    let artifact = if v["downloads"]["artifact"].is_object() {
        dl_from(&v["downloads"]["artifact"])
    } else if v["natives"].is_object() {
        None
    } else {
        // Maven-Eintrag ohne Prüfsumme (Fabric-Libraries)
        let base = v["url"]
            .as_str()
            .unwrap_or("https://libraries.minecraft.net/");
        let base = if base.ends_with('/') {
            base.to_string()
        } else {
            format!("{base}/")
        };
        let path = maven_path(name)?;
        Some(Dl {
            url: format!("{base}{path}"),
            path,
            sha1: None,
            size: None,
        })
    };

    // Alte Versionen (< 1.19): Natives als eigene Classifier-Jars
    let native = v["natives"][os_name()].as_str().and_then(|cls| {
        let cls = cls.replace("${arch}", "64");
        let c = &v["downloads"]["classifiers"][cls.as_str()];
        if c.is_object() {
            dl_from(c)
        } else {
            None
        }
    });

    Some(Lib {
        key: lib_key(name),
        artifact,
        native,
    })
}

/// Vanilla- und Fabric-Libraries zusammenführen (Fabric überschreibt gleiche Artefakte).
fn merge_libs(vanilla: &Value, fabric: &Value) -> Vec<Lib> {
    let mut out: Vec<Lib> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for src in [vanilla, fabric] {
        if let Some(arr) = src["libraries"].as_array() {
            for l in arr {
                if let Some(lib) = parse_lib(l) {
                    if let Some(&i) = index.get(&lib.key) {
                        out[i] = lib;
                    } else {
                        index.insert(lib.key.clone(), out.len());
                        out.push(lib);
                    }
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ Java

fn java_bin(dir: &Path) -> PathBuf {
    dir.join("bin")
        .join(if cfg!(windows) { "java.exe" } else { "java" })
}

#[cfg(windows)]
async fn install_java(app: &AppHandle, st: &AppState, major: u64, dir: &Path) -> Result<()> {
    util::progress(app, &format!("Java {major} wird heruntergeladen…"), 0, 0);
    let url = format!(
        "https://api.adoptium.net/v3/binary/latest/{major}/ga/windows/x64/jre/hotspot/normal/eclipse"
    );
    tokio::fs::create_dir_all(st.runtime_dir()).await?;
    let zip_path = st.runtime_dir().join(format!("java-{major}.zip"));
    util::download(&st.http, &url, &zip_path, None).await?;

    util::progress(app, "Java wird entpackt…", 0, 0);
    let tmp = st.runtime_dir().join(format!("java-{major}.tmp"));
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    let (zp, tp) = (zip_path.clone(), tmp.clone());
    tokio::task::spawn_blocking(move || util::extract_zip(&zp, &tp, true, &[])).await??;
    let _ = tokio::fs::remove_dir_all(dir).await;
    tokio::fs::rename(&tmp, dir).await?;
    let _ = tokio::fs::remove_file(&zip_path).await;
    Ok(())
}

#[cfg(not(windows))]
async fn install_java(_app: &AppHandle, _st: &AppState, major: u64, _dir: &Path) -> Result<()> {
    bail!(
        "Der automatische Java-Download ist nur unter Windows eingebaut. Installiere Java {major} oder trage den Pfad in den Einstellungen ein."
    )
}

async fn ensure_java(app: &AppHandle, st: &AppState, major: u64, s: &Settings) -> Result<PathBuf> {
    if !s.java_path.trim().is_empty() {
        return Ok(PathBuf::from(s.java_path.trim()));
    }
    let dir = st.runtime_dir().join(format!("java-{major}"));
    let bin = java_bin(&dir);
    if !bin.exists() {
        install_java(app, st, major, &dir).await?;
    }
    if !bin.exists() {
        bail!("Java wurde installiert, aber {} fehlt.", bin.display());
    }
    Ok(bin)
}

// ------------------------------------------------------------------ Argumente

fn collect_args(v: &Value, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = v["arguments"][kind].as_array() {
        for a in arr {
            match a {
                Value::String(s) => out.push(s.clone()),
                Value::Object(_) => {
                    if let Some(r) = a.get("rules") {
                        if !rules_allow(r) {
                            continue;
                        }
                    }
                    match &a["value"] {
                        Value::String(s) => out.push(s.clone()),
                        Value::Array(vs) => {
                            for x in vs {
                                if let Some(s) = x.as_str() {
                                    out.push(s.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn substitute(s: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = s.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("${{{k}}}"), v);
    }
    out
}

// ------------------------------------------------------------------ Vorbereiten

pub async fn prepare(
    app: &AppHandle,
    st: &AppState,
    m: &Manifest,
    acc: &Account,
    s: &Settings,
) -> Result<Plan> {
    let mc = m.minecraft.as_str();
    util::progress(app, "Minecraft-Version wird geprüft…", 0, 0);

    let vanilla = load_vanilla(st, mc).await?;
    let (fabric_id, fabric) = load_fabric(st, mc, m.fabric_loader.as_deref()).await?;
    let libs = merge_libs(&vanilla, &fabric);

    let natives_dir = st.shared().join("natives").join(&fabric_id);
    let libs_dir = st.libraries_dir();

    // Libraries
    let mut jobs: Vec<Job> = Vec::new();
    let mut classpath: Vec<PathBuf> = Vec::new();
    let mut native_jars: Vec<PathBuf> = Vec::new();
    for lib in &libs {
        if let Some(a) = &lib.artifact {
            let p = libs_dir.join(util::safe_rel(&a.path)?);
            classpath.push(p.clone());
            jobs.push(Job {
                url: a.url.clone(),
                dest: p,
                hash: a.sha1.clone().map(|h| (HashKind::Sha1, h)),
                skip_size: a.size,
            });
        }
        if let Some(n) = &lib.native {
            let p = libs_dir.join(util::safe_rel(&n.path)?);
            native_jars.push(p.clone());
            jobs.push(Job {
                url: n.url.clone(),
                dest: p,
                hash: n.sha1.clone().map(|h| (HashKind::Sha1, h)),
                skip_size: n.size,
            });
        }
    }
    util::run_jobs(app, &st.http, "Bibliotheken werden geladen…", jobs, 8).await?;

    if !native_jars.is_empty() {
        let nd = natives_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            for jar in &native_jars {
                util::extract_zip(jar, &nd, false, &["META-INF"])?;
            }
            Ok(())
        })
        .await??;
    }

    // Client-JAR
    let client = &vanilla["downloads"]["client"];
    let client_url = client["url"]
        .as_str()
        .ok_or_else(|| anyhow!("Client-Download fehlt"))?;
    let client_jar = st.versions_dir().join(mc).join(format!("{mc}.jar"));
    util::run_jobs(
        app,
        &st.http,
        "Minecraft wird geladen…",
        vec![Job {
            url: client_url.to_string(),
            dest: client_jar.clone(),
            hash: client["sha1"]
                .as_str()
                .map(|h| (HashKind::Sha1, h.to_string())),
            skip_size: client["size"].as_u64(),
        }],
        1,
    )
    .await?;
    classpath.push(client_jar);

    // Assets
    let ai = &vanilla["assetIndex"];
    let asset_id = ai["id"]
        .as_str()
        .ok_or_else(|| anyhow!("assetIndex ohne id"))?;
    let index_path = st
        .assets_dir()
        .join("indexes")
        .join(format!("{asset_id}.json"));
    util::run_jobs(
        app,
        &st.http,
        "Asset-Index wird geladen…",
        vec![Job {
            url: ai["url"]
                .as_str()
                .ok_or_else(|| anyhow!("assetIndex ohne url"))?
                .to_string(),
            dest: index_path.clone(),
            hash: ai["sha1"].as_str().map(|h| (HashKind::Sha1, h.to_string())),
            skip_size: None,
        }],
        1,
    )
    .await?;
    let index: Value =
        util::read_json(&index_path).ok_or_else(|| anyhow!("Asset-Index ist ungültig"))?;
    let mut asset_jobs = Vec::new();
    if let Some(objs) = index["objects"].as_object() {
        for (_name, o) in objs {
            let Some(hash) = o["hash"].as_str() else {
                continue;
            };
            if hash.len() < 2 {
                continue;
            }
            let prefix = &hash[..2];
            asset_jobs.push(Job {
                url: format!("https://resources.download.minecraft.net/{prefix}/{hash}"),
                dest: st.assets_dir().join("objects").join(prefix).join(hash),
                hash: Some((HashKind::Sha1, hash.to_string())),
                skip_size: o["size"].as_u64(),
            });
        }
    }
    util::run_jobs(
        app,
        &st.http,
        "Spieldateien werden geladen…",
        asset_jobs,
        16,
    )
    .await?;

    // Java
    let major = vanilla["javaVersion"]["majorVersion"].as_u64().unwrap_or(8);
    let java = ensure_java(app, st, major, s).await?;

    // Argumente
    let instance = st.instance();
    tokio::fs::create_dir_all(&instance).await?;
    let cp = classpath
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(cp_separator());

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", acc.username.clone());
    vars.insert("version_name", fabric_id.clone());
    vars.insert("game_directory", instance.to_string_lossy().to_string());
    vars.insert("assets_root", st.assets_dir().to_string_lossy().to_string());
    vars.insert("assets_index_name", asset_id.to_string());
    vars.insert("auth_uuid", acc.uuid.clone());
    vars.insert("auth_access_token", acc.mc_token.clone());
    vars.insert("clientid", String::new());
    vars.insert("auth_xuid", String::new());
    vars.insert("user_type", "msa".into());
    vars.insert("user_properties", "{}".into());
    vars.insert(
        "version_type",
        vanilla["type"].as_str().unwrap_or("release").to_string(),
    );
    vars.insert(
        "natives_directory",
        natives_dir.to_string_lossy().to_string(),
    );
    vars.insert("launcher_name", "castcrafter-launcher".into());
    vars.insert("launcher_version", env!("CARGO_PKG_VERSION").into());
    vars.insert("classpath", cp);
    vars.insert("classpath_separator", cp_separator().into());
    vars.insert("library_directory", libs_dir.to_string_lossy().to_string());
    vars.insert("game_assets", st.assets_dir().to_string_lossy().to_string());

    let mut jvm_version: Vec<String> = collect_args(&vanilla, "jvm");
    jvm_version.extend(collect_args(&fabric, "jvm"));
    let mut game_version: Vec<String> = collect_args(&vanilla, "game");
    game_version.extend(collect_args(&fabric, "game"));

    // Sehr alte Versionen (< 1.13) haben nur "minecraftArguments"
    if vanilla["arguments"].is_null() {
        if let Some(legacy) = vanilla["minecraftArguments"].as_str() {
            game_version = legacy.split_whitespace().map(String::from).collect();
        }
        jvm_version = vec![
            "-Djava.library.path=${natives_directory}".into(),
            "-cp".into(),
            "${classpath}".into(),
        ];
    }

    let main_class = fabric["mainClass"]
        .as_str()
        .or_else(|| vanilla["mainClass"].as_str())
        .ok_or_else(|| anyhow!("Keine Hauptklasse gefunden"))?;

    let mut args: Vec<String> = vec![
        format!("-Xmx{}M", s.ram_mb),
        format!("-Xms{}M", s.ram_mb.min(512)),
    ];
    args.extend(s.jvm_args.split_whitespace().map(String::from));
    args.extend(jvm_version.iter().map(|a| substitute(a, &vars)));
    args.push(main_class.to_string());
    args.extend(game_version.iter().map(|a| substitute(a, &vars)));

    if s.fullscreen {
        args.push("--fullscreen".into());
    }
    if s.width > 0 && s.height > 0 {
        args.push("--width".into());
        args.push(s.width.to_string());
        args.push("--height".into());
        args.push(s.height.to_string());
    }

    Ok(Plan {
        java,
        args,
        cwd: instance,
    })
}

// ------------------------------------------------------------------ Starten

fn pump<R>(reader: R, file: Arc<tokio::sync::Mutex<tokio::fs::File>>)
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let mut f = file.lock().await;
            let _ = f.write_all(line.as_bytes()).await;
            let _ = f.write_all(b"\n").await;
        }
    });
}

pub async fn launch(app: &AppHandle, st: &AppState, plan: Plan, hide: bool) -> Result<()> {
    let mut cmd = tokio::process::Command::new(&plan.java);
    cmd.args(&plan.args)
        .current_dir(&plan.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let mut child = cmd.spawn().context("Java konnte nicht gestartet werden")?;

    let log = tokio::fs::File::create(st.root.join("game-output.log")).await?;
    let log = Arc::new(tokio::sync::Mutex::new(log));
    if let Some(o) = child.stdout.take() {
        pump(o, log.clone());
    }
    if let Some(e) = child.stderr.take() {
        pump(e, log.clone());
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    *st.stop_tx.lock().map_err(|_| anyhow!("Status gesperrt"))? = Some(tx);

    if hide {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
    }

    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        let code: Option<i32> = tokio::select! {
            status = child.wait() => status.ok().and_then(|s| s.code()),
            _ = rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                Some(0)
            }
        };
        {
            let state = app2.state::<AppState>();
            if let Ok(mut g) = state.stop_tx.lock() {
                *g = None;
            }
        }
        if let Some(w) = app2.get_webview_window("main") {
            let _ = w.show();
            let _ = w.set_focus();
        }
        let _ = app2.emit("game_exit", json!({ "code": code }));
    });

    Ok(())
}

/// Beendet das laufende Spiel (falls eines läuft).
pub fn stop(st: &AppState) {
    if let Ok(mut g) = st.stop_tx.lock() {
        if let Some(tx) = g.take() {
            let _ = tx.send(());
        }
    }
}
