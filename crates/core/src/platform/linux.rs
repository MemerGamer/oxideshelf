use super::spawn_detached;
#[cfg(test)]
use crate::store::Store;
use crate::{catalog::CatalogApp, store::atomic_write, AppId, Paths};
use oxideshelf_catalog::Category;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

mod start;
pub(crate) use start::{
    clear_unpacked, menu_exec, prepare_unpacked_dir, renew_menu_entry, terminal_command,
    update_menu_entry,
};

pub(crate) const SYSTEM: Option<oxideshelf_catalog::System> = None;
pub(crate) const DIR_NAME: &str = "oxideshelf";

/// The XDG base directories. A path that is not absolute is ignored, as the specification says.
pub(crate) fn default_paths() -> Paths {
    let get = |name| env::var_os(name).map(PathBuf::from);
    paths_from(get("HOME"), get("XDG_DATA_HOME"), get("XDG_CACHE_HOME"))
}
fn paths_from(
    home: Option<PathBuf>,
    data_home: Option<PathBuf>,
    cache_home: Option<PathBuf>,
) -> Paths {
    let home = home.unwrap_or_else(|| PathBuf::from("."));
    let absolute = |path: Option<PathBuf>| path.filter(|path| path.is_absolute());
    Paths {
        data_dir: absolute(data_home).unwrap_or_else(|| home.join(".local/share")),
        cache_dir: absolute(cache_home).unwrap_or_else(|| home.join(".cache")),
    }
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    spawn_detached(&mut url_command(url))
        .map_err(|_| "The project link could not be opened; install xdg-open and try again".into())
}
/// The browser gets a clean environment too when this program runs from its own AppImage.
fn url_command(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url);
    clean_env(&mut command);
    command
}

#[derive(Clone)]
pub(crate) struct SystemLocations {
    pub data_home: PathBuf,
    pub pacman_db: PathBuf,
    pub system_applications: PathBuf,
    pub flatpak_roots: Vec<PathBuf>,
}
impl SystemLocations {
    pub fn for_data_dir(data_home: &Path) -> Self {
        Self {
            data_home: data_home.to_owned(),
            pacman_db: PathBuf::from(super::PACMAN_DB),
            system_applications: PathBuf::from("/usr/share/applications"),
            flatpak_roots: vec![data_home.join("flatpak"), PathBuf::from("/var/lib/flatpak")],
        }
    }
}

fn parse_pacman_dir(dir_name: &str) -> Option<(&str, &str)> {
    let (rest, release) = dir_name.rsplit_once('-')?;
    let (name, version) = rest.rsplit_once('-')?;
    if name.is_empty() || version.is_empty() || release.is_empty() {
        return None;
    }
    Some((name, &dir_name[name.len() + 1..]))
}

fn find_pacman_package(pacman_db: &Path, package: &str) -> Option<(PathBuf, String)> {
    let entries = fs::read_dir(pacman_db).ok()?;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        if let Some((name, version)) = parse_pacman_dir(&dir_name) {
            if name == package {
                return Some((entry.path(), version.to_owned()));
            }
        }
    }
    None
}

