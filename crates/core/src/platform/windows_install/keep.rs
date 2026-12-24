//! The files that an app made in its own folder: settings, and sometimes all of its data, because
//! a portable app keeps them next to its program. They belong to the person, so an update carries
//! them over and a removal puts them in `kept/`, from where the next install brings them back.
//!
//! When a version is unpacked, [`write_list`] writes down every file of the release. A file that
//! is not on the list, or that has other content than the list says, was made by the app. Programs
//! of the release are never carried over: an old program must not replace a new one.
//!
//! Without a list (a version from before there were lists), and when a program of the release has
//! changed (the app updated itself), nobody can tell a changed release file from a setting. A
//! file that the new release has as well is then taken from the new release. In `kept/`, the
//! list therefore names the files that are the person's for sure, and only those replace a file
//! of the next release.
//!
//! Files are carried over as hard links. That needs no space for a large mailbox, and the folder
//! that they come from stays complete until the update is final, so a failure loses nothing.
use super::{names::MARKER, tree::is_program_file};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

/// The list of the files that came with the release. In `kept`: the files that did not.
pub(crate) const LIST: &str = ".oxideshelf-files";

const UNREADABLE: &str = "The files in the app folder could not be read";
/// The name of a file while it is copied. A copy that was cut short never gets the real name.
const PART: &str = ".oxideshelf-part";
const NOT_CARRIED: &str =
    "The files that the app keeps in its own folder could not be carried over";
const OTHER_FILE: &str = "Another version of a file of the app was saved earlier";

/// A file below an app folder, with its path written with `/`.
struct Item {
    name: String,
    path: PathBuf,
}

impl Item {
    /// The name in the list.
    fn key(&self) -> String {
        self.name.to_lowercase()
    }
}

struct Tree {
    files: Vec<Item>,
    has_link: bool,
}

/// Every file below `root`, without the launcher's own two. Links are not followed.
fn walk(root: &Path) -> Result<Tree, String> {
    let mut tree = Tree {
        files: Vec::new(),
        has_link: false,
    };
    let mut pending = vec![(root.to_owned(), String::new())];
    while let Some((folder, prefix)) = pending.pop() {
        for entry in fs::read_dir(&folder).map_err(|_| UNREADABLE)? {
            let entry = entry.map_err(|_| UNREADABLE)?;
            let kind = entry.file_type().map_err(|_| UNREADABLE)?;
            let leaf = entry.file_name();
            let Some(leaf) = leaf.to_str() else {
                return Err("The app folder has a file name that is not valid text".into());
            };
            if leaf == PART || prefix.is_empty() && (leaf == MARKER || leaf == LIST) {
                continue;
            }
            let name = format!("{prefix}{leaf}");
            if kind.is_dir() {
                pending.push((entry.path(), format!("{name}/")));
            } else if kind.is_file() {
                tree.files.push(Item {
                    name,
                    path: entry.path(),
                });
            } else {
                tree.has_link = true;
            }
        }
    }
    Ok(tree)
}

fn content(path: &Path) -> io::Result<(u64, u32)> {
    let mut file = File::open(path)?;
    let mut crc = crc32fast::Hasher::new();
    let mut size = 0;
    let mut buffer = [0u8; 32 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, crc.finalize()));
        }
        size += read as u64;
        crc.update(&buffer[..read]);
    }
}

/// Writes the list for a version that was just unpacked in `root`.
pub(super) fn write_list(root: &Path) -> Result<(), String> {
    let mut text = String::new();
    for item in walk(root)?.files {
        let (size, crc) = content(&item.path).map_err(|_| UNREADABLE)?;
        text.push_str(&format!("{size} {crc:08x} {}\n", item.name));
    }
    fs::write(root.join(LIST), text).map_err(|_| "Oxideshelf could not write in the app folder")?;
    Ok(())
}

/// What is known about the files in an app folder.
struct Origin {
    /// The files of the release by name in lower case, as Windows compares names. `None` for a
    /// version that was installed before there were lists.
    list: Option<HashMap<String, (u64, u32)>>,
    /// Whether the list still describes the release in the folder.
    exact: bool,
}

