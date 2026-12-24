//! A fake [`Host`] for the tests that run on every system. It keeps a list of what the real
//! host would write, and it can pretend that a program is running.
use super::{shortcut_file_name, Host};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Default)]
struct State {
    probe_locked: bool,
    /// The number of looks that still find a held file.
    locked_looks: u32,
    refused: Vec<String>,
    fail_marks: bool,
    fail_menu: bool,
    marked: Vec<(PathBuf, String)>,
    menu: BTreeMap<String, (String, PathBuf)>,
}

#[derive(Default)]
pub(crate) struct TestHost {
    state: Mutex<State>,
}

impl TestHost {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    /// Pretend that a running program holds a file of every installed app.
    pub(crate) fn unlock_after(&self, looks: u32) {
        self.state().locked_looks = looks;
    }
    pub(crate) fn set_probe_locked(&self, locked: bool) {
        self.state().probe_locked = locked;
    }
    /// Every rename of a file or folder with this name fails, as when a program is running in it.
    pub(crate) fn refuse_renaming(&self, name: &str) {
        self.state().refused.push(name.to_owned());
    }
    pub(crate) fn allow_renaming(&self) {
        self.state().refused.clear();
    }
    pub(crate) fn set_fail_marks(&self, fail: bool) {
        self.state().fail_marks = fail;
    }
    pub(crate) fn set_fail_menu(&self, fail: bool) {
        self.state().fail_menu = fail;
    }
    /// The files that were marked as downloaded, with the text of the mark.
    pub(crate) fn marked(&self) -> Vec<(PathBuf, String)> {
        self.state().marked.clone()
    }
    /// The Start menu entries by file name, each with the id of its app and its program.
    pub(crate) fn menu(&self) -> BTreeMap<String, (String, PathBuf)> {
        self.state().menu.clone()
    }
}

impl Host for TestHost {
    fn mark_downloaded(&self, file: &Path, zone: &str) -> io::Result<()> {
        let mut state = self.state();
        if state.fail_marks {
            return Err(io::Error::other("the volume cannot keep the mark"));
        }
        state.marked.push((file.to_owned(), zone.to_owned()));
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        let name = from
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if self.state().refused.iter().any(|refused| refused == name) {
            return Err(io::Error::from_raw_os_error(5));
        }
        fs::rename(from, to)
    }
    fn locked_file(&self, root: &Path) -> Option<PathBuf> {
        let mut state = self.state();
        let held = state.probe_locked || state.locked_looks > 0;
        state.locked_looks = state.locked_looks.saturating_sub(1);
        held.then(|| root.join("locked.exe"))
    }
    fn write_menu_entry(&self, id: &str, name: &str, program: &Path) -> Result<(), String> {
        let mut state = self.state();
        if state.fail_menu {
            return Err("The Start menu entry could not be written".into());
        }
        let file = shortcut_file_name(name, id);
        // As on Windows, upper and lower case are the same in a file name.
        state.menu.retain(|other, _| !same_file(other, &file));
        state.menu.insert(file, (id.to_owned(), program.to_owned()));
        Ok(())
    }
    fn remove_menu_entry(&self, id: &str, name: &str) -> Result<(), String> {
        let mut state = self.state();
        if state.fail_menu {
            return Err("The Start menu entry could not be removed".into());
        }
        let file = shortcut_file_name(name, id);
        state.menu.retain(|other, _| !same_file(other, &file));
        Ok(())
    }
}

fn same_file(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

/// A file name that the file system accepts and that is not valid text.
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn bad_file_name() -> std::ffi::OsString {
    #[cfg(windows)]
    return std::os::windows::ffi::OsStringExt::from_wide(&[0x62, 0xD800, 0x64]);
    #[cfg(not(windows))]
    return std::os::unix::ffi::OsStringExt::from_vec(b"bad\xff".to_vec());
}
