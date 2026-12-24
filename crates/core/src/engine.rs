use crate::{
    catalog::{Catalog, CatalogApp, ReleaseAsset, MAX_CATALOG_BYTES, NEWER_FORMAT, UNREADABLE},
    network::{self, NetworkConfig},
    platform::{self, SystemLocations},
    store::{self, InstalledRecord, Store},
    AppId, AppState, Command, Engine, Event, Paths, Snapshot,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

// Windows installs portable apps. Its steps are in `windows.rs`, which tests build everywhere.
#[cfg(any(windows, test))]
mod windows;
#[cfg(windows)]
use windows as windows_flow;
/// Other systems never reach the Windows steps.
#[cfg(not(windows))]
mod windows_flow {
    use super::*;
    const NEVER: &str = "This system does not use the Windows steps";
    pub(super) fn install(
        _: &Shared,
        _: &AppId,
        _: &AtomicBool,
        _: bool,
        _: &ureq::Agent,
    ) -> Result<InstalledRecord, String> {
        Err(NEVER.into())
    }
    pub(super) fn remove(_: &Shared, _: &AppId) -> Result<(), String> {
        Err(NEVER.into())
    }
    pub(super) fn download_size(_: &CatalogApp) -> Option<u64> {
        None
    }
}

pub(crate) enum DispatchMessage {
    Command(Command),
    InstallDone(AppId),
    Shutdown,
}

struct Shared {
    store: Store,
    data_home: PathBuf,
    cache_home: PathBuf,
    locations: SystemLocations,
    network: NetworkConfig,
    agent: ureq::Agent,
    catalog: Mutex<Catalog>,
    icons: Mutex<BTreeMap<String, std::sync::Arc<[u8]>>>,
    records: Mutex<BTreeMap<String, InstalledRecord>>,
    found: Mutex<BTreeMap<String, Option<String>>>,
    /// States of running or queued file operations. They win over the catalog state.
    busy: Mutex<BTreeMap<String, AppState>>,
    /// Downloads of apps.
    transfers: TransferGate,
    /// The catalog, icons and screenshots. They do not wait for the downloads.
    requests: TransferGate,
    warming_icons: AtomicBool,
    warm_icons_again: AtomicBool,
    events: mpsc::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
const MAX_ACTIVE_DOWNLOADS: usize = 2;

struct TransferGate {
    active: Mutex<usize>,
    changed: std::sync::Condvar,
}
impl TransferGate {
    fn new() -> Self {
        Self {
            active: Mutex::new(0),
            changed: std::sync::Condvar::new(),
        }
    }
    fn acquire(&self, cancel: Option<&AtomicBool>) -> Result<TransferPermit<'_>, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "The network worker is unavailable")?;
        loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(
                    "The download was canceled; the previous version is still available".into(),
                );
            }
            if *active < MAX_ACTIVE_DOWNLOADS {
                *active += 1;
                return Ok(TransferPermit { gate: self });
            }
            active = self
                .changed
                .wait(active)
                .map_err(|_| "The network worker is unavailable")?;
        }
    }
    fn notify_all(&self) {
        let _guard = self.active.lock();
        self.changed.notify_all();
    }
}
struct TransferPermit<'a> {
    gate: &'a TransferGate,
}
impl Drop for TransferPermit<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.gate.active.lock() {
            *active = active.saturating_sub(1);
            self.gate.changed.notify_one();
        }
    }
}

