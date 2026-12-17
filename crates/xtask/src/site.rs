use crate::live::{checksum_algorithm, AppFacts, LiveFacts};
use crate::media::{copy_entry_to_dist, entry_matches, AppMediaCache, MediaManifest};
use oxideshelf_catalog::{read_dir, App, Arch, Category, Install, InstallKind, Signature, Status};
use std::{collections::HashSet, fs, path::Path};

const CSS: &str = include_str!("../../../site/assets/site.css");
const JS: &str = include_str!("../../../site/assets/site.js");
const ICON: &str = include_str!("../../../site/assets/shelf.svg");
const RULES_URL: &str =
    "https://github.com/MemerGamer/oxideshelf/blob/main/AGENTS.md#what-may-be-listed";
const REPO_URL: &str = "https://github.com/MemerGamer/oxideshelf";

const GITHUB_MARK_SVG: &str = "<svg class=\"gh-icon\" viewBox=\"0 0 16 16\" width=\"16\" height=\"16\" aria-hidden=\"true\" focusable=\"false\"><path fill=\"currentColor\" d=\"M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z\"/></svg>";

const POPULAR_PRODUCTS: &[&str] = &[
    "Microsoft Word",
    "Microsoft Excel",
    "Microsoft PowerPoint",
    "Microsoft Outlook",
    "Microsoft Teams",
    "Microsoft OneDrive",
];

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

fn status_rank(s: Status) -> u8 {
    match s {
        Status::Usable => 3,
        Status::Early => 2,
        Status::Experimental => 1,
    }
}

fn pick_popular<'a>(apps: &'a [App], live: &LiveFacts) -> Vec<&'a App> {
    let mut picked = Vec::new();
    let mut used = HashSet::new();
    for product in POPULAR_PRODUCTS {
        let best = apps
            .iter()
            .filter(|a| !used.contains(a.id.as_str()) && a.replaces.iter().any(|r| r == product))
            .max_by(|a, b| {
                let sa = status_rank(a.status);
                let sb = status_rank(b.status);
                let stars_a = live.apps.get(&a.id).and_then(|f| f.stars).unwrap_or(0);
                let stars_b = live.apps.get(&b.id).and_then(|f| f.stars).unwrap_or(0);
                sa.cmp(&sb)
                    .then_with(|| stars_a.cmp(&stars_b))
                    .then_with(|| b.name.to_lowercase().cmp(&a.name.to_lowercase()))
            });
        if let Some(app) = best {
            used.insert(app.id.as_str());
            picked.push(app);
        }
    }
    picked
}

fn shell(title: &str, desc: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><meta name=\"description\" content=\"{}\"><link rel=\"icon\" href=\"/oxideshelf/assets/shelf.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/oxideshelf/assets/site.css\"><script defer src=\"/oxideshelf/assets/site.js\"></script></head><body><a class=\"skip\" href=\"#main\">Skip to content</a><header class=\"site-header\"><div class=\"wrap header-inner\"><a class=\"brand\" href=\"/oxideshelf/\"><img src=\"/oxideshelf/assets/shelf.svg\" alt=\"\" width=\"26\" height=\"26\"><span>Oxideshelf</span></a><nav class=\"header-nav\" aria-label=\"Project links\"><a class=\"nav-link\" href=\"{}\">Selection rules</a><a class=\"star-btn\" href=\"{}\">{}<span>Star on GitHub</span></a></nav></div></header>{}<footer class=\"site-footer\"><div class=\"wrap footer-inner\"><p>MIT. Independent project, not affiliated with Microsoft or listed projects. Being listed is not a security audit.</p><p><a href=\"{}\">Source repository</a></p></div></footer></body></html>",
        e(title),
        e(desc),
        RULES_URL,
        REPO_URL,
        GITHUB_MARK_SVG,
        body,
        REPO_URL
    )
}

fn app_icon_html(a: &App, media: Option<&AppMediaCache>, size: u32, large: bool) -> String {
    if let Some(icon) = media.and_then(|m| m.site_icon.as_ref()) {
        let cls = if large {
            "app-icon app-icon-lg"
        } else {
            "app-icon"
        };
        format!(
            "<img class=\"{cls}\" src=\"/oxideshelf/{}\" alt=\"\" width=\"{size}\" height=\"{size}\" decoding=\"async\">",
            e(&icon.dist_rel)
        )
    } else {
        let cls = if large { "tile tile-lg" } else { "tile" };
        format!(
            "<span class=\"{cls}\" aria-hidden=\"true\">{}</span>",
            e(&tile_letter(&a.name))
        )
    }
}

