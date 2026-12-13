use serde::Deserialize;

/// Feste Konfiguration, wird beim Kompilieren aus launcher.json eingelesen.
#[derive(Debug, Clone, Deserialize)]
pub struct LauncherConfig {
    pub pack_name: String,
    pub manifest_url: String,
    pub client_id: String,
    #[serde(default = "default_ram")]
    pub default_ram_mb: u32,
}

fn default_ram() -> u32 {
    4096
}

pub fn load() -> LauncherConfig {
    serde_json::from_str(include_str!("../launcher.json")).expect("launcher.json ist ungültig")
}
