use super::*;
use crate::{
    catalog::{fixture_json, Catalog},
    media, network, process,
    store::InstalledRecord,
    AppState, Command, Paths,
};
use oxideshelf_catalog::{InstallKind, Signature};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::TcpListener,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command as ProcessCommand,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Receiver,
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Harness {
    _temp: TempDir,
    shared: Shared,
    events: Receiver<Event>,
}
fn harness(origin: Option<String>) -> Harness {
    let temp = tempfile::tempdir().unwrap();
    let data_home = temp.path().join("xdg-data");
    let cache_home = temp.path().join("xdg-cache");
    fs::create_dir_all(&data_home).unwrap();
    fs::create_dir_all(&cache_home).unwrap();
    let store = Store::new(&data_home);
    let catalog = Catalog::parse(&fixture_json()).unwrap();
    let icons = media::load_icons(&cache_home, &catalog);
    let (events, rx) = mpsc::channel();
    let shared = Shared {
        store,
        data_home: data_home.clone(),
        cache_home,
        locations: SystemLocations {
            data_home,
            pacman_db: temp.path().join("pacman"),
            flatpak_roots: vec![temp.path().join("flatpak")],
        },
        network: origin.map(network::test_config).unwrap_or_default(),
        agent: network::agent(),
        catalog: Mutex::new(catalog),
        icons: Mutex::new(icons),
        records: Mutex::new(BTreeMap::new()),
        found: Mutex::new(BTreeMap::new()),
        transfers: TransferGate::new(),
        events,
        wake: Arc::new(|| {}),
    };
    Harness {
        _temp: temp,
        shared,
        events: rx,
    }
}
fn serve(response: Vec<u8>) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut request = [0; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(&response);
            let _ = stream.flush();
        }
    });
    (origin, handle)
}
fn http_response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let headers = headers.trim_end_matches("\r\n");
    let mut result = format!(
        "HTTP/1.1 {status}\r\n{headers}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    result.extend_from_slice(body);
    result
}
fn serve_slow(length: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut request = [0; 2048];
        let _ = stream.read(&mut request);
        let header =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        if stream.write_all(header.as_bytes()).is_err() {
            return;
        }
        for _ in 0..length {
            if stream.write_all(b"x").is_err() {
                break;
            }
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(5));
        }
    });
    (origin, handle)
}
fn seed_previous(h: &Harness) -> (AppId, PathBuf) {
    let id = AppId("sample".into());
    let dir = h.shared.store.ensure_app_dir(&id).unwrap();
    let final_path = dir.join("app.AppImage");
    fs::write(&final_path, b"old app image").unwrap();
    let digest = Sha256::digest(b"old app image")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let record = InstalledRecord {
        version: "v0".into(),
        released: Some("2026-12-16T00:00:00Z".into()),
        repo: "example/sample".into(),
        signature: "GPG".into(),
        sha256: digest,
        file: "app.AppImage".into(),
    };
    let mut records = BTreeMap::new();
    records.insert(id.0.clone(), record);
    h.shared.store.write(&records).unwrap();
    *h.shared.records.lock().unwrap() = records;
    (id, final_path)
}
fn png_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![0; width as usize * height as usize * 4])
            .unwrap();
    }
    bytes
}

#[test]
fn rule_01_catalog_schema_and_bad_refresh_do_not_replace_good_cache() {
    let valid = fixture_json();
    assert!(Catalog::parse(&valid).is_ok());
    let mut bad: serde_json::Value = serde_json::from_slice(&valid).unwrap();
    bad["schema_version"] = 999.into();
    assert!(Catalog::parse(&serde_json::to_vec(&bad).unwrap()).is_err());
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/json\r\n",
        br#"{"schema_version":88}"#,
    ));
    let h = harness(Some(origin));
    let cache = h.shared.cache_home.join("oxideshelf/catalog.json");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, &valid).unwrap();
    refresh(&h.shared);
    assert_eq!(fs::read(&cache).unwrap(), valid);
    assert!(matches!(h.events.try_iter().next(), Some(Event::Offline)));
    server.join().unwrap();
}

