use crate::live::{checksum_algorithm, AppFacts, LiveFacts};
use crate::media::{copy_entry_to_dist, entry_matches, MediaManifest};
use oxideshelf_catalog::{read_dir, App, Arch, Category, Install, InstallKind, Signature, Status};
use std::{fs, path::Path};

const CSS: &str = include_str!("../../../site/assets/site.css");
const JS: &str = include_str!("../../../site/assets/site.js");
const ICON: &str = include_str!("../../../site/assets/shelf.svg");
const RULES_URL: &str =
    "https://github.com/MemerGamer/oxideshelf/blob/main/AGENTS.md#what-may-be-listed";
const REPO_URL: &str = "https://github.com/MemerGamer/oxideshelf";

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

fn repo_owner(repo: &str) -> &str {
    repo.split('/').next().unwrap_or(repo)
}

fn tile_letter(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into())
}

fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{} KB", (bytes + KB / 2) / KB)
    } else if bytes < 10 * MB {
        let tenths = (bytes * 10 + MB / 2) / MB;
        if tenths.is_multiple_of(10) {
            format!("{} MB", tenths / 10)
        } else {
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    } else if bytes < GB {
        format!("{} MB", (bytes + MB / 2) / MB)
    } else {
        let tenths = (bytes * 10 + GB / 2) / GB;
        format!("{}.{} GB", tenths / 10, tenths % 10)
    }
}

fn format_stars(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn category_slug(c: Category) -> &'static str {
    match c {
        Category::Office => "office",
        Category::Mail => "mail",
        Category::Notes => "notes",
        Category::Chat => "chat",
        Category::Files => "files",
        Category::Remote => "remote",
        Category::Gaming => "gaming",
        Category::System => "system",
        Category::Dev => "dev",
    }
}

fn status_class(s: Status) -> &'static str {
    match s {
        Status::Usable => "status-usable",
        Status::Early => "status-early",
        Status::Experimental => "status-experimental",
    }
}

fn shell(title: &str, desc: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><meta name=\"description\" content=\"{}\"><link rel=\"icon\" href=\"/oxideshelf/assets/shelf.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/oxideshelf/assets/site.css\"><script defer src=\"/oxideshelf/assets/site.js\"></script></head><body><a class=\"skip\" href=\"#main\">Skip to content</a><header class=\"site-header\"><div class=\"wrap header-inner\"><a class=\"brand\" href=\"/oxideshelf/\"><img src=\"/oxideshelf/assets/shelf.svg\" alt=\"\" width=\"24\" height=\"24\"><span>Oxideshelf</span></a><nav class=\"header-nav\" aria-label=\"Project links\"><a href=\"{}\">Selection rules</a><a href=\"{}\">GitHub</a></nav></div></header>{}<footer class=\"site-footer\"><div class=\"wrap footer-inner\"><p>MIT. Independent project, not affiliated with Microsoft or listed projects. Being listed is not a security audit.</p><p><a href=\"{}\">Source repository</a></p></div></footer></body></html>",
        e(title),
        e(desc),
        RULES_URL,
        REPO_URL,
        body,
        REPO_URL
    )
}