fn install_row(a: &App, f: &AppFacts, n: usize, i: &Install) -> String {
    let label = i.kind.label();
    let arch_badge = if matches!(i.kind, InstallKind::Aur | InstallKind::Flathub) {
        String::new()
    } else {
        format!("<span class=\"install-arch\">{}</span>", e(i.arch.label()))
    };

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
            "<li class=\"install-row\"><div class=\"install-main\"><span class=\"install-tags\"><span class=\"install-kind\">{}</span>{}</span><a class=\"install-link\" href=\"{}\">{}</a><span class=\"install-size\">{}</span></div>{}</li>",
            e(label),
            arch_badge,
            e(&x.url),
            e(&x.name),
            e(&format_size(x.size)),
            details
        )
    } else {
        let releases_url = format!("https://github.com/{}/releases", a.repo);
        format!(
            "<li class=\"install-row\"><div class=\"install-main\"><span class=\"install-tags\"><span class=\"install-kind\">{}</span>{}</span><a class=\"install-link\" href=\"{}\">Download from latest release on GitHub</a></div></li>",
            e(label),
            arch_badge,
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

fn render_gallery(a: &App, media: Option<&AppMediaCache>) -> String {
    let Some(m) = media else {
        return String::new();
    };
    if m.site_screenshots.is_empty() {
        return String::new();
    }

    let first = &m.site_screenshots[0];
    let main_figure = format!(
        "<figure class=\"shot-main\">\
           <a class=\"shot-open\" href=\"/oxideshelf/{}\" data-shot-src=\"/oxideshelf/{}\" data-shot-alt=\"{}\" data-shot-source=\"{}\" data-shot-repo=\"{}\">\
             <img src=\"/oxideshelf/{}\" alt=\"{}\" width=\"{}\" height=\"{}\" decoding=\"async\">\
           </a>\
           <figcaption class=\"shot-cap\"><span>{}</span> <a class=\"shot-source\" href=\"{}\">Picture from {}</a></figcaption>\
         </figure>",
        e(&first.web_dist_rel),
        e(&first.web_dist_rel),
        e(&first.alt),
        e(&first.source),
        e(&a.repo),
        e(&first.web_dist_rel),
        e(&first.alt),
        first.web_width,
        first.web_height,
        e(&first.alt),
        e(&first.source),
        e(&a.repo)
    );

    let others_html = if m.site_screenshots.len() > 1 {
        let items = m.site_screenshots[1..]
            .iter()
            .map(|s| {
                format!(
                    "<figure class=\"shot-thumb\">\
                       <a class=\"shot-open\" href=\"/oxideshelf/{}\" data-shot-src=\"/oxideshelf/{}\" data-shot-alt=\"{}\" data-shot-source=\"{}\" data-shot-repo=\"{}\">\
                         <img src=\"/oxideshelf/{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\" decoding=\"async\">\
                       </a>\
                       <figcaption class=\"shot-cap\"><span>{}</span> <a class=\"shot-source\" href=\"{}\">Picture from {}</a></figcaption>\
                     </figure>",
                    e(&s.web_dist_rel),
                    e(&s.web_dist_rel),
                    e(&s.alt),
                    e(&s.source),
                    e(&a.repo),
                    e(&s.thumb_dist_rel),
                    e(&s.alt),
                    s.thumb_width,
                    s.thumb_height,
                    e(&s.alt),
                    e(&s.source),
                    e(&a.repo)
                )
            })
            .collect::<String>();
        format!("<div class=\"shot-thumbs\">{items}</div>")
    } else {
        String::new()
    };

    format!(
        "<section class=\"gallery\" aria-label=\"Screenshots\">{main_figure}{others_html}</section>\
         <dialog id=\"shot-dialog\" class=\"shot-dialog\" aria-labelledby=\"shot-dialog-cap\">\
           <div class=\"shot-dialog-head\">\
             <p id=\"shot-dialog-cap\" class=\"shot-dialog-cap\"></p>\
             <button type=\"button\" class=\"shot-dialog-close\" aria-label=\"Close picture\">Close</button>\
           </div>\
           <div class=\"shot-dialog-body\">\
             <img id=\"shot-dialog-img\" alt=\"\">\
           </div>\
           <p class=\"shot-dialog-foot\"><a id=\"shot-dialog-source\" href=\"\"></a></p>\
         </dialog>"
    )
}

fn recommended_install_index(installs: &[Install]) -> usize {
    installs
        .iter()
        .position(|i| i.kind == InstallKind::Appimage && i.arch == Arch::X86_64)
        .unwrap_or(0)
}

fn page(a: &App, f: &AppFacts, media: Option<&AppMediaCache>) -> String {
    let owner = repo_owner(&a.repo);
    let icon_html = app_icon_html(a, media, 64, true);
    let gallery_html = render_gallery(a, media);
    let repo_href = format!("https://github.com/{}", a.repo);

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

    let rec_idx = recommended_install_index(&a.install);
    let rec_row = install_row(a, f, rec_idx, &a.install[rec_idx]);
    let other_rows: Vec<String> = a
        .install
        .iter()
        .enumerate()
        .filter(|(n, _)| *n != rec_idx)
        .map(|(n, i)| install_row(a, f, n, i))
        .collect();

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

    let verify_block = format!(
        "<div class=\"verify-summary\"><h3>Checksums and verification</h3>{}<p>{}</p></div>",
        checksum_note,
        signature_sentence(a)
    );

    let other_details = if other_rows.is_empty() {
        format!(
            "<details class=\"other-installs\"><summary>Verification details</summary>{verify_block}</details>"
        )
    } else {
        let count = other_rows.len();
        let label = if count == 1 {
            "Other ways to install (1)".to_string()
        } else {
            format!("Other ways to install ({count})")
        };
        format!(
            "<details class=\"other-installs\"><summary>{}</summary><ul class=\"install-list\">{}</ul>{}</details>",
            e(&label),
            other_rows.join(""),
            verify_block
        )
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
             {}\
             <div class=\"app-title-block\">\
               <h1>{}</h1>\
               <p class=\"app-replaces\"><span>Replaces {}</span><span class=\"badge {}\">{}</span></p>\
             </div>\
           </div>\
           <p class=\"app-summary\">{}</p>\
           <div class=\"hero-actions\">\
             <a class=\"btn btn-primary\" href=\"{}\">{}<span>View on GitHub</span></a>\
             <a class=\"btn btn-secondary\" href=\"#install\">Install</a>\
           </div>\
         </section>\
         {}\
         {}\
         <div class=\"app-layout\">\
           <div class=\"app-main\">\
             <section class=\"panel\">\
               <h2>Good to know</h2>\
               <p class=\"status-reason\"><span class=\"badge {}\">{}</span> {}</p>\
               {}\
             </section>\
             <section id=\"install\" class=\"panel\">\
               <h2>Install</h2>\
               <ul class=\"install-list\">{}</ul>\
               {}\
             </section>\
           </div>\
           <aside class=\"facts\" aria-label=\"Project facts\">\
             <h2>Project facts</h2>\
             <dl class=\"facts-list\">\
               <dt>Owner</dt><dd>{}</dd>\
               <dt>Category</dt><dd>{}</dd>\
               <dt>Licence</dt><dd>{}</dd>\
               <dt>Account</dt><dd>{}</dd>\
               <dt>Latest release</dt><dd>{}</dd>\
               <dt>Last commit</dt><dd>{}</dd>\
               <dt>Stars</dt><dd>{}</dd>\
               <dt>Last checked</dt><dd>{}</dd>\
             </dl>\
             <ul class=\"fact-links\">\
               <li><a href=\"{}\">{} on GitHub</a></li>\
               {}\
             </ul>\
           </aside>\
         </div>\
         </main>",
        icon_html,
        e(&a.name),
        e(&a.replaces.join(", ")),
        status_class(a.status),
        a.status.label(),
        e(&a.summary),
        e(&repo_href),
        GITHUB_MARK_SVG,
        gallery_html,
        issue,
        status_class(a.status),
        a.status.label(),
        e(&a.status_reason),
        caveats_html,
        rec_row,
        other_details,
        e(owner),
        e(a.category.label()),
        e(&a.license),
        e(a.account.label()),
        release_val,
        e(&dt(f.last_commit.as_deref())),
        e(&stars_val),
        a.checked.format("%-d %B %Y"),
        e(&repo_href),
        e(&a.repo),
        homepage_link
    );

    shell(
        &format!("{} — Oxideshelf", a.name),
        &format!("{}: {}", a.name, a.summary),
        &body,
    )
}

fn render_card(a: &App, media: Option<&AppMediaCache>, lazy: bool) -> String {
    let owner = repo_owner(&a.repo);
    let cat_slug = category_slug(a.category);
    let replaces = a.replaces.join(", ");
    let repo_href = format!("https://github.com/{}", a.repo);
    let loading_attr = if lazy { " loading=\"lazy\"" } else { "" };

    let visual = if let Some(shot) = media.and_then(|m| m.site_screenshots.first()) {
        format!(
            "<div class=\"card-media card-media-{cat_slug}\">\
               <img src=\"/oxideshelf/{}\" alt=\"{}\" width=\"{}\" height=\"{}\"{loading_attr} decoding=\"async\">\
             </div>",
            e(&shot.thumb_dist_rel),
            e(&shot.alt),
            shot.thumb_width,
            shot.thumb_height
        )
    } else if let Some(icon) = media.and_then(|m| m.site_icon.as_ref()) {
        format!(
            "<div class=\"card-media card-media-fallback card-media-{cat_slug}\" aria-hidden=\"true\">\
               <img class=\"fallback-icon\" src=\"/oxideshelf/{}\" alt=\"\" width=\"72\" height=\"72\"{loading_attr} decoding=\"async\">\
             </div>",
            e(&icon.dist_rel)
        )
    } else {
        format!(
            "<div class=\"card-media card-media-fallback card-media-{cat_slug}\" aria-hidden=\"true\">\
               <span class=\"fallback-letter\">{}</span>\
             </div>",
            e(&tile_letter(&a.name))
        )
    };

    let card_icon = if let Some(icon) = media.and_then(|m| m.site_icon.as_ref()) {
        format!(
            "<img class=\"card-icon\" src=\"/oxideshelf/{}\" alt=\"\" width=\"36\" height=\"36\"{loading_attr} decoding=\"async\">",
            e(&icon.dist_rel)
        )
    } else {
        format!(
            "<span class=\"tile\" aria-hidden=\"true\">{}</span>",
            e(&tile_letter(&a.name))
        )
    };

    let search_blob = format!(
        "{} {} {} {} {} {}",
        a.id,
        a.name,
        owner,
        replaces,
        a.summary,
        a.category.label()
    );

    format!(
        "<article class=\"card\" data-app=\"{}\" data-category=\"{}\" data-search=\"{}\">\
           {}\
           <div class=\"card-body\">\
             <div class=\"card-head\">\
               {}\
               <div class=\"card-titles\">\
                 <h3><a class=\"card-link\" href=\"/oxideshelf/apps/{}.html\">{}</a></h3>\
                 <p class=\"card-replaces\">Replaces {}</p>\
               </div>\
             </div>\
             <p class=\"card-summary\">{}</p>\
             <div class=\"card-foot\">\
               <span class=\"badge {}\">{}</span>\
               <a class=\"gh-btn\" href=\"{}\" aria-label=\"View {} on GitHub\">{}<span>GitHub</span></a>\
             </div>\
           </div>\
         </article>",
        e(&a.id),
        cat_slug,
        e(&search_blob),
        visual,
        card_icon,
        e(&a.id),
        e(&a.name),
        e(&replaces),
        e(&a.summary),
        status_class(a.status),
        a.status.label(),
        e(&repo_href),
        e(&a.name),
        GITHUB_MARK_SVG
    )
}

fn render_index(apps: &[App], live: &LiveFacts, media_map: &MediaManifest) -> String {
    let media_for = |a: &App| {
        media_map
            .apps
            .get(&a.id)
            .filter(|entry| entry_matches(entry, a))
    };

    let popular = pick_popular(apps, live);
    let popular_ids: HashSet<&str> = popular.iter().map(|a| a.id.as_str()).collect();

    let mut groups_html = String::new();
    let mut card_idx = 0usize;

    if !popular.is_empty() {
        let mut cards = String::new();
        for a in &popular {
            let lazy = card_idx >= 3;
            cards.push_str(&render_card(a, media_for(a), lazy));
            card_idx += 1;
        }
        groups_html.push_str(&format!(
            "<section class=\"shelf-group\" aria-labelledby=\"group-popular\">\
               <h2 id=\"group-popular\" class=\"group-heading\">Popular replacements</h2>\
               <div class=\"grid\">{cards}</div>\
             </section>"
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

    for c in all_categories {
        let rest: Vec<&App> = apps
            .iter()
            .filter(|a| a.category == c && !popular_ids.contains(a.id.as_str()))
            .collect();
        if rest.is_empty() {
            continue;
        }
        let mut cards = String::new();
        for a in rest {
            let lazy = card_idx >= 3;
            cards.push_str(&render_card(a, media_for(a), lazy));
            card_idx += 1;
        }
        let slug = category_slug(c);
        groups_html.push_str(&format!(
            "<section class=\"shelf-group\" aria-labelledby=\"group-{slug}\">\
               <h2 id=\"group-{slug}\" class=\"group-heading\">{}</h2>\
               <div class=\"grid\">{cards}</div>\
             </section>",
            e(c.label())
        ));
    }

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
             <p class=\"intro-lead\">Rust replacements for Microsoft apps on Linux.</p>\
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
           <div id=\"flat-results\" class=\"grid\" hidden></div>\
           <div id=\"catalog\">{groups_html}</div>\
         </main>",
        e(&total_label),
        cat_buttons.join("")
    );

    shell(
        "Oxideshelf — Rust apps for Linux",
        "A curated catalog of Rust replacements for Microsoft apps on Linux.",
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

    let mut staged_media = MediaManifest::default();
    for a in &apps {
        if let Some(entry) = media_manifest
            .apps
            .get(&a.id)
            .filter(|e| entry_matches(e, a))
        {
            if copy_entry_to_dist(entry, media_cache_root, root) {
                staged_media.apps.insert(a.id.clone(), entry.clone());
            }
        }
    }

    for a in &apps {
        let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
        f.installs.resize(a.install.len(), None);
        let m = staged_media.apps.get(&a.id);
        fs::write(root.join(format!("apps/{}.html", a.id)), page(a, &f, m))
            .map_err(|e| e.to_string())?;
    }

    fs::write(
        root.join("index.html"),
        render_index(&apps, &live, &staged_media),
    )
    .map_err(|e| e.to_string())?;

    let rows = apps
        .iter()
        .map(|a| {
            let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
            f.installs.resize(a.install.len(), None);
            if let Some(entry) = staged_media.apps.get(&a.id) {
                f.media = Some(entry.live.clone());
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
        let html = page(&a, &facts, None);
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
    fn app_page_shows_actions_good_to_know_and_install_split() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let wc = apps.iter().find(|a| a.id == "wordcraft").unwrap();
        let html = page(wc, &AppFacts::default(), None);
        assert!(html.contains("<h1>WordCraft</h1>"));
        assert!(html.contains("View on GitHub"));
        assert!(html.contains("href=\"#install\""));
        assert!(html.contains("<h2>Good to know</h2>"));
        assert!(html.contains("Other ways to install"));
        assert!(html.contains("yay -S wordcraft-bin"));
        assert!(html.contains("<dt>Owner</dt><dd>storytold</dd>"));
    }

    #[test]
    fn base_path_and_own_title_are_present() {
        let html = shell("Fixture — Oxideshelf", "Fixture description", "");
        assert!(html.contains("<title>Fixture — Oxideshelf</title>"));
        assert!(html.contains("/oxideshelf/assets/site.css"));
        assert!(html.contains("Star on GitHub"));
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
        let html = render_index(&apps, &LiveFacts::default(), &MediaManifest::default());
        assert_eq!(html.matches("data-app=\"sample\"").count(), 1);
        assert!(html.contains("Microsoft Teams, Microsoft Outlook"));
        assert!(html.contains("class=\"cat-btn\""));
        assert!(!html.contains("<select"));
        assert!(html.contains("Being listed is not a security audit."));
    }

    #[test]
    fn popular_replacements_picks_six_distinct_apps_by_status_then_stars() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let mut live = LiveFacts::default();
        live.apps.insert(
            "mailcraft".into(),
            AppFacts {
                stars: Some(250),
                ..Default::default()
            },
        );
        live.apps.insert(
            "ucslabs-mailcraft".into(),
            AppFacts {
                stars: Some(900),
                ..Default::default()
            },
        );
        live.apps.insert(
            "rusty-teams".into(),
            AppFacts {
                stars: Some(1200),
                ..Default::default()
            },
        );
        live.apps.insert(
            "ost".into(),
            AppFacts {
                stars: Some(400),
                ..Default::default()
            },
        );
        let picked = pick_popular(&apps, &live);
        let ids: Vec<&str> = picked.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "wordcraft",
                "gridcraft",
                "deckcraft",
                "ucslabs-mailcraft",
                "rusty-teams",
                "drivedeck"
            ]
        );
        let html = render_index(&apps, &live, &MediaManifest::default());
        assert!(html.contains("Popular replacements"));
        for app in &apps {
            assert_eq!(
                html.matches(&format!("data-app=\"{}\"", app.id)).count(),
                1,
                "duplicate or missing card for {}",
                app.id
            );
        }
    }

    #[test]
    fn mailcraft_keeps_owner_in_title() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let mc1 = apps.iter().find(|a| a.id == "mailcraft").unwrap();
        let mc2 = apps.iter().find(|a| a.id == "ucslabs-mailcraft").unwrap();
        assert!(page(mc1, &AppFacts::default(), None).contains("<h1>MailCraft (ZIDAN44)</h1>"));
        assert!(page(mc2, &AppFacts::default(), None).contains("<h1>MailCraft (UCSLabs)</h1>"));
    }
}
