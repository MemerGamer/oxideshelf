//! Installs, updates and removes a dummy app through the real engine code, with a local server
//! in place of GitHub. Runs on every Unix system with `.zip` files. On a Mac it also makes real
//! `.dmg` and `.zip` files with the system tools. No real app is downloaded or started.
use super::*;
use crate::{
    catalog::{fixture_json, Catalog},
    media, network,
    zipcheck::testzip::{zip, Part},
    Event,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Read, Write},
    net::TcpListener,
    os::unix::fs::{symlink, PermissionsExt},
    sync::{
        atomic::AtomicBool,
        mpsc::{self, Receiver},
        Mutex,
    },
    thread,
};
use tempfile::TempDir;

const BUNDLE: &str = "Sample Client.app";

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

struct Harness {
    _temp: TempDir,
    shared: Shared,
    events: Receiver<Event>,
    files: Files,
}

fn harness() -> Harness {
    let temp = tempfile::tempdir().unwrap();
    let data_home = temp.path().join("data");
    let cache_home = temp.path().join("cache");
    fs::create_dir_all(&data_home).unwrap();
    fs::create_dir_all(&cache_home).unwrap();
    let (origin, files) = serve_files();
    let mut store = Store::new(&data_home);
    store.bundles = true;
    let catalog = Catalog::parse(&fixture_json()).unwrap();
    let icons = media::load_icons(&cache_home, &catalog);
    let (events, receiver) = mpsc::channel();
    let shared = Shared {
        store,
        data_home: data_home.clone(),
        cache_home,
        locations: SystemLocations::for_data_dir(&data_home),
        network: network::test_config(origin),
        agent: network::agent(),
        catalog: Mutex::new(catalog),
        icons: Mutex::new(icons),
        records: Mutex::new(BTreeMap::new()),
        found: Mutex::new(BTreeMap::new()),
        busy: Mutex::new(BTreeMap::new()),
        transfers: TransferGate::new(),
        requests: TransferGate::new(),
        warming_icons: AtomicBool::new(false),
        warm_icons_again: AtomicBool::new(false),
        events,
        wake: Arc::new(|| {}),
    };
    Harness {
        _temp: temp,
        shared,
        events: receiver,
        files,
    }
}

/// Answers `GET .../<file name>` with the bytes stored under that name.
fn serve_files() -> (String, Files) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let files: Files = Arc::default();
    let served = files.clone();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0; 4096];
            let count = stream.read(&mut request).unwrap_or(0);
            let text = String::from_utf8_lossy(&request[..count]).into_owned();
            let name = text
                .split_whitespace()
                .nth(1)
                .and_then(|path| path.rsplit('/').next())
                .unwrap_or_default()
                .to_owned();
            let body = served.lock().unwrap().get(&name).cloned();
            let response = match body {
                Some(body) => {
                    let mut out = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    out.extend_from_slice(&body);
                    out
                }
                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            };
            let _ = stream.write_all(&response);
        }
    });
    (origin, files)
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The catalog says that `file` (with these bytes) is release `version`.
fn publish(h: &Harness, version: &str, file: &str, bytes: &[u8], listed: Option<&[u8]>) {
    let day = if version == "v1" {
        "2026-12-17"
    } else {
        "2026-12-18"
    };
    let listed = listed.unwrap_or(bytes);
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["other_systems"] = serde_json::json!([
        {"system": "macos", "arch": "universal", "asset": r"^sample-[0-9.]+\.(zip|dmg)$"}
    ]);
    value["apps"][0]["live"]["version"] = version.into();
    value["apps"][0]["live"]["released"] = format!("{day}T00:00:00Z").into();
    value["apps"][0]["live"]["other_systems"] = serde_json::json!([{
        "name": file,
        "url": format!("https://github.com/example/sample/releases/download/{version}/{file}"),
        "size": bytes.len(),
        "sha256": hex(listed),
    }]);
    *h.shared.catalog.lock().unwrap() =
        Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    h.files
        .lock()
        .unwrap()
        .insert(file.to_owned(), bytes.to_vec());
}

