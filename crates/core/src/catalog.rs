use crate::{AppId, AppState, Entry, ManualChoice, Offer, Snapshot};
use oxideshelf_catalog::{App, InstallKind};
use serde_json::Value;
use std::sync::Arc;

pub(crate) const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub checksum_url: Option<String>,
    pub checksum_algorithm: Option<String>,
}

#[derive(Clone)]
pub(crate) struct CatalogApp {
    pub app: App,
    pub version: Option<String>,
    pub released: Option<String>,
    pub stars: Option<u64>,
    pub problems: Vec<String>,
    pub assets: Vec<Option<ReleaseAsset>>,
    pub icon: Option<Picture>,
    pub screenshots: Vec<Picture>,
}

#[derive(Clone, Debug)]
pub(crate) struct Picture {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub alt: String,
}

#[derive(Clone)]
pub(crate) struct Catalog {
    pub generated_at: String,
    pub apps: Vec<CatalogApp>,
}

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_CATALOG_BYTES {
            return Err("The catalog is larger than 4 MB".into());
        }
        let root: Value =
            serde_json::from_slice(bytes).map_err(|_| "The catalog is not valid JSON")?;
        if root.get("schema_version").and_then(Value::as_u64) != Some(1) {
            return Err("The catalog uses an unsupported schema version".into());
        }
        let generated_at = root
            .get("generated_at")
            .and_then(Value::as_str)
            .ok_or("The catalog has no generation time")?
            .to_owned();
        if chrono::DateTime::parse_from_rfc3339(&generated_at).is_err() {
            return Err("The catalog generation time is invalid".into());
        }
        let rows = root
            .get("apps")
            .and_then(Value::as_array)
            .ok_or("The catalog has no app list")?;
        let mut apps = Vec::with_capacity(rows.len());
        for row in rows {
            let raw = row
                .get("catalog")
                .ok_or("A catalog entry is missing its record")?;
            let app: App = serde_json::from_value(raw.clone())
                .map_err(|_| "A catalog entry has invalid fields")?;
            oxideshelf_catalog::validate(&app, &app.id)?;
            for install in &app.install {
                if matches!(install.kind, InstallKind::Aur | InstallKind::Flathub) {
                    let package = install.package.as_deref().unwrap_or_default();
                    let valid = if install.kind == InstallKind::Aur {
                        !package.is_empty()
                            && package
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"@._+-".contains(&c))
                    } else {
                        !package.is_empty()
                            && package
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                    };
                    if !valid {
                        return Err("The catalog contains an invalid package id".into());
                    }
                }
            }
            let id = AppId(app.id.clone());
            if !id.is_valid() || apps.iter().any(|entry: &CatalogApp| entry.app.id == app.id) {
                return Err("The catalog contains an invalid or repeated app id".into());
            }
            let live = row
                .get("live")
                .ok_or("A catalog entry is missing release facts")?;
            let installs = live
                .get("installs")
                .and_then(Value::as_array)
                .ok_or("Release install facts are invalid")?;
            if installs.len() != app.install.len() {
                return Err("Release install facts do not match the install choices".into());
            }
            let mut assets = Vec::with_capacity(installs.len());
            for item in installs {
                if item.is_null() {
                    assets.push(None);
                    continue;
                }
                let size = item
                    .get("size")
                    .and_then(Value::as_u64)
                    .ok_or("A release file has an invalid size")?;
                if size == 0 {
                    return Err("A release file has an invalid size".into());
                }
                assets.push(Some(ReleaseAsset {
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .ok_or("A release file has no name")?
                        .to_owned(),
                    url: item
                        .get("url")
                        .and_then(Value::as_str)
                        .ok_or("A release file has no address")?
                        .to_owned(),
                    size,
                    sha256: item
                        .get("sha256")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    checksum_url: item
                        .get("checksum")
                        .and_then(|v| v.get("url"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    checksum_algorithm: item
                        .get("checksum")
                        .and_then(|v| v.get("algorithm"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }));
            }
            apps.push(CatalogApp {
                app,
                version: live
                    .get("version")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                released: live
                    .get("released")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                stars: live.get("stars").and_then(Value::as_u64),
                problems: live
                    .get("problems")
                    .and_then(Value::as_array)
                    .map(|p| {
                        p.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                assets,
                icon: None,
                screenshots: Vec::new(),
            });
            let media = live.get("media");
            let entry = apps.last_mut().expect("entry just inserted");
            if let Some(media) = media {
                if let Some(value) = media.get("icon") {
                    match parse_picture(value, false) {
                        Ok(picture) => entry.icon = Some(picture),
                        Err(()) => entry.problems.push("The catalog icon needs a check".into()),
                    }
                }
                if let Some(values) = media.get("screenshots").and_then(Value::as_array) {
                    for value in values.iter().take(100) {
                        match parse_picture(value, true) {
                            Ok(picture) => entry.screenshots.push(picture),
                            Err(()) => entry
                                .problems
                                .push("A catalog screenshot needs a check".into()),
                        }
                    }
                }
            }
        }
        Ok(Self { generated_at, apps })
    }

    pub fn snapshot(
        &self,
        installed: &std::collections::BTreeMap<String, crate::store::InstalledRecord>,
        found: &std::collections::BTreeMap<String, Option<String>>,
        icons: &std::collections::BTreeMap<String, Arc<[u8]>>,
    ) -> Snapshot {
        let entries = self
            .apps
            .iter()
            .map(|source| {
                let app = &source.app;
                let installed_record = installed.get(&app.id);
                let external_version = found.get(&app.id);
                let state = if let Some(record) = installed_record {
                    if let (Some(available), Some(released)) =
                        (source.version.as_ref(), source.released.as_ref())
                    {
                        let is_older = record
                            .released
                            .as_deref()
                            .zip(parse_date(released))
                            .is_some_and(|(old, new)| {
                                parse_date(old).is_some_and(|old_date| new < old_date)
                            });
                        if available != &record.version && !is_older {
                            AppState::UpdateAvailable {
                                installed: record.version.clone(),
                                available: available.clone(),
                            }
                        } else {
                            AppState::Installed {
                                version: Some(record.version.clone()),
                                found: false,
                            }
                        }
                    } else {
                        AppState::Installed {
                            version: Some(record.version.clone()),
                            found: false,
                        }
                    }
                } else if let Some(version) = external_version {
                    AppState::Installed {
                        version: version.clone(),
                        found: true,
                    }
                } else {
                    AppState::NotInstalled
                };
                let arch = if cfg!(target_arch = "x86_64") {
                    oxideshelf_catalog::Arch::X86_64
                } else if cfg!(target_arch = "aarch64") {
                    oxideshelf_catalog::Arch::Aarch64
                } else {
                    oxideshelf_catalog::Arch::Any
                };
                let appimage = app.install.iter().enumerate().find(|(_, install)| {
                    install.kind == InstallKind::Appimage
                        && (install.arch == arch || install.arch == oxideshelf_catalog::Arch::Any)
                });
                let offer = if let Some((index, _)) = appimage {
                    if let (Some(version), Some(Some(asset))) =
                        (source.version.as_ref(), source.assets.get(index))
                    {
                        Offer::Managed {
                            version: version.clone(),
                            size: asset.size,
                        }
                    } else {
                        Offer::Unavailable
                    }
                } else {
                    Offer::Manual {
                        choices: manual_choices(source),
                    }
                };
                Entry {
                    app: app.clone(),
                    icon: icons.get(&app.id).cloned(),
                    version: source.version.clone(),
                    released: source.released.clone(),
                    stars: source.stars,
                    problems: source.problems.clone(),
                    offer,
                    state,
                }
            })
            .collect();
        Snapshot {
            entries,
            generated_at: self.generated_at.clone(),
        }
    }
}

pub(crate) fn parse_picture(value: &Value, screenshot: bool) -> Result<Picture, ()> {
    let path = value
        .get("path")
        .and_then(Value::as_str)
        .ok_or(())?
        .to_owned();
    if !crate::network::safe_media_path(&path) {
        return Err(());
    }
    let sha256 = value
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or(())?
        .to_owned();
    if !valid_digest(&sha256) {
        return Err(());
    }
    let size = value.get("size").and_then(Value::as_u64).ok_or(())?;
    let width = value
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(())?;
    let height = value
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .ok_or(())?;
    if screenshot {
        if size == 0
            || size > 1024 * 1024
            || width == 0
            || height == 0
            || width > 2000
            || height > 2000
        {
            return Err(());
        }
        let alt = value
            .get("alt")
            .and_then(Value::as_str)
            .ok_or(())?
            .trim()
            .to_owned();
        if alt.is_empty() || alt.len() > 500 {
            return Err(());
        }
        Ok(Picture {
            path,
            sha256,
            size,
            width,
            height,
            alt,
        })
    } else {
        if size == 0 || size > 64 * 1024 || width != 96 || height != 96 {
            return Err(());
        }
        Ok(Picture {
            path,
            sha256,
            size,
            width,
            height,
            alt: String::new(),
        })
    }
}
fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn parse_date(value: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(value).ok()
}
fn manual_choices(source: &CatalogApp) -> Vec<ManualChoice> {
    source
        .app
        .install
        .iter()
        .map(|install| {
            let package = install.package.as_deref().unwrap_or("");
            let (label, command, url) = match install.kind {
                InstallKind::Aur => (
                    "AUR",
                    Some(format!("yay -S {package}")),
                    format!("https://aur.archlinux.org/packages/{package}"),
                ),
                InstallKind::Flathub => (
                    "Flathub",
                    Some(format!("flatpak install flathub {package}")),
                    format!("https://flathub.org/apps/{package}"),
                ),
                _ => (
                    install.kind.label(),
                    None,
                    format!("https://github.com/{}/releases", source.app.repo),
                ),
            };
            ManualChoice {
                label: label.to_owned(),
                command,
                url,
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn fixture_json() -> Vec<u8> {
    let app = include_str!("../../../fixtures/catalog/sample.toml");
    let app: App = toml::from_str(app).unwrap();
    serde_json::to_vec(&serde_json::json!({"schema_version":1,"generated_at":"2026-12-17T00:00:00Z","apps":[{"catalog":app,"live":{"version":"v1","released":"2026-12-17T00:00:00Z","stars":1,"installs":[{"name":"sample-1.AppImage","url":"https://github.com/example/sample/releases/download/v1/sample-1.AppImage","size":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","checksum":null}],"problems":[]}}]})).unwrap()
}
