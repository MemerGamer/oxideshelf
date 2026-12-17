use crate::AppId;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

const MAX_INSTALLED_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstalledRecord {
    pub version: String,
    pub released: Option<String>,
    pub repo: String,
    pub signature: String,
    pub sha256: String,
    pub file: String,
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
    pub fn acquire_lock(&self) -> Result<FileLock, String> {
        ensure_dir(&self.base)?;
        let path = self.base.join("launcher.lock");
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => Ok(FileLock { path, _file: file }),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(
                "Another Oxideshelf launcher is changing files; try again when it finishes".into(),
            ),
            Err(_) => Err("Oxideshelf could not create its data-folder lock".into()),
        }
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

pub(crate) struct FileLock {
    path: PathBuf,
    _file: File,
}
impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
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
    let temp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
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