fn run_install(h: &Harness, updating: bool) -> Result<InstalledRecord, String> {
    let id = AppId("sample".into());
    let cancel = AtomicBool::new(false);
    let agent = network::download_agent();
    install(&h.shared, &id, &cancel, updating, &agent)
}

/// A dummy app in a `.zip`. `marker` says which release it is.
fn app_zip(marker: &str) -> Vec<u8> {
    app_zip_named(BUNDLE, marker)
}
fn app_zip_named(bundle: &str, marker: &str) -> Vec<u8> {
    let inside = |path: &str| format!("{bundle}/{path}");
    zip(&[
        Part::dir(&format!("{bundle}/")),
        Part::file(&inside("Contents/Info.plist"), b"<plist/>"),
        Part::program(&inside("Contents/MacOS/sample"), b"#!/bin/sh\nexit 0\n").deflated(),
        Part::file(&inside("Contents/Resources/version.txt"), marker.as_bytes()),
        Part::link(&inside("Contents/Resources/info"), "../Info.plist"),
    ])
}

fn bundles(h: &Harness) -> PathBuf {
    h.shared.store.bundles_dir()
}
fn marker(h: &Harness) -> String {
    fs::read_to_string(
        bundles(h)
            .join(BUNDLE)
            .join("Contents/Resources/version.txt"),
    )
    .unwrap()
}
/// Nothing but the apps and the work folders may be left in the apps folder.
fn assert_no_leftovers(h: &Harness) {
    let names: Vec<String> = fs::read_dir(bundles(h))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.starts_with(STAGE_PREFIX)),
        "{names:?}"
    );
    let work = h.shared.store.app_dir(&AppId("sample".into())).unwrap();
    assert!(!work.join(".download.part").exists());
}
fn failures(h: &Harness) -> Vec<String> {
    h.events
        .try_iter()
        .filter_map(|event| match event {
            Event::Failed { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn a_zip_is_installed_checked_and_recorded() {
    let h = harness();
    let bytes = app_zip("v1");
    publish(&h, "v1", "sample-1.0.zip", &bytes, None);
    let record = run_install(&h, false).unwrap();
    assert_eq!(record.file, BUNDLE);
    assert_eq!(record.version, "v1");
    assert_eq!(record.sha256, hex(&bytes));
    assert_eq!(marker(&h), "v1");
    let app = bundles(&h).join(BUNDLE);
    let mode = |path: &str| fs::metadata(app.join(path)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("Contents/MacOS/sample"), 0o755);
    assert_eq!(mode("Contents/Info.plist"), 0o644);
    assert_eq!(
        fs::read_link(app.join("Contents/Resources/info")).unwrap(),
        Path::new("../Info.plist")
    );
    assert_no_leftovers(&h);
    // The record is on disk and `open` finds the app through it.
    let stored = h.shared.store.read().unwrap();
    assert_eq!(stored["sample"].file, BUNDLE);
    assert_eq!(h.shared.store.checked_bundle(BUNDLE).unwrap(), app);
    // The state of the app is the one of every system: busy states, then installed.
    assert!(matches!(
        h.shared.busy.lock().unwrap().get("sample"),
        Some(AppState::Checking)
    ));
    assert!(failures(&h).is_empty());
}

#[test]
fn installing_twice_and_updating_without_an_install_are_refused() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    assert!(run_install(&h, true).unwrap_err().contains("not managed"));
    run_install(&h, false).unwrap();
    let refused = run_install(&h, false).unwrap_err();
    assert!(refused.contains("already managed"), "{refused}");
    assert_eq!(marker(&h), "v1");
    assert_no_leftovers(&h);
}

#[test]
fn an_update_replaces_the_app_and_keeps_nothing_of_the_old_one() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    fs::write(
        bundles(&h)
            .join(BUNDLE)
            .join("Contents/Resources/only-in-v1.txt"),
        b"x",
    )
    .unwrap();
    publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
    let record = run_install(&h, true).unwrap();
    assert_eq!(record.version, "v2");
    assert_eq!(marker(&h), "v2");
    assert!(!bundles(&h)
        .join(BUNDLE)
        .join("Contents/Resources/only-in-v1.txt")
        .exists());
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v2");
    assert_no_leftovers(&h);
}

#[test]
fn an_update_that_names_the_app_differently_moves_to_the_new_name() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    publish(
        &h,
        "v2",
        "sample-2.0.zip",
        &app_zip_named("Sample Two.app", "v2"),
        None,
    );
    let record = run_install(&h, true).unwrap();
    assert_eq!(record.file, "Sample Two.app");
    assert!(bundles(&h).join("Sample Two.app").is_dir());
    assert!(!bundles(&h).join(BUNDLE).exists());
    assert_no_leftovers(&h);
}

#[test]
fn an_update_that_changes_only_the_case_of_the_name_keeps_the_installed_name() {
    let h = harness();
    publish(&h, "v1", "sample-1.zip", &app_zip("one"), None);
    run_install(&h, false).unwrap();
    publish(
        &h,
        "v2",
        "sample-1.zip",
        &app_zip_named(&BUNDLE.to_lowercase(), "two"),
        None,
    );
    let record = run_install(&h, true).unwrap();
    assert_eq!(record.file, BUNDLE);
    assert_eq!(marker(&h), "two");
    assert_no_leftovers(&h);
}

#[test]
fn a_second_app_with_the_same_name_says_which_app_has_it() {
    let h = harness();
    publish(&h, "v1", "sample-1.zip", &app_zip("one"), None);
    run_install(&h, false).unwrap();
    // The installed app belongs to another catalog entry.
    let mut records = h.shared.store.read().unwrap();
    let mut first = records.remove("sample").unwrap();
    first.name = Some("First App".into());
    records.insert("first".into(), first);
    h.shared.store.write(&records).unwrap();
    let error = run_install(&h, false).unwrap_err();
    assert!(error.contains("First App is installed"), "{error}");
    assert_eq!(marker(&h), "one");
}

#[test]
fn a_failed_update_leaves_the_old_version_working() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    let before = fs::read(h.shared.store.manifest_path()).unwrap();

    // 1. The file is not the one that the catalog lists.
    publish(
        &h,
        "v2",
        "sample-2.0.zip",
        &app_zip("v2"),
        Some(b"another file"),
    );
    assert!(run_install(&h, true).unwrap_err().contains("SHA-256"));
    // 2. The checksum is right, but the zip holds a name that leaves the folder.
    let evil = zip(&[
        Part::file(&format!("{BUNDLE}/Contents/Info.plist"), b"<plist/>"),
        Part::file("../../escaped.txt", b"x"),
    ]);
    publish(&h, "v2", "sample-2.0.zip", &evil, None);
    assert!(run_install(&h, true).unwrap_err().contains("not safe"));
    // 3. A file inside is damaged.
    let damaged = zip(&[
        Part::file(&format!("{BUNDLE}/Contents/Info.plist"), b"<plist/>"),
        Part {
            crc: Some(7),
            ..Part::program(&format!("{BUNDLE}/Contents/MacOS/sample"), b"x")
        },
    ]);
    publish(&h, "v2", "sample-2.0.zip", &damaged, None);
    assert!(run_install(&h, true).unwrap_err().contains("checksum"));
    // 4. The zip holds something that is not an app.
    let not_an_app = zip(&[Part::file(&format!("{BUNDLE}/readme.txt"), b"hi")]);
    publish(&h, "v2", "sample-2.0.zip", &not_an_app, None);
    assert!(run_install(&h, true).unwrap_err().contains("Info.plist"));
    // 5. A link leaves the app.
    let link = zip(&[
        Part::file(&format!("{BUNDLE}/Contents/Info.plist"), b"<plist/>"),
        Part::program(&format!("{BUNDLE}/Contents/MacOS/sample"), b"x"),
        Part::link(&format!("{BUNDLE}/Contents/up"), "../../.."),
    ]);
    publish(&h, "v2", "sample-2.0.zip", &link, None);
    assert!(run_install(&h, true).unwrap_err().contains("outside"));

    assert_eq!(marker(&h), "v1");
    assert_eq!(fs::read(h.shared.store.manifest_path()).unwrap(), before);
    assert!(!h._temp.path().join("escaped.txt").exists());
    assert_no_leftovers(&h);
    // The old version still opens its record, and the update works once the release is fixed.
    publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
    run_install(&h, true).unwrap();
    assert_eq!(marker(&h), "v2");
}

