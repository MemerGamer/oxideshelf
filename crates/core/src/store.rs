use crate::{
    platform::{self, lock_file, FileLock, DIR_NAME},
    AppId, Paths,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

const MAX_INSTALLED_BYTES: u64 = 1024 * 1024;
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstalledRecord {
    pub version: String,
    pub released: Option<String>,
    pub repo: String,
    pub signature: String,
    pub sha256: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<oxideshelf_catalog::Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    apps: BTreeMap<String, InstalledRecord>,
}
impl Default for Manifest {
    fn default() -> Self {
        Self {
            schema_version: 1,
            apps: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Store {
    pub base: PathBuf,
    /// The apps are `.app` folders (macOS) and not one file each. Only tests change this, to test
    /// the folders on other systems.
    pub bundles: bool,
}
impl Store {
    pub fn new(xdg_data: &Path) -> Self {
        Self {
            base: xdg_data.join(DIR_NAME),
            bundles: platform::BUNDLES,
        }
    }
    pub fn apps_dir(&self) -> PathBuf {
        self.base.join("apps")
    }
    /// The folder of the apps themselves. On Linux it is `apps_dir`, where each app has a folder
    /// of its own. On macOS it is `~/Applications/Oxideshelf` and holds the `.app` folders, while
    /// `apps_dir` keeps the downloads and icons.
    pub fn bundles_dir(&self) -> PathBuf {
        let data_dir = self.base.parent().unwrap_or(&self.base).to_owned();
        platform::apps_dir(&Paths {
            cache_dir: data_dir.clone(),
            data_dir,
        })
    }
    pub fn app_dir(&self, id: &AppId) -> Result<PathBuf, String> {
        if !id.is_valid() {
            return Err("The app id is invalid".into());
        }
        Ok(self.apps_dir().join(&id.0))
    }
    pub fn manifest_path(&self) -> PathBuf {
        self.base.join("installed.json")
    }

    pub fn read(&self) -> Result<BTreeMap<String, InstalledRecord>, String> {
        let path = self.manifest_path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
            Err(_) => return Err("The installed-app record could not be read".into()),
        };
        if !meta.file_type().is_file() || meta.len() > MAX_INSTALLED_BYTES {
            return Err("The installed-app record is damaged".into());
        }
        let bytes = fs::read(&path).map_err(|_| "The installed-app record could not be read")?;
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|_| "The installed-app record is damaged")?;
        if manifest.schema_version != 1 {
            return Err("The installed-app record uses an unsupported format".into());
        }
        for (id, record) in &manifest.apps {
            if !AppId(id.clone()).is_valid()
                || !valid_record_file(&record.file, self.bundles)
                || record
                    .icon
                    .as_deref()
                    .is_some_and(|icon| icon != "icon.png")
                || !valid_digest(&record.sha256)
                || record.repo.split('/').count() != 2
            {
                return Err("The installed-app record contains invalid paths or fields".into());
            }
        }
        Ok(manifest.apps)
    }
    pub fn write(&self, apps: &BTreeMap<String, InstalledRecord>) -> Result<(), String> {
        ensure_dir(&self.base)?;
        let manifest = Manifest {
            schema_version: 1,
            apps: apps.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|_| "The installed-app record could not be encoded")?;
        let path = self.manifest_path();
        atomic_write(&path, &bytes, 0o600)
    }
    #[cfg(test)]
    pub fn acquire_lock(&self) -> Result<FileLock, String> {
        ensure_dir(&self.base)?;
        let path = self.base.join("launcher.lock");
        lock_file(
            path,
            Duration::ZERO,
            "The data-folder lock is not a regular file",
            "Oxideshelf could not open its data-folder lock",
            "Oxideshelf could not inspect its data-folder lock",
            "Oxideshelf could not lock its data folder",
        )?
        .ok_or_else(|| {
            "Another Oxideshelf launcher is changing files; try again when it finishes".into()
        })
    }
    pub fn acquire_lock_wait(&self) -> Result<FileLock, String> {
        ensure_dir(&self.base)?;
        lock_file(
            self.base.join("launcher.lock"),
            Duration::from_secs(5),
            "The data-folder lock is not a regular file",
            "Oxideshelf could not open its data-folder lock",
            "Oxideshelf could not inspect its data-folder lock",
            "Oxideshelf could not lock its data folder",
        )?
        .ok_or_else(|| {
            "Another Oxideshelf launcher is changing files; try again when it finishes".into()
        })
    }
    pub fn acquire_app_lock(&self, id: &AppId) -> Result<FileLock, String> {
        if !id.is_valid() {
            return Err("The app id is invalid".into());
        }
        ensure_dir(&self.base)?;
        let locks = self.base.join("locks");
        ensure_dir(&locks)?;
        lock_file(
            locks.join(format!("{}.lock", id.0)),
            Duration::ZERO,
            "An app-operation lock is not a regular file",
            "Oxideshelf could not open an app-operation lock",
            "Oxideshelf could not inspect an app-operation lock",
            "Oxideshelf could not lock an app folder",
        )?
        .ok_or_else(|| {
            "This app already has a file operation in progress; wait for it to finish".into()
        })
    }
    pub fn try_acquire_app_lock(&self, id: &AppId) -> Result<Option<FileLock>, String> {
        if !id.is_valid() {
            return Err("The app id is invalid".into());
        }
        ensure_dir(&self.base)?;
        let locks = self.base.join("locks");
        ensure_dir(&locks)?;
        lock_file(
            locks.join(format!("{}.lock", id.0)),
            Duration::ZERO,
            "An app-operation lock is not a regular file",
            "Oxideshelf could not open an app-operation lock",
            "Oxideshelf could not inspect an app-operation lock",
            "Oxideshelf could not lock an app folder",
        )
    }
    pub fn recover(&self) -> Result<Vec<(AppId, String)>, String> {
        let candidates = {
            let _lock = self.acquire_lock_wait()?;
            let records = self.read()?;
            let mut ids: BTreeSet<String> = records.keys().cloned().collect();
            let apps = self.apps_dir();
            match fs::symlink_metadata(&apps) {
                Ok(meta) if meta.file_type().is_dir() => {
                    let entries = fs::read_dir(&apps)
                        .map_err(|_| "Oxideshelf could not inspect app folders")?;
                    for entry in entries {
                        let entry =
                            entry.map_err(|_| "Oxideshelf could not inspect an app folder")?;
                        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                            continue;
                        };
                        if AppId(id.clone()).is_valid() {
                            ids.insert(id);
                        }
                    }
                }
                Ok(_) => return Err("The apps folder is not a real directory".into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("Oxideshelf could not inspect the apps folder".into()),
            }
            ids
        };
        let mut failures = Vec::new();
        for id in candidates {
            let app_id = AppId(id.clone());
            let _app_lock = match self.try_acquire_app_lock(&app_id) {
                Ok(Some(lock)) => lock,
                Ok(None) => continue,
                Err(error) => {
                    failures.push((app_id, error));
                    continue;
                }
            };
            let _global_lock = match self.acquire_lock_wait() {
                Ok(lock) => lock,
                Err(error) => {
                    failures.push((app_id, error));
                    continue;
                }
            };
            let records = self.read()?;
            if let Err(error) = self.recover_app(&app_id, records.get(&id)) {
                failures.push((app_id, error));
            }
        }
        Ok(failures)
    }
    fn recover_app(&self, app_id: &AppId, record: Option<&InstalledRecord>) -> Result<(), String> {
        let folder = self.app_dir(app_id)?;
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Ok(_) => {
                if record.is_some() {
                    return Err("An app folder is not a real directory".into());
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err("Oxideshelf could not inspect an app folder".into()),
        }
        if cfg!(windows) {
            return crate::platform::recover_app_folder(&folder, record.map(|r| r.sha256.as_str()));
        }
        let download = folder.join(".download.part");
        let current = folder.join("app.AppImage");
        let previous = folder.join(".previous.part");
        let removing = folder.join(".remove.part");
        let Some(record) = record else {
            clear_leftover(&download)?;
            clear_leftover(&removing)?;
            clear_leftover(&previous)?;
            if !self.bundles && !regular_file(&current)? {
                // An install that ended before it was recorded, or a removal that ended after.
                clear_leftover(&folder.join("icon.png"))?;
                if let Some(data_home) = self.base.parent() {
                    let _ = platform::remove_desktop(data_home, app_id);
                }
            }
            let _ = fs::remove_dir(&folder);
            return Ok(());
        };
        if !self.bundles && self.almost_installed(record, &download, &current, &previous)? {
            fs::rename(&download, &current)
                .map_err(|_| "Oxideshelf could not finish an interrupted install")?;
        } else {
            clear_leftover(&download)?;
        }
        // The app can have updated itself after the interruption. A file in place is therefore
        // never older than a file that was set aside, and it stays.
        let removal = regular_file(&removing)?;
        for aside in [&removing, &previous] {
            if regular_file(&current)? {
                clear_leftover(aside)?;
            } else if regular_file(aside)? {
                fs::rename(aside, &current).map_err(|_| {
                    "Oxideshelf could not restore the app after an interrupted change"
                })?;
            }
        }
        if removal {
            self.restore_menu_entry(app_id, record, &current);
        }
        Ok(())
    }
    /// Whether an install or update ended between its record and the last step, the rename of the
    /// checked download. An app that has replaced its file since then keeps that file.
    fn almost_installed(
        &self,
        record: &InstalledRecord,
        download: &Path,
        current: &Path,
        previous: &Path,
    ) -> Result<bool, String> {
        if file_hash(download)?.as_deref() != Some(record.sha256.as_str()) {
            return Ok(false);
        }
        let current = file_hash(current)?;
        Ok(current.is_none() || current == file_hash(previous)?)
    }
    /// A removal deletes the menu entry before it is recorded. The app works without the entry,
    /// so a failure here is not reported.
    fn restore_menu_entry(&self, id: &AppId, record: &InstalledRecord, program: &Path) {
        let Some(data_home) = self.base.parent() else {
            return;
        };
        let icon = program.with_file_name("icon.png");
        let icon = regular_file(&icon).unwrap_or(false).then_some(icon);
        let name = record.name.as_deref().unwrap_or(&id.0);
        let _ = platform::write_desktop(
            data_home,
            id,
            name,
            record.category,
            program,
            icon.as_deref(),
        );
    }
    pub fn ensure_app_dir(&self, id: &AppId) -> Result<PathBuf, String> {
        ensure_dir(&self.apps_dir())?;
        let dir = self.app_dir(id)?;
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_dir() => Ok(dir),
            Ok(_) => Err(
                "The app folder is not a real directory; remove the unexpected link and try again"
                    .into(),
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&dir).map_err(|_| "Oxideshelf could not create the app folder")?;
                Ok(dir)
            }
            Err(_) => Err("Oxideshelf could not inspect the app folder".into()),
        }
    }
    pub fn checked_app_file(&self, id: &AppId, filename: &str) -> Result<PathBuf, String> {
        if self.bundles {
            return self.checked_bundle(filename);
        }
        if !platform::valid_record_file(filename) {
            return Err("The installed-app record names an invalid file".into());
        }
        let dir = self.app_dir(id)?;
        let dir_meta = fs::symlink_metadata(&dir)
            .map_err(|_| "The app folder is missing; remove the app and install it again")?;
        if !dir_meta.file_type().is_dir() {
            return Err("The app folder is not a real directory".into());
        }
        let path = crate::platform::record_file_path(&dir, filename);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_file() {
                return Err("The app file is not a regular file".into());
            }
        }
        Ok(path)
    }
    /// The `.app` folder that a record names, if it is there and is a real folder.
    pub fn checked_bundle(&self, filename: &str) -> Result<PathBuf, String> {
        if !valid_bundle_name(filename) {
            return Err("The installed-app record names an invalid file".into());
        }
        let path = self.bundles_dir().join(filename);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_dir() => Ok(path),
            Ok(_) => Err(
                "The app is not a real folder; remove the unexpected link or file and try again"
                    .into(),
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err("The app folder is missing; remove the app and install it again".into())
            }
            Err(_) => Err("Oxideshelf could not inspect the app folder".into()),
        }
    }
}

