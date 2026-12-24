//! The catalog that is built into the launcher: what it must hold before it may be written, and
//! before a release.
use chrono::{DateTime, Duration, Utc};
use oxideshelf_catalog::{read_dir, App};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub const CATALOG: &str = "crates/core/assets/catalog.json";
pub const ICONS: &str = "crates/core/assets/icons.bin";
/// The oldest built-in catalog that a release may have.
const MAX_AGE_DAYS: i64 = 7;

/// `check-snapshot`: whether the built-in catalog is good enough for a release today.
pub fn run(dir: &Path) -> Result<(), String> {
    let bytes = std::fs::read(CATALOG).map_err(|e| format!("could not read {CATALOG}: {e}"))?;
    let catalog =
        serde_json::from_slice(&bytes).map_err(|e| format!("{CATALOG} is not valid: {e}"))?;
    let mut problems = missing_facts(&catalog);
    problems.extend(outdated(&catalog, &read_dir(dir)?, Utc::now()));
    if problems.is_empty() {
        println!("The built-in catalog is ready for a release");
        return Ok(());
    }
    Err(format!(
        "The built-in catalog is not ready for a release:\n{}\nRefresh it with: cargo run -p xtask -- snapshot",
        list(&problems)
    ))
}

pub fn list(problems: &[String]) -> String {
    problems
        .iter()
        .map(|problem| format!("- {problem}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The catalog as it is stored in the program: without spaces, one app on a line, so that it is a
/// third smaller and a change still shows which apps it touches.
pub fn compact(catalog: &Value) -> String {
    let mut head = catalog.clone();
    let Some(root) = head.as_object_mut() else {
        return catalog.to_string();
    };
    root.remove("apps");
    let head = head.to_string();
    let apps = rows(catalog)
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{},\"apps\":[\n{apps}\n]}}\n",
        head.strip_suffix('}').unwrap_or(&head)
    )
}

/// Everything that a first start without a network would miss. This looks only at the catalog
/// itself, so the answer changes only when the file changes.
pub fn missing_facts(catalog: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let mut files = BTreeMap::from([("linux", 0), ("macos", 0), ("windows", 0)]);
    for row in rows(catalog) {
        let id = id(row);
        if row["live"]["version"].as_str().is_none() {
            problems.push(format!("{id}: the release version is missing"));
        }
        if row["catalog"]["media"]["icon"].is_string() && !row["live"]["media"]["icon"].is_object()
        {
            problems.push(format!("{id}: the icon is missing"));
        }
        for (choices, facts) in [("install", "installs"), ("other_systems", "other_systems")] {
            for (n, choice) in rows_of(&row["catalog"][choices]).iter().enumerate() {
                // AUR and Flathub choices name a package, not a release file.
                if !choice["asset"].is_string() {
                    continue;
                }
                let system = choice["system"].as_str().unwrap_or("linux");
                let fact = &row["live"][facts][n];
                if fact["url"].is_string() && fact["size"].as_u64().is_some_and(|size| size > 0) {
                    *files.entry(system).or_default() += 1;
                } else {
                    problems.push(format!(
                        "{id}: the file for {system} ({}) is missing",
                        choice["arch"].as_str().unwrap_or("unknown processor")
                    ));
                }
            }
        }
    }
    for (system, count) in files {
        if count == 0 {
            problems.push(format!("no app has a file for {system}"));
        }
    }
    problems
}

/// Differences from `catalog/`, and the age. Only a release needs these to be right.
fn outdated(catalog: &Value, apps: &[App], now: DateTime<Utc>) -> Vec<String> {
    let mut problems = Vec::new();
    match catalog["generated_at"]
        .as_str()
        .and_then(|time| DateTime::parse_from_rfc3339(time).ok())
    {
        None => problems.push("the time when it was made is missing".into()),
        Some(time) => {
            let age = now.signed_duration_since(time);
            if age > Duration::days(MAX_AGE_DAYS) {
                problems.push(format!(
                    "it is {} days old; the limit is {MAX_AGE_DAYS} days",
                    age.num_days()
                ));
            }
            // A launcher keeps the newer of the built-in and the downloaded catalog.
            if age < Duration::hours(-1) {
                problems.push("it was made in the future; check the clock".into());
            }
        }
    }
    let mut built_in = rows(catalog)
        .iter()
        .map(|row| (id(row), &row["catalog"]))
        .collect::<BTreeMap<_, _>>();
    for app in apps {
        match built_in.remove(app.id.as_str()) {
            None => problems.push(format!("{}: the app is missing", app.id)),
            Some(entry) if *entry != serde_json::json!(app) => problems.push(format!(
                "{}: the entry differs from catalog/{}.toml",
                app.id, app.id
            )),
            Some(_) => {}
        }
    }
    problems.extend(
        built_in
            .into_keys()
            .map(|id| format!("{id}: the app is no longer in the catalog")),
    );
    problems
}

fn rows(catalog: &Value) -> &[Value] {
    rows_of(&catalog["apps"])
}
fn rows_of(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn id(row: &Value) -> &str {
    row["catalog"]["id"].as_str().unwrap_or("an app without id")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MADE: &str = "2026-12-17T12:00:00Z";

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }
    fn apps() -> Vec<App> {
        read_dir(Path::new("../../fixtures/catalog"))
            .unwrap()
            .into_iter()
            .filter(|app| app.id == "sample")
            .collect()
    }
    /// The sample app with one file for each system.
    fn complete() -> (Value, Vec<App>) {
        let mut apps = apps();
        let mut entry = json!(apps[0]);
        entry["media"] = Value::Null;
        entry["install"] = json!([
            {"kind": "appimage", "arch": "x86_64", "asset": "^sample$", "package": null},
            {"kind": "aur", "arch": "x86_64", "asset": null, "package": "sample"}
        ]);
        entry["other_systems"] = json!([
            {"system": "macos", "arch": "universal", "asset": "^sample\\.dmg$"},
            {"system": "windows", "arch": "x86_64", "asset": "^sample\\.zip$"}
        ]);
        apps[0] = serde_json::from_value(entry.clone()).unwrap();
        let fact = json!({"name": "sample", "url": "https://github.com/example/sample", "size": 1});
        let catalog = json!({
            "schema_version": 1,
            "generated_at": MADE,
            "apps": [{"catalog": entry, "live": {
                "version": "v1",
                "installs": [fact, null],
                "other_systems": [fact, fact]
            }}]
        });
        (catalog, apps)
    }

    #[test]
    fn the_catalog_in_the_launcher_has_the_facts_for_every_listed_file() {
        let text = std::fs::read_to_string(Path::new("../..").join(CATALOG)).unwrap();
        let catalog = serde_json::from_str(&text).unwrap();
        assert_eq!(missing_facts(&catalog), Vec::<String>::new());
        // Every byte of it is in the program, which has a size limit. Git may change line ends.
        assert!(text.replace("\r\n", "\n") == compact(&catalog));
    }

    #[test]
    fn the_stored_form_holds_the_same_catalog() {
        let (mut catalog, _) = complete();
        let second = catalog["apps"][0].clone();
        catalog["apps"].as_array_mut().unwrap().push(second);
        let text = compact(&catalog);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), catalog);
        assert_eq!(text.lines().count(), 4);
    }

    #[test]
    fn a_complete_and_new_catalog_has_no_problems() {
        let (catalog, apps) = complete();
        assert!(missing_facts(&catalog).is_empty());
        assert!(outdated(&catalog, &apps, at("2026-12-24T11:00:00Z")).is_empty());
    }

    #[test]
    fn a_missing_file_version_or_icon_is_named() {
        let (mut catalog, _) = complete();
        let row = &mut catalog["apps"][0];
        row["live"]["version"] = Value::Null;
        row["live"]["installs"][0] = Value::Null;
        row["live"]["other_systems"][1] = Value::Null;
        row["catalog"]["media"] = json!({"icon": "icon.png"});
        assert_eq!(
            missing_facts(&catalog),
            [
                "sample: the release version is missing",
                "sample: the icon is missing",
                "sample: the file for linux (x86_64) is missing",
                "sample: the file for windows (x86_64) is missing",
                "no app has a file for linux",
                "no app has a file for windows",
            ]
        );
    }

    #[test]
    fn a_catalog_from_before_the_other_systems_is_refused() {
        let (mut catalog, apps) = complete();
        let row = &mut catalog["apps"][0];
        row["catalog"]["other_systems"] = json!([]);
        row["live"].as_object_mut().unwrap().remove("other_systems");
        assert_eq!(
            missing_facts(&catalog),
            [
                "no app has a file for macos",
                "no app has a file for windows"
            ]
        );
        assert_eq!(
            outdated(&catalog, &apps, at(MADE)),
            ["sample: the entry differs from catalog/sample.toml"]
        );
        assert_eq!(missing_facts(&json!({})).len(), 3);
    }

    #[test]
    fn an_old_or_future_catalog_is_refused_for_a_release() {
        let (catalog, apps) = complete();
        let problems = |now| outdated(&catalog, &apps, at(now));
        assert_eq!(
            problems("2026-12-25T13:00:00Z"),
            ["it is 8 days old; the limit is 7 days"]
        );
        assert!(problems("2026-12-17T10:00:00Z")[0].contains("future"));
        // Time alone never changes the answer of the check that pull requests run.
        assert!(missing_facts(&catalog).is_empty());
    }

    #[test]
    fn added_and_removed_apps_are_named() {
        let (catalog, mut apps) = complete();
        assert_eq!(
            outdated(&catalog, &[], at(MADE)),
            ["sample: the app is no longer in the catalog"]
        );
        apps.push(App {
            id: "other".into(),
            ..apps[0].clone()
        });
        assert_eq!(
            outdated(&catalog, &apps, at(MADE)),
            ["other: the app is missing"]
        );
    }
}
