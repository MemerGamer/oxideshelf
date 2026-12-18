//! Unpacks a downloaded `.zip` into a new folder. The archive is not trusted: it is checked as a
//! whole before the first file is written, and every file is counted while it is written.
//!
//! This module does not depend on an operating system. What differs between systems (which
//! names are allowed, which top-level names are the launcher's own) comes in through [`Rules`].
//!
//! What it refuses: a path that is absolute, names a drive or a data stream, or leaves the
//! folder with `..`; a link; a password; two names that differ only in case; a file and a folder
//! with one name; too many entries; and anything larger when unpacked than the limits allow.
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};
use zip::ZipArchive;

/// What an archive may hold. The numbers are far above the apps of the catalog and far below a
/// zip bomb.
pub(crate) struct Limits {
    pub entries: usize,
    pub total_bytes: u64,
    pub file_bytes: u64,
}
impl Limits {
    pub(crate) const DEFAULT: Self = Self {
        entries: 20_000,
        total_bytes: 3 * 1024 * 1024 * 1024,
        file_bytes: 2 * 1024 * 1024 * 1024,
    };
}

/// What a system adds to the checks that are the same everywhere.
pub(crate) struct Rules {
    pub limits: Limits,
    /// Checks one name of a path (a file or a folder). `Ok` when the system accepts it.
    pub check_part: fn(&str) -> Result<(), NameProblem>,
    /// Names that the archive must not hold directly in its top folder, compared without case.
    pub forbidden_top: &'static [&'static str],
    /// Leave out the one folder that holds everything, when the archive has one.
    pub strip_single_folder: bool,
}

const MAX_PATH_CHARS: usize = 240;
const MAX_DEPTH: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameProblem {
    Empty,
    Absolute,
    Drive,
    Stream,
    ParentFolder,
    BadCharacter,
    Reserved,
    TrailingDot,
    TooLong,
}
impl NameProblem {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Empty => "it is empty",
            Self::Absolute => "it starts at the root",
            Self::Drive => "it names a drive",
            Self::Stream => "it names a data stream",
            Self::ParentFolder => "it leaves the folder",
            Self::BadCharacter => "it has a character that the system does not allow",
            Self::Reserved => "it is a reserved name",
            Self::TrailingDot => "it ends with a dot or a space",
            Self::TooLong => "it is too long",
        }
    }
}

fn is_separator(c: char) -> bool {
    c == '/' || c == '\\'
}

/// The parts of a path from an archive, or the reason why the path is not safe to unpack.
///
/// A safe path is relative, stays inside the folder and uses names that `check_part` accepts.
/// Both `/` and `\` separate parts, because archive tools write either. A final separator (a
/// folder entry) is allowed.
pub(crate) fn safe_components(
    name: &str,
    check_part: fn(&str) -> Result<(), NameProblem>,
) -> Result<Vec<&str>, NameProblem> {
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    if name.starts_with(is_separator) {
        return Err(NameProblem::Absolute);
    }
    let mut chars = name.chars();
    if let (Some(first), Some(':')) = (chars.next(), chars.next()) {
        if first.is_ascii_alphabetic() {
            return Err(NameProblem::Drive);
        }
    }
    if name.contains(':') {
        return Err(NameProblem::Stream);
    }
    let trimmed = name.strip_suffix(is_separator).unwrap_or(name);
    let mut parts = Vec::new();
    for part in trimmed.split(is_separator) {
        match part {
            "" => return Err(NameProblem::Empty),
            "." => continue,
            ".." => return Err(NameProblem::ParentFolder),
            _ => {}
        }
        check_part(part)?;
        parts.push(part);
    }
    if parts.is_empty() {
        return Err(NameProblem::Empty);
    }
    let length: usize = parts.iter().map(|part| part.chars().count() + 1).sum();
    if parts.len() > MAX_DEPTH || length > MAX_PATH_CHARS {
        return Err(NameProblem::TooLong);
    }
    Ok(parts)
}