fn install_row(a: &App, f: &AppFacts, n: usize, i: &Install) -> String {
    let label = i.kind.label();
    if matches!(i.kind, InstallKind::Aur | InstallKind::Flathub) {
        let pkg = i.package.as_deref().unwrap_or("");
        let (url, cmd) = match i.kind {
            InstallKind::Aur => (
                format!(
                    "https://aur.archlinux.org/packages/{}",
                    urlencoding::encode(pkg)
                ),
                format!("yay -S {pkg}"),
            ),
            InstallKind::Flathub => (
                format!("https://flathub.org/apps/{}", urlencoding::encode(pkg)),
                format!("flatpak install flathub {pkg}"),
            ),
            _ => unreachable!(),
        };
        return format!(
            "<li class=\"install-row install-pkg\"><div class=\"install-main\"><span class=\"install-kind\">{}</span><a class=\"install-link\" href=\"{}\">{}</a></div><div class=\"install-cmd\"><code class=\"cmd\">{}</code></div></li>",
            e(label),
            e(&url),
            e(pkg),
            e(&cmd)
        );
    }

    let asset = f.installs.get(n).and_then(|v| v.as_ref()).filter(|x| {
        x.url
            .starts_with(&format!("https://github.com/{}/releases/download/", a.repo))
    });

    if let Some(x) = asset {
        let mut verify_parts = Vec::new();
        if let Some(hash) = &x.sha256 {
            verify_parts.push(format!(
                "<p class=\"verify-item\"><span class=\"verify-label\">SHA-256</span><code class=\"hash\">{}</code></p><p class=\"verify-item\"><span class=\"verify-label\">Verify</span><code class=\"cmd\">printf '%s  %s\\n' {} {} | sha256sum --check</code></p>",
                e(hash),
                e(&shquote(hash)),
                e(&shquote(&x.name))
            ));
        }
        if let Some(c) = &x.checksum {
            verify_parts.push(format!(
                "<p class=\"verify-item\"><span class=\"verify-label\">{} file</span><span><a href=\"{}\">{}</a> · <code class=\"cmd\">{}sum --check {}</code></span></p>",
                e(&c.algorithm.to_ascii_uppercase()),
                e(&c.url),
                e(&c.name),
                e(&c.algorithm),
                e(&shquote(&c.name))
            ));
        }
        let details = if verify_parts.is_empty() {
            String::new()
        } else {
            format!(
                "<details class=\"install-verify\"><summary>Checksum and verify command</summary><div class=\"verify-box\">{}</div></details>",
                verify_parts.join("")
            )
        };
        format!(
            "<li class=\"install-row\"><div class=\"install-main\"><span class=\"install-kind\">{}</span><a class=\"install-link\" href=\"{}\">{}</a><span class=\"install-size\">{}</span></div>{}</li>",
            e(label),
            e(&x.url),
            e(&x.name),
            e(&format_size(x.size)),
            details
        )
    } else {
        let releases_url = format!("https://github.com/{}/releases", a.repo);
        format!(
            "<li class=\"install-row\"><div class=\"install-main\"><span class=\"install-kind\">{}</span><a class=\"install-link\" href=\"{}\">Download from latest release on GitHub</a></div></li>",
            e(label),
            e(&releases_url)
        )
    }
}

fn signature_sentence(a: &App) -> String {
    let note = a.verify.signature_note.trim();
    match a.verify.signature {
        Signature::None => "No cryptographic signature is published for these releases.".into(),
        Signature::Other => {
            if note.is_empty() {
                "Releases include a cryptographic signature; see the repository for verification steps.".into()
            } else {
                format!("Release signature: {}", e(note))
            }
        }
        sig => {
            let label = sig.label();
            if note.is_empty() {
                format!("{label} signature is published with each release.")
            } else if note
                .to_ascii_lowercase()
                .starts_with(&label.to_ascii_lowercase())
            {
                e(note)
            } else {
                format!("{label} signature: {}", e(note))
            }
        }
    }
}

