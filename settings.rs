use serde::{Deserialize, Serialize};

use crate::{state::AppState, util};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub ram_mb: u32,
    pub java_path: String,
    pub jvm_args: String,
    pub fullscreen: bool,
    pub width: u32,
    pub height: u32,
    pub hide_on_launch: bool,
    pub auto_update_pack: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ram_mb: 4096,
            java_path: String::new(),
            jvm_args: String::new(),
            fullscreen: false,
            width: 0,
            height: 0,
            hide_on_launch: false,
            auto_update_pack: true,
        }
    }
}

fn file(st: &AppState) -> std::path::PathBuf {
    st.root.join("settings.json")
}

pub fn load(st: &AppState) -> Settings {
    util::read_json(&file(st)).unwrap_or_else(|| Settings {
        ram_mb: st.cfg.default_ram_mb,
        ..Settings::default()
    })
}

pub fn save(st: &AppState, s: &Settings) -> anyhow::Result<()> {
    util::write_json(&file(st), s)
}
