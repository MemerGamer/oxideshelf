use super::*;
use crate::{
    catalog::{fixture_json, Catalog},
    media, network, platform,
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
            dpkg_info: temp.path().join("dpkg/info"),
            system_applications: temp.path().join("usr/share/applications"),
            flatpak_roots: vec![temp.path().join("flatpak")],
        },
        network: origin.map(network::test_config).unwrap_or_default(),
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
        name: None,
        replaces: None,
        category: None,
        summary: None,
        homepage: None,
        license: None,
        icon: None,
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
        br#"{"schema_version":1}"#,
    ));
    let h = harness(Some(origin));
    let cache = h.shared.cache_home.join("oxideshelf/catalog.json");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, &valid).unwrap();
    refresh(&h.shared);
    assert_eq!(fs::read(&cache).unwrap(), valid);
    server.join().unwrap();
}

#[test]
fn a_computer_whose_clock_is_behind_still_shows_the_apps() {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    let tomorrow = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
    value["apps"][0]["catalog"]["checked"] = tomorrow.to_string().into();
    let catalog = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(catalog.apps.len(), 1);
}

#[test]
fn a_catalog_that_cannot_be_read_is_not_called_offline() {
    for body in [
        b"{}".to_vec(),
        b"<html>".to_vec(),
        vec![b' '; MAX_CATALOG_BYTES + 1],
    ] {
        let (origin, server) = serve(http_response("200 OK", "Content-Type: text/plain", &body));
        let h = harness(Some(origin));
        assert!(!refresh(&h.shared));
        server.join().unwrap();
        let events: Vec<_> = h.events.try_iter().collect();
        assert!(matches!(events[0], Event::Catalog(_)), "{events:?}");
        assert!(
            matches!(&events[1], Event::Failed { app: None, message } if message.contains("could not be read")),
            "{events:?}"
        );
        assert_eq!(events.len(), 2);
    }

    // Nothing answers: that is a network problem.
    let h = harness(Some("http://127.0.0.1:9".into()));
    assert!(!refresh(&h.shared));
    assert!(matches!(h.events.try_iter().next(), Some(Event::Offline)));
}

#[test]
fn an_older_catalog_does_not_replace_a_newer_one() {
    // The catalog of the harness is from 2030-01-01T00:00:00Z.
    for (made, shown) in [
        ("2029-12-31T23:00:00Z", "sample"),
        ("2030-01-01T00:00:00Z", "served"),
        ("2030-01-01T01:00:00Z", "served"),
    ] {
        let (origin, server) = serve(http_response(
            "200 OK",
            "Content-Type: application/json",
            &catalog_json_with_apps(made, vec![app_entry_json("served", "Served", b"x")]),
        ));
        let h = harness(Some(origin));
        assert!(refresh(&h.shared));
        server.join().unwrap();
        assert_eq!(h.shared.catalog.lock().unwrap().apps[0].app.id, shown);
        let saved = h.shared.cache_home.join("oxideshelf/catalog.json");
        assert_eq!(saved.exists(), shown == "served", "{made}");
    }
}

#[test]
fn running_downloads_do_not_block_the_catalog_and_the_pictures() {
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: text/plain",
        &fixture_json(),
    ));
    let h = harness(Some(origin));
    let (done, finished) = mpsc::channel();
    let shared = Arc::new(h.shared);
    let permits: Vec<_> = (0..MAX_ACTIVE_DOWNLOADS)
        .map(|_| shared.transfers.acquire(None).unwrap())
        .collect();
    let worker = shared.clone();
    thread::spawn(move || {
        load_screenshots(&worker, AppId("sample".into()));
        let _ = done.send(refresh(&worker));
    });
    assert_eq!(finished.recv_timeout(Duration::from_secs(5)), Ok(true));
    assert!(matches!(
        h.events.try_iter().next(),
        Some(Event::Screenshots { .. })
    ));
    drop(permits);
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
    let catalog = Catalog::parse(&built_in_catalog()).unwrap();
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

/// A first start without a network has only the built-in catalog.
#[test]
fn the_built_in_catalog_offers_installs_on_every_system() {
    use crate::{catalog::offer_for_system, platform::windows_install, Offer};
    use oxideshelf_catalog::{Arch, System};
    let bytes = built_in_catalog();
    assert!(bytes == include_bytes!("../../assets/catalog.json"));
    let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let catalog = load_startup_catalog(&temp.path().join("catalog.json"), &bytes);
    // Every system shows all apps, with a version.
    assert_eq!(catalog.apps.len(), raw["apps"].as_array().unwrap().len());
    assert!(catalog.apps.iter().all(|app| app.version.is_some()));

    let installs = |system, arch| {
        catalog
            .apps
            .iter()
            .any(|app| matches!(offer_for_system(app, system, arch), Offer::Managed { .. }))
    };
    assert!(installs(None, Arch::X86_64), "Linux");
    for arch in [Arch::X86_64, Arch::Aarch64] {
        assert!(installs(Some(System::Macos), arch), "macOS {arch:?}");
        let windows = catalog
            .apps
            .iter()
            .any(|app| windows_install::managed_release(app, arch).is_some());
        assert!(windows, "Windows {arch:?}");
    }
}

#[test]
fn a_release_file_that_is_gone_says_to_refresh_the_catalog() {
    let (origin, server) = serve(http_response("404 Not Found", "", b""));
    let h = harness(Some(origin));
    let id = AppId("sample".into());
    let error = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        false,
        &network::download_agent(),
    )
    .err()
    .unwrap();
    server.join().unwrap();
    assert_eq!(
        error,
        "The project no longer offers this file; refresh the catalog and try again"
    );
    assert!(h.shared.store.read().unwrap().is_empty());
}

