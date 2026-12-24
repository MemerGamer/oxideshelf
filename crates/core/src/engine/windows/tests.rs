//! The Windows steps with a small `.zip` and a small `.exe`, served from this computer. They
//! run on every system with a fake host; on Windows `real` runs them with the real one.
use super::*;
use crate::zipcheck::testzip::{zip, Part};
use crate::{
    catalog::{fixture_json, Catalog},
    network,
    platform::{windows_install::testing::TestHost, SystemLocations},
    store::Store,
    Event,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{atomic::AtomicUsize, mpsc, Arc, Mutex},
    thread,
};

const NAME: &str = "Sample Client";

/// One release of the sample app: the file that the catalog names and the file that is served.
struct Release {
    version: String,
    released: String,
    file_name: String,
    served: Vec<u8>,
    sha256: String,
    size: u64,
}
impl Release {
    fn new(number: u32, file_name: &str, bytes: Vec<u8>) -> Self {
        Self {
            version: format!("v{number}"),
            released: format!("2026-12-{:02}T00:00:00Z", 10 + number),
            file_name: file_name.to_owned(),
            sha256: hex_digest(&bytes),
            size: bytes.len() as u64,
            served: bytes,
        }
    }
    fn zip(number: u32, files: &[(&str, &[u8])]) -> Self {
        Self::new(number, &format!("sample-{number}.zip"), zip_bytes(files))
    }
    fn exe(number: u32, bytes: &[u8]) -> Self {
        Self::new(number, &format!("sample-{number}.exe"), bytes.to_vec())
    }
    /// The server sends other bytes than the catalog describes.
    fn serving(mut self, bytes: &[u8]) -> Self {
        self.served = bytes.to_vec();
        self
    }
    fn url(&self) -> String {
        format!(
            "https://github.com/example/sample/releases/download/{}/{}",
            self.version, self.file_name
        )
    }
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let parts: Vec<Part> = files
        .iter()
        .map(|(name, bytes)| Part::file(name, bytes).deflated())
        .collect();
    zip(&parts)
}

/// The catalog of the sample app with the Windows file of `release`.
fn catalog_bytes(release: &Release) -> Vec<u8> {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["other_systems"] = serde_json::json!([
        {"system": "windows", "arch": "universal", "asset": r"^sample-[0-9a-z-]+\.(zip|exe|msi)$"}
    ]);
    value["apps"][0]["live"]["version"] = release.version.clone().into();
    value["apps"][0]["live"]["released"] = release.released.clone().into();
    value["apps"][0]["live"]["other_systems"] = serde_json::json!([{
        "name": release.file_name,
        "url": release.url(),
        "size": release.size,
        "sha256": release.sha256,
    }]);
    serde_json::to_vec(&value).unwrap()
}

/// A web server for the test: it answers with the file of a path, and counts the requests.
struct Server {
    origin: String,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    requests: Arc<AtomicUsize>,
}
impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let files: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::default();
        let requests = Arc::new(AtomicUsize::new(0));
        let (served, counted) = (files.clone(), requests.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let (served, counted) = (served.clone(), counted.clone());
                thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") && head.len() < 8192 {
                        if stream.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                    counted.fetch_add(1, Ordering::SeqCst);
                    let body = served.lock().unwrap().get(&path).cloned();
                    let response = match body {
                        Some(body) => {
                            let mut response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            )
                            .into_bytes();
                            response.extend_from_slice(&body);
                            response
                        }
                        None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                    };
                    let _ = stream.write_all(&response);
                });
            }
        });
        Self {
            origin,
            files,
            requests,
        }
    }
    fn publish(&self, release: &Release) {
        let path = format!(
            "/example/sample/releases/download/{}/{}",
            release.version, release.file_name
        );
        let mut files = self.files.lock().unwrap();
        files.insert(path, release.served.clone());
        files.insert(
            "/oxideshelf/catalog.json".to_owned(),
            catalog_bytes(release),
        );
    }
    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