fn page(a: &App, f: &AppFacts) -> String {
    let owner = repo_owner(&a.repo);
    let letter = tile_letter(&a.name);
    let issue = if f.problems.is_empty() {
        String::new()
    } else {
        format!(
            "<aside class=\"notice needs\" role=\"note\"><strong>Needs a check</strong><ul>{}</ul></aside>",
            f.problems
                .iter()
                .map(|p| format!("<li>{}</li>", e(p)))
                .collect::<String>()
        )
    };

    let caveats_html = if a.caveats.is_empty() {
        "<p class=\"muted\">No caveats listed.</p>".to_string()
    } else {
        format!(
            "<ul class=\"caveats\">{}</ul>",
            a.caveats
                .iter()
                .map(|x| format!("<li>{}</li>", e(x)))
                .collect::<String>()
        )
    };

    let mut x86_files = Vec::new();
    let mut pkg_repos = Vec::new();
    let mut aarch64_files = Vec::new();
    for (n, i) in a.install.iter().enumerate() {
        let row = install_row(a, f, n, i);
        if matches!(i.kind, InstallKind::Aur | InstallKind::Flathub) {
            pkg_repos.push(row);
        } else if i.arch == Arch::Aarch64 {
            aarch64_files.push(row);
        } else {
            x86_files.push(row);
        }
    }

    let mut install_sections = String::new();
    if !x86_files.is_empty() {
        install_sections.push_str(&format!(
            "<section class=\"install-group\"><h3>x86_64</h3><ul class=\"install-list\">{}</ul></section>",
            x86_files.join("")
        ));
    }
    if !pkg_repos.is_empty() {
        install_sections.push_str(&format!(
            "<section class=\"install-group\"><h3>Package repositories</h3><ul class=\"install-list\">{}</ul></section>",
            pkg_repos.join("")
        ));
    }
    if !aarch64_files.is_empty() {
        let count = aarch64_files.len();
        let label = if count == 1 {
            "1 build".to_string()
        } else {
            format!("{count} builds")
        };
        install_sections.push_str(&format!(
            "<details class=\"arch-more\"><summary>ARM64 (aarch64) · {}</summary><ul class=\"install-list\">{}</ul></details>",
            label,
            aarch64_files.join("")
        ));
    }

    let checksum_note = if let Some(sum) = &a.verify.checksums {
        let algorithm = checksum_algorithm(sum);
        let link = f
            .checksum_file
            .as_ref()
            .map(|c| format!(" (<a href=\"{}\">download {}</a>)", e(&c.url), e(sum)))
            .unwrap_or_default();
        format!(
            "<p>Release checksums{}:</p><code class=\"cmd verify-cmd\">{}sum --check --ignore-missing {}</code>",
            link,
            algorithm,
            e(sum)
        )
    } else if f
        .installs
        .iter()
        .flatten()
        .any(|asset| asset.checksum.is_some())
    {
        "<p>Per-file checksums are inside each download&#39;s checksum details above.</p>".into()
    } else {
        "<p>No release checksum file is listed.</p>".into()
    };

    let release_val = match (&f.version, &f.released) {
        (Some(v), Some(r)) => format!("{} · {}", e(v), e(&dt(Some(r)))),
        (Some(v), None) => e(v),
        (None, Some(r)) => e(&dt(Some(r))),
        (None, None) => "Not available".into(),
    };
    let stars_val = f
        .stars
        .map(format_stars)
        .unwrap_or_else(|| "Not available".into());

    let homepage_link = a
        .homepage
        .as_ref()
        .map(|u| format!("<li><a href=\"{}\">Project homepage</a></li>", e(u)))
        .unwrap_or_default();

    let body = format!(
        "<main id=\"main\" class=\"wrap\">\
         <p class=\"crumb\"><a href=\"/oxideshelf/\">&larr; All apps</a></p>\
         <section class=\"app-hero\">\
           <div class=\"app-hero-top\">\
             <span class=\"tile tile-lg\" aria-hidden=\"true\">{}</span>\
             <div class=\"app-title-block\">\
               <h1>{}</h1>\
               <p class=\"app-owner\">{}</p>\
             </div>\
           </div>\
           <p class=\"app-summary\">{}</p>\
           <div class=\"app-meta\">\
             <span class=\"badge {}\">{}</span>\
             <span class=\"badge badge-cat\">{}</span>\
             <span class=\"replaces-pill\">Replaces {}</span>\
           </div>\
         </section>\
         {}\
         <div class=\"app-layout\">\
           <div class=\"app-main\">\
             <section class=\"panel\">\
               <h2>Status and caveats</h2>\
               <p class=\"status-reason\"><span class=\"badge {}\">{}</span> {}</p>\
               {}\
             </section>\
             <section class=\"panel\">\
               <h2>Install on Linux</h2>\
               {}\
               <div class=\"verify-summary\">\
                 <h3>Verification</h3>\
                 {}\
                 <p>{}</p>\
               </div>\
             </section>\
           </div>\
           <aside class=\"facts\" aria-label=\"Project facts\">\
             <h2>Project facts</h2>\
             <dl class=\"facts-list\">\
               <dt>Licence</dt><dd>{}</dd>\
               <dt>Account</dt><dd>{}</dd>\
               <dt>Latest release</dt><dd>{}</dd>\
               <dt>Last commit</dt><dd>{}</dd>\
               <dt>Stars</dt><dd>{}</dd>\
               <dt>Last checked</dt><dd>{}</dd>\
             </dl>\
             <ul class=\"fact-links\">\
               <li><a href=\"https://github.com/{}\">Source repository ({})</a></li>\
               {}\
             </ul>\
           </aside>\
         </div>\
         </main>",
        e(&letter),
        e(&a.name),
        e(owner),
        e(&a.summary),
        status_class(a.status),
        a.status.label(),
        e(a.category.label()),
        e(&a.replaces.join(", ")),
        issue,
        status_class(a.status),
        a.status.label(),
        e(&a.status_reason),
        caveats_html,
        install_sections,
        checksum_note,
        signature_sentence(a),
        e(&a.license),
        e(a.account.label()),
        release_val,
        e(&dt(f.last_commit.as_deref())),
        e(&stars_val),
        a.checked.format("%-d %B %Y"),
        e(&a.repo),
        e(&a.repo),
        homepage_link
    );

    shell(
        &format!("{} — Oxideshelf", a.name),
        &format!("{}: {}", a.name, a.summary),
        &body,
    )
}