#[test]
fn an_install_without_a_network_says_to_check_the_connection() {
    // Nothing listens on this port any more.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let h = harness(Some(format!("http://{port}")));
    let error = install(
        &h.shared,
        &AppId("sample".into()),
        &AtomicBool::new(false),
        false,
        &network::download_agent(),
    )
    .err()
    .unwrap();
    assert!(error.contains("check the connection"), "{error}");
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
fn rule_04_crash_recovery_uses_the_file_that_was_set_aside_when_there_is_no_other() {
    for name in [".previous.part", ".remove.part"] {
        let h = harness(None);
        let (_, final_path) = seed_previous(&h);
        let aside = final_path.with_file_name(name);
        fs::rename(&final_path, &aside).unwrap();
        assert!(h.shared.store.recover().unwrap().is_empty());
        assert_eq!(fs::read(final_path).unwrap(), b"old app image");
        assert!(!aside.exists());
    }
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
    let path = platform::write_desktop(
        temp.path(),
        &AppId("sample".into()),
        "Bad\nExec=evil",
        None,
        Path::new("/tmp/app $x `q\"%\\z.AppImage"),
        None,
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
    platform::remove_installed_file(&store, &AppId("sample".into()), "app.AppImage").unwrap();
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
        name: None,
        replaces: None,
        category: None,
        summary: None,
        homepage: None,
        license: None,
        icon: None,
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
    platform::configure_appimage_env(&mut cmd);
    assert_eq!(cmd.get_program(), "/tmp/fake app.AppImage");
    assert!(cmd.get_args().next().is_none());
    let envs = cmd.get_envs().collect::<BTreeMap<_, _>>();
    assert_eq!(envs[std::ffi::OsStr::new("APPIMAGE")], None);
    assert_eq!(envs[std::ffi::OsStr::new("APPDIR")], None);
    assert_eq!(envs[std::ffi::OsStr::new("ARGV0")], None);
    assert_eq!(envs[std::ffi::OsStr::new("APPIMAGE_EXTRACT_AND_RUN")], None);
}

/// Writes a program that a test starts. Another process does it: while this one has the file open
/// for writing, a process that another test starts at that moment inherits it, and the system then
/// refuses to start the program ("text file busy").
fn write_program(path: &Path, content: &[u8]) {
    let mut child = ProcessCommand::new("sh")
        .args([
            "-c",
            r#"cat > "$1.new" && chmod 755 "$1.new" && mv "$1.new" "$1""#,
            "sh",
        ])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(content).unwrap();
    assert!(child.wait().unwrap().success());
}

/// Installs a script as the sample app and opens it.
fn open_script(h: &Harness, script: &str) -> PathBuf {
    let (id, path) = seed_previous(h);
    write_program(&path, script.as_bytes());
    open(&h.shared, id);
    path
}
fn failure_within(h: &Harness, wait: Duration) -> Option<String> {
    let started = Instant::now();
    while let Some(left) = wait.checked_sub(started.elapsed()) {
        match h.events.recv_timeout(left) {
            Ok(Event::Failed { message, .. }) => return Some(message),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

#[test]
fn an_app_that_stops_with_an_error_right_after_it_started_is_reported() {
    let h = harness(None);
    let path = open_script(&h, "#!/bin/sh\nexit 127\n");
    let message = failure_within(&h, Duration::from_secs(5)).expect("a message");
    assert!(message.contains("ended with an error"), "{message}");
    assert!(
        message.ends_with(&format!("'{}'", path.display())),
        "{message}"
    );

    // An app that hands over to a running copy of itself ends without an error.
    let h = harness(None);
    open_script(&h, "#!/bin/sh\nexit 0\n");
    assert_eq!(failure_within(&h, Duration::from_millis(500)), None);

    // Somebody ended the app: directly, or through a script that passes it on.
    for script in ["#!/bin/sh\nkill -TERM $$\n", "#!/bin/sh\nexit 143\n"] {
        let h = harness(None);
        open_script(&h, script);
        assert_eq!(failure_within(&h, Duration::from_millis(500)), None);
    }
}

#[test]
fn the_message_of_an_app_that_stopped_comes_after_the_state() {
    let h = harness(None);
    // The window clears the message on a state. Holding this lock delays the state.
    let (locked, wait) = mpsc::channel();
    thread::scope(|scope| {
        let shared = &h.shared;
        scope.spawn(move || {
            let _busy = shared.busy.lock().unwrap();
            locked.send(()).unwrap();
            thread::sleep(Duration::from_millis(300));
        });
        wait.recv().unwrap();
        open_script(&h, "#!/bin/sh\nexit 127\n");
    });
    thread::sleep(Duration::from_millis(300));
    let events: Vec<_> = h.events.try_iter().collect();
    assert!(matches!(events[0], Event::State { .. }), "{events:?}");
    assert!(matches!(events[1], Event::Failed { .. }), "{events:?}");
}

#[test]
fn opening_an_app_whose_file_was_deleted_says_how_to_go_on() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    fs::remove_file(path).unwrap();
    open(&h.shared, id);
    let message = failure_within(&h, Duration::from_secs(2)).expect("a message");
    assert!(message.contains("install it again"), "{message}");

    // The same when the whole folder is gone.
    fs::remove_dir_all(h.shared.store.apps_dir()).unwrap();
    open(&h.shared, AppId("sample".into()));
    let message = failure_within(&h, Duration::from_secs(2)).expect("a message");
    assert!(message.contains("install it again"), "{message}");
}

/// A program that writes down its `TMPDIR` and unpacks something there, as an AppImage does.
const UNPACKS: &str = r#"#!/bin/sh
mkdir -p "$TMPDIR/appimage_extracted_1"
echo "$APPIMAGE_EXTRACT_AND_RUN $APPIMAGELAUNCHER_DISABLE $TMPDIR" > "$0.env"
"#;

#[test]
fn without_fuse_every_start_uses_the_private_folder_of_the_app() {
    use std::os::unix::fs::PermissionsExt;
    let h = harness(None);
    let (_, plain) = seed_previous(&h);
    // Quotes, spaces and signs that a shell or a menu entry could read in their own way.
    let folder = plain.with_file_name("it's  a $x`y` %f folder");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("app.AppImage");
    write_program(&path, UNPACKS.as_bytes());
    let unpacked = folder.join("unpacked");
    let expected = format!("1 1 {}\n", unpacked.display());
    let seen = || {
        let file = folder.join("app.AppImage.env");
        let started = Instant::now();
        while fs::read_to_string(&file).unwrap_or_default().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(5), "no start");
            thread::sleep(Duration::from_millis(5));
        }
        let text = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        text
    };

    platform::open_managed(&path, false, || {}).unwrap();
    assert_eq!(seen(), expected);
    let mode = fs::metadata(&unpacked).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);

    let command = platform::terminal_command(&path, false);
    assert!(ProcessCommand::new("sh")
        .args(["-c", &command])
        .status()
        .unwrap()
        .success());
    assert_eq!(seen(), expected);

    // Nothing is started when the folder is not the launcher's own.
    fs::remove_dir_all(&unpacked).unwrap();
    let elsewhere = h.shared.data_home.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    symlink(&elsewhere, &unpacked).unwrap();
    assert!(platform::open_managed(&path, false, || {}).is_err());
    assert!(platform::prepare_unpacked_dir(&path).is_err());
    assert!(!folder.join("app.AppImage.env").exists());
}

#[test]
fn unpacked_copies_are_cleared_when_the_app_does_not_run() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    let folder = path.parent().unwrap();
    let unpacked = folder.join("unpacked");
    let copy = unpacked.join("appimage_extracted_1");
    let unpack = || {
        fs::create_dir_all(&copy).unwrap();
        fs::write(unpacked.join("draft.txt"), b"draft").unwrap();
    };
    unpack();
    tidy_apps(&h.shared);
    assert!(!copy.exists());
    assert!(unpacked.join("draft.txt").exists());

    // A file that nobody changed for a long time goes too.
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(11 * 24 * 60 * 60);
    File::options()
        .write(true)
        .open(unpacked.join("draft.txt"))
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    tidy_apps(&h.shared);
    assert!(!unpacked.exists());

    // The app runs: a program from its unpacked copy, or one that only has the folder for its
    // temporary files. The copy keeps its name, because on some systems `sleep` is one program
    // with many commands and picks the command by its name.
    unpack();
    write_program(&copy.join("sleep"), &fs::read("/bin/sleep").unwrap());
    let from_copy = ProcessCommand::new(copy.join("sleep"));
    let mut with_folder = ProcessCommand::new("sleep");
    with_folder.env("TMPDIR", &unpacked);
    for mut command in [from_copy, with_folder] {
        let mut app = command.arg("30").spawn().unwrap();
        tidy_apps(&h.shared);
        let kept = copy.exists();
        assert!(app.try_wait().unwrap().is_none(), "{command:?} ended");
        app.kill().unwrap();
        app.wait().unwrap();
        assert!(kept, "{command:?}");
    }
    let mut app = ProcessCommand::new(copy.join("sleep"))
        .arg("30")
        .spawn()
        .unwrap();
    remove(&h.shared, id);
    let kept = copy.exists();
    assert!(app.try_wait().unwrap().is_none(), "the app ended");
    app.kill().unwrap();
    app.wait().unwrap();
    assert!(kept);
    tidy_apps(&h.shared);
    assert!(!folder.exists());

    let (id, _) = seed_previous(&h);
    unpack();
    remove(&h.shared, id);
    assert!(!folder.exists());
}

#[test]
fn a_menu_entry_of_an_earlier_version_is_renewed_and_a_changed_one_stays() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    let entry = platform::desktop_path(&h.shared.data_home, &id);
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    let text = |exec: &str| {
        format!("[Desktop Entry]\nName=My name\nExec={exec}\nIcon=mine\nTerminal=false\n")
    };
    let released = format!("env APPIMAGELAUNCHER_DISABLE=1 \"{}\"", path.display());
    let unpacking = format!(
        "env APPIMAGELAUNCHER_DISABLE=1 APPIMAGE_EXTRACT_AND_RUN=1 \"{}\"",
        path.display()
    );
    let current = |fuse| platform::menu_exec(&path, fuse).unwrap();
    for old in [&released, &unpacking, &current(false), &current(true)] {
        for fuse in [false, true] {
            fs::write(&entry, text(old)).unwrap();
            platform::renew_menu_entry(&h.shared.data_home, &id, &path, fuse);
            assert_eq!(fs::read_to_string(&entry).unwrap(), text(&current(fuse)));
        }
    }
    for own in [
        format!("{released} --verbose"),
        format!("env FOO=1 \"{}\"", path.display()),
        "other".to_owned(),
    ] {
        fs::write(&entry, text(&own)).unwrap();
        platform::renew_menu_entry(&h.shared.data_home, &id, &path, false);
        assert_eq!(fs::read_to_string(&entry).unwrap(), text(&own));
    }
    // An entry that the person deleted does not come back.
    fs::remove_file(&entry).unwrap();
    tidy_apps(&h.shared);
    assert!(!entry.exists());
}

#[test]
fn a_menu_entry_unpacks_the_app_when_it_cannot_be_mounted() {
    let temp = tempfile::tempdir().unwrap();
    let empty = temp.path().join("bin");
    fs::create_dir(&empty).unwrap();
    assert!(!platform::has_fusermount(empty.as_os_str()));
    // A copy that is not setuid root cannot mount for an ordinary account.
    fs::write(empty.join("fusermount3"), b"#!/bin/sh\n").unwrap();
    crate::store::set_mode(&empty.join("fusermount3"), 0o755).unwrap();
    assert!(!platform::has_fusermount(empty.as_os_str()));

    let program = Path::new("/apps/app.AppImage");
    let without = platform::menu_exec(program, false).unwrap();
    assert!(
        without.contains(" APPIMAGE_EXTRACT_AND_RUN=1 \"TMPDIR=/apps/unpacked\" "),
        "{without}"
    );
    let with = platform::menu_exec(program, true).unwrap();
    assert!(!with.contains("EXTRACT_AND_RUN"), "{with}");
}

#[test]
fn a_catalog_in_a_newer_format_is_not_called_offline() {
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/json",
        br#"{"schema_version":2,"generated_at":"2030-01-01T00:00:00Z","apps":[]}"#,
    ));
    let h = harness(Some(origin));
    let cache = h.shared.cache_home.join("oxideshelf/catalog.json");
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"the saved list").unwrap();
    assert!(!refresh(&h.shared));
    server.join().unwrap();
    assert_eq!(fs::read(&cache).unwrap(), b"the saved list");
    let events: Vec<_> = h.events.try_iter().collect();
    assert!(
        !events.iter().any(|e| matches!(e, Event::Offline)),
        "{events:?}"
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::Failed { app: None, message } if message.contains("newer"))));
}

#[test]
fn a_catalog_that_cannot_be_saved_is_still_shown() {
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/json",
        &catalog_json_with_apps(
            "2030-01-02T00:00:00Z",
            vec![app_entry_json("fresh", "Fresh", b"x")],
        ),
    ));
    let h = harness(Some(origin));
    fs::remove_dir_all(&h.shared.cache_home).unwrap();
    fs::write(&h.shared.cache_home, b"no folder").unwrap();
    assert!(refresh(&h.shared));
    server.join().unwrap();
    assert_eq!(h.shared.catalog.lock().unwrap().apps[0].app.id, "fresh");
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
    // A busy computer can pause any one start, so the fastest of several counts. A start that
    // waits for the network or the disk is slow every time.
    let mut fastest = Duration::MAX;
    for _ in 0..10 {
        let start = Instant::now();
        let engine = start_with_test_origin(
            Paths {
                data_dir: data.clone(),
                cache_dir: cache.clone(),
            },
            Box::new(|| {}),
            "http://127.0.0.1:9".into(),
        );
        fastest = fastest.min(start.elapsed());
        assert_eq!(engine.initial().entries.len(), 1);
    }
    assert!(fastest < Duration::from_millis(5), "{fastest:?}");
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
        dpkg_info: temp.path().join("dpkg/info"),
        system_applications: temp.path().join("usr/share/applications"),
        flatpak_roots: vec![],
    };
    assert_eq!(
        platform::find_external(&app, &locations),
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
        dpkg_info: temp.path().join("dpkg/info"),
        system_applications: temp.path().join("usr/share/applications"),
        flatpak_roots: vec![flatpak_root],
    };
    assert_eq!(platform::find_external(&flatpak, &locations), Some(None));
    assert_eq!(
        platform::external_desktop_path(&flatpak, &locations),
        Some(desktop)
    );
    let mut found = BTreeMap::new();
    found.insert(flatpak.app.id.clone(), None);
    let snapshot = Catalog {
        generated_at: "2026-12-17T00:00:00Z".into(),
        launcher: None,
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
fn rule_10_icon_is_returned_even_when_cache_cannot_be_written() {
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
    // Plant a regular file where the icons directory goes so caching fails.
    fs::write(cache.join("oxideshelf/icons"), b"not a directory").unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data,
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );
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

fn app_entry_json(id: &str, name: &str, body: &[u8]) -> serde_json::Value {
    let base: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    let mut entry = base["apps"][0].clone();
    let digest = Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    entry["catalog"]["id"] = id.into();
    entry["catalog"]["name"] = name.into();
    entry["catalog"]["repo"] = format!("example/{id}").into();
    entry["catalog"]["install"][0]["asset"] = format!("^{id}-[0-9.]+\\.AppImage$").into();
    entry["live"]["installs"][0]["name"] = format!("{id}-1.AppImage").into();
    entry["live"]["installs"][0]["url"] =
        format!("https://github.com/example/{id}/releases/download/v1/{id}-1.AppImage").into();
    entry["live"]["installs"][0]["size"] = body.len().into();
    entry["live"]["installs"][0]["sha256"] = digest.into();
    entry
}

fn catalog_json_with_apps(generated_at: &str, apps: Vec<serde_json::Value>) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema_version": 1,
        "generated_at": generated_at,
        "apps": apps,
    }))
    .unwrap()
}

