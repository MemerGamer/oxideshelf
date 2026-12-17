use oxideshelf_catalog::App;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::mpsc};

/// A validated catalog identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AppId(pub String);

/// Files owned by the launcher.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

/// Starts the workers. Returns at once. `wake` is called after each event, from any thread.
pub fn start(_paths: Paths, _wake: Box<dyn Fn() + Send + Sync>) -> Engine {
    let (commands, _receiver) = mpsc::channel();
    let (_events, event_receiver) = mpsc::channel();
    Engine {
        commands,
        events: event_receiver,
        initial: Snapshot {
            entries: Vec::new(),
            generated_at: String::new(),
        },
    }
}

pub struct Engine {
    commands: mpsc::Sender<Command>,
    events: mpsc::Receiver<Event>,
    initial: Snapshot,
}
impl Engine {
    /// State known right now: the cached or built-in catalog and the installed apps.
    pub fn initial(&self) -> Snapshot {
        self.initial.clone()
    }
    /// Never blocks.
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
    /// Events since the last call. Never blocks.
    pub fn poll(&self) -> Vec<Event> {
        self.events.try_iter().collect()
    }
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
}

#[derive(Debug, Clone)]
pub enum Event {
    Catalog(Snapshot),
    Offline,
    State { app: AppId, state: AppState },
    Failed { app: Option<AppId>, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub app: App,
    pub version: Option<String>,
    pub released: Option<String>,
    pub stars: Option<u64>,
    pub problems: Vec<String>,
    pub offer: Offer,
    pub state: AppState,
}

/// What the launcher can do for this app on this computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Offer {
    /// The launcher installs it itself.
    Managed { version: String, size: u64 },
    /// The launcher shows commands or pages, and the person installs it.
    Manual { choices: Vec<ManualChoice> },
    /// No build for this processor.
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManualChoice {
    pub label: String,
    pub command: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
