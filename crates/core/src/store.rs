use crate::AppId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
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
}
impl Store {
    pub fn new(xdg_data: &Path) -> Self {
        Self {
            base: xdg_data.join("oxideshelf"),
        }
    }
    pub fn apps_dir(&self) -> PathBuf {
        self.base.join("apps")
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
                || record.file != "app.AppImage"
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
        let download = folder.join(".download.part");
        if regular_file(&download)? {
            fs::remove_file(&download)
                .map_err(|_| "Oxideshelf could not clear an interrupted download")?;
        }
        if let Some(record) = record {
            let current = folder.join("app.AppImage");
            let previous = folder.join(".previous.part");
            let removing = folder.join(".remove.part");
            if regular_file(&previous)? {
                let expected = record.sha256.as_str();
                let current_hash = file_hash(&current)?;
                let previous_hash = file_hash(&previous)?;
                if current_hash.as_deref() == Some(expected) {
                    fs::remove_file(&previous)
                        .map_err(|_| "Oxideshelf could not clear an old app backup")?;
                } else if previous_hash.as_deref() == Some(expected) {
                    fs::rename(&previous, &current)
                        .map_err(|_| "Oxideshelf could not restore the previous app release")?;
                } else {
                    return Err("The app update was interrupted and neither file matches the installed record".into());
                }
            }
            if regular_file(&removing)? {
                if file_hash(&current)?.as_deref() == Some(record.sha256.as_str()) {
                    fs::remove_file(&removing)
                        .map_err(|_| "Oxideshelf could not clear an interrupted removal")?;
                } else if file_hash(&removing)?.as_deref() == Some(record.sha256.as_str()) {
                    fs::rename(&removing, &current).map_err(|_| {
                        "Oxideshelf could not restore the app after an interrupted removal"
                    })?;
                } else {
                    return Err("The app removal was interrupted and the file does not match the installed record".into());
                }
            }
        } else {
            for name in [".remove.part", ".previous.part"] {
                let leftover = folder.join(name);
                if regular_file(&leftover)? {
                    fs::remove_file(&leftover)
                        .map_err(|_| "Oxideshelf could not clear a leftover app file")?;
                }
            }
            let _ = fs::remove_dir(&folder);
        }
        Ok(())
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
        if filename != "app.AppImage" {
            return Err("The installed-app record names an invalid file".into());
        }
        let dir = self.app_dir(id)?;
        let dir_meta = fs::symlink_metadata(&dir).map_err(|_| "The app folder is missing")?;
        if !dir_meta.file_type().is_dir() {
            return Err("The app folder is not a real directory".into());
        }
        let path = dir.join(filename);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_file() {
                return Err("The app file is not a regular file".into());
            }
        }
        Ok(path)
    }
}

fn lock_file(
    path: PathBuf,
    wait: Duration,
    not_regular: &'static str,
    open_error: &'static str,
    inspect_error: &'static str,
    lock_error: &'static str,
) -> Result<Option<FileLock>, String> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
        let file = options.open(&path).map_err(|_| open_error)?;
        let meta = file.metadata().map_err(|_| inspect_error)?;
        if !meta.file_type().is_file() {
            return Err(not_regular.into());
        }
        let started = Instant::now();
        loop {
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result == 0 {
                return Ok(Some(FileLock {
                    path,
                    _file: file,
                    remove_on_drop: false,
                }));
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::WouldBlock {
                return Err(lock_error.into());
            }
            let elapsed = started.elapsed();
            if elapsed >= wait {
                return Ok(None);
            }
            thread::sleep((wait - elapsed).min(Duration::from_millis(25)));
        }
    }
    #[cfg(not(unix))]
    {
        let started = Instant::now();
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Some(FileLock {
                        path,
                        _file: file,
                        remove_on_drop: true,
                    }))
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let elapsed = started.elapsed();
                    if elapsed >= wait {
                        return Ok(None);
                    }
                    thread::sleep((wait - elapsed).min(Duration::from_millis(25)));
                }
                Err(_) => return Err(open_error.into()),
            }
        }
    }
}

fn regular_file(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err("A launcher recovery path is not a regular file".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Oxideshelf could not inspect an app recovery file".into()),
    }
}
fn file_hash(path: &Path) -> Result<Option<String>, String> {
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

pub(crate) struct FileLock {
    path: PathBuf,
    _file: File,
    remove_on_drop: bool,
}
impl Drop for FileLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let _ = unsafe { libc::flock(self._file.as_raw_fd(), libc::LOCK_UN) };
        }
        if self.remove_on_drop {
            let _ = fs::remove_file(&self.path);
        }
    }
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