#[test]
fn catalog_ignores_unknown_catalog_and_live_fields() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["other_systems"] = serde_json::json!([{
        "system":"windows",
        "arch":"x86_64",
        "asset":"^sample-[0-9.]+\\.exe$",
        "future_other_system_field":"ignored"
    }]);
    value["apps"][0]["catalog"]["future_catalog_field"] = serde_json::json!({"nested":true});
    value["apps"][0]["catalog"]["verify"]["future_verify_field"] = true.into();
    value["apps"][0]["catalog"]["install"][0]["future_install_field"] = "ignored".into();
    value["apps"][0]["catalog"]["media"] = serde_json::json!({
        "commit":"a".repeat(40),
        "icon":null,
        "future_media_field":true,
        "screenshots":[{
            "path":"docs/demo.gif",
            "alt":"A sample animation frame.",
            "frame":0,
            "future_screenshot_field":"ignored"
        }]
    });
    value["apps"][0]["live"]["future_live_field"] = serde_json::json!([1, 2, 3]);
    value["apps"][0]["live"]["installs"][0]["future_asset_field"] = "ignored".into();
    value["apps"][0]["live"]["other_systems"] = serde_json::json!([{
        "name":"sample.exe",
        "url":"https://github.com/example/sample/releases/download/v1/sample.exe",
        "size":12,
        "future_live_system_field":true
    }]);
    value["apps"][0]["live"]["media"] = serde_json::json!({
        "icon":null,
        "screenshots":[{
            "path":"media/sample/shot.png",
            "sha256":"a".repeat(64),
            "size":10,
            "width":96,
            "height":96,
            "alt":"A sample window.",
            "frame":0,
            "future_picture_field":true
        }]
    });

    let parsed = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(parsed.apps.len(), 1);
    assert_eq!(parsed.apps[0].app.other_systems.len(), 1);
    assert_eq!(
        parsed.apps[0].app.media.as_ref().unwrap().screenshots[0].frame,
        Some(0)
    );
    assert_eq!(parsed.apps[0].screenshots.len(), 1);
}

#[test]
fn catalog_drops_unknown_install_kinds_and_arches_with_matching_live_facts() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    let first_choice = value["apps"][0]["catalog"]["install"][0].clone();
    let first_fact = value["apps"][0]["live"]["installs"][0].clone();
    value["apps"][0]["catalog"]["install"] = serde_json::json!([
        first_choice,
        {"kind":"nix-package","arch":"x86_64","asset":"^sample-nix$","package":null},
        {"kind":"deb","arch":"x86_64","asset":"^sample_[0-9.]+_amd64\\.deb$","package":null},
        {"kind":"rpm","arch":"riscv64","asset":"^sample-[0-9.]+\\.rpm$","package":null}
    ]);
    value["apps"][0]["live"]["installs"] = serde_json::json!([
        first_fact,
        {"size":0},
        {
            "name":"sample_1_amd64.deb",
            "url":"https://github.com/example/sample/releases/download/v1/sample_1_amd64.deb",
            "size":22,
            "sha256":null,
            "checksum":null
        },
        {"size":0}
    ]);

    let parsed = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(parsed.apps.len(), 1);
    assert_eq!(parsed.apps[0].app.install.len(), 2);
    assert_eq!(parsed.apps[0].assets.len(), 2);
    assert_eq!(
        parsed.apps[0].assets[1].as_ref().unwrap().name,
        "sample_1_amd64.deb"
    );
}

#[test]
fn catalog_skips_an_invalid_entry_and_keeps_valid_entries() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    let good = value["apps"][0].clone();
    let mut invalid = good.clone();
    invalid["catalog"]["id"] = "../escape".into();
    let mut second_good = good.clone();
    second_good["catalog"]["id"] = "sample-two".into();
    second_good["catalog"]["name"] = "Sample Two".into();
    value["apps"] = serde_json::json!([invalid.clone(), good, second_good]);

    let parsed = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(parsed.apps.len(), 2);
    assert_eq!(parsed.apps[0].app.id, "sample");
    assert_eq!(parsed.apps[1].app.id, "sample-two");

    value["apps"] = serde_json::json!([invalid]);
    assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn built_in_snapshot_bundles_every_published_icon_for_the_first_frame() {
    let catalog = Catalog::parse(include_bytes!("../../assets/catalog.json")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let icons = media::load_icons(temp.path(), &catalog);
    let expected = catalog.apps.iter().filter(|app| app.icon.is_some()).count();
    assert!(expected > 0);
    assert_eq!(icons.len(), expected);

    let snapshot = catalog.snapshot(&BTreeMap::new(), &BTreeMap::new(), &icons);
    for (app, entry) in catalog.apps.iter().zip(snapshot.entries) {
        if app.icon.is_some() {
            assert!(entry.icon.is_some(), "{} has no built-in icon", app.app.id);
        }
    }
}

#[test]
fn rule_02_redirects_cannot_leave_the_allowed_hosts() {
    let (origin, server) = serve(http_response(
        "302 Found",
        "Location: http://evil.example/steal\r\n",
        b"",
    ));
    let config = network::test_config(origin);
    let url = "https://github.com/example/sample/releases/download/v1/sample-1.AppImage";
    let error = network::fetch(&network::agent(), url, &config)
        .err()
        .unwrap();
    assert!(error.contains("redirected outside"));
    server.join().unwrap();
    assert!(!network::release_url(
        "https://github.com.evil.example/example/sample/releases/download/a",
        "example/sample"
    ));
}

#[test]
fn rule_03_hash_mismatch_is_refused() {
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream\r\n",
        b"bad",
    ));
    let h = harness(Some(origin));
    let (id, final_path) = seed_previous(&h);
    let error = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        true,
        &network::agent(),
    )
    .unwrap_err();
    assert!(error.contains("SHA-256"), "{error}");
    assert_eq!(fs::read(final_path).unwrap(), b"old app image");
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v0");
    server.join().unwrap();
}