#[test]
fn an_update_that_cannot_take_its_place_puts_the_old_version_back() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    // The new release names its app like something that is already there and is not ours.
    let foreign = bundles(&h).join("Sample Two.app");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("mine.txt"), b"not from Oxideshelf").unwrap();
    publish(
        &h,
        "v2",
        "sample-2.0.zip",
        &app_zip_named("Sample Two.app", "v2"),
        None,
    );
    let error = run_install(&h, true).unwrap_err();
    assert!(error.contains("not installed by Oxideshelf"), "{error}");
    assert_eq!(marker(&h), "v1");
    assert_eq!(
        fs::read(foreign.join("mine.txt")).unwrap(),
        b"not from Oxideshelf"
    );
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v1");
    assert_no_leftovers(&h);
}

#[test]
fn a_failure_while_the_record_is_written_undoes_the_swap() {
    // Folder permissions do not stop the super user.
    // SAFETY: `geteuid` has no arguments and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
    // The record is written to a new file next to it. With no room for that file, the write
    // fails after the new app is already in place.
    let base = h.shared.store.base.clone();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o555)).unwrap();
    let result = run_install(&h, true);
    fs::set_permissions(&base, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert_eq!(marker(&h), "v1");
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v1");
    assert_no_leftovers(&h);
}

