//! A new version of Oxideshelf itself: when to tell the person, and how they get it.
//!
//! The launcher only tells. It never replaces its own files and never runs a package manager.
//! The newest version comes with the catalog data (see `oxideshelf_core::LauncherRelease`).

use oxideshelf_core::{compare_versions, is_update, LauncherRelease};
use std::{
    cmp::Ordering,
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The version of this running copy.
pub const RUNNING_VERSION: &str = env!("CARGO_PKG_VERSION");

/// How this copy got onto the computer, as far as cheap signals show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallWay {
    AppImage,
    /// The unpacked `.tar.gz` of a release.
    Tarball,
    /// The `.deb` of a release, installed with dpkg or apt.
    Deb,
    /// The `oxideshelf-bin` package from the AUR.
    Aur,
    /// A test build for macOS or Windows. The releases have no files for these systems.
    TestBuild,
    /// Anything else: a build from source, a copy in `/usr/local`, a package we cannot tell.
    Unknown,
}

/// What the detection looks at. The environment and the file system root are passed in, so tests
/// can use a temporary folder. No program is started to find out.
pub struct Signals<'a> {
    /// The `APPIMAGE` variable, set by the AppImage runtime.
    pub appimage: Option<&'a OsStr>,
    /// The `APPDIR` variable, set by the AppImage runtime to the mounted image.
    pub appdir: Option<&'a OsStr>,
    /// The path of the running executable.
    pub exe: Option<&'a Path>,
    /// `/` on a real system.
    pub root: &'a Path,
}

pub fn detect(signals: &Signals<'_>) -> InstallWay {
    fn non_empty(value: Option<&OsStr>) -> Option<&OsStr> {
        value.filter(|v| !v.is_empty())
    }
    if non_empty(signals.appimage).is_some() {
        // A leftover `APPIMAGE` from another AppImage that started this one does not count:
        // our own executable must then lie inside the image that `APPDIR` names.
        let outside = matches!(
            (non_empty(signals.appdir), signals.exe),
            (Some(dir), Some(exe)) if !exe.starts_with(dir)
        );
        if !outside {
            return InstallWay::AppImage;
        }
    }
    let Some(exe) = signals.exe else {
        return InstallWay::Unknown;
    };
    if exe == signals.root.join("usr/bin/oxideshelf") {
        // A system package. Its own database file tells which, without asking the package manager.
        let dpkg = signals.root.join("var/lib/dpkg/info");
        if ["oxideshelf.list", "oxideshelf:amd64.list"]
            .iter()
            .any(|name| dpkg.join(name).is_file())
        {
            return InstallWay::Deb;
        }
        if pacman_knows(&signals.root.join("var/lib/pacman/local"), "oxideshelf-bin") {
            return InstallWay::Aur;
        }
        return InstallWay::Unknown;
    }
    // `oxideshelf-<version>-x86_64/bin/oxideshelf` with the licence file of the release beside `bin`.
    if exe.file_name() == Some(OsStr::new("oxideshelf")) {
        if let Some(bin) = exe
            .parent()
            .filter(|d| d.file_name() == Some(OsStr::new("bin")))
        {
            if bin
                .parent()
                .is_some_and(|dir| dir.join("THIRD-PARTY-LICENSES.txt").is_file())
            {
                return InstallWay::Tarball;
            }
        }
    }
    InstallWay::Unknown
}

/// pacman keeps one folder `<name>-<version>-<release>` per installed package.
fn pacman_knows(local_db: &Path, package: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(local_db) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(package))
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// The way of this copy. Worked out at most once, and only when a notice is about to be drawn,
/// so a start without news does no extra work.
pub fn install_way() -> InstallWay {
    static WAY: OnceLock<InstallWay> = OnceLock::new();
    *WAY.get_or_init(|| {
        if cfg!(not(target_os = "linux")) {
            return InstallWay::TestBuild;
        }
        let appimage = std::env::var_os("APPIMAGE");
        let appdir = std::env::var_os("APPDIR");
        let exe = std::env::current_exe().ok();
        detect(&Signals {
            appimage: appimage.as_deref(),
            appdir: appdir.as_deref(),
            exe: exe.as_deref(),
            root: Path::new("/"),
        })
    })
}