fn wait_for_event<F>(engine: &Engine, timeout: Duration, mut predicate: F) -> bool
where
    F: FnMut(&Event) -> bool,
{
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        for event in engine.poll() {
            if predicate(&event) {
                return true;
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn parallel_installs_both_succeed() {
    let body_a = b"app-a-payload";
    let body_b = b"app-b-payload";
    let catalog_bytes = catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![
            app_entry_json("app-a", "App A", body_a),
            app_entry_json("app-b", "App B", body_b),
        ],
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let server = thread::spawn(move || {
        let mut workers = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let barrier = barrier.clone();
            workers.push(thread::spawn(move || {
                let mut req = [0u8; 2048];
                let n = stream.read(&mut req).unwrap();
                let head = String::from_utf8_lossy(&req[..n]);
                let body: &[u8] = if head.contains("/app-a-") {
                    body_a
                } else {
                    body_b
                };
                // Force both downloads to overlap in flight at the same time.
                barrier.wait();
                let resp =
                    http_response("200 OK", "Content-Type: application/octet-stream\r\n", body);
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            }));
        }
        for w in workers {
            w.join().unwrap();
        }
    });

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data.clone(),
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );
    engine.send(Command::Install {
        app: AppId("app-a".into()),
    });
    engine.send(Command::Install {
        app: AppId("app-b".into()),
    });

    let until = Instant::now() + Duration::from_secs(5);
    let mut done_a = false;
    let mut done_b = false;
    while Instant::now() < until && !(done_a && done_b) {
        for event in engine.poll() {
            match event {
                Event::State {
                    app,
                    state: AppState::Installed { found: false, .. },
                } => {
                    if app.0 == "app-a" {
                        done_a = true;
                    } else if app.0 == "app-b" {
                        done_b = true;
                    }
                }
                Event::Failed { message, .. } => panic!("unexpected failure: {message}"),
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(done_a && done_b);
    let records = Store::new(&data).read().unwrap();
    assert!(records.contains_key("app-a"));
    assert!(records.contains_key("app-b"));
    server.join().unwrap();
}

#[test]
fn refresh_and_remove_of_other_app_work_during_download() {
    let body_a = b"slow-app-a-bytes";
    let body_b = b"existing-app-b";
    let initial_catalog = catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![
            app_entry_json("app-a", "App A", body_a),
            app_entry_json("app-b", "App B", body_b),
        ],
    );
    let refreshed_catalog = catalog_json_with_apps(
        "2030-01-02T00:00:00Z",
        vec![
            app_entry_json("app-a", "App A", body_a),
            app_entry_json("app-b", "App B", body_b),
        ],
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (dl_started_tx, dl_started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let refreshed_for_server = refreshed_catalog.clone();
    let server = thread::spawn(move || {
        let mut workers = Vec::new();
        let release_rx = Arc::new(Mutex::new(release_rx));
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let dl_started_tx = dl_started_tx.clone();
            let release_rx = release_rx.clone();
            let refreshed = refreshed_for_server.clone();
            workers.push(thread::spawn(move || {
                let mut req = [0u8; 2048];
                let n = stream.read(&mut req).unwrap();
                let head = String::from_utf8_lossy(&req[..n]);
                if head.contains("/catalog.json") {
                    let resp =
                        http_response("200 OK", "Content-Type: application/json\r\n", &refreshed);
                    let _ = stream.write_all(&resp);
                    let _ = stream.flush();
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body_a.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body_a[..4]);
                    let _ = stream.flush();
                    let _ = dl_started_tx.send(());
                    let _ = release_rx
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5));
                    let _ = stream.write_all(&body_a[4..]);
                    let _ = stream.flush();
                }
            }));
        }
        for w in workers {
            w.join().unwrap();
        }
    });

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), initial_catalog).unwrap();

    // Seed app-b as already installed.
    let store = Store::new(&data);
    let b_dir = store.ensure_app_dir(&AppId("app-b".into())).unwrap();
    fs::write(b_dir.join("app.AppImage"), body_b).unwrap();
    let b_hash = Sha256::digest(body_b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let mut records = BTreeMap::new();
    records.insert(
        "app-b".into(),
        InstalledRecord {
            version: "v1".into(),
            released: Some("2026-12-17T00:00:00Z".into()),
            repo: "example/app-b".into(),
            signature: "GPG".into(),
            sha256: b_hash,
            file: "app.AppImage".into(),
            name: None,
            replaces: None,
            category: None,
            summary: None,
            homepage: None,
            license: None,
            icon: None,
        },
    );
    store.write(&records).unwrap();

    let engine = start_with_test_origin(
        Paths {
            data_dir: data.clone(),
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );
    engine.send(Command::Install {
        app: AppId("app-a".into()),
    });
    dl_started_rx.recv_timeout(Duration::from_secs(3)).unwrap();

    // While app-a is actively downloading, refresh and remove app-b.
    engine.send(Command::Refresh);
    engine.send(Command::Remove {
        app: AppId("app-b".into()),
    });

    let until = Instant::now() + Duration::from_secs(4);
    let mut saw_refresh = false;
    let mut saw_removed = false;
    while Instant::now() < until && !(saw_refresh && saw_removed) {
        for event in engine.poll() {
            match event {
                Event::Catalog(snap) if snap.generated_at == "2030-01-02T00:00:00Z" => {
                    saw_refresh = true;
                }
                Event::State {
                    app,
                    state: AppState::NotInstalled,
                } if app.0 == "app-b" => {
                    saw_removed = true;
                }
                Event::Offline => panic!("refresh should not report Offline during download"),
                Event::Failed { message, .. } => panic!("unexpected failure: {message}"),
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(saw_refresh, "refresh did not complete during download");
    assert!(
        saw_removed,
        "remove of app-b did not complete during download"
    );

    let _ = release_tx.send(());
    assert!(wait_for_event(&engine, Duration::from_secs(3), |event| {
        matches!(
            event,
            Event::State {
                app,
                state: AppState::Installed { found: false, .. }
            } if app.0 == "app-a"
        )
    }));
    let records = store.read().unwrap();
    assert!(records.contains_key("app-a"));
    assert!(!records.contains_key("app-b"));
    server.join().unwrap();
}

#[test]
fn second_engine_on_same_folder_does_not_disturb_running_download() {
    let body_a = b"in-flight-download-body";
    let catalog_bytes = catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![app_entry_json("app-a", "App A", body_a)],
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut req = [0u8; 2048];
        let _ = stream.read(&mut req);
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body_a.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&body_a[..6]);
        let _ = stream.flush();
        let _ = started_tx.send(());
        let _ = release_rx.recv_timeout(Duration::from_secs(5));
        let _ = stream.write_all(&body_a[6..]);
        let _ = stream.flush();
    });

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let paths = Paths {
        data_dir: data.clone(),
        cache_dir: cache,
    };

    let engine1 = start_with_test_origin(paths.clone(), Box::new(|| {}), origin.clone());
    engine1.send(Command::Install {
        app: AppId("app-a".into()),
    });
    started_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let part = Store::new(&data)
        .app_dir(&AppId("app-a".into()))
        .unwrap()
        .join(".download.part");
    assert!(part.is_file());

    // Start a second engine on the exact same folders; its recover() must skip the locked app.
    let engine2 = start_with_test_origin(paths, Box::new(|| {}), origin);
    assert!(wait_for_event(&engine2, Duration::from_secs(3), |event| {
        if let Event::Failed { message, .. } = event {
            panic!("second engine failed on startup: {message}");
        }
        matches!(event, Event::Catalog(_))
    }));
    assert!(
        part.is_file(),
        "second engine removed active .download.part"
    );

    let _ = release_tx.send(());
    assert!(wait_for_event(&engine1, Duration::from_secs(3), |event| {
        if let Event::Failed { message, .. } = event {
            panic!("first engine failed: {message}");
        }
        matches!(
            event,
            Event::State {
                app,
                state: AppState::Installed { found: false, .. }
            } if app.0 == "app-a"
        )
    }));
    assert_eq!(
        fs::read(
            Store::new(&data)
                .app_dir(&AppId("app-a".into()))
                .unwrap()
                .join("app.AppImage")
        )
        .unwrap(),
        body_a
    );
    server.join().unwrap();
}

#[test]
fn transfer_gate_cancel_wakes_without_polling() {
    let gate = Arc::new(TransferGate::new());
    let mut permits = Vec::new();
    for _ in 0..MAX_ACTIVE_DOWNLOADS {
        permits.push(gate.acquire(None).unwrap());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let waiter_gate = gate.clone();
    let waiter_cancel = cancel.clone();
    let waiter = thread::spawn(move || waiter_gate.acquire(Some(&waiter_cancel)).err());
    thread::sleep(Duration::from_millis(20));
    let started = Instant::now();
    cancel.store(true, Ordering::Release);
    gate.notify_all();
    let err = waiter.join().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(err.contains("canceled"));
    drop(permits);
}

#[test]
fn queued_third_install_starts_on_worker_completion_without_polling() {
    let body_a = b"queued-a";
    let body_b = b"queued-b";
    let body_c = b"queued-c";
    let catalog_bytes = catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![
            app_entry_json("app-a", "App A", body_a),
            app_entry_json("app-b", "App B", body_b),
            app_entry_json("app-c", "App C", body_c),
        ],
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let mut workers = Vec::new();
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            workers.push(thread::spawn(move || {
                let mut req = [0u8; 2048];
                let n = stream.read(&mut req).unwrap();
                let head = String::from_utf8_lossy(&req[..n]);
                let body: &[u8] = if head.contains("/app-a-") {
                    body_a
                } else if head.contains("/app-b-") {
                    body_b
                } else {
                    body_c
                };
                let resp =
                    http_response("200 OK", "Content-Type: application/octet-stream\r\n", body);
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            }));
        }
        for w in workers {
            w.join().unwrap();
        }
    });

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data.clone(),
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );
    engine.send(Command::Install {
        app: AppId("app-a".into()),
    });
    engine.send(Command::Install {
        app: AppId("app-b".into()),
    });
    engine.send(Command::Install {
        app: AppId("app-c".into()),
    });

    let until = Instant::now() + Duration::from_secs(5);
    let mut done = std::collections::BTreeSet::new();
    while Instant::now() < until && done.len() < 3 {
        for event in engine.poll() {
            match event {
                Event::State {
                    app,
                    state: AppState::Installed { found: false, .. },
                } => {
                    done.insert(app.0);
                }
                Event::Failed { message, .. } => panic!("unexpected failure: {message}"),
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(done.len(), 3);
    server.join().unwrap();
}

#[test]
fn open_reacts_immediately_while_icon_warming_hangs() {
    let png = png_bytes(96, 96);
    let digest = media::picture_for_test("media/sample/icon.png", &png, 96, 96, "").sha256;
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["generated_at"] = "2030-01-01T00:00:00Z".into();
    value["apps"][0]["live"]["media"] = serde_json::json!({
        "icon": {
            "path": "media/sample/icon.png",
            "sha256": digest,
            "size": png.len(),
            "width": 96,
            "height": 96
        },
        "screenshots": []
    });
    let catalog_bytes = serde_json::to_vec(&value).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let server = thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut req = [0u8; 2048];
        let _ = stream.read(&mut req);
        let _ = accepted_tx.send(());
        let _ = release_rx.recv_timeout(Duration::from_secs(5));
    });

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: data,
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );

    accepted_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    let started = Instant::now();
    engine.send(Command::Open {
        app: AppId("sample".into()),
    });
    assert!(wait_for_event(
        &engine,
        Duration::from_millis(250),
        |event| { matches!(event, Event::Failed { app: Some(app), .. } if app.0 == "sample") }
    ));
    assert!(
        started.elapsed() < Duration::from_millis(250),
        "Open waited {:?}",
        started.elapsed()
    );
    let _ = release_tx.send(());
    server.join().unwrap();
}

