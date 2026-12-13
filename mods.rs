//! Mods, Resource Packs und Data Packs verwalten (+ Modrinth-Suche/-Installation).

use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use crate::{
    pack,
    state::AppState,
    util::{self, HashKind},
};

// ================================================================== Hilfen

/// Dateien per Dialog auswählen. Muss in einem async-Command laufen (nicht im UI-Thread).
fn pick_files(app: &AppHandle, title: &str, label: &str, exts: &[&str]) -> Vec<PathBuf> {
    app.dialog()
        .file()
        .set_title(title)
        .add_filter(label, exts)
        .blocking_pick_files()
        .map(|v| v.into_iter().filter_map(|p| p.into_path().ok()).collect())
        .unwrap_or_default()
}

fn copy_into(files: &[PathBuf], dir: &Path) -> Result<Vec<String>> {
    std::fs::create_dir_all(dir)?;
    let mut names = Vec::new();
    for f in files {
        let name = f
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow!("Ungültiger Dateiname"))?
            .to_string();
        util::safe_name(&name)?;
        std::fs::copy(f, dir.join(&name))?;
        names.push(name);
    }
    Ok(names)
}

fn dir_size(p: &Path) -> u64 {
    if p.is_file() {
        return p.metadata().map(|m| m.len()).unwrap_or(0);
    }
    std::fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum())
        .unwrap_or(0)
}

// ================================================================== Mods

#[derive(Serialize)]
pub struct ModEntry {
    pub file: String,
    pub enabled: bool,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: Option<String>,
    pub locked: bool,
    pub from_pack: bool,
}

struct ModMeta {
    id: String,
    name: String,
    version: String,
    description: String,
    icon: Option<String>,
}

fn read_mod_meta(path: &Path) -> Option<ModMeta> {
    let f = std::fs::File::open(path).ok()?;
    let mut z = zip::ZipArchive::new(f).ok()?;
    let json: Value = {
        let mut e = z.by_name("fabric.mod.json").ok()?;
        let mut s = String::new();
        e.read_to_string(&mut s).ok()?;
        serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()?
    };

    let icon_path: Option<String> = match &json["icon"] {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o
            .iter()
            .max_by_key(|(k, _)| k.parse::<u32>().unwrap_or(0))
            .and_then(|(_, v)| v.as_str().map(String::from)),
        _ => None,
    };
    let icon = icon_path.and_then(|p| {
        let mut e = z.by_name(p.trim_start_matches('/')).ok()?;
        if e.size() > 300 * 1024 {
            return None;
        }
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).ok()?;
        Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(buf)
        ))
    });

    let id = json["id"].as_str().unwrap_or("").to_string();
    Some(ModMeta {
        name: json["name"].as_str().unwrap_or(&id).to_string(),
        version: json["version"].as_str().unwrap_or("").to_string(),
        description: json["description"].as_str().unwrap_or("").to_string(),
        id,
        icon,
    })
}

/// Dateiname (ohne .disabled) -> Pflicht?
fn pack_mods(st: &AppState) -> HashMap<String, bool> {
    pack::installed(st)
        .files
        .iter()
        .filter_map(|f| {
            f.path
                .strip_prefix("mods/")
                .map(|n| (n.to_string(), f.locked))
        })
        .collect()
}

pub fn list_mods(st: &AppState) -> Vec<ModEntry> {
    let pm = pack_mods(st);
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(st.mods_dir()) else {
        return out;
    };
    for e in rd.flatten() {
        let fname = e.file_name().to_string_lossy().to_string();
        let (base, enabled) = if let Some(b) = fname.strip_suffix(".jar.disabled") {
            (format!("{b}.jar"), false)
        } else if fname.ends_with(".jar") {
            (fname.clone(), true)
        } else {
            continue;
        };
        let meta = read_mod_meta(&e.path());
        let (id, name, version, description, icon) = match meta {
            Some(m) => (m.id, m.name, m.version, m.description, m.icon),
            None => (
                String::new(),
                base.clone(),
                String::new(),
                String::new(),
                None,
            ),
        };
        out.push(ModEntry {
            from_pack: pm.contains_key(&base),
            locked: pm.get(&base).copied().unwrap_or(false),
            file: base,
            enabled,
            id,
            name,
            version,
            description,
            icon,
        });
    }
    out.sort_by_key(|m| m.name.to_lowercase());
    out
}