pub fn headline(version: &str) -> String {
    format!("Oxideshelf {version} is out.")
}

/// One plain sentence: how this copy gets the new version. Unclear cases name both ways.
pub fn how_to_get(way: InstallWay) -> &'static str {
    match way {
        InstallWay::AppImage => "Download the new AppImage from the release page.",
        InstallWay::Tarball => "Download the new tarball from the release page.",
        InstallWay::Deb => {
            "Download the new .deb from the release page and install it with your package manager."
        }
        InstallWay::Aur => "Update the AUR package oxideshelf-bin with your package manager.",
        InstallWay::TestBuild => {
            "The release page says what is new. Test builds for this system come from the Test \
             Builds workflow of the project on GitHub."
        }
        InstallWay::Unknown => {
            "Update oxideshelf-bin from the AUR or install the new .deb with your package \
             manager, or download the AppImage or tarball from the release page."
        }
    }
}

/// Whether the person should see a notice for `release` while running `running`.
/// `dismissed` is the version they last dismissed. A newer release brings the notice back.
pub fn should_notify(running: &str, release: &LauncherRelease, dismissed: Option<&str>) -> bool {
    if !is_update(running, &release.version) {
        return false;
    }
    match dismissed {
        Some(seen) => compare_versions(&release.version, seen) == Some(Ordering::Greater),
        None => true,
    }
}

const DISMISSED_FILE: &str = "update-dismissed.txt";
const MAX_DISMISSED_BYTES: u64 = 64;

/// The file lies beside the theme file.
pub fn dismissed_path(theme_path: &Path) -> PathBuf {
    theme_path.with_file_name(DISMISSED_FILE)
}

/// The version the person dismissed last. A missing, large or odd file means none.
pub fn load_dismissed(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_DISMISSED_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    LauncherRelease::new(text.trim()).map(|release| release.version)
}

