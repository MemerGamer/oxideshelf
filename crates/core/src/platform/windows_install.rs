//! The parts of the Windows install that do not need Windows: which release file to take, what a
//! safe archive looks like, how an app folder is swapped, and how an interrupted swap is repaired.
//! This module is built on every system when tests run, so its tests run everywhere. The few
//! calls that only Windows can make (the internet mark, the Start menu) come in through
//! [`Host`]; `platform/windows.rs` is its one real implementation.
//!
//! An app lives in `apps/<id>/`:
//!
//! | Name | What |
//! |---|---|
//! | `current/` | The installed version. It holds a marker file with the SHA-256 of the download. |
//! | `.new/` | A new version while it is unpacked and checked. |
//! | `.previous/` | The old version for the moment of an update. |
//! | `.removing/` | The version for the moment of a removal. |
//! | `.download.part` | The download while it is checked. |
use std::{
    fs, io,
    path::{Path, PathBuf},
};

mod archive;
#[cfg(windows)]
mod com_link;
mod host;
mod names;
mod offer;
mod program;
#[cfg(test)]
pub(crate) mod testing;
mod tree;

#[cfg(windows)]
pub(crate) use host::SystemHost;
pub(crate) use names::{shortcut_file_name, valid_program_path, zone_identifier, PackageKind};
pub(crate) use offer::managed_release;
#[cfg(windows)]
pub(crate) use offer::offer;
#[cfg(windows)]
pub(crate) use tree::recover;
pub(crate) use tree::{begin_remove, discard_staged, stage, swap_in, Download};

/// The folder of the installed version, below the app folder.
pub(crate) const CURRENT: &str = "current";

/// What the install needs from the system. Windows implements it for real; tests use a fake.
pub(crate) trait Host {
    /// Marks a file as coming from the internet (the `Zone.Identifier` stream). `zone` is the
    /// content of the stream.
    fn mark_downloaded(&self, file: &Path, zone: &str) -> io::Result<()>;
    /// Moves a file or folder on the same volume. Fails when a running program holds it.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    /// A file below `root` that another process holds open, if there is one.
    fn locked_file(&self, root: &Path) -> Option<PathBuf> {
        tree::locked_file(root)
    }
    /// Adds or replaces the Start menu entry of an app.
    fn write_menu_entry(&self, id: &str, name: &str, program: &Path) -> Result<(), String>;
    /// Removes the Start menu entry of an app. Nothing is wrong when there is none.
    fn remove_menu_entry(&self, id: &str, name: &str) -> Result<(), String>;
}

/// The path of the program of an installed app, from the `file` of its record.
pub(crate) fn program_path(app_dir: &Path, file: &str) -> PathBuf {
    let mut path = app_dir.to_owned();
    for part in file.split('/') {
        path.push(part);
    }
    path
}

/// The text to show when a running program stops an update or a removal.
pub(crate) fn in_use_message(name: &str, what: &str) -> String {
    format!("{name} is open, or one of its files is in use. Close it and try again; {what}")
}

/// True when the error is one that a running program causes: access denied, or a sharing or
/// lock violation.
pub(crate) fn is_in_use(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33))
        || matches!(
            error.kind(),
            io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy
        )
}

/// The processor of the computer, from the machine code of `IsWow64Process2`.
pub(crate) fn arch_from_machine(machine: u16) -> Option<oxideshelf_catalog::Arch> {
    match machine {
        0x8664 => Some(oxideshelf_catalog::Arch::X86_64),
        0xAA64 => Some(oxideshelf_catalog::Arch::Aarch64),
        _ => None,
    }
}

/// The arguments that start a program through the shell, so that the checks for files from the
/// internet (SmartScreen) run as for a program that the person starts in the file manager.
pub(crate) fn shell_open_args(program: &Path) -> Vec<std::ffi::OsString> {
    vec![
        "url.dll,FileProtocolHandler".into(),
        program.as_os_str().to_owned(),
    ]
}

/// The folder for the Start menu entries. Only the person's own account uses the real Start
/// menu; any other data folder (a test) keeps the entries inside itself.
pub(crate) fn menu_dir(
    data_home: &Path,
    local_app_data: Option<&Path>,
    app_data: Option<&Path>,
    dir_name: &str,
) -> PathBuf {
    match (local_app_data, app_data) {
        (Some(local), Some(roaming)) if local == data_home && roaming.is_absolute() => roaming
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Oxideshelf"),
        _ => data_home.join(dir_name).join("Start Menu"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_start_menu_is_only_used_for_the_real_account() {
        let base = std::env::temp_dir().join("sam");
        let local = base.join("local");
        let roaming = base.join("roaming");
        let (local, roaming) = (local.as_path(), roaming.as_path());
        let real = menu_dir(local, Some(local), Some(roaming), "Oxideshelf");
        assert!(real.starts_with(roaming));
        assert!(real.ends_with("Programs/Oxideshelf"));
        let other = menu_dir(
            Path::new("/tmp/x"),
            Some(local),
            Some(roaming),
            "Oxideshelf",
        );
        assert_eq!(other, Path::new("/tmp/x/Oxideshelf/Start Menu"));
        let unset = menu_dir(local, None, None, "Oxideshelf");
        assert_eq!(unset, local.join("Oxideshelf").join("Start Menu"));
    }

    #[test]
    fn the_processor_comes_from_the_machine_code() {
        use oxideshelf_catalog::Arch;
        assert_eq!(arch_from_machine(0x8664), Some(Arch::X86_64));
        assert_eq!(arch_from_machine(0xAA64), Some(Arch::Aarch64));
        assert_eq!(arch_from_machine(0x014c), None);
        assert_eq!(arch_from_machine(0), None);
    }

    #[test]
    fn programs_start_through_an_argument_list() {
        let args = shell_open_args(Path::new("C:\\apps\\a b\\x.exe"));
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "url.dll,FileProtocolHandler");
        assert_eq!(args[1], "C:\\apps\\a b\\x.exe");
    }

    #[test]
    fn a_running_program_is_told_apart_from_other_errors() {
        assert!(is_in_use(&io::Error::from_raw_os_error(32)));
        assert!(is_in_use(&io::Error::from_raw_os_error(5)));
        assert!(is_in_use(&io::Error::from(io::ErrorKind::PermissionDenied)));
        assert!(!is_in_use(&io::Error::from(io::ErrorKind::NotFound)));
        assert!(in_use_message("Sample", "it is unchanged.").contains("Close it"));
    }

    #[test]
    fn the_record_file_names_a_program_inside_the_current_folder() {
        let path = program_path(Path::new("/apps/sample"), "current/bin/sample.exe");
        assert_eq!(path, Path::new("/apps/sample/current/bin/sample.exe"));
    }
}