struct World {
    _temp: tempfile::TempDir,
    data: PathBuf,
    cache: PathBuf,
    server: Server,
    _events: Mutex<Vec<mpsc::Receiver<Event>>>,
}
impl World {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let cache = temp.path().join("cache");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&cache).unwrap();
        Self {
            _temp: temp,
            data,
            cache,
            server: Server::start(),
            _events: Mutex::default(),
        }
    }
    fn store(&self) -> Store {
        let mut store = Store::new(&self.data);
        // The apps are folders of one app each, also when the tests run on a Mac.
        store.bundles = false;
        store
    }
    fn app_dir(&self) -> PathBuf {
        self.store().app_dir(&sample()).unwrap()
    }
    /// A launcher that knows the catalog with `release`, as after a start.
    fn shared(&self, release: &Release) -> Shared {
        self.server.publish(release);
        let (events, receiver) = mpsc::channel();
        self._events.lock().unwrap().push(receiver);
        Shared {
            store: self.store(),
            data_home: self.data.clone(),
            cache_home: self.cache.clone(),
            locations: SystemLocations::for_data_dir(&self.data),
            network: network::test_config(self.server.origin.clone()),
            agent: network::agent(),
            catalog: Mutex::new(Catalog::parse(&catalog_bytes(release)).unwrap()),
            icons: Mutex::new(BTreeMap::new()),
            records: Mutex::new(BTreeMap::new()),
            found: Mutex::new(BTreeMap::new()),
            busy: Mutex::new(BTreeMap::new()),
            transfers: super::super::TransferGate::new(),
            requests: super::super::TransferGate::new(),
            warming_icons: AtomicBool::new(false),
            warm_icons_again: AtomicBool::new(false),
            events,
            wake: Arc::new(|| {}),
        }
    }
    fn install(
        &self,
        host: &dyn Host,
        release: &Release,
        updating: bool,
    ) -> Result<InstalledRecord, String> {
        let shared = self.shared(release);
        install_with(
            host,
            &shared,
            &sample(),
            &AtomicBool::new(false),
            updating,
            &network::download_agent(),
        )
    }
    fn remove(&self, host: &dyn Host) -> Result<(), String> {
        let shared = self.shared(&Release::exe(1, b"unused"));
        remove_with(host, &shared, &sample())
    }
    fn version(&self) -> Option<String> {
        self.store()
            .read()
            .unwrap()
            .get("sample")
            .map(|record| record.version.clone())
    }
}

fn sample() -> AppId {
    AppId("sample".into())
}
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = match fs::read_dir(dir) {
        Ok(entries) => entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    names.sort();
    names
}
fn read(dir: &Path, relative: &str) -> String {
    fs::read_to_string(dir.join(relative)).unwrap()
}

// The steps that every host has to get right. `lock` makes a running program: it returns what
// ends it again.
type Lock<'a, 'b> = &'a dyn Fn(&Path) -> Box<dyn FnOnce() + 'b>;

