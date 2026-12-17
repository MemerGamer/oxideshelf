use crate::Paths;
use oxideshelf_catalog::System;
use std::{env, path::PathBuf, process::Command};

pub(crate) const SYSTEM: Option<System> = Some(System::Windows);
pub(crate) const DIR_NAME: &str = "Oxideshelf";

/// Data and cache share `%LOCALAPPDATA%\Oxideshelf`. Their file names do not collide.
pub(crate) fn default_paths() -> Paths {
    let local = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from("."));
    Paths {
        data_dir: local.clone(),
        cache_dir: local,
    }
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    super::spawn_detached(
        Command::new("rundll32.exe")
            .arg("url.dll,FileProtocolHandler")
            .arg(url),
    )
    .map_err(|_| "The project link could not be opened; open it in your browser".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn folders_are_below_local_app_data() {
        let paths = Paths {
            data_dir: PathBuf::from(r"C:\Users\Sam\AppData\Local"),
            cache_dir: PathBuf::from(r"C:\Users\Sam\AppData\Local"),
        };
        assert_eq!(
            paths.data_root(),
            Path::new(r"C:\Users\Sam\AppData\Local\Oxideshelf")
        );
        assert_eq!(
            paths.apps_dir(),
            Path::new(r"C:\Users\Sam\AppData\Local\Oxideshelf\apps")
        );
    }
}