fn render_index(apps: &[App], live: &LiveFacts) -> String {
    let mut cards = Vec::with_capacity(apps.len());
    for a in apps {
        let f = live.apps.get(&a.id).cloned().unwrap_or_default();
        let owner = repo_owner(&a.repo);
        let letter = tile_letter(&a.name);
        let needs_badge = if f.problems.is_empty() {
            String::new()
        } else {
            "<span class=\"badge needs\">Needs a check</span>".to_string()
        };
        let replaces = a.replaces.join(", ");
        let version_meta = f
            .version
            .as_deref()
            .map(|v| format!("<span class=\"card-ver\">{}</span>", e(v)))
            .unwrap_or_default();
        let stars_meta = f
            .stars
            .map(|s| {
                let unit = if s == 1 { "star" } else { "stars" };
                format!(
                    "<span class=\"card-stars\">{} {}</span>",
                    e(&format_stars(s)),
                    unit
                )
            })
            .unwrap_or_default();

        cards.push(format!(
            "<article class=\"card\" data-app=\"{}\" data-category=\"{}\">\
               <div class=\"card-head\">\
                 <span class=\"tile\" aria-hidden=\"true\">{}</span>\
                 <div class=\"card-titles\">\
                   <h2><a class=\"card-link\" href=\"/oxideshelf/apps/{}.html\">{}</a></h2>\
                   <p class=\"card-owner\">{}</p>\
                 </div>\
               </div>\
               <p class=\"card-replaces\"><span class=\"muted\">Replaces</span> {}</p>\
               <p class=\"card-summary\">{}</p>\
               <div class=\"card-foot\">\
                 <div class=\"card-badges\">\
                   <span class=\"badge {}\">{}</span>\
                   {}\
                 </div>\
                 <div class=\"card-meta\">\
                   <span>{}</span>{}{}\
                 </div>\
               </div>\
             </article>",
            e(&a.id),
            category_slug(a.category),
            e(&letter),
            e(&a.id),
            e(&a.name),
            e(owner),
            e(&replaces),
            e(&a.summary),
            status_class(a.status),
            a.status.label(),
            needs_badge,
            e(a.category.label()),
            version_meta,
            stars_meta
        ));
    }

    let all_categories = [
        Category::Office,
        Category::Mail,
        Category::Notes,
        Category::Chat,
        Category::Files,
        Category::Remote,
        Category::Gaming,
        Category::System,
        Category::Dev,
    ];
    let mut cat_buttons = vec![
        "<button type=\"button\" class=\"cat-btn\" data-category=\"\" aria-pressed=\"true\">All</button>".to_string(),
    ];
    for c in all_categories {
        if apps.iter().any(|a| a.category == c) {
            cat_buttons.push(format!(
                "<button type=\"button\" class=\"cat-btn\" data-category=\"{}\" aria-pressed=\"false\">{}</button>",
                category_slug(c),
                e(c.label())
            ));
        }
    }

    let total_label = if apps.len() == 1 {
        "1 app shown".to_string()
    } else {
        format!("{} apps shown", apps.len())
    };

    let body = format!(
        "<main id=\"main\" class=\"wrap\">\
           <section class=\"intro\">\
             <h1>Oxideshelf</h1>\
             <p class=\"intro-lead\">A curated catalog of Rust alternatives to Microsoft apps for Linux.</p>\
             <p class=\"intro-note\">Every app replaces a Microsoft product, is written mainly in Rust, uses an open-source licence, ships a Linux release, and had a commit in the last 90 days (<a href=\"{}\">selection rules</a>). Being listed is not a security audit.</p>\
           </section>\
           <section class=\"controls\" aria-label=\"Filter catalog\">\
             <div class=\"search-row\">\
               <label class=\"search-label\" for=\"search\">Search apps</label>\
               <div class=\"search-wrap\">\
                 <input id=\"search\" type=\"search\" placeholder=\"Search name, owner, or app…\">\
                 <p id=\"result-count\" role=\"status\" aria-live=\"polite\">{}</p>\
               </div>\
             </div>\
             <div class=\"cat-bar\" role=\"group\" aria-label=\"Category\">{}</div>\
           </section>\
           <p id=\"nothing\" class=\"nothing\" hidden>Nothing found. Try another search or category.</p>\
           <div id=\"catalog\" class=\"grid\">{}</div>\
         </main>",
        RULES_URL,
        e(&total_label),
        cat_buttons.join(""),
        cards.join("")
    );

    shell(
        "Oxideshelf — Rust apps for Linux",
        "A curated list of Rust alternatives to Microsoft apps on Linux.",
        &body,
    )
}

