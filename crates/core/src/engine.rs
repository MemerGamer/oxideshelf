use crate::{
    catalog::{Catalog, CatalogApp, ReleaseAsset, MAX_CATALOG_BYTES},
    network::{self, NetworkConfig},
    process::{self, SystemLocations},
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
    transfers: TransferGate,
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
                .wait_timeout(active, Duration::from_millis(20))
                .map_err(|_| "The network worker is unavailable")?
                .0;
        }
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
    let cache_path = paths.cache_dir.join("oxideshelf/catalog.json");
    let catalog = read_catalog(&cache_path)
        .or_else(|_| Catalog::parse(include_bytes!("../assets/catalog.json")))
        .unwrap_or_else(|_| Catalog {
            generated_at: String::new(),
            apps: Vec::new(),
        });
    let icons = crate::media::load_icons(&paths.cache_dir, &catalog);
    let initial = catalog.snapshot(&records, &BTreeMap::new(), &icons);
    let (commands, receiver) = mpsc::channel();
    let (events, event_receiver) = mpsc::channel();
    let shared = Arc::new(Shared {
        store,
        data_home: paths.data_dir.clone(),
        cache_home: paths.cache_dir.clone(),
        locations: SystemLocations::from_xdg(&paths.data_dir),
        network,
        agent: network::agent(),
        catalog: Mutex::new(catalog),
        icons: Mutex::new(icons),
        records: Mutex::new(records),
        found: Mutex::new(BTreeMap::new()),
        transfers: TransferGate::new(),
        events,
        wake: Arc::from(wake),
    });
    let worker_shared = shared.clone();
    thread::spawn(move || dispatch(worker_shared, receiver, records_result.err()));
    Engine {
        commands,
        events: Mutex::new(event_receiver),
        initial,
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
        let _ = self.commands.send(command);
    }
    /// Events since the last call. Never blocks.
    pub fn poll(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|rx| rx.try_iter().collect())
            .unwrap_or_default()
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

