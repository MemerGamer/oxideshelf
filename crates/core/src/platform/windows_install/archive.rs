//! Unpacks a portable `.zip` for Windows. The archive is not trusted. `zipcheck` reads it (names,
//! sizes, the number of entries, CRC-32) the same way on every system; this module adds what
//! only Windows needs: reserved device names, names that end with a dot or a space, names that
//! differ only in case, and no links at all. All of it is checked before the first file is
//! written.
use super::{
    keep::LIST,
    names::{check_path, MARKER},
};
use crate::zipcheck::{Archive, Entry, Kind, Limits, LIMITS};
use std::{collections::HashMap, fs, path::Path};

/// What an archive holds once it is checked.
struct Plan {
    /// The one folder that holds everything. It is left out of the unpacked app.
    wrapper: Option<String>,
    /// The files, as paths below the app, written with `/`.
    files: Vec<String>,
}

/// The path of an entry below the app.
fn app_path<'a>(entry: &'a Entry, wrapper: &Option<String>) -> &'a [String] {
    if wrapper.is_some() {
        &entry.path[1..]
    } else {
        &entry.path
    }
}

fn not_safe(why: &str) -> String {
    format!("The zip file has a name that is not safe to unpack on Windows ({why})")
}

fn plan(archive: &Archive) -> Result<Plan, String> {
    let entries: Vec<&Entry> = archive
        .entries()
        .iter()
        .filter(|entry| !entry.ignored)
        .collect();
    if entries.is_empty() {
        return Err("The zip file has no files in it".into());
    }
    if entries.iter().any(|entry| entry.kind == Kind::Symlink) {
        return Err("The zip file has a link, which the launcher does not accept".into());
    }
    // A zip file often holds one folder with the version in its name. It is left out.
    let top = &entries[0].path[0];
    let wrapper = entries
        .iter()
        .all(|entry| entry.path[0] == *top && (entry.path.len() > 1 || entry.kind == Kind::Dir))
        .then(|| top.clone());

    // The first spelling of every path, in lower case, to find two names that Windows treats as
    // one. The flag says whether the name is a folder.
    let mut seen: HashMap<String, (String, bool)> = HashMap::new();
    let mut files = Vec::new();
    for entry in entries {
        let path = app_path(entry, &wrapper);
        if path.is_empty() {
            continue;
        }
        check_path(path).map_err(|problem| not_safe(problem.reason()))?;
        if [MARKER, LIST]
            .iter()
            .any(|own| path[0].eq_ignore_ascii_case(own))
        {
            return Err(not_safe("it is a name that the launcher keeps for itself"));
        }
        for end in 1..=path.len() {
            let exact = path[..end].join("/");
            let is_folder = end < path.len() || entry.kind == Kind::Dir;
            match seen.get(&exact.to_lowercase()) {
                None => {
                    seen.insert(exact.to_lowercase(), (exact, is_folder));
                }
                Some((first, first_is_folder)) => {
                    if *first != exact {
                        return Err(not_safe("two names differ only in case"));
                    }
                    if !(is_folder && *first_is_folder) {
                        return Err(not_safe("one name is used twice"));
                    }
                }
            }
        }
        if matches!(entry.kind, Kind::File { .. }) {
            files.push(path.join("/"));
        }
    }
    Ok(Plan { wrapper, files })
}