#[test]
fn rule_04_interrupted_update_keeps_the_old_release_and_cancels_quickly() {
    let (origin, server) = serve_slow(1000);
    let h = harness(Some(origin));
    let (id, final_path) = seed_previous(&h);
    h.shared.catalog.lock().unwrap().apps[0].assets[0]
        .as_mut()
        .unwrap()
        .size = 1000;
    let cancel = AtomicBool::new(false);
    let (elapsed, result) = thread::scope(|scope| {
        let job = scope.spawn(|| install(&h.shared, &id, &cancel, true, &network::agent()));
        thread::sleep(Duration::from_millis(50));
        let since = Instant::now();
        cancel.store(true, Ordering::Release);
        (since.elapsed(), job.join().unwrap())
    });
    assert!(
        elapsed < Duration::from_millis(200),
        "cancel took {elapsed:?}"
    );
    assert!(result.unwrap_err().contains("canceled"));
    assert_eq!(fs::read(final_path).unwrap(), b"old app image");
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v0");
    server.join().unwrap();
}

#[test]
fn rule_04_crash_recovery_restores_the_installed_file_from_its_backup() {
    let h = harness(None);
    let (id, final_path) = seed_previous(&h);
    let backup = final_path.with_file_name(".previous.part");
    fs::hard_link(&final_path, &backup).unwrap();
    let replacement = final_path.with_file_name("replacement.part");
    fs::write(&replacement, b"new file before manifest commit").unwrap();
    fs::rename(&replacement, &final_path).unwrap();
    h.shared.store.recover().unwrap();
    assert_eq!(fs::read(final_path).unwrap(), b"old app image");
    assert!(!backup.exists());

    let removing = h.shared.store.app_dir(&id).unwrap().join(".remove.part");
    let final_path = h.shared.store.app_dir(&id).unwrap().join("app.AppImage");
    fs::rename(&final_path, &removing).unwrap();
    h.shared.store.recover().unwrap();
    assert_eq!(fs::read(final_path).unwrap(), b"old app image");
    assert!(!removing.exists());
}

#[test]
fn rule_05_download_size_is_exact_and_disk_errors_are_reported() {
    assert!(validate_download_size(4, 3).is_err());
    assert!(validate_download_size(3, 3).is_ok());
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(std::io::ErrorKind::StorageFull))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert!(write_chunk(&mut Full, b"x")
        .unwrap_err()
        .contains("free space"));
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream\r\n",
        b"abcd",
    ));
    let h = harness(Some(origin));
    let (id, final_path) = seed_previous(&h);
    let error = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        true,
        &network::agent(),
    )
    .unwrap_err();
    assert!(error.contains("larger than the catalog"));
    assert_eq!(fs::read(final_path).unwrap(), b"old app image");
    server.join().unwrap();
}

#[test]
fn rule_06_paths_and_desktop_fields_resist_traversal_and_injection() {
    assert!(!AppId("../../tmp/evil".into()).is_valid());
    assert!(!AppId("a/b".into()).is_valid());
    let temp = tempfile::tempdir().unwrap();
    let path = process::write_desktop(
        temp.path(),
        &AppId("sample".into()),
        "Bad\nExec=evil",
        Path::new("/tmp/app $x `q\"%\\z.AppImage"),
    )
    .unwrap();
    let text = fs::read_to_string(path).unwrap();
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("Exec="))
            .count(),
        1
    );
    assert!(text.contains("Name=Bad\\nExec=evil\n"));
    assert!(text.contains("\\$x"));
    assert!(text.contains("%%"));
}

