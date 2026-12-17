use std::{path::PathBuf, sync::Arc};

/// A validated catalog identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AppId(pub String);

/// Files owned by the launcher.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data_dir: PathBuf,
    #[allow(dead_code)] // Read by oxideshelf-core once connected
    pub cache_dir: PathBuf,
}

impl Paths {
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"));
        let cache_home = std::env::var_os("XDG_CACHE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".cache"));
        Self {
            data_dir: data_home.join("oxideshelf"),
            cache_dir: cache_home.join("oxideshelf"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Command {
    Refresh,
    Install {
        app: AppId,
    },
    Update {
        app: AppId,
    },
    Cancel {
        app: AppId,
    },
    Remove {
        app: AppId,
    },
    Open {
        app: AppId,
    },
    OpenUrl {
        url: String,
    },
    /// Loads the pictures of one app. Answered with `Event::Screenshots`.
    LoadScreenshots {
        app: AppId,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    #[allow(dead_code)] // Constructed by oxideshelf-core and demo mode
    Catalog(Snapshot),
    Offline,
    State {
        app: AppId,
        state: AppState,
    },
    Failed {
        app: Option<AppId>,
        message: String,
    },
    /// PNG files, checked for size and SHA-256.
    #[allow(dead_code)] // Constructed by oxideshelf-core
    Icons(Vec<(AppId, Arc<[u8]>)>),
    #[allow(dead_code)] // Constructed by oxideshelf-core and demo mode
    Screenshots {
        app: AppId,
        images: Vec<Screenshot>,
    },
}

#[derive(Debug, Clone)]
pub struct Screenshot {
    pub png: Arc<[u8]>,
    pub alt: String,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub generated_at: String,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub app: oxideshelf_catalog::App,
    pub version: Option<String>,
    pub released: Option<String>,
    pub stars: Option<u64>,
    pub problems: Vec<String>,
    /// PNG, 96 x 96. Built in or cached, so it is there for the first frame.
    pub icon: Option<Arc<[u8]>>,
    pub offer: Offer,
    pub state: AppState,
}

/// What the launcher can do for this app on this computer.
#[derive(Debug, Clone)]
pub enum Offer {
    /// The launcher installs it itself.
    Managed {
        #[allow(dead_code)]
        version: String,
        size: u64,
    },
    /// The launcher shows commands or pages, and the person installs it.
    Manual { choices: Vec<ManualChoice> },
    /// No build for this processor.
    Unavailable,
}

#[derive(Debug, Clone)]
pub struct ManualChoice {
    pub label: String,
    pub command: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Constructed by oxideshelf-core and demo mode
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

pub use mock::{start, Engine};

#[cfg(feature = "demo")]
pub use mock::start_demo;

mod mock {
    use super::*;
    use oxideshelf_catalog::{Arch, InstallKind};
    use std::sync::{Arc, Mutex};

    include!(concat!(env!("OUT_DIR"), "/builtin_catalog.rs"));

    pub struct Engine {
        initial: Snapshot,
        events: Arc<Mutex<Vec<Event>>>,
        wake: Arc<dyn Fn() + Send + Sync>,
        #[cfg(feature = "demo")]
        demo_mode: bool,
    }

    pub fn start(_paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Engine {
        let initial = build_builtin_snapshot();
        Engine {
            initial,
            events: Arc::new(Mutex::new(Vec::new())),
            wake: Arc::from(wake),
            #[cfg(feature = "demo")]
            demo_mode: false,
        }
    }

    #[cfg(feature = "demo")]
    pub fn start_demo(_paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Engine {
        let (initial, initial_events) = build_demo_snapshot();
        Engine {
            initial,
            events: Arc::new(Mutex::new(initial_events)),
            wake: Arc::from(wake),
            demo_mode: true,
        }
    }

    impl Engine {
        pub fn initial(&self) -> Snapshot {
            self.initial.clone()
        }

        pub fn send(&self, command: Command) {
            #[cfg(feature = "demo")]
            if self.demo_mode {
                self.handle_demo_command(command);
                return;
            }
            self.handle_stub_command(command);
        }

        pub fn poll(&self) -> Vec<Event> {
            let mut guard = self.events.lock().expect("event queue lock");
            std::mem::take(&mut *guard)
        }

        fn push_event(&self, event: Event) {
            self.events.lock().expect("event queue lock").push(event);
            (self.wake)();
        }

        fn handle_stub_command(&self, command: Command) {
            match command {
                Command::Refresh => {
                    self.push_event(Event::Offline);
                }
                Command::Install { app } | Command::Update { app } => {
                    self.push_event(Event::Failed {
                        app: Some(app),
                        message: "Installer core is not connected yet. Check back after the core branch is merged.".into(),
                    });
                }
                Command::Cancel { app } => {
                    self.push_event(Event::State {
                        app,
                        state: AppState::NotInstalled,
                    });
                }
                Command::Remove { app } => {
                    self.push_event(Event::State {
                        app,
                        state: AppState::NotInstalled,
                    });
                }
                Command::Open { app } => {
                    self.push_event(Event::Failed {
                        app: Some(app),
                        message: "Opening apps requires the core engine.".into(),
                    });
                }
                Command::OpenUrl { url } => {
                    let _ = url;
                }
                Command::LoadScreenshots { app } => {
                    self.push_event(Event::Screenshots {
                        app,
                        images: Vec::new(),
                    });
                }
            }
        }

        #[cfg(feature = "demo")]
        fn handle_demo_command(&self, command: Command) {
            match command {
                Command::Refresh => {
                    let (snap, _) = build_demo_snapshot();
                    self.push_event(Event::Catalog(snap));
                }
                Command::Install { app } => {
                    let version = self
                        .initial
                        .entries
                        .iter()
                        .find(|e| e.app.id == app.0)
                        .and_then(|e| e.version.clone())
                        .or_else(|| Some("v1.0.0".into()));
                    self.push_event(Event::State {
                        app,
                        state: AppState::Installed {
                            version,
                            found: false,
                        },
                    });
                }
                Command::Update { app } => {
                    let version = self
                        .initial
                        .entries
                        .iter()
                        .find(|e| e.app.id == app.0)
                        .and_then(|e| e.version.clone())
                        .or_else(|| Some("v1.0.0".into()));
                    self.push_event(Event::State {
                        app,
                        state: AppState::Installed {
                            version,
                            found: false,
                        },
                    });
                }
                Command::Cancel { app } => {
                    self.push_event(Event::State {
                        app,
                        state: AppState::NotInstalled,
                    });
                }
                Command::Remove { app } => {
                    self.push_event(Event::State {
                        app,
                        state: AppState::NotInstalled,
                    });
                }
                Command::Open { .. } | Command::OpenUrl { .. } => {}
                Command::LoadScreenshots { app } => {
                    let images = self
                        .initial
                        .entries
                        .iter()
                        .find(|e| e.app.id == app.0)
                        .map(|e| {
                            crate::demo_media::demo_screenshots(
                                &e.app.id,
                                &e.app.name,
                                e.app.category,
                            )
                        })
                        .unwrap_or_default();
                    self.push_event(Event::Screenshots { app, images });
                }
            }
        }
    }

    fn current_arch() -> Arch {
        match std::env::consts::ARCH {
            "aarch64" => Arch::Aarch64,
            _ => Arch::X86_64,
        }
    }

    fn offer_for_app(app: &oxideshelf_catalog::App, version: Option<&str>) -> Offer {
        let host = current_arch();
        let has_managed = app
            .install
            .iter()
            .any(|i| i.kind == InstallKind::Appimage && (i.arch == host || i.arch == Arch::Any));
        if has_managed {
            if let Some(v) = version {
                return Offer::Managed {
                    version: v.to_string(),
                    size: 0,
                };
            }
        }

        let mut choices = Vec::new();
        for ins in &app.install {
            if ins.arch != host && ins.arch != Arch::Any {
                continue;
            }
            match ins.kind {
                InstallKind::Aur => {
                    if let Some(pkg) = &ins.package {
                        choices.push(ManualChoice {
                            label: "AUR package".into(),
                            command: Some(format!("yay -S {pkg}")),
                            url: format!("https://aur.archlinux.org/packages/{pkg}"),
                        });
                    }
                }
                InstallKind::Flathub => {
                    if let Some(pkg) = &ins.package {
                        choices.push(ManualChoice {
                            label: "Flathub".into(),
                            command: Some(format!("flatpak install flathub {pkg}")),
                            url: format!("https://flathub.org/apps/{pkg}"),
                        });
                    }
                }
                _ => {
                    choices.push(ManualChoice {
                        label: ins.kind.label().into(),
                        command: None,
                        url: format!("https://github.com/{}/releases", app.repo),
                    });
                }
            }
        }

        if choices.is_empty() {
            Offer::Unavailable
        } else {
            Offer::Manual { choices }
        }
    }

    fn build_builtin_snapshot() -> Snapshot {
        let entries = builtin_apps()
            .into_iter()
            .map(|app| {
                let offer = offer_for_app(&app, None);
                Entry {
                    app,
                    version: None,
                    released: None,
                    stars: None,
                    problems: Vec::new(),
                    icon: None,
                    offer,
                    state: AppState::NotInstalled,
                }
            })
            .collect();
        Snapshot {
            entries,
            generated_at: "2026-12-17T00:00:00Z".into(),
        }
    }

    /// Demo catalog covering every UI state for screenshots and tests.
    #[cfg(feature = "demo")]
    fn build_demo_snapshot() -> (Snapshot, Vec<Event>) {
        let apps = builtin_apps();
        let mut entries = Vec::with_capacity(apps.len());
        let mut initial_events = vec![Event::Offline];

        for (idx, app) in apps.into_iter().enumerate() {
            let (version, released, stars, offer, state, problems) = match app.id.as_str() {
                // Installed via Oxideshelf (managed)
                "wordcraft" => (
                    Some("v0.21.0".into()),
                    Some("2026-12-10T14:20:00Z".into()),
                    Some(1420),
                    Offer::Managed {
                        version: "v0.21.0".into(),
                        size: 48_400_000,
                    },
                    AppState::Installed {
                        version: Some("v0.21.0".into()),
                        found: false,
                    },
                    Vec::new(),
                ),
                // Update available
                "rusty-teams" => (
                    Some("v0.10.1".into()),
                    Some("2026-12-14T09:15:00Z".into()),
                    Some(980),
                    Offer::Managed {
                        version: "v0.10.1".into(),
                        size: 62_100_000,
                    },
                    AppState::UpdateAvailable {
                        installed: "v0.9.4".into(),
                        available: "v0.10.1".into(),
                    },
                    Vec::new(),
                ),
                // Downloading in progress (64%)
                "notecraft" => (
                    Some("v0.0.37".into()),
                    Some("2026-12-15T18:00:00Z".into()),
                    Some(610),
                    Offer::Managed {
                        version: "v0.0.37".into(),
                        size: 38_000_000,
                    },
                    AppState::Downloading {
                        done: 24_320_000,
                        total: 38_000_000,
                    },
                    Vec::new(),
                ),
                // Checking SHA-256
                "deskvnc" => (
                    Some("v0.37.6".into()),
                    Some("2026-12-12T11:45:00Z".into()),
                    Some(830),
                    Offer::Managed {
                        version: "v0.37.6".into(),
                        size: 29_500_000,
                    },
                    AppState::Checking,
                    Vec::new(),
                ),
                // Installed outside Oxideshelf (found on system)
                "gridcraft" => (
                    Some("v0.18.2".into()),
                    Some("2026-12-08T16:30:00Z".into()),
                    Some(740),
                    Offer::Managed {
                        version: "v0.18.2".into(),
                        size: 44_200_000,
                    },
                    AppState::Installed {
                        version: Some("v0.18.2".into()),
                        found: true,
                    },
                    Vec::new(),
                ),
                // Failed install / verification error
                "drivecraft" => {
                    initial_events.push(Event::Failed {
                        app: Some(AppId("drivecraft".into())),
                        message: "Checksum did not match the catalog for v0.14.0. The file was not installed. Try refreshing the catalog.".into(),
                    });
                    (
                        Some("v0.14.0".into()),
                        Some("2026-12-11T10:00:00Z".into()),
                        Some(515),
                        Offer::Managed {
                            version: "v0.14.0".into(),
                            size: 34_800_000,
                        },
                        AppState::NotInstalled,
                        vec!["SHA-256 digest is missing for the latest release asset.".into()],
                    )
                }
                // Unavailable (no build for this processor)
                "tetheron" => (
                    Some("v0.4.2".into()),
                    Some("2026-12-05T08:10:00Z".into()),
                    Some(210),
                    Offer::Unavailable,
                    AppState::NotInstalled,
                    Vec::new(),
                ),
                // Removing in progress
                "paintbox" => (
                    Some("v0.6.1".into()),
                    Some("2026-12-04T12:00:00Z".into()),
                    Some(320),
                    Offer::Managed {
                        version: "v0.6.1".into(),
                        size: 19_400_000,
                    },
                    AppState::Removing,
                    Vec::new(),
                ),
                // Manual install choices (AUR / DEB / Flatpak)
                "mailcraft" => (
                    Some("v0.12.0".into()),
                    Some("2026-12-09T13:20:00Z".into()),
                    Some(490),
                    Offer::Manual {
                        choices: vec![
                            ManualChoice {
                                label: "AUR package".into(),
                                command: Some("yay -S mailcraft-bin".into()),
                                url: format!("https://github.com/{}/releases", app.repo),
                            },
                            ManualChoice {
                                label: "Release downloads".into(),
                                command: None,
                                url: format!("https://github.com/{}/releases", app.repo),
                            },
                        ],
                    },
                    AppState::NotInstalled,
                    Vec::new(),
                ),
                // Remaining apps: realistic NotInstalled managed or manual offers
                _ => {
                    let ver = format!("v0.{}.{}", 3 + (idx % 12), idx % 7);
                    let host = current_arch();
                    let has_appimage = app.install.iter().any(|i| {
                        i.kind == InstallKind::Appimage && (i.arch == host || i.arch == Arch::Any)
                    });
                    let offer = if has_appimage {
                        Offer::Managed {
                            version: ver.clone(),
                            size: 22_000_000 + (idx as u64) * 3_100_000,
                        }
                    } else {
                        offer_for_app(&app, Some(&ver))
                    };
                    (
                        Some(ver),
                        Some("2026-12-07T15:00:00Z".into()),
                        Some(120 + (idx as u64) * 43),
                        offer,
                        AppState::NotInstalled,
                        Vec::new(),
                    )
                }
            };

            let icon = crate::demo_media::demo_icon_png(&app.id, app.category);
            entries.push(Entry {
                app,
                version,
                released,
                stars,
                problems,
                icon,
                offer,
                state,
            });
        }

        (
            Snapshot {
                entries,
                generated_at: "2026-12-17T12:00:00Z".into(),
            },
            initial_events,
        )
    }
}
