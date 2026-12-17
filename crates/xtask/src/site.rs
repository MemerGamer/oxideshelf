use crate::live::{checksum_algorithm, AppFacts, LiveFacts};
use oxideshelf_catalog::{read_dir, App, InstallKind, Signature};
use std::{collections::BTreeMap, fs, path::Path};
const CSS: &str = include_str!("../../../site/assets/site.css");
const JS: &str = include_str!("../../../site/assets/site.js");
const ICON: &str = include_str!("../../../site/assets/shelf.svg");
fn e(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn shquote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
fn dt(s: Option<&str>) -> String {
    s.and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok())
        .map(|x| x.format("%-d %B %Y").to_string())
        .unwrap_or_else(|| "Not available".into())
}
fn display_name(a: &App) -> String {
    let owner = a.repo.split('/').next().unwrap_or(&a.repo);
    if a.name.to_lowercase().contains(&owner.to_lowercase()) {
        a.name.clone()
    } else {
        format!("{} · {}", a.name, owner)
    }
}
fn shell(title: &str, desc: &str, body: &str) -> String {
    format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><meta name=\"description\" content=\"{}\"><link rel=\"icon\" href=\"/oxideshelf/assets/shelf.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/oxideshelf/assets/site.css\"><script defer src=\"/oxideshelf/assets/site.js\"></script></head><body><a class=\"skip\" href=\"#main\">Skip to content</a><header><a href=\"/oxideshelf/\">Oxideshelf</a></header>{}<footer>MIT. Independent project, not affiliated with Microsoft or listed projects. Being listed is not a security audit.</footer></body></html>",e(title),e(desc),body)
}
fn install(a: &App, f: &AppFacts, n: usize, i: &oxideshelf_catalog::Install) -> String {
    let label = i.kind.label().to_string();
    let asset = f.installs.get(n).and_then(|v| v.as_ref()).filter(|x| {
        x.url
            .starts_with(&format!("https://github.com/{}/releases/download/", a.repo))
    });
    let url = match i.kind {
        InstallKind::Aur => format!(
            "https://aur.archlinux.org/packages/{}",
            urlencoding::encode(i.package.as_deref().unwrap_or(""))
        ),
        InstallKind::Flathub => format!(
            "https://flathub.org/apps/{}",
            urlencoding::encode(i.package.as_deref().unwrap_or(""))
        ),
        _ => asset
            .map(|x| x.url.clone())
            .unwrap_or_else(|| format!("https://github.com/{}/releases", a.repo)),
    };
    let text = if matches!(i.kind, InstallKind::Aur | InstallKind::Flathub) {
        e(i.package.as_deref().unwrap_or(""))
    } else if let Some(x) = asset {
        format!("{} · {} bytes", e(&x.name), x.size)
    } else {
        "Release files are listed by the project.".into()
    };
    let verify=asset.map(|x|{
        let sidecar=x.checksum.as_ref().map(|c|format!("<br>Verify with <code>{}sum --check {}</code>; <a href=\"{}\">download checksum file</a>.",e(&c.algorithm),e(&c.name),e(&c.url))).unwrap_or_default();
        let digest=x.sha256.as_ref().map(|hash|format!("<br>GitHub SHA-256: <code>{}</code>. Verify with <code>printf '%s  %s\\n' {} {} | sha256sum --check</code>.",e(hash),e(&shquote(hash)),e(&shquote(&x.name)))).unwrap_or_default();
        format!("{}{}",sidecar,digest)
    }).unwrap_or_default();
    format!(
        "<li class=\"install\"><strong>{}</strong><br><a href=\"{}\">{}</a>{}</li>",
        e(&label),
        e(&url),
        text,
        verify
    )
}
fn page(a: &App, f: &AppFacts) -> String {
    let issue = if f.problems.is_empty() {
        String::new()
    } else {
        format!(
            "<aside class=\"card needs\"><strong>Needs a check</strong><ul>{}</ul></aside>",
            f.problems
                .iter()
                .map(|p| format!("<li>{}</li>", e(p)))
                .collect::<String>()
        )
    };
    let checksum = if let Some(sum) = &a.verify.checksums {
        let names = f
            .installs
            .iter()
            .flatten()
            .map(|asset| e(&asset.name))
            .collect::<Vec<_>>()
            .join(", ");
        let algorithm = checksum_algorithm(sum);
        let link = f
            .checksum_file
            .as_ref()
            .map(|c| format!(" <a href=\"{}\">Download the checksum file.</a>", e(&c.url)))
            .unwrap_or_default();
        format!("<p>Verify the download with <code>{}sum --check {}</code>. Its checksum entry must name the downloaded file: {}. {}</p>",algorithm,e(sum),if names.is_empty(){"Use the exact downloaded release filename.".into()}else{names},link)
    } else if f.installs.iter().flatten().any(|a| a.checksum.is_some()) {
        "<p>Per-file checksums are linked with the matching release downloads.</p>".into()
    } else {
        "<p>No checksum file is listed.</p>".into()
    };
    let sig = if a.verify.signature == Signature::None {
        "No signature is listed.".into()
    } else {
        format!(
            "{} signature. {}",
            a.verify.signature.label(),
            e(&a.verify.signature_note)
        )
    };
    let mut by_arch: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (n, i) in a.install.iter().enumerate() {
        by_arch
            .entry(i.arch.label().into())
            .or_default()
            .push(install(a, f, n, i));
    }
    let installs = by_arch
        .into_iter()
        .map(|(arch, items)| {
            format!(
                "<section class=\"install-group\"><h3>{}</h3><ul>{}</ul></section>",
                e(&arch),
                items.join("")
            )
        })
        .collect::<String>();
    let name = display_name(a);
    let body=format!("<main id=\"main\"><p><a href=\"/oxideshelf/\">All apps</a></p><div class=\"hero\"><span class=\"badge\">{}</span><h1>{}</h1><p>{}</p></div>{}<h2>Install on Linux</h2>{}<h2>Project details</h2><dl><dt>Replaces</dt><dd>{}</dd><dt>Category</dt><dd>{}</dd><dt>Status</dt><dd>{}: {}</dd><dt>Licence</dt><dd>{}</dd><dt>Account</dt><dd>{}</dd><dt>Latest release</dt><dd>{} · {}</dd><dt>Last commit</dt><dd>{}</dd><dt>Last checked</dt><dd>{}</dd></dl><h2>Download verification</h2>{}<p>{}</p><h2>Caveats</h2><ul>{}</ul><p><a href=\"https://github.com/{}\">Source repository</a></p></main>",a.status.label(),e(&name),e(&a.summary),issue,installs,e(&a.replaces.join(", ")),a.category.label(),a.status.label(),e(&a.status_reason),e(&a.license),a.account.label(),e(f.version.as_deref().unwrap_or("Not available")),dt(f.released.as_deref()),dt(f.last_commit.as_deref()),a.checked.format("%-d %B %Y"),checksum,sig,a.caveats.iter().map(|x|format!("<li>{}</li>",e(x))).collect::<String>(),e(&a.repo));
    shell(
        &format!("{} — Oxideshelf", name),
        &format!("{}: {}", name, a.summary),
        &body,
    )
}
pub fn run(dir: &Path) -> Result<(), String> {
    let apps = read_dir(dir)?;
    let live = fs::read(".cache/live.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<LiveFacts>(&b).ok())
        .unwrap_or_default();
    let root = Path::new("dist");
    fs::create_dir_all(root.join("apps")).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("assets")).map_err(|e| e.to_string())?;
    for (p, s) in [
        ("assets/site.css", CSS),
        ("assets/site.js", JS),
        ("assets/shelf.svg", ICON),
    ] {
        fs::write(root.join(p), s).map_err(|e| e.to_string())?;
    }
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in &apps {
        let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
        f.installs.resize(a.install.len(), None);
        fs::write(root.join(format!("apps/{}.html", a.id)), page(a, &f))
            .map_err(|e| e.to_string())?;
        let badge = if f.problems.is_empty() {
            String::new()
        } else {
            " <span class=\"badge needs\">Needs a check</span>".to_string()
        };
        for p in &a.replaces {
            groups.entry(p.clone()).or_default().push(format!("<article class=\"card\" data-app=\"{}\" data-category=\"{:?}\"><span class=\"badge\">{}</span>{}<h3><a href=\"/oxideshelf/apps/{}.html\">{}</a></h3><p>{}</p><small>{}</small></article>",e(&a.id),a.category,a.status.label(),badge,e(&a.id),e(&display_name(a)),e(&a.summary),e(a.category.label())));
        }
    }
    let cats = [
        ("office", "Office"),
        ("mail", "Mail"),
        ("notes", "Notes"),
        ("chat", "Chat"),
        ("files", "Files"),
        ("remote", "Remote"),
        ("gaming", "Gaming"),
        ("system", "System"),
        ("dev", "Development"),
    ]
    .iter()
    .map(|(v, l)| format!("<option value=\"{}\">{}</option>", v, l))
    .collect::<String>();
    let grouped = groups
        .iter()
        .map(|(p, c)| {
            format!(
                "<section class=\"product\"><h2>{}</h2><div class=\"grid\">{}</div></section>",
                e(p),
                c.join("")
            )
        })
        .collect::<String>();
    let body=format!("<main id=\"main\"><div class=\"hero\"><h1>Oxideshelf</h1><p>A curated shelf of Rust alternatives to Microsoft apps on Linux.</p></div><div class=\"controls\"><label>Search apps<input id=\"search\" type=\"search\"></label><label>Category<select id=\"category\"><option value=\"\">All categories</option>{}</select></label></div><p id=\"result-count\" role=\"status\" aria-live=\"polite\"></p><p id=\"nothing\" class=\"nothing\" hidden>Nothing found. Try another search or category.</p><div id=\"catalog\">{}</div></main>",cats,grouped);
    fs::write(
        root.join("index.html"),
        shell(
            "Oxideshelf — Rust apps for Linux",
            "A curated list of Rust alternatives to Microsoft apps on Linux.",
            &body,
        ),
    )
    .map_err(|e| e.to_string())?;
    let rows = apps
        .iter()
        .map(|a| {
            let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
            f.installs.resize(a.install.len(), None);
            serde_json::json!({"catalog":a,"live":f})
        })
        .collect::<Vec<_>>();
    let export = serde_json::json!({"schema_version":1,"generated_at":if live.generated_at.is_empty(){chrono::Utc::now().to_rfc3339()}else{live.generated_at},"apps":rows});
    fs::write(
        root.join("catalog.json"),
        serde_json::to_vec_pretty(&export).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_escape() {
        assert!(e("<script>\"").contains("&lt;script&gt;&quot;"));
    }
    #[test]
    fn app_name_is_escaped_in_rendered_page() {
        let mut a = read_dir(Path::new("../../fixtures/catalog"))
            .unwrap()
            .into_iter()
            .find(|app| app.id == "sample")
            .unwrap();
        a.name = "<script> \"shelf\"".into();
        let facts = AppFacts {
            installs: vec![Some(crate::live::AssetFact {
                name: "sample-1.0.AppImage".into(),
                url: "https://github.com/example/sample/releases/download/v1/sample-1.0.AppImage"
                    .into(),
                size: 42,
                sha256: Some("a".repeat(64)),
                checksum: None,
            })],
            ..Default::default()
        };
        let html = page(&a, &facts);
        assert!(html.contains("&lt;script&gt; &quot;shelf&quot;"));
        assert!(!html.contains("<script> \"shelf\""));
        assert!(html.contains("sha256sum --check SHA256SUMS.txt"));
        assert!(html.contains("GPG signature"));
        assert!(html.contains("sample-1.0.AppImage"));
        assert!(html.contains("printf '%s  %s"));
        assert!(html.contains(&"a".repeat(64)));
    }
    #[test]
    fn base_path_and_own_title_are_present() {
        let html = shell("Fixture — Oxideshelf", "Fixture description", "");
        assert!(html.contains("<title>Fixture — Oxideshelf</title>"));
        assert!(html.contains("/oxideshelf/assets/site.css"));
    }
}