fn install_update_and_remove(world: &World, host: &dyn Host, lock: Lock<'_, '_>) {
    let app = world.app_dir();
    let v1 = Release::zip(
        1,
        &[
            ("Sample-1/Sample.exe", b"program 1"),
            ("Sample-1/data/a.txt", b"a"),
        ],
    );
    let record = world.install(host, &v1, false).unwrap();
    assert_eq!(record.file, "current/Sample.exe");
    assert_eq!(record.version, "v1");
    assert_eq!(record.sha256, v1.sha256);
    assert_eq!(names(&app), ["current"]);
    assert_eq!(read(&app, "current/Sample.exe"), "program 1");
    assert_eq!(read(&app, "current/data/a.txt"), "a");
    assert_eq!(read(&app, "current/.oxideshelf-release").trim(), v1.sha256);
    assert_eq!(world.version().as_deref(), Some("v1"));

    // A running program stops the update before anything is downloaded.
    let requests = world.server.requests();
    let v2 = Release::zip(
        2,
        &[
            ("Sample-2/Sample.exe", b"program 2"),
            ("Sample-2/new.dll", b"n"),
        ],
    );
    let release = lock(&app.join("current"));
    let error = world.install(host, &v2, true).unwrap_err();
    assert!(error.contains("Close it"), "{error}");
    assert!(error.contains("still works"), "{error}");
    assert_eq!(world.server.requests(), requests);
    assert_eq!(names(&app), ["current"]);
    assert_eq!(read(&app, "current/Sample.exe"), "program 1");
    assert_eq!(world.version().as_deref(), Some("v1"));
    // So does a removal.
    let error = world.remove(host).unwrap_err();
    assert!(error.contains("nothing was removed"), "{error}");
    assert_eq!(read(&app, "current/Sample.exe"), "program 1");
    assert_eq!(world.version().as_deref(), Some("v1"));
    release();

    let record = world.install(host, &v2, true).unwrap();
    assert_eq!(record.version, "v2");
    assert_eq!(names(&app), ["current"]);
    assert_eq!(read(&app, "current/Sample.exe"), "program 2");
    assert_eq!(read(&app, "current/new.dll"), "n");
    assert!(!app.join("current/data").exists());
    assert_eq!(world.version().as_deref(), Some("v2"));

    world.remove(host).unwrap();
    assert!(!app.exists());
    assert_eq!(world.version(), None);
    assert_eq!(names(&world.store().apps_dir()), Vec::<String>::new());
}

fn files_of_the_app_are_kept(world: &World, host: &dyn Host) {
    let app = world.app_dir();
    let release = |number: u32| {
        Release::zip(
            number,
            &[
                ("Sample/Sample.exe", format!("program {number}").as_bytes()),
                ("Sample/config.ini", b"default"),
                ("Sample/portable.txt", b"keeps its data in this folder"),
            ],
        )
    };
    world.install(host, &release(1), false).unwrap();
    // The app writes its settings and data next to itself.
    let data = app.join("current").join("SampleData");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("inbox.db"), b"letters").unwrap();
    fs::write(app.join("current/config.ini"), b"dark").unwrap();
    let intact = |version: &str| {
        assert_eq!(names(&app), ["current"]);
        assert_eq!(read(&app, "current/Sample.exe"), version);
        assert_eq!(read(&app, "current/SampleData/inbox.db"), "letters");
        assert_eq!(read(&app, "current/config.ini"), "dark");
    };
    world.install(host, &release(2), true).unwrap();
    intact("program 2");
    // A second update still knows which files are the app's own.
    world.install(host, &release(3), true).unwrap();
    intact("program 3");

    world.remove(host).unwrap();
    assert_eq!(world.version(), None);
    assert_eq!(names(&app), ["kept"]);
    assert_eq!(read(&app, "kept/SampleData/inbox.db"), "letters");
    assert_eq!(
        names(&app.join("kept")),
        [".oxideshelf-files", "SampleData", "config.ini"]
    );
    // The next start leaves them alone, and the next install brings them back.
    assert!(world.store().recover().unwrap().is_empty());
    assert_eq!(read(&app, "kept/SampleData/inbox.db"), "letters");
    world.install(host, &release(4), false).unwrap();
    intact("program 4");
}