#[test]
fn rule_07_damaged_records_and_planted_symlinks_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path());
    fs::create_dir_all(&store.base).unwrap();
    fs::write(store.manifest_path(), b"not json").unwrap();
    assert!(store.read().is_err());
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir_all(store.apps_dir()).unwrap();
    symlink(&outside, store.apps_dir().join("sample")).unwrap();
    assert!(store.ensure_app_dir(&AppId("sample".into())).is_err());
    fs::remove_file(store.apps_dir().join("sample")).unwrap();
    let dir = store.ensure_app_dir(&AppId("sample".into())).unwrap();
    fs::write(dir.join("notes.txt"), b"keep these settings").unwrap();
    symlink(outside.join("not-owned"), dir.join("app.AppImage")).unwrap();
    assert!(store
        .checked_app_file(&AppId("sample".into()), "app.AppImage")
        .is_err());
    fs::remove_file(dir.join("app.AppImage")).unwrap();
    fs::write(dir.join("app.AppImage"), b"managed file").unwrap();
    process::remove_installed_file(&store, &AppId("sample".into()), "app.AppImage").unwrap();
    assert!(!dir.join("app.AppImage").exists());
    assert_eq!(
        fs::read(dir.join("notes.txt")).unwrap(),
        b"keep these settings"
    );
}

#[test]
fn rule_08_repository_or_signature_change_and_older_release_are_refused() {
    let mut source = Catalog::parse(&fixture_json()).unwrap().apps.remove(0);
    let record = InstalledRecord {
        version: "v0".into(),
        released: Some("2026-12-16T00:00:00Z".into()),
        repo: "example/sample".into(),
        signature: "GPG".into(),
        sha256: "a".repeat(64),
        file: "app.AppImage".into(),
    };
    assert!(ensure_update_compatible(&record, &source).is_ok());
    source.app.repo = "other/project".into();
    assert!(ensure_update_compatible(&record, &source).is_err());
    source.app.repo = "example/sample".into();
    source.app.verify.signature = Signature::None;
    assert!(ensure_update_compatible(&record, &source).is_err());
    source.app.verify.signature = Signature::Gpg;
    source.released = Some("2026-12-15T00:00:00Z".into());
    assert!(ensure_update_compatible(&record, &source)
        .unwrap_err()
        .contains("older"));
}

#[test]
fn rule_09_open_uses_a_direct_program_and_cleans_appimage_environment() {
    let mut cmd = ProcessCommand::new("/tmp/fake app.AppImage");
    process::configure_appimage_env(&mut cmd, false);
    assert_eq!(cmd.get_program(), "/tmp/fake app.AppImage");
    assert!(cmd.get_args().next().is_none());
    let envs = cmd.get_envs().collect::<BTreeMap<_, _>>();
    assert_eq!(envs[std::ffi::OsStr::new("APPIMAGE")], None);
    assert_eq!(envs[std::ffi::OsStr::new("APPDIR")], None);
    assert_eq!(
        envs[std::ffi::OsStr::new("APPIMAGE_EXTRACT_AND_RUN")],
        Some(std::ffi::OsStr::new("1"))
    );
    let mut fuse_cmd = ProcessCommand::new("/tmp/fake.AppImage");
    process::configure_appimage_env(&mut fuse_cmd, true);
    assert_eq!(
        fuse_cmd
            .get_envs()
            .filter(|(key, _)| *key == "APPIMAGE_EXTRACT_AND_RUN")
            .count(),
        1
    );
}

#[test]
fn rule_10_picture_hash_size_and_dimensions_are_checked() {
    let bytes = png_bytes(96, 96);
    let picture = media::picture_for_test("media/sample/icon.png", &bytes, 96, 96, "");
    assert!(media::valid_picture(&bytes, &picture));
    let mut wrong_hash = picture.clone();
    wrong_hash.sha256 = "a".repeat(64);
    assert!(!media::valid_picture(&bytes, &wrong_hash));
    let oversized = serde_json::json!({"path":"media/sample/shot.png","sha256":"a".repeat(64),"size":100,"width":2001,"height":10,"alt":"A screenshot."});
    assert!(crate::catalog::parse_picture(&oversized, true).is_err());
    assert!(!network::safe_media_path("media/../../etc/passwd"));
    assert!(!network::safe_media_path("https://evil.example/a.png"));
    assert!(Catalog::parse(&fixture_json()).unwrap().apps[0]
        .icon
        .is_none());
    assert_eq!(media::MAX_SCREENSHOT_CACHE, 100 * 1024 * 1024);
    assert_eq!(media::cache_size(&PathBuf::from("/nonexistent")), 0);
}

