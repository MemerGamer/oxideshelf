mod builtin;
mod http;
mod live;
mod media;
mod readme;
mod site;
use std::path::PathBuf;
fn catalog_dir() -> PathBuf {
    std::env::var_os("OXIDESHELF_CATALOG_DIR")
        .map(Into::into)
        .unwrap_or_else(|| "catalog".into())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
fn run() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("check") => {
            let a = oxideshelf_catalog::read_dir(&catalog_dir())?;
            println!("{} catalog entries valid", a.len());
            // The README lists the real catalog, not a fixture.
            if std::env::var_os("OXIDESHELF_CATALOG_DIR").is_none() {
                readme::check(&a)?;
            }
            Ok(())
        }
        Some("check-live") => live::run(&catalog_dir()),
        Some("media") => media::run(&catalog_dir()),
        Some("readme") => readme::write(&catalog_dir()),
        Some("site") => site::run(&catalog_dir()),
        Some("snapshot") => {
            live::run(&catalog_dir())?;
            media::run(&catalog_dir())?;
            site::run(&catalog_dir())?;
            let catalog = std::fs::read("dist/catalog.json")
                .map_err(|e| format!("could not read the generated catalog: {e}"))?;
            let value = serde_json::from_slice(&catalog)
                .map_err(|e| format!("generated catalog is invalid: {e}"))?;
            let missing = builtin::missing_facts(&value);
            if !missing.is_empty() {
                return Err(format!(
                    "The built-in catalog was not changed, because the new one is incomplete:\n{}\nSet GITHUB_TOKEN if GitHub refused requests; otherwise correct the catalog entry",
                    builtin::list(&missing)
                ));
            }
            let icons = icon_bundle(&catalog)?;
            std::fs::write(builtin::CATALOG, builtin::compact(&value))
                .map_err(|e| format!("could not refresh the launcher catalog snapshot: {e}"))?;
            std::fs::write(builtin::ICONS, icons)
                .map_err(|e| format!("could not refresh built-in catalog icons: {e}"))?;
            println!("Launcher catalog snapshot refreshed");
            Ok(())
        }
        Some("check-snapshot") => builtin::run(&catalog_dir()),
        _ => Err("usage: cargo run -p xtask -- check|check-live|media|readme|site|snapshot|check-snapshot".into()),
    }
}

fn icon_bundle(catalog: &[u8]) -> Result<Vec<u8>, String> {
    use sha2::{Digest, Sha256};
    let value: serde_json::Value = serde_json::from_slice(catalog)
        .map_err(|e| format!("generated catalog is invalid: {e}"))?;
    let mut bundle = b"OXICON1\0".to_vec();
    for row in value
        .get("apps")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(id) = row
            .pointer("/catalog/id")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let Some(icon) = row.pointer("/live/media/icon") else {
            continue;
        };
        let Some(path) = icon.get("path").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(hash) = icon.get("sha256").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(size) = icon.get("size").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Some(width) = icon.get("width").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let Some(height) = icon.get("height").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        if !valid_id(id)
            || !safe_media_path(path)
            || size == 0
            || size > 64 * 1024
            || width != 96
            || height != 96
            || hash.len() != 64
        {
            continue;
        }
        let image_path = std::path::Path::new("dist").join(path);
        let Ok(bytes) = std::fs::read(image_path) else {
            continue;
        };
        if bytes.len() as u64 != size
            || bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n")
            || bytes.len() < 24
            || u32::from_be_bytes(bytes[16..20].try_into().unwrap_or([0; 4])) != 96
            || u32::from_be_bytes(bytes[20..24].try_into().unwrap_or([0; 4])) != 96
            || Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                != hash
        {
            continue;
        }
        let id_len = u16::try_from(id.len()).map_err(|_| "catalog id is too long")?;
        let data_len = u32::try_from(bytes.len()).map_err(|_| "icon is too large")?;
        bundle.extend_from_slice(&id_len.to_be_bytes());
        bundle.extend_from_slice(&data_len.to_be_bytes());
        bundle.extend_from_slice(id.as_bytes());
        bundle.extend_from_slice(&bytes);
    }
    Ok(bundle)
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn safe_media_path(path: &str) -> bool {
    path.starts_with("media/")
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}