/// Unpacks `zip_path` into `dest`, which must not exist. `holder` is a folder next to it that
/// is used while unpacking and is gone when this returns. Returns the paths of the files, written
/// with `/`. After an error `dest` does not exist. `stop` is asked often and ends the work.
pub(crate) fn unpack(
    zip_path: &Path,
    holder: &Path,
    dest: &Path,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<String>, String> {
    let limits = Limits {
        backslash_separates: true,
        ..LIMITS
    };
    let archive = Archive::open(zip_path, limits)?;
    let plan = plan(&archive)?;
    fs::create_dir(holder).map_err(|_| "Oxideshelf could not create a folder to unpack the app")?;
    let result = archive.extract(holder, None, stop).and_then(|()| {
        let root = plan
            .wrapper
            .as_ref()
            .map_or_else(|| holder.to_owned(), |top| holder.join(top));
        fs::rename(root, dest)
            .map_err(|_| "Oxideshelf could not move the unpacked app into place".to_owned())
    });
    let _ = fs::remove_dir_all(holder);
    if result.is_err() {
        let _ = fs::remove_dir_all(dest);
    }
    result.map(|()| plan.files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zipcheck::testzip::{zip, Part};

    struct Run {
        _dir: tempfile::TempDir,
        result: Result<Vec<String>, String>,
        dest: std::path::PathBuf,
        holder: std::path::PathBuf,
    }
    fn run_parts(parts: &[Part]) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.zip");
        fs::write(&file, zip(parts)).unwrap();
        let holder = dir.path().join(".unpacking");
        let dest = dir.path().join(".new");
        let result = unpack(&file, &holder, &dest, &|| false);
        Run {
            _dir: dir,
            result,
            dest,
            holder,
        }
    }
    fn run(names: &[&str]) -> Run {
        let parts: Vec<Part> = names.iter().map(|name| Part::file(name, b"x")).collect();
        run_parts(&parts)
    }
    fn refused(names: &[&str], why: &str) {
        let run = run(names);
        let error = run.result.expect_err(&names.join(","));
        assert!(error.contains(why), "{names:?}: {error}");
        assert!(!run.dest.exists() && !run.holder.exists(), "{names:?}");
    }

    #[test]
    fn windows_names_that_are_not_safe_stop_the_whole_archive() {
        for name in ["CON", "dir/aux.txt", "Com1.exe", "nul.tar.gz", "dir/LPT9"] {
            refused(&["fine.txt", name], "reserved Windows device name");
        }
        for name in ["trailing.", "dir/space "] {
            refused(&["fine.txt", name], "dot or a space");
        }
        for name in ["what?.txt", "a*b", "a<b", "a|b", "q\"q"] {
            refused(&["fine.txt", name], "character");
        }
        refused(&["fine.txt", ".oxideshelf-release"], "keeps for itself");
        refused(&["fine.txt", ".Oxideshelf-Release"], "keeps for itself");
        refused(&["Sample-1/.oxideshelf-release"], "keeps for itself");
    }

    #[test]
    fn names_that_every_system_refuses_are_refused_too() {
        for name in [
            "file.exe:Zone.Identifier",
            "C:\\Windows\\evil.dll",
            "..\\evil.dll",
            "../evil.dll",
            "/abs.dll",
            "a/../../b",
        ] {
            let run = run(&["fine.txt", name]);
            let error = run.result.expect_err(name);
            assert!(error.contains("not safe"), "{name}: {error}");
            assert!(!run.dest.exists() && !run.holder.exists(), "{name}");
        }
    }

    #[test]
    fn the_name_of_the_launcher_is_allowed_below_the_top() {
        let run = run(&["lib/.oxideshelf-release", "Sample.exe"]);
        assert_eq!(run.result.unwrap().len(), 2);
    }

    #[test]
    fn names_that_differ_only_in_case_are_one_name_to_windows() {
        refused(&["Data.txt", "data.TXT"], "differ only in case");
        refused(&["A/x.txt", "a/y.txt"], "differ only in case");
        refused(&["same.txt", "same.txt"], "used twice");
        refused(&["thing", "Thing/inner.txt"], "differ only in case");
        refused(&["thing", "thing/inner.txt"], "used twice");
    }

    #[test]
    fn a_link_is_refused_before_anything_is_written() {
        let run = run_parts(&[
            Part::file("Sample.exe", b"MZ"),
            Part::link("Sample/link", "Sample.exe"),
        ]);
        let error = run.result.unwrap_err();
        assert!(error.contains("link"), "{error}");
        assert!(!run.dest.exists() && !run.holder.exists());
    }

    #[test]
    fn the_folder_with_the_version_is_left_out() {
        let run = run(&["Sample-1/Sample.exe", "Sample-1/res/a.txt"]);
        let files = run.result.unwrap();
        assert_eq!(files, ["Sample.exe", "res/a.txt"]);
        assert_eq!(fs::read(run.dest.join("res/a.txt")).unwrap(), b"x");
        assert!(!run.holder.exists());
    }

    #[test]
    fn backslashes_from_a_windows_tool_are_folders() {
        let run = run(&["Sample-1\\Sample.exe", "Sample-1\\res\\a.txt"]);
        assert_eq!(run.result.unwrap(), ["Sample.exe", "res/a.txt"]);
        assert_eq!(fs::read(run.dest.join("res/a.txt")).unwrap(), b"x");
        refused(&["res\\a.txt", "res/a.txt"], "used twice");
        refused(&["fine.txt", "res\\con.txt"], "reserved");
    }

    #[test]
    fn a_folder_with_its_own_name_inside_is_kept_apart_from_it() {
        let run = run_parts(&[
            Part::dir("Sample/"),
            Part::file("Sample/Sample", b"inner"),
            Part::file("Sample/Sample.exe", b"MZ"),
        ]);
        let mut files = run.result.unwrap();
        files.sort();
        assert_eq!(files, ["Sample", "Sample.exe"]);
        assert_eq!(fs::read(run.dest.join("Sample")).unwrap(), b"inner");
    }

    #[test]
    fn files_beside_the_folder_keep_the_folder() {
        let run = run(&["Sample/Sample.exe", "readme.txt"]);
        let mut files = run.result.unwrap();
        files.sort();
        assert_eq!(files, ["Sample/Sample.exe", "readme.txt"]);
    }

    #[test]
    fn an_archive_without_files_is_refused() {
        let run = run_parts(&[Part::dir("empty/")]);
        // A folder only: it unpacks, and the check for a program says that there is none.
        assert_eq!(run.result.unwrap(), Vec::<String>::new());
        let none = run_parts(&[]);
        assert!(none.result.unwrap_err().contains("no files"));
    }

    #[test]
    fn a_stop_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.zip");
        fs::write(&file, zip(&[Part::file("Sample.exe", b"MZ")])).unwrap();
        let (holder, dest) = (dir.path().join(".unpacking"), dir.path().join(".new"));
        let error = unpack(&file, &holder, &dest, &|| true).unwrap_err();
        assert!(error.contains("canceled"), "{error}");
        assert!(!holder.exists() && !dest.exists());
    }
}