#[test]
fn rule_11_only_one_launcher_holds_the_data_lock() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::new(temp.path());
    let first = store.acquire_lock().unwrap();
    assert!(store.acquire_lock().is_err());
    drop(first);
    assert!(store.acquire_lock().is_ok());
}

#[test]
fn rule_01_start_uses_xdg_paths_and_returns_a_snapshot_without_network() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), fixture_json()).unwrap();
    let start = Instant::now();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data,
            cache_dir: cache,
        },
        Box::new(|| {}),
        "http://127.0.0.1:9".into(),
    );
    assert!(start.elapsed() < Duration::from_millis(5));
    assert_eq!(engine.initial().entries.len(), 1);
}

#[test]
fn endless_responses_are_limited() {
    let body = vec![b'x'; 200];
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream\r\n",
        &body,
    ));
    let response = network::fetch(
        &network::agent(),
        "https://github.com/example/sample/releases/download/v1/sample-1.AppImage",
        &network::test_config(origin),
    )
    .unwrap();
    assert!(network::read_limited(response.response, 32).is_err());
    server.join().unwrap();
}

#[test]
fn package_folders_mark_an_external_install_without_touching_it() {
    let temp = tempfile::tempdir().unwrap();
    let mut app = Catalog::parse(&fixture_json()).unwrap().apps.remove(0);
    let db = temp.path().join("pacman/local");
    fs::create_dir_all(db.join("sample-bin-1.2-1")).unwrap();
    app.app.install[0].kind = InstallKind::Aur;
    app.app.install[0].package = Some("sample-bin".into());
    app.app.install[0].asset = None;
    let locations = SystemLocations {
        data_home: temp.path().join("data"),
        pacman_db: db,
        flatpak_roots: vec![],
    };
    assert_eq!(
        process::find_external(&app, &locations),
        Some(Some("1.2-1".into()))
    );

    let data_home = temp.path().join("data");
    let flatpak_root = data_home.join("flatpak");
    let flatpak_id = "org.example.Sample";
    fs::create_dir_all(flatpak_root.join(format!("app/{flatpak_id}/current/active"))).unwrap();
    let desktop = flatpak_root.join(format!("exports/share/applications/{flatpak_id}.desktop"));
    fs::create_dir_all(desktop.parent().unwrap()).unwrap();
    fs::write(&desktop, "[Desktop Entry]\nName=Sample\nExec=sample\n").unwrap();
    let mut flatpak = Catalog::parse(&fixture_json()).unwrap().apps.remove(0);
    flatpak.app.install[0].kind = InstallKind::Flathub;
    flatpak.app.install[0].package = Some(flatpak_id.into());
    flatpak.app.install[0].asset = None;
    flatpak.assets[0] = None;
    let locations = SystemLocations {
        data_home: data_home.clone(),
        pacman_db: temp.path().join("empty-db"),
        flatpak_roots: vec![flatpak_root],
    };
    assert_eq!(process::find_external(&flatpak, &locations), Some(None));
    assert_eq!(
        process::external_desktop_path(&flatpak, &locations),
        Some(desktop)
    );
    let mut found = BTreeMap::new();
    found.insert(flatpak.app.id.clone(), None);
    let snapshot = Catalog {
        generated_at: "2026-12-17T00:00:00Z".into(),
        apps: vec![flatpak],
    }
    .snapshot(&BTreeMap::new(), &found, &BTreeMap::new());
    assert!(matches!(
        snapshot.entries[0].state,
        AppState::Installed { found: true, .. }
    ));
}

#[test]
fn progress_is_coalesced_to_ten_events_per_second() {
    let (origin, server) = serve_slow(100);
    let h = harness(Some(origin));
    let mut source = h.shared.catalog.lock().unwrap().apps[0].clone();
    let mut asset = source.assets[0].clone().unwrap();
    asset.size = 100;
    source.assets[0] = Some(asset.clone());
    let mut output = tempfile::tempfile().unwrap();
    download_to_file(
        &h.shared,
        &network::agent(),
        &source,
        &asset,
        &mut output,
        &AtomicBool::new(false),
    )
    .unwrap();
    let progress = h
        .events
        .try_iter()
        .filter(|event| {
            matches!(
                event,
                Event::State {
                    state: AppState::Downloading { .. },
                    ..
                }
            )
        })
        .count();
    assert!(progress <= 10, "got {progress} progress events");
    server.join().unwrap();
}