fn dispatch(shared: Arc<Shared>, receiver: mpsc::Receiver<Command>, startup_error: Option<String>) {
    if let Some(error) = startup_error {
        fail(&shared, None, error);
    }
    if let Err(error) = shared.store.recover() {
        fail(&shared, None, error);
    }
    if let Ok(records) = shared.store.read() {
        if let Ok(mut state) = shared.records.lock() {
            *state = records;
        }
    }
    let found = shared
        .catalog
        .lock()
        .map(|catalog| {
            catalog
                .apps
                .iter()
                .filter_map(|app| {
                    process::find_external(app, &shared.locations)
                        .map(|version| (app.app.id.clone(), version))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Ok(mut state) = shared.found.lock() {
        *state = found;
    }
    publish_catalog(&shared);
    warm_icons(&shared);
    let mut active: HashMap<AppId, (Arc<AtomicBool>, Arc<AtomicBool>, ureq::Agent)> =
        HashMap::new();
    let mut pending = VecDeque::new();
    loop {
        active.retain(|_, (_, done, _)| !done.load(Ordering::Acquire));
        while active.len() < MAX_ACTIVE_DOWNLOADS {
            let Some(command) = pending.pop_front() else {
                break;
            };
            let id = action_id(&command).expect("only download actions are queued");
            if active.contains_key(&id) {
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let done = Arc::new(AtomicBool::new(false));
            let agent = network::agent();
            active.insert(id.clone(), (cancel.clone(), done.clone(), agent.clone()));
            let worker = shared.clone();
            thread::spawn(move || {
                let updating = matches!(command, Command::Update { .. });
                run_install(&worker, &id, cancel, updating, agent);
                done.store(true, Ordering::Release);
            });
        }
        match receiver.recv_timeout(Duration::from_millis(40)) {
            Ok(Command::Cancel { app }) => {
                if let Some((cancel, _, agent)) = active.get(&app) {
                    cancel.store(true, Ordering::Release);
                    agent.clone().shutdown();
                } else if let Some(pos) = pending
                    .iter()
                    .position(|cmd| action_id(cmd).as_ref() == Some(&app))
                {
                    pending.remove(pos);
                }
            }
            Ok(command @ (Command::Install { .. } | Command::Update { .. })) => {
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
                    pending.push_back(command);
                }
            }
            Ok(Command::Refresh) => {
                let worker = shared.clone();
                thread::spawn(move || refresh(&worker));
            }
            Ok(Command::Remove { app }) => remove(&shared, app),
            Ok(Command::Open { app }) => open(&shared, app),
            Ok(Command::OpenUrl { url }) => open_url(&shared, &url),
            Ok(Command::LoadScreenshots { app }) => {
                let worker = shared.clone();
                thread::spawn(move || load_screenshots(&worker, app));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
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
    notify(
        shared,
        Event::Catalog(catalog.snapshot(&records, &found, &icons)),
    );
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
        let result = shared.transfers.acquire(None).and_then(|_permit| {
            crate::media::fetch_icon(
                &shared.agent,
                &shared.network,
                &shared.cache_home,
                &id,
                picture,
                &shared.store,
            )
        });
        match result {
            Ok(bytes) => {
                if let Ok(mut icons) = shared.icons.lock() {
                    icons.insert(id.0.clone(), bytes.clone());
                }
                loaded.push((id, bytes));
            }
            Err(_) => {}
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
    let result = shared.transfers.acquire(None).map(|_permit| {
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

fn refresh(shared: &Shared) {
    let result = (|| {
        let bytes = {
            let _permit = shared.transfers.acquire(None)?;
            let response = network::fetch_catalog(&shared.agent, &shared.network)?;
            network::read_limited(response.response, MAX_CATALOG_BYTES as u64)?
        };
        let catalog = Catalog::parse(&bytes)?;
        let _lock = shared.store.acquire_lock()?;
        let cache_dir = shared.cache_home.join("oxideshelf");
        store::ensure_dir(&cache_dir)?;
        store::atomic_write(&cache_dir.join("catalog.json"), &bytes, 0o600)?;
        let mut found = BTreeMap::new();
        for app in &catalog.apps {
            if let Some(version) = process::find_external(app, &shared.locations) {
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
        if let Ok(mut icons) = shared.icons.lock() {
            *icons = crate::media::load_icons(&shared.cache_home, &catalog);
        }
        Ok::<(), String>(())
    })();
    match result {
        Ok(()) => {
            publish_catalog(shared);
            warm_icons(shared);
        }
        Err(_) => notify(shared, Event::Offline),
    }
}

fn run_install(
    shared: &Shared,
    id: &AppId,
    cancel: Arc<AtomicBool>,
    updating: bool,
    agent: ureq::Agent,
) {
    notify(
        shared,
        Event::State {
            app: id.clone(),
            state: AppState::Checking,
        },
    );
    let result = install(shared, id, &cancel, updating, &agent);
    let result = if cancel.load(Ordering::Acquire) && result.is_err() {
        Err("The download was canceled; the previous version is still available".to_owned())
    } else {
        result
    };
    match result {
        Ok(record) => {
            notify(
                shared,
                Event::State {
                    app: id.clone(),
                    state: AppState::Installed {
                        version: Some(record.version),
                        found: false,
                    },
                },
            );
            publish_catalog(shared);
        }
        Err(error) => {
            fail(shared, Some(id.clone()), &error);
            let state = shared
                .records
                .lock()
                .ok()
                .and_then(|records| records.get(&id.0).cloned())
                .map(|r| AppState::Installed {
                    version: Some(r.version),
                    found: false,
                })
                .unwrap_or(AppState::NotInstalled);
            notify(
                shared,
                Event::State {
                    app: id.clone(),
                    state,
                },
            );
        }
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
    let prior = shared.store.read()?;
    let old = prior.get(&id.0).cloned();
    if updating && old.is_none() {
        return Err("This app is not managed by Oxideshelf; install it before updating".into());
    }
    if !updating && old.is_some() {
        return Err(
            "This app is already managed by Oxideshelf; use Update to replace its release".into(),
        );
    }
    if let Some(record) = &old {
        ensure_update_compatible(record, &source)?;
    }
    let (index, choice) = source
        .app
        .install
        .iter()
        .enumerate()
        .find(|(_, choice)| {
            choice.kind == oxideshelf_catalog::InstallKind::Appimage && choice.arch == native_arch()
        })
        .or_else(|| {
            source.app.install.iter().enumerate().find(|(_, choice)| {
                choice.kind == oxideshelf_catalog::InstallKind::Appimage
                    && choice.arch == oxideshelf_catalog::Arch::Any
            })
        })
        .ok_or("This app has no AppImage for this computer; use the manual install choice")?;
    let asset = source
        .assets
        .get(index)
        .and_then(|v| v.as_ref())
        .cloned()
        .ok_or("The catalog has no AppImage for this release; refresh the catalog and try again")?;
    validate_asset(&source, choice.asset.as_deref(), &asset)?;
    if cancel.load(Ordering::Acquire) {
        return Err("The download was canceled; the previous version is still available".into());
    }
    let _permit = shared.transfers.acquire(Some(cancel))?;
    let _lock = shared.store.acquire_lock()?;
    let mut current = shared.store.read()?;
    let app_dir = shared.store.ensure_app_dir(id)?;
    let final_path = app_dir.join("app.AppImage");
    let temp_path = app_dir.join(".download.part");
    let mut temp = OpenOptions::new().write(true).create_new(true).open(&temp_path).map_err(|_| "Oxideshelf could not create a temporary download file; close another launcher and try again")?;
    let _temp_cleanup = TempCleanup(temp_path.clone());
    store::set_mode(&temp_path, 0o600)?;
    let result = download_to_file(shared, agent, &source, &asset, &mut temp, cancel);
    let (digest, bytes) = match result {
        Ok(value) => value,
        Err(error) => {
            drop(temp);
            let _ = fs::remove_file(&temp_path);
            return Err(error);
        }
    };
    temp.sync_all()
        .map_err(|_| "Oxideshelf could not finish writing the download")?;
    drop(temp);
    if let Err(message) = validate_download_size(bytes, asset.size) {
        let _ = fs::remove_file(&temp_path);
        return Err(message);
    }
    let expected = asset.sha256.as_deref().map(str::to_owned);
    let expected = match expected {
        Some(value) => value,
        None => checksum_sha256(shared, agent, &source, &asset)?
            .ok_or("The catalog has no SHA-256 for this file; ask the project to publish one")?,
    };
    if !digest_matches(&digest, &expected) {
        let _ = fs::remove_file(&temp_path);
        return Err("The downloaded file did not match the published SHA-256; refresh the catalog and try again".into());
    }
    store::set_mode(&temp_path, 0o755)?;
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
    };
    let old_path = app_dir.join(".previous.part");
    if match fs::symlink_metadata(&old_path) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    } {
        let _ = fs::remove_file(&temp_path);
        return Err("A previous install recovery file needs attention before updating".into());
    }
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
    let rollback = |record_old: &BTreeMap<String, InstalledRecord>| {
        if has_previous {
            let _ = fs::rename(&old_path, &final_path);
        } else {
            let _ = fs::remove_file(&final_path);
        }
        let _ = fs::remove_file(&temp_path);
        let _ = shared.store.write(record_old);
    };
    if let Err(_) = fs::rename(&temp_path, &final_path) {
        if has_previous {
            let _ = fs::remove_file(&old_path);
        }
        let _ = fs::remove_file(&temp_path);
        return Err("Oxideshelf could not activate the downloaded app; the previous version is still available".into());
    }
    let menu_result = process::write_desktop(&shared.data_home, id, &source.app.name, &final_path);
    if let Err(error) = menu_result {
        rollback(&prior);
        return Err(error);
    }
    current.insert(id.0.clone(), record.clone());
    if let Err(error) = shared.store.write(&current) {
        rollback(&prior);
        return Err(error);
    }
    if has_previous {
        let _ = fs::remove_file(old_path);
    }
    if let Ok(mut records) = shared.records.lock() {
        *records = current;
    }
    Ok(record)
}

fn validate_asset(
    source: &CatalogApp,
    pattern: Option<&str>,
    asset: &ReleaseAsset,
) -> Result<(), String> {
    if !network::release_url(&asset.url, &source.app.repo) {
        return Err("The release address does not match the catalog project; refresh the catalog and try again".into());
    }
    let re = regex::Regex::new(pattern.ok_or("The catalog has no AppImage filename rule")?)
        .map_err(|_| "The catalog AppImage filename rule is invalid")?;
    if !re.is_match(&asset.name) || asset.name.contains(['/', '\\', '\n', '\r']) {
        return Err(
            "The release filename does not match the catalog; refresh the catalog and try again"
                .into(),
        );
    }
    if asset.size == 0 {
        return Err(
            "The catalog release size is invalid; refresh the catalog and try again".into(),
        );
    }
    if let Some(hash) = &asset.sha256 {
        if !valid_digest(hash) {
            return Err("The catalog SHA-256 is invalid; refresh the catalog and try again".into());
        }
    }
    if let Some(url) = &asset.checksum_url {
        if !network::release_url(url, &source.app.repo) {
            return Err("The checksum address does not match the catalog project; refresh the catalog and try again".into());
        }
    }
    Ok(())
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
            notify(
                shared,
                Event::State {
                    app: AppId(source.app.id.clone()),
                    state: AppState::Downloading {
                        done: total,
                        total: asset.size,
                    },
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
    source: &CatalogApp,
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
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next().unwrap_or("");
        let name = parts.next().unwrap_or("").trim_start_matches('*');
        if name == asset.name && valid_digest(hash) {
            return Ok(Some(hash.to_owned()));
        }
    }
    let _ = source;
    Ok(None)
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn native_arch() -> oxideshelf_catalog::Arch {
    if cfg!(target_arch = "x86_64") {
        oxideshelf_catalog::Arch::X86_64
    } else if cfg!(target_arch = "aarch64") {
        oxideshelf_catalog::Arch::Aarch64
    } else {
        oxideshelf_catalog::Arch::Any
    }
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
    notify(
        shared,
        Event::State {
            app: id.clone(),
            state: AppState::Removing,
        },
    );
    let result = (|| {
        let _lock = shared.store.acquire_lock()?;
        let mut records = shared.store.read()?;
        let Some(record) = records.get(&id.0).cloned() else {
            return Err("This app is not managed by Oxideshelf; remove it with the package manager that installed it".to_owned());
        };
        let file = shared.store.checked_app_file(&id, &record.file)?;
        let folder = shared.store.app_dir(&id)?;
        let tombstone = folder.join(".remove.part");
        match fs::symlink_metadata(&tombstone) {
            Ok(_) => {
                return Err(
                    "A previous removal recovery file needs attention before trying again".into(),
                )
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("Oxideshelf could not inspect its app folder".into()),
        }
        fs::rename(&file, &tombstone)
            .map_err(|_| "Oxideshelf could not stage the app file for removal")?;
        if let Err(error) = process::remove_desktop(&shared.data_home, &id) {
            let _ = fs::rename(&tombstone, &file);
            return Err(error);
        }
        records.remove(&id.0);
        if let Err(error) = shared.store.write(&records) {
            let _ = fs::rename(&tombstone, &file);
            let name = shared
                .catalog
                .lock()
                .ok()
                .and_then(|catalog| {
                    catalog
                        .apps
                        .iter()
                        .find(|app| app.app.id == id.0)
                        .map(|app| app.app.name.clone())
                })
                .unwrap_or_else(|| id.0.clone());
            let _ = process::write_desktop(&shared.data_home, &id, &name, &file);
            return Err(error);
        }
        let _ = fs::remove_file(&tombstone);
        if let Ok(mut state) = shared.records.lock() {
            *state = records;
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            notify(
                shared,
                Event::State {
                    app: id,
                    state: AppState::NotInstalled,
                },
            );
            publish_catalog(shared);
        }
        Err(e) => fail(shared, Some(id), e),
    }
}

fn open(shared: &Shared, id: AppId) {
    let result = (|| {
        if !id.is_valid() {
            return Err("The app id is invalid; refresh the catalog and try again".to_owned());
        }
        let catalog = shared
            .catalog
            .lock()
            .map_err(|_| "The catalog is unavailable")?;
        let source = catalog
            .apps
            .iter()
            .find(|app| app.app.id == id.0)
            .ok_or("The app is not in the catalog; refresh the catalog and try again")?;
        if let Some(record) = shared.store.read()?.get(&id.0).cloned() {
            let path = shared.store.checked_app_file(&id, &record.file)?;
            process::open_managed(&path)?;
            Ok(AppState::Installed {
                version: Some(record.version),
                found: false,
            })
        } else if process::find_external(source, &shared.locations).is_some() {
            process::open_external(source, &shared.locations)?;
            Ok(AppState::Installed {
                version: process::find_external(source, &shared.locations).flatten(),
                found: true,
            })
        } else {
            Err("This app is not installed; install it before opening it".into())
        }
    })();
    match result {
        Ok(state) => notify(shared, Event::State { app: id, state }),
        Err(e) => fail(shared, Some(id), e),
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
    #[cfg(target_os = "linux")]
    let result = std::process::Command::new("xdg-open")
        .arg(url.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|child| {
            let mut child = child;
            thread::spawn(move || {
                let _ = child.wait();
            });
        });
    #[cfg(not(target_os = "linux"))]
    let result: Result<(), std::io::Error> = Err(std::io::Error::other("unsupported"));
    if result.is_err() {
        fail(
            shared,
            None,
            "The project link could not be opened; install xdg-open and try again",
        );
    }
}

#[cfg(test)]
fn start_with_test_origin(
    paths: Paths,
    wake: Box<dyn Fn() + Send + Sync>,
    origin: String,
) -> Engine {
    start_with_network(paths, wake, network::test_config(origin))
}

#[cfg(test)]
mod tests;
