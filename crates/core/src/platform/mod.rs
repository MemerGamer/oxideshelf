//! Everything that depends on the operating system: where the launcher keeps its files, how it
//! finds, opens and lists apps, how it opens a web page and how it locks its data folder.
//!
//! Linux does all of it. macOS installs and opens `.app` folders (see `crate::macos`). Windows
//! installs portable `.zip` and `.exe` files (see `windows_install`).
use crate::Paths;
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;
// The steps of the Windows install that do not need Windows. Tests build them on every system.
#[cfg(any(target_os = "windows", test))]
pub(crate) mod windows_install;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;
#[cfg(target_os = "windows")]
use windows as system;

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!("Oxideshelf supports Linux, macOS and Windows.");

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    clear_unpacked, find_external, fuse_available, open_external, open_managed, remove_desktop,
    renew_menu_entry, terminal_command, update_menu_entry, write_desktop, SystemLocations,
};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use linux::{
    configure_appimage_env, desktop_path, external_desktop_path, has_fusermount, menu_exec,
    prepare_unpacked_dir, remove_installed_file,
};
#[cfg(target_os = "macos")]
pub(crate) use macos::open_managed;
#[cfg(not(target_os = "linux"))]
pub(crate) use unmanaged::{
    find_external, open_external, remove_desktop, update_menu_entry, write_desktop, SystemLocations,
};
#[cfg(target_os = "windows")]
pub(crate) use windows::{open_managed, windows_host};

/// The system of the Microsoft-app catalog entries (`other_systems`) that this computer uses.
/// `None` on Linux, whose builds are listed in `install`.
pub(crate) const SYSTEM: Option<oxideshelf_catalog::System> = system::SYSTEM;
/// Whether the apps of this system are `.app` folders that the launcher installs itself.
pub(crate) const BUNDLES: bool = cfg!(target_os = "macos");
/// The name of the launcher's folder below the data and cache folders.
pub(crate) const DIR_NAME: &str = system::DIR_NAME;

/// The list of installed packages of pacman, on Arch Linux and the systems made from it.
const PACMAN_DB: &str = "/var/lib/pacman/local";
/// Whether this computer can use a package from Arch Linux or the AUR.
pub(crate) fn has_pacman() -> bool {
    cfg!(target_os = "linux") && Path::new(PACMAN_DB).is_dir()
}

/// The base folders of this system, or of the current person's account.
pub(crate) fn default_paths() -> Paths {
    system::default_paths()
}

/// The folder for the apps that the launcher installs.
pub(crate) fn apps_dir(paths: &Paths) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(dir) = macos::applications_dir(paths) {
            return dir;
        }
    }
    paths.data_dir.join(DIR_NAME).join("apps")
}

/// The processor of this computer, for the choice of a release file.
pub(crate) fn host_arch() -> oxideshelf_catalog::Arch {
    #[cfg(not(target_os = "linux"))]
    {
        if let Some(arch) = system::host_arch() {
            return arch;
        }
    }
    crate::catalog::native_arch()
}

/// What the launcher offers for an app on this system, when the system has an offer of its own.
pub(crate) fn offer(
    source: &crate::catalog::CatalogApp,
    host_arch: oxideshelf_catalog::Arch,
) -> Option<crate::Offer> {
    #[cfg(target_os = "windows")]
    {
        windows_install::offer(source, host_arch)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (source, host_arch);
        None
    }
}

/// Whether `file` is a file name that an installed-app record may hold on this system.
pub(crate) fn valid_record_file(file: &str) -> bool {
    (cfg!(not(target_os = "windows")) && file == "app.AppImage") || windows_record_file(file)
}
/// Windows records name a program below `current/`. Tests of the Windows steps write them on
/// every system.
#[cfg(any(target_os = "windows", test))]
fn windows_record_file(file: &str) -> bool {
    windows_install::valid_program_path(file)
}
#[cfg(not(any(target_os = "windows", test)))]
fn windows_record_file(_: &str) -> bool {
    false
}

/// The path of the file of a record, inside the folder of its app.
pub(crate) fn record_file_path(app_dir: &Path, file: &str) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        windows_install::program_path(app_dir, file)
    }
    #[cfg(not(target_os = "windows"))]
    {
        app_dir.join(file)
    }
}

/// Repairs the folder of an app after an interruption, on a system with folders like Windows.
/// `record_sha` is the SHA-256 in the record of the app, or `None` when it has no record.
pub(crate) fn recover_app_folder(app_dir: &Path, record_sha: Option<&str>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_install::recover(app_dir, record_sha)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app_dir, record_sha);
        Ok(())
    }
}

/// Opens a web page in the person's browser. The address is already checked.
pub(crate) fn open_url(url: &str) -> Result<(), String> {
    system::open_url(url)
}