#[test]
fn recover_handles_each_app_separately_and_reports_the_damaged_one() {
    let h = harness(None);
    let broken_id = AppId("broken-app".into());
    let healthy_id = AppId("healthy-app".into());
    let broken_dir = h.shared.store.ensure_app_dir(&broken_id).unwrap();
    let healthy_dir = h.shared.store.ensure_app_dir(&healthy_id).unwrap();

    fs::write(broken_dir.join("app.AppImage"), b"corrupt current").unwrap();
    fs::create_dir(broken_dir.join(".previous.part")).unwrap();

    fs::write(healthy_dir.join(".previous.part"), b"good old release").unwrap();
    let good_hash = Sha256::digest(b"good old release")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();

    let mut records = BTreeMap::new();
    records.insert(
        broken_id.0.clone(),
        InstalledRecord {
            version: "v1".into(),
            released: None,
            repo: "example/broken".into(),
            signature: "GPG".into(),
            sha256: "a".repeat(64),
            file: "app.AppImage".into(),
            name: None,
            replaces: None,
            category: None,
            summary: None,
            homepage: None,
            license: None,
            icon: None,
        },
    );
    records.insert(
        healthy_id.0.clone(),
        InstalledRecord {
            version: "v1".into(),
            released: None,
            repo: "example/healthy".into(),
            signature: "GPG".into(),
            sha256: good_hash,
            file: "app.AppImage".into(),
            name: None,
            replaces: None,
            category: None,
            summary: None,
            homepage: None,
            license: None,
            icon: None,
        },
    );
    h.shared.store.write(&records).unwrap();

    let failures = h.shared.store.recover().unwrap();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, broken_id);
    assert_eq!(
        fs::read(healthy_dir.join("app.AppImage")).unwrap(),
        b"good old release"
    );
    assert!(!healthy_dir.join(".previous.part").exists());
}

#[test]
fn pacman_external_matching_compares_exact_package_name() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("pacman/local");
    fs::create_dir_all(db.join("mailcraft-web-1.0-1")).unwrap();
    fs::write(db.join("ALPM_DB_VERSION"), "9\n").unwrap();

    let mut app = Catalog::parse(&fixture_json()).unwrap().apps.remove(0);
    app.app.install[0].kind = InstallKind::Aur;
    app.app.install[0].package = Some("mailcraft".into());
    app.app.install[0].asset = None;
    let locations = SystemLocations {
        data_home: temp.path().join("data"),
        pacman_db: db.clone(),
        dpkg_info: temp.path().join("dpkg/info"),
        system_applications: temp.path().join("usr/share/applications"),
        flatpak_roots: vec![],
    };
    assert_eq!(platform::find_external(&app, &locations), None);

    fs::create_dir_all(db.join("mailcraft-0.46.0-1")).unwrap();
    assert_eq!(
        platform::find_external(&app, &locations),
        Some(Some("0.46.0-1".into()))
    );
}

#[test]
fn opening_a_package_without_a_menu_entry_does_not_say_to_install_it() {
    let h = harness(None);
    {
        let mut catalog = h.shared.catalog.lock().unwrap();
        let choice = &mut catalog.apps[0].app.install[0];
        choice.kind = InstallKind::Aur;
        choice.package = Some("sample-bin".into());
        choice.asset = None;
    }
    let package = h.shared.locations.pacman_db.join("sample-bin-1.2-1");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("files"), "%FILES%\nusr/bin/sample\n").unwrap();
    open(&h.shared, AppId("sample".into()));
    let message = failure_within(&h, Duration::from_secs(2)).expect("a message");
    assert!(message.contains("no menu entry"), "{message}");
    assert!(!message.contains("install it"), "{message}");
}

#[test]
fn aur_open_reads_desktop_file_from_pacman_files_list() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("pacman/local");
    let pkg_dir = db.join("wordcraft-bin-0.21.0-1");
    fs::create_dir_all(&pkg_dir).unwrap();
    let sys_apps = temp.path().join("usr/share/applications");
    fs::create_dir_all(&sys_apps).unwrap();
    let real_desktop = sys_apps.join("ai.storyteller.wordcraft.desktop");
    fs::write(
        &real_desktop,
        "[Desktop Entry]\nName=WordCraft\nExec=wordcraft\n",
    )
    .unwrap();
    let hidden_desktop = sys_apps.join("ai.storyteller.wordcraft-url.desktop");
    fs::write(
        &hidden_desktop,
        "[Desktop Entry]\nName=WordCraft URL\nNoDisplay=true\nExec=wordcraft %u\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("files"),
        "%FILES%\nusr/\nusr/share/applications/\nusr/share/applications/../escape.desktop\nusr/share/applications/ai.storyteller.wordcraft-url.desktop\nusr/share/applications/ai.storyteller.wordcraft.desktop\n%BACKUP%\n",
    )
    .unwrap();

    let mut app = Catalog::parse(&fixture_json()).unwrap().apps.remove(0);
    app.app.install[0].kind = InstallKind::Aur;
    app.app.install[0].package = Some("wordcraft-bin".into());
    app.app.install[0].asset = None;
    let locations = SystemLocations {
        data_home: temp.path().join("data"),
        pacman_db: db,
        dpkg_info: temp.path().join("dpkg/info"),
        system_applications: sys_apps,
        flatpak_roots: vec![],
    };
    assert_eq!(
        platform::external_desktop_path(&app, &locations),
        Some(real_desktop)
    );
}

#[test]
fn offer_reflects_installability_sha256_and_architecture() {
    use crate::Offer;
    use oxideshelf_catalog::Arch;

    // 1. Valid x86_64 AppImage with SHA-256 -> Managed on x86_64, Unavailable on aarch64.
    let catalog = Catalog::parse(&fixture_json()).unwrap();
    let x86_snap = catalog.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::X86_64,
    );
    assert!(matches!(x86_snap.entries[0].offer, Offer::Managed { .. }));
    let arm_snap = catalog.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::Aarch64,
    );
    assert!(matches!(arm_snap.entries[0].offer, Offer::Unavailable));

    // 2. AppImage without SHA-256 (even with sha512 checksum) -> Manual, not Managed.
    let mut no_sha: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    no_sha["apps"][0]["live"]["installs"][0]["sha256"] = serde_json::Value::Null;
    no_sha["apps"][0]["live"]["installs"][0]["checksum"] = serde_json::json!({
        "name": "sample-1.AppImage.sha512sum",
        "url": "https://github.com/example/sample/releases/download/v1/sample-1.AppImage.sha512sum",
        "algorithm": "sha512"
    });
    let no_sha_cat = Catalog::parse(&serde_json::to_vec(&no_sha).unwrap()).unwrap();
    let snap = no_sha_cat.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::X86_64,
    );
    assert!(matches!(snap.entries[0].offer, Offer::Manual { ref choices } if !choices.is_empty()));

    // 3. AppImage with sha256 checksum file URL -> Managed.
    no_sha["apps"][0]["live"]["installs"][0]["checksum"]["algorithm"] = "sha256".into();
    let sha_file_cat = Catalog::parse(&serde_json::to_vec(&no_sha).unwrap()).unwrap();
    let snap = sha_file_cat.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::X86_64,
    );
    assert!(matches!(snap.entries[0].offer, Offer::Managed { .. }));

    // 4. AppImage missing in latest release + AUR choice for any arch -> Manual on both arches.
    let mut missing_asset: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    missing_asset["apps"][0]["catalog"]["install"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"kind": "aur", "arch": "any", "asset": null, "package": "sample-bin"}));
    missing_asset["apps"][0]["live"]["installs"] = serde_json::json!([null, null]);
    let missing_cat = Catalog::parse(&serde_json::to_vec(&missing_asset).unwrap()).unwrap();
    let x86 = missing_cat.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::X86_64,
    );
    assert!(matches!(x86.entries[0].offer, Offer::Manual { .. }));
    let arm = missing_cat.snapshot_for_arch(
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        Arch::Aarch64,
    );
    assert!(matches!(arm.entries[0].offer, Offer::Manual { .. }));
}

