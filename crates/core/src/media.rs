use crate::{
    catalog::{Catalog, Picture},
    network::{self, NetworkConfig},
    store, AppId, Screenshot,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

const MAX_SCREENSHOT_CACHE: u64 = 100 * 1024 * 1024;

pub(crate) fn load_icons(cache_home: &Path, catalog: &Catalog) -> BTreeMap<String, Arc<[u8]>> {
    let embedded = parse_embedded(include_bytes!("../assets/icons.bin"));
    let mut result = BTreeMap::new();
    let cache_dir = cache_home.join("oxideshelf/icons");
    for app in &catalog.apps {
        let Some(picture) = &app.icon else { continue };
        let path = cache_dir.join(format!("{}.png", app.app.id));
        let cached = read_checked(&path, picture).map(Arc::from);
        let icon = cached.or_else(|| {
            embedded
                .get(&app.app.id)
                .filter(|bytes| valid_picture(bytes, picture))
                .cloned()
        });
        if let Some(icon) = icon {
            result.insert(app.app.id.clone(), icon);
        }
    }
    result
}

fn parse_embedded(bytes: &[u8]) -> BTreeMap<String, Arc<[u8]>> {
    let mut out = BTreeMap::new();
    if bytes.get(..8) != Some(b"OXICON1\0") {
        return out;
    }
    let mut cursor = 8usize;
    while cursor + 6 <= bytes.len() {
        let id_len = u16::from_be_bytes([bytes[cursor], bytes[cursor + 1]]) as usize;
        let data_len = u32::from_be_bytes([
            bytes[cursor + 2],
            bytes[cursor + 3],
            bytes[cursor + 4],
            bytes[cursor + 5],
        ]) as usize;
        cursor += 6;
        let Some(end_id) = cursor.checked_add(id_len) else {
            break;
        };
        let Some(end_data) = end_id.checked_add(data_len) else {
            break;
        };
        if id_len == 0 || data_len == 0 || end_data > bytes.len() {
            break;
        }
        let Ok(id) = std::str::from_utf8(&bytes[cursor..end_id]) else {
            break;
        };
        if !AppId(id.to_owned()).is_valid() {
            break;
        }
        out.insert(id.to_owned(), Arc::from(&bytes[end_id..end_data]));
        cursor = end_data;
    }
    out
}

pub(crate) fn fetch_icon(
    agent: &ureq::Agent,
    config: &NetworkConfig,
    cache_home: &Path,
    id: &AppId,
    picture: &Picture,
) -> Result<Arc<[u8]>, String> {
    let bytes = fetch_picture(agent, config, picture, 64 * 1024)?;
    let dir = cache_home.join("oxideshelf/icons");
    store::ensure_dir(&dir)?;
    store::atomic_write(&dir.join(format!("{}.png", id.0)), &bytes, 0o600)?;
    Ok(Arc::from(bytes))
}

pub(crate) fn screenshots(
    agent: &ureq::Agent,
    config: &NetworkConfig,
    cache_home: &Path,
    id: &AppId,
    catalog: &Catalog,
) -> (Vec<Screenshot>, Option<String>) {
    let Some(app) = catalog.apps.iter().find(|app| app.app.id == id.0) else {
        return (
            Vec::new(),
            Some("The app is not in the catalog; refresh the catalog and try again".into()),
        );
    };
    let dir = cache_home.join("oxideshelf/screenshots");
    let mut images = Vec::new();
    let mut error = None;
    for (index, picture) in app.screenshots.iter().enumerate() {
        let path = dir.join(format!("{}-{index}.png", id.0));
        let bytes = if let Some(bytes) = read_checked(&path, picture) {
            bytes
        } else {
            match fetch_picture(agent, config, picture, 1024 * 1024) {
                Ok(bytes) => {
                    let used = cache_size(&dir);
                    if used.saturating_add(bytes.len() as u64) <= MAX_SCREENSHOT_CACHE {
                        if store::ensure_dir(&dir)
                            .and_then(|_| store::atomic_write(&path, &bytes, 0o600))
                            .is_err()
                        {
                            error.get_or_insert_with(|| {
                                "A screenshot could not be cached; free space and try again".into()
                            });
                        }
                    } else {
                        error.get_or_insert_with(|| "The screenshot cache is full; remove cached screenshots and try again".into());
                    }
                    bytes
                }
                Err(message) => {
                    error.get_or_insert(message);
                    continue;
                }
            }
        };
        images.push(Screenshot {
            png: Arc::from(bytes),
            alt: picture.alt.clone(),
        });
    }
    (images, error)
}

fn cache_size(dir: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if !meta.file_type().is_dir() {
        return MAX_SCREENSHOT_CACHE;
    }
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            meta.file_type().is_file().then_some(meta.len())
        })
        .fold(0u64, u64::saturating_add)
}
fn read_checked(path: &Path, picture: &Picture) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() != picture.size {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    valid_picture(&bytes, picture).then_some(bytes)
}
fn fetch_picture(
    agent: &ureq::Agent,
    config: &NetworkConfig,
    picture: &Picture,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let response = network::fetch_media(agent, &picture.path, config)?;
    let bytes = network::read_limited(response.response, limit)?;
    if bytes.len() as u64 != picture.size || !valid_picture(&bytes, picture) {
        return Err(
            "The picture did not match the catalog; refresh the catalog and try again".into(),
        );
    }
    Ok(bytes)
}
fn valid_picture(bytes: &[u8], picture: &Picture) -> bool {
    if bytes.len() as u64 != picture.size || sha256(bytes) != picture.sha256 {
        return false;
    }
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n") || bytes.len() < 24 {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap_or([0; 4]));
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap_or([0; 4]));
    width == picture.width && height == picture.height && width <= 2000 && height <= 2000
}
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
pub(crate) fn picture_for_test(
    path: &str,
    data: &[u8],
    width: u32,
    height: u32,
    alt: &str,
) -> Picture {
    Picture {
        path: path.into(),
        sha256: sha256(data),
        size: data.len() as u64,
        width,
        height,
        alt: alt.into(),
    }
}
