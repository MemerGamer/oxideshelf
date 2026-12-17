use oxideshelf_catalog::{Account, Arch, Category, InstallKind, Signature, Status};
use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let catalog_dir = manifest_dir.join("../../catalog");
    println!("cargo:rerun-if-changed={}", catalog_dir.display());

    if let Ok(entries) = fs::read_dir(&catalog_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml") {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }

    let apps = load_apps(&catalog_dir);
    let mut out =
        String::from("pub fn builtin_apps() -> Vec<oxideshelf_catalog::App> {\n    vec![\n");
    for app in &apps {
        let _ = writeln!(out, "        oxideshelf_catalog::App {{");
        let _ = writeln!(out, "            id: {:?}.into(),", app.id);
        let _ = writeln!(out, "            name: {:?}.into(),", app.name);
        let _ = write!(out, "            replaces: vec![");
        for r in &app.replaces {
            let _ = write!(out, "{r:?}.into(), ");
        }
        let _ = writeln!(out, "],");
        let _ = writeln!(
            out,
            "            category: oxideshelf_catalog::Category::{},",
            category_variant(app.category)
        );
        let _ = writeln!(out, "            summary: {:?}.into(),", app.summary);
        let _ = writeln!(out, "            repo: {:?}.into(),", app.repo);
        match &app.homepage {
            Some(h) => {
                let _ = writeln!(out, "            homepage: Some({h:?}.into()),");
            }
            None => {
                let _ = writeln!(out, "            homepage: None,");
            }
        }
        let _ = writeln!(out, "            license: {:?}.into(),", app.license);
        let _ = writeln!(
            out,
            "            status: oxideshelf_catalog::Status::{},",
            status_variant(app.status)
        );
        let _ = writeln!(
            out,
            "            status_reason: {:?}.into(),",
            app.status_reason
        );
        let _ = writeln!(
            out,
            "            account: oxideshelf_catalog::Account::{},",
            account_variant(app.account)
        );
        let _ = write!(out, "            caveats: vec![");
        for c in &app.caveats {
            let _ = write!(out, "{c:?}.into(), ");
        }
        let _ = writeln!(out, "],");
        let _ = writeln!(
            out,
            "            checked: chrono::NaiveDate::from_ymd_opt({}, {}, {}).expect(\"valid date\"),",
            app.checked.format("%Y"),
            app.checked.format("%-m"),
            app.checked.format("%-d"),
        );
        let _ = writeln!(out, "            verify: oxideshelf_catalog::Verify {{");
        match &app.verify.checksums {
            Some(cs) => {
                let _ = writeln!(out, "                checksums: Some({cs:?}.into()),");
            }
            None => {
                let _ = writeln!(out, "                checksums: None,");
            }
        }
        let _ = writeln!(
            out,
            "                signature: oxideshelf_catalog::Signature::{},",
            signature_variant(app.verify.signature)
        );
        let _ = writeln!(
            out,
            "                signature_note: {:?}.into(),",
            app.verify.signature_note
        );
        let _ = writeln!(out, "            }},");
        let _ = writeln!(out, "            install: vec![");
        for ins in &app.install {
            let _ = writeln!(out, "                oxideshelf_catalog::Install {{");
            let _ = writeln!(
                out,
                "                    kind: oxideshelf_catalog::InstallKind::{},",
                install_kind_variant(ins.kind)
            );
            let _ = writeln!(
                out,
                "                    arch: oxideshelf_catalog::Arch::{},",
                arch_variant(ins.arch)
            );
            match &ins.asset {
                Some(a) => {
                    let _ = writeln!(out, "                    asset: Some({a:?}.into()),");
                }
                None => {
                    let _ = writeln!(out, "                    asset: None,");
                }
            }
            match &ins.package {
                Some(p) => {
                    let _ = writeln!(out, "                    package: Some({p:?}.into()),");
                }
                None => {
                    let _ = writeln!(out, "                    package: None,");
                }
            }
            let _ = writeln!(out, "                }},");
        }
        let _ = writeln!(out, "            ],");
        match &app.media {
            Some(m) => {
                let _ = writeln!(out, "            media: Some(oxideshelf_catalog::Media {{");
                let _ = writeln!(out, "                commit: {:?}.into(),", m.commit);
                match &m.icon {
                    Some(ic) => {
                        let _ = writeln!(out, "                icon: Some({ic:?}.into()),");
                    }
                    None => {
                        let _ = writeln!(out, "                icon: None,");
                    }
                }
                let _ = writeln!(out, "                screenshots: vec![");
                for s in &m.screenshots {
                    let _ = writeln!(
                        out,
                        "                    oxideshelf_catalog::MediaScreenshot {{"
                    );
                    let _ = writeln!(out, "                        path: {:?}.into(),", s.path);
                    let _ = writeln!(out, "                        alt: {:?}.into(),", s.alt);
                    let _ = writeln!(out, "                    }},");
                }
                let _ = writeln!(out, "                ],");
                let _ = writeln!(out, "            }}),");
            }
            None => {
                let _ = writeln!(out, "            media: None,");
            }
        }
        let _ = writeln!(out, "        }},");
    }
    out.push_str("    ]\n}\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("builtin_catalog.rs"), out).expect("write builtin_catalog.rs");
}

fn load_apps(dir: &Path) -> Vec<oxideshelf_catalog::App> {
    if !dir.is_dir() {
        return Vec::new();
    }
    oxideshelf_catalog::read_dir(dir).expect("catalog entries must be valid")
}

fn category_variant(c: Category) -> &'static str {
    match c {
        Category::Office => "Office",
        Category::Mail => "Mail",
        Category::Notes => "Notes",
        Category::Chat => "Chat",
        Category::Files => "Files",
        Category::Remote => "Remote",
        Category::Gaming => "Gaming",
        Category::System => "System",
        Category::Dev => "Dev",
    }
}

fn status_variant(s: Status) -> &'static str {
    match s {
        Status::Usable => "Usable",
        Status::Early => "Early",
        Status::Experimental => "Experimental",
    }
}

fn account_variant(a: Account) -> &'static str {
    match a {
        Account::None => "None",
        Account::Optional => "Optional",
        Account::Required => "Required",
    }
}

fn signature_variant(s: Signature) -> &'static str {
    match s {
        Signature::None => "None",
        Signature::Gpg => "Gpg",
        Signature::Minisign => "Minisign",
        Signature::Cosign => "Cosign",
        Signature::Sigstore => "Sigstore",
        Signature::Other => "Other",
    }
}

fn install_kind_variant(k: InstallKind) -> &'static str {
    match k {
        InstallKind::Appimage => "Appimage",
        InstallKind::FlatpakBundle => "FlatpakBundle",
        InstallKind::Deb => "Deb",
        InstallKind::Rpm => "Rpm",
        InstallKind::ArchPackage => "ArchPackage",
        InstallKind::Tarball => "Tarball",
        InstallKind::Aur => "Aur",
        InstallKind::Flathub => "Flathub",
    }
}

fn arch_variant(a: Arch) -> &'static str {
    match a {
        Arch::X86_64 => "X86_64",
        Arch::Aarch64 => "Aarch64",
        Arch::Any => "Any",
    }
}