#[test]
fn removing_deletes_only_the_app_that_the_record_names() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    let neighbour = bundles(&h).join("Neighbour.app");
    fs::create_dir(&neighbour).unwrap();
    let id = AppId("sample".into());
    remove(&h.shared, &id).unwrap();
    assert!(!bundles(&h).join(BUNDLE).exists());
    assert!(neighbour.is_dir());
    assert!(h.shared.store.read().unwrap().is_empty());
    assert_no_leftovers(&h);
    assert!(remove(&h.shared, &id).unwrap_err().contains("not managed"));
    // It can be installed again.
    run_install(&h, false).unwrap();
    assert_eq!(marker(&h), "v1");
}

#[test]
fn an_app_that_is_a_link_or_a_file_is_not_removed_or_followed() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    let app = bundles(&h).join(BUNDLE);
    let elsewhere = h._temp.path().join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    fs::write(elsewhere.join("keep.txt"), b"keep").unwrap();
    fs::remove_dir_all(&app).unwrap();
    symlink(&elsewhere, &app).unwrap();
    let id = AppId("sample".into());
    assert!(remove(&h.shared, &id)
        .unwrap_err()
        .contains("not a real folder"));
    assert!(h.shared.store.checked_bundle(BUNDLE).is_err());
    assert_eq!(fs::read(elsewhere.join("keep.txt")).unwrap(), b"keep");
    assert!(h.shared.store.read().unwrap().contains_key("sample"));
    // An update does not touch it either.
    publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
    assert!(run_install(&h, true)
        .unwrap_err()
        .contains("not a real folder"));
    assert_eq!(fs::read(elsewhere.join("keep.txt")).unwrap(), b"keep");
}

#[test]
fn removing_an_app_that_is_already_gone_clears_the_record() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    fs::remove_dir_all(bundles(&h).join(BUNDLE)).unwrap();
    remove(&h.shared, &AppId("sample".into())).unwrap();
    assert!(h.shared.store.read().unwrap().is_empty());
}

