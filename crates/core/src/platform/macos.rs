use crate::Paths;
use oxideshelf_catalog::System;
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

/// Opens an installed `.app` the way Finder does.
pub(crate) fn open_managed(path: &Path) -> Result<(), String> {
    crate::macos::open::open_app(path)
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    super::spawn_detached(Command::new("open").arg(url))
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
