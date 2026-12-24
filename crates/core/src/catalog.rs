use crate::{AppId, AppState, Entry, ManualChoice, Offer, Snapshot};
use oxideshelf_catalog::{App, InstallKind};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

pub(crate) const MAX_CATALOG_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const NEWER_FORMAT: &str = "The catalog has a newer format than this version of Oxideshelf can read; get the new version from its release page";
pub(crate) const UNREADABLE: &str =
    "The new catalog could not be read, so the saved one stays; try again later";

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
    /// Releases for macOS and Windows, one per `other_systems` entry of the app.
    pub other_assets: Vec<Option<ReleaseAsset>>,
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
    pub launcher: Option<crate::LauncherRelease>,
    pub apps: Vec<CatalogApp>,
}

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_CATALOG_BYTES {
            return Err("The catalog is larger than 4 MB".into());
        }
        let root: Value =
            serde_json::from_slice(bytes).map_err(|_| "The catalog is not valid JSON")?;
        match root.get("schema_version").and_then(Value::as_u64) {
            Some(1) => {}
            Some(version) if version > 1 => return Err(NEWER_FORMAT.into()),
            _ => return Err("The catalog uses an unsupported schema version".into()),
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
        let candidates = rows
            .iter()
            .filter_map(|row| parse_app(row).ok())
            .collect::<Vec<_>>();
        let mut id_counts = BTreeMap::<String, usize>::new();
        for candidate in &candidates {
            *id_counts.entry(candidate.app.id.clone()).or_default() += 1;
        }
        let apps = candidates
            .into_iter()
            .filter(|candidate| id_counts.get(&candidate.app.id) == Some(&1))
            .collect::<Vec<_>>();
        if apps.is_empty() {
            return Err("The catalog has no valid app entries".into());
        }
        Ok(Self {
            generated_at,
            launcher: crate::launcher::from_catalog(&root),
            apps,
        })
    }

    pub fn snapshot(
        &self,
        installed: &std::collections::BTreeMap<String, crate::store::InstalledRecord>,
        found: &std::collections::BTreeMap<String, Option<String>>,
        icons: &std::collections::BTreeMap<String, Arc<[u8]>>,
    ) -> Snapshot {
        self.snapshot_for_arch(installed, found, icons, crate::platform::host_arch())
    }

    pub fn snapshot_for_arch(
        &self,
        installed: &std::collections::BTreeMap<String, crate::store::InstalledRecord>,
        found: &std::collections::BTreeMap<String, Option<String>>,
        icons: &std::collections::BTreeMap<String, Arc<[u8]>>,
        host_arch: oxideshelf_catalog::Arch,
    ) -> Snapshot {
        let mut seen = HashSet::with_capacity(self.apps.len());
        let mut entries: Vec<Entry> = self
            .apps
            .iter()
            .map(|source| {
                let app = &source.app;
                seen.insert(app.id.as_str());
                let offer = offer_for(source, host_arch);
                let installed_record = installed.get(&app.id);
                let external_version = found.get(&app.id);
                let state = if let Some(record) = installed_record {
                    if let (Offer::Managed { .. }, Some(available), Some(released)) =
                        (&offer, source.version.as_ref(), source.released.as_ref())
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
        for (id, record) in installed {
            if seen.contains(id.as_str()) {
                continue;
            }
            let checked = record
                .released
                .as_deref()
                .and_then(parse_date)
                .map(|dt| dt.date_naive())
                .unwrap_or_else(|| {
                    chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid epoch date")
                });
            let app = App {
                id: id.clone(),
                name: record.name.clone().unwrap_or_else(|| id.clone()),
                replaces: record
                    .replaces
                    .clone()
                    .filter(|list| !list.is_empty())
                    .unwrap_or_else(|| vec!["Removed from catalog".into()]),
                category: record
                    .category
                    .unwrap_or(oxideshelf_catalog::Category::System),
                summary: record
                    .summary
                    .clone()
                    .unwrap_or_else(|| "Installed app that is no longer in the catalog.".into()),
                repo: record.repo.clone(),
                release_tag: None,
                homepage: record.homepage.clone(),
                license: record.license.clone().unwrap_or_default(),
                status: oxideshelf_catalog::Status::Usable,
                status_reason: "No longer in the catalog.".into(),
                account: oxideshelf_catalog::Account::None,
                caveats: Vec::new(),
                checked,
                verify: oxideshelf_catalog::Verify {
                    checksums: None,
                    signature: parse_signature_label(&record.signature),
                    signature_note: String::new(),
                },
                install: Vec::new(),
                other_systems: Vec::new(),
                media: None,
            };
            entries.push(Entry {
                app,
                icon: icons.get(id).cloned(),
                version: Some(record.version.clone()),
                released: record.released.clone(),
                stars: None,
                problems: vec!["No longer in the catalog.".into()],
                offer: Offer::Unavailable,
                state: AppState::Installed {
                    version: Some(record.version.clone()),
                    found: false,
                },
            });
        }
        Snapshot {
            entries,
            generated_at: self.generated_at.clone(),
            launcher: self.launcher.clone(),
        }
    }
}

#[derive(serde::Deserialize)]
struct CatalogMeta {
    schema_version: Option<u64>,
    generated_at: Option<String>,
}

pub(crate) fn peek_generated_at(bytes: &[u8]) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    if bytes.len() > MAX_CATALOG_BYTES {
        return None;
    }
    let meta: CatalogMeta = serde_json::from_slice(bytes).ok()?;
    if meta.schema_version != Some(1) {
        return None;
    }
    chrono::DateTime::parse_from_rfc3339(meta.generated_at.as_deref()?).ok()
}

pub(crate) fn native_arch() -> oxideshelf_catalog::Arch {
    if cfg!(target_arch = "x86_64") {
        oxideshelf_catalog::Arch::X86_64
    } else if cfg!(target_arch = "aarch64") {
        oxideshelf_catalog::Arch::Aarch64
    } else {
        oxideshelf_catalog::Arch::Any
    }
}

fn arch_matches(
    choice_arch: oxideshelf_catalog::Arch,
    host_arch: oxideshelf_catalog::Arch,
) -> bool {
    choice_arch == host_arch || choice_arch == oxideshelf_catalog::Arch::Any
}

pub(crate) fn find_appimage_choice(
    source: &CatalogApp,
    host_arch: oxideshelf_catalog::Arch,
) -> Option<(usize, &oxideshelf_catalog::Install)> {
    source
        .app
        .install
        .iter()
        .enumerate()
        .find(|(_, choice)| choice.kind == InstallKind::Appimage && choice.arch == host_arch)
        .or_else(|| {
            source.app.install.iter().enumerate().find(|(_, choice)| {
                choice.kind == InstallKind::Appimage && choice.arch == oxideshelf_catalog::Arch::Any
            })
        })
}

pub(crate) fn validate_asset(
    source: &CatalogApp,
    pattern: Option<&str>,
    asset: &ReleaseAsset,
) -> Result<(), String> {
    if !crate::network::release_url(&asset.url, &source.app.repo) {
        return Err("The release address does not match the catalog project; refresh the catalog and try again".into());
    }
    let re = regex_lite::Regex::new(pattern.ok_or("The catalog has no AppImage filename rule")?)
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
        if !crate::network::release_url(url, &source.app.repo) {
            return Err("The checksum address does not match the catalog project; refresh the catalog and try again".into());
        }
    }
    Ok(())
}

