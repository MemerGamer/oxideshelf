//! How an installed AppImage is started: from Open, from its menu entry and from the command that
//! an error message shows. Without FUSE the AppImage unpacks itself first. That copy goes into a
//! folder of the launcher beside the app file, so it is as private as the app file itself.
use super::{
    desktop_path, escape_exec, escape_value, fuse_available, icon_value, menu_categories, OWN_ICON,
};
use crate::{
    store::{atomic_write, set_mode},
    AppId,
};
use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

const UNPACKED: &str = "unpacked";
/// The app keeps its temporary files in the same folder. Nothing else clears them.
const KEEP_TEMPORARY: Duration = Duration::from_secs(10 * 24 * 60 * 60);

fn unpacked_dir(program: &Path) -> PathBuf {
    program.with_file_name(UNPACKED)
}

fn variables(program: &Path, fuse: bool) -> Vec<(&'static str, PathBuf)> {
    // AppImageLauncher would offer to move the file out of the app's folder.
    let mut variables = vec![("APPIMAGELAUNCHER_DISABLE", PathBuf::from("1"))];
    if !fuse {
        variables.push(("APPIMAGE_EXTRACT_AND_RUN", PathBuf::from("1")));
        variables.push(("TMPDIR", unpacked_dir(program)));
    }
    variables
}

pub(crate) fn set_variables(command: &mut Command, program: &Path, fuse: bool) {
    for (key, value) in variables(program, fuse) {
        command.env(key, value);
    }
}

/// The `Exec` value of a menu entry.
pub(crate) fn menu_exec(program: &Path, fuse: bool) -> Result<String, String> {
    let path = program
        .to_str()
        .ok_or("The app path cannot be written to a menu entry")?;
    if path.contains(['\n', '\r']) {
        return Err("The app path contains a line break and cannot be added to the menu".into());
    }
    let mut exec = String::from("env ");
    for (key, value) in variables(program, fuse) {
        let variable = format!("{key}={}", value.display());
        if key == "TMPDIR" {
            exec += &escape_exec(&variable);
        } else {
            exec += &variable;
        }
        exec.push(' ');
    }
    Ok(exec + &escape_exec(path))
}

/// The same start as a command for a terminal.
pub(crate) fn terminal_command(program: &Path, fuse: bool) -> String {
    let quote = |path: &Path| format!("'{}'", path.display().to_string().replace('\'', r"'\''"));
    let mut command = String::from("env ");
    for (key, value) in variables(program, fuse) {
        command += &format!("{key}={} ", quote(&value));
    }
    command + &quote(program)
}

/// Makes the folder for the unpacked copy, or checks the one that is there.
pub(crate) fn prepare_unpacked_dir(program: &Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let dir = unpacked_dir(program);
    let made = fs::DirBuilder::new().mode(0o700).create(&dir);
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.file_type().is_dir() && meta.uid() == unsafe { libc::geteuid() } => {
            set_mode(&dir, 0o700)
        }
        Ok(_) => Err(format!(
            "The folder {} is a link or belongs to another account; remove it and try again",
            dir.display()
        )),
        // The app folder itself is missing. The app then has nothing to unpack either.
        Err(_) if made.is_err() && !program.parent().is_some_and(Path::is_dir) => Ok(()),
        Err(_) => Err(format!(
            "Oxideshelf could not make the folder {}",
            dir.display()
        )),
    }
}

/// Deletes the unpacked copies of an app, and its temporary files that are old. With `everything`
/// the whole folder goes. An app that is running keeps its files until the next time.
pub(crate) fn clear_unpacked(app_dir: &Path, everything: bool) {
    let dir = app_dir.join(UNPACKED);
    if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) || is_running(app_dir) {
        return;
    }
    if everything {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let Some(limit) = SystemTime::now().checked_sub(KEEP_TEMPORARY) else {
        return;
    };
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let copy = entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(b"appimage_extracted_");
        if copy || !changed_after(&path, limit) {
            let _ = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            };
        }
    }
    // Only when it is empty.
    let _ = fs::remove_dir(&dir);
}

fn changed_after(path: &Path, limit: SystemTime) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return true;
    };
    meta.modified().map_or(true, |time| time > limit)
        || meta.is_dir()
            && fs::read_dir(path).map_or(true, |mut entries| {
                entries.any(|entry| entry.map_or(true, |entry| changed_after(&entry.path(), limit)))
            })
}