/// What a record may name as its file: the app file on Linux, the `.app` folder on macOS.
fn valid_record_file(file: &str, bundles: bool) -> bool {
    if bundles {
        valid_bundle_name(file)
    } else {
        platform::valid_record_file(file)
    }
}

/// A single folder name for an app: `Name.app`, with no path, control characters or colon.
pub(crate) fn valid_bundle_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".app") else {
        return false;
    };
    !stem.is_empty()
        && !name.starts_with('.')
        && name.len() <= 128
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err("A launcher recovery path is not a regular file".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Oxideshelf could not inspect an app recovery file".into()),
    }
}
fn clear_leftover(path: &Path) -> Result<(), String> {
    if regular_file(path)? {
        fs::remove_file(path).map_err(|_| "Oxideshelf could not clear a leftover app file")?;
    }
    Ok(())
}
pub(crate) fn file_hash(path: &Path) -> Result<Option<String>, String> {
    if !regular_file(path)? {
        return Ok(None);
    }
    let mut file =
        File::open(path).map_err(|_| "Oxideshelf could not read an app recovery file")?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|_| "Oxideshelf could not read an app recovery file")?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(Some(
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

pub(crate) fn ensure_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err("A launcher data folder is not a real directory".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(|_| "Oxideshelf could not create a data folder")?;
            let meta = fs::symlink_metadata(path)
                .map_err(|_| "Oxideshelf could not inspect a data folder")?;
            if meta.file_type().is_dir() {
                Ok(())
            } else {
                Err("A launcher data folder is not a real directory".into())
            }
        }
        Err(_) => Err("Oxideshelf could not inspect a data folder".into()),
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or("A launcher file path is invalid")?;
    let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(".{name}.tmp-{}-{seq}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| "Oxideshelf could not create a temporary file")?;
    let result = (|| {
        file.write_all(bytes)
            .map_err(|_| "Oxideshelf could not write a file")?;
        file.sync_all()
            .map_err(|_| "Oxideshelf could not finish writing a file")?;
        set_mode(&temp, mode)?;
        fs::rename(&temp, path).map_err(|_| "Oxideshelf could not replace a file")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
#[cfg(unix)]
pub(crate) fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let permissions = fs::Permissions::from_mode(mode);
    fs::set_permissions(path, permissions)
        .map_err(|_| "Oxideshelf could not set file permissions".to_owned())
}
#[cfg(not(unix))]
pub(crate) fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_survives_a_write_and_the_data_folder_lock_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::new(dir.path());
        store.bundles = false;
        assert!(store.read().unwrap().is_empty());
        let mut apps = BTreeMap::new();
        apps.insert(
            "sample".to_owned(),
            InstalledRecord {
                version: "v1".into(),
                released: None,
                repo: "example/sample".into(),
                signature: "none".into(),
                sha256: "a".repeat(64),
                file: if cfg!(windows) {
                    "current/Sample.exe".into()
                } else {
                    "app.AppImage".into()
                },
                name: None,
                replaces: None,
                category: None,
                summary: None,
                homepage: None,
                license: None,
                icon: None,
            },
        );
        store.write(&apps).unwrap();
        assert_eq!(store.read().unwrap()["sample"].version, "v1");
        assert!(store.recover().unwrap().is_empty());

        let first = store.acquire_lock().unwrap();
        assert!(store.acquire_lock().is_err());
        drop(first);
        assert!(store.acquire_lock().is_ok());
    }
}
