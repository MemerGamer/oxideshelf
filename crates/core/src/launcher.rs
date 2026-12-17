//! The newest published version of Oxideshelf itself.
//!
//! It comes with the catalog data, so it needs no request of its own. This module only reads and
//! compares. It never downloads, installs or replaces anything.

use serde_json::Value;
use std::cmp::Ordering;

/// Where the releases of Oxideshelf are published.
const RELEASE_PAGE: &str = "https://github.com/MemerGamer/oxideshelf/releases/tag/v";

/// The newest stable release named in the catalog data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LauncherRelease {
    /// Version without a leading `v`, for example `0.1.1`.
    pub version: String,
    /// The release page on GitHub. Built here from the version, never taken from the catalog.
    pub url: String,
}

impl LauncherRelease {
    pub fn new(version: &str) -> Option<Self> {
        let parsed = Version::parse(version)?;
        Some(Self {
            url: format!("{RELEASE_PAGE}{}", parsed.text),
            version: parsed.text,
        })
    }
}

/// Reads the optional `launcher` object of the catalog export.
/// A missing, malformed or unusable object means "no news", never an error: an older catalog has
/// no such object, and a newer one may carry more than this launcher knows.
pub(crate) fn from_catalog(root: &Value) -> Option<LauncherRelease> {
    LauncherRelease::new(root.get("launcher")?.get("version")?.as_str()?)
}

/// True when `latest` is a version the person should be told about while running `running`.
/// A pre-release is only offered to someone who already runs a pre-release.
pub fn is_update(running: &str, latest: &str) -> bool {
    let (Some(running), Some(latest)) = (Version::parse(running), Version::parse(latest)) else {
        return false;
    };
    if latest.pre.is_some() && running.pre.is_none() {
        return false;
    }
    latest.cmp(&running) == Ordering::Greater
}

/// Semantic version order. `None` when either text is not a version.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    Some(Version::parse(a)?.cmp(&Version::parse(b)?))
}

#[derive(Debug, PartialEq, Eq)]
struct Version {
    /// Normal form: no leading `v`, no build metadata.
    text: String,
    core: [u64; 3],
    pre: Option<Vec<Ident>>,
}

#[derive(Debug, PartialEq, Eq)]
enum Ident {
    /// Digits only, without leading zeros.
    Number(String),
    Text(String),
}

impl Version {
    /// `MAJOR.MINOR.PATCH`, then optionally `-pre.release` and `+build`, with one optional `v`.
    fn parse(text: &str) -> Option<Self> {
        let text = text.strip_prefix('v').unwrap_or(text);
        if text.len() > 64 {
            return None;
        }
        let (rest, _build) = match text.split_once('+') {
            Some((rest, build)) => (rest, Some(valid_idents(build, false)?)),
            None => (text, None),
        };
        let (numbers, pre) = match rest.split_once('-') {
            Some((numbers, pre)) => (numbers, Some(valid_idents(pre, true)?)),
            None => (rest, None),
        };
        let mut parts = numbers.split('.');
        let mut core = [0u64; 3];
        for slot in &mut core {
            *slot = number(parts.next()?)?;
        }
        if parts.next().is_some() {
            return None;
        }
        let text = match text.split_once('+') {
            Some((without_build, _)) => without_build.to_owned(),
            None => text.to_owned(),
        };
        Some(Self { text, core, pre })
    }
}

fn number(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse().ok()
}

/// Dot separated identifiers of `[0-9A-Za-z-]`. Numbers in a pre-release have no leading zeros.
fn valid_idents(text: &str, pre_release: bool) -> Option<Vec<Ident>> {
    text.split('.')
        .map(|part| {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                return None;
            }
            if part.bytes().all(|b| b.is_ascii_digit()) {
                if pre_release && part.len() > 1 && part.starts_with('0') {
                    return None;
                }
                Some(Ident::Number(part.to_owned()))
            } else {
                Some(Ident::Text(part.to_owned()))
            }
        })
        .collect()
}

