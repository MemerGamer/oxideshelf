//! The folders of an installed app: unpack and check a new version, swap it in, undo the swap,
//! remove it, and repair what an interruption left behind.
use super::{
    archive, in_use_message, is_in_use, keep, names::MARKER, program, Host, CURRENT, KEPT,
};
use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

const STAGING: &str = ".new";
const UNPACKING: &str = ".unpacking";
const PREVIOUS: &str = ".previous";
const REMOVING: &str = ".removing";
const DOWNLOAD: &str = ".download.part";
/// How often to look whether a program still runs, with a pause after each look: two seconds.
const LOOKS: u32 = 12;
/// How often to try to move a folder. No program of the app runs then, but Windows can hold the
/// folder of a program that has just ended for some seconds: ten seconds, and less in tests.
const RENAMES: u32 = if cfg!(test) { 4 } else { 65 };
const PAUSE: Duration = Duration::from_millis(150);
const MAX_PROBES: usize = 4000;

/// The checked download that becomes the app.
pub(crate) enum Download<'a> {
    Zip(&'a Path),
    Exe(&'a Path),
}

/// A new version that is unpacked and checked, waiting in `.new`.
#[derive(Debug)]
pub(crate) struct Staged {
    /// The program to start, below `current/`, written with `/`.
    pub program: String,
}

fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            fs::remove_file(path).or_else(|_| fs::remove_dir(path))
        }
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Deletes a version that is not needed any more. It moves to `.new` first, which is always
/// cleared, so that a half-deleted folder is not taken for a version of the app later.
fn discard(app_dir: &Path, folder: &Path) -> io::Result<()> {
    let bin = app_dir.join(STAGING);
    let _ = remove_tree(&bin);
    if fs::rename(folder, &bin).is_ok() {
        remove_tree(&bin)
    } else {
        remove_tree(folder)
    }
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Whether `path` is a real folder. A missing path is `false`; a file or a link is an error.
fn real_folder(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(
            "An app folder holds something that is not a folder; remove it and try again".into(),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Oxideshelf could not inspect an app folder".into()),
    }
}

fn marker_of(folder: &Path) -> Option<String> {
    let path = folder.join(MARKER);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 256 {
        return None;
    }
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}

fn rename_retry(host: &dyn Host, from: &Path, to: &Path) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match host.rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if is_in_use(&error) && attempt < RENAMES => {
                attempt += 1;
                thread::sleep(PAUSE);
            }
            Err(error) => return Err(error),
        }
    }
}

/// Whether a program of the app in `root` is running. An app that was just closed, or a virus
/// scanner, can hold a file for a moment longer, so this looks again before it says yes.
pub(crate) fn in_use(host: &dyn Host, root: &Path) -> bool {
    for look in 1..=LOOKS {
        if host.locked_file(root).is_none() {
            return false;
        }
        if look < LOOKS {
            thread::sleep(PAUSE);
        }
    }
    true
}

pub(super) fn is_program_file(path: &Path) -> bool {
    path.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("exe") || ending.eq_ignore_ascii_case("dll")
    })
}

