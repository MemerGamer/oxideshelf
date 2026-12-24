use oxideshelf_catalog::{
    one_app_per_package, parse, validate, Account, Arch, Category, Install, InstallKind, Media,
    MediaScreenshot, OtherArch, OtherSystem, Signature, Status, System,
};
use std::path::Path;
fn sample() -> oxideshelf_catalog::App {
    parse(Path::new("../../fixtures/catalog/sample.toml")).unwrap()
}
#[test]
fn valid_fixture() {
    let a = sample();
    assert_eq!(a.id, "sample");
    assert_eq!(a.category, Category::Chat);
}
#[test]
fn rejects_unknown_fields() {
    let raw = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap()
        + "\nunknown = true\n";
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sample.toml");
    std::fs::write(&p, raw).unwrap();
    assert!(parse(&p).is_err());
}
#[test]
fn each_validation_has_good_and_bad_case() {
    let a = sample();
    assert!(validate(&a, "sample").is_ok());
    let mut b = a.clone();
    b.id = "BAD".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.replaces.clear();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.summary = "x".repeat(120);
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.license = "not-a-license".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.repo = "owner/name/extra".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.homepage = Some("http://example.org".into());
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.status_reason = " ".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install.clear();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install[0].asset = Some("unanchored".into());
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.install[0] = Install {
        kind: InstallKind::Aur,
        arch: Arch::Any,
        asset: Some("^x$".into()),
        package: Some("pkg".into()),
        installed_as: None,
    };
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.verify.signature = Signature::Gpg;
    b.verify.signature_note.clear();
    assert!(validate(&b, "sample").is_err());
    b.verify.signature_note = "key source".into();
    assert!(validate(&b, "sample").is_ok());
    let mut b = a.clone();
    b.verify.signature = Signature::None;
    b.verify.signature_note = "note".into();
    assert!(validate(&b, "sample").is_err());
    let mut b = a.clone();
    b.category = Category::Office;
    b.status = Status::Usable;
    b.account = Account::Required;
    assert!(validate(&b, "sample").is_ok());
}
#[test]
fn a_file_checked_in_the_future_is_refused_but_the_launcher_does_not_use_its_clock() {
    let raw = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap();
    let today = sample().checked;
    let tomorrow = chrono::Utc::now().date_naive() + chrono::Duration::days(1);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.toml");
    let changed = raw.replace(&today.to_string(), &tomorrow.to_string());
    assert_ne!(changed, raw);
    std::fs::write(&path, changed).unwrap();
    assert!(parse(&path).unwrap_err().contains("in the future"));

    let mut app = sample();
    app.checked = tomorrow;
    assert!(validate(&app, "sample").is_ok());
}
#[test]
fn rejects_bad_enum_values() {
    let source = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap();
    for (from, to) in [
        ("category = \"chat\"", "category = \"invalid\""),
        ("status = \"early\"", "status = \"invalid\""),
        ("account = \"optional\"", "account = \"invalid\""),
        ("signature = \"gpg\"", "signature = \"invalid\""),
        ("kind = \"appimage\"", "kind = \"invalid\""),
        ("arch = \"x86_64\"", "arch = \"invalid\""),
    ] {
        let raw = source.replace(from, to);
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sample.toml");
        std::fs::write(&p, raw).unwrap();
        assert!(parse(&p).is_err(), "accepted invalid value {to}");
    }
}
#[test]
fn validates_optional_media_table() {
    let mut a = sample();
    assert!(a.media.is_none());
    let good_media = Media {
        commit: "0123456789abcdef0123456789abcdef01234567".into(),
        icon: Some("assets/icon.svg".into()),
        screenshots: vec![MediaScreenshot {
            path: "docs/images/main.png".into(),
            alt: "Main window showing a sample document.".into(),
            frame: None,
        }],
    };
    a.media = Some(good_media.clone());
    assert!(validate(&a, "sample").is_ok());

    // Icon is optional
    let mut b = a.clone();
    b.media.as_mut().unwrap().icon = None;
    assert!(validate(&b, "sample").is_ok());

    // A GIF needs a frame, other pictures must not have one
    for (path, frame, ok) in [
        ("docs/demo.gif", Some(3), true),
        ("docs/demo.gif", None, false),
        ("docs/demo.gif", Some(2001), false),
        ("docs/demo.png", Some(0), false),
    ] {
        let mut b = a.clone();
        let shot = &mut b.media.as_mut().unwrap().screenshots[0];
        shot.path = path.into();
        shot.frame = frame;
        assert_eq!(validate(&b, "sample").is_ok(), ok, "{path} {frame:?}");
    }
    let mut b = a.clone();
    b.media.as_mut().unwrap().icon = Some("assets/icon.gif".into());
    assert!(validate(&b, "sample").is_err());

    // Bad commit (short or uppercase)
    for bad_commit in [
        "0123456789abcdef",
        "0123456789ABCDEF0123456789abcdef01234567",
        "0123456789abcdef0123456789abcdef0123456g",
    ] {
        let mut b = a.clone();
        b.media.as_mut().unwrap().commit = bad_commit.into();
        assert!(validate(&b, "sample").is_err(), "{bad_commit}");
    }

    // Bad paths
    for bad_path in [
        "/assets/icon.png",
        "../secret.png",
        "assets/../icon.png",
        "assets//icon.png",
        "assets\\icon.png",
        "assets/icon.exe",
        "assets/icon.png?raw=1",
        "assets/./icon.png",
    ] {
        let mut b = a.clone();
        b.media.as_mut().unwrap().icon = Some(bad_path.into());
        assert!(validate(&b, "sample").is_err(), "icon {bad_path}");
        let mut b = a.clone();
        b.media.as_mut().unwrap().screenshots[0].path = bad_path.into();
        assert!(validate(&b, "sample").is_err(), "shot {bad_path}");
    }

    // Screenshots cannot be svg, icon can
    let mut b = a.clone();
    b.media.as_mut().unwrap().screenshots[0].path = "docs/diagram.svg".into();
    assert!(validate(&b, "sample").is_err());

    // 0 or 5 screenshots rejected; 4 accepted
    let mut b = a.clone();
    b.media.as_mut().unwrap().screenshots.clear();
    assert!(validate(&b, "sample").is_err());

    let mut b = a.clone();
    let s = good_media.screenshots[0].clone();
    b.media.as_mut().unwrap().screenshots = vec![s.clone(), s.clone(), s.clone(), s.clone()];
    assert!(validate(&b, "sample").is_ok());
    b.media.as_mut().unwrap().screenshots.push(s);
    assert!(validate(&b, "sample").is_err());

    // Alt text bounds: 10..=140 chars
    for bad_alt in [
        "Too short",
        &"x".repeat(141),
        "  Leading spaces make this untrimmed  ",
    ] {
        let mut b = a.clone();
        b.media.as_mut().unwrap().screenshots[0].alt = bad_alt.into();
        assert!(validate(&b, "sample").is_err(), "alt {bad_alt}");
    }
    let mut b = a.clone();
    b.media.as_mut().unwrap().screenshots[0].alt = "x".repeat(10);
    assert!(validate(&b, "sample").is_ok());
    b.media.as_mut().unwrap().screenshots[0].alt = "x".repeat(140);
    assert!(validate(&b, "sample").is_ok());

    // Unknown fields inside [media] rejected
    let raw = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap()
        + "\n[media]\ncommit = \"0123456789abcdef0123456789abcdef01234567\"\nextra = 1\n[[media.screenshots]]\npath = \"a.png\"\nalt = \"A valid alt description.\"\n";
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sample.toml");
    std::fs::write(&p, raw).unwrap();
    assert!(parse(&p).is_err());
}