pub fn set_mod_enabled(st: &AppState, file: &str, enabled: bool) -> Result<()> {
    let base = util::safe_name(file)?;
    if !base.ends_with(".jar") {
        bail!("Keine Mod-Datei");
    }
    if !enabled && pack_mods(st).get(base).copied().unwrap_or(false) {
        bail!("Diese Mod ist Pflicht und kann nicht deaktiviert werden.");
    }
    let on = st.mods_dir().join(base);
    let off = util::disabled_path(&on);
    if enabled {
        if off.exists() {
            if on.exists() {
                std::fs::remove_file(&off)?;
            } else {
                std::fs::rename(&off, &on)?;
            }
        }
    } else if on.exists() {
        if off.exists() {
            std::fs::remove_file(&off)?;
        }
        std::fs::rename(&on, &off)?;
    }
    Ok(())
}

pub fn remove_mod(st: &AppState, file: &str) -> Result<()> {
    let base = util::safe_name(file)?;
    if pack_mods(st).contains_key(base) {
        bail!("Mods des Modpacks kannst du nur deaktivieren, nicht entfernen.");
    }
    let on = st.mods_dir().join(base);
    let _ = std::fs::remove_file(util::disabled_path(&on));
    let _ = std::fs::remove_file(&on);
    Ok(())
}

pub fn add_mods_from_disk(app: &AppHandle, st: &AppState) -> Result<Vec<String>> {
    let files = pick_files(app, "Mods auswählen", "Fabric-Mods (.jar)", &["jar"]);
    copy_into(&files, &st.mods_dir())
}

// ================================================================== Modrinth

#[derive(Serialize)]
pub struct ModrinthHit {
    pub project_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub author: String,
}