#[test]
fn files_that_the_app_made_survive_updates_and_a_removal() {
    files_of_the_app_are_kept(&World::new(), &TestHost::default());
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn files_that_a_removal_could_not_save_stop_the_next_install_before_the_download() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    let release = Release::zip(1, &[("Sample/Sample.exe", b"program")]);
    world.install(&host, &release, false).unwrap();
    fs::write(app.join("current/inbox.db"), b"letters").unwrap();
    let bad = crate::platform::windows_install::testing::bad_file_name();
    fs::write(app.join("current").join(&bad), b"x").unwrap();
    let place = app.join(".removing").display().to_string();

    let error = world.remove(&host).unwrap_err();
    assert!(error.contains("was removed, but not its files"), "{error}");
    assert!(error.contains(&place), "{error}");
    assert_eq!(world.version(), None);
    let error = world.install(&host, &release, false).unwrap_err();
    assert!(error.contains(&place), "{error}");
    assert_eq!(world.version(), None);
    assert_eq!(read(&app, ".removing/inbox.db"), "letters");

    fs::remove_file(app.join(".removing").join(bad)).unwrap();
    world.install(&host, &release, false).unwrap();
    assert_eq!(names(&app), ["current"]);
    assert_eq!(read(&app, "current/inbox.db"), "letters");
}

fn fake_lock<'a>(host: &'a TestHost) -> impl Fn(&Path) -> Box<dyn FnOnce() + 'a> + 'a {
    move |_| {
        host.set_probe_locked(true);
        Box::new(move || host.set_probe_locked(false))
    }
}

#[test]
fn a_zip_is_installed_updated_and_removed() {
    let world = World::new();
    let host = TestHost::default();
    let lock = fake_lock(&host);
    install_update_and_remove(&world, &host, &lock);
    assert!(host.menu().is_empty());
}