/// Whether something runs from the app's folder, or uses the folder of the unpacked copy as its
/// `TMPDIR`. Everything that such an app starts has that, also when AppImageLauncher started the
/// file or the app is only a script.
fn is_running(app_dir: &Path) -> bool {
    let (Ok(app_dir), Ok(processes)) = (fs::canonicalize(app_dir), fs::read_dir("/proc")) else {
        return true;
    };
    let unpacked = app_dir.join(UNPACKED);
    processes.flatten().any(|process| {
        let process = process.path();
        fs::read_link(process.join("exe")).is_ok_and(|program| program.starts_with(&app_dir))
            || fs::read(process.join("environ")).is_ok_and(|variables| {
                variables
                    .split(|byte| *byte == 0)
                    .filter_map(|variable| variable.strip_prefix(b"TMPDIR="))
                    .any(|dir| {
                        fs::canonicalize(OsStr::from_bytes(dir)).is_ok_and(|dir| dir == unpacked)
                    })
            })
    })
}

/// Writes the start command of a menu entry again when an earlier version of the launcher made it
/// or FUSE was added or removed since. A line that the person changed stays, and so does the rest.
pub(crate) fn renew_menu_entry(data_home: &Path, id: &AppId, program: &Path, fuse: bool) {
    let path = desktop_path(data_home, id);
    let (Some(text), Ok(exec)) = (read_entry(&path), menu_exec(program, fuse)) else {
        return;
    };
    let renewed = renew_lines(&text, |key, value| {
        (key == "Exec" && is_own_exec(value, id)).then(|| exec.clone())
    });
    if renewed != text && (fuse || prepare_unpacked_dir(program).is_ok()) {
        let _ = atomic_write(&path, renewed.as_bytes(), 0o644);
    }
}

/// Fits the menu entry to a new version of the app. Only values that the launcher wrote are
/// changed. An entry that the person deleted, or replaced by a link, stays that way.
pub(crate) fn update_menu_entry(
    data_home: &Path,
    id: &AppId,
    old_name: &str,
    app: &oxideshelf_catalog::App,
    program: &Path,
    icon: Option<&Path>,
) -> Result<(), String> {
    let path = desktop_path(data_home, id);
    let Some(text) = read_entry(&path) else {
        return Ok(());
    };
    let fuse = fuse_available();
    if !fuse {
        prepare_unpacked_dir(program)?;
    }
    let exec = menu_exec(program, fuse)?;
    let icon = icon_value(data_home, icon)?;
    let app_icon = format!("/{}/apps/{}/icon.png", super::DIR_NAME, id.0);
    let mut renewed = renew_lines(&text, |key, value| match key {
        "Name" if value == escape_value(old_name) => Some(escape_value(&app.name)),
        "Exec" if is_own_exec(value, id) => Some(exec.clone()),
        "Icon" if value == OWN_ICON || value.ends_with(&app_icon) => Some(icon.clone()),
        _ => None,
    });
    // Only versions up to 0.3.0 ended an entry like this, so nobody chose this category.
    if let Some(start) = renewed.strip_suffix("Terminal=false\nCategories=Utility;\n") {
        let categories = menu_categories(Some(app.category));
        renewed = format!("{start}Categories={categories}\nTerminal=false\n");
    }
    if renewed != text {
        atomic_write(&path, renewed.as_bytes(), 0o644)?;
    }
    Ok(())
}

/// The text of a menu entry, when it is a file of a sensible size.
fn read_entry(path: &Path) -> Option<String> {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.len() < 64 * 1024)
        .then(|| fs::read_to_string(path).ok())?
}

/// The text with the values that `renew` has for a key and its value. Other lines stay.
fn renew_lines(text: &str, renew: impl Fn(&str, &str) -> Option<String>) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            line.split_once('=')
                .and_then(|(key, value)| Some(format!("{key}={}\n", renew(key, value.trim_end())?)))
                .unwrap_or_else(|| line.to_owned())
        })
        .collect()
}

fn is_own_exec(exec: &str, id: &AppId) -> bool {
    let Some(mut rest) = exec.strip_prefix("env APPIMAGELAUNCHER_DISABLE=1 ") else {
        return false;
    };
    rest = rest
        .strip_prefix("APPIMAGE_EXTRACT_AND_RUN=1 ")
        .unwrap_or(rest);
    if rest.starts_with("\"TMPDIR=") {
        let end = format!("/{}/{UNPACKED}\" ", id.0);
        rest = rest.split_once(&end).map_or(rest, |(_, program)| program);
    }
    rest.starts_with("\"/") && rest.ends_with(&format!("/{}/app.AppImage\"", id.0))
}
