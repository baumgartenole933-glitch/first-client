#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod commands;
mod config;
mod game;
mod mods;
mod pack;
mod server;
mod settings;
mod state;
mod util;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let root = app.path().app_data_dir()?;
            std::fs::create_dir_all(&root)?;
            app.manage(state::AppState::new(root));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::login,
            commands::logout,
            commands::pack_info,
            commands::sync_pack,
            commands::play,
            commands::stop_game,
            commands::repair,
            commands::get_settings,
            commands::save_settings,
            commands::list_mods,
            commands::set_mod_enabled,
            commands::remove_mod,
            commands::add_mods_from_disk,
            commands::modrinth_search,
            commands::modrinth_install,
            commands::list_resourcepacks,
            commands::set_resourcepack_enabled,
            commands::remove_resourcepack,
            commands::add_resourcepacks_from_disk,
            commands::list_worlds,
            commands::list_datapacks,
            commands::set_datapack_enabled,
            commands::remove_datapack,
            commands::add_datapacks_from_disk,
            commands::server_status,
            commands::open_folder,
            commands::read_log,
            commands::check_launcher_update,
            commands::install_launcher_update,
        ])
        .run(tauri::generate_context!())
        .expect("Fehler beim Starten des Launchers");
}