pub(crate) fn has_sha256(source: &CatalogApp, asset: &ReleaseAsset) -> bool {
    asset.sha256.as_deref().is_some_and(valid_digest)
        || (asset.checksum_algorithm.as_deref() == Some("sha256")
            && asset
                .checksum_url
                .as_deref()
                .is_some_and(|url| crate::network::release_url(url, &source.app.repo)))
}

fn offer_for(source: &CatalogApp, host_arch: oxideshelf_catalog::Arch) -> Offer {
    offer_for_system(source, crate::platform::SYSTEM, host_arch)
}

pub(crate) fn offer_for_system(
    source: &CatalogApp,
    system: Option<oxideshelf_catalog::System>,
    host_arch: oxideshelf_catalog::Arch,
) -> Offer {
    if let Some(system) = system {
        if system == oxideshelf_catalog::System::Macos {
            if let Some(offer) = bundle_offer(source, host_arch) {
                return offer;
            }
        }
        if system == oxideshelf_catalog::System::Windows {
            if let Some(offer) = crate::platform::offer(source, host_arch) {
                return offer;
            }
        }
        return release_page_offer(source, system, host_arch);
    }
    if let Some((index, choice)) = find_appimage_choice(source, host_arch) {
        if let (Some(version), Some(Some(asset))) =
            (source.version.as_ref(), source.assets.get(index))
        {
            if validate_asset(source, choice.asset.as_deref(), asset).is_ok()
                && has_sha256(source, asset)
            {
                return Offer::Managed {
                    version: version.clone(),
                    size: asset.size,
                };
            }
        }
    }
    let choices = manual_choices(source, host_arch, crate::platform::has_pacman());
    if choices.is_empty() {
        Offer::Unavailable
    } else {
        Offer::Manual { choices }
    }
}