/// Starts a program with no input or output and collects its exit in the background.
pub(crate) fn spawn_detached(command: &mut Command) -> std::io::Result<()> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    reap(child);
    Ok(())
}
pub(crate) fn reap(mut child: std::process::Child) {
    thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Holds a lock on a file until it is dropped.
pub(crate) struct FileLock {
    file: File,
}

impl Drop for FileLock {
    /// Closing the file is not enough on Unix: a program that another thread starts holds a copy
    /// of the open file until it runs, and the lock belongs to the open file, not to the copy of
    /// the number. An explicit unlock ends the lock at once for every copy.
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Locks `path` for this launcher. `wait` is how long to try; zero tries once.
/// `None` means that another launcher holds the lock.
pub(crate) fn lock_file(
    path: PathBuf,
    wait: Duration,
    not_regular: &'static str,
    open_error: &'static str,
    inspect_error: &'static str,
    lock_error: &'static str,
) -> Result<Option<FileLock>, String> {
    let file = open_lock_file(&path).map_err(|_| open_error)?;
    let meta = file.metadata().map_err(|_| inspect_error)?;
    if !meta.file_type().is_file() {
        return Err(not_regular.into());
    }
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(FileLock { file })),
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(_)) => return Err(lock_error.into()),
        }
        let elapsed = started.elapsed();
        if elapsed >= wait {
            return Ok(None);
        }
        thread::sleep((wait - elapsed).min(Duration::from_millis(25)));
    }
}

#[cfg(unix)]
fn open_lock_file(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}
#[cfg(not(unix))]
fn open_lock_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
}

/// What macOS and Windows do for apps that were not installed by the launcher.
#[cfg(not(target_os = "linux"))]
mod unmanaged {
    use super::*;
    use crate::catalog::CatalogApp;

    const NOT_YET: &str =
        "The launcher cannot install or open apps on this system yet; use the release page";

    pub(crate) struct SystemLocations;
    impl SystemLocations {
        pub fn for_data_dir(_data_home: &Path) -> Self {
            Self
        }
    }
    pub(crate) fn find_external(
        _app: &CatalogApp,
        _locations: &SystemLocations,
    ) -> Option<Option<String>> {
        None
    }
    pub(crate) fn open_external(
        _app: &CatalogApp,
        _locations: &SystemLocations,
    ) -> Result<(), String> {
        Err(NOT_YET.into())
    }
    pub(crate) fn write_desktop(
        _data_home: &Path,
        _id: &crate::AppId,
        _name: &str,
        _category: Option<oxideshelf_catalog::Category>,
        _executable: &Path,
        _icon: Option<&Path>,
    ) -> Result<PathBuf, String> {
        Err(NOT_YET.into())
    }
    pub(crate) fn update_menu_entry(
        _data_home: &Path,
        _id: &crate::AppId,
        _old_name: &str,
        _app: &oxideshelf_catalog::App,
        _program: &Path,
        _icon: Option<&Path>,
    ) -> Result<(), String> {
        Err(NOT_YET.into())
    }
    pub(crate) fn remove_desktop(_data_home: &Path, _id: &crate::AppId) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_file_cannot_be_locked_again_until_the_first_lock_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lock");
        let lock = |wait| lock_file(path.clone(), wait, "not regular", "open", "inspect", "lock");
        let first = lock(Duration::ZERO).unwrap().expect("the first lock");
        assert!(lock(Duration::ZERO).unwrap().is_none());
        let started = Instant::now();
        assert!(lock(Duration::from_millis(60)).unwrap().is_none());
        assert!(started.elapsed() >= Duration::from_millis(50));
        drop(first);
        assert!(lock(Duration::ZERO).unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_ends_when_dropped_even_if_another_copy_of_the_file_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.lock");
        let lock = || {
            lock_file(
                path.clone(),
                Duration::ZERO,
                "not regular",
                "open",
                "inspect",
                "lock",
            )
        };
        let first = lock().unwrap().expect("the first lock");
        // A program started by another thread holds such a copy until it runs.
        let copy = first.file.try_clone().unwrap();
        drop(first);
        assert!(lock().unwrap().is_some());
        drop(copy);
    }

    #[test]
    fn the_lock_file_must_be_a_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let error = lock_file(
            dir.path().to_owned(),
            Duration::ZERO,
            "not regular",
            "open",
            "inspect",
            "lock",
        )
        .err();
        assert!(error.is_some());
    }

    #[test]
    fn the_folders_of_a_custom_data_dir_stay_inside_it() {
        let paths = Paths {
            data_dir: PathBuf::from("/somewhere"),
            cache_dir: PathBuf::from("/elsewhere"),
        };
        let root = paths.data_root();
        assert_eq!(root.parent(), Some(Path::new("/somewhere")));
        assert!(root.file_name().unwrap().eq_ignore_ascii_case("oxideshelf"));
        assert_eq!(paths.apps_dir(), root.join("apps"));
    }
}