#[test]
fn an_interrupted_change_is_finished_or_undone_from_the_record() {
    let id = AppId("sample".into());
    // The previous version was put aside, and the new one never came.
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    let apps = bundles(&h);
    let stage = stage_path(&apps, &id);
    fs::create_dir_all(stage.join("old")).unwrap();
    fs::rename(apps.join(BUNDLE), stage.join("old").join(BUNDLE)).unwrap();
    recover_stage(&h.shared.store, &id, &apps).unwrap();
    assert_eq!(marker(&h), "v1");
    assert_no_leftovers(&h);

    // The new version is in place under a new name, but the record was not written.
    fs::create_dir_all(stage.join("old")).unwrap();
    fs::write(stage.join("target"), "Sample Two.app").unwrap();
    fs::rename(apps.join(BUNDLE), stage.join("old").join(BUNDLE)).unwrap();
    fs::create_dir(apps.join("Sample Two.app")).unwrap();
    recover_stage(&h.shared.store, &id, &apps).unwrap();
    assert_eq!(marker(&h), "v1");
    assert!(!apps.join("Sample Two.app").exists());
    assert_no_leftovers(&h);

    // The record was written and the stage folder only has to go.
    fs::create_dir_all(stage.join("old").join(BUNDLE)).unwrap();
    recover_stage(&h.shared.store, &id, &apps).unwrap();
    assert_eq!(marker(&h), "v1");
    assert_no_leftovers(&h);

    // A removal was interrupted after the record was written: the app is finished off.
    remove(&h.shared, &id).unwrap();
    fs::create_dir_all(stage.join("removed").join(BUNDLE)).unwrap();
    recover_stage(&h.shared.store, &id, &apps).unwrap();
    assert!(!stage.exists());
    assert!(!apps.join(BUNDLE).exists());
}

#[test]
fn an_install_after_a_crash_starts_from_the_recovered_state() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    run_install(&h, false).unwrap();
    let id = AppId("sample".into());
    let apps = bundles(&h);
    let stage = stage_path(&apps, &id);
    fs::create_dir_all(stage.join("old")).unwrap();
    fs::rename(apps.join(BUNDLE), stage.join("old").join(BUNDLE)).unwrap();
    publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
    run_install(&h, true).unwrap();
    assert_eq!(marker(&h), "v2");
    assert_no_leftovers(&h);
}

#[test]
fn a_download_that_is_canceled_installs_nothing() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    let cancel = AtomicBool::new(true);
    let agent = network::download_agent();
    let id = AppId("sample".into());
    let error = install(&h.shared, &id, &cancel, false, &agent).unwrap_err();
    assert!(error.contains("canceled"));
    assert!(!bundles(&h).join(BUNDLE).exists());
    assert!(h.shared.store.read().unwrap().is_empty());
}