const DAMAGED: &str = "The downloaded archive is damaged and was not unpacked";
const NO_WRITE: &str =
    "Oxideshelf could not write the files of the app; check the free space and try again";

struct Planned {
    index: usize,
    parts: Vec<String>,
    dir: bool,
    size: u64,
}

/// What to call a path from an archive in a message. It is cut and has no control characters.
fn shown(name: &str) -> String {
    let mut text: String = name
        .chars()
        .take(60)
        .map(|c| if c.is_control() { '?' } else { c })
        .collect();
    if name.chars().count() > 60 {
        text.push_str("...");
    }
    text
}

fn unsafe_path(name: &str, problem: NameProblem) -> String {
    format!(
        "The archive has a path that is not safe (\"{}\": {}), so nothing was unpacked",
        shown(name),
        problem.reason()
    )
}

/// Unpacks `zip_path` into the empty folder `dest`. `mark` is called for every file after it is
/// written. Returns the paths of the files, written with `/`, without the folder that holds
/// everything when the rules strip it.
pub(crate) fn unpack(
    zip_path: &Path,
    dest: &Path,
    rules: &Rules,
    mark: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let file = File::open(zip_path).map_err(|_| "The downloaded archive could not be opened")?;
    let mut archive = ZipArchive::new(BufReader::new(file)).map_err(|_| DAMAGED)?;
    let plan = plan(&mut archive, rules)?;
    extract(&mut archive, &plan, dest, &rules.limits, mark)
}

fn plan(archive: &mut ZipArchive<BufReader<File>>, rules: &Rules) -> Result<Vec<Planned>, String> {
    let limits = &rules.limits;
    if archive.len() > limits.entries {
        return Err("The archive has too many files".into());
    }
    let mut plan = Vec::with_capacity(archive.len());
    let mut declared_total = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|_| DAMAGED)?;
        let name = entry.name().map_err(|_| DAMAGED)?.into_owned();
        if entry.encrypted() {
            return Err("The archive is protected with a password".into());
        }
        // A link in an archive can point out of the app's folder. The launcher makes no links.
        let is_link = entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170_000 == 0o120_000)
            || entry.external_attributes() & 0x400 != 0;
        if is_link {
            return Err(format!(
                "The archive has a link (\"{}\"), which the launcher does not unpack",
                shown(&name)
            ));
        }
        let parts = safe_components(&name, rules.check_part)
            .map_err(|problem| unsafe_path(&name, problem))?;
        let dir = entry.is_dir();
        let size = entry.size();
        if !dir {
            if size > limits.file_bytes {
                return Err("A file in the archive is too large".into());
            }
            declared_total = declared_total
                .checked_add(size)
                .filter(|total| *total <= limits.total_bytes)
                .ok_or("The archive is too large when unpacked")?;
        }
        plan.push(Planned {
            index,
            parts: parts.into_iter().map(str::to_owned).collect(),
            dir,
            size,
        });
    }
    if rules.strip_single_folder {
        strip_common_folder(&mut plan);
    }
    check_names(&plan, rules.forbidden_top)?;
    Ok(plan)
}

/// Many archives hold everything in one folder, named after the version. The app is installed
/// without it, so that its path does not change with every update.
fn strip_common_folder(plan: &mut Vec<Planned>) {
    let Some(first) = plan.first().map(|entry| entry.parts[0].clone()) else {
        return;
    };
    let one_folder = plan.iter().all(|entry| {
        entry.parts[0].eq_ignore_ascii_case(&first) && (entry.dir || entry.parts.len() > 1)
    }) && plan.iter().any(|entry| !entry.dir);
    if !one_folder {
        return;
    }
    plan.retain_mut(|entry| {
        entry.parts.remove(0);
        !entry.parts.is_empty()
    });
}

