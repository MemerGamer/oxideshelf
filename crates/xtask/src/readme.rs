//! Keeps the app table in the README in step with the catalog.
use oxideshelf_catalog::{App, System};
use std::path::Path;

const README: &str = "README.md";
const START: &str = "<!-- apps:start (written by `cargo run -p xtask -- readme`) -->\n";
const END: &str = "<!-- apps:end -->";
const SITE: &str = "https://memergamer.github.io/oxideshelf";

pub fn write(dir: &Path) -> Result<(), String> {
    let apps = oxideshelf_catalog::read_dir(dir)?;
    let text = read()?;
    let updated = with_table(&text, &table(&apps))?;
    std::fs::write(README, updated).map_err(|e| format!("could not write {README}: {e}"))?;
    println!("README app table written");
    Ok(())
}

pub fn check(apps: &[App]) -> Result<(), String> {
    let text = read()?;
    if with_table(&text, &table(apps))? == text {
        Ok(())
    } else {
        Err("the README app table is out of date: run `cargo run -p xtask -- readme`".into())
    }
}

fn read() -> Result<String, String> {
    std::fs::read_to_string(README).map_err(|e| format!("could not read {README}: {e}"))
}

fn with_table(text: &str, table: &str) -> Result<String, String> {
    let (before, rest) = text
        .split_once(START)
        .ok_or("the README has no start marker for the app table")?;
    let (_, after) = rest
        .split_once(END)
        .ok_or("the README has no end marker for the app table")?;
    Ok(format!("{before}{START}{table}{END}{after}"))
}

fn table(apps: &[App]) -> String {
    let mut rows: Vec<&App> = apps.iter().collect();
    rows.sort_by_key(|a| (a.replaces.join(", "), a.name.to_lowercase()));
    let mut out = String::from(
        "| | App | Replaces | Status | Linux | macOS | Windows |\n\
         |:-:|---|---|---|:-:|:-:|:-:|\n",
    );
    for app in rows {
        let page = format!("{SITE}/apps/{}.html", app.id);
        let icon = if app.media.as_ref().is_some_and(|m| m.icon.is_some()) {
            format!(
                "<a href=\"{page}\"><img src=\"{SITE}/media/{}/icon-192.png\" width=\"32\" height=\"32\" alt=\"\"></a>",
                app.id
            )
        } else {
            String::new()
        };
        let runs_on = |system| {
            if app.other_systems.iter().any(|o| o.system == system) {
                "✓"
            } else {
                ""
            }
        };
        out.push_str(&format!(
            "| {icon} | [**{}**](https://github.com/{}) | {} | [{}]({page}) | ✓ | {} | {} |\n",
            cell(&app.name),
            app.repo,
            cell(&app.replaces.join(", ")),
            app.status.label(),
            runs_on(System::Macos),
            runs_on(System::Windows),
        ));
    }
    out
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_table() {
        let text = format!("top\n{START}old\n{END}\nbottom\n");
        let new = with_table(&text, "new\n").unwrap();
        assert_eq!(new, format!("top\n{START}new\n{END}\nbottom\n"));
        assert_eq!(with_table(&new, "new\n").unwrap(), new);
    }

    #[test]
    fn missing_markers_are_an_error() {
        assert!(with_table("no table here", "x").is_err());
    }
}