#[test]
fn validates_optional_other_systems_table() {
    let mut a = sample();
    assert!(a.other_systems.is_empty());

    a.other_systems = vec![
        OtherSystem {
            system: System::Macos,
            arch: OtherArch::Universal,
            asset: "^sample-[0-9.]+-macos-universal\\.dmg$".into(),
        },
        OtherSystem {
            system: System::Windows,
            arch: OtherArch::X86_64,
            asset: "^sample-[0-9.]+-windows-x64\\.msi$".into(),
        },
        OtherSystem {
            system: System::Windows,
            arch: OtherArch::Aarch64,
            asset: "^sample-[0-9.]+-windows-arm64\\.msi$".into(),
        },
    ];
    assert!(validate(&a, "sample").is_ok());

    // Duplicate system + arch rejected
    let mut b = a.clone();
    b.other_systems.push(OtherSystem {
        system: System::Macos,
        arch: OtherArch::Universal,
        asset: "^sample-[0-9.]+-macos\\.zip$".into(),
    });
    assert!(validate(&b, "sample").is_err());

    // Unanchored or invalid regex rejected
    for bad_asset in ["sample\\.dmg$", "^sample\\.dmg", "^[unclosed$"] {
        let mut b = a.clone();
        b.other_systems[0].asset = bad_asset.into();
        assert!(validate(&b, "sample").is_err(), "{bad_asset}");
    }

    // Install arch must still reject "universal"; other_systems rejects invalid system/arch and unknown fields
    let base = std::fs::read_to_string("../../fixtures/catalog/sample.toml").unwrap();
    let bad_install_universal = base.replace("arch = \"x86_64\"", "arch = \"universal\"");
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("sample.toml");
    std::fs::write(&p, bad_install_universal).unwrap();
    assert!(parse(&p).is_err());

    for bad_toml in [
        "\n[[other_systems]]\nsystem = \"linux\"\narch = \"x86_64\"\nasset = '^a$'\n",
        "\n[[other_systems]]\nsystem = \"macos\"\narch = \"any\"\nasset = '^a$'\n",
        "\n[[other_systems]]\nsystem = \"macos\"\narch = \"universal\"\nasset = '^a$'\nextra = 1\n",
    ] {
        let raw = format!("{base}{bad_toml}");
        std::fs::write(&p, raw).unwrap();
        assert!(parse(&p).is_err(), "accepted {bad_toml}");
    }
}