/// The kind of release file that holds a Mac app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BundleFile {
    Dmg,
    Zip,
}
impl BundleFile {
    pub fn of(name: &str) -> Option<Self> {
        let name = name.to_ascii_lowercase();
        if name.ends_with(".dmg") {
            Some(Self::Dmg)
        } else if name.ends_with(".zip") {
            Some(Self::Zip)
        } else {
            None
        }
    }
}
fn is_tarball(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".tar.gz") || name.ends_with(".tgz")
}

/// The release file that the launcher installs on a Mac: a `.dmg` or `.zip` that fits this
/// processor, the one made for it before a universal one.
pub(crate) fn find_bundle_asset(
    source: &CatalogApp,
    host_arch: oxideshelf_catalog::Arch,
) -> Option<(&oxideshelf_catalog::OtherSystem, &ReleaseAsset, BundleFile)> {
    let (choice, asset) = find_other_asset_where(
        source,
        oxideshelf_catalog::System::Macos,
        host_arch,
        |name| BundleFile::of(name).is_some(),
    )?;
    Some((choice, asset, BundleFile::of(&asset.name)?))
}

/// Managed on a Mac when there is such a file, a release tag and a SHA-256 for it.
fn bundle_offer(source: &CatalogApp, host_arch: oxideshelf_catalog::Arch) -> Option<Offer> {
    let (_, asset, _) = find_bundle_asset(source, host_arch)?;
    if !has_sha256(source, asset) {
        return None;
    }
    Some(Offer::Managed {
        version: source.version.clone()?,
        size: asset.size,
    })
}

/// The launcher does not install on this system (or not this app, or not this file): it opens the
/// release page of the project, and says so when the catalog lists no build for this system and
/// processor.
fn release_page_offer(
    source: &CatalogApp,
    system: oxideshelf_catalog::System,
    host_arch: oxideshelf_catalog::Arch,
) -> Offer {
    let label = match find_other_asset(source, system, host_arch) {
        None => format!("Release page (no {} build is listed)", system.label()),
        Some((_, asset))
            if system == oxideshelf_catalog::System::Macos && is_tarball(&asset.name) =>
        {
            "Release page (a .tar.gz file: follow the project's own install steps)".to_owned()
        }
        Some(_) => "Release page".to_owned(),
    };
    Offer::Manual {
        choices: vec![ManualChoice {
            label,
            command: None,
            url: format!("https://github.com/{}/releases", source.app.repo),
        }],
    }
}

/// The checked release file for `system` and the processor, from the live facts.
pub(crate) fn find_other_asset(
    source: &CatalogApp,
    system: oxideshelf_catalog::System,
    host_arch: oxideshelf_catalog::Arch,
) -> Option<(&oxideshelf_catalog::OtherSystem, &ReleaseAsset)> {
    find_other_asset_where(source, system, host_arch, |_| true)
}

/// The same, for file names that `accept` likes. A file made for exactly this processor comes
/// before a universal one.
fn find_other_asset_where(
    source: &CatalogApp,
    system: oxideshelf_catalog::System,
    host_arch: oxideshelf_catalog::Arch,
    accept: impl Fn(&str) -> bool,
) -> Option<(&oxideshelf_catalog::OtherSystem, &ReleaseAsset)> {
    use oxideshelf_catalog::{Arch, OtherArch};
    source
        .app
        .other_systems
        .iter()
        .zip(&source.other_assets)
        .filter(|(choice, _)| {
            choice.system == system
                && match choice.arch {
                    OtherArch::Universal => true,
                    OtherArch::Aarch64 => host_arch == Arch::Aarch64,
                    OtherArch::X86_64 => host_arch == Arch::X86_64,
                }
        })
        .filter_map(|(choice, asset)| {
            let asset = asset.as_ref().filter(|asset| accept(&asset.name))?;
            validate_asset(source, Some(&choice.asset), asset)
                .ok()
                .map(|()| (choice, asset))
        })
        .min_by_key(|(choice, _)| u8::from(choice.arch == OtherArch::Universal))
}