impl Origin {
    fn of(root: &Path, tree: &Tree) -> Result<Self, String> {
        let list = match fs::read_to_string(root.join(LIST)) {
            Ok(text) => parse_list(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err(UNREADABLE.into()),
        };
        let mut exact = list.is_some();
        for item in tree.files.iter().filter(|item| is_program_file(&item.path)) {
            if let Some(released) = list.as_ref().and_then(|list| list.get(&item.key())) {
                exact &= content(&item.path).map_err(|_| UNREADABLE)? == *released;
            }
        }
        Ok(Self { list, exact })
    }

    /// Whether the app made or changed this file.
    fn made_by_app(&self, item: &Item) -> Result<bool, String> {
        let Some(list) = &self.list else {
            return Ok(!is_program_file(&item.path));
        };
        Ok(match list.get(&item.key()) {
            None => true,
            Some(_) if is_program_file(&item.path) => false,
            Some(released) => content(&item.path).map_err(|_| UNREADABLE)? != *released,
        })
    }
}

fn parse_list(text: &str) -> Option<HashMap<String, (u64, u32)>> {
    text.lines()
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            let size = parts.next()?.parse().ok()?;
            let crc = u32::from_str_radix(parts.next()?, 16).ok()?;
            Some((parts.next()?.to_lowercase(), (size, crc)))
        })
        .collect()
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn same(one: &Path, other: &Path) -> Result<bool, String> {
    let read = |path| content(path).map_err(|_| UNREADABLE);
    Ok(read(one)? == read(other)?)
}

/// Puts a file at `target`, also over an older one. It gets that name only when it is complete.
fn put(item: &Item, target: &Path) -> Result<(), String> {
    let place = || -> io::Result<()> {
        let folder = target.parent().unwrap_or(target);
        fs::create_dir_all(folder)?;
        let part = folder.join(PART);
        let _ = fs::remove_file(&part);
        let result = fs::hard_link(&item.path, &part)
            .or_else(|_| fs::copy(&item.path, &part).map(|_| ()))
            .and_then(|()| fs::rename(&part, target));
        let _ = fs::remove_file(&part);
        result
    };
    place().map_err(|_| NOT_CARRIED.to_owned())
}

/// Brings the files that the app made in `from` into `to`, the next version of the app. They
/// replace files of the new release with the same name, except programs, and except when nobody
/// can tell whether the old release or the app made them.
pub(super) fn carry_over(from: &Path, to: &Path) -> Result<(), String> {
    let tree = walk(from)?;
    if tree.has_link {
        return Err("The app folder has a link in it, which Oxideshelf cannot carry over to the new version. Move it away and try again".into());
    }
    let origin = Origin::of(from, &tree)?;
    for item in &tree.files {
        let target = to.join(&item.name);
        let new_release_wins = exists(&target) && (!origin.exact || is_program_file(&target));
        if !new_release_wins && origin.made_by_app(item)? {
            put(item, &target)?;
        }
    }
    Ok(())
}

/// The names, in lower case, of the files in `kept` that are the person's for sure.
fn sure_names(kept: &Path) -> Result<BTreeSet<String>, String> {
    match fs::read_to_string(kept.join(LIST)) {
        Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(_) => Err(UNREADABLE.into()),
    }
}

/// Puts the files that the app made in `from` into the folder `kept`. The folder is only made
/// when there is such a file. When this returns `Ok`, every one of them is in `kept`, and `from`
/// is not needed any more. Doing it again changes nothing. A file that is in `kept` with other
/// content is an error, or stays as it is when `from` is `older` than what was saved before.
pub(super) fn save(from: &Path, kept: &Path, older: bool) -> Result<(), String> {
    let tree = walk(from)?;
    let origin = Origin::of(from, &tree)?;
    let mut made = Vec::new();
    for item in &tree.files {
        let target = kept.join(&item.name);
        if !origin.made_by_app(item)? || older && exists(&target) {
            continue;
        }
        if exists(&target) && !same(&item.path, &target)? {
            return Err(OTHER_FILE.into());
        }
        made.push((item, target));
    }
    if made.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(kept).map_err(|_| NOT_CARRIED)?;
    if origin.exact {
        let mut sure = sure_names(kept)?;
        sure.extend(made.iter().map(|(item, _)| item.key()));
        let text: String = sure.iter().map(|name| format!("{name}\n")).collect();
        let part = kept.join(PART);
        fs::write(&part, text)
            .and_then(|()| fs::rename(&part, kept.join(LIST)))
            .map_err(|_| NOT_CARRIED)?;
    }
    for (item, target) in made {
        if !exists(&target) {
            put(item, &target)?;
        }
    }
    Ok(())
}