#[test]
fn arch_packages_are_offered_only_where_pacman_is_and_name_no_helper() {
    use crate::catalog::manual_choices;
    use oxideshelf_catalog::Arch;
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["install"] = serde_json::json!([
        {"kind": "deb", "arch": "x86_64", "asset": "^sample\\.deb$"},
        {"kind": "arch-package", "arch": "any", "asset": "^sample\\.pkg\\.tar\\.zst$"},
        {"kind": "aur", "arch": "any", "package": "sample-bin"}
    ]);
    value["apps"][0]["live"]["installs"] = serde_json::json!([null, null, null]);
    let catalog = Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
    let app = &catalog.apps[0];
    let labels = |arch, pacman| {
        manual_choices(app, arch, pacman)
            .into_iter()
            .map(|choice| choice.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(Arch::X86_64, true),
        ["DEB package", "Arch package", "AUR package"]
    );
    assert_eq!(labels(Arch::X86_64, false), ["DEB package"]);
    let aur = manual_choices(app, Arch::X86_64, true).pop().unwrap();
    assert_eq!(aur.command.as_deref(), Some("sample-bin"));
    assert_eq!(aur.url, "https://aur.archlinux.org/packages/sample-bin");
    // Nothing else is listed for this processor, and there is a build for it.
    assert_eq!(
        labels(Arch::Aarch64, false),
        ["Release page (only Arch Linux packages are listed)"]
    );
}

#[test]
fn startup_catalog_picks_newer_generated_at_between_cached_and_builtin() {
    let temp = tempfile::tempdir().unwrap();
    let cache_path = temp.path().join("catalog.json");
    let older = catalog_json_with_apps(
        "2026-01-01T00:00:00Z",
        vec![app_entry_json("old-app", "Old App", b"old")],
    );
    let newer = catalog_json_with_apps(
        "2026-12-17T12:00:00Z",
        vec![app_entry_json("new-app", "New App", b"new")],
    );

    // Cached older than built-in -> built-in wins.
    fs::write(&cache_path, &older).unwrap();
    let chosen = load_startup_catalog(&cache_path, &newer);
    assert_eq!(chosen.generated_at, "2026-12-17T12:00:00Z");
    assert_eq!(chosen.apps[0].app.id, "new-app");

    // Cached newer than built-in -> cached wins.
    fs::write(&cache_path, &newer).unwrap();
    let chosen = load_startup_catalog(&cache_path, &older);
    assert_eq!(chosen.generated_at, "2026-12-17T12:00:00Z");
    assert_eq!(chosen.apps[0].app.id, "new-app");
}

fn catalog_json_with_launcher(launcher: Option<serde_json::Value>) -> Vec<u8> {
    let mut root: serde_json::Value = serde_json::from_slice(&catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![app_entry_json("other-app", "Other App", b"other")],
    ))
    .unwrap();
    if let Some(launcher) = launcher {
        root["launcher"] = launcher;
    }
    serde_json::to_vec(&root).unwrap()
}

fn launcher_of(bytes: &[u8]) -> Option<crate::LauncherRelease> {
    Catalog::parse(bytes)
        .unwrap()
        .snapshot(&BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new())
        .launcher
}

#[test]
fn catalog_without_launcher_object_still_loads_and_names_no_release() {
    // This is what every catalog published before this field looks like.
    let snapshot = Catalog::parse(&catalog_json_with_launcher(None))
        .unwrap()
        .snapshot(&BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new());
    assert_eq!(snapshot.entries.len(), 1);
    assert_eq!(snapshot.launcher, None);
}

#[test]
fn catalog_names_the_newest_launcher_release() {
    let release = launcher_of(&catalog_json_with_launcher(Some(serde_json::json!({
        "version": "0.1.1",
        "released": "2026-12-18T00:00:00Z",
        "from_a_future_schema": true
    }))))
    .unwrap();
    assert_eq!(release.version, "0.1.1");
    assert_eq!(
        release.url,
        "https://github.com/MemerGamer/oxideshelf/releases/tag/v0.1.1"
    );
}

#[test]
fn unusable_launcher_object_does_not_spoil_the_catalog() {
    for launcher in [
        serde_json::json!(null),
        serde_json::json!({"version": "not a version"}),
        serde_json::json!({"version": 3}),
        serde_json::json!([1, 2]),
    ] {
        let bytes = catalog_json_with_launcher(Some(launcher));
        let snapshot = Catalog::parse(&bytes).unwrap().snapshot(
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.launcher, None);
    }
}

#[test]
fn cached_catalog_carries_the_launcher_release_to_the_first_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let cache_path = temp.path().join("catalog.json");
    fs::write(
        &cache_path,
        catalog_json_with_launcher(Some(serde_json::json!({"version": "0.2.0"}))),
    )
    .unwrap();
    let older_builtin = catalog_json_with_apps(
        "2026-01-01T00:00:00Z",
        vec![app_entry_json("old-app", "Old App", b"old")],
    );
    let chosen = load_startup_catalog(&cache_path, &older_builtin);
    let snapshot = chosen.snapshot(&BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new());
    assert_eq!(snapshot.launcher.unwrap().version, "0.2.0");
}

#[test]
fn removed_from_catalog_app_stays_visible_opens_and_removes_and_old_records_load() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("xdg-data");
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();

    // Catalog only lists "other-app", not "legacy-app".
    let catalog_bytes = catalog_json_with_apps(
        "2030-01-01T00:00:00Z",
        vec![app_entry_json("other-app", "Other App", b"other")],
    );
    fs::write(cache.join("oxideshelf/catalog.json"), catalog_bytes).unwrap();

    // Write a legacy installed.json (without the newer optional metadata fields).
    let store = Store::new(&data);
    let legacy_id = AppId("legacy-app".into());
    let app_dir = store.ensure_app_dir(&legacy_id).unwrap();
    let started = data.join("started");
    let script = format!("#!/bin/sh\n: > '{}'\n", started.display());
    let app_path = app_dir.join("app.AppImage");
    write_program(&app_path, script.as_bytes());
    let digest = Sha256::digest(script)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let legacy_json = serde_json::json!({
        "schema_version": 1,
        "apps": {
            "legacy-app": {
                "version": "v0.9",
                "released": "2026-11-01T00:00:00Z",
                "repo": "example/legacy",
                "signature": "No signature",
                "sha256": digest,
                "file": "app.AppImage"
            }
        }
    });
    fs::write(
        store.manifest_path(),
        serde_json::to_vec_pretty(&legacy_json).unwrap(),
    )
    .unwrap();

    // Old record loads cleanly and appears in initial snapshot.
    let engine = start_with_test_origin(
        Paths {
            data_dir: data.clone(),
            cache_dir: cache,
        },
        Box::new(|| {}),
        "http://127.0.0.1:9".into(),
    );
    let initial = engine.initial();
    let entry = initial
        .entries
        .iter()
        .find(|e| e.app.id == "legacy-app")
        .expect("removed-from-catalog app must stay visible");
    assert!(matches!(
        entry.state,
        AppState::Installed {
            version: Some(ref v),
            found: false
        } if v == "v0.9"
    ));
    assert_eq!(entry.problems, vec!["No longer in the catalog."]);

    // Open works from the installed record alone.
    engine.send(Command::Open {
        app: legacy_id.clone(),
    });
    assert!(wait_for_event(&engine, Duration::from_secs(3), |event| {
        if let Event::Failed { message, .. } = event {
            panic!("Open of removed-from-catalog app failed: {message}");
        }
        matches!(
            event,
            Event::State {
                app,
                state: AppState::Installed { found: false, .. }
            } if app.0 == "legacy-app"
        )
    }));

    // Without its file, a program that has not started yet would end with an error.
    let limit = Instant::now() + Duration::from_secs(10);
    while !started.exists() {
        assert!(Instant::now() < limit, "the app did not start");
        thread::sleep(Duration::from_millis(5));
    }

    // Remove works from the installed record alone.
    engine.send(Command::Remove {
        app: legacy_id.clone(),
    });
    assert!(wait_for_event(&engine, Duration::from_secs(3), |event| {
        if let Event::Failed { message, .. } = event {
            panic!("Remove of removed-from-catalog app failed: {message}");
        }
        matches!(
            event,
            Event::State {
                app,
                state: AppState::NotInstalled
            } if app.0 == "legacy-app"
        )
    }));
    assert!(!store.read().unwrap().contains_key("legacy-app"));
    assert!(!app_dir.exists());
}