/// Older catalogs have no such facts. A fact that is missing or wrong means "no release known";
/// it never removes the app from the catalog.
fn parse_other_assets(live: &Value, count: usize) -> Vec<Option<ReleaseAsset>> {
    let facts = live
        .get("other_systems")
        .and_then(Value::as_array)
        .filter(|facts| facts.len() == count);
    (0..count)
        .map(|n| {
            let item = facts?.get(n)?;
            Some(ReleaseAsset {
                name: item.get("name")?.as_str()?.to_owned(),
                url: item.get("url")?.as_str()?.to_owned(),
                size: item.get("size")?.as_u64().filter(|size| *size > 0)?,
                sha256: item
                    .get("sha256")
                    .and_then(Value::as_str)
                    .filter(|hash| valid_digest(hash))
                    .map(str::to_owned),
                checksum_url: None,
                checksum_algorithm: None,
            })
        })
        .collect()
}

fn parse_app(row: &Value) -> Result<CatalogApp, String> {
    let mut catalog = row
        .get("catalog")
        .cloned()
        .ok_or("A catalog entry is missing its record")?;
    let mut live = row
        .get("live")
        .cloned()
        .ok_or("A catalog entry is missing release facts")?;
    let choices = catalog
        .get("install")
        .and_then(Value::as_array)
        .ok_or("Catalog install choices are invalid")?;
    let release_facts = live
        .get("installs")
        .and_then(Value::as_array)
        .ok_or("Release install facts are invalid")?;
    if choices.len() != release_facts.len() {
        return Err("Release install facts do not match the install choices".into());
    }

    let mut kept_choices = Vec::with_capacity(choices.len());
    let mut kept_facts = Vec::with_capacity(release_facts.len());
    for (choice, fact) in choices.iter().zip(release_facts) {
        let kind = choice
            .get("kind")
            .and_then(Value::as_str)
            .ok_or("An install choice has no kind")?;
        if !known_install_kind(kind) {
            continue;
        }
        let arch = choice
            .get("arch")
            .and_then(Value::as_str)
            .ok_or("An install choice has no architecture")?;
        if !known_arch(arch) {
            continue;
        }
        let mut choice = choice.clone();
        keep_only(
            &mut choice,
            &["kind", "arch", "asset", "package", "installed_as"],
        );
        let mut fact = fact.clone();
        clean_release_fact(&mut fact);
        kept_choices.push(choice);
        kept_facts.push(fact);
    }
    catalog["install"] = Value::Array(kept_choices);
    live["installs"] = Value::Array(kept_facts);
    clean_catalog(&mut catalog);
    clean_live(&mut live);

    let app: App = serde_json::from_value(catalog)
        .map_err(|_| "A catalog entry has invalid fields".to_string())?;
    oxideshelf_catalog::validate(&app, &app.id).map_err(|_| "A catalog entry is invalid")?;
    let app_other_systems = app.other_systems.len();
    let id = AppId(app.id.clone());
    if !id.is_valid() {
        return Err("A catalog entry has an invalid app id".into());
    }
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
                return Err("A catalog entry has an invalid package id".into());
            }
        }
    }

    let installs = live
        .get("installs")
        .and_then(Value::as_array)
        .ok_or("Release install facts are invalid")?;
    let mut assets = Vec::with_capacity(installs.len());
    for item in installs {
        if item.is_null() {
            assets.push(None);
            continue;
        }
        let size = item
            .get("size")
            .and_then(Value::as_u64)
            .filter(|size| *size > 0)
            .ok_or("A release file has an invalid size")?;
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

    let mut entry = CatalogApp {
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
        other_assets: parse_other_assets(&live, app_other_systems),
        icon: None,
        screenshots: Vec::new(),
    };
    if let Some(media) = live.get("media") {
        let media = media
            .as_object()
            .ok_or("A catalog entry has invalid picture data")?;
        if let Some(value) = media.get("icon").filter(|value| !value.is_null()) {
            entry.icon = Some(
                parse_picture(value, false).map_err(|_| "A catalog entry has an unsafe icon")?,
            );
        }
        if let Some(value) = media.get("screenshots") {
            let values = value
                .as_array()
                .ok_or("A catalog entry has invalid screenshot data")?;
            for value in values.iter().take(100) {
                entry.screenshots.push(
                    parse_picture(value, true)
                        .map_err(|_| "A catalog entry has an unsafe screenshot")?,
                );
            }
        }
    }
    Ok(entry)
}