pub async fn modrinth_search(st: &AppState, query: &str, mc: &str) -> Result<Vec<ModrinthHit>> {
    let facets = format!("[[\"project_type:mod\"],[\"categories:fabric\"],[\"versions:{mc}\"]]");
    let v: Value = st
        .http
        .get("https://api.modrinth.com/v2/search")
        .query(&[
            ("query", query),
            ("facets", facets.as_str()),
            ("limit", "20"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let mut out = Vec::new();
    for h in v["hits"].as_array().cloned().unwrap_or_default() {
        out.push(ModrinthHit {
            project_id: h["project_id"].as_str().unwrap_or("").to_string(),
            slug: h["slug"].as_str().unwrap_or("").to_string(),
            title: h["title"].as_str().unwrap_or("").to_string(),
            description: h["description"].as_str().unwrap_or("").to_string(),
            icon_url: h["icon_url"].as_str().map(String::from),
            downloads: h["downloads"].as_u64().unwrap_or(0),
            author: h["author"].as_str().unwrap_or("").to_string(),
        });
    }
    Ok(out)
}

fn already_installed(st: &AppState, slug: &str) -> bool {
    let underscored = slug.replace('-', "_");
    list_mods(st)
        .iter()
        .any(|m| !m.id.is_empty() && (m.id == slug || m.id == underscored))
}

/// Installiert die neueste passende Fabric-Version samt Pflicht-Abhängigkeiten.
pub async fn modrinth_install(
    app: &AppHandle,
    st: &AppState,
    project_id: &str,
    mc: &str,
) -> Result<Vec<String>> {
    let mut installed = Vec::new();
    let mut stack = vec![(project_id.to_string(), true)];
    let mut seen: HashSet<String> = HashSet::new();
    let game_versions = format!("[\"{mc}\"]");

    while let Some((pid, is_root)) = stack.pop() {
        if !seen.insert(pid.clone()) {
            continue;
        }
        let project: Value = st
            .http
            .get(format!("https://api.modrinth.com/v2/project/{pid}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let slug = project["slug"].as_str().unwrap_or("");
        if already_installed(st, slug) {
            continue;
        }

        let versions: Value = st
            .http
            .get(format!("https://api.modrinth.com/v2/project/{pid}/version"))
            .query(&[
                ("loaders", "[\"fabric\"]"),
                ("game_versions", game_versions.as_str()),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let list = versions.as_array().cloned().unwrap_or_default();
        let chosen = list
            .iter()
            .find(|v| v["version_type"].as_str() == Some("release"))
            .or_else(|| list.first());
        let Some(version) = chosen else {
            if is_root {
                bail!("Für Minecraft {mc} gibt es keine Fabric-Version dieser Mod.");
            }
            continue;
        };

        let files = version["files"].as_array().cloned().unwrap_or_default();
        let file = files
            .iter()
            .find(|f| f["primary"].as_bool() == Some(true))
            .or_else(|| files.first())
            .ok_or_else(|| anyhow!("Version ohne Datei"))?;
        let filename = file["filename"]
            .as_str()
            .ok_or_else(|| anyhow!("Datei ohne Namen"))?;
        util::safe_name(filename)?;
        let url = file["url"]
            .as_str()
            .ok_or_else(|| anyhow!("Datei ohne URL"))?;
        let sha512 = file["hashes"]["sha512"].as_str();
        let dest = st.mods_dir().join(filename);

        util::progress(
            app,
            &format!(
                "{} wird installiert…",
                project["title"].as_str().unwrap_or(filename)
            ),
            0,
            0,
        );
        util::download(&st.http, url, &dest, sha512.map(|h| (HashKind::Sha512, h))).await?;
        installed.push(filename.to_string());

        for dep in version["dependencies"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            if dep["dependency_type"].as_str() == Some("required") {
                if let Some(dp) = dep["project_id"].as_str() {
                    stack.push((dp.to_string(), false));
                }
            }
        }
    }
    Ok(installed)
}

// ================================================================== Resource Packs

#[derive(Serialize)]
pub struct PackEntry {
    pub name: String,
    pub enabled: bool,
    pub is_dir: bool,
    pub from_pack: bool,
    pub size: u64,
}

fn options_path(st: &AppState) -> PathBuf {
    st.instance().join("options.txt")
}

fn read_enabled_resourcepacks(st: &AppState) -> Vec<String> {
    let text = std::fs::read_to_string(options_path(st)).unwrap_or_default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("resourcePacks:") {
            if let Ok(v) = serde_json::from_str::<Vec<String>>(rest) {
                return v;
            }
        }
    }
    vec!["vanilla".to_string()]
}

fn write_enabled_resourcepacks(st: &AppState, list: &[String]) -> Result<()> {
    let path = options_path(st);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new_line = format!("resourcePacks:{}", serde_json::to_string(list)?);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    match lines.iter_mut().find(|l| l.starts_with("resourcePacks:")) {
        Some(l) => *l = new_line,
        None => lines.push(new_line),
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(&path, lines.join("\n") + "\n")?;
    Ok(())
}

fn pack_owned(st: &AppState, prefix: &str) -> HashSet<String> {
    pack::installed(st)
        .files
        .iter()
        .filter_map(|f| {
            f.path
                .strip_prefix(prefix)
                .map(|n| n.split('/').next().unwrap_or(n).to_string())
        })
        .collect()
}

pub fn list_resourcepacks(st: &AppState) -> Vec<PackEntry> {
    let enabled = read_enabled_resourcepacks(st);
    let owned = pack_owned(st, "resourcepacks/");
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(st.resourcepacks_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let p = e.path();
            let is_dir = p.is_dir();
            if !is_dir && !name.to_lowercase().ends_with(".zip") {
                continue;
            }
            out.push(PackEntry {
                enabled: enabled.contains(&format!("file/{name}")),
                from_pack: owned.contains(&name),
                size: dir_size(&p),
                is_dir,
                name,
            });
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

pub fn set_resourcepack_enabled(st: &AppState, name: &str, enabled: bool) -> Result<()> {
    util::safe_name(name)?;
    let key = format!("file/{name}");
    let mut list = read_enabled_resourcepacks(st);
    list.retain(|e| e != &key);
    if enabled {
        list.push(key);
    }
    write_enabled_resourcepacks(st, &list)
}

pub fn remove_resourcepack(st: &AppState, name: &str) -> Result<()> {
    util::safe_name(name)?;
    if pack_owned(st, "resourcepacks/").contains(name) {
        bail!("Resource Packs des Modpacks kannst du nur deaktivieren, nicht entfernen.");
    }
    set_resourcepack_enabled(st, name, false)?;
    let p = st.resourcepacks_dir().join(name);
    if p.is_dir() {
        std::fs::remove_dir_all(p)?;
    } else {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

pub fn add_resourcepacks_from_disk(app: &AppHandle, st: &AppState) -> Result<Vec<String>> {
    let files = pick_files(
        app,
        "Resource Packs auswählen",
        "Resource Packs (.zip)",
        &["zip"],
    );
    copy_into(&files, &st.resourcepacks_dir())
}

// ================================================================== Data Packs (pro Welt)

pub fn list_worlds(st: &AppState) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(st.saves_dir()) {
        for e in rd.flatten() {
            if e.path().join("level.dat").is_file() {
                out.push(e.file_name().to_string_lossy().to_string());
            }
        }
    }
    out.sort_by_key(|n| n.to_lowercase());
    out
}

fn world_dir(st: &AppState, world: &str) -> Result<PathBuf> {
    util::safe_name(world)?;
    let d = st.saves_dir().join(world);
    if !d.join("level.dat").is_file() {
        bail!("Welt nicht gefunden");
    }
    Ok(d)
}

pub fn list_datapacks(st: &AppState, world: &str) -> Result<Vec<PackEntry>> {
    let w = world_dir(st, world)?;
    let mut out = Vec::new();
    for (folder, enabled) in [("datapacks", true), ("datapacks_disabled", false)] {
        if let Ok(rd) = std::fs::read_dir(w.join(folder)) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let p = e.path();
                let is_dir = p.is_dir();
                if !is_dir && !name.to_lowercase().ends_with(".zip") {
                    continue;
                }
                out.push(PackEntry {
                    name,
                    enabled,
                    is_dir,
                    from_pack: false,
                    size: dir_size(&p),
                });
            }
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    Ok(out)
}

pub fn set_datapack_enabled(st: &AppState, world: &str, name: &str, enabled: bool) -> Result<()> {
    util::safe_name(name)?;
    let w = world_dir(st, world)?;
    let (from, to) = if enabled {
        (
            w.join("datapacks_disabled").join(name),
            w.join("datapacks").join(name),
        )
    } else {
        (
            w.join("datapacks").join(name),
            w.join("datapacks_disabled").join(name),
        )
    };
    if !from.exists() {
        return Ok(());
    }
    if let Some(p) = to.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(from, to)?;
    Ok(())
}

pub fn remove_datapack(st: &AppState, world: &str, name: &str) -> Result<()> {
    util::safe_name(name)?;
    let w = world_dir(st, world)?;
    for folder in ["datapacks", "datapacks_disabled"] {
        let p = w.join(folder).join(name);
        if p.is_dir() {
            std::fs::remove_dir_all(&p)?;
        } else if p.is_file() {
            std::fs::remove_file(&p)?;
        }
    }
    Ok(())
}

pub fn add_datapacks_from_disk(app: &AppHandle, st: &AppState, world: &str) -> Result<Vec<String>> {
    let w = world_dir(st, world)?;
    let files = pick_files(app, "Data Packs auswählen", "Data Packs (.zip)", &["zip"]);
    copy_into(&files, &w.join("datapacks"))
}
