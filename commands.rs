//! Alle Befehle, die die Oberfläche aufrufen kann.

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

use crate::{
    auth::{self, PublicAccount},
    game,
    mods::{self, ModEntry, ModrinthHit, PackEntry},
    pack::{self, PackInfo},
    server::{self, ServerStatus},
    settings::{self, Settings},
    state::AppState,
    util,
};

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Verändernde Aktionen nur, wenn weder ein Vorgang läuft noch Minecraft offen ist.
fn idle(st: &AppState) -> Result<(), String> {
    if st.is_busy() {
        return Err("Bitte warte, bis der aktuelle Vorgang fertig ist.".into());
    }
    if st.game_running() {
        return Err("Beende zuerst Minecraft, dann kannst du Änderungen vornehmen.".into());
    }
    Ok(())
}

fn mc_version(st: &AppState) -> Result<String, String> {
    pack::cached_manifest(st)
        .map(|m| m.minecraft)
        .ok_or_else(|| "Die Modpack-Informationen sind noch nicht geladen.".to_string())
}

// ------------------------------------------------------------------ Start

#[derive(Serialize)]
pub struct Bootstrap {
    pack_name: String,
    account: Option<PublicAccount>,
    settings: Settings,
    game_running: bool,
    launcher_version: String,
    client_id_missing: bool,
}

#[tauri::command]
pub fn bootstrap(st: State<'_, AppState>) -> Bootstrap {
    Bootstrap {
        pack_name: st.cfg.pack_name.clone(),
        account: auth::load(&st).as_ref().map(PublicAccount::from),
        settings: settings::load(&st),
        game_running: st.game_running(),
        launcher_version: env!("CARGO_PKG_VERSION").to_string(),
        client_id_missing: st.cfg.client_id.starts_with("HIER"),
    }
}

// ------------------------------------------------------------------ Konto

#[tauri::command]
pub async fn login(app: AppHandle, st: State<'_, AppState>) -> Result<PublicAccount, String> {
    auth::login(&app, &st).await.map_err(err)
}

#[tauri::command]
pub fn logout(st: State<'_, AppState>) {
    auth::logout(&st);
}

// ------------------------------------------------------------------ Modpack & Spiel

#[tauri::command]
pub async fn pack_info(st: State<'_, AppState>) -> Result<PackInfo, String> {
    let (m, offline) = pack::fetch_manifest(&st).await.map_err(err)?;
    Ok(pack::info(&st, &m, offline))
}

#[tauri::command]
pub async fn sync_pack(app: AppHandle, st: State<'_, AppState>) -> Result<PackInfo, String> {
    let _guard = st.try_busy().ok_or("Es läuft bereits ein Vorgang.")?;
    if st.game_running() {
        return Err("Minecraft läuft gerade.".into());
    }
    let (m, offline) = pack::fetch_manifest(&st).await.map_err(err)?;
    pack::sync(&app, &st, &m).await.map_err(err)?;
    Ok(pack::info(&st, &m, offline))
}