/// Brings the files in `kept` into `to`, a version of the app. Returns whether `kept` is not
/// needed any more. It still is when the app in `to` has made another file with the same name:
/// that file is not replaced.
pub(super) fn restore(kept: &Path, to: &Path) -> Result<bool, String> {
    let sure = sure_names(kept)?;
    let origin = Origin::of(to, &walk(to)?)?;
    let mut complete = true;
    for item in &walk(kept)?.files {
        let there = Item {
            name: item.name.clone(),
            path: to.join(&item.name),
        };
        if !exists(&there.path) {
            put(item, &there.path)?;
        } else if sure.contains(&item.key())
            && !is_program_file(&there.path)
            && !same(&item.path, &there.path)?
        {
            if origin.made_by_app(&there)? {
                complete = false;
            } else {
                put(item, &there.path)?;
            }
        }
    }
    Ok(complete)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            write(dir.path(), name, text);
        }
        dir
    }
    fn write(root: &Path, name: &str, text: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn files(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = walk(root)
            .unwrap()
            .files
            .into_iter()
            .map(|item| item.name)
            .collect();
        names.sort();
        names
    }
    fn read(root: &Path, name: &str) -> String {
        fs::read_to_string(root.join(name)).unwrap()
    }

    #[test]
    fn made_and_changed_files_are_carried_over_and_files_of_the_release_are_not() {
        let old = folder(&[
            ("App.exe", "v1"),
            ("old.dll", "v1"),
            ("readme.txt", "v1"),
            ("config.ini", "default"),
        ]);
        write_list(old.path()).unwrap();
        write(old.path(), "config.ini", "changed");
        write(old.path(), "Data/mail/inbox.db", "letters");
        let new = folder(&[
            ("App.exe", "v2"),
            ("readme.txt", "v2"),
            ("config.ini", "new default"),
        ]);
        carry_over(old.path(), new.path()).unwrap();
        assert_eq!(
            files(new.path()),
            ["App.exe", "Data/mail/inbox.db", "config.ini", "readme.txt"]
        );
        assert_eq!(read(new.path(), "App.exe"), "v2");
        assert_eq!(read(new.path(), "readme.txt"), "v2");
        assert_eq!(read(new.path(), "config.ini"), "changed");
        assert_eq!(read(new.path(), "Data/mail/inbox.db"), "letters");
        // The old folder is still complete.
        assert_eq!(read(old.path(), "Data/mail/inbox.db"), "letters");
    }

    #[test]
    fn after_an_app_updated_itself_the_files_of_the_new_release_win() {
        let old = folder(&[("App.exe", "v1"), ("help.txt", "v1"), ("gone.txt", "v1")]);
        write_list(old.path()).unwrap();
        write(old.path(), "App.exe", "v2, from the app itself");
        write(old.path(), "help.txt", "v2");
        write(old.path(), "added.txt", "v2");
        write(old.path(), "Data/inbox.db", "letters");
        let release: &[(&str, &str)] =
            &[("App.exe", "v3"), ("help.txt", "v3"), ("added.txt", "v3")];
        let after_update = folder(release);
        write_list(after_update.path()).unwrap();
        carry_over(old.path(), after_update.path()).unwrap();
        // The same after a removal and a new install.
        let place = tempfile::tempdir().unwrap();
        let kept = place.path().join("kept");
        save(old.path(), &kept, false).unwrap();
        let after_install = folder(release);
        write_list(after_install.path()).unwrap();
        assert!(restore(&kept, after_install.path()).unwrap());
        for new in [after_update.path(), after_install.path()] {
            assert_eq!(
                files(new),
                ["App.exe", "Data/inbox.db", "added.txt", "help.txt"]
            );
            for name in ["App.exe", "help.txt", "added.txt"] {
                assert_eq!(read(new, name), "v3");
            }
            assert_eq!(read(new, "Data/inbox.db"), "letters");
        }
    }

    #[test]
    fn a_version_without_a_list_does_not_put_its_old_files_over_the_next_release() {
        let old = folder(&[
            ("App.exe", "v1"),
            ("strings.json", "v1"),
            ("settings.json", "mine"),
        ]);
        let place = tempfile::tempdir().unwrap();
        let kept = place.path().join("kept");
        save(old.path(), &kept, false).unwrap();
        let new = folder(&[("App.exe", "v2"), ("strings.json", "v2")]);
        write_list(new.path()).unwrap();
        assert!(restore(&kept, new.path()).unwrap());
        assert_eq!(read(new.path(), "App.exe"), "v2");
        assert_eq!(read(new.path(), "strings.json"), "v2");
        assert_eq!(read(new.path(), "settings.json"), "mine");
    }

    #[test]
    fn saving_never_replaces_or_skips_a_different_file() {
        let app = folder(&[("App.exe", "v1")]);
        write_list(app.path()).unwrap();
        write(app.path(), "notes.txt", "new");
        write(app.path(), "other.txt", "other");
        let place = folder(&[("kept/notes.txt", "earlier")]);
        let kept = place.path().join("kept");
        let error = save(app.path(), &kept, false).unwrap_err();
        assert!(error.contains("saved earlier"), "{error}");
        assert_eq!(files(&kept), ["notes.txt"]);
        assert_eq!(read(&kept, "notes.txt"), "earlier");
        // An older version of the app only adds what is missing.
        save(app.path(), &kept, true).unwrap();
        assert_eq!(files(&kept), ["notes.txt", "other.txt"]);
        assert_eq!(read(&kept, "notes.txt"), "earlier");
    }

    #[test]
    fn a_copy_that_was_cut_short_is_not_taken_for_the_file() {
        let app = folder(&[("App.exe", "v1")]);
        write_list(app.path()).unwrap();
        write(app.path(), "Data/inbox.db", "letters");
        let place = folder(&[("kept/Data/.oxideshelf-part", "let")]);
        let kept = place.path().join("kept");
        assert!(files(&kept).is_empty());
        save(app.path(), &kept, false).unwrap();
        save(app.path(), &kept, false).unwrap();
        assert_eq!(files(&kept), ["Data/inbox.db"]);
        assert_eq!(read(&kept, "Data/inbox.db"), "letters");
        assert!(!kept.join("Data").join(PART).exists());
    }

    #[test]
    fn restoring_does_not_replace_a_newer_file_of_the_person() {
        let old = folder(&[("App.exe", "v1"), ("a.ini", "default")]);
        write_list(old.path()).unwrap();
        write(old.path(), "a.ini", "old choice");
        let place = tempfile::tempdir().unwrap();
        let kept = place.path().join("kept");
        save(old.path(), &kept, false).unwrap();
        let new = folder(&[("App.exe", "v2"), ("a.ini", "default")]);
        write_list(new.path()).unwrap();
        write(new.path(), "a.ini", "new choice");
        assert!(!restore(&kept, new.path()).unwrap());
        assert_eq!(read(new.path(), "a.ini"), "new choice");
        assert_eq!(read(&kept, "a.ini"), "old choice");
    }

    #[test]
    fn without_a_list_only_files_that_the_new_version_does_not_have_are_carried_over() {
        let old = folder(&[
            ("App.exe", "v1"),
            ("old.dll", "v1"),
            ("readme.txt", "v1"),
            ("settings.json", "mine"),
        ]);
        let new = folder(&[("App.exe", "v2"), ("readme.txt", "v2")]);
        carry_over(old.path(), new.path()).unwrap();
        assert_eq!(
            files(new.path()),
            ["App.exe", "readme.txt", "settings.json"]
        );
        assert_eq!(read(new.path(), "readme.txt"), "v2");
    }

    #[test]
    fn saved_files_come_back_and_win_over_the_files_of_the_release() {
        let app = folder(&[("App.exe", "v1"), ("config.ini", "default")]);
        write_list(app.path()).unwrap();
        let place = tempfile::tempdir().unwrap();
        let kept = place.path().join("kept");
        save(app.path(), &kept, false).unwrap();
        assert!(!kept.exists(), "nothing to keep");

        write(app.path(), "config.ini", "changed");
        write(app.path(), "plugin.dll", "added by the person");
        save(app.path(), &kept, false).unwrap();
        assert_eq!(files(&kept), ["config.ini", "plugin.dll"]);
        let new = folder(&[("App.exe", "v2"), ("config.ini", "new default")]);
        write_list(new.path()).unwrap();
        assert!(restore(&kept, new.path()).unwrap());
        assert_eq!(read(new.path(), "config.ini"), "changed");
        assert_eq!(files(new.path()), ["App.exe", "config.ini", "plugin.dll"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stops_an_update_and_is_not_followed() {
        let app = folder(&[("App.exe", "v1")]);
        write_list(app.path()).unwrap();
        std::os::unix::fs::symlink("/etc", app.path().join("Data")).unwrap();
        let new = folder(&[("App.exe", "v2")]);
        let error = carry_over(app.path(), new.path()).unwrap_err();
        assert!(error.contains("link"), "{error}");
        let place = tempfile::tempdir().unwrap();
        save(app.path(), &place.path().join("kept"), false).unwrap();
        assert!(!place.path().join("kept").exists());
    }
}
