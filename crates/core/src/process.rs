#[cfg(test)]
use crate::store::Store;
use crate::{
    catalog::CatalogApp,
    store::{atomic_write, ensure_dir},
    AppId,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
};

#[derive(Clone)]
pub(crate) struct SystemLocations {
    pub data_home: PathBuf,
    pub pacman_db: PathBuf,
    pub flatpak_roots: Vec<PathBuf>,
}
impl SystemLocations {
    pub fn from_xdg(data_home: &Path) -> Self {
        Self {
            data_home: data_home.to_owned(),
            pacman_db: PathBuf::from("/var/lib/pacman/local"),
            flatpak_roots: vec![data_home.join("flatpak"), PathBuf::from("/var/lib/flatpak")],
        }
    }
}

pub(crate) fn find_external(
    app: &CatalogApp,
    locations: &SystemLocations,
) -> Option<Option<String>> {
    for choice in &app.app.install {
        match choice.kind {
            oxideshelf_catalog::InstallKind::Aur => {
                let package = choice.package.as_deref()?;
                if let Ok(entries) = fs::read_dir(&locations.pacman_db) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if let Some(version) = name.strip_prefix(&format!("{package}-")) {
                            return Some(Some(version.to_owned()));
                        }
                    }
                }
            }
            oxideshelf_catalog::InstallKind::Flathub => {
                let id = choice.package.as_deref()?;
                for root in flatpak_roots(locations) {
                    if root.join("app").join(id).join("current/active").exists()
                        || root.join("app").join(id).join("current/metadata").exists()
                    {
                        return Some(None);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn flatpak_roots(loc: &SystemLocations) -> Vec<PathBuf> {
    loc.flatpak_roots.clone()
}

pub(crate) fn desktop_path(data_home: &Path, id: &AppId) -> PathBuf {
    data_home
        .join("applications")
        .join(format!("oxideshelf-{}.desktop", id.0))
}
pub(crate) fn write_desktop(
    data_home: &Path,
    id: &AppId,
    name: &str,
    executable: &Path,
) -> Result<PathBuf, String> {
    if !id.is_valid() {
        return Err("The app id is invalid".into());
    }
    let exec_path = executable
        .to_str()
        .ok_or("The app path cannot be written to a menu entry")?;
    if exec_path.contains(['\n', '\r']) {
        return Err("The app path contains a line break and cannot be added to the menu".into());
    }
    let path = desktop_path(data_home, id);
    ensure_dir(path.parent().ok_or("The menu folder is invalid")?)?;
    let icon_dir = data_home.join("icons/hicolor/scalable/apps");
    ensure_dir(&icon_dir)?;
    atomic_write(
        &icon_dir.join("oxideshelf.svg"),
        include_bytes!("../assets/launcher.svg"),
        0o644,
    )?;
    let content = format!("[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon=oxideshelf\nTerminal=false\nCategories=Utility;\n", escape_value(name), escape_exec(exec_path));
    atomic_write(&path, content.as_bytes(), 0o644)?;
    Ok(path)
}

fn escape_value(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}
fn escape_exec(path: &str) -> String {
    let mut out = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' | '"' | '$' | '`' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn remove_desktop(data_home: &Path, id: &AppId) -> Result<(), String> {
    let path = desktop_path(data_home, id);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {
            fs::remove_file(path).map_err(|_| "Oxideshelf could not remove its menu entry".into())
        }
        Ok(_) => Err("The launcher menu entry is not a regular file".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Oxideshelf could not inspect its menu entry".into()),
    }
}

pub(crate) fn open_managed(path: &Path) -> Result<(), String> {
    let mut cmd = Command::new(path);
    clean_env(&mut cmd);
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The app could not be opened; check that it is executable")?;
    reap(child);
    Ok(())
}

pub(crate) fn open_external(app: &CatalogApp, locations: &SystemLocations) -> Result<(), String> {
    let path = external_desktop_path(app, locations)
        .ok_or("No app menu file was found; install it with the package manager and try again")?;
    launch_desktop(&path)
}
pub(crate) fn external_desktop_path(
    app: &CatalogApp,
    locations: &SystemLocations,
) -> Option<PathBuf> {
    for choice in &app.app.install {
        let candidate = match choice.kind {
            oxideshelf_catalog::InstallKind::Flathub => {
                let id = choice.package.as_deref().unwrap_or_default();
                [
                    locations
                        .data_home
                        .join(format!("flatpak/exports/share/applications/{id}.desktop")),
                    PathBuf::from(format!(
                        "/var/lib/flatpak/exports/share/applications/{id}.desktop"
                    )),
                ]
                .into_iter()
                .find(|path| path.is_file())
            }
            oxideshelf_catalog::InstallKind::Aur => {
                let package = choice.package.as_deref().unwrap_or_default();
                [
                    locations
                        .data_home
                        .join(format!("applications/{package}.desktop")),
                    PathBuf::from(format!("/usr/share/applications/{package}.desktop")),
                ]
                .into_iter()
                .find(|path| path.is_file())
            }
            _ => None,
        };
        if candidate.is_some() {
            return candidate;
        }
    }
    None
}
fn launch_desktop(path: &Path) -> Result<(), String> {
    let mut cmd = Command::new("gio");
    cmd.arg("launch").arg(path);
    clean_env(&mut cmd);
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The app menu file could not be opened; install GIO and try again")?;
    reap(child);
    Ok(())
}
fn clean_env(command: &mut Command) {
    let appimage_parent =
        std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some();
    configure_appimage_env(command, fuse_available());
    if appimage_parent {
        command.env_remove("LD_LIBRARY_PATH");
    }
}
pub(crate) fn configure_appimage_env(command: &mut Command, fuse_available: bool) {
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("APPIMAGE") {
            command.env_remove(key);
        }
    }
    for key in [
        "APPIMAGE",
        "APPIMAGE_SILENT_INSTALL",
        "APPIMAGE_EXTRACT_AND_RUN",
        "APPDIR",
        "OWD",
    ] {
        command.env_remove(key);
    }
    if !fuse_available {
        command.env("APPIMAGE_EXTRACT_AND_RUN", "1");
    }
}
fn fuse_available() -> bool {
    let Ok(path) = std::ffi::CString::new("/dev/fuse") else {
        return false;
    };
    unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK) == 0 }
}
fn reap(mut child: Child) {
    thread::spawn(move || {
        let _ = child.wait();
    });
}

#[cfg(test)]
pub(crate) fn remove_installed_file(
    store: &Store,
    id: &AppId,
    filename: &str,
) -> Result<(), String> {
    let path = store.checked_app_file(id, filename)?;
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_file() => {
            fs::remove_file(path).map_err(|_| "Oxideshelf could not remove the app file".into())
        }
        Ok(_) => Err("The app file is not a regular file".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("Oxideshelf could not inspect the app file".into()),
    }
}
