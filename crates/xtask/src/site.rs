use crate::live::{checksum_algorithm, AppFacts, LiveFacts, OtherAssetFact};
use crate::media::{copy_entry_to_dist, entry_matches, AppMediaCache, MediaManifest};
use oxideshelf_catalog::{
    read_dir, App, Arch, Category, Install, InstallKind, OtherArch, OtherSystem, Signature, Status,
    System,
};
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
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><meta name=\"description\" content=\"{}\"><link rel=\"icon\" href=\"/oxideshelf/assets/shelf.svg\" type=\"image/svg+xml\"><link rel=\"stylesheet\" href=\"/oxideshelf/assets/site.css\"><script defer src=\"/oxideshelf/assets/site.js\"></script></head><body><a class=\"skip\" href=\"#main\">Skip to content</a><header class=\"site-header\"><div class=\"wrap header-inner\"><a class=\"brand\" href=\"/oxideshelf/\"><img src=\"/oxideshelf/assets/shelf.svg\" alt=\"\" width=\"26\" height=\"26\"><span>Oxideshelf</span></a><nav class=\"header-nav\" aria-label=\"Project links\"><a class=\"nav-link\" href=\"{}/releases/latest\">Linux launcher</a><a class=\"nav-link\" href=\"{}\">Selection rules</a><a class=\"star-btn\" href=\"{}\">{}<span>Star on GitHub</span></a></nav></div></header>{}<footer class=\"site-footer\"><div class=\"wrap footer-inner\"><p>MIT. Independent project, not affiliated with Microsoft or listed projects. Being listed is not a security audit.</p><p><a href=\"{}\">Source repository</a></p></div></footer></body></html>",
        e(title),
        e(desc),
        REPO_URL,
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
                // Only the name: there are many AUR helpers, and pacman itself has none.
                pkg.to_owned(),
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

fn live_release_checked(f: Option<&AppFacts>) -> bool {
    f.is_some_and(|facts| facts.version.is_some())
}

fn working_installs<'a>(a: &'a App, f: Option<&AppFacts>) -> Vec<&'a Install> {
    let checked = live_release_checked(f);
    a.install
        .iter()
        .enumerate()
        .filter(|(n, i)| {
            if !checked || matches!(i.kind, InstallKind::Aur | InstallKind::Flathub) {
                true
            } else {
                f.and_then(|facts| facts.installs.get(*n))
                    .and_then(|opt| opt.as_ref())
                    .is_some()
            }
        })
        .map(|(_, i)| i)
        .collect()
}

fn working_other_systems<'a>(
    a: &'a App,
    f: Option<&'a AppFacts>,
) -> Vec<(&'a OtherSystem, Option<&'a OtherAssetFact>)> {
    let checked = live_release_checked(f);
    a.other_systems
        .iter()
        .enumerate()
        .filter_map(|(n, o)| {
            let asset = f
                .and_then(|facts| facts.other_systems.get(n))
                .and_then(|opt| opt.as_ref());
            if !checked || asset.is_some() {
                Some((o, asset))
            } else {
                None
            }
        })
        .collect()
}

fn linux_format_order(kind: InstallKind) -> (usize, &'static str, &'static str) {
    match kind {
        InstallKind::Appimage => (0, "AppImage", "appimage"),
        InstallKind::FlatpakBundle | InstallKind::Flathub => (1, "Flatpak", "flatpak"),
        InstallKind::ArchPackage | InstallKind::Aur => (2, "Arch", "arch"),
        InstallKind::Deb => (3, "deb", "deb"),
        InstallKind::Rpm => (4, "rpm", "rpm"),
        InstallKind::Tarball => (5, "tarball", "tarball"),
    }
}

fn linux_formats_and_arches(
    installs: &[&Install],
) -> (Vec<&'static str>, Vec<&'static str>, Vec<&'static str>) {
    let mut seen_formats = [false; 6];
    let mut has_x86_64 = false;
    let mut has_aarch64 = false;
    for i in installs {
        let (idx, _, _) = linux_format_order(i.kind);
        seen_formats[idx] = true;
        match i.arch {
            Arch::X86_64 => has_x86_64 = true,
            Arch::Aarch64 => has_aarch64 = true,
            Arch::Any => {}
        }
    }
    let all = [
        ("AppImage", "appimage"),
        ("Flatpak", "flatpak"),
        ("Arch", "arch"),
        ("deb", "deb"),
        ("rpm", "rpm"),
        ("tarball", "tarball"),
    ];
    let mut labels = Vec::new();
    let mut slugs = Vec::new();
    for (idx, (label, slug)) in all.into_iter().enumerate() {
        if seen_formats[idx] {
            labels.push(label);
            if slug != "tarball" {
                slugs.push(slug);
            }
        }
    }
    let mut arches = Vec::new();
    if has_x86_64 {
        arches.push("x86_64");
    }
    if has_aarch64 {
        arches.push("ARM64");
    }
    (labels, slugs, arches)
}

