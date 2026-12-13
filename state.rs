use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use crate::config::{self, LauncherConfig};

pub struct AppState {
    pub cfg: LauncherConfig,
    pub root: PathBuf,
    pub http: reqwest::Client,
    busy: AtomicBool,
    /// Gesetzt, solange Minecraft läuft. Ein Signal darüber beendet das Spiel.
    pub stop_tx: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

pub struct BusyGuard<'a>(&'a AtomicBool);

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl AppState {
    pub fn new(root: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(concat!("CastcrafterLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .expect("HTTP-Client konnte nicht erstellt werden");
        Self {
            cfg: config::load(),
            root,
            http,
            busy: AtomicBool::new(false),
            stop_tx: Mutex::new(None),
        }
    }

    /// Verhindert, dass zwei lange Vorgänge (Sync, Start, Reparatur) gleichzeitig laufen.
    pub fn try_busy(&self) -> Option<BusyGuard<'_>> {
        if self
            .busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            Some(BusyGuard(&self.busy))
        } else {
            None
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn game_running(&self) -> bool {
        self.stop_tx.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    // ---- Verzeichnisse ----
    pub fn instance(&self) -> PathBuf {
        self.root.join("instance")
    }
    pub fn mods_dir(&self) -> PathBuf {
        self.instance().join("mods")
    }
    pub fn resourcepacks_dir(&self) -> PathBuf {
        self.instance().join("resourcepacks")
    }
    pub fn saves_dir(&self) -> PathBuf {
        self.instance().join("saves")
    }
    pub fn shared(&self) -> PathBuf {
        self.root.join("shared")
    }
    pub fn libraries_dir(&self) -> PathBuf {
        self.shared().join("libraries")
    }
    pub fn assets_dir(&self) -> PathBuf {
        self.shared().join("assets")
    }
    pub fn versions_dir(&self) -> PathBuf {
        self.shared().join("versions")
    }
    pub fn runtime_dir(&self) -> PathBuf {
        self.root.join("runtime")
    }
}
