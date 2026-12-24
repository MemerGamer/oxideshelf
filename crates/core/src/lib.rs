use oxideshelf_catalog::App;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

mod catalog;
mod engine;
mod launcher;
/// Installing `.app` folders. Compiled on macOS and, for tests, on other Unix systems.
#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;
mod media;
mod network;
mod platform;
mod store;
/// Reading `.zip` release files safely. It does not depend on the system.
#[cfg(any(target_os = "macos", windows, test))]
mod zipcheck;

pub use engine::start;
pub use launcher::{compare as compare_versions, is_update, LauncherRelease};

/// A validated catalog identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AppId(pub String);
impl AppId {
    pub fn is_valid(&self) -> bool {
        !self.0.is_empty()
            && self.0.len() <= 100
            && self
                .0
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    }
}

/// The base folders for data and cache. The core adds its own folder (`oxideshelf`) below each.
/// On Linux they are the XDG directories.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}
impl Paths {
    /// The folder of the launcher below `data_dir`: its record, locks and window position.
    pub fn data_root(&self) -> PathBuf {
        self.data_dir.join(platform::DIR_NAME)
    }
    /// The folder for the apps that the launcher installs.
    pub fn apps_dir(&self) -> PathBuf {
        platform::apps_dir(self)
    }
}

/// The folders of this system for the current person's account.
pub fn default_paths() -> Paths {
    platform::default_paths()
}

/// A checked PNG supplied by the catalog.
#[derive(Debug, Clone)]
pub struct Screenshot {
    pub png: Arc<[u8]>,
    pub alt: String,
}

pub struct Engine {
    pub(crate) commands: std::sync::mpsc::Sender<engine::DispatchMessage>,
    pub(crate) events: std::sync::Mutex<std::sync::mpsc::Receiver<Event>>,
    pub(crate) initial: Snapshot,
}

#[derive(Debug, Clone)]
pub enum Command {
    Refresh,
    Install { app: AppId },
    Update { app: AppId },
    Cancel { app: AppId },
    Remove { app: AppId },
    Open { app: AppId },
    OpenUrl { url: String },
    LoadScreenshots { app: AppId },
}

#[derive(Debug, Clone)]
pub enum Event {
    Catalog(Snapshot),
    Offline,
    State { app: AppId, state: AppState },
    Failed { app: Option<AppId>, message: String },
    Icons(Vec<(AppId, Arc<[u8]>)>),
    Screenshots { app: AppId, images: Vec<Screenshot> },
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub generated_at: String,
    /// The newest stable Oxideshelf release the catalog names. `None` for a catalog without one.
    pub launcher: Option<LauncherRelease>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub app: App,
    pub icon: Option<Arc<[u8]>>,
    pub version: Option<String>,
    pub released: Option<String>,
    pub stars: Option<u64>,
    pub problems: Vec<String>,
    pub offer: Offer,
    pub state: AppState,
}

/// What the launcher can do for this app on this computer.
#[derive(Debug, Clone)]
pub enum Offer {
    /// The launcher installs it itself.
    Managed { version: String, size: u64 },
    /// The launcher shows commands or pages, and the person installs it.
    Manual { choices: Vec<ManualChoice> },
    /// No build for this processor.
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct ManualChoice {
    pub label: String,
    /// Text to copy: a command, or the name of an AUR package.
    pub command: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone)]
pub enum AppState {
    NotInstalled,
    /// `found`: installed another way (a system package or Flatpak). The launcher can open it, but does not change it.
    Installed {
        version: Option<String>,
        found: bool,
    },
    UpdateAvailable {
        installed: String,
        available: String,
    },
    Downloading {
        done: u64,
        total: u64,
    },
    Checking,
    Removing,
}
