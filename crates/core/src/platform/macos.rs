use crate::Paths;
use oxideshelf_catalog::{Arch, System};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) const SYSTEM: Option<System> = Some(System::Macos);
pub(crate) const DIR_NAME: &str = "oxideshelf";

fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Data in `~/Library/Application Support/oxideshelf`, cache in `~/Library/Caches/oxideshelf`.
pub(crate) fn default_paths() -> Paths {
    paths_in(&home())
}
fn paths_in(home: &Path) -> Paths {
    Paths {
        data_dir: home.join("Library/Application Support"),
        cache_dir: home.join("Library/Caches"),
    }
}

/// Apps go to `~/Applications/Oxideshelf` for the person's own account. Other data folders
/// (a test, or an address chosen by a developer) keep their apps inside themselves.
pub(crate) fn applications_dir(paths: &Paths) -> Option<PathBuf> {
    let home = home();
    (paths.data_dir == paths_in(&home).data_dir).then(|| home.join("Applications/Oxideshelf"))
}

/// The processor of the computer, which is not always the one of this program: the Intel launcher
/// also runs on Apple silicon, where it must still choose the files for Apple silicon.
pub(crate) fn host_arch() -> Option<Arch> {
    let mut arm64: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&arm64);
    // SAFETY: the name ends with a zero, and the value and its size live through the call.
    let result = unsafe {
        libc::sysctlbyname(
            c"hw.optional.arm64".as_ptr(),
            (&raw mut arm64).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    // An Intel Mac does not know the name.
    Some(if result == 0 && arm64 == 1 {
        Arch::Aarch64
    } else {
        Arch::X86_64
    })
}

/// Opens an installed `.app` the way Finder does.
pub(crate) fn open_managed(path: &Path) -> Result<(), String> {
    crate::macos::open::open_app(path)
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    super::spawn_detached(Command::new("/usr/bin/open").arg(url))
        .map_err(|_| "The project link could not be opened; open it in your browser".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_below_the_library_of_the_account() {
        let paths = paths_in(Path::new("/Users/sam"));
        assert_eq!(
            paths.data_root(),
            Path::new("/Users/sam/Library/Application Support/oxideshelf")
        );
        assert_eq!(
            paths.cache_dir.join(super::super::DIR_NAME),
            Path::new("/Users/sam/Library/Caches/oxideshelf")
        );
    }

    #[test]
    fn the_processor_is_the_one_of_the_computer() {
        // The tests run natively on both kinds of Mac.
        assert_eq!(host_arch(), Some(crate::catalog::native_arch()));
    }

    #[test]
    fn apps_go_to_the_applications_folder_only_for_the_real_account() {
        let home = home();
        let own = paths_in(&home);
        assert_eq!(own.apps_dir(), home.join("Applications/Oxideshelf"));
        let other = Paths {
            data_dir: PathBuf::from("/tmp/elsewhere"),
            cache_dir: PathBuf::from("/tmp/elsewhere-cache"),
        };
        assert_eq!(
            other.apps_dir(),
            Path::new("/tmp/elsewhere/oxideshelf/apps")
        );
    }
}
