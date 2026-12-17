use oxideshelf_catalog::{read_dir, App};
use serde::{Deserialize, Serialize};
use std::fs;

fn catalog_dir() -> std::path::PathBuf {
    std::env::var_os("OXIDESHELF_CATALOG_DIR")
        .map(Into::into)
        .unwrap_or_else(|| "catalog".into())
}

#[derive(Default, Serialize, Deserialize)]
struct Facts {
    #[serde(default)]
    apps: std::collections::BTreeMap<String, Fact>,
    #[serde(default)]
    warnings: Vec<String>,
}
#[derive(Default, Serialize, Deserialize)]
struct Fact {
    stars: u64,
    version: String,
    released: String,
    last_commit: String,
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    match cmd.as_str() {
        "check" => {
            let apps = read_dir(&catalog_dir())?;
            println!("{} catalog entries valid", apps.len());
        }
        "check-live" => live()?,
        "site" => site()?,
        _ => return Err("usage: cargo run -p xtask -- check|check-live|site".into()),
    }
    Ok(())
}
fn live() -> Result<(), String> {
    let apps = read_dir(&catalog_dir())?;
    let mut f = Facts::default();
    let agent = ureq::AgentBuilder::new()
        .user_agent("oxideshelf-check/0.1")
        .build();
    for a in apps {
        if let Err(e) = live_app(&agent, &a, &mut f) {
            f.warnings.push(format!("{}: {e}", a.id));
        }
    }
    fs::create_dir_all(".cache").map_err(|e| e.to_string())?;
    fs::write(
        ".cache/live.json",
        serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("{} live checks need attention", f.warnings.len());
    Ok(())
}
fn get(agent: &ureq::Agent, url: &str) -> Result<ureq::Response, String> {
    let mut r = agent.get(url);
    if let Ok(t) = std::env::var("GITHUB_TOKEN") {
        r = r.set("Authorization", &format!("Bearer {t}"));
    }
    r.call().map_err(|e| e.to_string())
}
fn live_app(agent: &ureq::Agent, a: &App, f: &mut Facts) -> Result<(), String> {
    let base = format!("https://api.github.com/repos/{}", a.repo);
    let repo: serde_json::Value = get(agent, &base)?.into_json().map_err(|e| e.to_string())?;
    if repo["archived"].as_bool().unwrap_or(true) {
        return Err("repository missing or archived".into());
    }
    let commits: Vec<serde_json::Value> = get(agent, &format!("{base}/commits?per_page=1"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let date = commits
        .first()
        .and_then(|v| v["commit"]["committer"]["date"].as_str())
        .unwrap_or("");
    let cutoff = chrono::Utc::now() - chrono::Duration::days(90);
    if chrono::DateTime::parse_from_rfc3339(date)
        .map(|d| d.with_timezone(&chrono::Utc) < cutoff)
        .unwrap_or(true)
    {
        return Err("no commit in the last 90 days".into());
    }
    let releases: Vec<serde_json::Value> = get(agent, &format!("{base}/releases?per_page=20"))?
        .into_json()
        .map_err(|e| e.to_string())?;
    let rel = releases
        .iter()
        .find(|r| {
            !r["draft"].as_bool().unwrap_or(true) && !r["prerelease"].as_bool().unwrap_or(false)
        })
        .ok_or("no stable release")?;
    let assets = rel["assets"].as_array().cloned().unwrap_or_default();
    for i in &a.install {
        if let Some(p) = &i.asset {
            let re = regex::Regex::new(p).map_err(|e| e.to_string())?;
            if assets
                .iter()
                .filter(|x| x["name"].as_str().map(|n| re.is_match(n)).unwrap_or(false))
                .count()
                != 1
            {
                return Err(format!(
                    "asset pattern {p} did not match exactly one release asset"
                ));
            }
        }
    }
    if let Some(sum) = &a.verify.checksums {
        if !assets.iter().any(|x| x["name"].as_str() == Some(sum)) {
            return Err(format!("checksum asset {sum} missing"));
        }
    }
    f.apps.insert(
        a.id.clone(),
        Fact {
            stars: repo["stargazers_count"].as_u64().unwrap_or(0),
            version: rel["tag_name"].as_str().unwrap_or("").into(),
            released: rel["published_at"].as_str().unwrap_or("").into(),
            last_commit: date.into(),
        },
    );
    Ok(())
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn site() -> Result<(), String> {
    let apps = read_dir(&catalog_dir())?;
    let facts = fs::read(".cache/live.json")
        .ok()
        .and_then(|b| serde_json::from_slice::<Facts>(&b).ok())
        .unwrap_or_default();
    fs::create_dir_all("dist/apps").map_err(|e| e.to_string())?;
    fs::create_dir_all("dist/assets").map_err(|e| e.to_string())?;
    fs::write("dist/assets/site.css", CSS).map_err(|e| e.to_string())?;
    fs::write("dist/assets/site.js", JS).map_err(|e| e.to_string())?;
    let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
    for a in &apps {
        for product in &a.replaces {
            groups.entry(product.clone()).or_default().push(format!("<article><h3><a href=\"apps/{}.html\">{}</a></h3><p>{}</p><small>{} · {}</small></article>",esc(&a.id),esc(&a.name),esc(&a.summary),esc(&a.category),esc(&a.status)));
        }
        app_page(a, &facts)?;
    }
    let body = groups
        .into_iter()
        .map(|(k, v)| format!("<section><h2>{}</h2>{}</section>", esc(&k), v.join("")))
        .collect::<String>();
    let html=format!("{HEAD}<main><h1>Oxideshelf</h1><p>Rust alternatives to Microsoft apps on Linux.</p><label>Search <input id=\"search\" type=\"search\"></label><div id=\"catalog\">{body}</div></main>{FOOT}");
    fs::write("dist/index.html", html).map_err(|e| e.to_string())?;
    let export = serde_json::json!({"schema_version":1,"apps":apps});
    fs::write(
        "dist/catalog.json",
        serde_json::to_vec_pretty(&export).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
fn app_page(a: &App, f: &Facts) -> Result<(), String> {
    let installs = a
        .install
        .iter()
        .map(|i| {
            format!(
                "<li>{} ({}) — {}</li>",
                esc(&i.kind),
                esc(&i.arch),
                esc(i.asset.as_deref().or(i.package.as_deref()).unwrap_or(""))
            )
        })
        .collect::<String>();
    let fact = f.apps.get(&a.id);
    let facts = fact
        .map(|x| {
            format!(
                "<p>Latest release: {} ({}) · {} stars · last commit {}</p>",
                esc(&x.version),
                esc(&x.released),
                x.stars,
                esc(&x.last_commit)
            )
        })
        .unwrap_or_else(|| "<p>Live release details unavailable; needs a check.</p>".into());
    let body=format!("<main><p><a href=\"../index.html\">All apps</a></p><h1>{}</h1><p>{}</p><p>Status: {}. {}</p><h2>Install on Linux</h2><ul>{installs}</ul><p>Account: {} · Licence: {}</p><p>Checksums: {} · Signature: {} {}</p><h2>Caveats</h2><ul>{}</ul>{facts}<p><a href=\"https://github.com/{}\">Source: {}</a></p><p>Checked: {}</p></main>",esc(&a.name),esc(&a.summary),esc(&a.status),esc(&a.status_reason),esc(&a.account),esc(&a.license),esc(a.verify.checksums.as_deref().unwrap_or("none")),esc(&a.verify.signature),esc(&a.verify.signature_note),a.caveats.iter().map(|x|format!("<li>{}</li>",esc(x))).collect::<String>(),esc(&a.repo),esc(&a.repo),esc(&a.checked));
    fs::write(
        format!("dist/apps/{}.html", a.id),
        format!("{HEAD}{body}{FOOT}"),
    )
    .map_err(|e| e.to_string())
}
const HEAD:&str="<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Oxideshelf</title><link rel=\"stylesheet\" href=\"/oxideshelf/assets/site.css\"><script defer src=\"/oxideshelf/assets/site.js\"></script><body><header><a href=\"/oxideshelf/\">Oxideshelf</a></header>";
const FOOT:&str="<footer>MIT. Independent project; not affiliated with Microsoft or listed projects. Being listed is not a security audit.</footer></body></html>";
const CSS:&str="*{box-sizing:border-box}body{margin:0 auto;max-width:900px;padding:1rem;font:1rem/1.6 system-ui;color:#172321;background:#f5f4ed}header,footer{padding:1rem 0;border-bottom:1px solid #9aa}footer{border:0;border-top:1px solid #9aa;margin-top:3rem}a{color:#075b50}article{padding:.3rem 1rem;margin:.5rem 0;background:#fff;border-left:4px solid #397d6d}input{font:inherit}@media(prefers-color-scheme:dark){body{color:#e5eee9;background:#15201e}a{color:#82d8c1}article{background:#202d2a}}";
const JS:&str="const s=document.querySelector('#search');if(s)s.addEventListener('input',()=>document.querySelectorAll('article').forEach(a=>a.hidden=!a.textContent.toLowerCase().includes(s.value.toLowerCase())));";
