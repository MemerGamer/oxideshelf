//! Unpacks a portable `.zip` for Windows: the checks that are the same on every system are in
//! `safe_zip`; this adds what Windows file names need.
use super::names::{check_part, MARKER};
use crate::safe_zip::{self, Limits, Rules};
use std::path::Path;

const RULES: Rules = Rules {
    limits: Limits::DEFAULT,
    check_part,
    forbidden_top: &[MARKER],
    strip_single_folder: true,
};

/// Unpacks `zip_path` into the empty folder `dest`. `mark` is called for every file after it is
/// written. Returns the paths of the files, written with `/`.
pub(crate) fn unpack(
    zip_path: &Path,
    dest: &Path,
    mark: &mut dyn FnMut(&Path) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    safe_zip::unpack(zip_path, dest, &RULES, mark)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn run(names: &[&str]) -> Result<Vec<String>, String> {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("a.zip");
        let mut writer = ZipWriter::new(fs::File::create(&zip).unwrap());
        for name in names {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let result = unpack(&zip, &dest, &mut |_| Ok(()));
        if result.is_err() {
            assert!(fs::read_dir(&dest).unwrap().next().is_none(), "{names:?}");
        }
        result
    }
    fn refused(name: &str, why: &str) {
        let error = run(&["fine.txt", name]).expect_err(name);
        assert!(error.contains(why), "{name}: {error}");
        assert!(error.contains("not safe"), "{name}: {error}");
    }

    #[test]
    fn windows_names_that_are_not_safe_stop_the_whole_archive() {
        refused("CON", "reserved");
        refused("dir/aux.txt", "reserved");
        refused("Com1.exe", "reserved");
        refused("trailing.", "dot or a space");
        refused("what?.txt", "character");
        refused("a*b", "character");
        refused("file.exe:Zone.Identifier", "data stream");
        refused("C:\\Windows\\evil.dll", "drive");
        refused("..\\evil.dll", "leaves the folder");
        refused(".oxideshelf-release", "reserved");
        refused(".Oxideshelf-Release", "reserved");
    }

    #[test]
    fn the_name_of_the_launcher_is_allowed_below_the_top_folder() {
        let files = run(&["lib/.oxideshelf-release", "Sample.exe"]).unwrap();
        assert_eq!(files.len(), 2);
    }

    #[test]
    fn the_folder_with_the_version_is_left_out() {
        let files = run(&["Sample-1/Sample.exe", "Sample-1/res/a.txt"]).unwrap();
        assert_eq!(files, ["Sample.exe", "res/a.txt"]);
    }
}