/// Starts the workers. Returns at once. `wake` is called after each event, from any thread.
pub fn start(paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Engine {
    start_with_network(paths, wake, NetworkConfig::default())
}

fn start_with_network(
    paths: Paths,
    wake: Box<dyn Fn() + Send + Sync>,
    network: NetworkConfig,
) -> Engine {
    let store = Store::new(&paths.data_dir);
    let records_result = store.read();
    let records = records_result.clone().unwrap_or_default();
    let cache_path = paths
        .cache_dir
        .join(platform::DIR_NAME)
        .join("catalog.json");
    let catalog = load_startup_catalog(&cache_path, &built_in_catalog());
    let mut icons = crate::media::load_icons(&paths.cache_dir, &catalog);
    crate::media::load_installed_icons(&store, &records, &mut icons);
    let initial = catalog.snapshot(&records, &BTreeMap::new(), &icons);
    let (commands, receiver) = mpsc::channel();
    let (events, event_receiver) = mpsc::channel();
    let shared = Arc::new(Shared {
        store,
        data_home: paths.data_dir.clone(),
        cache_home: paths.cache_dir.clone(),
        locations: SystemLocations::for_data_dir(&paths.data_dir),
        network,
        agent: network::agent(),
        catalog: Mutex::new(catalog),
        icons: Mutex::new(icons),
        records: Mutex::new(records),
        found: Mutex::new(BTreeMap::new()),
        busy: Mutex::new(BTreeMap::new()),
        transfers: TransferGate::new(),
        requests: TransferGate::new(),
        warming_icons: AtomicBool::new(false),
        warm_icons_again: AtomicBool::new(false),
        events,
        wake: Arc::from(wake),
    });
    let worker_shared = shared.clone();
    let worker_commands = commands.clone();
    thread::spawn(move || {
        dispatch(
            worker_shared,
            receiver,
            worker_commands,
            records_result.err(),
        )
    });
    Engine {
        commands,
        events: Mutex::new(event_receiver),
        initial,
    }
}

/// `assets/catalog.json`. `build.rs` stores it compressed, which takes a quarter of the space.
fn built_in_catalog() -> Vec<u8> {
    let packed: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/catalog.json.z"));
    let mut json = Vec::new();
    // The bytes are part of the program. If they are damaged, the catalog counts as missing.
    let read = flate2::read::ZlibDecoder::new(packed).read_to_end(&mut json);
    if read.is_err() {
        json.clear();
    }
    json
}

fn load_startup_catalog(cache_path: &Path, builtin_bytes: &[u8]) -> Catalog {
    let cached = read_catalog(cache_path).ok();
    let builtin_at = crate::catalog::peek_generated_at(builtin_bytes);
    match (cached, builtin_at) {
        (Some(cached), Some(builtin_time)) => {
            let cached_time = chrono::DateTime::parse_from_rfc3339(&cached.generated_at).ok();
            if cached_time.is_some_and(|time| time >= builtin_time) {
                return cached;
            }
            Catalog::parse(builtin_bytes).unwrap_or(cached)
        }
        (Some(cached), None) => cached,
        (None, _) => Catalog::parse(builtin_bytes).unwrap_or_else(|_| Catalog {
            generated_at: String::new(),
            launcher: None,
            apps: Vec::new(),
        }),
    }
}

fn read_catalog(path: &Path) -> Result<Catalog, String> {
    let meta = fs::metadata(path).map_err(|_| "There is no cached catalog")?;
    if meta.len() > MAX_CATALOG_BYTES as u64 {
        return Err("The cached catalog is too large".into());
    }
    let bytes = fs::read(path).map_err(|_| "The cached catalog could not be read")?;
    Catalog::parse(&bytes)
}

impl Engine {
    /// State known right now: the cached or built-in catalog and the installed apps.
    pub fn initial(&self) -> Snapshot {
        self.initial.clone()
    }
    /// Never blocks.
    pub fn send(&self, command: Command) {
        let _ = self.commands.send(DispatchMessage::Command(command));
    }
    /// Events since the last call. Never blocks.
    pub fn poll(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.commands.send(DispatchMessage::Shutdown);
    }
}

fn notify(shared: &Shared, event: Event) {
    let _ = shared.events.send(event);
    (shared.wake)();
}
fn fail(shared: &Shared, app: Option<AppId>, message: impl AsRef<str>) {
    notify(
        shared,
        Event::Failed {
            app,
            message: sentence(message.as_ref()),
        },
    );
}
fn sentence(message: &str) -> String {
    let compact = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.ends_with(['.', '!', '?']) {
        compact
    } else {
        format!("{compact}.")
    }
}

fn dispatch(
    shared: Arc<Shared>,
    receiver: mpsc::Receiver<DispatchMessage>,
    tx: mpsc::Sender<DispatchMessage>,
    startup_error: Option<String>,
) {
    if let Some(error) = startup_error {
        fail(&shared, None, error);
    }
    match shared.store.recover() {
        Ok(failures) => {
            for (app, error) in failures {
                fail(&shared, Some(app), error);
            }
        }
        Err(error) => fail(&shared, None, error),
    }
    #[cfg(target_os = "macos")]
    {
        for (app, error) in macos::recover(&shared) {
            fail(&shared, app, error);
        }
    }
    if let Ok(records) = shared.store.read() {
        if let Ok(mut state) = shared.records.lock() {
            *state = records;
        }
    }
    #[cfg(target_os = "linux")]
    tidy_apps(&shared);
    let found = shared
        .catalog
        .lock()
        .map(|catalog| {
            catalog
                .apps
                .iter()
                .filter_map(|app| {
                    platform::find_external(app, &shared.locations)
                        .map(|version| (app.app.id.clone(), version))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Ok(mut state) = shared.found.lock() {
        *state = found;
    }
    publish_catalog(&shared);
    spawn_warm_icons(&shared);
    let mut active: HashMap<AppId, (Arc<AtomicBool>, ureq::Agent)> = HashMap::new();
    let mut pending = VecDeque::new();
    loop {
        while active.len() < MAX_ACTIVE_DOWNLOADS {
            let Some(command) = pending.pop_front() else {
                break;
            };
            let id = action_id(&command).expect("only download actions are queued");
            if active.contains_key(&id) {
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let agent = network::download_agent();
            active.insert(id.clone(), (cancel.clone(), agent.clone()));
            let worker = shared.clone();
            let done_tx = tx.clone();
            thread::spawn(move || {
                struct FinishGuard {
                    id: AppId,
                    tx: mpsc::Sender<DispatchMessage>,
                }
                impl Drop for FinishGuard {
                    fn drop(&mut self) {
                        let _ = self.tx.send(DispatchMessage::InstallDone(self.id.clone()));
                    }
                }
                let _finish = FinishGuard {
                    id: id.clone(),
                    tx: done_tx,
                };
                let updating = matches!(command, Command::Update { .. });
                run_install(&worker, &id, cancel, updating, agent);
            });
        }
        match receiver.recv() {
            Ok(DispatchMessage::InstallDone(id)) => {
                active.remove(&id);
            }
            Ok(DispatchMessage::Shutdown) | Err(_) => break,
            Ok(DispatchMessage::Command(Command::Cancel { app })) => {
                if let Some((cancel, agent)) = active.get(&app) {
                    cancel.store(true, Ordering::Release);
                    shared.transfers.notify_all();
                    agent.clone().shutdown();
                } else if let Some(pos) = pending
                    .iter()
                    .position(|cmd| action_id(cmd).as_ref() == Some(&app))
                {
                    pending.remove(pos);
                    clear_busy(&shared, &app);
                }
            }
            Ok(DispatchMessage::Command(
                command @ (Command::Install { .. } | Command::Update { .. }),
            )) => {
                let id = action_id(&command).expect("install action id");
                if !id.is_valid() {
                    fail(
                        &shared,
                        Some(id),
                        "The app id is invalid; refresh the catalog and try again",
                    );
                } else if active.contains_key(&id)
                    || pending
                        .iter()
                        .any(|cmd| action_id(cmd).as_ref() == Some(&id))
                {
                    fail(
                        &shared,
                        Some(id),
                        "This app already has a file operation in progress; wait for it to finish",
                    );
                } else {
                    let total = download_size(&shared, &id);
                    set_busy(&shared, &id, AppState::Downloading { done: 0, total });
                    pending.push_back(command);
                }
            }
            Ok(DispatchMessage::Command(Command::Refresh)) => {
                let worker = shared.clone();
                thread::spawn(move || {
                    if refresh(&worker) {
                        spawn_warm_icons(&worker);
                    }
                });
            }
            Ok(DispatchMessage::Command(Command::Remove { app })) => {
                if active.contains_key(&app)
                    || pending
                        .iter()
                        .any(|cmd| action_id(cmd).as_ref() == Some(&app))
                {
                    fail(
                        &shared,
                        Some(app),
                        "This app already has a file operation in progress; wait for it to finish",
                    );
                } else {
                    let worker = shared.clone();
                    thread::spawn(move || remove(&worker, app));
                }
            }
            Ok(DispatchMessage::Command(Command::Open { app })) => {
                // The system checks a downloaded app first, or starts one from a package. Both
                // can take a moment.
                let worker = shared.clone();
                thread::spawn(move || open(&worker, app));
            }
            Ok(DispatchMessage::Command(Command::OpenUrl { url })) => open_url(&shared, &url),
            Ok(DispatchMessage::Command(Command::LoadScreenshots { app })) => {
                let worker = shared.clone();
                thread::spawn(move || load_screenshots(&worker, app));
            }
        }
    }
}
/// Clears what the apps left unpacked, and renews the menu entries that need it. An app that
/// another launcher works on is left alone.
#[cfg(target_os = "linux")]
fn tidy_apps(shared: &Shared) {
    let fuse = platform::fuse_available();
    let folders = fs::read_dir(shared.store.apps_dir()).into_iter().flatten();
    for folder in folders.flatten() {
        let id = AppId(folder.file_name().to_string_lossy().into_owned());
        if !id.is_valid() || !folder.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let Ok(Some(_app_lock)) = shared.store.try_acquire_app_lock(&id) else {
            continue;
        };
        let Ok(records) = shared.store.read() else {
            return;
        };
        let installed = records.contains_key(&id.0);
        platform::clear_unpacked(&folder.path(), !installed);
        if installed {
            let program = folder.path().join("app.AppImage");
            platform::renew_menu_entry(&shared.data_home, &id, &program, fuse);
        } else {
            let _ = fs::remove_dir(folder.path());
        }
    }
}

fn action_id(command: &Command) -> Option<AppId> {
    match command {
        Command::Install { app } | Command::Update { app } => Some(app.clone()),
        _ => None,
    }
}

fn publish_catalog(shared: &Shared) {
    let Ok(catalog) = shared.catalog.lock() else {
        return;
    };
    let Ok(records) = shared.records.lock() else {
        return;
    };
    let Ok(found) = shared.found.lock() else {
        return;
    };
    let Ok(icons) = shared.icons.lock() else {
        return;
    };
    // Held until the event is sent, so an older snapshot can not follow a newer state.
    let Ok(busy) = shared.busy.lock() else {
        return;
    };
    let mut snapshot = catalog.snapshot(&records, &found, &icons);
    for entry in &mut snapshot.entries {
        if let Some(state) = busy.get(&entry.app.id) {
            entry.state = state.clone();
        }
    }
    notify(shared, Event::Catalog(snapshot));
}

/// Shows a running or queued file operation.
fn set_busy(shared: &Shared, app: &AppId, state: AppState) {
    if let Ok(mut busy) = shared.busy.lock() {
        busy.insert(app.0.clone(), state.clone());
        notify(
            shared,
            Event::State {
                app: app.clone(),
                state,
            },
        );
    }
}

/// Reads the record again. Another launcher can have changed it.
fn reload_records(shared: &Shared) {
    if let Ok(records) = shared.store.read() {
        if let Ok(mut state) = shared.records.lock() {
            *state = records;
        }
    }
}

/// Ends a file operation and shows the state from the records and the catalog.
fn clear_busy(shared: &Shared, app: &AppId) {
    reload_records(shared);
    let state = resting_state(shared, app);
    if let Ok(mut busy) = shared.busy.lock() {
        busy.remove(&app.0);
        notify(
            shared,
            Event::State {
                app: app.clone(),
                state,
            },
        );
    }
}

fn resting_state(shared: &Shared, app: &AppId) -> AppState {
    let (Ok(catalog), Ok(records), Ok(found)) = (
        shared.catalog.lock(),
        shared.records.lock(),
        shared.found.lock(),
    ) else {
        return AppState::NotInstalled;
    };
    catalog
        .snapshot(&records, &found, &BTreeMap::new())
        .entries
        .into_iter()
        .find(|entry| entry.app.id == app.0)
        .map_or(AppState::NotInstalled, |entry| entry.state)
}

fn download_size(shared: &Shared, app: &AppId) -> u64 {
    let Ok(catalog) = shared.catalog.lock() else {
        return 0;
    };
    catalog
        .apps
        .iter()
        .find(|source| source.app.id == app.0)
        .and_then(|source| {
            if cfg!(windows) {
                return windows_flow::download_size(source);
            }
            if platform::BUNDLES {
                let (_, asset, _) =
                    crate::catalog::find_bundle_asset(source, platform::host_arch())?;
                return Some(asset.size);
            }
            let (index, _) =
                crate::catalog::find_appimage_choice(source, crate::catalog::native_arch())?;
            source.assets.get(index)?.as_ref().map(|asset| asset.size)
        })
        .unwrap_or(0)
}

fn spawn_warm_icons(shared: &Arc<Shared>) {
    shared.warm_icons_again.store(true, Ordering::Release);
    if shared
        .warming_icons
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let worker = shared.clone();
        thread::spawn(move || loop {
            worker.warm_icons_again.store(false, Ordering::Release);
            warm_icons(&worker);
            if !worker.warm_icons_again.load(Ordering::Acquire) {
                worker.warming_icons.store(false, Ordering::Release);
                if !worker.warm_icons_again.load(Ordering::Acquire) {
                    break;
                }
                if worker
                    .warming_icons
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    break;
                }
            }
        });
    }
}

fn warm_icons(shared: &Shared) {
    let catalog = match shared.catalog.lock() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return,
    };
    let mut loaded = Vec::new();
    for app in &catalog.apps {
        let Some(picture) = &app.icon else { continue };
        if shared
            .icons
            .lock()
            .ok()
            .is_some_and(|icons| icons.contains_key(&app.app.id))
        {
            continue;
        }
        let id = AppId(app.app.id.clone());
        let result = shared.requests.acquire(None).and_then(|_permit| {
            crate::media::fetch_icon(
                &shared.agent,
                &shared.network,
                &shared.cache_home,
                &id,
                picture,
                &shared.store,
            )
        });
        if let Ok(bytes) = result {
            if let Ok(mut icons) = shared.icons.lock() {
                icons.insert(id.0.clone(), bytes.clone());
            }
            loaded.push((id, bytes));
        }
    }
    if !loaded.is_empty() {
        notify(shared, Event::Icons(loaded));
        publish_catalog(shared);
    }
}

fn load_screenshots(shared: &Shared, app: AppId) {
    let catalog = match shared.catalog.lock() {
        Ok(catalog) => catalog.clone(),
        Err(_) => {
            fail(
                shared,
                Some(app),
                "The catalog is unavailable; refresh it and try again",
            );
            return;
        }
    };
    let result = shared.requests.acquire(None).map(|_permit| {
        crate::media::screenshots(
            &shared.agent,
            &shared.network,
            &shared.cache_home,
            &app,
            &catalog,
            &shared.store,
        )
    });
    let (images, error) = match result {
        Ok(value) => value,
        Err(message) => (Vec::new(), Some(message)),
    };
    notify(
        shared,
        Event::Screenshots {
            app: app.clone(),
            images,
        },
    );
    if let Some(message) = error {
        fail(shared, Some(app), message);
    }
}

fn save_catalog(shared: &Shared, bytes: &[u8]) -> Result<(), String> {
    let _lock = shared.store.acquire_lock_wait()?;
    let cache_dir = shared.cache_home.join(platform::DIR_NAME);
    store::ensure_dir(&cache_dir)?;
    store::atomic_write(&cache_dir.join("catalog.json"), bytes, 0o600)
}

/// Whether `catalog` was made before `current`. The site can serve an old copy for a while.
fn is_older(catalog: &Catalog, current: &Catalog) -> bool {
    let made = |catalog: &Catalog| chrono::DateTime::parse_from_rfc3339(&catalog.generated_at).ok();
    made(catalog)
        .zip(made(current))
        .is_some_and(|(new, old)| new < old)
}

fn refresh(shared: &Shared) -> bool {
    let fetched = shared.requests.acquire(None).and_then(|_permit| {
        let response = network::fetch_catalog(&shared.agent, &shared.network)?;
        network::read_limited(response.response, MAX_CATALOG_BYTES as u64)
    });
    let bytes = match fetched {
        Ok(bytes) => bytes,
        Err(error) if error != network::TOO_LARGE => {
            notify(shared, Event::Offline);
            return false;
        }
        // Too large for a catalog, so it is refused below like any other file that is not one.
        Err(_) => Vec::new(),
    };
    let result = (|| {
        let mut catalog = Catalog::parse(&bytes)?;
        let current = shared
            .catalog
            .lock()
            .map_err(|_| "The catalog is unavailable")?
            .clone();
        if is_older(&catalog, &current) {
            catalog = current;
        } else {
            // The list is good even when it cannot be saved, for example on a full disk.
            let _ = save_catalog(shared, &bytes);
        }
        let mut found = BTreeMap::new();
        for app in &catalog.apps {
            if let Some(version) = platform::find_external(app, &shared.locations) {
                found.insert(app.app.id.clone(), version);
            }
        }
        if let Ok(mut state) = shared.found.lock() {
            *state = found;
        }
        if let Ok(mut state) = shared.catalog.lock() {
            *state = catalog;
        }
        let catalog = shared
            .catalog
            .lock()
            .map_err(|_| "The catalog is unavailable")?
            .clone();
        reload_records(shared);
        let records = shared
            .records
            .lock()
            .map(|records| records.clone())
            .unwrap_or_default();
        if let Ok(mut icons) = shared.icons.lock() {
            let mut next = crate::media::load_icons(&shared.cache_home, &catalog);
            crate::media::load_installed_icons(&shared.store, &records, &mut next);
            *icons = next;
        }
        Ok::<(), String>(())
    })();
    match result {
        Ok(()) => {
            publish_catalog(shared);
            true
        }
        Err(error) => {
            // Not a network problem: the saved list stays, and the message says what to do.
            publish_catalog(shared);
            let message = if error == NEWER_FORMAT {
                error
            } else {
                UNREADABLE.into()
            };
            fail(shared, None, message);
            false
        }
    }
}

fn run_install(
    shared: &Shared,
    id: &AppId,
    cancel: Arc<AtomicBool>,
    updating: bool,
    agent: ureq::Agent,
) {
    let result = install(shared, id, &cancel, updating, &agent);
    let result = if cancel.load(Ordering::Acquire) && result.is_err() {
        Err("The download was canceled; the previous version is still available".to_owned())
    } else {
        result
    };
    // The state comes first: the window clears an app's message when its state changes.
    clear_busy(shared, id);
    match result {
        Ok(_) => publish_catalog(shared),
        Err(error) => fail(shared, Some(id.clone()), error),
    }
}

fn install(
    shared: &Shared,
    id: &AppId,
    cancel: &AtomicBool,
    updating: bool,
    agent: &ureq::Agent,
) -> Result<InstalledRecord, String> {
    if !id.is_valid() {
        return Err("The app id is invalid; refresh the catalog and try again".into());
    }
    #[cfg(any(target_os = "macos", all(test, unix)))]
    {
        if platform::BUNDLES {
            return macos::install(shared, id, cancel, updating, agent);
        }
    }
    if let Some(system) = platform::SYSTEM {
        if cfg!(windows) {
            return windows_flow::install(shared, id, cancel, updating, agent);
        }
        return Err(format!(
            "The launcher cannot install apps on {} yet; use the release page",
            system.label()
        ));
    }
    let (source, _app_lock) = begin_install(shared, id, cancel, updating)?;
    let (index, choice) =
        crate::catalog::find_appimage_choice(&source, crate::catalog::native_arch())
            .ok_or("This app has no AppImage for this computer; use the manual install choice")?;
    let asset = source
        .assets
        .get(index)
        .and_then(|v| v.as_ref())
        .cloned()
        .ok_or("The catalog has no AppImage for this release; refresh the catalog and try again")?;
    crate::catalog::validate_asset(&source, choice.asset.as_deref(), &asset)?;
    if cancel.load(Ordering::Acquire) {
        return Err("The download was canceled; the previous version is still available".into());
    }
    let app_dir = shared.store.ensure_app_dir(id)?;
    let final_path = app_dir.join("app.AppImage");
    let temp_path = app_dir.join(".download.part");
    let own_release = check_own_file(shared, id, &source, &asset)?;
    if updating {
        set_busy(shared, id, AppState::Checking);
        if let Some(sha256) = own_release {
            return record_own_update(shared, id, &source, sha256);
        }
        let total = asset.size;
        set_busy(shared, id, AppState::Downloading { done: 0, total });
    }
    let expected = download_verified(shared, id, agent, &source, &asset, &temp_path, cancel)?;
    let _temp_cleanup = TempCleanup(temp_path.clone());
    if cancel.load(Ordering::Acquire) {
        return Err("The download was canceled; the previous version is still available".into());
    }
    store::set_mode(&temp_path, 0o755)?;
    let app_icon_bytes = release_icon(shared, id, &source);
    let version = source
        .version
        .clone()
        .ok_or("The catalog has no release tag; refresh the catalog and try again")?;
    let released = source.released.clone();
    let record = InstalledRecord {
        version,
        released,
        repo: source.app.repo.clone(),
        signature: source.app.verify.signature.label().to_owned(),
        sha256: expected,
        file: "app.AppImage".into(),
        name: Some(source.app.name.clone()),
        replaces: Some(source.app.replaces.clone()),
        category: Some(source.app.category),
        summary: Some(source.app.summary.clone()),
        homepage: source.app.homepage.clone(),
        license: Some(source.app.license.clone()),
        icon: app_icon_bytes.as_ref().map(|_| "icon.png".into()),
    };
    let _global_lock = shared.store.acquire_lock_wait()?;
    let mut current = shared.store.read()?;
    check_install_state(&current, id, &source, updating)?;
    // The app can have replaced its file during the download.
    check_own_file(shared, id, &source, &asset)?;
    let before_commit = current.clone();
    let old_path = app_dir.join(".previous.part");
    if match fs::symlink_metadata(&old_path) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    } {
        let _ = fs::remove_file(&temp_path);
        return Err("A previous install recovery file needs attention before updating".into());
    }
    let icon_path = app_dir.join("icon.png");
    let old_icon = match fs::symlink_metadata(&icon_path) {
        Ok(meta) if meta.file_type().is_file() => fs::read(&icon_path).ok(),
        Ok(_) => {
            let _ = fs::remove_file(&temp_path);
            return Err(
                "The app icon path is not a regular file; remove the unexpected link and try again"
                    .into(),
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => {
            let _ = fs::remove_file(&temp_path);
            return Err("Oxideshelf could not inspect the app icon path".into());
        }
    };
    let has_previous = match fs::symlink_metadata(&final_path) {
        Ok(meta) if meta.file_type().is_file() => {
            fs::hard_link(&final_path, &old_path)
                .map_err(|_| "The previous app file could not be kept while updating")?;
            true
        }
        Ok(_) => {
            let _ = fs::remove_file(&temp_path);
            return Err("The installed app path is not a regular file; remove the unexpected link and try again".into());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            let _ = fs::remove_file(&temp_path);
            return Err("Oxideshelf could not inspect the installed app path".into());
        }
    };
    // The app's own file changes last, so an error before that leaves it as it was.
    let undo = || {
        if has_previous {
            let _ = fs::remove_file(&old_path);
        } else {
            let _ = platform::remove_desktop(&shared.data_home, id);
        }
        if let Some(prev_icon) = &old_icon {
            let _ = store::atomic_write(&icon_path, prev_icon, 0o644);
        } else {
            let _ = fs::remove_file(&icon_path);
        }
    };
    let desktop_icon = if let Some(bytes) = &app_icon_bytes {
        if let Err(error) = store::atomic_write(&icon_path, bytes, 0o644) {
            undo();
            return Err(error);
        }
        Some(icon_path.as_path())
    } else {
        None
    };
    let menu_result = match before_commit.get(&id.0) {
        Some(old) => platform::update_menu_entry(
            &shared.data_home,
            id,
            old.name.as_deref().unwrap_or(&id.0),
            &source.app,
            &final_path,
            desktop_icon,
        ),
        None => platform::write_desktop(
            &shared.data_home,
            id,
            &source.app.name,
            Some(source.app.category),
            &final_path,
            desktop_icon,
        )
        .map(|_| ()),
    };
    if let Err(error) = menu_result {
        undo();
        return Err(error);
    }
    // The record comes before the file. After an interruption the next start sees from it that
    // only the rename is missing, and no file is ever in place without a record.
    current.insert(id.0.clone(), record.clone());
    if let Err(error) = shared.store.write(&current) {
        undo();
        return Err(error);
    }
    if fs::rename(&temp_path, &final_path).is_err() {
        if shared.store.write(&before_commit).is_err() {
            // The record names the new release, so its file stays for the next start.
            std::mem::forget(_temp_cleanup);
            return Err("Oxideshelf could not activate the downloaded app; start Oxideshelf again to finish".into());
        }
        undo();
        return Err("Oxideshelf could not activate the downloaded app; the previous version is still available".into());
    }
    if app_icon_bytes.is_none() && old_icon.is_some() {
        let _ = fs::remove_file(&icon_path);
    }
    if has_previous {
        let _ = fs::remove_file(old_path);
    }
    #[cfg(target_os = "linux")]
    platform::clear_unpacked(&app_dir, false);
    if let Ok(mut records) = shared.records.lock() {
        *records = current;
    }
    Ok(record)
}

/// Many apps update their own AppImage. The record then names an older version than the file, and
/// an update from the catalog could put an older release over a newer one. That is an error here.
/// `Some` holds the SHA-256 of a changed file that already is the release in the catalog.
fn check_own_file(
    shared: &Shared,
    id: &AppId,
    source: &CatalogApp,
    asset: &ReleaseAsset,
) -> Result<Option<String>, String> {
    let records = shared.store.read()?;
    let record = records.get(&id.0);
    let file = record.map_or("app.AppImage", |record| &record.file);
    let path = shared.store.checked_app_file(id, file)?;
    let Some(sha256) = store::file_hash(&path)? else {
        return Ok(None);
    };
    if record.is_some_and(|record| record.sha256 == sha256) {
        return Ok(None);
    }
    if asset.sha256.as_deref() == Some(sha256.as_str()) {
        return Ok(Some(sha256));
    }
    // A date before 2000 comes from a tool that writes no real date, and says nothing.
    const YEAR_2000: i64 = 946_684_800;
    let changed = fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|time| time.as_secs() as i64)
        .filter(|time| *time >= YEAR_2000);
    let released = source
        .released
        .as_deref()
        .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
        .map(|date| date.timestamp());
    if released.zip(changed).is_some_and(|(new, old)| new > old) {
        return Ok(None);
    }
    if record.is_none() {
        return Err(format!(
            "There is a file of this app that Oxideshelf has no record of, and it can be newer than the catalog release; move or delete {}, then install the app again",
            path.display()
        ));
    }
    Err("The app's file was changed after Oxideshelf installed it, probably by the app's own update, and can be newer than the catalog release; keep using it, or remove the app and install it again".into())
}

/// Records that the app updated itself to the release of the catalog. Nothing is downloaded.
fn record_own_update(
    shared: &Shared,
    id: &AppId,
    source: &CatalogApp,
    sha256: String,
) -> Result<InstalledRecord, String> {
    let _global_lock = shared.store.acquire_lock_wait()?;
    let mut current = shared.store.read()?;
    check_install_state(&current, id, source, true)?;
    let record = current
        .get_mut(&id.0)
        .ok_or("This app is not managed by Oxideshelf; install it before updating")?;
    record.version = source
        .version
        .clone()
        .ok_or("The catalog has no release tag; refresh the catalog and try again")?;
    record.released = source.released.clone();
    record.sha256 = sha256;
    let record = record.clone();
    shared.store.write(&current)?;
    Ok(record)
}

/// Downloads `asset` to `temp_path` and checks its size and SHA-256 (from the catalog or from the
/// checksum file of the release). Returns the SHA-256. The file is removed after any error.
fn download_verified(
    shared: &Shared,
    id: &AppId,
    agent: &ureq::Agent,
    source: &CatalogApp,
    asset: &ReleaseAsset,
    temp_path: &Path,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let _permit = shared.transfers.acquire(Some(cancel))?;
    // Before the download, which can be large and would be useless without it.
    let expected = match &asset.sha256 {
        Some(value) => value.clone(),
        None => checksum_sha256(shared, agent, asset)?.ok_or(
            "The project publishes no SHA-256 for this file that Oxideshelf can read, so the app was not installed; use the release page",
        )?,
    };
    let mut temp = OpenOptions::new().write(true).create_new(true).open(temp_path).map_err(|_| "Oxideshelf could not create a temporary download file; close another launcher and try again")?;
    let _temp_cleanup = TempCleanup(temp_path.to_owned());
    store::set_mode(temp_path, 0o600)?;
    let result = download_to_file(shared, agent, source, asset, &mut temp, cancel);
    let (digest, bytes) = match result {
        Ok(value) => value,
        Err(error) => {
            drop(temp);
            let _ = fs::remove_file(temp_path);
            return Err(error);
        }
    };
    temp.sync_all()
        .map_err(|_| "Oxideshelf could not finish writing the download")?;
    drop(temp);
    set_busy(shared, id, AppState::Checking);
    if let Err(message) = validate_download_size(bytes, asset.size) {
        let _ = fs::remove_file(temp_path);
        return Err(message);
    }
    if !digest_matches(&digest, &expected) {
        let _ = fs::remove_file(temp_path);
        return Err("The downloaded file did not match the published SHA-256; refresh the catalog and try again".into());
    }
    std::mem::forget(_temp_cleanup);
    Ok(expected)
}

/// The steps before a download: the app is in the catalog, no other launcher works on it, and
/// the record agrees with an install or an update. The lock lasts until it is dropped.
fn begin_install(
    shared: &Shared,
    id: &AppId,
    cancel: &AtomicBool,
    updating: bool,
) -> Result<(CatalogApp, crate::platform::FileLock), String> {
    let source = shared
        .catalog
        .lock()
        .map_err(|_| "The catalog is unavailable")?
        .apps
        .iter()
        .find(|x| x.app.id == id.0)
        .cloned()
        .ok_or("The app is not in the catalog; refresh the catalog and try again")?;
    if cancel.load(Ordering::Acquire) {
        return Err("The download was canceled; the previous version is still available".into());
    }
    let app_lock = shared.store.acquire_app_lock(id)?;
    check_install_state(&shared.store.read()?, id, &source, updating)?;
    Ok((source, app_lock))
}

/// The record of the app, when it fits what is asked: an update needs a record of this project
/// and an install needs none.
fn check_install_state(
    records: &BTreeMap<String, InstalledRecord>,
    id: &AppId,
    source: &CatalogApp,
    updating: bool,
) -> Result<Option<InstalledRecord>, String> {
    let old = records.get(&id.0).cloned();
    if updating && old.is_none() {
        return Err("This app is not managed by Oxideshelf; install it before updating".into());
    }
    if !updating && old.is_some() {
        return Err(
            "This app is already managed by Oxideshelf; use Update to replace its release".into(),
        );
    }
    if let Some(record) = &old {
        ensure_update_compatible(record, source)?;
    }
    Ok(old)
}

/// The checked icon of the app: the one the window already has, or the one from the project.
fn release_icon(shared: &Shared, id: &AppId, source: &CatalogApp) -> Option<Arc<[u8]>> {
    source.icon.as_ref().and_then(|picture| {
        let existing = shared
            .icons
            .lock()
            .ok()
            .and_then(|icons| icons.get(&id.0).cloned())
            .filter(|bytes| crate::media::valid_picture(bytes, picture));
        if existing.is_some() {
            return existing;
        }
        let fetched = crate::media::fetch_icon(
            &shared.agent,
            &shared.network,
            &shared.cache_home,
            id,
            picture,
            &shared.store,
        )
        .ok();
        if let Some(bytes) = &fetched {
            if let Ok(mut icons) = shared.icons.lock() {
                icons.insert(id.0.clone(), bytes.clone());
            }
        }
        fetched
    })
}

fn ensure_update_compatible(record: &InstalledRecord, source: &CatalogApp) -> Result<(), String> {
    if record.repo != source.app.repo || record.signature != source.app.verify.signature.label() {
        return Err(
            "The project repository or signature type changed; review the catalog before updating"
                .into(),
        );
    }
    if source.version.as_deref() == Some(&record.version) {
        return Err(
            "This app already has the current release; refresh the catalog before trying again"
                .into(),
        );
    }
    if let (Some(new_date), Some(old_date)) =
        (source.released.as_deref(), record.released.as_deref())
    {
        if chrono::DateTime::parse_from_rfc3339(new_date)
            .ok()
            .zip(chrono::DateTime::parse_from_rfc3339(old_date).ok())
            .is_some_and(|(new, old)| new < old)
        {
            return Err(
                "The catalog release is older than the installed release; wait for a newer catalog"
                    .into(),
            );
        }
    }
    Ok(())
}
fn validate_download_size(actual: u64, expected: u64) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(
            "The downloaded file size did not match the catalog; refresh the catalog and try again"
                .into(),
        )
    }
}
fn digest_matches(actual: &str, expected: &str) -> bool {
    valid_digest(expected) && actual == expected
}
fn write_chunk(file: &mut impl Write, bytes: &[u8]) -> Result<(), String> {
    file.write_all(bytes)
        .map_err(|_| "The download could not be saved to disk; free space and try again".into())
}

fn download_to_file(
    shared: &Shared,
    agent: &ureq::Agent,
    source: &CatalogApp,
    asset: &ReleaseAsset,
    file: &mut File,
    cancel: &AtomicBool,
) -> Result<(String, u64), String> {
    let response = network::fetch(agent, &asset.url, &shared.network)?;
    if response
        .response
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|length| length > asset.size)
    {
        return Err("The server advertised a file larger than the catalog allows".into());
    }
    let mut reader = response.response.into_body().into_reader();
    let mut hash = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut total = 0u64;
    let mut last_event = Instant::now();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(
                "The download was canceled; the previous version is still available".into(),
            );
        }
        let n = reader.read(&mut buf).map_err(|_| {
            if cancel.load(Ordering::Acquire) {
                "The download was canceled; the previous version is still available"
            } else {
                "The download stopped before it finished; check the network and try again"
            }
        })?;
        if n == 0 {
            break;
        }
        total = total
            .checked_add(n as u64)
            .ok_or("The download size is invalid")?;
        if total > asset.size {
            return Err("The download was larger than the catalog allows; refresh the catalog and try again".into());
        }
        write_chunk(file, &buf[..n])?;
        hash.update(&buf[..n]);
        if last_event.elapsed() >= Duration::from_millis(100) {
            set_busy(
                shared,
                &AppId(source.app.id.clone()),
                AppState::Downloading {
                    done: total,
                    total: asset.size,
                },
            );
            last_event = Instant::now();
        }
    }
    Ok((to_hex(&hash.finalize()), total))
}