fn known_install_kind(kind: &str) -> bool {
    matches!(
        kind,
        "appimage"
            | "flatpak-bundle"
            | "deb"
            | "rpm"
            | "arch-package"
            | "tarball"
            | "aur"
            | "flathub"
    )
}

fn known_arch(arch: &str) -> bool {
    matches!(arch, "x86_64" | "aarch64" | "any")
}

fn keep_only(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|field, _| fields.contains(&field.as_str()));
    }
}

fn clean_catalog(catalog: &mut Value) {
    keep_only(
        catalog,
        &[
            "id",
            "name",
            "replaces",
            "category",
            "summary",
            "repo",
            "homepage",
            "license",
            "status",
            "status_reason",
            "account",
            "caveats",
            "checked",
            "verify",
            "install",
            "other_systems",
            "media",
        ],
    );
    if let Some(verify) = catalog.get_mut("verify") {
        keep_only(verify, &["checksums", "signature", "signature_note"]);
    }
    if let Some(installs) = catalog.get_mut("install").and_then(Value::as_array_mut) {
        for install in installs {
            keep_only(
                install,
                &["kind", "arch", "asset", "package", "installed_as"],
            );
        }
    }
    if let Some(systems) = catalog
        .get_mut("other_systems")
        .and_then(Value::as_array_mut)
    {
        for system in systems {
            keep_only(system, &["system", "arch", "asset"]);
        }
    }
    if let Some(media) = catalog.get_mut("media") {
        keep_only(media, &["commit", "icon", "screenshots"]);
        if let Some(screenshots) = media.get_mut("screenshots").and_then(Value::as_array_mut) {
            for screenshot in screenshots {
                keep_only(screenshot, &["path", "alt", "frame"]);
            }
        }
    }
}

fn clean_release_fact(fact: &mut Value) {
    if fact.is_null() {
        return;
    }
    keep_only(fact, &["name", "url", "size", "sha256", "checksum"]);
    if let Some(checksum) = fact.get_mut("checksum") {
        keep_only(checksum, &["name", "url", "algorithm"]);
    }
}