#[test]
fn every_unpacked_file_carries_the_internet_mark_and_the_start_menu_points_to_the_program() {
    let world = World::new();
    let host = TestHost::default();
    let v1 = Release::zip(
        1,
        &[
            ("Sample-1/bin/Sample.exe", b"p"),
            ("Sample-1/readme.txt", b"r"),
        ],
    );
    world.install(&host, &v1, false).unwrap();
    let app = world.app_dir();
    let mut marked: Vec<String> = host
        .marked()
        .iter()
        .map(|(file, zone)| {
            assert!(zone.contains("ZoneId=3"), "{zone}");
            assert!(zone.contains(&v1.url()), "{zone}");
            assert!(zone.contains("https://github.com/example/sample/releases"));
            // The mark was written before the folder moved to `current`.
            assert!(file.starts_with(app.join(".new")), "{file:?}");
            file.strip_prefix(app.join(".new"))
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    marked.sort();
    assert_eq!(marked, ["bin/Sample.exe", "readme.txt"]);
    let menu = host.menu();
    assert_eq!(menu.len(), 1);
    let (id, program) = &menu[&format!("{NAME} (sample).lnk")];
    assert_eq!(id, "sample");
    assert_eq!(program, &app.join("current").join("bin").join("Sample.exe"));
}

#[test]
fn a_renamed_app_keeps_one_start_menu_entry() {
    let world = World::new();
    let host = TestHost::default();
    let install = |number: u32, name: &str| {
        let shared = world.shared(&Release::exe(number, format!("MZ {number}").as_bytes()));
        shared.catalog.lock().unwrap().apps[0].app.name = name.into();
        install_with(
            &host,
            &shared,
            &sample(),
            &AtomicBool::new(false),
            number > 1,
            &network::download_agent(),
        )
        .unwrap();
        host.menu().into_keys().collect::<Vec<_>>()
    };
    assert_eq!(install(1, "Sample Client"), ["Sample Client (sample).lnk"]);
    assert_eq!(install(2, "SAMPLE client"), ["SAMPLE client (sample).lnk"]);
    assert_eq!(install(3, "SAMPLE client?"), ["SAMPLE client (sample).lnk"]);
    assert_eq!(install(4, "Sample"), ["Sample.lnk"]);
    world.remove(&host).unwrap();
    assert!(host.menu().is_empty());
}

#[test]
fn a_single_exe_is_installed_under_the_id_and_removed() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    let v1 = Release::exe(1, b"MZ single program");
    let record = world.install(&host, &v1, false).unwrap();
    assert_eq!(record.file, "current/sample.exe");
    assert_eq!(names(&app), ["current"]);
    assert_eq!(read(&app, "current/sample.exe"), "MZ single program");
    assert_eq!(host.marked().len(), 1);
    let v2 = Release::exe(2, b"MZ single program 2");
    world.install(&host, &v2, true).unwrap();
    assert_eq!(read(&app, "current/sample.exe"), "MZ single program 2");
    assert_eq!(names(&app), ["current"]);
    world.remove(&host).unwrap();
    assert!(!app.exists());
    assert!(host.menu().is_empty());
}

#[test]
fn a_failed_update_leaves_the_old_version_working() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    let v1 = Release::zip(1, &[("Sample.exe", b"program 1")]);
    world.install(&host, &v1, false).unwrap();
    let menu = host.menu();
    let v2 = Release::zip(2, &[("Sample.exe", b"program 2")]);
    let intact = |what: &str| {
        assert_eq!(names(&app), ["current"], "{what}");
        assert_eq!(read(&app, "current/Sample.exe"), "program 1", "{what}");
        assert_eq!(world.version().as_deref(), Some("v1"), "{what}");
        assert_eq!(host.menu(), menu, "{what}");
    };

    // Something holds the folder at the moment of the swap.
    host.refuse_renaming("current");
    let error = world.install(&host, &v2, true).unwrap_err();
    assert!(error.contains("is open"), "{error}");
    intact("locked folder");
    host.allow_renaming();

    // The new folder cannot be put in place; the old one comes back.
    host.refuse_renaming(".new");
    let error = world.install(&host, &v2, true).unwrap_err();
    assert!(error.contains("unchanged"), "{error}");
    intact("new folder refused");
    host.allow_renaming();

    // The Start menu fails after the swap; the swap is undone.
    host.set_fail_menu(true);
    let error = world.install(&host, &v2, true).unwrap_err();
    assert!(error.contains("Start menu"), "{error}");
    host.set_fail_menu(false);
    intact("menu failed");

    // Files that cannot carry the internet mark are not installed.
    host.set_fail_marks(true);
    let error = world.install(&host, &v2, true).unwrap_err();
    assert!(error.contains("internet"), "{error}");
    host.set_fail_marks(false);
    intact("no mark");

    // The download is not the one the catalog describes.
    let bad = Release::zip(2, &[("Sample.exe", b"program 2")]).serving(b"something else");
    let error = world.install(&host, &bad, true).unwrap_err();
    assert!(
        error.contains("size") || error.contains("SHA-256"),
        "{error}"
    );
    let same_size = vec![b'x'; v2.served.len()];
    let bad = Release::zip(2, &[("Sample.exe", b"program 2")]).serving(&same_size);
    let error = world.install(&host, &bad, true).unwrap_err();
    assert!(error.contains("SHA-256"), "{error}");
    intact("bad download");

    // After all that, the update works.
    world.install(&host, &v2, true).unwrap();
    assert_eq!(read(&app, "current/Sample.exe"), "program 2");
}

#[test]
fn an_archive_that_is_not_safe_is_not_unpacked() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    for (path, why) in [
        ("../evil.exe", "not safe"),
        ("C:\\evil.exe", "not safe"),
        ("Sample.exe:hidden", "not safe"),
        ("aux.exe", "reserved"),
        ("/evil.exe", "not safe"),
    ] {
        let release = Release::zip(1, &[("Sample.exe", b"fine"), (path, b"evil")]);
        let error = world.install(&host, &release, false).unwrap_err();
        assert!(error.contains("not safe"), "{path}: {error}");
        assert!(error.contains(why), "{path}: {error}");
        assert!(names(&app).is_empty(), "{path}: {:?}", names(&app));
        assert!(host.marked().is_empty());
        assert_eq!(world.version(), None);
    }
    let release = Release::zip(1, &[("Sample.exe", b"fine")]);
    world.install(&host, &release, false).unwrap();
}