#[tauri::command]
pub async fn play(app: AppHandle, st: State<'_, AppState>) -> Result<(), String> {
    let _guard = st.try_busy().ok_or("Es läuft bereits ein Vorgang.")?;
    if st.game_running() {
        return Err("Minecraft läuft bereits.".into());
    }
    let acc = auth::ensure(&st).await.map_err(err)?;
    let s = settings::load(&st);
    let (m, _offline) = pack::fetch_manifest(&st).await.map_err(err)?;
    pack::sync(&app, &st, &m).await.map_err(err)?;
    let plan = game::prepare(&app, &st, &m, &acc, &s).await.map_err(err)?;
    util::progress(&app, "Minecraft startet…", 0, 0);
    game::launch(&app, &st, plan, s.hide_on_launch)
        .await
        .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn stop_game(st: State<'_, AppState>) {
    game::stop(&st);
}

/// Prüft und lädt alle Spieldateien neu (Modpack, Libraries, Assets), ohne zu starten.
#[tauri::command]
pub async fn repair(app: AppHandle, st: State<'_, AppState>) -> Result<(), String> {
    let _guard = st.try_busy().ok_or("Es läuft bereits ein Vorgang.")?;
    if st.game_running() {
        return Err("Beende zuerst Minecraft.".into());
    }
    let _ = std::fs::remove_dir_all(st.versions_dir());
    let _ = std::fs::remove_dir_all(st.shared().join("natives"));
    let (m, _) = pack::fetch_manifest(&st).await.map_err(err)?;
    pack::sync(&app, &st, &m).await.map_err(err)?;
    let acc = auth::load(&st).unwrap_or(auth::Account {
        username: "Player".into(),
        uuid: "00000000000000000000000000000000".into(),
        mc_token: String::new(),
        mc_expires_at: 0,
        refresh_token: String::new(),
    });
    let s = settings::load(&st);
    game::prepare(&app, &st, &m, &acc, &s).await.map_err(err)?;
    Ok(())
}

// ------------------------------------------------------------------ Einstellungen

#[tauri::command]
pub fn get_settings(st: State<'_, AppState>) -> Settings {
    settings::load(&st)
}

#[tauri::command]
pub fn save_settings(st: State<'_, AppState>, settings: Settings) -> Result<(), String> {
    if !(1024..=65536).contains(&settings.ram_mb) {
        return Err("Der Arbeitsspeicher muss zwischen 1 GB und 64 GB liegen.".into());
    }
    settings::save(&st, &settings).map_err(err)
}

// ------------------------------------------------------------------ Mods

#[tauri::command]
pub fn list_mods(st: State<'_, AppState>) -> Vec<ModEntry> {
    mods::list_mods(&st)
}

#[tauri::command]
pub fn set_mod_enabled(st: State<'_, AppState>, file: String, enabled: bool) -> Result<(), String> {
    idle(&st)?;
    mods::set_mod_enabled(&st, &file, enabled).map_err(err)
}

#[tauri::command]
pub fn remove_mod(st: State<'_, AppState>, file: String) -> Result<(), String> {
    idle(&st)?;
    mods::remove_mod(&st, &file).map_err(err)
}

#[tauri::command]
pub async fn add_mods_from_disk(
    app: AppHandle,
    st: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    idle(&st)?;
    mods::add_mods_from_disk(&app, &st).map_err(err)
}

#[tauri::command]
pub async fn modrinth_search(
    st: State<'_, AppState>,
    query: String,
) -> Result<Vec<ModrinthHit>, String> {
    let mc = mc_version(&st)?;
    mods::modrinth_search(&st, &query, &mc).await.map_err(err)
}

#[tauri::command]
pub async fn modrinth_install(
    app: AppHandle,
    st: State<'_, AppState>,
    project_id: String,
) -> Result<Vec<String>, String> {
    idle(&st)?;
    let mc = mc_version(&st)?;
    mods::modrinth_install(&app, &st, &project_id, &mc)
        .await
        .map_err(err)
}

// ------------------------------------------------------------------ Resource Packs

#[tauri::command]
pub fn list_resourcepacks(st: State<'_, AppState>) -> Vec<PackEntry> {
    mods::list_resourcepacks(&st)
}

#[tauri::command]
pub fn set_resourcepack_enabled(
    st: State<'_, AppState>,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    idle(&st)?;
    mods::set_resourcepack_enabled(&st, &name, enabled).map_err(err)
}

#[tauri::command]
pub fn remove_resourcepack(st: State<'_, AppState>, name: String) -> Result<(), String> {
    idle(&st)?;
    mods::remove_resourcepack(&st, &name).map_err(err)
}

#[tauri::command]
pub async fn add_resourcepacks_from_disk(
    app: AppHandle,
    st: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    idle(&st)?;
    mods::add_resourcepacks_from_disk(&app, &st).map_err(err)
}

// ------------------------------------------------------------------ Data Packs

#[tauri::command]
pub fn list_worlds(st: State<'_, AppState>) -> Vec<String> {
    mods::list_worlds(&st)
}

#[tauri::command]
pub fn list_datapacks(st: State<'_, AppState>, world: String) -> Result<Vec<PackEntry>, String> {
    mods::list_datapacks(&st, &world).map_err(err)
}

#[tauri::command]
pub fn set_datapack_enabled(
    st: State<'_, AppState>,
    world: String,
    name: String,
    enabled: bool,
) -> Result<(), String> {
    idle(&st)?;
    mods::set_datapack_enabled(&st, &world, &name, enabled).map_err(err)
}

#[tauri::command]
pub fn remove_datapack(st: State<'_, AppState>, world: String, name: String) -> Result<(), String> {
    idle(&st)?;
    mods::remove_datapack(&st, &world, &name).map_err(err)
}

#[tauri::command]
pub async fn add_datapacks_from_disk(
    app: AppHandle,
    st: State<'_, AppState>,
    world: String,
) -> Result<Vec<String>, String> {
    idle(&st)?;
    mods::add_datapacks_from_disk(&app, &st, &world).map_err(err)
}

// ------------------------------------------------------------------ Server, Ordner, Logs

#[derive(Serialize)]
pub struct ServerReport {
    name: String,
    address: String,
    status: ServerStatus,
}

#[tauri::command]
pub async fn server_status(st: State<'_, AppState>) -> Result<Option<ServerReport>, String> {
    let Some(info) = pack::cached_manifest(&st).and_then(|m| m.server) else {
        return Ok(None);
    };
    let status = server::ping(&info.address).await;
    Ok(Some(ServerReport {
        name: info.name,
        address: info.address,
        status,
    }))
}

#[tauri::command]
pub fn open_folder(app: AppHandle, st: State<'_, AppState>, which: String) -> Result<(), String> {
    let p = match which.as_str() {
        "root" => st.root.clone(),
        "instance" => st.instance(),
        "mods" => st.mods_dir(),
        "resourcepacks" => st.resourcepacks_dir(),
        "saves" => st.saves_dir(),
        "logs" => st.instance().join("logs"),
        "crash-reports" => st.instance().join("crash-reports"),
        _ => return Err("Unbekannter Ordner".into()),
    };
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    app.opener()
        .open_path(p.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn read_log(st: State<'_, AppState>, which: String) -> Result<String, String> {
    let p = match which.as_str() {
        "game" => st.root.join("game-output.log"),
        "latest" => st.instance().join("logs").join("latest.log"),
        _ => return Err("Unbekanntes Log".into()),
    };
    let bytes = std::fs::read(&p).map_err(|_| "Noch keine Logdatei vorhanden.".to_string())?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(400);
    Ok(lines[start..].join("\n"))
}

// ------------------------------------------------------------------ Launcher-Update

#[tauri::command]
pub async fn check_launcher_update(app: AppHandle) -> Result<Option<String>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| u.version))
}

#[tauri::command]
pub async fn install_launcher_update(app: AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    if let Some(update) = updater.check().await.map_err(|e| e.to_string())? {
        let mut downloaded: u64 = 0;
        let app2 = app.clone();
        update
            .download_and_install(
                move |chunk, total| {
                    downloaded += chunk as u64;
                    let _ = app2.emit(
                        "launcher_update",
                        serde_json::json!({ "downloaded": downloaded, "total": total }),
                    );
                },
                || {},
            )
            .await
            .map_err(|e| e.to_string())?;
        app.restart();
    }
    Ok(())
}
