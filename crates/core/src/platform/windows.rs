use crate::Paths;
use oxideshelf_catalog::{Arch, System};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use super::windows_install::{arch_from_machine, menu_dir, shell_open_args, SystemHost};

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

/// A program of Windows, by its full path, so that a folder on the search path cannot replace it.
fn system_tool(name: &str) -> PathBuf {
    env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .map_or_else(
            || PathBuf::from(name),
            |root| root.join("System32").join(name),
        )
}

pub(crate) fn open_url(url: &str) -> Result<(), String> {
    super::spawn_detached(
        Command::new(system_tool("rundll32.exe"))
            .arg("url.dll,FileProtocolHandler")
            .arg(url),
    )
    .map_err(|_| "The project link could not be opened; open it in your browser".into())
}

/// Starts an installed app the way the file manager does, so that Windows checks a file from the
/// internet (SmartScreen) first. The app starts in its own folder.
pub(crate) fn open_managed(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {}
        _ => return Err("The app file is missing; install the app again".into()),
    }
    let mut command = Command::new(system_tool("rundll32.exe"));
    command.args(shell_open_args(path));
    if let Some(folder) = path.parent() {
        command.current_dir(folder);
    }
    super::spawn_detached(&mut command)
        .map_err(|_| "Windows could not start the app; try again".into())
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcess() -> isize;
    fn IsWow64Process2(process: isize, process_machine: *mut u16, native_machine: *mut u16) -> i32;
}

/// The processor of the computer, which is not always the one of this program: an x64 launcher
/// on a Windows PC with an ARM processor runs in emulation.
pub(crate) fn host_arch() -> Option<Arch> {
    static ARCH: OnceLock<Option<Arch>> = OnceLock::new();
    *ARCH.get_or_init(|| {
        let (mut process, mut native) = (0u16, 0u16);
        // SAFETY: both pointers refer to variables that live through the call, and the call
        // writes one `u16` to each of them.
        let done = unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) };
        if done == 0 {
            return None;
        }
        arch_from_machine(native)
    })
}

/// What the install needs from Windows, for the account that owns `data_home`.
pub(crate) fn windows_host(data_home: &Path) -> SystemHost {
    let var = |name| env::var_os(name).map(PathBuf::from);
    SystemHost::new(menu_dir(
        data_home,
        var("LOCALAPPDATA").as_deref(),
        var("APPDATA").as_deref(),
        DIR_NAME,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn this_computer_has_a_processor_and_tools_are_found_by_full_path() {
        assert!(host_arch().is_some());
        assert!(system_tool("rundll32.exe").is_absolute());
    }
}
