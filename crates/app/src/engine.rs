#[cfg(any(feature = "demo", test))]
pub use oxideshelf_core::ManualChoice;
pub use oxideshelf_core::{
    AppId, AppState, Command, Entry, Event, Offer, Paths, Screenshot, Snapshot,
};

pub enum AppEngine {
    Core(oxideshelf_core::Engine),
    #[cfg(feature = "demo")]
    Demo(demo::DemoEngine),
}

impl AppEngine {
    pub fn start(paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self::Core(oxideshelf_core::start(paths, wake))
    }

    #[cfg(feature = "demo")]
    pub fn start_demo(paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self::Demo(demo::start_demo(paths, wake))
    }

    pub fn initial(&self) -> Snapshot {
        match self {
            Self::Core(e) => e.initial(),
            #[cfg(feature = "demo")]
            Self::Demo(e) => e.initial(),
        }
    }

    pub fn send(&self, command: Command) {
        match self {
            Self::Core(e) => e.send(command),
            #[cfg(feature = "demo")]
            Self::Demo(e) => e.send(command),
        }
    }

    pub fn poll(&self) -> Vec<Event> {
        match self {
            Self::Core(e) => e.poll(),
            #[cfg(feature = "demo")]
            Self::Demo(e) => e.poll(),
        }
    }
}

#[cfg(feature = "demo")]
mod demo {
    use super::*;
    use std::sync::{Arc, Mutex};

    pub struct DemoEngine {
        initial: Snapshot,
        events: Arc<Mutex<Vec<Event>>>,
        wake: Arc<dyn Fn() + Send + Sync>,
    }

    pub fn start_demo(paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> DemoEngine {
        let base = oxideshelf_core::start(paths, Box::new(|| {})).initial();
        let (initial, initial_events) = build_demo_snapshot(base);
        DemoEngine {
            initial,
            events: Arc::new(Mutex::new(initial_events)),
            wake: Arc::from(wake),
        }
    }

    impl DemoEngine {
        pub fn initial(&self) -> Snapshot {
            self.initial.clone()
        }

        pub fn send(&self, command: Command) {
            match command {
                Command::Refresh => {
                    self.push_event(Event::Catalog(self.initial.clone()));
                }
                Command::Install { app } | Command::Update { app } => {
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
                Command::Cancel { app } | Command::Remove { app } => {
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

        pub fn poll(&self) -> Vec<Event> {
            let mut guard = self.events.lock().expect("demo event queue lock");
            std::mem::take(&mut *guard)
        }

        fn push_event(&self, event: Event) {
            self.events
                .lock()
                .expect("demo event queue lock")
                .push(event);
            (self.wake)();
        }
    }

    fn build_demo_snapshot(base: Snapshot) -> (Snapshot, Vec<Event>) {
        let mut entries = Vec::with_capacity(base.entries.len());
        let mut initial_events = vec![Event::Offline];

        for (idx, mut entry) in base.entries.into_iter().enumerate() {
            entry.icon = crate::demo_media::demo_icon_png(&entry.app.id, entry.app.category);
            match entry.app.id.as_str() {
                "wordcraft" => {
                    entry.version = Some("v0.21.0".into());
                    entry.released = Some("2026-12-10T14:20:00Z".into());
                    entry.stars = Some(1420);
                    entry.offer = Offer::Managed {
                        version: "v0.21.0".into(),
                        size: 48_400_000,
                    };
                    entry.state = AppState::Installed {
                        version: Some("v0.21.0".into()),
                        found: false,
                    };
                }
                "rusty-teams" => {
                    entry.version = Some("v0.10.1".into());
                    entry.released = Some("2026-12-14T09:15:00Z".into());
                    entry.stars = Some(980);
                    entry.offer = Offer::Managed {
                        version: "v0.10.1".into(),
                        size: 62_100_000,
                    };
                    entry.state = AppState::UpdateAvailable {
                        installed: "v0.9.4".into(),
                        available: "v0.10.1".into(),
                    };
                }
                "notecraft" => {
                    entry.version = Some("v0.0.37".into());
                    entry.released = Some("2026-12-15T18:00:00Z".into());
                    entry.stars = Some(610);
                    entry.offer = Offer::Managed {
                        version: "v0.0.37".into(),
                        size: 38_000_000,
                    };
                    entry.state = AppState::Downloading {
                        done: 24_320_000,
                        total: 38_000_000,
                    };
                }
                "deskvnc" => {
                    entry.version = Some("v0.37.6".into());
                    entry.released = Some("2026-12-12T11:45:00Z".into());
                    entry.stars = Some(830);
                    entry.offer = Offer::Managed {
                        version: "v0.37.6".into(),
                        size: 29_500_000,
                    };
                    entry.state = AppState::Checking;
                }
                "gridcraft" => {
                    entry.version = Some("v0.18.2".into());
                    entry.released = Some("2026-12-08T16:30:00Z".into());
                    entry.stars = Some(740);
                    entry.offer = Offer::Managed {
                        version: "v0.18.2".into(),
                        size: 44_200_000,
                    };
                    entry.state = AppState::Installed {
                        version: Some("v0.18.2".into()),
                        found: true,
                    };
                }
                "drivecraft" => {
                    initial_events.push(Event::Failed {
                        app: Some(AppId("drivecraft".into())),
                        message: "Checksum did not match the catalog for v0.14.0. The file was not installed. Try refreshing the catalog.".into(),
                    });
                    entry.version = Some("v0.14.0".into());
                    entry.released = Some("2026-12-11T10:00:00Z".into());
                    entry.stars = Some(515);
                    entry.offer = Offer::Managed {
                        version: "v0.14.0".into(),
                        size: 34_800_000,
                    };
                    entry.state = AppState::NotInstalled;
                    entry.problems =
                        vec!["SHA-256 digest is missing for the latest release asset.".into()];
                }
                "tetheron" => {
                    entry.version = Some("v0.4.2".into());
                    entry.released = Some("2026-12-05T08:10:00Z".into());
                    entry.stars = Some(210);
                    entry.offer = Offer::Unavailable;
                    entry.state = AppState::NotInstalled;
                }
                "paintbox" => {
                    entry.version = Some("v0.6.1".into());
                    entry.released = Some("2026-12-04T12:00:00Z".into());
                    entry.stars = Some(320);
                    entry.offer = Offer::Managed {
                        version: "v0.6.1".into(),
                        size: 19_400_000,
                    };
                    entry.state = AppState::Removing;
                }
                "mailcraft" => {
                    entry.version = Some("v0.12.0".into());
                    entry.released = Some("2026-12-09T13:20:00Z".into());
                    entry.stars = Some(490);
                    entry.offer = Offer::Manual {
                        choices: vec![
                            ManualChoice {
                                label: "AUR package".into(),
                                command: Some("yay -S mailcraft-bin".into()),
                                url: format!("https://github.com/{}/releases", entry.app.repo),
                            },
                            ManualChoice {
                                label: "Release downloads".into(),
                                command: None,
                                url: format!("https://github.com/{}/releases", entry.app.repo),
                            },
                        ],
                    };
                    entry.state = AppState::NotInstalled;
                }
                _ => {
                    if entry.version.is_none() {
                        entry.version = Some(format!("v0.{}.{}", 3 + (idx % 12), idx % 7));
                    }
                    entry.state = AppState::NotInstalled;
                }
            }
            entries.push(entry);
        }

        (
            Snapshot {
                entries,
                generated_at: "2026-12-17T12:00:00Z".into(),
                launcher: None,
            },
            initial_events,
        )
    }
}