/// File names mostly ignore case, so two names that differ in case are the same name.
fn check_names(plan: &[Planned], forbidden_top: &[&str]) -> Result<(), String> {
    let key = |parts: &[String]| parts.join("/").to_lowercase();
    let mut files = HashSet::new();
    let mut folders = HashSet::new();
    for entry in plan {
        if !entry.dir {
            if entry.parts.len() == 1
                && forbidden_top
                    .iter()
                    .any(|name| entry.parts[0].eq_ignore_ascii_case(name))
            {
                return Err(unsafe_path(&entry.parts[0], NameProblem::Reserved));
            }
            if !files.insert(key(&entry.parts)) {
                return Err("The archive has two files with the same name".into());
            }
        }
        let folder_parts = if entry.dir {
            entry.parts.len()
        } else {
            entry.parts.len() - 1
        };
        for end in 1..=folder_parts {
            folders.insert(key(&entry.parts[..end]));
        }
    }
    if files.intersection(&folders).next().is_some() {
        return Err("The archive has a file and a folder with the same name".into());
    }
    Ok(())
}

fn extract(
    archive: &mut ZipArchive<BufReader<File>>,
    plan: &[Planned],
    dest: &Path,
    limits: &Limits,
    mark: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let mut written = 0u64;
    let mut made: HashSet<PathBuf> = HashSet::new();
    let mut files = Vec::new();
    for entry in plan {
        let mut path = dest.to_owned();
        path.extend(&entry.parts);
        if entry.dir {
            fs::create_dir_all(&path).map_err(|_| NO_WRITE)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            if made.insert(parent.to_owned()) {
                fs::create_dir_all(parent).map_err(|_| NO_WRITE)?;
            }
        }
        let mut source = archive.by_index(entry.index).map_err(|_| DAMAGED)?;
        // `create_new` never writes through a file or a link that is already there.
        let mut target = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| NO_WRITE)?;
        let room = limits
            .file_bytes
            .min(limits.total_bytes.saturating_sub(written));
        let copied = io::copy(&mut (&mut source).take(room + 1), &mut target).map_err(|error| {
            if error.kind() == io::ErrorKind::InvalidData {
                DAMAGED.to_owned()
            } else {
                NO_WRITE.to_owned()
            }
        })?;
        if copied > room {
            return Err("The archive is larger when unpacked than it says".into());
        }
        if copied != entry.size {
            return Err(DAMAGED.into());
        }
        drop(target);
        written += copied;
        mark(&path)?;
        files.push(entry.parts.join("/"));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    /// A system that accepts every name except `?`, `con` and a name that ends with a dot.
    fn check_part(part: &str) -> Result<(), NameProblem> {
        if part.contains('?') {
            Err(NameProblem::BadCharacter)
        } else if part.eq_ignore_ascii_case("con") {
            Err(NameProblem::Reserved)
        } else if part.ends_with('.') {
            Err(NameProblem::TrailingDot)
        } else {
            Ok(())
        }
    }
    fn rules(limits: Limits) -> Rules {
        Rules {
            limits,
            check_part,
            forbidden_top: &[".own-file"],
            strip_single_folder: true,
        }
    }
    fn make_zip(path: &Path, build: impl FnOnce(&mut ZipWriter<File>)) {
        let mut writer = ZipWriter::new(File::create(path).unwrap());
        build(&mut writer);
        writer.finish().unwrap();
    }
    fn stored() -> SimpleFileOptions {
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
    }
    fn deflated() -> SimpleFileOptions {
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
    }
    type Run = (tempfile::TempDir, Result<Vec<String>, String>, Vec<PathBuf>);
    fn run(build: impl FnOnce(&mut ZipWriter<File>), rules: &Rules) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        make_zip(&zip, build);
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let mut marked = Vec::new();
        let result = unpack(&zip, &dest, rules, &mut |path| {
            marked.push(path.to_owned());
            Ok(())
        });
        (dir, result, marked)
    }
    fn tree(dir: &Path) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.push(
                        path.strip_prefix(root)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }
    fn nothing_escaped(dir: &tempfile::TempDir) {
        let mut seen = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        seen.sort();
        assert_eq!(seen, ["a.zip", "out"]);
    }
    fn ok(name: &str) -> Vec<&str> {
        safe_components(name, check_part).unwrap_or_else(|why| panic!("{name}: {why:?}"))
    }
    fn bad(name: &str) -> NameProblem {
        safe_components(name, check_part).expect_err(name)
    }

    #[test]
    fn plain_paths_are_safe() {
        assert_eq!(ok("app.exe"), ["app.exe"]);
        assert_eq!(ok("App 1.2/bin/app.exe"), ["App 1.2", "bin", "app.exe"]);
        assert_eq!(ok("./data/a.txt"), ["data", "a.txt"]);
        assert_eq!(ok("data/"), ["data"]);
        assert_eq!(ok("data\\sub\\"), ["data", "sub"]);
        assert_eq!(ok("Ünïcode/日本語.txt"), ["Ünïcode", "日本語.txt"]);
        assert_eq!(ok("a.b.c"), ["a.b.c"]);
    }

    #[test]
    fn absolute_paths_and_drives_are_refused() {
        assert_eq!(bad("/etc/passwd"), NameProblem::Absolute);
        assert_eq!(bad("\\windows\\system32"), NameProblem::Absolute);
        assert_eq!(bad("\\\\server\\share\\a"), NameProblem::Absolute);
        assert_eq!(bad("C:\\Windows\\a.dll"), NameProblem::Drive);
        assert_eq!(bad("c:a.txt"), NameProblem::Drive);
        assert_eq!(bad("D:/x"), NameProblem::Drive);
    }

    #[test]
    fn parent_folders_are_refused_with_both_separators() {
        assert_eq!(bad("../a"), NameProblem::ParentFolder);
        assert_eq!(bad("a/../../b"), NameProblem::ParentFolder);
        assert_eq!(bad("a\\..\\b"), NameProblem::ParentFolder);
        assert_eq!(bad(".."), NameProblem::ParentFolder);
        assert_eq!(bad("a/b/.."), NameProblem::ParentFolder);
    }

    #[test]
    fn data_streams_are_refused() {
        assert_eq!(bad("a.txt:hidden"), NameProblem::Stream);
        assert_eq!(bad("a.txt::$DATA"), NameProblem::Stream);
        assert_eq!(bad("dir/a.exe:Zone.Identifier"), NameProblem::Stream);
        assert_eq!(bad("ab:c/d"), NameProblem::Stream);
    }

    #[test]
    fn empty_and_long_paths_are_refused() {
        assert_eq!(bad(""), NameProblem::Empty);
        assert_eq!(bad("a//b"), NameProblem::Empty);
        assert_eq!(bad("./"), NameProblem::Empty);
        assert_eq!(bad(&("a/".repeat(60) + "x")), NameProblem::TooLong);
        assert_eq!(bad(&"abcdefghij/".repeat(30)), NameProblem::TooLong);
        assert_eq!(bad("dir/con"), NameProblem::Reserved);
        assert_eq!(bad("what?"), NameProblem::BadCharacter);
    }

    #[test]
    fn a_plain_archive_is_unpacked_and_every_file_is_marked() {
        let (dir, result, marked) = run(
            |zip| {
                zip.start_file("Sample.exe", stored()).unwrap();
                zip.write_all(b"MZ program").unwrap();
                zip.add_directory("data/", stored()).unwrap();
                zip.start_file("data/config.json", deflated()).unwrap();
                zip.write_all(&b"{}".repeat(5000)).unwrap();
                zip.start_file("lib\\core.dll", stored()).unwrap();
                zip.write_all(b"dll").unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        let mut files = result.unwrap();
        files.sort();
        assert_eq!(files, ["Sample.exe", "data/config.json", "lib/core.dll"]);
        let out = dir.path().join("out");
        assert_eq!(tree(&out), files);
        assert_eq!(fs::read(out.join("Sample.exe")).unwrap(), b"MZ program");
        assert_eq!(
            fs::read(out.join("data/config.json")).unwrap().len(),
            10_000
        );
        assert_eq!(marked.len(), 3);
    }

    #[test]
    fn the_one_folder_that_holds_everything_is_left_out() {
        let (dir, result, _) = run(
            |zip| {
                zip.add_directory("Sample-1.2/", stored()).unwrap();
                zip.start_file("Sample-1.2/Sample.exe", stored()).unwrap();
                zip.write_all(b"x").unwrap();
                zip.start_file("sample-1.2/res/a.txt", stored()).unwrap();
                zip.write_all(b"y").unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        assert_eq!(result.unwrap(), ["Sample.exe", "res/a.txt"]);
        assert_eq!(tree(&dir.path().join("out")), ["Sample.exe", "res/a.txt"]);
    }

    #[test]
    fn the_folder_stays_when_the_rules_say_so_or_files_sit_beside_it() {
        let build = |zip: &mut ZipWriter<File>| {
            zip.start_file("a/x.txt", stored()).unwrap();
            zip.start_file("b.txt", stored()).unwrap();
        };
        let (_, result, _) = run(build, &rules(Limits::DEFAULT));
        assert_eq!(result.unwrap(), ["a/x.txt", "b.txt"]);
        let mut keep = rules(Limits::DEFAULT);
        keep.strip_single_folder = false;
        let (_, result, _) = run(
            |zip| {
                zip.start_file("a/x.txt", stored()).unwrap();
            },
            &keep,
        );
        assert_eq!(result.unwrap(), ["a/x.txt"]);
    }

    fn refused(name: &str, why: &str) {
        let (dir, result, marked) = run(
            |zip| {
                zip.start_file("fine.txt", stored()).unwrap();
                zip.write_all(b"fine").unwrap();
                zip.start_file(name, stored()).unwrap();
                zip.write_all(b"evil").unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        let error = result.expect_err(name);
        assert!(error.contains(why), "{name}: {error}");
        assert!(error.contains("not safe"), "{name}: {error}");
        assert!(tree(&dir.path().join("out")).is_empty(), "{name}");
        assert!(marked.is_empty());
        nothing_escaped(&dir);
    }

    #[test]
    fn unsafe_paths_stop_the_whole_archive_before_a_file_is_written() {
        refused("../escape.txt", "leaves the folder");
        refused("dir/../../escape.txt", "leaves the folder");
        refused("..\\escape.txt", "leaves the folder");
        refused("/etc/passwd", "root");
        refused("\\absolute.txt", "root");
        refused("C:\\Windows\\evil.dll", "drive");
        refused("c:evil.dll", "drive");
        refused("file.txt:stream", "data stream");
        refused("file.exe:Zone.Identifier", "data stream");
        refused("dir/con", "reserved");
        refused("trailing.", "dot or a space");
        refused("what?.txt", "character");
        refused(".OWN-file", "reserved");
    }

    #[test]
    fn links_are_refused() {
        let (dir, result, _) = run(
            |zip| {
                zip.start_file("fine.txt", stored()).unwrap();
                zip.add_symlink("link", "../../outside", stored()).unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        let error = result.unwrap_err();
        assert!(error.contains("link"), "{error}");
        assert!(tree(&dir.path().join("out")).is_empty());
        let (_, result, _) = run(
            |zip| {
                zip.add_symlink("inner", "fine.txt", stored()).unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        assert!(result.unwrap_err().contains("link"));
    }

    #[test]
    fn names_that_differ_only_in_case_are_the_same_name() {
        let (_, result, _) = run(
            |zip| {
                zip.start_file("App.exe", stored()).unwrap();
                zip.start_file("app.EXE", stored()).unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        assert!(result.unwrap_err().contains("same name"));
        let (_, result, _) = run(
            |zip| {
                zip.start_file("data", stored()).unwrap();
                zip.start_file("DATA/x.txt", stored()).unwrap();
            },
            &rules(Limits::DEFAULT),
        );
        assert!(result.unwrap_err().contains("same name"));
    }

    #[test]
    fn size_limits_stop_a_large_archive() {
        let small = || {
            rules(Limits {
                entries: 3,
                total_bytes: 100,
                file_bytes: 60,
            })
        };
        let (_, result, _) = run(
            |zip| {
                zip.start_file("a", stored()).unwrap();
                zip.write_all(&[1; 61]).unwrap();
            },
            &small(),
        );
        assert!(result.unwrap_err().contains("too large"));
        let (_, result, _) = run(
            |zip| {
                for name in ["a", "b"] {
                    zip.start_file(name, stored()).unwrap();
                    zip.write_all(&[1; 60]).unwrap();
                }
            },
            &small(),
        );
        assert!(result.unwrap_err().contains("too large"));
        let (_, result, _) = run(
            |zip| {
                for name in ["a", "b", "c", "d"] {
                    zip.start_file(name, stored()).unwrap();
                }
            },
            &small(),
        );
        assert!(result.unwrap_err().contains("too many"));
        let (_, result, _) = run(
            |zip| {
                zip.start_file("a", stored()).unwrap();
                zip.write_all(&[1; 60]).unwrap();
            },
            &small(),
        );
        assert_eq!(result.unwrap(), ["a"]);
    }

    #[test]
    fn an_archive_whose_headers_lie_about_sizes_is_refused() {
        // Packs 40 bytes, then writes a smaller size into both headers.
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        make_zip(&zip, |writer| {
            writer.start_file("a.bin", stored()).unwrap();
            writer.write_all(&[7; 40]).unwrap();
        });
        let mut bytes = fs::read(&zip).unwrap();
        let declared = 40u32.to_le_bytes();
        let smaller = 10u32.to_le_bytes();
        let mut patched = 0;
        let mut at = 0;
        while at + 4 <= bytes.len() {
            if bytes[at..at + 4] == declared {
                bytes[at..at + 4].copy_from_slice(&smaller);
                patched += 1;
            }
            at += 1;
        }
        assert!(patched >= 2);
        fs::write(&zip, &bytes).unwrap();
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let result = unpack(&zip, &dest, &rules(Limits::DEFAULT), &mut |_| Ok(()));
        assert!(result.is_err());
    }

    #[test]
    fn a_damaged_archive_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        fs::write(&zip, b"PK this is not an archive").unwrap();
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let rules = rules(Limits::DEFAULT);
        let error = unpack(&zip, &dest, &rules, &mut |_| Ok(())).unwrap_err();
        assert!(error.contains("damaged"), "{error}");
        let missing = unpack(&dir.path().join("none.zip"), &dest, &rules, &mut |_| Ok(()));
        assert!(missing.is_err());
    }

    #[test]
    fn a_failed_mark_stops_the_unpacking() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        make_zip(&zip, |writer| {
            writer.start_file("a.txt", stored()).unwrap();
        });
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let error = unpack(&zip, &dest, &rules(Limits::DEFAULT), &mut |_| {
            Err("no mark".to_owned())
        })
        .unwrap_err();
        assert_eq!(error, "no mark");
    }

    #[test]
    fn a_file_is_never_written_over_an_existing_one() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        make_zip(&zip, |writer| {
            writer.start_file("a.txt", stored()).unwrap();
            writer.write_all(b"new").unwrap();
        });
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"old").unwrap();
        assert!(unpack(&zip, &dest, &rules(Limits::DEFAULT), &mut |_| Ok(())).is_err());
        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"old");
    }
}
