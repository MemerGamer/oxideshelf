use oxideshelf_catalog::{parse, App, InstallKind, OtherSystem};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};
use ureq::{http::Response, Body};
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveFacts {
    pub generated_at: String,
    pub apps: BTreeMap<String, AppFacts>,
    /// The newest stable release of Oxideshelf itself. Absent when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<LauncherFacts>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherFacts {
    /// Version without the leading `v` of the release tag.
    pub version: String,
    pub released: Option<String>,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppFacts {
    pub stars: Option<u64>,
    pub version: Option<String>,
    pub released: Option<String>,
    pub last_commit: Option<String>,
    pub installs: Vec<Option<AssetFact>>,
    #[serde(default)]
    pub other_systems: Vec<Option<OtherAssetFact>>,
    #[serde(default)]
    pub checksum_file: Option<ChecksumFact>,
    pub problems: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<LiveMedia>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveMedia {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<LiveMediaFile>,
    #[serde(default)]
    pub screenshots: Vec<LiveScreenshot>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveMediaFile {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub size: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveScreenshot {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    pub size: u64,
    pub alt: String,
    pub source: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetFact {
    pub name: String,
    pub url: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub checksum: Option<ChecksumFact>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OtherAssetFact {
    pub name: String,
    pub url: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChecksumFact {
    pub name: String,
    pub url: String,
    pub algorithm: String,
}
fn req(url: &str, token: Option<&str>) -> Result<Response<Body>, String> {
    let agent = crate::http::agent("oxideshelf-check/0.1", Duration::from_secs(10), 5);
    let mut last = String::new();
    for attempt in 0..2 {
        let mut r = agent.get(url);
        if let Some(t) = token {
            r = r.header("Authorization", format!("Bearer {t}"));
        }
        match r.call() {
            Ok(x) => return Ok(x),
            Err(e) => {
                last = e.to_string();
                if attempt == 0 {
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }
    Err(last)
}
fn json(url: &str, t: Option<&str>) -> Result<serde_json::Value, String> {
    req(url, t)?
        .body_mut()
        .read_json()
        .map_err(|e| e.to_string())
}
/// GitHub serves commits of forks under the address of the original repository.
/// A picture commit must therefore be part of the repository's default branch.
pub fn check_commit_origin(repo: &str, commit: &str, token: Option<&str>) -> Result<(), String> {
    let base = format!("https://api.github.com/repos/{repo}");
    let info = json(&base, token)?;
    let branch = info["default_branch"]
        .as_str()
        .ok_or("default branch is unknown")?;
    let comparison = json(
        &format!(
            "{base}/compare/{commit}...{}?per_page=1",
            urlencoding::encode(branch)
        ),
        token,
    )?;
    if on_default_branch(&comparison) {
        Ok(())
    } else {
        Err(format!(
            "commit {commit} is not on the default branch of {repo}"
        ))
    }
}
fn on_default_branch(comparison: &serde_json::Value) -> bool {
    matches!(comparison["status"].as_str(), Some("ahead" | "identical"))
}
pub fn match_assets<'a>(
    assets: &'a [serde_json::Value],
    pattern: &str,
) -> Result<&'a serde_json::Value, String> {
    let re = regex_lite::Regex::new(pattern).map_err(|e| e.to_string())?;
    let found: Vec<_> = assets
        .iter()
        .filter(|x| x["name"].as_str().is_some_and(|n| re.is_match(n)))
        .collect();
    if found.len() == 1 {
        Ok(found[0])
    } else {
        Err(format!("pattern matched {} assets", found.len()))
    }
}

/// The newest stable release with a tag of this app, in a repository that has several products.
fn newest_release(releases: &serde_json::Value, tag: &str) -> Result<serde_json::Value, String> {
    let tag = regex_lite::Regex::new(tag).map_err(|e| e.to_string())?;
    let stable = |release: &&serde_json::Value| {
        release["draft"] == false
            && release["prerelease"] == false
            && release["tag_name"]
                .as_str()
                .is_some_and(|t| tag.is_match(t))
    };
    releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(stable)
        // All times are in the same format and in UTC.
        .max_by_key(|release| release["published_at"].as_str())
        .cloned()
        .ok_or_else(|| format!("no stable release has a tag that matches {tag}"))
}

/// The repository of Oxideshelf itself.
const LAUNCHER_REPO: &str = "MemerGamer/oxideshelf";

/// Reads the version of a release that GitHub calls the latest stable one.
/// A draft or a pre-release is never "latest", and a tag that is not a plain version is refused.
pub fn launcher_facts(release: &serde_json::Value) -> Result<LauncherFacts, String> {
    if release["draft"].as_bool().unwrap_or(false)
        || release["prerelease"].as_bool().unwrap_or(false)
    {
        return Err("the latest release is a draft or a pre-release".into());
    }
    let tag = release["tag_name"]
        .as_str()
        .ok_or("the release has no tag")?;
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let parts = version.split('.').collect::<Vec<_>>();
    let plain = parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 9
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p.len() == 1 || !p.starts_with('0'))
        });
    if !plain {
        return Err(format!("the release tag {tag:?} is not a plain version"));
    }
    Ok(LauncherFacts {
        version: version.to_owned(),
        released: release["published_at"].as_str().map(str::to_owned),
    })
}

fn check_launcher(token: Option<&str>) -> Option<LauncherFacts> {
    let url = format!("https://api.github.com/repos/{LAUNCHER_REPO}/releases/latest");
    match json(&url, token).and_then(|v| launcher_facts(&v)) {
        Ok(facts) => Some(facts),
        Err(e) => {
            eprintln!("Newest Oxideshelf release could not be read: {e}");
            None
        }
    }
}

pub fn run(dir: &Path) -> Result<(), String> {
    let mut result = LiveFacts {
        generated_at: chrono::Utc::now().to_rfc3339(),
        ..Default::default()
    };
    let token = std::env::var("GITHUB_TOKEN").ok();
    result.launcher = check_launcher(token.as_deref());
    let mut files = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("toml"))
        .collect::<Vec<_>>();
    files.sort();
    for path in files {
        match parse(&path) {
            Ok(a) => {
                result
                    .apps
                    .insert(a.id.clone(), check(&a, token.as_deref()));
            }
            Err(error) => {
                let id = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string();
                result.apps.insert(
                    id,
                    AppFacts {
                        problems: vec![format!("Catalog validation failed: {error}")],
                        ..Default::default()
                    },
                );
            }
        }
    }
    fs::create_dir_all(".cache").map_err(|e| e.to_string())?;
    fs::write(
        ".cache/live.json",
        serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let n = result
        .apps
        .values()
        .filter(|x| !x.problems.is_empty())
        .count();
    println!("{n} catalog entries need a check");
    Ok(())
}
fn release_asset_fields(
    asset: &serde_json::Value,
    repo: &str,
) -> Result<(String, String, u64, Option<String>), String> {
    let name = asset["name"].as_str().unwrap_or("").to_string();
    let url = asset["browser_download_url"]
        .as_str()
        .unwrap_or("")
        .to_string();
    if !url.starts_with(&format!("https://github.com/{repo}/releases/download/")) {
        return Err(format!(
            "Asset URL for {name} is outside the expected GitHub release path"
        ));
    }
    Ok((
        name,
        url,
        asset["size"].as_u64().unwrap_or(0),
        parse_sha256_digest(asset["digest"].as_str()),
    ))
}

pub fn check_other_systems(
    other_systems: &[OtherSystem],
    assets: &[serde_json::Value],
    repo: &str,
    problems: &mut Vec<String>,
) -> Vec<Option<OtherAssetFact>> {
    let mut out = vec![None; other_systems.len()];
    for (n, o) in other_systems.iter().enumerate() {
        match match_assets(assets, &o.asset) {
            Ok(x) => match release_asset_fields(x, repo) {
                Ok((name, url, size, sha256)) => {
                    out[n] = Some(OtherAssetFact {
                        name,
                        url,
                        size,
                        sha256,
                    });
                }
                Err(msg) => problems.push(msg),
            },
            Err(e) => problems.push(format!("Other system choice {}: {e}", n + 1)),
        }
    }
    out
}

fn check(a: &App, token: Option<&str>) -> AppFacts {
    let mut f = AppFacts {
        installs: vec![None; a.install.len()],
        other_systems: vec![None; a.other_systems.len()],
        ..Default::default()
    };
    let base = format!("https://api.github.com/repos/{}", a.repo);
    match json(&base, token) {
        Ok(v) => {
            if v["archived"].as_bool().unwrap_or(true) {
                f.problems
                    .push("Repository is archived or unavailable".into());
            }
            f.stars = v["stargazers_count"].as_u64();
        }
        Err(e) => f.problems.push(format!("Repository check failed: {e}")),
    }
    if let Ok(v) = json(&format!("{base}/commits?per_page=1"), token) {
        let d = v[0]["commit"]["committer"]["date"]
            .as_str()
            .map(str::to_owned);
        f.last_commit = d.clone();
        if d.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| {
                d.with_timezone(&chrono::Utc) < chrono::Utc::now() - chrono::Duration::days(90)
            })
            .unwrap_or(true)
        {
            f.problems
                .push("No commit found in the last 90 days".into());
        }
    } else {
        f.problems.push("Latest commit could not be read".into());
    }
    if let Some(media) = &a.media {
        if let Err(e) = check_commit_origin(&a.repo, &media.commit, token) {
            f.problems.push(format!("Picture commit: {e}"));
        }
    }
    let rel = match &a.release_tag {
        None => json(&format!("{base}/releases/latest"), token),
        Some(tag) => json(&format!("{base}/releases?per_page=100"), token)
            .and_then(|releases| newest_release(&releases, tag)),
    };
    let mut assets = vec![];
    match rel {
        Ok(v) => {
            f.version = v["tag_name"].as_str().map(str::to_owned);
            f.released = v["published_at"].as_str().map(str::to_owned);
            assets = v["assets"].as_array().cloned().unwrap_or_default();
        }
        Err(e) => f
            .problems
            .push(format!("Latest stable release could not be read: {e}")),
    }
    for (n, i) in a.install.iter().enumerate() {
        match i.kind {
            InstallKind::Aur => {
                let name = i.package.as_deref().unwrap_or("");
                let url = format!(
                    "https://aur.archlinux.org/rpc/v5/info/{}",
                    urlencoding::encode(name)
                );
                match json(&url, None) {
                    Ok(v) if v["results"].as_array().is_some_and(|x| !x.is_empty()) => {}
                    _ => f.problems.push(format!("AUR package {name} was not found")),
                }
            }
            InstallKind::Flathub => {
                let name = i.package.as_deref().unwrap_or("");
                let url = format!(
                    "https://flathub.org/api/v2/appstream/{}",
                    urlencoding::encode(name)
                );
                if req(&url, None).is_err() {
                    f.problems.push(format!("Flathub app {name} was not found"));
                }
            }
            _ => {
                if let Some(pattern) = &i.asset {
                    match match_assets(&assets, pattern) {
                        Ok(x) => match release_asset_fields(x, &a.repo) {
                            Ok((name, url, size, sha256)) => {
                                let checksum = [("sha256", ".sha256"), ("sha512", ".sha512sum")]
                                    .iter()
                                    .find_map(|(algorithm, suffix)| {
                                        assets
                                            .iter()
                                            .find(|asset| {
                                                asset["name"].as_str()
                                                    == Some(&format!("{name}{suffix}"))
                                            })
                                            .and_then(|asset| {
                                                let sidecar_url = asset["browser_download_url"]
                                                    .as_str()
                                                    .unwrap_or("");
                                                sidecar_url
                                                    .starts_with(&format!(
                                                        "https://github.com/{}/releases/download/",
                                                        a.repo
                                                    ))
                                                    .then(|| ChecksumFact {
                                                        name: asset["name"]
                                                            .as_str()
                                                            .unwrap_or("")
                                                            .to_string(),
                                                        url: sidecar_url.to_string(),
                                                        algorithm: (*algorithm).to_string(),
                                                    })
                                            })
                                    });
                                f.installs[n] = Some(AssetFact {
                                    name,
                                    url,
                                    size,
                                    sha256,
                                    checksum,
                                });
                            }
                            Err(msg) => f.problems.push(msg),
                        },
                        Err(e) => f.problems.push(format!("Install choice {}: {e}", n + 1)),
                    }
                }
            }
        }
    }
    f.other_systems = check_other_systems(&a.other_systems, &assets, &a.repo, &mut f.problems);
    if let Some(sum) = &a.verify.checksums {
        if let Some(asset) = assets.iter().find(|x| x["name"].as_str() == Some(sum)) {
            let url = asset["browser_download_url"].as_str().unwrap_or("");
            if url.starts_with(&format!("https://github.com/{}/releases/download/", a.repo)) {
                f.checksum_file = Some(ChecksumFact {
                    name: sum.clone(),
                    url: url.into(),
                    algorithm: checksum_algorithm(sum).into(),
                });
            } else {
                f.problems.push(format!(
                    "Checksum file {sum} has an unexpected download URL"
                ));
            }
        } else {
            f.problems.push(format!(
                "Checksum file {sum} is missing from latest release"
            ));
        }
    }
    f
}
pub fn checksum_algorithm(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("sha512") || n.ends_with(".sha512sum") {
        "sha512"
    } else {
        "sha256"
    }
}
pub fn parse_sha256_digest(value: Option<&str>) -> Option<String> {
    let digest = value?.strip_prefix("sha256:")?;
    (digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then(|| digest.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn asset_count_zero_one_two() {
        let a = vec![
            serde_json::json!({"name":"pkg-1.AppImage"}),
            serde_json::json!({"name":"pkg-2.AppImage"}),
        ];
        assert!(match_assets(&a, "^missing$").is_err());
        assert_eq!(
            match_assets(&a, "^pkg-1\\.AppImage$").unwrap()["name"],
            "pkg-1.AppImage"
        );
        assert!(match_assets(&a, "^pkg-[0-9]+\\.AppImage$").is_err());
    }
    #[test]
    fn a_release_of_another_product_in_the_repository_is_not_the_newest() {
        let release = |tag: &str, day: u32, prerelease: bool| {
            json!({"tag_name": tag, "draft": false, "prerelease": prerelease,
                "published_at": format!("2026-12-{day:02}T00:00:00Z")})
        };
        let all = json!([
            release("backend-v0.9.0", 20, false),
            release("native-v0.7.0-rc1", 19, true),
            release("native-v0.6.3", 10, false),
            release("native-v0.6.4", 12, false),
            release("runtime-native-v1", 21, false),
        ]);
        let newest = newest_release(&all, "^native-v").unwrap();
        assert_eq!(newest["tag_name"], "native-v0.6.4");
        assert!(newest_release(&all, "^launcher-v").is_err());
        assert!(newest_release(&json!({}), "^native-v").is_err());
    }
    #[test]
    fn picture_commit_must_be_on_default_branch() {
        for (status, ok) in [
            ("ahead", true),
            ("identical", true),
            ("behind", false),
            ("diverged", false),
        ] {
            assert_eq!(
                on_default_branch(&serde_json::json!({ "status": status })),
                ok
            );
        }
        assert!(!on_default_branch(&serde_json::json!({})));
    }
    #[test]
    fn validates_github_sha256_digest() {
        let valid = format!("sha256:{}", "a".repeat(64));
        assert_eq!(parse_sha256_digest(Some(&valid)), Some("a".repeat(64)));
        assert!(parse_sha256_digest(None).is_none());
        assert!(parse_sha256_digest(Some("sha256:AA")).is_none());
        assert!(parse_sha256_digest(Some("sha512:abcd")).is_none());
    }
    #[test]
    fn checks_other_systems_preserving_order_and_reporting_problems() {
        use oxideshelf_catalog::{OtherArch, System};
        let specs = vec![
            OtherSystem {
                system: System::Macos,
                arch: OtherArch::Universal,
                asset: "^app-1\\.0\\.dmg$".into(),
            },
            OtherSystem {
                system: System::Windows,
                arch: OtherArch::X86_64,
                asset: "^missing\\.msi$".into(),
            },
            OtherSystem {
                system: System::Windows,
                arch: OtherArch::Aarch64,
                asset: "^app-1\\.0-arm64\\.(msi|zip)$".into(),
            },
            OtherSystem {
                system: System::Macos,
                arch: OtherArch::Aarch64,
                asset: "^app-1\\.0-bad\\.dmg$".into(),
            },
        ];
        let digest = format!("sha256:{}", "b".repeat(64));
        let assets = vec![
            serde_json::json!({
                "name": "app-1.0.dmg",
                "browser_download_url": "https://github.com/owner/app/releases/download/v1.0/app-1.0.dmg",
                "size": 100,
                "digest": digest,
            }),
            serde_json::json!({
                "name": "app-1.0-arm64.msi",
                "browser_download_url": "https://github.com/owner/app/releases/download/v1.0/app-1.0-arm64.msi",
                "size": 200,
            }),
            serde_json::json!({
                "name": "app-1.0-arm64.zip",
                "browser_download_url": "https://github.com/owner/app/releases/download/v1.0/app-1.0-arm64.zip",
                "size": 300,
            }),
            serde_json::json!({
                "name": "app-1.0-bad.dmg",
                "browser_download_url": "https://evil.example/app-1.0-bad.dmg",
                "size": 400,
            }),
        ];
        let mut problems = Vec::new();
        let facts = check_other_systems(&specs, &assets, "owner/app", &mut problems);
        assert_eq!(facts.len(), 4);
        assert_eq!(
            facts[0].as_ref().unwrap(),
            &OtherAssetFact {
                name: "app-1.0.dmg".into(),
                url: "https://github.com/owner/app/releases/download/v1.0/app-1.0.dmg".into(),
                size: 100,
                sha256: Some("b".repeat(64)),
            }
        );
        assert!(facts[1].is_none());
        assert!(facts[2].is_none());
        assert!(facts[3].is_none());
        assert_eq!(problems.len(), 3);
        assert!(problems[0].contains("Other system choice 2"));
        assert!(problems[1].contains("Other system choice 3"));
        assert!(problems[2].contains("outside the expected GitHub release path"));
    }

    #[test]
    fn latest_release_gives_a_version_without_the_v() {
        let facts = launcher_facts(&json!({
            "tag_name": "v0.1.1",
            "published_at": "2026-12-18T00:00:00Z",
            "draft": false,
            "prerelease": false
        }))
        .unwrap();
        assert_eq!(facts.version, "0.1.1");
        assert_eq!(facts.released.as_deref(), Some("2026-12-18T00:00:00Z"));
        assert_eq!(
            launcher_facts(&json!({"tag_name": "0.2.0"}))
                .unwrap()
                .version,
            "0.2.0"
        );
    }

    #[test]
    fn drafts_pre_releases_and_odd_tags_are_not_published_as_the_newest_version() {
        for release in [
            json!({"tag_name": "v0.2.0", "prerelease": true}),
            json!({"tag_name": "v0.2.0", "draft": true}),
            json!({"tag_name": "v0.2.0-rc.1"}),
            json!({"tag_name": "nightly"}),
            json!({"tag_name": "v1.2"}),
            json!({"tag_name": "v01.2.3"}),
            json!({"tag_name": "v../../1.2.3"}),
            json!({}),
        ] {
            assert!(launcher_facts(&release).is_err(), "{release}");
        }
    }
}