fn clean_live(live: &mut Value) {
    keep_only(
        live,
        &[
            "stars",
            "version",
            "released",
            "last_commit",
            "installs",
            "other_systems",
            "checksum_file",
            "problems",
            "media",
        ],
    );
    if let Some(checksum_file) = live.get_mut("checksum_file") {
        keep_only(checksum_file, &["algorithm", "name", "url"]);
    }
    if let Some(installs) = live.get_mut("installs").and_then(Value::as_array_mut) {
        for fact in installs {
            clean_release_fact(fact);
        }
    }
    if let Some(systems) = live.get_mut("other_systems").and_then(Value::as_array_mut) {
        for fact in systems {
            clean_release_fact(fact);
        }
    }
    if let Some(media) = live.get_mut("media") {
        keep_only(media, &["icon", "screenshots"]);
        if let Some(icon) = media.get_mut("icon") {
            keep_only(icon, &["path", "width", "height", "sha256", "size"]);
        }
        if let Some(screenshots) = media.get_mut("screenshots").and_then(Value::as_array_mut) {
            for screenshot in screenshots {
                keep_only(
                    screenshot,
                    &[
                        "path", "width", "height", "sha256", "size", "alt", "source", "frame",
                    ],
                );
            }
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

fn parse_signature_label(label: &str) -> oxideshelf_catalog::Signature {
    match label {
        "GPG" => oxideshelf_catalog::Signature::Gpg,
        "Minisign" => oxideshelf_catalog::Signature::Minisign,
        "Cosign" => oxideshelf_catalog::Signature::Cosign,
        "Sigstore" => oxideshelf_catalog::Signature::Sigstore,
        "Other signature" => oxideshelf_catalog::Signature::Other,
        _ => oxideshelf_catalog::Signature::None,
    }
}

fn parse_date(value: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(value).ok()
}
/// The ways to install an app by hand. Arch packages are listed only when this computer has pacman.
pub(crate) fn manual_choices(
    source: &CatalogApp,
    host_arch: oxideshelf_catalog::Arch,
    pacman: bool,
) -> Vec<ManualChoice> {
    let fitting: Vec<_> = source
        .app
        .install
        .iter()
        .filter(|install| arch_matches(install.arch, host_arch))
        .collect();
    let choices: Vec<_> = fitting
        .iter()
        .filter(|install| {
            pacman || !matches!(install.kind, InstallKind::Aur | InstallKind::ArchPackage)
        })
        .map(|install| {
            let package = install.package.as_deref().unwrap_or("");
            let (label, command, url) = match install.kind {
                // Only the name: there are many AUR helpers, and pacman itself has none.
                InstallKind::Aur => (
                    "AUR package",
                    Some(package.to_owned()),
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
        .collect();
    if choices.is_empty() && !fitting.is_empty() {
        return vec![ManualChoice {
            label: "Release page (only Arch Linux packages are listed)".into(),
            command: None,
            url: format!("https://github.com/{}/releases", source.app.repo),
        }];
    }
    choices
}

#[cfg(test)]
pub(crate) fn fixture_json() -> Vec<u8> {
    let app = include_str!("../../../fixtures/catalog/sample.toml");
    let app: App = toml::from_str(app).unwrap();
    serde_json::to_vec(&serde_json::json!({"schema_version":1,"generated_at":"2030-01-01T00:00:00Z","apps":[{"catalog":app,"live":{"version":"v1","released":"2026-12-17T00:00:00Z","stars":1,"installs":[{"name":"sample-1.AppImage","url":"https://github.com/example/sample/releases/download/v1/sample-1.AppImage","size":3,"sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","checksum":null}],"problems":[]}}]})).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxideshelf_catalog::{Arch, System};
    use std::collections::BTreeMap;

    const DMG: &str = "sample-1.0-macos.dmg";
    const ZIP: &str = "sample-1.0-windows-x64.zip";
    const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn release_url(name: &str) -> String {
        format!("https://github.com/example/sample/releases/download/v1/{name}")
    }

    /// The fixture with a macOS and a Windows build; `live` becomes the `other_systems` facts.
    fn with_other_systems(live: Option<serde_json::Value>) -> Catalog {
        let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
        value["apps"][0]["catalog"]["other_systems"] = serde_json::json!([
            {"system": "macos", "arch": "universal", "asset": r"^sample-[0-9.]+-macos\.dmg$"},
            {"system": "windows", "arch": "x86_64", "asset": r"^sample-[0-9.]+-windows-x64\.zip$"},
        ]);
        if let Some(live) = live {
            value["apps"][0]["live"]["other_systems"] = live;
        }
        Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
    }
    fn good_facts() -> serde_json::Value {
        serde_json::json!([
            {"name": DMG, "url": release_url(DMG), "size": 7, "sha256": DIGEST},
            {"name": ZIP, "url": release_url(ZIP), "size": 9},
        ])
    }

    #[test]
    fn release_files_for_other_systems_are_found_by_system_and_processor() {
        let catalog = with_other_systems(Some(good_facts()));
        let app = &catalog.apps[0];
        let (choice, asset) = find_other_asset(app, System::Macos, Arch::Aarch64).unwrap();
        assert_eq!(choice.system, System::Macos);
        assert_eq!(asset.name, DMG);
        assert_eq!(asset.url, release_url(DMG));
        assert_eq!(asset.size, 7);
        assert_eq!(asset.sha256.as_deref(), Some(DIGEST));
        // A universal build runs on both processors.
        assert!(find_other_asset(app, System::Macos, Arch::X86_64).is_some());
        let (_, asset) = find_other_asset(app, System::Windows, Arch::X86_64).unwrap();
        assert_eq!(asset.name, ZIP);
        assert_eq!(asset.sha256, None);
        assert!(find_other_asset(app, System::Windows, Arch::Aarch64).is_none());
    }

    #[test]
    fn the_release_page_is_offered_and_says_when_no_build_is_listed() {
        let catalog = with_other_systems(Some(good_facts()));
        let app = &catalog.apps[0];
        let Offer::Manual { choices } = release_page_offer(app, System::Macos, Arch::Aarch64)
        else {
            panic!("expected a manual offer");
        };
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].label, "Release page");
        assert_eq!(choices[0].command, None);
        assert_eq!(choices[0].url, "https://github.com/example/sample/releases");
        let Offer::Manual { choices } = release_page_offer(app, System::Windows, Arch::Aarch64)
        else {
            panic!("expected a manual offer");
        };
        assert_eq!(
            choices[0].label,
            "Release page (no Windows build is listed)"
        );
        assert_eq!(choices[0].url, "https://github.com/example/sample/releases");
    }

    #[test]
    fn older_catalogs_without_other_system_facts_still_load() {
        let catalog = with_other_systems(None);
        let app = &catalog.apps[0];
        assert_eq!(app.app.other_systems.len(), 2);
        assert!(app.other_assets.iter().all(Option::is_none));
        assert!(find_other_asset(app, System::Macos, Arch::Aarch64).is_none());
        assert!(matches!(
            release_page_offer(app, System::Macos, Arch::Aarch64),
            Offer::Manual { .. }
        ));
    }

    #[test]
    fn wrong_other_system_facts_are_ignored_and_never_remove_the_app() {
        let bad = [
            // A different number of facts than choices.
            serde_json::json!([null]),
            // No size, no address, a size of zero.
            serde_json::json!([{"name": DMG, "url": release_url(DMG)}, {"name": ZIP, "size": 3}]),
            serde_json::json!([{"name": DMG, "url": release_url(DMG), "size": 0}, null]),
            // An address outside the project's releases.
            serde_json::json!([
                {"name": DMG, "url": format!("https://example.org/{DMG}"), "size": 7},
                null
            ]),
            // A file name that the catalog rule does not accept.
            serde_json::json!([
                {"name": "other.dmg", "url": release_url("other.dmg"), "size": 7},
                null
            ]),
        ];
        for facts in bad {
            let catalog = with_other_systems(Some(facts.clone()));
            let app = &catalog.apps[0];
            assert!(
                find_other_asset(app, System::Macos, Arch::Aarch64).is_none(),
                "{facts}"
            );
        }
        // A bad SHA-256 is dropped; the file stays listed without one.
        let catalog = with_other_systems(Some(serde_json::json!([
            {"name": DMG, "url": release_url(DMG), "size": 7, "sha256": "ABC"},
            null
        ])));
        let (_, asset) = find_other_asset(&catalog.apps[0], System::Macos, Arch::X86_64).unwrap();
        assert_eq!(asset.sha256, None);
    }

    /// The fixture with the given `other_systems` rules and facts.
    fn catalog_with(systems: serde_json::Value, facts: serde_json::Value) -> Catalog {
        let mut value: serde_json::Value = serde_json::from_slice(&fixture_json()).unwrap();
        value["apps"][0]["catalog"]["other_systems"] = systems;
        value["apps"][0]["live"]["other_systems"] = facts;
        Catalog::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
    }
    fn mac(arch: &str, name: &str) -> (serde_json::Value, serde_json::Value) {
        let rule = format!("^{}$", name.replace('.', r"\."));
        (
            serde_json::json!({"system": "macos", "arch": arch, "asset": rule}),
            serde_json::json!({"name": name, "url": release_url(name), "size": 7, "sha256": DIGEST}),
        )
    }
    fn mac_catalog(files: &[(&str, &str)]) -> Catalog {
        let (rules, facts): (Vec<_>, Vec<_>) =
            files.iter().map(|(arch, name)| mac(arch, name)).unzip();
        catalog_with(rules.into(), facts.into())
    }

    #[test]
    fn a_mac_app_with_a_dmg_or_zip_and_a_sha256_is_installed_by_the_launcher() {
        for name in ["sample-1.0-macos.dmg", "sample-1.0-macos.ZIP"] {
            let catalog = mac_catalog(&[("universal", name)]);
            let offer = offer_for_system(&catalog.apps[0], Some(System::Macos), Arch::Aarch64);
            let Offer::Managed { version, size } = offer else {
                panic!("{name}: expected a managed offer");
            };
            assert_eq!((version.as_str(), size), ("v1", 7));
        }
        // The same app is not installed on Windows, and Linux keeps its own rules.
        let catalog = mac_catalog(&[("universal", "sample-1.0-macos.dmg")]);
        let app = &catalog.apps[0];
        assert!(matches!(
            offer_for_system(app, Some(System::Windows), Arch::X86_64),
            Offer::Manual { .. }
        ));
        assert!(matches!(
            offer_for_system(app, None, Arch::X86_64),
            Offer::Managed { .. }
        ));
    }

    #[test]
    fn a_mac_file_without_a_sha256_or_with_another_kind_is_only_a_release_page() {
        let (rule, mut fact) = mac("universal", "sample-1.0-macos.dmg");
        fact.as_object_mut().unwrap().remove("sha256");
        let catalog = catalog_with(vec![rule].into(), vec![fact].into());
        let Offer::Manual { choices } =
            offer_for_system(&catalog.apps[0], Some(System::Macos), Arch::Aarch64)
        else {
            panic!("a file without SHA-256 must not be installed");
        };
        assert_eq!(choices[0].label, "Release page");
        for name in [
            "sample-1.0-macos.tar.gz",
            "sample-1.0-macos.pkg",
            "sample-1.0-macos.tgz",
        ] {
            let catalog = mac_catalog(&[("universal", name)]);
            let Offer::Manual { choices } =
                offer_for_system(&catalog.apps[0], Some(System::Macos), Arch::Aarch64)
            else {
                panic!("{name}: expected a manual offer");
            };
            let tarball = name.ends_with("gz");
            assert_eq!(
                choices[0].label.contains("install steps"),
                tarball,
                "{name}"
            );
            assert_eq!(choices[0].url, "https://github.com/example/sample/releases");
        }
    }

    #[test]
    fn the_file_for_this_processor_comes_before_the_universal_one() {
        let catalog = mac_catalog(&[
            ("universal", "sample-1.0-universal.dmg"),
            ("aarch64", "sample-1.0-arm.zip"),
            ("x86_64", "sample-1.0-intel.dmg"),
        ]);
        let app = &catalog.apps[0];
        let pick = |arch| find_bundle_asset(app, arch).map(|(_, asset, _)| asset.name.as_str());
        assert_eq!(pick(Arch::Aarch64), Some("sample-1.0-arm.zip"));
        assert_eq!(pick(Arch::X86_64), Some("sample-1.0-intel.dmg"));
        // Only a universal file is left for a processor that has no file of its own.
        let catalog = mac_catalog(&[
            ("universal", "sample-1.0-universal.dmg"),
            ("aarch64", "sample-1.0-arm.zip"),
        ]);
        let pick = |arch| {
            find_bundle_asset(&catalog.apps[0], arch)
                .map(|(_, asset, kind)| (asset.name.as_str(), kind))
        };
        assert_eq!(
            pick(Arch::X86_64),
            Some(("sample-1.0-universal.dmg", BundleFile::Dmg))
        );
    }

    #[test]
    fn an_installable_file_wins_over_a_tarball_made_for_the_same_processor() {
        let catalog = mac_catalog(&[
            ("aarch64", "sample-1.0-arm.tar.gz"),
            ("universal", "sample-1.0-universal.zip"),
        ]);
        let (_, asset, kind) = find_bundle_asset(&catalog.apps[0], Arch::Aarch64).unwrap();
        assert_eq!(
            (asset.name.as_str(), kind),
            ("sample-1.0-universal.zip", BundleFile::Zip)
        );
    }

    #[test]
    fn a_mac_without_a_build_for_its_processor_is_told_so() {
        let catalog = mac_catalog(&[("aarch64", "sample-1.0-arm.zip")]);
        let app = &catalog.apps[0];
        assert!(find_bundle_asset(app, Arch::X86_64).is_none());
        let Offer::Manual { choices } = offer_for_system(app, Some(System::Macos), Arch::X86_64)
        else {
            panic!("expected a manual offer");
        };
        assert_eq!(choices[0].label, "Release page (no macOS build is listed)");
    }

    #[test]
    fn bundle_files_are_told_apart_by_their_ending() {
        assert_eq!(BundleFile::of("A.dmg"), Some(BundleFile::Dmg));
        assert_eq!(BundleFile::of("A-1.0.ZIP"), Some(BundleFile::Zip));
        for other in ["A.tar.gz", "A.zip.sig", "dmg", "A.pkg", ""] {
            assert_eq!(BundleFile::of(other), None, "{other}");
        }
    }

    #[test]
    fn windows_offers_the_release_page_and_macos_installs_a_checked_dmg() {
        let catalog = with_other_systems(Some(good_facts()));
        let snapshot = catalog.snapshot(&BTreeMap::new(), &BTreeMap::new(), &BTreeMap::new());
        let offer = &snapshot.entries[0].offer;
        match crate::platform::SYSTEM {
            Some(System::Macos) => assert!(matches!(offer, Offer::Managed { .. })),
            Some(System::Windows) => {
                let Offer::Manual { choices } = offer else {
                    panic!("expected a manual offer");
                };
                // The Windows file of the fixture has no SHA-256, so it is only linked.
                assert!(choices[0].label.contains("no published SHA-256"));
                assert_eq!(choices[0].url, release_url(ZIP));
            }
            None => assert!(matches!(
                offer,
                Offer::Manual { .. } | Offer::Managed { .. }
            )),
        }
    }
}