#[test]
fn remove_succeeds_when_appimage_deleted_by_hand_and_removes_empty_folder() {
    let h = harness(None);
    let empty_id = AppId("empty-after".into());
    let keep_id = AppId("keeps-notes".into());
    let empty_dir = h.shared.store.ensure_app_dir(&empty_id).unwrap();
    let keep_dir = h.shared.store.ensure_app_dir(&keep_id).unwrap();
    fs::write(keep_dir.join("notes.txt"), b"user settings").unwrap();

    // Neither app has app.AppImage on disk (deleted by hand).
    let mut records = BTreeMap::new();
    for id in [&empty_id, &keep_id] {
        records.insert(
            id.0.clone(),
            InstalledRecord {
                version: "v1".into(),
                released: None,
                repo: format!("example/{}", id.0),
                signature: "No signature".into(),
                sha256: "a".repeat(64),
                file: "app.AppImage".into(),
                name: Some(id.0.clone()),
                replaces: None,
                category: None,
                summary: None,
                homepage: None,
                license: None,
                icon: None,
            },
        );
    }
    h.shared.store.write(&records).unwrap();
    *h.shared.records.lock().unwrap() = records;

    remove(&h.shared, empty_id.clone());
    remove(&h.shared, keep_id.clone());

    let events: Vec<_> = h.events.try_iter().collect();
    assert!(
        !events.iter().any(|e| matches!(e, Event::Failed { .. })),
        "unexpected failure events: {events:?}"
    );
    assert!(h.shared.store.read().unwrap().is_empty());
    assert!(!empty_dir.exists(), "empty app folder should be removed");
    assert!(keep_dir.is_dir(), "non-empty app folder should stay");
    assert_eq!(
        fs::read(keep_dir.join("notes.txt")).unwrap(),
        b"user settings"
    );
}

#[test]
fn desktop_entry_uses_app_icon_when_available_and_removes_it_with_app() {
    let png = png_bytes(96, 96);
    let icon_pic = media::picture_for_test("media/sample/icon.png", &png, 96, 96, "");
    let body = b"abc";

    // 1. Install with checked 96x96 icon -> Icon= points to absolute app icon.png.
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream\r\n",
        body,
    ));
    let h = harness(Some(origin));
    let id = AppId("sample".into());
    h.shared.catalog.lock().unwrap().apps[0].icon = Some(icon_pic);
    h.shared
        .icons
        .lock()
        .unwrap()
        .insert(id.0.clone(), Arc::from(png.as_slice()));
    let record = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        false,
        &network::agent(),
    )
    .unwrap();
    server.join().unwrap();

    assert_eq!(record.icon.as_deref(), Some("icon.png"));
    let app_dir = h.shared.store.app_dir(&id).unwrap();
    let icon_path = app_dir.join("icon.png");
    assert_eq!(fs::read(&icon_path).unwrap(), png);
    let desktop = fs::read_to_string(platform::desktop_path(&h.shared.data_home, &id)).unwrap();
    assert!(
        desktop.contains(&format!("Icon={}\n", icon_path.display())),
        "desktop entry missing absolute app icon: {desktop}"
    );

    // Removing the app removes icon.png, desktop entry, and empty app folder.
    remove(&h.shared, id.clone());
    assert!(!icon_path.exists());
    assert!(!platform::desktop_path(&h.shared.data_home, &id).exists());
    assert!(!app_dir.exists());

    // 2. Install without icon -> Icon=oxideshelf fallback.
    let (origin2, server2) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream\r\n",
        body,
    ));
    let h2 = harness(Some(origin2));
    let record2 = install(
        &h2.shared,
        &id,
        &AtomicBool::new(false),
        false,
        &network::agent(),
    )
    .unwrap();
    server2.join().unwrap();
    assert!(record2.icon.is_none());
    assert!(!h2
        .shared
        .store
        .app_dir(&id)
        .unwrap()
        .join("icon.png")
        .exists());
    let desktop2 = fs::read_to_string(platform::desktop_path(&h2.shared.data_home, &id)).unwrap();
    assert!(desktop2.contains("Icon=oxideshelf\n"));
}

#[test]
fn screenshot_cache_evicts_oldest_files_when_full_without_error() {
    // 1. Direct eviction test with tight limit and explicit modified times.
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("screenshots");
    fs::create_dir_all(&dir).unwrap();
    let now = std::time::SystemTime::now();
    let oldest = dir.join("oldest.png");
    let middle = dir.join("middle.png");
    let newest = dir.join("newest.png");
    let write_with_time = |path: &Path, len: usize, secs_ago: u64| {
        let mut f = fs::File::create(path).unwrap();
        f.write_all(&vec![b'x'; len]).unwrap();
        f.set_modified(now - Duration::from_secs(secs_ago)).unwrap();
    };
    write_with_time(&oldest, 600, 300);
    write_with_time(&middle, 600, 200);
    write_with_time(&newest, 400, 100);

    let fresh = dir.join("fresh.png");
    media::cache_screenshot(&dir, &fresh, &vec![b'n'; 500], 1000).unwrap();
    assert!(!oldest.exists(), "oldest file should be evicted");
    assert!(!middle.exists(), "second oldest file should be evicted");
    assert!(newest.exists(), "newest file should remain");
    assert!(fresh.exists(), "new screenshot should be cached");
    assert_eq!(media::cache_size(&dir), 900);

    // 2. End-to-end screenshots() call when cache is already at MAX_SCREENSHOT_CACHE.
    let png = png_bytes(320, 200);
    let pic = media::picture_for_test("media/sample/shot.png", &png, 320, 200, "Main window.");
    let (origin, server) = serve(http_response("200 OK", "Content-Type: image/png\r\n", &png));
    let h = harness(Some(origin));
    h.shared.catalog.lock().unwrap().apps[0].screenshots = vec![pic];
    let shot_dir = h.shared.cache_home.join("oxideshelf/screenshots");
    fs::create_dir_all(&shot_dir).unwrap();
    let stale = shot_dir.join("stale-0.png");
    let stale_file = fs::File::create(&stale).unwrap();
    stale_file.set_len(media::MAX_SCREENSHOT_CACHE).unwrap();
    stale_file
        .set_modified(now - Duration::from_secs(600))
        .unwrap();

    let catalog = h.shared.catalog.lock().unwrap().clone();
    let (images, err) = media::screenshots(
        &h.shared.agent,
        &h.shared.network,
        &h.shared.cache_home,
        &AppId("sample".into()),
        &catalog,
        &h.shared.store,
    );
    server.join().unwrap();
    assert!(
        err.is_none(),
        "full cache should evict without error: {err:?}"
    );
    assert_eq!(images.len(), 1);
    assert!(!stale.exists());
    assert_eq!(fs::read(shot_dir.join("sample-0.png")).unwrap(), png);
    assert!(media::cache_size(&shot_dir) <= media::MAX_SCREENSHOT_CACHE);
}

#[test]
fn a_failed_install_sends_the_message_after_the_state() {
    let (origin, server) = serve(http_response("404 Not Found", "", b""));
    let h = harness(Some(origin));
    let id = AppId("sample".into());
    run_install(
        &h.shared,
        &id,
        Arc::new(AtomicBool::new(false)),
        false,
        network::download_agent(),
    );
    server.join().unwrap();
    let events: Vec<_> = h.events.try_iter().collect();
    assert!(matches!(events.last(), Some(Event::Failed { app: Some(app), .. }) if *app == id));
    assert!(matches!(
        &events[events.len() - 2],
        Event::State {
            state: AppState::NotInstalled,
            ..
        }
    ));
}

#[test]
fn a_new_list_keeps_the_state_of_a_running_download() {
    let h = harness(None);
    let id = AppId("sample".into());
    set_busy(&h.shared, &id, AppState::Downloading { done: 1, total: 3 });
    publish_catalog(&h.shared);
    clear_busy(&h.shared, &id);
    publish_catalog(&h.shared);
    let lists: Vec<_> = h
        .events
        .try_iter()
        .filter_map(|event| match event {
            Event::Catalog(list) => Some(list.entries[0].state.clone()),
            _ => None,
        })
        .collect();
    assert!(matches!(
        lists[0],
        AppState::Downloading { done: 1, total: 3 }
    ));
    assert!(matches!(lists[1], AppState::NotInstalled));
}

#[test]
fn a_waiting_install_is_shown_and_can_be_canceled() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let apps = ["app-a", "app-b", "app-c"];
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join("xdg-cache");
    fs::create_dir_all(cache.join("oxideshelf")).unwrap();
    fs::write(
        cache.join("oxideshelf/catalog.json"),
        catalog_json_with_apps(
            "2030-01-01T00:00:00Z",
            apps.iter()
                .map(|id| app_entry_json(id, id, b"payload"))
                .collect(),
        ),
    )
    .unwrap();
    let engine = start_with_test_origin(
        Paths {
            data_dir: temp.path().join("xdg-data"),
            cache_dir: cache,
        },
        Box::new(|| {}),
        origin,
    );
    // The server never answers, so the first two stay active and the third one waits.
    for id in apps {
        engine.send(Command::Install {
            app: AppId(id.into()),
        });
    }
    let is_c = |app: &AppId| app.0 == "app-c";
    assert!(wait_for_event(
        &engine,
        Duration::from_secs(5),
        |event| matches!(event, Event::State { app, state: AppState::Downloading { done: 0, total: 7 } } if is_c(app))
    ));
    engine.send(Command::Cancel {
        app: AppId("app-c".into()),
    });
    assert!(wait_for_event(
        &engine,
        Duration::from_secs(1),
        |event| matches!(event, Event::State { app, state: AppState::NotInstalled } if is_c(app))
    ));
    for id in &apps[..2] {
        engine.send(Command::Cancel {
            app: AppId((*id).into()),
        });
    }
}

#[test]
fn leftovers_of_an_app_without_a_record_do_not_block_a_new_install() {
    let h = harness(None);
    let id = AppId("sample".into());
    let folder = h.shared.store.ensure_app_dir(&id).unwrap();
    fs::write(folder.join(".previous.part"), b"old").unwrap();
    assert!(h.shared.store.recover().unwrap().is_empty());
    assert!(!folder.exists());
}

fn digest_of(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

/// The catalog of the harness, with one release of `body` for the sample app.
fn offer_release(h: &Harness, version: &str, released: &str, body: &[u8]) {
    let mut catalog = h.shared.catalog.lock().unwrap();
    let app = &mut catalog.apps[0];
    app.version = Some(version.into());
    app.released = Some(released.into());
    for asset in app.assets.iter_mut().flatten() {
        asset.size = body.len() as u64;
        asset.sha256 = Some(digest_of(body));
    }
}

fn update_sample(h: &Harness, id: &AppId) -> Result<InstalledRecord, String> {
    install(
        &h.shared,
        id,
        &AtomicBool::new(false),
        true,
        &network::download_agent(),
    )
}

#[test]
fn an_update_never_replaces_a_newer_file_that_the_app_put_there_itself() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    fs::write(&path, b"release the app downloaded itself").unwrap();
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", b"older catalog release");

    let error = update_sample(&h, &id).unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(
        fs::read(&path).unwrap(),
        b"release the app downloaded itself"
    );
}