pub fn run(dir: &Path) -> Result<(), String> {
    let apps = read_dir(dir)?;
    let live = fs::read(".cache/live.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<LiveFacts>(&b).ok())
        .unwrap_or_default();
    let media_manifest = fs::read(".cache/media.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<MediaManifest>(&b).ok())
        .unwrap_or_default();
    let root = Path::new("dist");
    let media_cache_root = Path::new(".cache/media");
    fs::create_dir_all(root.join("apps")).map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join("assets")).map_err(|e| e.to_string())?;
    for (p, s) in [
        ("assets/site.css", CSS),
        ("assets/site.js", JS),
        ("assets/shelf.svg", ICON),
    ] {
        fs::write(root.join(p), s).map_err(|e| e.to_string())?;
    }

    for a in &apps {
        let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
        f.installs.resize(a.install.len(), None);
        fs::write(root.join(format!("apps/{}.html", a.id)), page(a, &f))
            .map_err(|e| e.to_string())?;
    }

    fs::write(root.join("index.html"), render_index(&apps, &live)).map_err(|e| e.to_string())?;

    let rows = apps
        .iter()
        .map(|a| {
            let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
            f.installs.resize(a.install.len(), None);
            if let Some(entry) = media_manifest
                .apps
                .get(&a.id)
                .filter(|e| entry_matches(e, a))
            {
                if copy_entry_to_dist(entry, media_cache_root, root) {
                    f.media = Some(entry.live.clone());
                }
            }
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
            stars: Some(1234),
            version: Some("v1.0".into()),
            installs: vec![Some(crate::live::AssetFact {
                name: "sample-1.0.AppImage".into(),
                url: "https://github.com/example/sample/releases/download/v1/sample-1.0.AppImage"
                    .into(),
                size: 161_446_392,
                sha256: Some("a".repeat(64)),
                checksum: None,
            })],
            ..Default::default()
        };
        let html = page(&a, &facts);
        assert!(html.contains("&lt;script&gt; &quot;shelf&quot;"));
        assert!(!html.contains("<script> \"shelf\""));
        assert!(html.contains("sha256sum --check --ignore-missing SHA256SUMS.txt"));
        assert!(html.contains("GPG signature"));
        assert!(html.contains("sample-1.0.AppImage"));
        assert!(html.contains("154 MB"));
        assert!(html.contains("1,234"));
        assert!(html.contains("printf '%s  %s"));
        assert!(html.contains(&"a".repeat(64)));
    }

    #[test]
    fn aur_command_and_aarch64_details_render() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let wc = apps.iter().find(|a| a.id == "wordcraft").unwrap();
        let html = page(wc, &AppFacts::default());
        assert!(html.contains("<h1>WordCraft</h1>"));
        assert!(html.contains("<p class=\"app-owner\">storytold</p>"));
        assert!(html.contains("yay -S wordcraft-bin"));
        assert!(html.contains("<details class=\"arch-more\">"));
    }

    #[test]
    fn base_path_and_own_title_are_present() {
        let html = shell("Fixture — Oxideshelf", "Fixture description", "");
        assert!(html.contains("<title>Fixture — Oxideshelf</title>"));
        assert!(html.contains("/oxideshelf/assets/site.css"));
    }

    #[test]
    fn readable_sizes() {
        assert_eq!(format_size(42), "42 B");
        assert_eq!(format_size(1536), "2 KB");
        assert_eq!(format_size(2_627_204), "2.5 MB");
        assert_eq!(format_size(161_446_392), "154 MB");
    }

    #[test]
    fn index_lists_multi_product_app_once_with_category_buttons() {
        let apps = read_dir(Path::new("../../fixtures/catalog")).unwrap();
        let html = render_index(&apps, &LiveFacts::default());
        assert_eq!(html.matches("data-app=\"sample\"").count(), 1);
        assert!(html.contains("Microsoft Teams, Microsoft Outlook"));
        assert!(html.contains("class=\"cat-btn\""));
        assert!(!html.contains("<select"));
        assert!(html.contains("Being listed is not a security audit."));
    }

    #[test]
    fn mailcraft_keeps_owner_in_title() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let mc1 = apps.iter().find(|a| a.id == "mailcraft").unwrap();
        let mc2 = apps.iter().find(|a| a.id == "ucslabs-mailcraft").unwrap();
        assert!(page(mc1, &AppFacts::default()).contains("<h1>MailCraft (ZIDAN44)</h1>"));
        assert!(page(mc2, &AppFacts::default()).contains("<h1>MailCraft (UCSLabs)</h1>"));
    }
}
