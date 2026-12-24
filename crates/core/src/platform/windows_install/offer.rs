//! What the launcher offers for an app on Windows, from the release files in the catalog.
use super::names::{classify, Package, PackageKind};
use crate::{
    catalog::{has_sha256, validate_asset, CatalogApp, ReleaseAsset},
    ManualChoice, Offer,
};
use oxideshelf_catalog::{Arch, OtherArch, System};

type Found<'a> = (OtherArch, &'a str, &'a ReleaseAsset);

/// How well a file fits this processor: 0 is made for it, 1 is made for every processor, and 2 is
/// an x64 file on an ARM64 computer, which Windows 11 runs with its built-in emulation. `None`
/// when it does not run.
fn fit(arch: OtherArch, host_arch: Arch) -> Option<u8> {
    match (arch, host_arch) {
        (OtherArch::Aarch64, Arch::Aarch64) | (OtherArch::X86_64, Arch::X86_64) => Some(0),
        (OtherArch::Universal, _) => Some(1),
        (OtherArch::X86_64, Arch::Aarch64) => Some(2),
        _ => None,
    }
}

/// The Windows files of the app that run on this processor, the best fit first. A file whose name
/// or address does not match the catalog is left out.
fn matching(source: &CatalogApp, host_arch: Arch) -> Vec<Found<'_>> {
    let mut found: Vec<Found<'_>> = source
        .app
        .other_systems
        .iter()
        .zip(&source.other_assets)
        .filter(|(choice, _)| choice.system == System::Windows)
        .filter(|(choice, _)| fit(choice.arch, host_arch).is_some())
        .filter_map(|(choice, asset)| {
            let asset = asset.as_ref()?;
            validate_asset(source, Some(&choice.asset), asset).ok()?;
            Some((choice.arch, choice.asset.as_str(), asset))
        })
        .collect();
    found.sort_by_key(|(arch, _, _)| fit(*arch, host_arch));
    found
}

/// The file that the launcher installs itself: a portable `.zip` or a single `.exe` for this
/// processor, with a SHA-256 to check it against. Also gives the file name rule of the catalog.
pub(crate) fn managed_release(
    source: &CatalogApp,
    host_arch: Arch,
) -> Option<(&ReleaseAsset, &str, PackageKind)> {
    matching(source, host_arch)
        .into_iter()
        .find_map(|(_, pattern, asset)| match classify(&asset.name) {
            Package::Portable(kind) if has_sha256(source, asset) => Some((asset, pattern, kind)),
            _ => None,
        })
}

fn processor(arch: OtherArch) -> &'static str {
    match arch {
        OtherArch::Universal => "any processor",
        OtherArch::Aarch64 => "ARM64",
        OtherArch::X86_64 => "x64",
    }
}

fn link_label(source: &CatalogApp, (arch, _, asset): Found<'_>) -> String {
    let processor = processor(arch);
    match classify(&asset.name) {
        Package::Portable(kind) => {
            let ending = if kind == PackageKind::Zip {
                ".zip"
            } else {
                ".exe"
            };
            if has_sha256(source, asset) {
                format!("Portable download ({ending}, {processor})")
            } else {
                format!(
                    "Portable download ({ending}, {processor}). It has no published SHA-256, so the launcher does not install it."
                )
            }
        }
        Package::Other(ending) => match ending.as_str() {
            ".msi" | ".msix" | ".msixbundle" | ".appx" | ".appxbundle" | ".exe" | ".zip" => {
                format!("Installer ({ending}, {processor}). The launcher does not run installers.")
            }
            _ => format!("Download ({ending}, {processor}). The launcher cannot unpack it."),
        },
    }
}