#[test]
fn a_release_without_a_zip_or_dmg_is_not_installed() {
    let h = harness();
    publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["other_systems"] = serde_json::json!([
        {"system": "macos", "arch": "universal", "asset": r"^sample-[0-9.]+\.tar\.gz$"}
    ]);
    value["apps"][0]["live"]["other_systems"] = serde_json::json!([{
        "name": "sample-1.0.tar.gz",
        "url": "https://github.com/example/sample/releases/download/v1/sample-1.0.tar.gz",
        "size": 3, "sha256": hex(b"abc"),
    }]);
    *h.shared.catalog.lock().unwrap() =
        Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(run_install(&h, false).unwrap_err().contains("release page"));
    assert!(h.shared.store.read().unwrap().is_empty());
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::process::Command as Process;

    fn sh(program: &str, args: &[&std::ffi::OsStr]) {
        let status = Process::new(program).args(args).status().unwrap();
        assert!(status.success(), "{program} {args:?}");
    }
    /// A dummy app made on disk, with a program, a plist and a link, as a real app has.
    fn dummy_app(dir: &Path, marker: &str) -> PathBuf {
        let app = dir.join(BUNDLE);
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        fs::write(app.join("Contents/Info.plist"), b"<plist/>").unwrap();
        fs::write(app.join("Contents/MacOS/sample"), b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(
            app.join("Contents/MacOS/sample"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fs::write(app.join("Contents/Resources/version.txt"), marker).unwrap();
        symlink("../Info.plist", app.join("Contents/Resources/info")).unwrap();
        app
    }
    fn make_dmg(temp: &Path, marker: &str) -> Vec<u8> {
        let source = temp.join(format!("dmg-source-{marker}"));
        fs::create_dir_all(&source).unwrap();
        dummy_app(&source, marker);
        symlink("/Applications", source.join("Applications")).unwrap();
        let image = temp.join(format!("sample-{marker}.dmg"));
        // `hdiutil create` is sometimes busy on a runner that has just started.
        for attempt in 0..4 {
            let _ = fs::remove_file(&image);
            let status = Process::new("hdiutil")
                .args(["create", "-quiet", "-format", "UDZO", "-volname", "Sample"])
                .arg("-srcfolder")
                .arg(&source)
                .arg(&image)
                .status()
                .unwrap();
            if status.success() {
                break;
            }
            assert!(attempt < 3, "hdiutil create failed");
            thread::sleep(Duration::from_secs(2));
        }
        fs::read(image).unwrap()
    }
    fn make_ditto_zip(temp: &Path, marker: &str) -> Vec<u8> {
        let source = temp.join(format!("zip-source-{marker}"));
        fs::create_dir_all(&source).unwrap();
        let app = dummy_app(&source, marker);
        let zip = temp.join(format!("sample-{marker}.zip"));
        sh(
            "ditto",
            &[
                "-c".as_ref(),
                "-k".as_ref(),
                "--keepParent".as_ref(),
                app.as_os_str(),
                zip.as_os_str(),
            ],
        );
        fs::read(zip).unwrap()
    }
    fn quarantine_of(path: &Path) -> String {
        let out = Process::new("xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "no quarantine mark on {path:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    /// Whether an image that the launcher opened in this test is still attached. It lies in the
    /// data folder of the test and is mounted in its cache folder. Other images do not count: tests
    /// run at the same time, and `hdiutil create` in [`make_dmg`] sometimes leaves its own attached.
    fn still_attached(h: &Harness) -> bool {
        let out = Process::new("hdiutil").arg("info").output().unwrap();
        assert!(out.status.success(), "hdiutil info failed");
        let info = String::from_utf8_lossy(&out.stdout);
        let own = h._temp.path().file_name().unwrap().to_str().unwrap();
        ["data", "cache"]
            .iter()
            .any(|folder| info.contains(&format!("{own}/{folder}/")))
    }

    #[test]
    fn a_zip_made_by_ditto_is_installed_with_the_mark_of_a_download() {
        let h = harness();
        let bytes = make_ditto_zip(h._temp.path(), "v1");
        publish(&h, "v1", "sample-1.0.zip", &bytes, None);
        run_install(&h, false).unwrap();
        let app = bundles(&h).join(BUNDLE);
        assert_eq!(marker(&h), "v1");
        assert!(quarantine::needs_check(&quarantine_of(&app)));
        assert!(quarantine_of(&app).contains("Oxideshelf"));
        assert_eq!(
            fs::read_link(app.join("Contents/Resources/info")).unwrap(),
            Path::new("../Info.plist")
        );
        let mode = fs::metadata(app.join("Contents/MacOS/sample"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111);
        // An update is marked again, and the mark is on the new folder.
        let v2 = make_ditto_zip(h._temp.path(), "v2");
        publish(&h, "v2", "sample-2.0.zip", &v2, None);
        run_install(&h, true).unwrap();
        assert_eq!(marker(&h), "v2");
        assert!(quarantine::needs_check(&quarantine_of(&app)));
        assert_no_leftovers(&h);
    }

    #[test]
    fn a_dmg_is_installed_updated_and_removed_and_always_detached() {
        let h = harness();
        let v1 = make_dmg(h._temp.path(), "v1");
        publish(&h, "v1", "sample-1.0.dmg", &v1, None);
        run_install(&h, false).unwrap();
        assert_eq!(marker(&h), "v1");
        let app = bundles(&h).join(BUNDLE);
        assert!(quarantine::needs_check(&quarantine_of(&app)));
        assert!(!still_attached(&h), "still attached");
        // The `Applications` link of the image is not copied.
        assert!(!bundles(&h).join("Applications").exists());

        let v2 = make_dmg(h._temp.path(), "v2");
        publish(&h, "v2", "sample-2.0.dmg", &v2, None);
        run_install(&h, true).unwrap();
        assert_eq!(marker(&h), "v2");
        assert!(!still_attached(&h), "still attached");

        remove(&h.shared, &AppId("sample".into())).unwrap();
        assert!(!app.exists());
        assert_no_leftovers(&h);
    }

    /// Not a test: the next one starts it as a program inside the app.
    #[test]
    #[ignore]
    fn waits_like_an_open_app() {
        thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn an_open_app_is_neither_updated_nor_removed() {
        let h = harness();
        publish(&h, "v1", "sample-1.0.zip", &app_zip("v1"), None);
        run_install(&h, false).unwrap();
        let program = bundles(&h).join(BUNDLE).join("Contents/MacOS/open");
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let name = std::any::type_name_of_val(&waits_like_an_open_app);
        let mut open = Process::new(&program)
            .args(["--ignored", "--exact", name.split_once("::").unwrap().1])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let id = AppId("sample".into());
        publish(&h, "v2", "sample-2.0.zip", &app_zip("v2"), None);
        let update = run_install(&h, true).unwrap_err();
        let removal = remove(&h.shared, &id).unwrap_err();
        let still_open = open.try_wait().unwrap().is_none();
        open.kill().unwrap();
        open.wait().unwrap();
        assert!(still_open, "the program ended too early");
        assert!(update.contains("Quit it"), "{update}");
        assert!(removal.contains("nothing was removed"), "{removal}");
        assert_eq!(marker(&h), "v1");
        assert_no_leftovers(&h);

        run_install(&h, true).unwrap();
        assert_eq!(marker(&h), "v2");
        remove(&h.shared, &id).unwrap();
        assert!(!bundles(&h).join(BUNDLE).exists());
    }

    #[test]
    fn a_disk_image_that_cannot_be_opened_fails_at_once_and_leaves_nothing_mounted() {
        let h = harness();
        publish(
            &h,
            "v1",
            "sample-1.0.dmg",
            b"this is not a disk image at all",
            None,
        );
        let started = Instant::now();
        let error = run_install(&h, false).unwrap_err();
        assert!(error.contains("disk image"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(60));
        assert!(!still_attached(&h));
        assert!(h.shared.store.read().unwrap().is_empty());
        assert_no_leftovers(&h);
        let leftovers = fs::read_dir(h.shared.cache_home.join(platform::DIR_NAME))
            .map(|dir| {
                dir.flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with("mnt-"))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn the_install_survives_an_interrupted_dmg_update() {
        let h = harness();
        let v1 = make_dmg(h._temp.path(), "v1");
        publish(&h, "v1", "sample-1.0.dmg", &v1, None);
        run_install(&h, false).unwrap();
        // The next release is a broken image with a right checksum.
        publish(&h, "v2", "sample-2.0.dmg", b"broken", None);
        assert!(run_install(&h, true).is_err());
        assert_eq!(marker(&h), "v1");
        assert!(!still_attached(&h));
        assert_no_leftovers(&h);
    }

    #[test]
    fn the_real_account_keeps_its_apps_in_the_applications_folder() {
        let paths = crate::platform::default_paths();
        let store = Store::new(&paths.data_dir);
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
        assert_eq!(store.bundles_dir(), home.join("Applications/Oxideshelf"));
        // Downloads and icons stay in the data folder, not among the apps.
        assert!(store
            .apps_dir()
            .starts_with(home.join("Library/Application Support")));
    }
}