fn other_arch_rank(system: System, arch: OtherArch) -> u8 {
    match (system, arch) {
        (System::Macos, OtherArch::Universal) => 0,
        (System::Macos, OtherArch::Aarch64) => 1,
        (System::Macos, OtherArch::X86_64) => 2,
        (System::Windows, OtherArch::X86_64) => 0,
        (System::Windows, OtherArch::Aarch64) => 1,
        (System::Windows, OtherArch::Universal) => 2,
    }
}

fn other_arch_label(system: System, arch: OtherArch) -> &'static str {
    match (system, arch) {
        (System::Macos, OtherArch::Universal) => "Universal (Intel and Apple silicon)",
        (System::Macos, OtherArch::Aarch64) => "Apple silicon (M chips)",
        (System::Macos, OtherArch::X86_64) => "Intel",
        (System::Windows, OtherArch::X86_64) => "x64",
        (System::Windows, OtherArch::Aarch64) => "ARM64",
        (System::Windows, OtherArch::Universal) => "Universal",
    }
}

fn render_works_on(a: &App, f: &AppFacts) -> String {
    let installs = working_installs(a, Some(f));
    let (formats, _, arches) = linux_formats_and_arches(&installs);
    let others = working_other_systems(a, Some(f));
    let fallback_url = format!("https://github.com/{}/releases/latest", a.repo);

    let mut rows = Vec::new();
    if !formats.is_empty() || !arches.is_empty() {
        let content = match (formats.is_empty(), arches.is_empty()) {
            (false, false) => format!(
                "<span>{}</span><span class=\"works-sep\" aria-hidden=\"true\"> · </span><span class=\"works-arches\">{}</span>",
                e(&formats.join(", ")),
                e(&arches.join(", "))
            ),
            (false, true) => format!("<span>{}</span>", e(&formats.join(", "))),
            (true, false) => format!("<span class=\"works-arches\">{}</span>", e(&arches.join(", "))),
            (true, true) => String::new(),
        };
        rows.push(format!(
            "<div class=\"works-row\"><dt>Linux</dt><dd>{content}</dd></div>"
        ));
    }

    for system in [System::Macos, System::Windows] {
        let mut items: Vec<_> = others
            .iter()
            .filter(|(o, _)| o.system == system)
            .copied()
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by_key(|(o, _)| other_arch_rank(system, o.arch));
        let links: Vec<String> = items
            .into_iter()
            .map(|(o, asset)| {
                let url = asset.map(|x| x.url.as_str()).unwrap_or(&fallback_url);
                let label = other_arch_label(system, o.arch);
                format!(
                    "<a class=\"works-link\" href=\"{}\">{}</a>",
                    e(url),
                    e(label)
                )
            })
            .collect();
        rows.push(format!(
            "<div class=\"works-row\"><dt>{}</dt><dd>{}</dd></div>",
            e(system.label()),
            links.join(", ")
        ));
    }

    if rows.is_empty() {
        return String::new();
    }

    format!(
        "<section class=\"panel works-on\" aria-labelledby=\"works-on-heading\">\
           <h2 id=\"works-on-heading\">Works on</h2>\
           <dl class=\"works-list\">{}</dl>\
         </section>",
        rows.join("")
    )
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

    let page_works_on = render_works_on(a, f);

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
             {}\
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
        page_works_on,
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

fn render_card(a: &App, f: Option<&AppFacts>, media: Option<&AppMediaCache>, lazy: bool) -> String {
    let owner = repo_owner(&a.repo);
    let cat_slug = category_slug(a.category);
    let replaces = a.replaces.join(", ");
    let repo_href = format!("https://github.com/{}", a.repo);
    let loading_attr = if lazy { " loading=\"lazy\"" } else { "" };

    let installs = working_installs(a, f);
    let (_, linux_pkg_slugs, _) = linux_formats_and_arches(&installs);
    let others = working_other_systems(a, f);
    let has_macos = others.iter().any(|(o, _)| o.system == System::Macos);
    let has_windows = others.iter().any(|(o, _)| o.system == System::Windows);
    let mut system_labels = vec!["Linux"];
    let mut system_slugs = vec!["linux"];
    if has_macos {
        system_labels.push("macOS");
        system_slugs.push("macos");
    }
    if has_windows {
        system_labels.push("Windows");
        system_slugs.push("windows");
    }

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
        "<article class=\"card\" data-app=\"{}\" data-category=\"{}\" data-systems=\"{}\" data-linux-packages=\"{}\" data-search=\"{}\">\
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
             <p class=\"card-systems\">{}</p>\
             <div class=\"card-foot\">\
               <span class=\"badge {}\">{}</span>\
               <a class=\"gh-btn\" href=\"{}\" aria-label=\"View {} on GitHub\">{}<span>GitHub</span></a>\
             </div>\
           </div>\
         </article>",
        e(&a.id),
        cat_slug,
        system_slugs.join(" "),
        linux_pkg_slugs.join(" "),
        e(&search_blob),
        visual,
        card_icon,
        e(&a.id),
        e(&a.name),
        e(&replaces),
        e(&a.summary),
        e(&system_labels.join(" · ")),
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
            cards.push_str(&render_card(a, live.apps.get(&a.id), media_for(a), lazy));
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
            cards.push_str(&render_card(a, live.apps.get(&a.id), media_for(a), lazy));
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
             <p class=\"intro-lead\">Rust replacements for Microsoft apps. All run on Linux, most also on macOS or Windows.</p>\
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
             <div class=\"filter-row\">\
               <div class=\"filter-group\">\
                 <span class=\"filter-label\" id=\"filter-system-label\">Runs on</span>\
                 <div class=\"filter-bar\" role=\"group\" aria-labelledby=\"filter-system-label\">\
                   <button type=\"button\" class=\"filter-btn\" data-system=\"\" aria-pressed=\"true\">Any system</button>\
                   <button type=\"button\" class=\"filter-btn\" data-system=\"linux\" aria-pressed=\"false\">Linux</button>\
                   <button type=\"button\" class=\"filter-btn\" data-system=\"macos\" aria-pressed=\"false\">macOS</button>\
                   <button type=\"button\" class=\"filter-btn\" data-system=\"windows\" aria-pressed=\"false\">Windows</button>\
                 </div>\
               </div>\
               <div class=\"filter-group\" id=\"package-filter\" hidden>\
                 <span class=\"filter-label\" id=\"filter-package-label\">Linux package</span>\
                 <div class=\"filter-bar\" role=\"group\" aria-labelledby=\"filter-package-label\">\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"\" aria-pressed=\"true\">Any package</button>\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"appimage\" aria-pressed=\"false\">AppImage</button>\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"flatpak\" aria-pressed=\"false\">Flatpak</button>\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"arch\" aria-pressed=\"false\">Arch</button>\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"deb\" aria-pressed=\"false\">deb</button>\
                   <button type=\"button\" class=\"filter-btn\" data-package=\"rpm\" aria-pressed=\"false\">rpm</button>\
                 </div>\
               </div>\
             </div>\
           </section>\
           <p id=\"nothing\" class=\"nothing\" hidden>Nothing found. Try another search or filter.</p>\
           <div id=\"flat-results\" class=\"grid\" hidden></div>\
           <div id=\"catalog\">{groups_html}</div>\
         </main>",
        e(&total_label),
        cat_buttons.join("")
    );

    shell(
        "Oxideshelf — Rust alternatives to Microsoft apps",
        "A curated catalog of Rust replacements for Microsoft apps on Linux, macOS and Windows.",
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
        f.other_systems.resize(a.other_systems.len(), None);
        let m = staged_media.apps.get(&a.id);
        fs::write(root.join(format!("apps/{}.html", a.id)), page(a, &f, m))
            .map_err(|e| e.to_string())?;
    }

    fs::write(
        root.join("index.html"),
        render_index(&apps, &live, &staged_media),
    )
    .map_err(|e| e.to_string())?;

    let export = build_catalog_export(&apps, &live, &staged_media);
    fs::write(
        root.join("catalog.json"),
        serde_json::to_vec_pretty(&export).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn build_catalog_export(
    apps: &[App],
    live: &LiveFacts,
    staged_media: &MediaManifest,
) -> serde_json::Value {
    let rows = apps
        .iter()
        .map(|a| {
            let mut f = live.apps.get(&a.id).cloned().unwrap_or_default();
            f.installs.resize(a.install.len(), None);
            f.other_systems.resize(a.other_systems.len(), None);
            if let Some(entry) = staged_media.apps.get(&a.id) {
                f.media = Some(entry.live.clone());
            }
            serde_json::json!({"catalog": a, "live": f})
        })
        .collect::<Vec<_>>();
    let mut export = serde_json::json!({
        "schema_version": 1,
        "generated_at": if live.generated_at.is_empty() {
            chrono::Utc::now().to_rfc3339()
        } else {
            live.generated_at.clone()
        },
        "apps": rows
    });
    // Additive: launchers that do not know the field ignore it, and a catalog without it is valid.
    if let Some(launcher) = &live.launcher {
        export["launcher"] = serde_json::json!(launcher);
    }
    export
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
        assert!(html.contains("<code class=\"cmd\">wordcraft-bin</code>"));
        assert!(!html.contains("yay"));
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

    #[test]
    fn app_page_works_on_appears_above_install_with_exact_formats_and_links() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let wc = apps.iter().find(|a| a.id == "wordcraft").unwrap();
        let mut facts = AppFacts {
            version: Some("v0.21.0".into()),
            installs: vec![Some(crate::live::AssetFact {
                name: "wordcraft-0.21.0-linux-x86_64.AppImage".into(),
                url: "https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-linux-x86_64.AppImage".into(),
                size: 161_446_392,
                sha256: None,
                checksum: None,
            })],
            other_systems: vec![
                Some(OtherAssetFact {
                    name: "wordcraft-0.21.0-macos-universal.dmg".into(),
                    url: "https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-macos-universal.dmg".into(),
                    size: 352_929_542,
                    sha256: None,
                }),
                Some(OtherAssetFact {
                    name: "wordcraft-0.21.0-windows-x64.msi".into(),
                    url: "https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-windows-x64.msi".into(),
                    size: 136_224_768,
                    sha256: None,
                }),
                None, // Simulate missing Windows ARM64 file in live check
            ],
            ..Default::default()
        };
        facts.installs.resize(
            wc.install.len(),
            Some(crate::live::AssetFact {
                name: "pkg".into(),
                url: "https://github.com/storytold/wordcraft/releases/download/v0.21.0/pkg".into(),
                size: 1,
                sha256: None,
                checksum: None,
            }),
        );

        let html = page(wc, &facts, None);
        let works_pos = html
            .find("<h2 id=\"works-on-heading\">Works on</h2>")
            .unwrap();
        let install_pos = html.find("<section id=\"install\"").unwrap();
        assert!(works_pos < install_pos);
        assert!(html.contains("AppImage, Flatpak, Arch, deb, rpm, tarball"));
        assert!(html.contains("x86_64, ARM64"));
        assert!(html.contains("href=\"https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-macos-universal.dmg\">Universal (Intel and Apple silicon)</a>"));
        assert!(html.contains("href=\"https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-windows-x64.msi\">x64</a>"));
        // Missing live ARM64 asset must not be claimed
        assert!(!html.contains(">ARM64</a>"));

        // Linux-only app must not show macOS or Windows in Works on
        let archtoys = apps.iter().find(|a| a.id == "archtoys").unwrap();
        let at_html = page(archtoys, &AppFacts::default(), None);
        assert!(at_html.contains("AppImage, Arch, deb, rpm, tarball"));
        assert!(!at_html.contains("<dt>macOS</dt>"));
        assert!(!at_html.contains("<dt>Windows</dt>"));

        // Separate Apple silicon + Intel app shows both labels
        let nc = apps.iter().find(|a| a.id == "notecraft").unwrap();
        let nc_html = page(nc, &AppFacts::default(), None);
        assert!(nc_html.contains("Apple silicon (M chips)</a>, <a class=\"works-link\" href=\"https://github.com/AlienTechSoftware/notecraft/releases/latest\">Intel</a>"));
    }

    #[test]
    fn index_renders_card_systems_and_filter_controls() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let html = render_index(&apps, &LiveFacts::default(), &MediaManifest::default());
        assert!(html.contains("<p class=\"card-systems\">Linux · macOS · Windows</p>"));
        assert!(html.contains("<p class=\"card-systems\">Linux</p>"));
        assert!(html.contains("data-systems=\"linux macos windows\""));
        assert!(html.contains("data-linux-packages=\"appimage flatpak arch deb rpm\""));
        assert!(html.contains("data-system=\"linux\""));
        assert!(html.contains("id=\"package-filter\" hidden"));
        assert!(html.contains("data-system=\"macos\""));
        assert!(html.contains("data-system=\"windows\""));
        assert!(html.contains("data-package=\"appimage\""));
        assert!(html.contains("data-package=\"flatpak\""));
        assert!(html.contains("data-package=\"arch\""));
        assert!(html.contains("data-package=\"deb\""));
        assert!(html.contains("data-package=\"rpm\""));
        assert!(!html.contains("<select"));
    }

    #[test]
    fn catalog_json_export_aligns_other_systems_and_keeps_schema_version_one() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let wc = apps.iter().find(|a| a.id == "wordcraft").unwrap();
        let mut live = LiveFacts {
            generated_at: "2026-12-17T12:00:00Z".into(),
            ..Default::default()
        };
        live.apps.insert(
            "wordcraft".into(),
            AppFacts {
                other_systems: vec![Some(OtherAssetFact {
                    name: "wordcraft-0.21.0-macos-universal.dmg".into(),
                    url: "https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-macos-universal.dmg".into(),
                    size: 123,
                    sha256: Some("c".repeat(64)),
                })],
                ..Default::default()
            },
        );
        let export =
            build_catalog_export(std::slice::from_ref(wc), &live, &MediaManifest::default());
        assert_eq!(export["schema_version"], 1);
        let entry = &export["apps"][0];
        assert_eq!(
            entry["catalog"]["other_systems"].as_array().unwrap().len(),
            wc.other_systems.len()
        );
        let live_other = entry["live"]["other_systems"].as_array().unwrap();
        assert_eq!(live_other.len(), wc.other_systems.len());
        assert_eq!(
            live_other[0]["name"],
            "wordcraft-0.21.0-macos-universal.dmg"
        );
        assert!(live_other[1].is_null());
        assert!(live_other[2].is_null());
    }

    /// Launchers up to 0.3.0 read the same file. They drop fields that they do not know, but refuse
    /// a whole app when a field that they know has a value that they do not allow.
    #[test]
    fn the_export_stays_readable_for_launcher_0_3_0() {
        let apps = read_dir(Path::new("../../catalog")).unwrap();
        let export = build_catalog_export(&apps, &LiveFacts::default(), &MediaManifest::default());
        assert_eq!(export["schema_version"], 1);
        let mut named = 0;
        for row in export["apps"].as_array().unwrap() {
            for choice in row["catalog"]["install"].as_array().unwrap() {
                let kind = choice["kind"].as_str().unwrap();
                let from_repository = matches!(kind, "aur" | "flathub");
                assert_eq!(choice["package"].is_string(), from_repository, "{choice}");
                assert_eq!(choice["asset"].is_string(), !from_repository, "{choice}");
                named += usize::from(choice["installed_as"].is_string());
            }
        }
        assert!(named > 0);
    }

    #[test]
    fn catalog_json_export_names_the_launcher_release_only_when_known() {
        let mut live = LiveFacts {
            generated_at: "2026-12-17T12:00:00Z".into(),
            ..Default::default()
        };
        let none = build_catalog_export(&[], &live, &MediaManifest::default());
        assert_eq!(none["schema_version"], 1);
        assert!(none.get("launcher").is_none());

        live.launcher = Some(crate::live::LauncherFacts {
            version: "0.1.1".into(),
            released: Some("2026-12-18T00:00:00Z".into()),
        });
        let some = build_catalog_export(&[], &live, &MediaManifest::default());
        assert_eq!(some["schema_version"], 1);
        assert_eq!(some["launcher"]["version"], "0.1.1");
        assert_eq!(some["launcher"]["released"], "2026-12-18T00:00:00Z");
    }

    #[test]
    fn older_live_facts_file_without_the_launcher_still_reads() {
        let old = br#"{"generated_at":"2026-12-17T00:00:00Z","apps":{}}"#;
        let live: LiveFacts = serde_json::from_slice(old).unwrap();
        assert!(live.launcher.is_none());
    }
}
