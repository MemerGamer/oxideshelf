//! Checks and copies a `.app` folder that came from a release file. Everything in it is
//! untrusted: names, links, sizes and the number of files.
use crate::{
    store::valid_bundle_name,
    zipcheck::{link_stays_inside, split_name, LIMITS},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
};

const TOO_MANY: &str = "The app has more files than the launcher allows";
const UNSUPPORTED: &str = "The app has a file that is not a file, folder or link";

/// The `.app` folders directly inside `dir`, by name.
pub(crate) fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| valid_bundle_name(name))
        .collect();
    names.sort();
    names
}

/// The app to install out of the `.app` folders of a release file.
pub(crate) fn pick(candidates: &[String], app_name: &str) -> Result<String, String> {
    let valid: Vec<&String> = candidates
        .iter()
        .filter(|name| valid_bundle_name(name))
        .collect();
    match valid.as_slice() {
        [] => Err("The release file has no app in it".into()),
        [only] => Ok((*only).clone()),
        many => {
            let simple = |text: &str| -> String {
                text.chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect()
            };
            let wanted = simple(app_name);
            let same: Vec<_> = many
                .iter()
                .filter(|name| simple(name.trim_end_matches(".app")) == wanted)
                .collect();
            match same.as_slice() {
                [one] => Ok((**one).clone()),
                _ => Err("The release file holds more than one app, and the launcher cannot tell which one this is".into()),
            }
        }
    }
}

struct Count {
    entries: usize,
    bytes: u64,
}

/// Copies the `.app` folder `src` (for example on a mounted disk image) to `dst`, which must not
/// exist yet. Only files, folders and links that stay inside the app are copied, up to the same
/// limits as for a zip file. Permissions become `644`, `755` and `755` for programs.
pub(crate) fn copy_app(src: &Path, dst: &Path, stop: &dyn Fn() -> bool) -> Result<(), String> {
    let top = dst
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("The app name is not valid text")?
        .to_owned();
    match fs::symlink_metadata(src) {
        Ok(meta) if meta.file_type().is_dir() => {}
        _ => return Err("The app in the disk image is not a real folder".into()),
    }
    fs::create_dir(dst).map_err(|_| write_failed())?;
    set_mode(dst, 0o755)?;
    let mut count = Count {
        entries: 0,
        bytes: 0,
    };
    copy_folder(src, dst, &mut vec![top], &mut count, stop)
}

fn copy_folder(
    src: &Path,
    dst: &Path,
    path: &mut Vec<String>,
    count: &mut Count,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    if path.len() > 64 {
        return Err("The app has folders that are nested too deeply".into());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(src).map_err(|_| "A folder in the disk image could not be read")? {
        let entry = entry.map_err(|_| "A folder in the disk image could not be read")?;
        names.push(entry.file_name());
    }
    names.sort();
    for name in names {
        if stop() {
            return Err("The install was canceled; the previous version is still available".into());
        }
        let name = name
            .into_string()
            .map_err(|_| "The app has a name that is not valid text")?;
        if name == ".DS_Store" {
            continue;
        }
        if split_name(&name).ok().as_deref() != Some(std::slice::from_ref(&name)) {
            return Err("The app has a name that is not safe to copy".into());
        }
        count.entries += 1;
        if count.entries > LIMITS.max_entries {
            return Err(TOO_MANY.into());
        }
        let (from, to) = (src.join(&name), dst.join(&name));
        let meta = fs::symlink_metadata(&from)
            .map_err(|_| "A file in the disk image could not be read")?;
        let kind = meta.file_type();
        if kind.is_dir() {
            fs::create_dir(&to).map_err(|_| write_failed())?;
            set_mode(&to, 0o755)?;
            path.push(name);
            copy_folder(&from, &to, path, count, stop)?;
            path.pop();
        } else if kind.is_file() {
            let room = LIMITS
                .max_total
                .saturating_sub(count.bytes)
                .min(LIMITS.max_file);
            let mut input =
                File::open(&from).map_err(|_| "A file in the disk image could not be read")?;
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|_| write_failed())?;
            let written = io::copy(&mut (&mut input).take(room + 1), &mut output)
                .map_err(|_| write_failed())?;
            if written > room {
                return Err("The app is larger than the launcher allows".into());
            }
            output.sync_all().map_err(|_| write_failed())?;
            count.bytes += written;
            set_mode(
                &to,
                if meta.permissions().mode() & 0o100 != 0 {
                    0o755
                } else {
                    0o644
                },
            )?;
        } else if kind.is_symlink() {
            let target =
                fs::read_link(&from).map_err(|_| "A link in the disk image could not be read")?;
            let target = target
                .to_str()
                .ok_or("The app has a link that is not valid text")?;
            let mut link_path = path.clone();
            link_path.push(name);
            if !link_stays_inside(&link_path, target) {
                return Err("The app has a link that points outside the app".into());
            }
            symlink(target, &to).map_err(|_| write_failed())?;
        } else {
            return Err(UNSUPPORTED.into());
        }
    }
    Ok(())
}