impl Ord for Ident {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            // Longer digit strings are larger, so no number can overflow.
            (Self::Number(a), Self::Number(b)) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
            (Self::Number(_), Self::Text(_)) => Ordering::Less,
            (Self::Text(_), Self::Number(_)) => Ordering::Greater,
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
        }
    }
}
impl PartialOrd for Ident {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}
impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn newer_stable_version_is_an_update() {
        assert!(is_update("0.1.0", "0.1.1"));
        assert!(is_update("0.1.9", "0.2.0"));
        assert!(is_update("0.9.9", "1.0.0"));
        assert!(is_update("1.2.3", "v1.2.4"));
    }

    #[test]
    fn compare_is_numeric_not_textual() {
        assert!(is_update("0.9.0", "0.10.0"));
        assert!(is_update("1.1.9", "1.1.10"));
        assert!(!is_update("0.10.0", "0.9.0"));
        assert_eq!(compare("2.0.0", "10.0.0"), Some(Ordering::Less));
    }

    #[test]
    fn same_or_older_version_is_no_update() {
        assert!(!is_update("0.1.1", "0.1.1"));
        assert!(!is_update("0.1.1", "v0.1.1"));
        assert!(!is_update("0.2.0", "0.1.9"));
        assert!(!is_update("1.0.0", "0.9.9"));
    }

    #[test]
    fn build_metadata_is_ignored() {
        assert!(!is_update("0.1.1+abc", "0.1.1+def"));
        assert_eq!(compare("0.1.1+a", "0.1.1"), Some(Ordering::Equal));
        assert_eq!(LauncherRelease::new("0.1.1+abc").unwrap().version, "0.1.1");
    }

    #[test]
    fn pre_release_is_ignored_by_a_stable_launcher() {
        assert!(!is_update("0.1.0", "0.2.0-rc.1"));
        assert!(!is_update("0.1.0", "0.1.1-beta"));
        assert!(!is_update("1.0.0", "2.0.0-alpha.1"));
    }

    #[test]
    fn pre_release_launcher_is_told_about_newer_versions_of_every_kind() {
        assert!(is_update("0.2.0-rc.1", "0.2.0-rc.2"));
        assert!(is_update("0.2.0-rc.1", "0.2.0"));
        assert!(is_update("0.2.0-rc.1", "0.3.0"));
        assert!(!is_update("0.2.0-rc.2", "0.2.0-rc.1"));
        assert!(!is_update("0.2.0-rc.1", "0.2.0-rc.1"));
        assert!(!is_update("0.2.0-rc.1", "0.1.9"));
    }

    #[test]
    fn pre_release_order_follows_the_semver_rules() {
        // The example chain of the semver specification, in order.
        let chain = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for pair in chain.windows(2) {
            assert_eq!(compare(pair[0], pair[1]), Some(Ordering::Less), "{pair:?}");
            assert_eq!(
                compare(pair[1], pair[0]),
                Some(Ordering::Greater),
                "{pair:?}"
            );
        }
    }

    #[test]
    fn very_long_numbers_do_not_overflow() {
        let big = "1.0.0-rc.99999999999999999999999999";
        let bigger = "1.0.0-rc.100000000000000000000000000";
        assert_eq!(compare(big, bigger), Some(Ordering::Less));
    }

    #[test]
    fn texts_that_are_not_versions_never_compare() {
        for bad in [
            "",
            "v",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.x",
            "latest",
            "1.2.3-",
            "1.2.3-01",
            "1.2.3-a..b",
            "1.2.3+",
            "1.2.3 ",
            " 1.2.3",
            "1.2.3-é",
            "vv1.2.3",
            "99999999999999999999.0.0",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad:?}");
            assert!(!is_update("0.1.0", bad), "{bad:?}");
            assert!(!is_update(bad, "9.9.9"), "{bad:?}");
            assert_eq!(compare(bad, "1.0.0"), None, "{bad:?}");
        }
    }

    #[test]
    fn release_page_is_built_from_the_version_only() {
        let release = LauncherRelease::new("v0.1.1").unwrap();
        assert_eq!(release.version, "0.1.1");
        assert_eq!(
            release.url,
            "https://github.com/MemerGamer/oxideshelf/releases/tag/v0.1.1"
        );
        let root = json!({"launcher": {
            "version": "0.1.1",
            "url": "https://evil.example/download",
            "released": "2026-12-18T00:00:00Z"
        }});
        assert_eq!(from_catalog(&root).unwrap().url, release.url);
    }

    #[test]
    fn old_catalog_without_the_object_gives_no_release() {
        assert_eq!(
            from_catalog(&json!({"schema_version": 1, "apps": []})),
            None
        );
    }

    #[test]
    fn unusable_launcher_objects_give_no_release() {
        for root in [
            json!({"launcher": null}),
            json!({"launcher": "0.1.1"}),
            json!({"launcher": {}}),
            json!({"launcher": {"version": 11}}),
            json!({"launcher": {"version": "soon"}}),
            json!({"launcher": {"version": "1.2"}}),
            json!({"launcher": {"version": "../../x"}}),
        ] {
            assert_eq!(from_catalog(&root), None, "{root}");
        }
    }

    #[test]
    fn unknown_fields_in_the_launcher_object_are_ignored() {
        let root = json!({"launcher": {"version": "0.3.0", "channel": "stable", "notes": [1, 2]}});
        assert_eq!(from_catalog(&root).unwrap().version, "0.3.0");
    }
}