/// A program or library below `root` that another process holds. A running program cannot be
/// opened for writing, so this finds it without changing anything.
pub(crate) fn locked_file(root: &Path) -> Option<PathBuf> {
    let mut pending = vec![root.to_owned()];
    let mut probes = 0;
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && is_program_file(&path) {
                probes += 1;
                if probes > MAX_PROBES {
                    return None;
                }
                if let Err(error) = OpenOptions::new().write(true).open(&path) {
                    if matches!(error.raw_os_error(), Some(32 | 33)) {
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

/// Checks a tree that was just unpacked (only files and folders, no links) and lists its files.
fn plain_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut pending = vec![root.to_owned()];
    let mut files = Vec::new();
    while let Some(folder) = pending.pop() {
        let entries = fs::read_dir(&folder).map_err(|_| "The unpacked app could not be checked")?;
        for entry in entries {
            let entry = entry.map_err(|_| "The unpacked app could not be checked")?;
            let kind = entry
                .file_type()
                .map_err(|_| "The unpacked app could not be checked")?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            } else {
                return Err(
                    "The unpacked app has a link, which the launcher does not accept".into(),
                );
            }
        }
    }
    Ok(files)
}

/// Unpacks and checks a new version in `.new`, next to `current`, so that the last step is a
/// rename on the same volume. `mark` is called for every file that comes from the internet.
/// `stop` is asked often and ends the work. On any error `.new` is removed.
pub(crate) fn stage(
    app_dir: &Path,
    download: Download<'_>,
    id: &str,
    name: &str,
    sha256: &str,
    mark: &mut dyn FnMut(&Path) -> Result<(), String>,
    stop: &dyn Fn() -> bool,
) -> Result<Staged, String> {
    let staging = app_dir.join(STAGING);
    let holder = app_dir.join(UNPACKING);
    for leftover in [&staging, &holder] {
        remove_tree(leftover)
            .map_err(|_| "Oxideshelf could not clear an earlier unfinished update")?;
    }
    let result = stage_into(&staging, &holder, download, id, name, sha256, mark, stop);
    if result.is_err() {
        let _ = remove_tree(&staging);
        let _ = remove_tree(&holder);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn stage_into(
    staging: &Path,
    holder: &Path,
    download: Download<'_>,
    id: &str,
    name: &str,
    sha256: &str,
    mark: &mut dyn FnMut(&Path) -> Result<(), String>,
    stop: &dyn Fn() -> bool,
) -> Result<Staged, String> {
    let program = match download {
        Download::Zip(zip) => {
            let files = archive::unpack(zip, holder, staging, stop)?;
            program::choose(id, name, &files)?
        }
        Download::Exe(exe) => {
            fs::create_dir(staging)
                .map_err(|_| "Oxideshelf could not create a folder for the new version")?;
            let file = format!("{id}.exe");
            fs::rename(exe, staging.join(&file))
                .map_err(|_| "Oxideshelf could not move the downloaded program")?;
            file
        }
    };
    // Every file carries the mark of the internet before anything else happens to the tree.
    for file in plain_files(staging)? {
        mark(&file)?;
    }
    let program_path = program
        .split('/')
        .fold(staging.to_owned(), |path, part| path.join(part));
    match fs::symlink_metadata(&program_path) {
        Ok(meta) if meta.is_file() => {}
        _ => return Err("The unpacked app has no program to start".into()),
    }
    keep::write_list(staging)?;
    fs::write(staging.join(MARKER), format!("{sha256}\n"))
        .map_err(|_| "Oxideshelf could not write in the app folder")?;
    Ok(Staged { program })
}

/// Deletes a version that was unpacked in `.new` but not put in place.
pub(crate) fn discard_staged(app_dir: &Path) {
    let _ = remove_tree(&app_dir.join(STAGING));
}

fn swap_message(name: &str, error: &io::Error) -> String {
    if is_in_use(error) {
        in_use_message(name, "the current version is unchanged and still works.")
    } else {
        let code = error
            .raw_os_error()
            .map_or(String::new(), |code| format!(" (system error {code})"));
        format!(
            "The new version of {name} could not be put in place{code}; the current version is unchanged and still works"
        )
    }
}

/// The old version, kept in `.previous` until the update is final.
#[derive(Debug)]
pub(crate) struct Swapped {
    app_dir: PathBuf,
    had_previous: bool,
}

/// Puts the staged version in place of `current`. The old version moves to `.previous`. When the
/// old version is running, or any step fails, the old version stays where it is and still works.
/// The files that the app made in its folder are carried over (see `keep`).
pub(crate) fn swap_in(app_dir: &Path, host: &dyn Host, name: &str) -> Result<Swapped, String> {
    let staging = app_dir.join(STAGING);
    let result = swap_inner(app_dir, host, name);
    if result.is_err() {
        let _ = remove_tree(&staging);
    }
    result
}

fn swap_inner(app_dir: &Path, host: &dyn Host, name: &str) -> Result<Swapped, String> {
    let current = app_dir.join(CURRENT);
    let previous = app_dir.join(PREVIOUS);
    let staging = app_dir.join(STAGING);
    if exists(&previous) {
        return Err(
            "A leftover of an earlier update needs attention; restart Oxideshelf and try again"
                .into(),
        );
    }
    let had_current = real_folder(&current)?;
    if had_current {
        // Only a folder that the launcher made is replaced, and then deleted.
        if marker_of(&current).is_none() {
            return Err("The app folder was not made by Oxideshelf, or it was changed, so the new version was not put in place".into());
        }
        if in_use(host, &current) {
            return Err(in_use_message(
                name,
                "the current version is unchanged and still works.",
            ));
        }
        rename_retry(host, &current, &previous).map_err(|error| swap_message(name, &error))?;
    }
    let kept = app_dir.join(KEPT);
    let carried = if had_current {
        keep::carry_over(&previous, &staging)
    } else if real_folder(&kept)? {
        keep::carry_over(&kept, &staging)
    } else {
        Ok(())
    };
    if let Err(error) = carried {
        if had_current && rename_retry(host, &previous, &current).is_err() {
            return Err(format!("{error}. Restart Oxideshelf to repair the app"));
        }
        return Err(error);
    }
    if let Err(error) = rename_retry(host, &staging, &current) {
        if had_current && rename_retry(host, &previous, &current).is_err() {
            return Err(format!(
                "The new version of {name} could not be put in place, and the old one could not be put back; restart Oxideshelf to repair it"
            ));
        }
        return Err(swap_message(name, &error));
    }
    Ok(Swapped {
        app_dir: app_dir.to_owned(),
        had_previous: had_current,
    })
}

impl Swapped {
    /// The update is final: the old version is deleted. A file that is still held stays behind
    /// and is cleared at the next start. The files that the app made are in the new version now.
    pub(crate) fn commit(self) {
        if self.had_previous {
            let _ = discard(&self.app_dir, &self.app_dir.join(PREVIOUS));
        }
        let _ = remove_tree(&self.app_dir.join(KEPT));
    }

    /// The update failed after the swap: the old version comes back.
    pub(crate) fn undo(self, host: &dyn Host) {
        let current = self.app_dir.join(CURRENT);
        let previous = self.app_dir.join(PREVIOUS);
        let discarded = self.app_dir.join(STAGING);
        if !self.had_previous {
            let _ = remove_tree(&current);
            return;
        }
        if rename_retry(host, &current, &discarded).is_err() {
            let _ = remove_tree(&current);
        }
        let _ = rename_retry(host, &previous, &current);
        let _ = remove_tree(&discarded);
    }
}

/// A version that moved aside for its removal.
#[derive(Debug)]
pub(crate) struct Removal {
    app_dir: PathBuf,
    moved: bool,
}

/// Moves the installed version aside. It touches nothing but the folder that the launcher made,
/// and only when that folder carries the marker of the launcher.
pub(crate) fn begin_remove(app_dir: &Path, host: &dyn Host, name: &str) -> Result<Removal, String> {
    let current = app_dir.join(CURRENT);
    let removing = app_dir.join(REMOVING);
    if exists(&removing) {
        return Err(
            "A leftover of an earlier removal needs attention; restart Oxideshelf and try again"
                .into(),
        );
    }
    if !real_folder(&current)? {
        return Ok(Removal {
            app_dir: app_dir.to_owned(),
            moved: false,
        });
    }
    if marker_of(&current).is_none() {
        return Err(
            "The app folder was not made by Oxideshelf, or it was changed, so it was not removed"
                .into(),
        );
    }
    if in_use(host, &current) {
        return Err(in_use_message(name, "nothing was removed."));
    }
    // An install brings these files back into `current`, so this is an old copy of them.
    remove_tree(&app_dir.join(KEPT))
        .map_err(|_| "Oxideshelf could not clear an old copy of the app's files")?;
    rename_retry(host, &current, &removing).map_err(|error| {
        if is_in_use(&error) {
            in_use_message(name, "nothing was removed.")
        } else {
            "The app could not be moved out of the way; nothing was removed".to_owned()
        }
    })?;
    Ok(Removal {
        app_dir: app_dir.to_owned(),
        moved: true,
    })
}

impl Removal {
    /// The removal is final. The files that the app made go to `kept`. If they cannot, nothing
    /// is deleted, and the next start tries again.
    pub(crate) fn finish(self) {
        let _ = save_and_discard(&self.app_dir, &self.app_dir.join(REMOVING));
    }

    /// The removal failed later: the app comes back.
    pub(crate) fn undo(self, host: &dyn Host) {
        if self.moved {
            let _ = rename_retry(
                host,
                &self.app_dir.join(REMOVING),
                &self.app_dir.join(CURRENT),
            );
        }
    }
}

/// Deletes a version of the app, but not the files that the app made in it.
fn save_and_discard(app_dir: &Path, folder: &Path) -> Result<(), String> {
    if !real_folder(folder)? {
        return Ok(());
    }
    keep::save(folder, &app_dir.join(KEPT))?;
    discard(app_dir, folder).map_err(|_| "Oxideshelf could not clear a leftover app folder".into())
}

/// Repairs an app folder after an interruption. `record_sha` is the SHA-256 in the record of the
/// app, or `None` when the app has no record. The folder that matches the record wins.
pub(crate) fn recover(app_dir: &Path, record_sha: Option<&str>) -> Result<(), String> {
    match fs::symlink_metadata(app_dir) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) if record_sha.is_none() => return Ok(()),
        Ok(_) => return Err("An app folder is not a real directory".into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err("Oxideshelf could not inspect an app folder".into()),
    }
    let current = app_dir.join(CURRENT);
    let previous = app_dir.join(PREVIOUS);
    let removing = app_dir.join(REMOVING);
    remove_tree(&app_dir.join(DOWNLOAD))
        .map_err(|_| "Oxideshelf could not clear an interrupted download")?;
    remove_tree(&app_dir.join(STAGING))
        .map_err(|_| "Oxideshelf could not clear an interrupted update")?;
    remove_tree(&app_dir.join(UNPACKING))
        .map_err(|_| "Oxideshelf could not clear an interrupted update")?;
    let Some(sha) = record_sha else {
        if marker_of(&current).is_some() {
            save_and_discard(app_dir, &current)?;
        }
        save_and_discard(app_dir, &removing)?;
        save_and_discard(app_dir, &previous)?;
        let _ = remove_tree(&app_dir.join("icon.png"));
        let _ = fs::remove_dir(app_dir);
        return Ok(());
    };
    let matches = |folder: &Path| marker_of(folder).as_deref() == Some(sha);
    let restore = |from: &Path| -> Result<(), String> {
        remove_tree(&current)
            .map_err(|_| "Oxideshelf could not restore the previous app release")?;
        fs::rename(from, &current)
            .map_err(|_| "Oxideshelf could not restore the previous app release".to_owned())
    };
    if exists(&previous) {
        if matches(&current) {
            discard(app_dir, &previous)
                .map_err(|_| "Oxideshelf could not clear an old app backup")?;
        } else if matches(&previous) {
            restore(&previous)?;
        } else {
            return Err(
                "The app update was interrupted and neither folder matches the installed record"
                    .into(),
            );
        }
    }
    if exists(&removing) {
        if matches(&current) {
            remove_tree(&removing)
                .map_err(|_| "Oxideshelf could not clear an interrupted removal")?;
        } else if matches(&removing) {
            restore(&removing)?;
        } else {
            return Err("The app removal was interrupted and the folder does not match the installed record".into());
        }
    }
    if matches(&current) {
        // The install brought these files back into `current`.
        remove_tree(&app_dir.join(KEPT))
            .map_err(|_| "Oxideshelf could not clear an old copy of the app's files")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows_install::testing::TestHost;
    use crate::zipcheck::testzip::{zip, Part};

    const OLD: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    fn zip_with(dir: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join(name);
        let parts: Vec<Part> = files
            .iter()
            .map(|(file, bytes)| Part::file(file, bytes))
            .collect();
        fs::write(&path, zip(&parts)).unwrap();
        path
    }
    fn no_mark(_: &Path) -> Result<(), String> {
        Ok(())
    }
    fn read(app: &Path, relative: &str) -> String {
        fs::read_to_string(app.join(relative)).unwrap()
    }
    /// Installs `files` as the version with the hash `sha`.
    fn install(
        app: &Path,
        host: &TestHost,
        files: &[(&str, &[u8])],
        sha: &str,
    ) -> Result<Swapped, String> {
        let zip = zip_with(app, "download.zip", files);
        stage(
            app,
            Download::Zip(&zip),
            "sample",
            "Sample",
            sha,
            &mut no_mark,
            &|| false,
        )?;
        fs::remove_file(&zip).unwrap();
        swap_in(app, host, "Sample")
    }
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_first_install_puts_the_unpacked_app_in_current() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        let swapped = install(
            app,
            &host,
            &[("Sample/Sample.exe", b"v1"), ("Sample/res/a.txt", b"a")],
            OLD,
        )
        .unwrap();
        swapped.commit();
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
        assert_eq!(read(app, "current/res/a.txt"), "a");
        assert_eq!(read(app, "current/.oxideshelf-release").trim(), OLD);
    }

    #[test]
    fn an_update_replaces_the_old_version_and_commit_deletes_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        let swapped =
            install(app, &host, &[("Sample.exe", b"v2"), ("new.dll", b"n")], NEW).unwrap();
        assert_eq!(read(app, "current/Sample.exe"), "v2");
        assert_eq!(read(app, ".previous/Sample.exe"), "v1");
        swapped.commit();
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v2");
    }

    #[test]
    fn undo_brings_the_old_version_back() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        let swapped = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap();
        swapped.undo(&host);
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
        assert_eq!(read(app, "current/.oxideshelf-release").trim(), OLD);

        let fresh = tempfile::tempdir().unwrap();
        let swapped = install(fresh.path(), &host, &[("Sample.exe", b"v1")], OLD).unwrap();
        swapped.undo(&host);
        assert!(names(fresh.path()).is_empty());
    }

    #[test]
    fn a_running_program_stops_an_update_and_the_old_version_keeps_working() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        host.set_probe_locked(true);
        let error = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap_err();
        assert!(error.contains("Close it"), "{error}");
        assert!(error.contains("still works"), "{error}");
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }

    #[test]
    fn a_refused_rename_stops_an_update_the_same_way() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        host.refuse_renaming("current");
        let error = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap_err();
        assert!(error.contains("is open"), "{error}");
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }

    #[test]
    fn a_failure_while_activating_the_new_version_puts_the_old_one_back() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        host.refuse_renaming(".new");
        let error = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap_err();
        assert!(error.contains("unchanged"), "{error}");
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }

    #[test]
    fn a_bad_archive_leaves_no_staging_folder_and_the_old_version_alone() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        let zip = zip_with(app, "download.zip", &[("../evil.exe", b"x")]);
        let error = stage(
            app,
            Download::Zip(&zip),
            "sample",
            "Sample",
            NEW,
            &mut no_mark,
            &|| false,
        )
        .unwrap_err();
        assert!(error.contains("not safe"), "{error}");
        let zip = zip_with(app, "download.zip", &[("readme.txt", b"x")]);
        let error = stage(
            app,
            Download::Zip(&zip),
            "sample",
            "Sample",
            NEW,
            &mut no_mark,
            &|| false,
        )
        .unwrap_err();
        assert!(error.contains("no program"), "{error}");
        fs::remove_file(zip).unwrap();
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }

    #[test]
    fn a_single_program_is_installed_under_the_id_and_marked() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let download = app.join(".download.part");
        fs::write(&download, b"MZ single").unwrap();
        let mut marked = Vec::new();
        let staged = stage(
            app,
            Download::Exe(&download),
            "rusty-teams",
            "Rusty Teams",
            NEW,
            &mut |path| {
                marked.push(path.to_owned());
                Ok(())
            },
            &|| false,
        )
        .unwrap();
        assert_eq!(staged.program, "rusty-teams.exe");
        assert!(!download.exists());
        assert_eq!(read(app, ".new/rusty-teams.exe"), "MZ single");
        assert_eq!(marked, [app.join(".new/rusty-teams.exe")]);
    }

    #[test]
    fn a_failed_mark_stops_the_install_and_clears_the_staging_folder() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let zip = zip_with(app, "download.zip", &[("Sample.exe", b"v1")]);
        let error = stage(
            app,
            Download::Zip(&zip),
            "sample",
            "Sample",
            OLD,
            &mut |_| Err("The folder cannot keep the internet mark".to_owned()),
            &|| false,
        )
        .unwrap_err();
        assert!(error.contains("internet mark"));
        assert!(!app.join(".new").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_unpacked_tree_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc", dir.path().join("link")).unwrap();
        assert!(plain_files(dir.path()).unwrap_err().contains("link"));
    }

    #[test]
    fn a_removal_moves_the_app_aside_and_finish_deletes_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        let removal = begin_remove(app, &host, "Sample").unwrap();
        assert_eq!(names(app), [".removing"]);
        removal.finish();
        assert!(names(app).is_empty());
    }

    #[test]
    fn a_removal_can_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        begin_remove(app, &host, "Sample").unwrap().undo(&host);
        assert_eq!(names(app), ["current"]);
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }

    #[test]
    fn a_running_program_stops_a_removal() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        host.set_probe_locked(true);
        let error = begin_remove(app, &host, "Sample").unwrap_err();
        assert!(error.contains("nothing was removed"), "{error}");
        host.set_probe_locked(false);
        host.refuse_renaming("current");
        let error = begin_remove(app, &host, "Sample").unwrap_err();
        assert!(error.contains("nothing was removed"), "{error}");
        assert_eq!(names(app), ["current"]);
    }

    #[test]
    fn a_program_that_was_just_closed_does_not_stop_a_removal() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        host.unlock_after(2);
        begin_remove(app, &host, "Sample").unwrap().finish();
        assert!(names(app).is_empty());
    }

    #[test]
    fn a_folder_without_the_marker_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::create_dir(app.join("current")).unwrap();
        fs::write(app.join("current/precious.txt"), b"mine").unwrap();
        let host = TestHost::default();
        let error = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap_err();
        assert!(error.contains("not made by Oxideshelf"), "{error}");
        assert_eq!(read(app, "current/precious.txt"), "mine");
        assert_eq!(names(app), ["current"]);
    }

    #[test]
    fn a_folder_without_the_marker_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::create_dir(app.join("current")).unwrap();
        fs::write(app.join("current/precious.txt"), b"mine").unwrap();
        let host = TestHost::default();
        let error = begin_remove(app, &host, "Sample").unwrap_err();
        assert!(error.contains("not made by Oxideshelf"), "{error}");
        assert_eq!(read(app, "current/precious.txt"), "mine");
    }

    fn app_with(
        current: Option<&str>,
        previous: Option<&str>,
        removing: Option<&str>,
    ) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, sha) in [
            ("current", current),
            ("previous", previous),
            ("removing", removing),
        ] {
            let Some(sha) = sha else { continue };
            let folder = dir.path().join(if name == "current" {
                "current".to_owned()
            } else {
                format!(".{name}")
            });
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(MARKER), format!("{sha}\n")).unwrap();
            fs::write(folder.join("Sample.exe"), name).unwrap();
        }
        dir
    }

    #[test]
    fn recovery_after_an_interrupted_update() {
        // The old version moved aside, the new one not yet in place.
        let dir = app_with(None, Some(OLD), None);
        fs::create_dir(dir.path().join(".new")).unwrap();
        recover(dir.path(), Some(OLD)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
        assert_eq!(read(dir.path(), "current/Sample.exe"), "previous");

        // The new version is in place, the record still names the old one.
        let dir = app_with(Some(NEW), Some(OLD), None);
        recover(dir.path(), Some(OLD)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
        assert_eq!(read(dir.path(), "current/.oxideshelf-release").trim(), OLD);

        // The record names the new version: the old one is garbage.
        let dir = app_with(Some(NEW), Some(OLD), None);
        recover(dir.path(), Some(NEW)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
        assert_eq!(read(dir.path(), "current/Sample.exe"), "current");

        // Neither folder matches: nothing is deleted.
        let dir = app_with(Some(NEW), Some(OLD), None);
        let error = recover(dir.path(), Some("3".repeat(64).as_str())).unwrap_err();
        assert!(error.contains("neither"), "{error}");
        assert_eq!(names(dir.path()), [".previous", "current"]);
    }

    #[test]
    fn recovery_after_an_interrupted_removal() {
        let dir = app_with(None, None, Some(OLD));
        recover(dir.path(), Some(OLD)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
        let dir = app_with(Some(OLD), None, Some(OLD));
        recover(dir.path(), Some(OLD)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
        // The record is gone: the rest of the removal is finished.
        let dir = app_with(None, None, Some(OLD));
        fs::write(dir.path().join("icon.png"), b"png").unwrap();
        recover(dir.path(), None).unwrap();
        assert!(!dir.path().exists());
    }

    #[test]
    fn recovery_clears_downloads_and_unfinished_folders() {
        let dir = app_with(Some(OLD), None, None);
        fs::write(dir.path().join(".download.part"), b"half").unwrap();
        fs::create_dir(dir.path().join(".new")).unwrap();
        recover(dir.path(), Some(OLD)).unwrap();
        assert_eq!(names(dir.path()), ["current"]);
    }

    #[test]
    fn recovery_without_a_record_removes_only_what_the_launcher_made() {
        let dir = app_with(Some(OLD), Some(NEW), None);
        recover(dir.path(), None).unwrap();
        assert!(!dir.path().exists());
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("current")).unwrap();
        fs::write(dir.path().join("current/mine.txt"), b"x").unwrap();
        recover(dir.path(), None).unwrap();
        assert_eq!(read(dir.path(), "current/mine.txt"), "x");
        recover(&dir.path().join("missing"), Some(OLD)).unwrap();
    }

    #[test]
    fn an_interruption_never_deletes_the_files_of_the_app() {
        // The states of an update and of a removal, with the record gone and with the record.
        for (state, record) in [
            ((None, Some(OLD), None), None),
            ((Some(NEW), Some(OLD), None), None),
            ((None, None, Some(OLD)), None),
            ((None, Some(OLD), None), Some(OLD)),
            ((None, None, Some(OLD)), Some(OLD)),
            ((Some(OLD), None, None), None),
        ] {
            let dir = app_with(state.0, state.1, state.2);
            let app = dir.path();
            for name in ["current", ".previous", ".removing"] {
                let folder = app.join(name);
                if folder.exists() {
                    keep::write_list(&folder).unwrap();
                    fs::write(folder.join("inbox.db"), "letters").unwrap();
                }
            }
            recover(app, record).unwrap();
            recover(app, record).unwrap();
            let (left, inside) = if record.is_some() {
                ("current", "current/inbox.db")
            } else {
                ("kept", "kept/inbox.db")
            };
            assert_eq!(names(app), [left], "{state:?}");
            assert_eq!(read(app, inside), "letters", "{state:?}");
        }
    }

    #[test]
    fn a_leftover_previous_folder_blocks_a_new_swap() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let host = TestHost::default();
        install(app, &host, &[("Sample.exe", b"v1")], OLD)
            .unwrap()
            .commit();
        fs::create_dir(app.join(".previous")).unwrap();
        let error = install(app, &host, &[("Sample.exe", b"v2")], NEW).unwrap_err();
        assert!(error.contains("needs attention"), "{error}");
        assert_eq!(read(app, "current/Sample.exe"), "v1");
    }
}