/// Checks a copied or unpacked `.app` folder before it is put in place: it looks like an app
/// and holds nothing but files, folders and links that stay inside it.
pub(crate) fn check(root: &Path) -> Result<(), String> {
    let top = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_bundle_name(name))
        .ok_or("The app name is not valid")?
        .to_owned();
    let broken = |what: &str| {
        Err(format!(
            "The release file does not hold a working Mac app ({what} is missing)"
        ))
    };
    match fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_dir() => {}
        _ => return broken("the app folder"),
    }
    match fs::symlink_metadata(root.join("Contents/Info.plist")) {
        Ok(meta) if meta.file_type().is_file() => {}
        _ => return broken("Contents/Info.plist"),
    }
    let has_program = fs::read_dir(root.join("Contents/MacOS"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            fs::symlink_metadata(entry.path()).is_ok_and(|meta| {
                meta.file_type().is_symlink()
                    || (meta.file_type().is_file() && meta.permissions().mode() & 0o111 != 0)
            })
        });
    if !has_program {
        return broken("a program in Contents/MacOS");
    }
    let mut count = 0usize;
    check_folder(root, &mut vec![top], &mut count)
}

fn check_folder(dir: &Path, path: &mut Vec<String>, count: &mut usize) -> Result<(), String> {
    if path.len() > 64 {
        return Err("The app has folders that are nested too deeply".into());
    }
    for entry in fs::read_dir(dir).map_err(|_| "The unpacked app could not be read")? {
        let entry = entry.map_err(|_| "The unpacked app could not be read")?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "The app has a name that is not valid text")?;
        *count += 1;
        if *count > LIMITS.max_entries {
            return Err(TOO_MANY.into());
        }
        let kind = fs::symlink_metadata(entry.path())
            .map_err(|_| "The unpacked app could not be read")?
            .file_type();
        if kind.is_dir() {
            path.push(name);
            check_folder(&entry.path(), path, count)?;
            path.pop();
        } else if kind.is_symlink() {
            let target =
                fs::read_link(entry.path()).map_err(|_| "The unpacked app could not be read")?;
            let target = target
                .to_str()
                .ok_or("The app has a link that is not valid text")?;
            let mut link_path = path.clone();
            link_path.push(name);
            if !link_stays_inside(&link_path, target) {
                return Err("The app has a link that points outside the app".into());
            }
        } else if !kind.is_file() {
            return Err(UNSUPPORTED.into());
        }
    }
    Ok(())
}

