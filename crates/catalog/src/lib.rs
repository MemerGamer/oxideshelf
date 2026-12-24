use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    str::FromStr,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub id: String,
    pub name: String,
    pub replaces: Vec<String>,
    pub category: Category,
    pub summary: String,
    pub repo: String,
    /// Only for a repository that releases several products: the tags of this app's releases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_tag: Option<String>,
    pub homepage: Option<String>,
    pub license: String,
    pub status: Status,
    pub status_reason: String,
    pub account: Account,
    #[serde(default)]
    pub caveats: Vec<String>,
    #[serde(deserialize_with = "date_value")]
    pub checked: NaiveDate,
    pub verify: Verify,
    pub install: Vec<Install>,
    #[serde(default)]
    pub other_systems: Vec<OtherSystem>,
    #[serde(default)]
    pub media: Option<Media>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Office,
    Mail,
    Notes,
    Chat,
    Files,
    Remote,
    Gaming,
    System,
    Dev,
}
impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Office => "Office",
            Self::Mail => "Mail",
            Self::Notes => "Notes",
            Self::Chat => "Chat",
            Self::Files => "Files",
            Self::Remote => "Remote access",
            Self::Gaming => "Gaming",
            Self::System => "System",
            Self::Dev => "Development",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Usable,
    Early,
    Experimental,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Usable => "Usable",
            Self::Early => "Early",
            Self::Experimental => "Experimental",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Account {
    None,
    Optional,
    Required,
}
impl Account {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No account needed",
            Self::Optional => "Account optional",
            Self::Required => "Account required",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Signature {
    None,
    Gpg,
    Minisign,
    Cosign,
    Sigstore,
    Other,
}
impl Signature {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No signature",
            Self::Gpg => "GPG",
            Self::Minisign => "Minisign",
            Self::Cosign => "Cosign",
            Self::Sigstore => "Sigstore",
            Self::Other => "Other signature",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum InstallKind {
    Appimage,
    FlatpakBundle,
    Deb,
    Rpm,
    ArchPackage,
    Tarball,
    Aur,
    Flathub,
}
impl InstallKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Appimage => "AppImage",
            Self::FlatpakBundle => "Flatpak bundle",
            Self::Deb => "DEB package",
            Self::Rpm => "RPM package",
            Self::ArchPackage => "Arch package",
            Self::Tarball => "Tarball",
            Self::Aur => "AUR",
            Self::Flathub => "Flathub",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Arch {
    X86_64,
    Aarch64,
    Any,
}
impl Arch {
    pub fn label(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Any => "Any Linux architecture",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Macos,
    Windows,
}
impl System {
    pub fn label(self) -> &'static str {
        match self {
            Self::Macos => "macOS",
            Self::Windows => "Windows",
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum OtherArch {
    Universal,
    Aarch64,
    X86_64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OtherSystem {
    pub system: System,
    pub arch: OtherArch,
    pub asset: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verify {
    pub checksums: Option<String>,
    pub signature: Signature,
    pub signature_note: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub kind: InstallKind,
    pub arch: Arch,
    pub asset: Option<String>,
    pub package: Option<String>,
    /// The name that a package file has after it was installed: the package name, or the id of a
    /// Flatpak. Not `package`, because launchers up to 0.3.0 refuse that next to `asset`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_as: Option<String>,
}
impl Install {
    /// Where the system lists this app after somebody installed it, and its name there.
    /// Nothing for an AppImage or a tarball. RPM has no lists that can be read as plain files.
    pub fn installed_package(&self) -> Option<(PackageList, &str)> {
        let (list, name) = match self.kind {
            InstallKind::Aur => (PackageList::Pacman, &self.package),
            InstallKind::ArchPackage => (PackageList::Pacman, &self.installed_as),
            InstallKind::Flathub => (PackageList::Flatpak, &self.package),
            InstallKind::FlatpakBundle => (PackageList::Flatpak, &self.installed_as),
            InstallKind::Deb => (PackageList::Dpkg, &self.installed_as),
            InstallKind::Appimage | InstallKind::Rpm | InstallKind::Tarball => return None,
        };
        name.as_deref().map(|name| (list, name))
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackageList {
    Dpkg,
    Flatpak,
    Pacman,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Media {
    pub commit: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub screenshots: Vec<MediaScreenshot>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MediaScreenshot {
    pub path: String,
    pub alt: String,
    /// Which picture of a GIF to show, counted from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u32>,
}
fn date_value<'de, D: serde::Deserializer<'de>>(d: D) -> Result<NaiveDate, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum V {
        Text(String),
        Toml(toml::value::Datetime),
    }
    let s = match V::deserialize(d)? {
        V::Text(s) => s,
        V::Toml(v) => v.to_string(),
    };
    NaiveDate::from_str(&s).map_err(serde::de::Error::custom)
}
pub fn parse(path: &Path) -> Result<App, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let a: App = toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    validate(
        &a,
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    )?;
    // A rule for contributors only. The launcher uses `validate` with the clock of the person's
    // computer, and a clock that is behind must not empty the list.
    if a.checked > chrono::Utc::now().date_naive() {
        return Err(format!("{}: checked date is in the future", a.id));
    }
    Ok(a)
}
pub fn validate(a: &App, filename: &str) -> Result<(), String> {
    let bad = |s: &str| Err(format!("{}: {s}", a.id));
    if a.id != filename
        || a.id.is_empty()
        || !a
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return bad("id must match lowercase-hyphen filename");
    }
    if a.replaces.is_empty() || a.replaces.iter().any(|s| s.trim().is_empty()) {
        return bad("replaces must contain a Microsoft product");
    }
    if a.summary.trim().is_empty() || a.summary.chars().count() >= 120 {
        return bad("summary must be non-empty and under 120 characters");
    }
    if spdx::Expression::parse(&a.license).is_err() {
        return bad("license must be a valid SPDX expression");
    }
    let p: Vec<_> = a.repo.split('/').collect();
    if p.len() != 2
        || p.iter().any(|s| {
            s.is_empty()
                || !s
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
    {
        return bad("repo must be valid owner/name");
    }
    if a.homepage
        .as_ref()
        .is_some_and(|s| !s.starts_with("https://"))
    {
        return bad("homepage must use https");
    }
    if a.release_tag
        .as_ref()
        .is_some_and(|tag| !tag.starts_with('^') || regex_lite::Regex::new(tag).is_err())
    {
        return bad("release_tag regex must compile and start with ^");
    }
    if a.status_reason.trim().is_empty() {
        return bad("status_reason must explain the status");
    }
    if a.install.is_empty() {
        return bad("at least one install choice is required");
    }
    for i in &a.install {
        match i.kind {
            InstallKind::Aur | InstallKind::Flathub => {
                if i.package.as_deref().unwrap_or("").trim().is_empty() || i.asset.is_some() {
                    return bad("aur/flathub needs package and forbids asset");
                }
            }
            _ => {
                let pat = i.asset.as_deref().unwrap_or("");
                if i.package.is_some()
                    || !pat.starts_with('^')
                    || !pat.ends_with('$')
                    || regex_lite::Regex::new(pat).is_err()
                {
                    return bad(
                        "release asset regex must compile, be anchored, and exclude package",
                    );
                }
            }
        }
        if let Some(name) = &i.installed_as {
            if !matches!(
                i.kind,
                InstallKind::Deb | InstallKind::ArchPackage | InstallKind::FlatpakBundle
            ) {
                return bad("installed_as is only for deb, arch-package and flatpak-bundle");
            }
            if !valid_package_name(name) {
                return bad("installed_as must be a package name or a Flatpak id");
            }
        }
    }
    let mut seen_other = HashSet::new();
    for o in &a.other_systems {
        if !o.asset.starts_with('^')
            || !o.asset.ends_with('$')
            || regex_lite::Regex::new(&o.asset).is_err()
        {
            return bad("other_systems asset regex must compile and be anchored");
        }
        if !seen_other.insert((o.system, o.arch)) {
            return bad("other_systems must not contain duplicate system and arch pairs");
        }
    }
    if a.verify.signature == Signature::None && !a.verify.signature_note.is_empty() {
        return bad("signature_note must be empty when signature is none");
    }
    if a.verify.signature != Signature::None && a.verify.signature_note.trim().is_empty() {
        return bad(
            "signature_note must explain where signature verification information is published",
        );
    }
    if let Some(m) = &a.media {
        if m.commit.len() != 40
            || !m
                .commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return bad("media commit must be a 40-character lowercase hex hash");
        }
        if let Some(icon) = &m.icon {
            if !valid_media_path(icon, true) {
                return bad("media icon path must be a safe relative image path");
            }
        }
        if m.screenshots.is_empty() || m.screenshots.len() > 4 {
            return bad("media must include 1 to 4 screenshots");
        }
        for s in &m.screenshots {
            if !valid_media_path(&s.path, false) {
                return bad("media screenshot path must be a safe relative image path");
            }
            if is_gif(&s.path) != s.frame.is_some() {
                return bad("media screenshot needs frame for a GIF, and only for a GIF");
            }
            if s.frame.is_some_and(|f| f > MAX_GIF_FRAME) {
                return bad("media screenshot frame is too high");
            }
            let trimmed = s.alt.trim();
            let chars = trimmed.chars().count();
            if s.alt != trimmed
                || s.alt.chars().any(|c| c.is_control())
                || !(10..=140).contains(&chars)
            {
                return bad("media screenshot alt text must be 10 to 140 characters");
            }
        }
    }
    Ok(())
}
/// The launcher looks for a file or folder with this name.
fn valid_package_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
}
pub const MAX_GIF_FRAME: u32 = 2000;
fn is_gif(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"))
}
fn valid_media_path(path: &str, is_icon: bool) -> bool {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('?')
        || path.contains('#')
        || path.chars().any(|c| c.is_control())
        || path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    match ext.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" => true,
        "svg" => is_icon,
        "gif" => !is_icon,
        _ => false,
    }
}
pub fn read_dir(dir: &Path) -> Result<Vec<App>, String> {
    let mut v = vec![];
    for e in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.extension().and_then(|x| x.to_str()) == Some("toml") {
            v.push(parse(&p)?);
        }
    }
    v.sort_by_key(|a| a.name.to_lowercase());
    one_app_per_package(&v)?;
    Ok(v)
}
/// Two apps with the same package name can not be told apart on a computer that has one of them.
pub fn one_app_per_package(apps: &[App]) -> Result<(), String> {
    let mut owners = HashMap::new();
    for app in apps {
        for package in app.install.iter().filter_map(Install::installed_package) {
            let owner = *owners.entry(package).or_insert(&app.id);
            if owner != &app.id {
                return Err(format!(
                    "{}: the package {} has the same name as the one of {owner}; leave installed_as out of both",
                    app.id, package.1
                ));
            }
        }
    }
    Ok(())
}
