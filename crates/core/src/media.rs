use crate::{
    catalog::{Catalog, Picture},
    network::{self, NetworkConfig},
    store::{self, Store},
    AppId, Screenshot,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

pub(crate) const MAX_SCREENSHOT_CACHE: u64 = 100 * 1024 * 1024;

pub(crate) fn load_icons(cache_home: &Path, catalog: &Catalog) -> BTreeMap<String, Arc<[u8]>> {
    let embedded = parse_embedded(include_bytes!("../assets/icons.bin"));
    let mut result = BTreeMap::new();
    let cache_dir = cache_home.join(crate::platform::DIR_NAME).join("icons");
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

pub(crate) fn load_installed_icons(
    store: &Store,
    records: &BTreeMap<String, crate::store::InstalledRecord>,
    icons: &mut BTreeMap<String, Arc<[u8]>>,
) {
    for (id, record) in records {
        if icons.contains_key(id) || record.icon.as_deref() != Some("icon.png") {
            continue;
        }
        let Ok(app_dir) = store.app_dir(&AppId(id.clone())) else {
            continue;
        };
        let path = app_dir.join("icon.png");
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() || meta.len() == 0 || meta.len() > 64 * 1024 {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if valid_icon_png(&bytes) {
            icons.insert(id.clone(), Arc::from(bytes));
        }
    }
}

fn valid_icon_png(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 * 1024 {
        return false;
    }
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    let info = reader.info();
    if info.width != 96 || info.height != 96 {
        return false;
    }
    let Some(size) = reader.output_buffer_size() else {
        return false;
    };
    if size > 16 * 1024 * 1024 {
        return false;
    }
    let mut output = vec![0; size];
    reader.next_frame(&mut output).is_ok()
}

pub(crate) fn fetch_icon(
    agent: &ureq::Agent,
    config: &NetworkConfig,
    cache_home: &Path,
    id: &AppId,
    picture: &Picture,
    store: &Store,
) -> Result<Arc<[u8]>, String> {
    let bytes = fetch_picture(agent, config, picture, 64 * 1024)?;
    let dir = cache_home.join(crate::platform::DIR_NAME).join("icons");
    if let Ok(_lock) = store.acquire_lock_wait() {
        if store::ensure_dir(&dir).is_ok() {
            let _ = store::atomic_write(&dir.join(format!("{}.png", id.0)), &bytes, 0o600);
        }
    }
    Ok(Arc::from(bytes))
}

pub(crate) fn screenshots(
    agent: &ureq::Agent,
    config: &NetworkConfig,
    cache_home: &Path,
    id: &AppId,
    catalog: &Catalog,
    store: &Store,
) -> (Vec<Screenshot>, Option<String>) {
    let Some(app) = catalog.apps.iter().find(|app| app.app.id == id.0) else {
        return (
            Vec::new(),
            Some("The app is not in the catalog; refresh the catalog and try again".into()),
        );
    };
    let dir = cache_home
        .join(crate::platform::DIR_NAME)
        .join("screenshots");
    let mut images = Vec::new();
    let mut error = None;
    for (index, picture) in app.screenshots.iter().enumerate() {
        let path = dir.join(format!("{}-{index}.png", id.0));
        let bytes = if let Some(bytes) = read_checked(&path, picture) {
            bytes
        } else {
            match fetch_picture(agent, config, picture, 1024 * 1024) {
                Ok(bytes) => {
                    if let Ok(_lock) = store.acquire_lock_wait() {
                        if cache_screenshot(&dir, &path, &bytes, MAX_SCREENSHOT_CACHE).is_err() {
                            error.get_or_insert_with(|| {
                                "A screenshot could not be cached; free space and try again".into()
                            });
                        }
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

pub(crate) fn cache_screenshot(
    dir: &Path,
    path: &Path,
    bytes: &[u8],
    limit: u64,
) -> Result<(), String> {
    let incoming = bytes.len() as u64;
    if incoming > limit {
        return Err("The screenshot is larger than the cache limit".into());
    }
    store::ensure_dir(dir)?;
    let mut files = Vec::new();
    let mut total = 0u64;
    let mut pending = vec![dir.to_path_buf()];
    let mut visited = 0usize;
    while let Some(folder) = pending.pop() {
        let entries =
            fs::read_dir(&folder).map_err(|_| "The screenshot cache could not be inspected")?;
        for entry in entries {
            visited += 1;
            if visited > 20_000 {
                return Err("The screenshot cache contains too many files".into());
            }
            let entry = entry.map_err(|_| "The screenshot cache could not be inspected")?;
            let entry_path = entry.path();
            let meta = fs::symlink_metadata(&entry_path)
                .map_err(|_| "The screenshot cache could not be inspected")?;
            if meta.file_type().is_dir() {
                pending.push(entry_path);
            } else if meta.file_type().is_file() {
                if entry_path == path {
                    continue;
                }
                let size = meta.len();
                let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                total = total.saturating_add(size);
                files.push((modified, entry_path, size));
            }
        }
    }
    if total.saturating_add(incoming) > limit {
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (_, old_path, size) in files {
            if total.saturating_add(incoming) <= limit {
                break;
            }
            if fs::remove_file(&old_path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
    if total.saturating_add(incoming) > limit {
        return Err("A screenshot could not be cached; free space and try again".into());
    }
    store::atomic_write(path, bytes, 0o600)
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn cache_size(dir: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return 0;
    };
    if !meta.file_type().is_dir() {
        return MAX_SCREENSHOT_CACHE;
    }
    let mut pending = vec![dir.to_path_buf()];
    let mut total = 0u64;
    let mut visited = 0usize;
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            return MAX_SCREENSHOT_CACHE;
        };
        for entry in entries {
            visited += 1;
            if visited > 20_000 {
                return MAX_SCREENSHOT_CACHE;
            }
            let Ok(entry) = entry else {
                return MAX_SCREENSHOT_CACHE;
            };
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                return MAX_SCREENSHOT_CACHE;
            };
            if meta.file_type().is_dir() {
                pending.push(entry.path());
            } else if meta.file_type().is_file() {
                total = total.saturating_add(meta.len());
                if total >= MAX_SCREENSHOT_CACHE {
                    return MAX_SCREENSHOT_CACHE;
                }
            }
        }
    }
    total
}
fn read_checked(path: &Path, picture: &Picture) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() != picture.size {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    valid_picture(&bytes, picture).then_some(bytes)
}
pub(crate) fn fetch_picture(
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
pub(crate) fn valid_picture(bytes: &[u8], picture: &Picture) -> bool {
    if bytes.len() as u64 != picture.size || sha256(bytes) != picture.sha256 {
        return false;
    }
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    let info = reader.info();
    if info.width != picture.width
        || info.height != picture.height
        || info.width > 2000
        || info.height > 2000
    {
        return false;
    }
    let Some(size) = reader.output_buffer_size() else {
        return false;
    };
    if size > 16 * 1024 * 1024 {
        return false;
    }
    let mut output = vec![0; size];
    reader.next_frame(&mut output).is_ok()
}
fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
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
