//! The files that an app made in its own folder: settings, and sometimes all of its data, because
//! a portable app keeps them next to its program. They belong to the person, so an update carries
//! them over and a removal puts them in `kept/`, from where the next install brings them back.
//!
//! When a version is unpacked, [`write_list`] writes down every file of the release. A file that
//! is not on the list, or that has other content than the list says, was made by the app. Programs
//! of the release are never carried over: an old program must not replace a new one.
//!
//! Files are carried over as hard links. That needs no space for a large mailbox, and the folder
//! that they come from stays complete until the update is final, so a failure loses nothing.
use super::{names::MARKER, tree::is_program_file};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

/// The list of the files that came with the release.
pub(crate) const LIST: &str = ".oxideshelf-files";

const UNREADABLE: &str = "The files in the app folder could not be read";
const NOT_CARRIED: &str =
    "The files that the app keeps in its own folder could not be carried over";

/// A file below an app folder, with its path written with `/`.
struct Item {
    name: String,
    path: PathBuf,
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
            if prefix.is_empty() && (leaf == MARKER || leaf == LIST) {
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

/// Writes the list for a version that was just unpacked in `root`. Programs get no size and
/// CRC-32, because they are never compared.
pub(super) fn write_list(root: &Path) -> Result<(), String> {
    let mut text = String::new();
    for item in walk(root)?.files {
        let (size, crc) = if is_program_file(&item.path) {
            (0, 0)
        } else {
            content(&item.path).map_err(|_| UNREADABLE)?
        };
        text.push_str(&format!("{size} {crc:08x} {}\n", item.name));
    }
    fs::write(root.join(LIST), text).map_err(|_| "Oxideshelf could not write in the app folder")?;
    Ok(())
}

/// The list, by name in lower case, as Windows compares names. `None` for a version that was
/// installed before there were lists.
fn read_list(root: &Path) -> Option<HashMap<String, (u64, u32)>> {
    let text = fs::read_to_string(root.join(LIST)).ok()?;
    text.lines()
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            let size = parts.next()?.parse().ok()?;
            let crc = u32::from_str_radix(parts.next()?, 16).ok()?;
            Some((parts.next()?.to_lowercase(), (size, crc)))
        })
        .collect()
}

/// Whether the app made or changed this file.
fn made_by_app(item: &Item, list: Option<&HashMap<String, (u64, u32)>>) -> bool {
    let Some(list) = list else {
        return !is_program_file(&item.path);
    };
    match list.get(&item.name.to_lowercase()) {
        None => true,
        Some(_) if is_program_file(&item.path) => false,
        Some(released) => content(&item.path).map_or(true, |now| now != *released),
    }
}

fn put(item: &Item, target: &Path) -> io::Result<()> {
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::hard_link(&item.path, target).or_else(|_| fs::copy(&item.path, target).map(|_| ()))
}

/// Brings the files that the app made in `from` into `to`, the next version of the app. They
/// replace files of the new release with the same name, except programs.
pub(super) fn carry_over(from: &Path, to: &Path) -> Result<(), String> {
    let list = read_list(from);
    let tree = walk(from)?;
    if tree.has_link {
        return Err("The app folder has a link in it, which Oxideshelf cannot carry over to the new version. Move it away and try again".into());
    }
    for item in &tree.files {
        if !made_by_app(item, list.as_ref()) {
            continue;
        }
        let target = to.join(&item.name);
        if fs::symlink_metadata(&target).is_ok() {
            // Without a list, a file that both versions have is most likely the project's own.
            if list.is_none() || is_program_file(&target) {
                continue;
            }
            fs::remove_file(&target).map_err(|_| NOT_CARRIED)?;
        }
        put(item, &target).map_err(|_| NOT_CARRIED)?;
    }
    Ok(())
}

/// Puts the files that the app made in `from` into the folder `kept`. The folder is only made
/// when there is such a file. What is already in it stays.
pub(super) fn save(from: &Path, kept: &Path) -> Result<(), String> {
    let list = read_list(from);
    for item in walk(from)?.files {
        if !made_by_app(&item, list.as_ref()) {
            continue;
        }
        if fs::symlink_metadata(kept.join(LIST)).is_err() {
            // An empty list: nothing in this folder came with a release.
            fs::create_dir_all(kept)
                .and_then(|()| fs::write(kept.join(LIST), ""))
                .map_err(|_| NOT_CARRIED)?;
        }
        let target = kept.join(&item.name);
        if fs::symlink_metadata(&target).is_err() {
            put(&item, &target).map_err(|_| NOT_CARRIED)?;
        }
    }
    Ok(())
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
        write(old.path(), "App.exe", "patched by the app itself");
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
        save(app.path(), &kept).unwrap();
        assert!(!kept.exists(), "nothing to keep");

        write(app.path(), "config.ini", "changed");
        write(app.path(), "plugin.dll", "added by the person");
        save(app.path(), &kept).unwrap();
        assert_eq!(files(&kept), ["config.ini", "plugin.dll"]);
        let new = folder(&[("App.exe", "v2"), ("config.ini", "new default")]);
        carry_over(&kept, new.path()).unwrap();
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
        save(app.path(), &place.path().join("kept")).unwrap();
        assert!(!place.path().join("kept").exists());
    }
}