fn checksum_sha256(
    shared: &Shared,
    agent: &ureq::Agent,
    asset: &ReleaseAsset,
) -> Result<Option<String>, String> {
    let (Some(url), Some(algorithm)) = (
        asset.checksum_url.as_deref(),
        asset.checksum_algorithm.as_deref(),
    ) else {
        return Ok(None);
    };
    if algorithm != "sha256" {
        return Ok(None);
    }
    let response = network::fetch(agent, url, &shared.network)?;
    let bytes = network::read_limited(response.response, 256 * 1024)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| "The checksum file is not valid text")?;
    Ok(find_checksum(text, &asset.name))
}
/// The SHA-256 of the file `name` in a checksum file. The name can have a path in front, and a
/// file with nothing but one SHA-256 belongs to the release file that it is named after.
fn find_checksum(text: &str, name: &str) -> Option<String> {
    if valid_digest(text.trim()) {
        return Some(text.trim().to_owned());
    }
    text.lines().find_map(|line| {
        let (hash, path) = line.trim().split_once(char::is_whitespace)?;
        let path = path.trim_start().trim_start_matches('*');
        let file = path.rsplit(['/', '\\']).next();
        (file == Some(name) && valid_digest(hash)).then(|| hash.to_owned())
    })
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn remove(shared: &Shared, id: AppId) {
    if !id.is_valid() {
        fail(
            shared,
            Some(id),
            "The app id is invalid; refresh the catalog and try again",
        );
        return;
    }
    set_busy(shared, &id, AppState::Removing);
    let result = (|| {
        if cfg!(windows) {
            return windows_flow::remove(shared, &id);
        }
        #[cfg(any(target_os = "macos", all(test, unix)))]
        {
            if platform::BUNDLES {
                return macos::remove(shared, &id);
            }
        }
        let _app_lock = shared.store.acquire_app_lock(&id)?;
        let _lock = shared.store.acquire_lock_wait()?;
        let mut records = shared.store.read()?;
        // When the record is gone, another launcher removed the app or somebody deleted
        // `installed.json`. This launcher still knows what it showed, and removes what is left.
        let shown = shared
            .records
            .lock()
            .ok()
            .and_then(|shown| shown.get(&id.0).cloned());
        let Some(record) = records.get(&id.0).cloned().or(shown) else {
            return Err("This app is not managed by Oxideshelf; remove it with the package manager that installed it".to_owned());
        };
        let folder = shared.store.app_dir(&id)?;
        let folder_exists = match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.file_type().is_dir() => true,
            Ok(_) => return Err("The app folder is not a real directory".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err("Oxideshelf could not inspect its app folder".into()),
        };
        let file = folder.join(&record.file);
        let tombstone = folder.join(".remove.part");
        let icon_path = record.icon.as_deref().map(|name| folder.join(name));
        let mut staged_file = false;
        let mut has_icon_file = false;
        if folder_exists {
            match fs::symlink_metadata(&tombstone) {
                Ok(_) => {
                    return Err(
                        "A previous removal recovery file needs attention before trying again"
                            .into(),
                    )
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("Oxideshelf could not inspect its app folder".into()),
            }
            match fs::symlink_metadata(&file) {
                Ok(meta) if meta.file_type().is_file() => {
                    fs::rename(&file, &tombstone)
                        .map_err(|_| "Oxideshelf could not stage the app file for removal")?;
                    staged_file = true;
                }
                Ok(_) => return Err("The app file is not a regular file".into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("Oxideshelf could not inspect the app file".into()),
            }
            if let Some(icon) = &icon_path {
                match fs::symlink_metadata(icon) {
                    Ok(meta) if meta.file_type().is_file() => {
                        has_icon_file = true;
                    }
                    Ok(_) => {
                        if staged_file {
                            let _ = fs::rename(&tombstone, &file);
                        }
                        return Err("The app icon file is not a regular file".into());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {
                        if staged_file {
                            let _ = fs::rename(&tombstone, &file);
                        }
                        return Err("Oxideshelf could not inspect the app icon file".into());
                    }
                }
            }
        }
        if let Err(error) = platform::remove_desktop(&shared.data_home, &id) {
            if staged_file {
                let _ = fs::rename(&tombstone, &file);
            }
            return Err(error);
        }
        records.remove(&id.0);
        if let Err(error) = shared.store.write(&records) {
            if staged_file {
                let _ = fs::rename(&tombstone, &file);
            }
            let name = record
                .name
                .clone()
                .or_else(|| {
                    shared.catalog.lock().ok().and_then(|catalog| {
                        catalog
                            .apps
                            .iter()
                            .find(|app| app.app.id == id.0)
                            .map(|app| app.app.name.clone())
                    })
                })
                .unwrap_or_else(|| id.0.clone());
            let desktop_icon = has_icon_file.then_some(icon_path.as_deref()).flatten();
            let _ = platform::write_desktop(
                &shared.data_home,
                &id,
                &name,
                record.category,
                &file,
                desktop_icon,
            );
            return Err(error);
        }
        if staged_file {
            let _ = fs::remove_file(&tombstone);
        }
        if has_icon_file {
            if let Some(icon) = &icon_path {
                let _ = fs::remove_file(icon);
            }
        }
        if folder_exists {
            #[cfg(target_os = "linux")]
            platform::clear_unpacked(&folder, true);
            let _ = fs::remove_dir(&folder);
        }
        if let Ok(mut state) = shared.records.lock() {
            *state = records;
        }
        Ok(())
    })();
    clear_busy(shared, &id);
    match result {
        Ok(()) => publish_catalog(shared),
        Err(error) => {
            if cfg!(windows) {
                // The app can be gone although some of its files could not be saved.
                publish_catalog(shared);
            }
            fail(shared, Some(id), error);
        }
    }
}

fn open(shared: &Shared, id: AppId) {
    // Ends when the window was told that the app is open. An error of the app comes after that.
    #[cfg(target_os = "linux")]
    let (_opened, wait) = mpsc::channel::<()>();
    let result = (|| {
        if !id.is_valid() {
            return Err("The app id is invalid; refresh the catalog and try again".to_owned());
        }
        if let Some(record) = shared.store.read()?.get(&id.0).cloned() {
            let path = shared.store.checked_app_file(&id, &record.file)?;
            if fs::symlink_metadata(&path).is_err() {
                return Err(
                    "The app's file is missing; remove the app and install it again".into(),
                );
            }
            #[cfg(target_os = "linux")]
            {
                let fuse = platform::fuse_available();
                let stopped = report_early_stop(shared, &id, &path, fuse, wait);
                return platform::open_managed(&path, fuse, stopped);
            }
            #[cfg(not(target_os = "linux"))]
            return platform::open_managed(&path);
        }
        let source = shared
            .catalog
            .lock()
            .map_err(|_| "The catalog is unavailable")?
            .apps
            .iter()
            .find(|app| app.app.id == id.0)
            .cloned()
            .ok_or("The app is not in the catalog; refresh the catalog and try again")?;
        if platform::find_external(&source, &shared.locations).is_some() {
            platform::open_external(&source, &shared.locations)
        } else {
            Err("This app is not installed; install it before opening it".into())
        }
    })();
    match result {
        // The same state again clears an earlier message in the window.
        Ok(()) => {
            let state = resting_state(shared, &id);
            if let Ok(busy) = shared.busy.lock() {
                let state = busy.get(&id.0).cloned().unwrap_or(state);
                notify(shared, Event::State { app: id, state });
            }
        }
        Err(e) => fail(shared, Some(id), e),
    }
}

/// The message for an app that ends with an error right after its start.
#[cfg(target_os = "linux")]
fn report_early_stop(
    shared: &Shared,
    id: &AppId,
    path: &Path,
    fuse: bool,
    opened: mpsc::Receiver<()>,
) -> impl FnOnce() + Send + 'static {
    let events = shared.events.clone();
    let wake = shared.wake.clone();
    let id = id.clone();
    // The command is last, with no full stop, so that it can be copied as it is.
    let message = format!(
        "The app ended with an error right after its start. If you did not close it, run this in a terminal to see why: {}",
        platform::terminal_command(path, fuse)
    );
    move || {
        let _ = opened.recv();
        let _ = events.send(Event::Failed {
            app: Some(id),
            message,
        });
        wake();
    }
}

struct TempCleanup(PathBuf);
impl Drop for TempCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn open_url(shared: &Shared, value: &str) {
    let Ok(url) = url::Url::parse(value) else {
        fail(
            shared,
            None,
            "The project link is invalid; refresh the catalog and try again",
        );
        return;
    };
    if url.scheme() != "https" || url.host_str().is_none() {
        fail(shared, None, "Only HTTPS project links can be opened");
        return;
    }
    if let Err(message) = platform::open_url(url.as_str()) {
        fail(shared, None, message);
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
mod macos;

#[cfg(all(test, target_os = "linux"))]
fn start_with_test_origin(
    paths: Paths,
    wake: Box<dyn Fn() + Send + Sync>,
    origin: String,
) -> Engine {
    start_with_network(paths, wake, network::test_config(origin))
}

// These tests install and open AppImage files, so they only run on Linux.
#[cfg(all(test, target_os = "linux"))]
mod tests;
