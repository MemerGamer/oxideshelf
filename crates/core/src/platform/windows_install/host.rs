//! The real [`Host`]: the internet mark and the Start menu entries. It uses the standard library
//! only, so its tests run on every system. On other systems the internet mark is a second file
//! with the same name (`file:Zone.Identifier`); on Windows it is a data stream of the file.
use super::{shortcut_file_name, Host};
use crate::store::ensure_dir;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) struct SystemHost {
    menu_dir: PathBuf,
}

impl SystemHost {
    /// `menu_dir` is the folder of the Start menu entries of the launcher.
    pub(crate) fn new(menu_dir: PathBuf) -> Self {
        Self { menu_dir }
    }

    fn entry_path(&self, id: &str, name: &str) -> PathBuf {
        self.menu_dir.join(shortcut_file_name(name, id))
    }
}

/// The name of the data stream that holds the internet mark of `file`.
pub(crate) fn zone_stream(file: &Path) -> PathBuf {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    PathBuf::from(stream)
}

/// Only Windows has shortcuts that its shell understands.
#[cfg(windows)]
use super::com_link::save_shortcut;
#[cfg(not(windows))]
fn save_shortcut(_: &Path, _: &Path, _: &Path, _: &str) -> Result<(), i32> {
    Err(-1)
}

impl Host for SystemHost {
    fn mark_downloaded(&self, file: &Path, zone: &str) -> io::Result<()> {
        fs::write(zone_stream(file), zone)
    }

    fn write_menu_entry(&self, id: &str, name: &str, program: &Path) -> Result<(), String> {
        const FAILED: &str = "The Start menu entry could not be written";
        let folder = program
            .parent()
            .ok_or("The Start menu entry cannot be made for the name of this folder")?;
        ensure_dir(&self.menu_dir).map_err(|_| FAILED)?;
        let entry = self.entry_path(id, name);
        // The shortcut is written under another name and moved over the old one, so that a
        // failure leaves the old entry whole.
        let file_name = entry.file_name().unwrap_or_default().to_string_lossy();
        let draft = self.menu_dir.join(format!("~new-{file_name}"));
        let _ = fs::remove_file(&draft);
        let saved = save_shortcut(&draft, program, folder, name)
            .map_err(|_| FAILED.to_owned())
            .and_then(|()| fs::rename(&draft, &entry).map_err(|_| FAILED.to_owned()));
        if saved.is_err() {
            let _ = fs::remove_file(&draft);
        }
        saved
    }

    fn remove_menu_entry(&self, id: &str, name: &str) -> Result<(), String> {
        let path = self.entry_path(id, name);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => fs::remove_file(&path)
                .map_err(|_| "The Start menu entry could not be removed".to_owned())?,
            Ok(_) => return Err("The Start menu entry is not a file, so it was not removed".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err("The Start menu entry could not be inspected".into()),
        }
        // The folder is the launcher's own; it goes with its last entry.
        let _ = fs::remove_dir(&self.menu_dir);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_internet_mark_is_written_beside_the_content_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Sample.exe");
        fs::write(&file, b"MZ").unwrap();
        let host = SystemHost::new(dir.path().join("menu"));
        host.mark_downloaded(&file, "[ZoneTransfer]\r\nZoneId=3\r\n")
            .unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"MZ");
        let mark = fs::read_to_string(zone_stream(&file)).unwrap();
        assert!(mark.starts_with("[ZoneTransfer]\r\nZoneId=3"));
        assert!(zone_stream(Path::new("a/b.exe")).ends_with("b.exe:Zone.Identifier"));
    }

    #[cfg(windows)]
    #[test]
    fn a_menu_entry_is_written_replaced_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let menu = dir.path().join("Start Menu/Programs/Oxideshelf");
        let host = SystemHost::new(menu.clone());
        let program = dir.path().join("apps/sample/current/Sample.exe");
        host.write_menu_entry("sample", "Sample Client", &program)
            .unwrap();
        let entry = menu.join("Sample Client (sample).lnk");
        let first = fs::read(&entry).unwrap();
        assert_eq!(&first[..4], &[0x4C, 0, 0, 0]);
        let other = dir.path().join("apps/sample/current/bin/Sample.exe");
        host.write_menu_entry("sample", "Sample Client", &other)
            .unwrap();
        assert_ne!(fs::read(&entry).unwrap(), first);
        assert_eq!(fs::read_dir(&menu).unwrap().count(), 1);
        host.remove_menu_entry("sample", "Sample Client").unwrap();
        assert!(!menu.exists());
        // Nothing to remove is not an error.
        host.remove_menu_entry("sample", "Sample Client").unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_folder_stays_while_another_entry_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let menu = dir.path().join("menu");
        let host = SystemHost::new(menu.clone());
        let program = dir.path().join("a/Sample.exe");
        host.write_menu_entry("one", "One", &program).unwrap();
        host.write_menu_entry("two", "Two", &program).unwrap();
        host.remove_menu_entry("one", "One").unwrap();
        assert!(menu.join("Two.lnk").is_file());
    }

    #[test]
    fn an_entry_that_is_a_folder_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let menu = dir.path().join("menu");
        fs::create_dir_all(menu.join("One.lnk")).unwrap();
        let host = SystemHost::new(menu.clone());
        assert!(host.remove_menu_entry("one", "One").is_err());
        assert!(menu.join("One.lnk").is_dir());
    }
}