pub(crate) fn find_external(
    app: &CatalogApp,
    locations: &SystemLocations,
) -> Option<Option<String>> {
    for choice in &app.app.install {
        match choice.kind {
            oxideshelf_catalog::InstallKind::Aur => {
                let Some(package) = choice.package.as_deref() else {
                    continue;
                };
                if let Some((_, version)) = find_pacman_package(&locations.pacman_db, package) {
                    return Some(Some(version));
                }
            }
            oxideshelf_catalog::InstallKind::Flathub => {
                let Some(id) = choice.package.as_deref() else {
                    continue;
                };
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
    category: Option<Category>,
    executable: &Path,
    icon: Option<&Path>,
) -> Result<PathBuf, String> {
    if !id.is_valid() {
        return Err("The app id is invalid".into());
    }
    let icon_value = icon_value(data_home, icon)?;
    let fuse = fuse_available();
    if !fuse {
        prepare_unpacked_dir(executable)?;
    }
    let path = desktop_path(data_home, id);
    ensure_shared_dir(path.parent().ok_or("The menu folder is invalid")?)?;
    let content = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={}\nCategories={}\nTerminal=false\n",
        escape_value(name),
        menu_exec(executable, fuse)?,
        icon_value,
        menu_categories(category)
    );
    atomic_write(&path, content.as_bytes(), 0o644)?;
    Ok(path)
}

/// The groups of the system menu for a catalog category.
fn menu_categories(category: Option<Category>) -> &'static str {
    match category {
        Some(Category::Office | Category::Notes) => "Office;",
        Some(Category::Mail) => "Network;Email;",
        Some(Category::Chat) => "Network;InstantMessaging;",
        Some(Category::Files) => "Network;FileTransfer;",
        Some(Category::Remote) => "Network;RemoteAccess;",
        Some(Category::Gaming) => "Game;",
        Some(Category::Dev) => "Development;",
        Some(Category::System) | None => "Utility;",
    }
}

/// The `Icon` value of a menu entry: the icon of the app, or the one of the launcher.
fn icon_value(data_home: &Path, icon: Option<&Path>) -> Result<String, String> {
    if let Some(icon_path) = icon {
        if !icon_path.is_absolute() {
            return Err("The app icon path must be absolute".into());
        }
        let icon_str = icon_path
            .to_str()
            .ok_or("The app icon path cannot be written to a menu entry")?;
        if icon_str.contains(['\n', '\r']) {
            return Err(
                "The app icon path contains a line break and cannot be added to the menu".into(),
            );
        }
        Ok(escape_value(icon_str))
    } else {
        let icon_dir = data_home.join("icons/hicolor/scalable/apps");
        ensure_shared_dir(&icon_dir)?;
        atomic_write(
            &icon_dir.join("oxideshelf.svg"),
            include_bytes!("../../assets/launcher.svg"),
            0o644,
        )?;
        Ok(OWN_ICON.to_owned())
    }
}
/// The launcher's own icon, for apps without one.
const OWN_ICON: &str = "oxideshelf";

/// A folder that belongs to the person and that other programs use too. It may be a link, as
/// tools that keep settings in one place make them. The launcher only adds its own file there.
fn ensure_shared_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|_| {
        format!(
            "Oxideshelf could not use the folder {}; check that it is a folder you can write to",
            path.display()
        )
    })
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
/// Two rules apply to `Exec`: its own quoting, and then the one of every value.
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
    escape_value(&out)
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

/// An app that ends with an error in this time did not start. Unpacking a large AppImage takes
/// some of it.
const START_TIME: std::time::Duration = std::time::Duration::from_secs(10);

/// Starts the app. `stopped` is called when it ends with an error right after its start, for
/// example because a system library is missing.
pub(crate) fn open_managed(
    path: &Path,
    fuse: bool,
    stopped: impl FnOnce() + Send + 'static,
) -> Result<(), String> {
    let mut cmd = Command::new(path);
    clean_env(&mut cmd);
    if !fuse {
        prepare_unpacked_dir(path)?;
    }
    start::set_variables(&mut cmd, path, fuse);
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let started = std::time::Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "The app could not be opened; check that it is executable")?;
    std::thread::spawn(move || {
        let ended = child.wait();
        if ended.is_ok_and(ended_with_error) && started.elapsed() < START_TIME {
            stopped();
        }
    });
    Ok(())
}

/// Not when somebody ended the app: from its own window, a task manager or the end of the session.
fn ended_with_error(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    let ended = [libc::SIGHUP, libc::SIGINT, libc::SIGKILL, libc::SIGTERM];
    // A shell script passes the signal of its program on as 128 and the number.
    let signal = status.signal().or(status.code().map(|code| code - 128));
    !status.success() && !signal.is_some_and(|signal| ended.contains(&signal))
}

pub(crate) fn open_external(app: &CatalogApp, locations: &SystemLocations) -> Result<(), String> {
    let path = external_desktop_path(app, locations).ok_or(
        "This app is installed, but it has no menu entry that Oxideshelf can open; start it from a terminal or the system menu",
    )?;
    launch_desktop("gio", &path)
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
                pacman_desktop_path(locations, package).or_else(|| {
                    [
                        locations
                            .data_home
                            .join(format!("applications/{package}.desktop")),
                        locations
                            .system_applications
                            .join(format!("{package}.desktop")),
                    ]
                    .into_iter()
                    .find(|path| path.is_file())
                })
            }
            _ => None,
        };
        if candidate.is_some() {
            return candidate;
        }
    }
    None
}