/// Updates the sample app, whose menu entry holds `text`, and returns the new text.
fn menu_entry_after_update(text: Option<&str>) -> Option<String> {
    let body = b"new release";
    let (origin, server) = serve(http_response("200 OK", "Content-Type: text/plain", body));
    let h = harness(Some(origin));
    let (id, path) = seed_previous(&h);
    // The app was called "Old Name" when it was installed.
    let mut records = h.shared.store.read().unwrap();
    records.get_mut("sample").unwrap().name = Some("Old Name".into());
    h.shared.store.write(&records).unwrap();
    offer_release(&h, "v1", "2030-01-01T00:00:00Z", body);
    let entry = platform::desktop_path(&h.shared.data_home, &id);
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    let place = |text: &str| text.replace("PROGRAM", path.to_str().unwrap());
    if let Some(text) = text {
        fs::write(&entry, place(text)).unwrap();
    }
    update_sample(&h, &id).unwrap();
    server.join().unwrap();
    let exec = platform::menu_exec(&path, platform::fuse_available()).unwrap();
    let updated = fs::read_to_string(&entry).ok()?;
    Some(
        updated
            .replace(&exec, "NEW EXEC")
            .replace(path.to_str().unwrap(), "PROGRAM"),
    )
}

#[test]
fn an_update_keeps_what_the_person_changed_in_the_menu_entry() {
    let exec = "env APPIMAGELAUNCHER_DISABLE=1 \"PROGRAM\"";
    // Nothing was changed: the entry follows the new version, and an entry of an earlier launcher
    // gets the menu group of the app.
    let head = "[Desktop Entry]\nType=Application\n";
    assert_eq!(
        menu_entry_after_update(Some(&format!(
            "{head}Name=Old Name\nExec={exec}\nIcon=/old/oxideshelf/apps/sample/icon.png\nTerminal=false\nCategories=Utility;\n"
        )))
        .unwrap(),
        format!("{head}Name=Sample Client\nExec=NEW EXEC\nIcon=oxideshelf\nCategories=Network;InstantMessaging;\nTerminal=false\n")
    );
    // Every line was changed, and one was added.
    let own = format!(
        "{head}Name=Mine\nExec=env LANG=C \"PROGRAM\" --quiet\nIcon=/home/me/icon.png\nCategories=Utility;\nTerminal=false\nStartupWMClass=sample\n"
    );
    assert_eq!(menu_entry_after_update(Some(&own)).unwrap(), own);
    // Only the group was changed, to the one that earlier versions wrote.
    let own =
        format!("{head}Name=Mine\nExec=mine\nIcon=mine\nCategories=Utility;\nTerminal=false\n");
    assert_eq!(menu_entry_after_update(Some(&own)).unwrap(), own);
    // The entry was deleted.
    assert_eq!(menu_entry_after_update(None), None);
}

#[test]
fn a_new_menu_entry_is_in_the_group_of_its_app() {
    use oxideshelf_catalog::Category;
    let temp = tempfile::tempdir().unwrap();
    for (category, group) in [
        (Some(Category::Office), "Office;"),
        (Some(Category::Gaming), "Game;"),
        (None, "Utility;"),
    ] {
        let path = platform::write_desktop(
            temp.path(),
            &AppId("sample".into()),
            "Sample",
            category,
            &temp.path().join("app.AppImage"),
            None,
        )
        .unwrap();
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains(&format!("\nCategories={group}\n")), "{text}");
    }
}

#[test]
fn the_checksum_file_is_read_before_the_download() {
    let body = b"release";
    let digest = digest_of(body);
    let name = "sample-1.AppImage";
    for (sums, good) in [
        (format!("{digest}  {name}\n"), true),
        (format!("{digest}\n"), true),
        (
            format!("{}  other\n{digest} *./dist/{name}\n", "a".repeat(64)),
            true,
        ),
        (format!("{digest}  other.AppImage\n"), false),
        ("no sums here\n".to_owned(), false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let text = sums.clone();
        let server = thread::spawn(move || {
            let mut asked = Vec::new();
            for _ in 0..if good { 2 } else { 1 } {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 2048];
                let n = stream.read(&mut request).unwrap();
                let head = String::from_utf8_lossy(&request[..n]).into_owned();
                let sums = head.contains(".sha256 ");
                let body = if sums { text.as_bytes() } else { body };
                stream
                    .write_all(&http_response("200 OK", "Content-Type: text/plain", body))
                    .unwrap();
                asked.push(sums);
            }
            asked
        });
        let h = harness(Some(origin));
        {
            let mut catalog = h.shared.catalog.lock().unwrap();
            let asset = catalog.apps[0].assets[0].as_mut().unwrap();
            asset.size = body.len() as u64;
            asset.sha256 = None;
            asset.checksum_url = Some(format!("{}.sha256", asset.url));
            asset.checksum_algorithm = Some("sha256".into());
        }
        let result = install(
            &h.shared,
            &AppId("sample".into()),
            &AtomicBool::new(false),
            false,
            &network::download_agent(),
        );
        let asked = server.join().unwrap();
        assert!(asked[0], "the app was downloaded first");
        if good {
            assert_eq!(result.unwrap().sha256, digest, "{sums}");
        } else {
            let error = result.unwrap_err();
            assert!(error.contains("SHA-256"), "{error}");
        }
    }
}

#[test]
fn an_app_that_updated_itself_to_the_catalog_release_needs_no_download() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    fs::write(&path, b"the same release").unwrap();
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", b"the same release");

    let record = update_sample(&h, &id).unwrap();
    assert_eq!(record.version, "v1");
    assert_eq!(record.sha256, digest_of(b"the same release"));
    assert_eq!(h.shared.store.read().unwrap()["sample"].version, "v1");
    assert_eq!(fs::read(&path).unwrap(), b"the same release");
}

#[test]
fn a_release_newer_than_the_file_the_app_put_there_is_installed() {
    let body = b"newest release";
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream",
        body,
    ));
    let h = harness(Some(origin));
    let (id, path) = seed_previous(&h);
    fs::write(&path, b"release the app downloaded itself").unwrap();
    let written = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(written)
        .unwrap();
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", body);

    update_sample(&h, &id).unwrap();
    server.join().unwrap();
    assert_eq!(fs::read(&path).unwrap(), body);
}

#[test]
fn an_interrupted_removal_is_undone_with_its_menu_entry_even_when_the_app_changed_its_file() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    let tombstone = path.with_file_name(".remove.part");
    fs::write(&path, b"release the app downloaded itself").unwrap();
    fs::rename(&path, &tombstone).unwrap();

    assert!(h.shared.store.recover().unwrap().is_empty());
    assert!(!tombstone.exists());
    assert_eq!(
        fs::read(&path).unwrap(),
        b"release the app downloaded itself"
    );
    let entry = fs::read_to_string(platform::desktop_path(&h.shared.data_home, &id)).unwrap();
    assert!(entry.contains(path.to_str().unwrap()), "{entry}");
}

#[test]
fn a_first_install_that_cannot_be_recorded_leaves_no_menu_entry() {
    let body = b"new release";
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream",
        body,
    ));
    let h = harness(Some(origin));
    let id = AppId("sample".into());
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", body);
    h.shared.catalog.lock().unwrap().apps[0].icon = None;
    // Everything but the record can be written.
    drop(h.shared.store.acquire_app_lock(&id).unwrap());
    drop(h.shared.store.acquire_lock_wait().unwrap());
    h.shared.store.ensure_app_dir(&id).unwrap();
    crate::store::set_mode(&h.shared.store.base, 0o500).unwrap();

    let result = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        false,
        &network::download_agent(),
    );
    crate::store::set_mode(&h.shared.store.base, 0o700).unwrap();
    server.join().unwrap();
    assert!(result.is_err());
    assert!(h.shared.store.read().unwrap().is_empty());
    assert!(!platform::desktop_path(&h.shared.data_home, &id).exists());
}

#[test]
fn a_linked_applications_folder_gets_the_menu_entry() {
    let temp = tempfile::tempdir().unwrap();
    let data_home = temp.path().join("Föl der/share");
    let dotfiles = temp.path().join("dotfiles/applications");
    fs::create_dir_all(&data_home).unwrap();
    fs::create_dir_all(&dotfiles).unwrap();
    symlink(&dotfiles, data_home.join("applications")).unwrap();
    let id = AppId("sample".into());
    platform::write_desktop(
        &data_home,
        &id,
        "Sample",
        None,
        &data_home.join("app.AppImage"),
        None,
    )
    .unwrap();
    assert!(dotfiles.join("oxideshelf-sample.desktop").is_file());
    platform::remove_desktop(&data_home, &id).unwrap();
    assert!(!dotfiles.join("oxideshelf-sample.desktop").exists());
}

#[test]
fn a_change_by_another_launcher_is_shown_instead_of_the_old_list() {
    let h = harness(None);
    let (id, _) = seed_previous(&h);
    // Another launcher removed the app; this one still lists it.
    h.shared.store.write(&BTreeMap::new()).unwrap();
    remove(&h.shared, id.clone());
    let events: Vec<_> = h.events.try_iter().collect();
    assert!(
        !events.iter().any(|e| matches!(e, Event::Failed { .. })),
        "{events:?}"
    );
    assert!(matches!(
        resting_state(&h.shared, &id),
        AppState::NotInstalled
    ));

    // Another launcher installed it; this one still offers Install.
    let (id, _) = seed_previous(&h);
    h.shared.records.lock().unwrap().clear();
    run_install(
        &h.shared,
        &id,
        Arc::new(AtomicBool::new(false)),
        false,
        network::download_agent(),
    );
    assert!(!matches!(
        resting_state(&h.shared, &id),
        AppState::NotInstalled
    ));
}