/// Remembers the dismissed version. Failing to write is not an error: the notice then comes back.
pub fn save_dismissed(path: &Path, version: &str) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let text = format!("{version}\n");
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        if std::fs::metadata(path).is_ok_and(|m| m.file_type().is_file()) {
            let _ = std::fs::write(path, text);
        }
        return;
    }
    let tmp = path.with_file_name(format!(".{DISMISSED_FILE}.tmp-{}", std::process::id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, fs};

    fn release(version: &str) -> LauncherRelease {
        LauncherRelease::new(version).unwrap()
    }

    struct Fake {
        root: tempfile::TempDir,
        appimage: Option<OsString>,
        appdir: Option<OsString>,
        exe: Option<PathBuf>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                root: tempfile::tempdir().unwrap(),
                appimage: None,
                appdir: None,
                exe: None,
            }
        }
        fn touch(&self, relative: &str) {
            let path = self.root.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"").unwrap();
        }
        fn mkdir(&self, relative: &str) {
            fs::create_dir_all(self.root.path().join(relative)).unwrap();
        }
        fn in_usr_bin(mut self) -> Self {
            self.touch("usr/bin/oxideshelf");
            self.exe = Some(self.root.path().join("usr/bin/oxideshelf"));
            self
        }
        fn detect(&self) -> InstallWay {
            detect(&Signals {
                appimage: self.appimage.as_deref(),
                appdir: self.appdir.as_deref(),
                exe: self.exe.as_deref(),
                root: self.root.path(),
            })
        }
    }

    #[test]
    fn appimage_variable_means_appimage() {
        let mut fake = Fake::new();
        fake.appimage = Some("/home/me/Oxideshelf-0.1.0-x86_64.AppImage".into());
        fake.exe = Some("/tmp/.mount_oxideXYZ/usr/bin/oxideshelf".into());
        assert_eq!(fake.detect(), InstallWay::AppImage);
        fake.appdir = Some("/tmp/.mount_oxideXYZ".into());
        assert_eq!(fake.detect(), InstallWay::AppImage);
        // Without a readable executable path the variable alone still counts.
        fake.exe = None;
        assert_eq!(fake.detect(), InstallWay::AppImage);
    }

    #[test]
    fn appimage_variable_of_another_image_does_not_count() {
        let mut fake = Fake::new().in_usr_bin();
        fake.touch("var/lib/dpkg/info/oxideshelf.list");
        fake.appimage = Some("/home/me/Other.AppImage".into());
        fake.appdir = Some("/tmp/.mount_other".into());
        assert_eq!(fake.detect(), InstallWay::Deb);
    }

    #[test]
    fn empty_appimage_variable_is_ignored() {
        let mut fake = Fake::new();
        fake.appimage = Some("".into());
        fake.exe = Some("/opt/somewhere/oxideshelf".into());
        assert_eq!(fake.detect(), InstallWay::Unknown);
    }

    #[test]
    fn usr_bin_with_a_dpkg_record_is_a_deb() {
        let fake = Fake::new().in_usr_bin();
        fake.touch("var/lib/dpkg/info/oxideshelf.list");
        assert_eq!(fake.detect(), InstallWay::Deb);

        let multiarch = Fake::new().in_usr_bin();
        multiarch.touch("var/lib/dpkg/info/oxideshelf:amd64.list");
        assert_eq!(multiarch.detect(), InstallWay::Deb);
    }

    #[test]
    fn usr_bin_with_the_aur_package_in_pacman_is_aur() {
        let fake = Fake::new().in_usr_bin();
        fake.mkdir("var/lib/pacman/local/bash-5.3.3-1");
        fake.mkdir("var/lib/pacman/local/oxideshelf-bin-0.1.0-1");
        assert_eq!(fake.detect(), InstallWay::Aur);
    }

    #[test]
    fn other_pacman_packages_with_a_similar_name_do_not_count() {
        let fake = Fake::new().in_usr_bin();
        fake.mkdir("var/lib/pacman/local/oxideshelf-bin-extras-1.0-1");
        fake.mkdir("var/lib/pacman/local/oxideshelf-git-0.1.0.r3-1");
        fake.mkdir("var/lib/pacman/local/oxideshelf-0.1.0-1");
        assert_eq!(fake.detect(), InstallWay::Unknown);
    }

    #[test]
    fn usr_bin_without_any_package_record_is_unknown() {
        assert_eq!(Fake::new().in_usr_bin().detect(), InstallWay::Unknown);
    }

    #[test]
    fn unpacked_tarball_is_recognised_by_its_layout() {
        let mut fake = Fake::new();
        fake.touch("oxideshelf-0.1.0-x86_64/bin/oxideshelf");
        fake.touch("oxideshelf-0.1.0-x86_64/THIRD-PARTY-LICENSES.txt");
        fake.exe = Some(
            fake.root
                .path()
                .join("oxideshelf-0.1.0-x86_64/bin/oxideshelf"),
        );
        assert_eq!(fake.detect(), InstallWay::Tarball);
    }

    #[test]
    fn a_bin_folder_without_the_release_files_is_unknown() {
        let mut fake = Fake::new();
        fake.touch("target/release/oxideshelf");
        fake.touch("bin/oxideshelf");
        fake.exe = Some(fake.root.path().join("bin/oxideshelf"));
        assert_eq!(fake.detect(), InstallWay::Unknown);
        fake.exe = Some(fake.root.path().join("target/release/oxideshelf"));
        assert_eq!(fake.detect(), InstallWay::Unknown);
        fake.exe = None;
        assert_eq!(fake.detect(), InstallWay::Unknown);
    }

    #[test]
    fn every_way_has_a_text_and_the_neutral_one_names_both_ways() {
        let version = headline("0.1.1");
        assert_eq!(version, "Oxideshelf 0.1.1 is out.");
        assert!(how_to_get(InstallWay::AppImage).contains("AppImage"));
        assert!(how_to_get(InstallWay::AppImage).contains("release page"));
        assert!(how_to_get(InstallWay::Tarball).contains("tarball"));
        assert!(how_to_get(InstallWay::Tarball).contains("release page"));
        assert!(how_to_get(InstallWay::Deb).contains(".deb"));
        assert!(how_to_get(InstallWay::Deb).contains("package manager"));
        assert!(how_to_get(InstallWay::Aur).contains("oxideshelf-bin"));
        assert!(how_to_get(InstallWay::Aur).contains("package manager"));
        assert!(how_to_get(InstallWay::TestBuild).contains("Test Builds"));
        let neutral = how_to_get(InstallWay::Unknown);
        for word in [
            "oxideshelf-bin",
            ".deb",
            "package manager",
            "AppImage",
            "tarball",
            "release page",
        ] {
            assert!(neutral.contains(word), "{word}");
        }
        // Plain, short sentences; the launcher never claims it can do the update itself.
        for way in [
            InstallWay::AppImage,
            InstallWay::Tarball,
            InstallWay::Deb,
            InstallWay::Aur,
            InstallWay::TestBuild,
            InstallWay::Unknown,
        ] {
            assert!(how_to_get(way).len() < 200);
            assert!(!how_to_get(way).to_lowercase().contains("sudo"));
        }
    }

    #[test]
    fn notice_needs_a_newer_release() {
        assert!(should_notify("0.1.0", &release("0.1.1"), None));
        assert!(!should_notify("0.1.1", &release("0.1.1"), None));
        assert!(!should_notify("0.2.0", &release("0.1.1"), None));
        assert!(!should_notify("0.1.0", &release("0.2.0-rc.1"), None));
        assert!(should_notify("0.2.0-rc.1", &release("0.2.0"), None));
    }

    #[test]
    fn dismissed_version_stays_quiet_and_a_newer_one_comes_back() {
        let running = "0.1.0";
        assert!(!should_notify(running, &release("0.1.1"), Some("0.1.1")));
        // The person dismissed a newer version than the one now named (a catalog that went back).
        assert!(!should_notify(running, &release("0.1.1"), Some("0.2.0")));
        assert!(should_notify(running, &release("0.1.2"), Some("0.1.1")));
        assert!(should_notify(running, &release("0.10.0"), Some("0.9.0")));
    }

    #[test]
    fn dismissal_is_saved_beside_the_theme_file_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("oxideshelf").join("theme.txt");
        let path = dismissed_path(&theme);
        assert_eq!(
            path,
            dir.path().join("oxideshelf").join("update-dismissed.txt")
        );
        assert_eq!(load_dismissed(&path), None);
        save_dismissed(&path, "0.1.1");
        assert_eq!(fs::read_to_string(&path).unwrap(), "0.1.1\n");
        assert_eq!(load_dismissed(&path).as_deref(), Some("0.1.1"));
        save_dismissed(&path, "0.2.0");
        assert_eq!(load_dismissed(&path).as_deref(), Some("0.2.0"));
        let leftovers = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn odd_dismissal_files_count_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(DISMISSED_FILE);
        for text in ["", "soon", "1.2", "../../etc/passwd", &"9".repeat(200)] {
            fs::write(&path, text).unwrap();
            assert_eq!(load_dismissed(&path), None, "{text:?}");
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(load_dismissed(&path), None);
    }

    #[cfg(unix)]
    #[test]
    fn dismissal_is_written_through_a_symlink_to_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.txt");
        fs::write(&real, "0.1.0\n").unwrap();
        let link = dir.path().join(DISMISSED_FILE);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        save_dismissed(&link, "0.1.1");
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "0.1.1\n");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn saving_into_an_unwritable_place_does_nothing_and_does_not_panic() {
        save_dismissed(
            Path::new("/proc/oxideshelf-test/update-dismissed.txt"),
            "0.1.1",
        );
    }
}