#[test]
fn an_archive_without_a_clear_program_is_refused() {
    let world = World::new();
    let host = TestHost::default();
    let release = Release::zip(1, &[("readme.txt", b"x")]);
    let error = world.install(&host, &release, false).unwrap_err();
    assert!(error.contains("no program"), "{error}");
    let release = Release::zip(1, &[("a.exe", b"x"), ("b.exe", b"y")]);
    let error = world.install(&host, &release, false).unwrap_err();
    assert!(error.contains("more than one program"), "{error}");
    assert!(names(&world.app_dir()).is_empty());
}

#[test]
fn an_installer_is_never_installed_by_the_launcher() {
    let world = World::new();
    let host = TestHost::default();
    let mut release = Release::exe(1, b"MZ setup");
    release.file_name = "sample-1-setup.exe".into();
    let error = world.install(&host, &release, false).unwrap_err();
    assert!(error.contains("no portable Windows file"), "{error}");
    assert_eq!(world.server.requests(), 0);
    assert!(host.marked().is_empty());
}

#[test]
fn a_folder_that_the_launcher_did_not_make_is_not_removed() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    world
        .install(&host, &Release::zip(1, &[("Sample.exe", b"p")]), false)
        .unwrap();
    fs::remove_file(app.join("current/.oxideshelf-release")).unwrap();
    fs::write(app.join("current/mine.txt"), b"mine").unwrap();
    let error = world.remove(&host).unwrap_err();
    assert!(error.contains("not made by Oxideshelf"), "{error}");
    assert_eq!(read(&app, "current/mine.txt"), "mine");
    assert_eq!(world.version().as_deref(), Some("v1"));
    assert_eq!(host.menu().len(), 1);
}

#[test]
fn a_removal_that_cannot_write_the_menu_leaves_the_app_as_it_was() {
    let world = World::new();
    let host = TestHost::default();
    let app = world.app_dir();
    world
        .install(&host, &Release::zip(1, &[("Sample.exe", b"p")]), false)
        .unwrap();
    host.set_fail_menu(true);
    assert!(world.remove(&host).is_err());
    assert_eq!(names(&app), ["current"]);
    assert_eq!(world.version().as_deref(), Some("v1"));
}

#[test]
fn a_canceled_install_changes_nothing() {
    let world = World::new();
    let host = TestHost::default();
    let shared = world.shared(&Release::exe(1, b"MZ"));
    let error = install_with(
        &host,
        &shared,
        &sample(),
        &AtomicBool::new(true),
        false,
        &network::download_agent(),
    )
    .unwrap_err();
    assert!(error.contains("canceled"), "{error}");
    assert!(names(&world.app_dir()).is_empty());
}

#[test]
fn an_update_needs_an_install_and_an_install_needs_no_record() {
    let world = World::new();
    let host = TestHost::default();
    let v1 = Release::exe(1, b"MZ");
    let error = world.install(&host, &v1, true).unwrap_err();
    assert!(error.contains("not managed"), "{error}");
    world.install(&host, &v1, false).unwrap();
    let error = world.install(&host, &v1, false).unwrap_err();
    assert!(error.contains("already managed"), "{error}");
}

#[cfg(windows)]
mod real {
    //! The same steps with the real marks, the real locks and a real running program.
    use super::*;
    use crate::{platform::windows_install::SystemHost, Command};
    use std::{
        os::windows::fs::OpenOptionsExt,
        process::{Child, Command as Process},
        time::{Duration, Instant},
    };

    fn host(world: &World) -> SystemHost {
        SystemHost::new(world.data.join("menu"))
    }

    /// A file that is open for writing and that others may only read: what a running program
    /// looks like to them.
    fn hold_file(path: PathBuf) -> impl FnOnce() {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(1) // FILE_SHARE_READ
            .open(path)
            .unwrap();
        move || drop(file)
    }

    #[test]
    fn the_real_host_installs_updates_and_removes() {
        let world = World::new();
        let host = host(&world);
        let held = |current: &Path| -> Box<dyn FnOnce()> {
            Box::new(hold_file(current.join("Sample.exe")))
        };
        install_update_and_remove(&world, &host, &held);
    }