fn write_failed() -> &'static str {
    "The app could not be saved to disk; free space and try again"
}
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|_| "The app files could not get their permissions".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small app with a program, a plist and a framework-style link.
    pub fn dummy_app(parent: &Path, name: &str) -> std::path::PathBuf {
        let app = parent.join(name);
        fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        fs::write(app.join("Contents/Info.plist"), b"<plist/>").unwrap();
        fs::write(app.join("Contents/MacOS/dummy"), b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(
            app.join("Contents/MacOS/dummy"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fs::write(app.join("Contents/Resources/data.txt"), b"data").unwrap();
        symlink("../Info.plist", app.join("Contents/Resources/plist")).unwrap();
        app
    }
    fn never() -> bool {
        false
    }

    #[test]
    fn the_app_to_install_is_picked_by_name_when_there_are_several() {
        let names = |list: &[&str]| list.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(pick(&names(&["A.app"]), "Other").unwrap(), "A.app");
        assert!(pick(&names(&[]), "A").is_err());
        assert!(pick(&names(&["../x.app", ".app", "a b/c.app"]), "A").is_err());
        let two = names(&["Word Craft.app", "Updater.app"]);
        assert_eq!(pick(&two, "WordCraft").unwrap(), "Word Craft.app");
        assert!(pick(&two, "Something else").is_err());
        assert!(pick(&names(&["A.app", "a.app"]), "A").is_err());
    }

    #[test]
    fn only_app_folders_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        dummy_app(dir.path(), "Real.app");
        fs::create_dir(dir.path().join("Plain Folder")).unwrap();
        fs::write(dir.path().join("File.app"), b"x").unwrap();
        symlink("Real.app", dir.path().join("Link.app")).unwrap();
        symlink("/Applications", dir.path().join("Applications")).unwrap();
        assert_eq!(names_in(dir.path()), ["Real.app"]);
        assert!(names_in(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn a_good_app_is_copied_and_passes_the_check() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let app = dummy_app(src.path(), "Dummy.app");
        fs::write(app.join("Contents/.DS_Store"), b"x").unwrap();
        copy_app(&app, &dst.path().join("Dummy.app"), &never).unwrap();
        let copy = dst.path().join("Dummy.app");
        check(&copy).unwrap();
        assert_eq!(
            fs::read(copy.join("Contents/Resources/data.txt")).unwrap(),
            b"data"
        );
        assert_eq!(
            fs::read_link(copy.join("Contents/Resources/plist")).unwrap(),
            Path::new("../Info.plist")
        );
        assert!(!copy.join("Contents/.DS_Store").exists());
        let mode = |p: &str| fs::metadata(copy.join(p)).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode("Contents/MacOS/dummy"), 0o755);
        assert_eq!(mode("Contents/Info.plist"), 0o644);
        assert_eq!(mode("Contents"), 0o755);
    }

    #[test]
    fn a_link_that_leaves_the_app_is_not_copied() {
        for target in ["/etc/passwd", "../../../outside", "../../../../etc"] {
            let src = tempfile::tempdir().unwrap();
            let dst = tempfile::tempdir().unwrap();
            let app = dummy_app(src.path(), "Bad.app");
            symlink(target, app.join("Contents/Resources/evil")).unwrap();
            let error = copy_app(&app, &dst.path().join("Bad.app"), &never).unwrap_err();
            assert!(error.contains("points outside"), "{target}: {error}");
        }
    }

    #[test]
    fn the_check_finds_a_link_that_leaves_the_app_and_a_missing_program() {
        let dir = tempfile::tempdir().unwrap();
        let app = dummy_app(dir.path(), "Bad.app");
        check(&app).unwrap();
        symlink("../../..", app.join("Contents/Resources/up")).unwrap();
        assert!(check(&app).unwrap_err().contains("points outside"));
        fs::remove_file(app.join("Contents/Resources/up")).unwrap();
        fs::set_permissions(
            app.join("Contents/MacOS/dummy"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(check(&app).unwrap_err().contains("Contents/MacOS"));
        fs::remove_file(app.join("Contents/Info.plist")).unwrap();
        assert!(check(&app).unwrap_err().contains("Info.plist"));
        assert!(check(&dir.path().join("missing.app")).is_err());
        assert!(check(&dir.path().join("not-an-app")).is_err());
    }

    #[test]
    fn a_pipe_in_the_app_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let app = dummy_app(dir.path(), "Bad.app");
        let fifo =
            std::ffi::CString::new(app.join("Contents/Resources/pipe").to_str().unwrap()).unwrap();
        // SAFETY: a NUL-terminated path in a folder of this test.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        assert!(check(&app).unwrap_err().contains("not a file"));
        let target = dir.path().join("Copy.app");
        assert!(copy_app(&app, &target, &never)
            .unwrap_err()
            .contains("not a file"));
    }

    #[test]
    fn copying_stops_when_asked() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let app = dummy_app(src.path(), "A.app");
        let error = copy_app(&app, &dst.path().join("A.app"), &|| true).unwrap_err();
        assert!(error.contains("canceled"));
    }

    #[test]
    fn a_name_that_is_not_safe_is_not_copied() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap();
        let app = dummy_app(src.path(), "A.app");
        fs::write(app.join("Contents/bad\nname"), b"x").unwrap();
        assert!(copy_app(&app, &dst.path().join("A.app"), &never).is_err());
    }
}