/// `Managed` for a portable build; otherwise links to the Windows files, so that the person can
/// install them. `None` when the catalog lists no Windows file for this processor.
pub(crate) fn offer(source: &CatalogApp, host_arch: Arch) -> Option<Offer> {
    if let (Some((asset, _, _)), Some(version)) =
        (managed_release(source, host_arch), source.version.as_ref())
    {
        return Some(Offer::Managed {
            version: version.clone(),
            size: asset.size,
        });
    }
    let choices: Vec<ManualChoice> = matching(source, host_arch)
        .into_iter()
        .map(|found| ManualChoice {
            label: link_label(source, found),
            command: None,
            url: found.2.url.clone(),
        })
        .collect();
    (!choices.is_empty()).then_some(Offer::Manual { choices })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{fixture_json, Catalog};
    use serde_json::{json, Value};

    const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn fact(name: &str, size: u64, sha: bool) -> Value {
        json!({
            "name": name,
            "url": format!("https://github.com/example/sample/releases/download/v1/{name}"),
            "size": size,
            "sha256": sha.then_some(SHA),
        })
    }
    /// A catalog entry with these Windows files: `(system, arch, regex, live fact)`.
    fn source(files: &[(&str, &str, &str, Value)], version: bool) -> CatalogApp {
        let mut value: Value = serde_json::from_slice(&fixture_json()).unwrap();
        value["apps"][0]["catalog"]["other_systems"] = files
            .iter()
            .map(|(system, arch, regex, _)| json!({"system": system, "arch": arch, "asset": regex}))
            .collect();
        value["apps"][0]["live"]["other_systems"] =
            files.iter().map(|(_, _, _, fact)| fact.clone()).collect();
        if !version {
            value["apps"][0]["live"]["version"] = Value::Null;
        }
        Catalog::parse(&serde_json::to_vec(&value).unwrap())
            .unwrap()
            .apps
            .remove(0)
    }
    fn managed_name(source: &CatalogApp, arch: Arch) -> Option<String> {
        managed_release(source, arch).map(|(asset, _, _)| asset.name.clone())
    }

    #[test]
    fn a_portable_zip_for_this_processor_is_installed_by_the_launcher() {
        let app = source(
            &[(
                "windows",
                "x86_64",
                r"^sample-[0-9]+-x64\.zip$",
                fact("sample-1-x64.zip", 900, true),
            )],
            true,
        );
        match offer(&app, Arch::X86_64) {
            Some(Offer::Managed { version, size }) => {
                assert_eq!(version, "v1");
                assert_eq!(size, 900);
            }
            other => panic!("{other:?}"),
        }
        let (_, pattern, kind) = managed_release(&app, Arch::X86_64).unwrap();
        assert_eq!(pattern, r"^sample-[0-9]+-x64\.zip$");
        assert_eq!(kind, PackageKind::Zip);
    }

    #[test]
    fn the_file_for_the_processor_is_chosen() {
        let app = source(
            &[
                (
                    "windows",
                    "universal",
                    r"^sample-[0-9]+-any\.zip$",
                    fact("sample-1-any.zip", 5, true),
                ),
                (
                    "windows",
                    "aarch64",
                    r"^sample-[0-9]+-arm64\.exe$",
                    fact("sample-1-arm64.exe", 6, true),
                ),
                (
                    "windows",
                    "x86_64",
                    r"^sample-[0-9]+-x64\.exe$",
                    fact("sample-1-x64.exe", 7, true),
                ),
            ],
            true,
        );
        assert_eq!(
            managed_name(&app, Arch::X86_64).unwrap(),
            "sample-1-x64.exe"
        );
        assert_eq!(
            managed_name(&app, Arch::Aarch64).unwrap(),
            "sample-1-arm64.exe"
        );
        let only_x64 = source(
            &[(
                "windows",
                "x86_64",
                r"^sample-[0-9]+-x64\.exe$",
                fact("sample-1-x64.exe", 7, true),
            )],
            true,
        );
        // Windows on ARM runs x64 programs, so this is better than no app.
        assert_eq!(
            managed_name(&only_x64, Arch::Aarch64).unwrap(),
            "sample-1-x64.exe"
        );
        let only_arm = source(
            &[(
                "windows",
                "aarch64",
                r"^sample-[0-9]+-arm64\.exe$",
                fact("sample-1-arm64.exe", 6, true),
            )],
            true,
        );
        assert!(managed_name(&only_arm, Arch::X86_64).is_none());
        assert!(offer(&only_arm, Arch::X86_64).is_none());
        let universal = source(
            &[(
                "windows",
                "universal",
                r"^sample-[0-9]+-any\.zip$",
                fact("sample-1-any.zip", 5, true),
            )],
            true,
        );
        assert!(managed_name(&universal, Arch::Aarch64).is_some());
    }

    #[test]
    fn an_app_with_only_an_installer_links_to_it() {
        let app = source(
            &[
                (
                    "windows",
                    "x86_64",
                    r"^sample-[0-9]+-x64\.msi$",
                    fact("sample-1-x64.msi", 40, true),
                ),
                (
                    "windows",
                    "universal",
                    r"^sample-[0-9]+-setup\.exe$",
                    fact("sample-1-setup.exe", 41, true),
                ),
            ],
            true,
        );
        assert!(managed_release(&app, Arch::X86_64).is_none());
        let Some(Offer::Manual { choices }) = offer(&app, Arch::X86_64) else {
            panic!("expected links");
        };
        assert_eq!(choices.len(), 2);
        assert_eq!(
            choices[0].url,
            "https://github.com/example/sample/releases/download/v1/sample-1-x64.msi"
        );
        assert!(choices[0].label.starts_with("Installer (.msi, x64)"));
        assert!(choices[0].label.contains("does not run installers"));
        assert!(choices[1]
            .label
            .starts_with("Installer (.exe, any processor)"));
        assert!(choices.iter().all(|choice| choice.command.is_none()));
    }

    #[test]
    fn a_portable_build_wins_over_an_installer() {
        let app = source(
            &[
                (
                    "windows",
                    "x86_64",
                    r"^sample-[0-9]+-setup\.exe$",
                    fact("sample-1-setup.exe", 41, true),
                ),
                (
                    "windows",
                    "universal",
                    r"^sample-[0-9]+-portable\.zip$",
                    fact("sample-1-portable.zip", 42, true),
                ),
            ],
            true,
        );
        assert_eq!(
            managed_name(&app, Arch::X86_64).unwrap(),
            "sample-1-portable.zip"
        );
        assert!(matches!(
            offer(&app, Arch::X86_64),
            Some(Offer::Managed { size: 42, .. })
        ));
    }

    #[test]
    fn a_portable_build_without_a_checksum_is_only_linked() {
        let app = source(
            &[(
                "windows",
                "x86_64",
                r"^sample-[0-9]+\.zip$",
                fact("sample-1.zip", 9, false),
            )],
            true,
        );
        assert!(managed_release(&app, Arch::X86_64).is_none());
        let Some(Offer::Manual { choices }) = offer(&app, Arch::X86_64) else {
            panic!("expected links");
        };
        assert!(choices[0].label.contains("no published SHA-256"));
    }

    #[test]
    fn other_systems_and_broken_facts_are_ignored() {
        let app = source(
            &[
                (
                    "macos",
                    "universal",
                    r"^sample-[0-9]+\.zip$",
                    fact("sample-1.zip", 9, true),
                ),
                (
                    "windows",
                    "x86_64",
                    r"^sample-[0-9]+-x64\.zip$",
                    Value::Null,
                ),
                (
                    "windows",
                    "universal",
                    r"^sample-[0-9]+-other\.zip$",
                    fact("sample-1-wrong-name.zip", 9, true),
                ),
            ],
            true,
        );
        assert!(managed_release(&app, Arch::X86_64).is_none());
        assert!(offer(&app, Arch::X86_64).is_none());
    }

    #[test]
    fn a_release_without_a_tag_is_only_linked() {
        let app = source(
            &[(
                "windows",
                "x86_64",
                r"^sample-[0-9]+\.zip$",
                fact("sample-1.zip", 9, true),
            )],
            false,
        );
        assert!(matches!(
            offer(&app, Arch::X86_64),
            Some(Offer::Manual { .. })
        ));
    }
}