    #[test]
    fn the_real_host_keeps_the_files_that_the_app_made() {
        let world = World::new();
        let host = host(&world);
        files_of_the_app_are_kept(&world, &host);
    }

    #[test]
    fn the_downloaded_files_keep_the_mark_of_the_web_and_the_shortcut_opens() {
        let world = World::new();
        let host = host(&world);
        let v1 = Release::zip(
            1,
            &[
                ("Sample-1/Sample.exe", b"MZ"),
                ("Sample-1/lib/a.dll", b"dll"),
            ],
        );
        world.install(&host, &v1, false).unwrap();
        let current = world.app_dir().join("current");
        for file in ["Sample.exe", "lib/a.dll"] {
            let stream = format!("{}:Zone.Identifier", current.join(file).display());
            let mark = fs::read_to_string(&stream).unwrap_or_else(|e| panic!("{stream}: {e}"));
            assert!(mark.contains("[ZoneTransfer]"), "{mark}");
            assert!(mark.contains("ZoneId=3"), "{mark}");
            assert!(mark.contains(&v1.url()), "{mark}");
        }
        // The shortcut is read back with the tool of Windows that opens shortcuts.
        let shortcut = world.data.join("menu").join("Sample Client (sample).lnk");
        assert!(shortcut.is_file());
        let output = Process::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:OXIDESHELF_LNK); \
                 'TARGET=' + $s.TargetPath; 'DIR=' + $s.WorkingDirectory; 'NAME=' + $s.Description",
            ])
            .env("OXIDESHELF_LNK", &shortcut)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{text} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let field = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key))
                .unwrap_or_else(|| panic!("{key} is not in {text}"))
                .trim()
                .to_owned()
        };
        // Windows may give the long form of a short folder name: compare what the paths are.
        let same = |a: String, b: &Path| {
            let long = |path: &Path| fs::canonicalize(path).unwrap().display().to_string();
            assert_eq!(long(Path::new(&a)).to_lowercase(), long(b).to_lowercase());
        };
        same(field("TARGET="), &current.join("Sample.exe"));
        same(field("DIR="), &current);
        assert_eq!(field("NAME="), NAME);
        world.remove(&host).unwrap();
        assert!(!shortcut.exists());
    }

    /// Stops the program that a test started, also when the test fails.
    struct Running(Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The program that the next test starts: it does nothing until it is told to.
    #[test]
    fn hold_still() {
        if std::env::var_os("OXIDESHELF_HOLD_STILL").is_some() {
            thread::sleep(Duration::from_secs(120));
        }
    }

    #[test]
    fn a_program_that_is_running_stops_an_update_and_a_removal() {
        let world = World::new();
        let host = host(&world);
        let app = world.app_dir();
        let v1 = Release::zip(1, &[("Sample-1/Sample.exe", b"MZ one")]);
        world.install(&host, &v1, false).unwrap();
        // The program of the app is this test program, started from the app folder.
        let program = app.join("current").join("Sample.exe");
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let child = Process::new(&program)
            .args([
                "--exact",
                "engine::windows::tests::real::hold_still",
                "--nocapture",
            ])
            .env("OXIDESHELF_HOLD_STILL", "1")
            .spawn()
            .unwrap();
        let _running = Running(child);
        let started = Instant::now();
        while fs::OpenOptions::new().write(true).open(&program).is_ok() {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "it did not start"
            );
            thread::sleep(Duration::from_millis(50));
        }

        let v2 = Release::zip(2, &[("Sample-2/Sample.exe", b"MZ two")]);
        // The launcher sees the running program and says so before it downloads anything.
        let requests = world.server.requests();
        let error = world.install(&host, &v2, true).unwrap_err();
        assert!(error.contains("Close it"), "{error}");
        assert_eq!(world.server.requests(), requests);
        let error = world.remove(&host).unwrap_err();
        assert!(error.contains("nothing was removed"), "{error}");
        assert!(program.is_file());
        assert_eq!(names(&app), ["current"]);
        assert_eq!(world.version().as_deref(), Some("v1"));

        drop(_running);
        // The program stopped: the update and the removal work.
        let started = Instant::now();
        loop {
            match world.install(&host, &v2, true) {
                Ok(_) => break,
                Err(error) => {
                    assert!(started.elapsed() < Duration::from_secs(20), "{error}");
                    thread::sleep(Duration::from_millis(200));
                }
            }
        }
        assert_eq!(read(&app, "current/Sample.exe"), "MZ two");
        world.remove(&host).unwrap();
        assert!(!app.exists());
    }

    #[test]
    fn the_engine_installs_updates_and_removes_through_its_commands() {
        let world = World::new();
        let v1 = Release::zip(1, &[("Sample-1/Sample.exe", b"MZ one")]);
        world.server.publish(&v1);
        let folder = world.cache.join(platform::DIR_NAME);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("catalog.json"), catalog_bytes(&v1)).unwrap();
        let engine = super::super::super::start_with_network(
            crate::Paths {
                data_dir: world.data.clone(),
                cache_dir: world.cache.clone(),
            },
            Box::new(|| {}),
            network::test_config(world.server.origin.clone()),
        );
        let wait = |wanted: &dyn Fn(&crate::Entry) -> bool| {
            let until = Instant::now() + Duration::from_secs(30);
            let mut last = String::from("nothing");
            while Instant::now() < until {
                for event in engine.poll() {
                    match event {
                        Event::Catalog(snapshot) => {
                            if let Some(entry) =
                                snapshot.entries.iter().find(|e| e.app.id == "sample")
                            {
                                last = format!("{:?} {:?}", entry.offer, entry.state);
                                if wanted(entry) {
                                    return;
                                }
                            }
                        }
                        Event::Failed { message, .. } => panic!("{message}"),
                        _ => {}
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
            panic!("the state did not come; the last was {last}");
        };
        let installed = |version: &'static str| {
            move |entry: &crate::Entry| {
                matches!(
                    &entry.state,
                    crate::AppState::Installed { version: Some(v), found: false } if v == version
                )
            }
        };
        let sample = AppId("sample".into());
        engine.send(Command::Install {
            app: sample.clone(),
        });
        wait(&installed("v1"));
        assert!(world.app_dir().join("current/Sample.exe").is_file());

        let v2 = Release::zip(2, &[("Sample-2/Sample.exe", b"MZ two")]);
        world.server.publish(&v2);
        engine.send(Command::Refresh);
        wait(&|entry| matches!(entry.state, crate::AppState::UpdateAvailable { .. }));
        engine.send(Command::Update {
            app: sample.clone(),
        });
        wait(&installed("v2"));
        let program = world.app_dir().join("current/Sample.exe");
        assert_eq!(fs::read_to_string(&program).unwrap(), "MZ two");
        let stream = format!("{}:Zone.Identifier", program.display());
        assert!(fs::read_to_string(stream).unwrap().contains("ZoneId=3"));

        // A launcher that starts later repairs what an interrupted update left behind.
        drop(engine);
        let app = world.app_dir();
        fs::create_dir(app.join(".new")).unwrap();
        fs::write(app.join(".download.part"), b"half").unwrap();
        assert!(world.store().recover().unwrap().is_empty());
        assert_eq!(names(&app), ["current"]);

        let engine = super::super::super::start_with_network(
            crate::Paths {
                data_dir: world.data.clone(),
                cache_dir: world.cache.clone(),
            },
            Box::new(|| {}),
            network::test_config(world.server.origin.clone()),
        );
        engine.send(Command::Remove { app: sample });
        let until = Instant::now() + Duration::from_secs(30);
        while world.app_dir().exists() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!world.app_dir().exists());
        assert_eq!(world.version(), None);
    }
}
