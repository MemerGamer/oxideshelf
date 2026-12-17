use oxideshelf_catalog::{parse, App, InstallKind};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, time::Duration};
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveFacts {
    pub generated_at: String,
    pub apps: BTreeMap<String, AppFacts>,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChecksumFact {
    pub name: String,
    pub url: String,
    pub algorithm: String,
}
fn req(url: &str, token: Option<&str>) -> Result<ureq::Response, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent("oxideshelf-check/0.1")
        .build();
    let mut last = String::new();
    for attempt in 0..2 {
        let mut r = agent.get(url);
        if let Some(t) = token {
            r = r.set("Authorization", &format!("Bearer {t}"));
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
    req(url, t)?.into_json().map_err(|e| e.to_string())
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
    let re = regex::Regex::new(pattern).map_err(|e| e.to_string())?;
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

pub fn run(dir: &Path) -> Result<(), String> {
    let mut result = LiveFacts {
        generated_at: chrono::Utc::now().to_rfc3339(),
        ..Default::default()
    };
    let token = std::env::var("GITHUB_TOKEN").ok();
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
fn check(a: &App, token: Option<&str>) -> AppFacts {
    let mut f = AppFacts {
        installs: vec![None; a.install.len()],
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
    let rel = json(&format!("{base}/releases/latest"), token);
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
                        Ok(x) => {
                            let name = x["name"].as_str().unwrap_or("").to_string();
                            let url = x["browser_download_url"].as_str().unwrap_or("").to_string();
                            if !url.starts_with(&format!(
                                "https://github.com/{}/releases/download/",
                                a.repo
                            )) {
                                f.problems.push(format!("Asset URL for {name} is outside the expected GitHub release path"));
                            } else {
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
                                    size: x["size"].as_u64().unwrap_or(0),
                                    sha256: parse_sha256_digest(x["digest"].as_str()),
                                    checksum,
                                });
                            }
                        }
                        Err(e) => f.problems.push(format!("Install choice {}: {e}", n + 1)),
                    }
                }
            }
        }
    }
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
}
