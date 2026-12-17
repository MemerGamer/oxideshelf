use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct App {
    pub id: String,
    pub name: String,
    pub replaces: Vec<String>,
    pub category: String,
    pub summary: String,
    pub repo: String,
    pub homepage: Option<String>,
    pub license: String,
    pub status: String,
    pub status_reason: String,
    pub account: String,
    #[serde(default)]
    pub caveats: Vec<String>,
    #[serde(deserialize_with = "date_string")]
    pub checked: String,
    pub verify: Verify,
    pub install: Vec<Install>,
}

fn date_string<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum DateValue {
        Text(String),
        Date(toml::value::Datetime),
    }
    match DateValue::deserialize(d)? {
        DateValue::Text(s) => Ok(s),
        DateValue::Date(v) => Ok(v.to_string()),
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verify {
    pub checksums: Option<String>,
    pub signature: String,
    pub signature_note: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub kind: String,
    pub arch: String,
    pub asset: Option<String>,
    pub package: Option<String>,
}

pub fn parse(path: &Path) -> Result<App, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let app: App = toml::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    validate(
        &app,
        path.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    )?;
    Ok(app)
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
        return bad("id must match its lowercase-hyphen filename");
    }
    if ![
        "office", "mail", "notes", "chat", "files", "remote", "gaming", "system", "dev",
    ]
    .contains(&a.category.as_str())
    {
        return bad("invalid category");
    }
    if !["usable", "early", "experimental"].contains(&a.status.as_str()) {
        return bad("invalid status");
    }
    if !["none", "optional", "required"].contains(&a.account.as_str()) {
        return bad("invalid account value");
    }
    if !["none", "gpg", "minisign", "cosign", "sigstore", "other"]
        .contains(&a.verify.signature.as_str())
    {
        return bad("invalid signature type");
    }
    if a.replaces.is_empty() || a.replaces.iter().any(|p| p.trim().is_empty()) {
        return bad("at least one Microsoft product must be listed in replaces");
    }
    if a.summary.chars().count() >= 120 || a.summary.trim().is_empty() {
        return bad("summary must be non-empty and under 120 characters");
    }
    if spdx::Expression::parse(&a.license).is_err() {
        return bad("license must be a valid SPDX expression");
    }
    let mut repo = a.repo.split('/');
    let owner = repo.next().unwrap_or("");
    let name = repo.next().unwrap_or("");
    if owner.is_empty()
        || name.is_empty()
        || repo.next().is_some()
        || ![owner, name].iter().all(|part| {
            part.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        })
    {
        return bad("repo must be owner/name");
    }
    if let Some(h) = &a.homepage {
        if !h.starts_with("https://") {
            return bad("homepage must use https");
        }
    }
    let date = a
        .checked
        .parse::<chrono::NaiveDate>()
        .map_err(|_| format!("{}: checked must be YYYY-MM-DD", a.id))?;
    if date > chrono::Utc::now().date_naive() {
        return bad("checked date is in the future");
    }
    if a.install.is_empty() {
        return bad("at least one install choice is required");
    }
    for i in &a.install {
        if ![
            "appimage",
            "flatpak-bundle",
            "deb",
            "rpm",
            "arch-package",
            "tarball",
            "aur",
            "flathub",
        ]
        .contains(&i.kind.as_str())
        {
            return bad("invalid install kind");
        }
        if !["x86_64", "aarch64", "any"].contains(&i.arch.as_str()) {
            return bad("invalid install architecture");
        }
        if ["aur", "flathub"].contains(&i.kind.as_str()) {
            if i.package.as_deref().unwrap_or("").is_empty() || i.asset.is_some() {
                return bad("aur/flathub requires package and forbids asset");
            }
        } else {
            let pattern = i.asset.as_deref().unwrap_or("");
            if i.package.is_some()
                || !pattern.starts_with('^')
                || !pattern.ends_with('$')
                || regex::Regex::new(pattern).is_err()
            {
                return bad("release asset regex must compile, be anchored, and exclude package");
            }
        }
    }
    Ok(())
}
pub fn read_dir(dir: &Path) -> Result<Vec<App>, String> {
    let mut apps = Vec::new();
    for e in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let p = e.map_err(|e| e.to_string())?.path();
        if p.extension().and_then(|x| x.to_str()) == Some("toml") {
            apps.push(parse(&p)?);
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    Ok(apps)
}