fn pacman_desktop_path(locations: &SystemLocations, package: &str) -> Option<PathBuf> {
    let (pkg_dir, _) = find_pacman_package(&locations.pacman_db, package)?;
    let files_path = pkg_dir.join("files");
    let meta = fs::symlink_metadata(&files_path).ok()?;
    if !meta.file_type().is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    let text = fs::read_to_string(&files_path).ok()?;
    let mut in_files = false;
    let mut candidates = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "%FILES%" {
            in_files = true;
            continue;
        }
        if trimmed.starts_with('%') && trimmed.ends_with('%') {
            if in_files {
                break;
            }
            continue;
        }
        if !in_files {
            continue;
        }
        let Some(filename) = trimmed.strip_prefix("usr/share/applications/") else {
            continue;
        };
        if filename.is_empty()
            || filename == ".desktop"
            || !filename.ends_with(".desktop")
            || filename.contains(['/', '\\'])
            || filename == "."
            || filename == ".."
        {
            continue;
        }
        let path = locations.system_applications.join(filename);
        if path.is_file() {
            candidates.push(path);
        }
    }
    candidates.sort();
    candidates
        .iter()
        .find(|path| !desktop_is_hidden(path))
        .or_else(|| candidates.first())
        .cloned()
}

fn desktop_is_hidden(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    text.lines()
        .any(|line| matches!(line.trim(), "NoDisplay=true" | "Hidden=true"))
}
/// `gio` only starts the app, and its exit says whether that worked. It does not wait for the app.
fn launch_desktop(gio: &str, path: &Path) -> Result<(), String> {
    let mut cmd = Command::new(gio);
    cmd.arg("launch").arg(path);
    clean_env(&mut cmd);
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "The app menu file could not be opened; install GIO and try again")?;
    if status.success() {
        return Ok(());
    }
    Err(format!(
        "The app could not be started from its menu entry {}; start it from a terminal to see why",
        path.display()
    ))
}
fn clean_env(command: &mut Command) {
    let appimage_parent =
        std::env::var_os("APPIMAGE").is_some() || std::env::var_os("APPDIR").is_some();
    configure_appimage_env(command);
    if appimage_parent {
        command.env_remove("LD_LIBRARY_PATH");
    }
}
pub(crate) fn configure_appimage_env(command: &mut Command) {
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
        "ARGV0",
        "OWD",
    ] {
        command.env_remove(key);
    }
}
pub(crate) fn fuse_available() -> bool {
    let Ok(path) = std::ffi::CString::new("/dev/fuse") else {
        return false;
    };
    let device = unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK) == 0 };
    device && has_fusermount(&env::var_os("PATH").unwrap_or_default())
}
/// An AppImage mounts itself with this program, which must be setuid root.
pub(crate) fn has_fusermount(path: &std::ffi::OsStr) -> bool {
    use std::os::unix::fs::MetadataExt;
    env::split_paths(path).any(|dir| {
        ["fusermount3", "fusermount"].iter().any(|name| {
            fs::metadata(dir.join(name))
                .is_ok_and(|meta| meta.is_file() && meta.uid() == 0 && meta.mode() & 0o4000 != 0)
        })
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_does_not_get_the_variables_of_an_appimage() {
        let command = url_command("https://example.org/");
        assert_eq!(command.get_program(), "xdg-open");
        for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            assert!(
                command.get_envs().any(|env| env == (key.as_ref(), None)),
                "{key}"
            );
        }
    }

    #[test]
    fn a_menu_file_that_cannot_be_started_is_an_error() {
        let path = Path::new("/usr/share/applications/sample.desktop");
        assert_eq!(launch_desktop("true", path), Ok(()));
        let error = launch_desktop("false", path).unwrap_err();
        assert!(error.contains("sample.desktop"), "{error}");
        let error = launch_desktop("/nonexistent/gio", path).unwrap_err();
        assert!(error.contains("install GIO"), "{error}");
    }

    #[test]
    fn xdg_folders_win_when_they_are_absolute_and_home_is_the_fallback() {
        let home = Some(PathBuf::from("/home/sam"));
        let set = paths_from(home.clone(), Some("/data".into()), Some("/cache".into()));
        assert_eq!(set.data_root(), Path::new("/data/oxideshelf"));
        assert_eq!(set.cache_dir, Path::new("/cache"));
        let relative = paths_from(home.clone(), Some("data".into()), Some("".into()));
        assert_eq!(relative.data_dir, Path::new("/home/sam/.local/share"));
        assert_eq!(relative.cache_dir, Path::new("/home/sam/.cache"));
        assert_eq!(
            paths_from(home, None, None).apps_dir(),
            Path::new("/home/sam/.local/share/oxideshelf/apps")
        );
    }
}
