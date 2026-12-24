//! The program uses `regex-lite`, which is much smaller than `regex`. Every pattern in the catalog
//! must give the same answer in both, for the real file names and for names that are almost right.
use oxideshelf_catalog::{read_dir, App};
use std::{collections::BTreeSet, path::Path};

/// Every pattern in `catalog/`.
fn patterns(apps: &[App]) -> BTreeSet<String> {
    apps.iter()
        .flat_map(|app| {
            let installs = app.install.iter().filter_map(|i| i.asset.clone());
            let others = app.other_systems.iter().map(|o| o.asset.clone());
            installs.chain(others).chain(app.release_tag.clone())
        })
        .collect()
}

/// The release files and versions in the built-in catalog.
fn real_names() -> BTreeSet<String> {
    let text = std::fs::read_to_string("../core/assets/catalog.json").unwrap();
    let catalog: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut names = BTreeSet::new();
    for app in catalog["apps"].as_array().unwrap() {
        let live = &app["live"];
        names.extend(live["version"].as_str().map(str::to_owned));
        for files in ["installs", "other_systems"] {
            for file in live[files].as_array().into_iter().flatten() {
                names.extend(file["name"].as_str().map(str::to_owned));
            }
        }
    }
    names
}

/// Names that differ from `name` in one place.
fn near_misses(name: &str) -> Vec<String> {
    let mut out = vec![
        String::new(),
        name.to_uppercase(),
        name.to_lowercase(),
        format!("{name}{name}"),
        format!("{name}\n{name}"),
    ];
    let places = name.char_indices().map(|(at, c)| (at, at + c.len_utf8()));
    for (start, end) in places {
        out.push(format!("{}{}", &name[..start], &name[end..]));
        // Two digits that are not ASCII, and signs that have a meaning in a pattern.
        for other in [
            "x", "7", ".", "-", "_", "/", "\n", "\r", "٣", "７", "é", "$", "\0",
        ] {
            out.push(format!("{}{other}{}", &name[..start], &name[end..]));
            out.push(format!("{}{other}{}", &name[..start], &name[start..]));
        }
    }
    for end in ["\n", "\r\n", " ", ".sig", ".sha256", "é"] {
        out.push(format!("{name}{end}"));
        out.push(format!("{end}{name}"));
    }
    out
}

#[test]
fn both_engines_agree_on_every_catalog_pattern() {
    let patterns = patterns(&read_dir(Path::new("../../catalog")).unwrap());
    let names = real_names();
    assert!(patterns.len() > 100 && names.len() > 100);
    let mut compared = 0_u32;
    for pattern in &patterns {
        let small = regex_lite::Regex::new(pattern).unwrap();
        let full = regex::Regex::new(pattern).unwrap();
        let mut compare = |name: &str| {
            assert_eq!(
                small.is_match(name),
                full.is_match(name),
                "{pattern} {name:?}"
            );
            compared += 1;
        };
        names.iter().for_each(|name| compare(name));
        // The names of this pattern, each with one change.
        for name in names.iter().filter(|name| full.is_match(name)) {
            near_misses(name).iter().for_each(|name| compare(name));
        }
    }
    println!("{} patterns, {compared} comparisons", patterns.len());
    assert!(compared > 100_000, "only {compared} comparisons");
}

#[test]
fn patterns_that_the_small_engine_does_not_know_are_refused() {
    for pattern in [
        r"^a\p{L}$",
        "^[a-z&&b]$",
        "^[a-z--b]$",
        "^(?=a)a$",
        "^(a$",
        "^a{2,1}$",
    ] {
        assert!(regex_lite::Regex::new(pattern).is_err(), "{pattern}");
    }
}