#[test]
fn a_menu_entry_is_valid_for_a_folder_with_special_characters() {
    let temp = tempfile::tempdir().unwrap();
    let path = platform::write_desktop(
        temp.path(),
        &AppId("sample".into()),
        "Sample",
        None,
        Path::new("/home/Zoë $x/app.AppImage"),
        None,
    )
    .unwrap();
    let text = fs::read_to_string(path).unwrap();
    // `\$` alone is no valid escape in a desktop file, and GLib then refuses the whole entry.
    assert!(text.contains(r#""/home/Zoë \\$x/app.AppImage""#), "{text}");
}

/// The files of an app after an interruption: the record, and what is in its folder.
fn recovered(record_of: &[u8], files: &[(&str, &[u8])]) -> (Harness, AppId, PathBuf) {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    let mut records = h.shared.store.read().unwrap();
    records.get_mut("sample").unwrap().sha256 = digest_of(record_of);
    h.shared.store.write(&records).unwrap();
    fs::remove_file(&path).unwrap();
    for (name, body) in files {
        fs::write(path.with_file_name(name), body).unwrap();
    }
    assert_eq!(h.shared.store.recover().unwrap(), []);
    (h, id, path)
}
fn files_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn recovery_never_puts_an_older_file_over_one_that_the_app_installed_itself() {
    let updated = b"the app updated itself";
    let cases: [(&[u8], &str); 4] = [
        // Before and after the update was recorded, and with a file that fits neither.
        (b"old", ".previous.part"),
        (b"new", ".previous.part"),
        (b"something else", ".previous.part"),
        (b"old", ".remove.part"),
    ];
    for (record, aside) in cases {
        let (_h, _, path) = recovered(record, &[("app.AppImage", updated), (aside, b"old")]);
        assert_eq!(fs::read(&path).unwrap(), updated, "{aside}");
        assert_eq!(files_in(path.parent().unwrap()), ["app.AppImage"]);
    }
    // The checked download was still waiting when the app updated itself.
    let (_h, _, path) = recovered(
        b"new",
        &[
            ("app.AppImage", updated),
            (".previous.part", b"old"),
            (".download.part", b"new"),
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), updated);
    assert_eq!(files_in(path.parent().unwrap()), ["app.AppImage"]);
}

#[test]
fn a_recorded_install_or_update_is_finished_after_an_interruption() {
    let update: &[(&str, &[u8])] = &[
        ("app.AppImage", b"old"),
        (".previous.part", b"old"),
        (".download.part", b"new"),
    ];
    for files in [update, &[(".download.part", b"new")]] {
        let (_h, _, path) = recovered(b"new", files);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(files_in(path.parent().unwrap()), ["app.AppImage"]);
    }
    // Not recorded yet, or not the recorded file: the old version stays.
    for record in [b"old".as_slice(), b"other"] {
        let (_h, _, path) = recovered(record, update);
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(files_in(path.parent().unwrap()), ["app.AppImage"]);
    }
}

#[test]
fn the_record_is_written_before_the_new_file_is_in_place() {
    let body = b"new release";
    let (origin, server) = serve(http_response(
        "200 OK",
        "Content-Type: application/octet-stream",
        body,
    ));
    let h = harness(Some(origin));
    let id = AppId("sample".into());
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", body);
    h.shared.catalog.lock().unwrap().apps[0].icon = None;
    // The record cannot be written, so this shows what is there just before it.
    drop(h.shared.store.acquire_app_lock(&id).unwrap());
    drop(h.shared.store.acquire_lock_wait().unwrap());
    let folder = h.shared.store.ensure_app_dir(&id).unwrap();
    let seen = Arc::new(Mutex::new(false));
    let stop = AtomicBool::new(false);
    crate::store::set_mode(&h.shared.store.base, 0o500).unwrap();
    let result = thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Acquire) {
                if folder.join("app.AppImage").exists() {
                    *seen.lock().unwrap() = true;
                }
            }
        });
        let result = install(
            &h.shared,
            &id,
            &AtomicBool::new(false),
            false,
            &network::download_agent(),
        );
        stop.store(true, Ordering::Release);
        result
    });
    crate::store::set_mode(&h.shared.store.base, 0o700).unwrap();
    server.join().unwrap();
    assert!(result.is_err());
    assert!(!*seen.lock().unwrap());
}

#[test]
fn an_install_that_ended_before_its_record_leaves_nothing_behind() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    platform::write_desktop(&h.shared.data_home, &id, "Sample", None, &path, None).unwrap();
    fs::rename(&path, path.with_file_name(".download.part")).unwrap();
    fs::write(path.with_file_name("icon.png"), b"icon").unwrap();
    h.shared.store.write(&BTreeMap::new()).unwrap();
    assert_eq!(h.shared.store.recover().unwrap(), []);
    assert!(!path.parent().unwrap().exists());
    assert!(!platform::desktop_path(&h.shared.data_home, &id).exists());
}

#[test]
fn an_install_does_not_replace_a_newer_file_that_has_no_record() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    h.shared.store.write(&BTreeMap::new()).unwrap();
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", b"older catalog release");
    let error = install(
        &h.shared,
        &id,
        &AtomicBool::new(false),
        false,
        &network::download_agent(),
    )
    .unwrap_err();
    assert!(error.contains(path.to_str().unwrap()), "{error}");
    assert_eq!(fs::read(&path).unwrap(), b"old app image");
}

#[test]
fn a_changed_file_without_a_real_date_is_not_called_older() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    fs::write(&path, b"release the app downloaded itself").unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1))
        .unwrap();
    offer_release(&h, "v1", "2026-12-17T00:00:00Z", b"older catalog release");
    let error = update_sample(&h, &id).unwrap_err();
    assert!(error.contains("changed"), "{error}");
}

#[test]
fn removing_an_app_deletes_its_files_even_when_the_record_was_deleted() {
    let h = harness(None);
    let (id, path) = seed_previous(&h);
    platform::write_desktop(&h.shared.data_home, &id, "Sample", None, &path, None).unwrap();
    fs::remove_file(h.shared.store.manifest_path()).unwrap();
    remove(&h.shared, id.clone());
    assert!(!path.parent().unwrap().exists());
    assert!(!platform::desktop_path(&h.shared.data_home, &id).exists());
    let events: Vec<_> = h.events.try_iter().collect();
    assert!(
        !events.iter().any(|e| matches!(e, Event::Failed { .. })),
        "{events:?}"
    );
}

/// The sample app with one install choice, as the catalog on the web names it.
fn app_listed_as(choice: serde_json::Value) -> CatalogApp {
    let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
    value["apps"][0]["catalog"]["install"] = serde_json::json!([choice]);
    value["apps"][0]["live"]["installs"] = serde_json::json!([null]);
    Catalog::parse(&serde_json::to_vec(&value).unwrap())
        .unwrap()
        .apps
        .remove(0)
}

#[test]
fn an_app_from_a_deb_file_is_found_and_opened() {
    let h = harness(None);
    let locations = &h.shared.locations;
    let app = app_listed_as(serde_json::json!(
        {"kind": "deb", "arch": "x86_64", "asset": "^sample\\.deb$", "package": null, "installed_as": "sample-desktop"}
    ));
    assert_eq!(platform::find_external(&app, locations), None);

    fs::create_dir_all(&locations.dpkg_info).unwrap();
    let menu = locations
        .system_applications
        .join("org.example.Sample.desktop");
    fs::create_dir_all(menu.parent().unwrap()).unwrap();
    fs::write(&menu, "[Desktop Entry]\nName=Sample\n").unwrap();
    let list =
        "/.\n/usr\n/usr/bin\n/usr/bin/sample\n/usr/share/applications/org.example.Sample.desktop\n";
    let other = locations.dpkg_info.join("sample-desktop-data.list");
    fs::write(other, list).unwrap();
    assert_eq!(platform::find_external(&app, locations), None);

    // dpkg adds the architecture to the name of some packages.
    for name in ["sample-desktop.list", "sample-desktop:amd64.list"] {
        let path = locations.dpkg_info.join(name);
        fs::write(&path, list).unwrap();
        assert_eq!(platform::find_external(&app, locations), Some(None));
        assert_eq!(
            platform::external_desktop_path(&app, locations),
            Some(menu.clone())
        );
        // Removed, but its settings are still there.
        fs::write(&path, "/.\n/etc\n/etc/sample.conf\n").unwrap();
        assert_eq!(platform::find_external(&app, locations), None);
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn an_app_from_an_arch_package_file_is_found() {
    let h = harness(None);
    let app = app_listed_as(serde_json::json!(
        {"kind": "arch-package", "arch": "x86_64", "asset": "^sample\\.pkg\\.tar\\.zst$", "package": null, "installed_as": "org.example.sample"}
    ));
    assert_eq!(platform::find_external(&app, &h.shared.locations), None);
    let db = &h.shared.locations.pacman_db;
    fs::create_dir_all(db.join("org.example.sample-1.2-1")).unwrap();
    assert_eq!(
        platform::find_external(&app, &h.shared.locations),
        Some(Some("1.2-1".into()))
    );
}

#[test]
fn an_app_from_a_flatpak_file_is_found_and_opened() {
    let h = harness(None);
    let app = app_listed_as(serde_json::json!(
        {"kind": "flatpak-bundle", "arch": "x86_64", "asset": "^sample\\.flatpak$", "package": null, "installed_as": "org.example.Sample"}
    ));
    assert_eq!(platform::find_external(&app, &h.shared.locations), None);
    let root = &h.shared.locations.flatpak_roots[0];
    fs::create_dir_all(root.join("app/org.example.Sample/current/active")).unwrap();
    let menu = root.join("exports/share/applications/org.example.Sample.desktop");
    fs::create_dir_all(menu.parent().unwrap()).unwrap();
    fs::write(&menu, "[Desktop Entry]\nName=Sample\n").unwrap();
    assert_eq!(
        platform::find_external(&app, &h.shared.locations),
        Some(None)
    );
    assert_eq!(
        platform::external_desktop_path(&app, &h.shared.locations),
        Some(menu)
    );
}

#[test]
fn the_launcher_names_itself_without_an_old_version() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 2048];
        let n = stream.read(&mut request).unwrap();
        stream
            .write_all(&http_response("200 OK", "Content-Type: text/plain", b""))
            .unwrap();
        String::from_utf8_lossy(&request[..n]).to_lowercase()
    });
    let _ = network::agent().get(&origin).call();
    let request = server.join().unwrap();
    assert!(request.contains("user-agent: oxideshelf\r\n"), "{request}");
}