#[test]
fn installed_as_is_a_plain_name_and_only_for_package_files() {
    let with = |kind, name: &str| {
        let mut a = sample();
        a.install[0].kind = kind;
        a.install[0].installed_as = Some(name.into());
        validate(&a, "sample")
    };
    for kind in [
        InstallKind::Deb,
        InstallKind::ArchPackage,
        InstallKind::FlatpakBundle,
    ] {
        assert_eq!(with(kind, "org.example.Sample-app"), Ok(()));
        for bad in ["", "../sample", ".sample", "a/b", "a b", "a:amd64"] {
            assert!(with(kind, bad).is_err(), "{bad}");
        }
    }
    for kind in [
        InstallKind::Appimage,
        InstallKind::Rpm,
        InstallKind::Tarball,
    ] {
        assert!(with(kind, "sample").is_err());
    }
}
#[test]
fn two_apps_can_not_have_the_same_installed_package() {
    let app = |id: &str, kind, name: &str| {
        let mut a = sample();
        a.id = id.into();
        a.install[0].kind = kind;
        a.install[0].installed_as = Some(name.into());
        a.install.push(a.install[0].clone());
        a
    };
    let one = app("one", InstallKind::Deb, "sample");
    assert_eq!(one_app_per_package(std::slice::from_ref(&one)), Ok(()));
    let other_list = app("two", InstallKind::ArchPackage, "sample");
    assert_eq!(one_app_per_package(&[one.clone(), other_list]), Ok(()));
    let same = app("two", InstallKind::Deb, "sample");
    let error = one_app_per_package(&[one, same]).unwrap_err();
    assert!(error.contains("one") && error.contains("two"), "{error}");
}
#[test]
fn release_tag_is_an_anchored_pattern() {
    let mut a = sample();
    a.release_tag = Some("^native-v".into());
    assert_eq!(validate(&a, "sample"), Ok(()));
    for bad in ["native-v", "^(native"] {
        a.release_tag = Some(bad.into());
        assert!(validate(&a, "sample").is_err(), "{bad}");
    }
}