#[test]
fn catalog_picture_paths_are_safe_when_media_is_present() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["live"]["media"] = serde_json::json!({"icon":{"path":"media/../escape.png","sha256":"a".repeat(64),"size":10,"width":96,"height":96},"screenshots":[]});
    assert!(Catalog::parse(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn rule_10_icons_arrive_in_the_background_and_are_cached() {
    let png = png_bytes(96, 96);
    let digest = media::picture_for_test("media/sample/icon.png", &png, 96, 96, "").sha256;
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["live"]["media"] = serde_json::json!({"icon":{"path":"media/sample/icon.png","sha256":digest,"size":png.len(),"width":96,"height":96},"screenshots":[]});
    let catalog_bytes = serde_json::to_vec(&value).unwrap();
    let (origin, server) = serve(http_response("200 OK", "Content-Type: image/png\r\n", &png));
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data,
            cache_dir: cache.clone(),
        },
        Box::new(|| {}),
        origin,
    );
    assert!(engine.initial().entries[0].icon.is_none());
    let until = Instant::now() + Duration::from_secs(2);
    let mut received = false;
    while Instant::now() < until && !received {
        for event in engine.poll() {
            if let Event::Icons(icons) = event {
                received = icons
                    .iter()
                    .any(|(id, bytes)| id.0 == "sample" && bytes.as_ref() == png.as_slice());
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(received);
    assert_eq!(
        fs::read(cache.join("oxideshelf/icons/sample.png")).unwrap(),
        png
    );
    server.join().unwrap();
}

#[test]
fn rule_10_screenshots_load_on_command_and_stay_under_the_cache_limit() {
    let png = png_bytes(320, 200);
    let digest =
        media::picture_for_test("media/sample/shot.png", &png, 320, 200, "A sample window.").sha256;
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["live"]["media"] = serde_json::json!({"screenshots":[{"path":"media/sample/shot.png","sha256":digest,"size":png.len(),"width":320,"height":200,"alt":"A sample window."}]});
    let catalog_bytes = serde_json::to_vec(&value).unwrap();
    let (origin, server) = serve(http_response("200 OK", "Content-Type: image/png\r\n", &png));
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data,
            cache_dir: cache.clone(),
        },
        Box::new(|| {}),
        origin,
    );
    engine.send(Command::LoadScreenshots {
        app: AppId("sample".into()),
    });
    let until = Instant::now() + Duration::from_secs(2);
    let mut received = false;
    while Instant::now() < until && !received {
        for event in engine.poll() {
            if let Event::Screenshots { app, images } = event {
                received = app.0 == "sample"
                    && images.len() == 1
                    && images[0].alt == "A sample window."
                    && images[0].png.as_ref() == png.as_slice();
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(received);
    assert_eq!(
        fs::read(cache.join("oxideshelf/screenshots/sample-0.png")).unwrap(),
        png
    );
    assert!(
        media::cache_size(&cache.join("oxideshelf/screenshots")) <= media::MAX_SCREENSHOT_CACHE
    );
    server.join().unwrap();
}

#[test]
fn rule_10_picture_redirects_stay_on_the_published_media_host() {
    let (origin, server) = serve(http_response(
        "302 Found",
        "Location: https://evil.example/shot.png\r\n",
        b"",
    ));
    let config = network::test_config(origin);
    let error = network::fetch_media(&network::agent(), "media/sample/shot.png", &config)
        .err()
        .unwrap();
    assert!(error.contains("redirected outside"));
    server.join().unwrap();
    assert!(!network::safe_media_path("media/%2e%2e/secret.png"));
}

#[test]
fn screenshot_cache_size_is_bounded_even_for_nested_files() {
    let temp = tempfile::tempdir().unwrap();
    let nested = temp.path().join("nested");
    fs::create_dir(&nested).unwrap();
    let file = fs::File::create(nested.join("sparse.png")).unwrap();
    file.set_len(media::MAX_SCREENSHOT_CACHE).unwrap();
    assert_eq!(media::cache_size(temp.path()), media::MAX_SCREENSHOT_CACHE);
}
