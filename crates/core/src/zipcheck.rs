//! Reads a `.zip` release file that is not trusted.
//!
//! Nothing here depends on the operating system, except that links in an archive can only be
//! unpacked on Unix. The file is checked first, from its central directory: every name, kind,
//! size and the number of entries. Only then is anything written, and only below the folder that
//! the caller gives.
//!
//! What it refuses:
//! - names that are absolute, contain `..`, an empty part, a backslash (which is a separator when
//!   the caller says so), a colon or a control character, or that are too long or too deep;
//! - links that point outside the first folder of the archive, links at the top, and any entry
//!   that would be written through a link;
//! - files that are encrypted, split over several disks, use zip64 or a method other than
//!   "stored" and "deflate", and anything that is not a file, a folder or a link;
//! - more entries than the limit, more unpacked bytes than the limit, an entry that unpacks to
//!   more or fewer bytes than it says, and a wrong CRC-32.
//!
//! Permission bits are not copied as they are: files get `644` or `755`, folders `755`.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// What an archive may hold.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub max_entries: usize,
    /// The sum of the unpacked sizes of all entries.
    pub max_total: u64,
    /// The unpacked size of one entry.
    pub max_file: u64,
    /// Take `\\` in a name for `/`, as Windows does. Some Windows tools write zip files with it.
    /// The name is checked after that, so nothing else changes.
    pub backslash_separates: bool,
}
/// Enough for the largest desktop app, far below what fills a disk.
pub(crate) const LIMITS: Limits = Limits {
    max_entries: 30_000,
    max_total: 2 * 1024 * 1024 * 1024,
    max_file: 1024 * 1024 * 1024,
    backslash_separates: false,
};

const MAX_DEPTH: usize = 64;
const MAX_COMPONENT: usize = 255;
const MAX_LINK: u64 = 1024;
const MAX_DIRECTORY: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File { executable: bool },
    Symlink,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// The path below the root of the archive, one text per folder or file name.
    pub path: Vec<String>,
    pub kind: Kind,
    /// Mac metadata that is checked but never unpacked: `__MACOSX` and `.DS_Store`.
    pub ignored: bool,
    method: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    header_offset: u64,
    raw_name: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Archive {
    /// The file stays open from the check to the unpacking, so that a file that is replaced in
    /// between is not read.
    file: File,
    directory_offset: u64,
    entries: Vec<Entry>,
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

const DAMAGED: &str = "The zip file is damaged";

impl Archive {
    /// Reads and checks the list of entries. Writes nothing.
    pub fn open(file: &Path, limits: Limits) -> Result<Self, String> {
        let mut input =
            File::open(file).map_err(|_| "The downloaded zip file could not be read")?;
        let length = input.metadata().map_err(|_| DAMAGED)?.len();
        if length < 22 {
            return Err(DAMAGED.into());
        }
        let tail_length = length.min(22 + 65_535);
        let mut tail = vec![0u8; tail_length as usize];
        input
            .seek(SeekFrom::Start(length - tail_length))
            .and_then(|_| input.read_exact(&mut tail))
            .map_err(|_| DAMAGED)?;
        let end = (0..=tail.len() - 22)
            .rev()
            .find(|&at| {
                tail[at..at + 4] == [0x50, 0x4b, 0x05, 0x06]
                    && at + 22 + usize::from(le16(&tail, at + 20)) == tail.len()
            })
            .ok_or(DAMAGED)?;
        let end_offset = length - tail_length + end as u64;
        if end >= 20 && tail[end - 20..end - 16] == [0x50, 0x4b, 0x06, 0x07] {
            return Err("Zip files with zip64 extensions are not supported".into());
        }
        let record = &tail[end..];
        let (disk, directory_disk) = (le16(record, 4), le16(record, 6));
        let (on_disk, count) = (le16(record, 8), le16(record, 10));
        let (directory_size, directory_offset) = (le32(record, 12), le32(record, 16));
        if disk != 0 || directory_disk != 0 || on_disk != count {
            return Err("Zip files in several parts are not supported".into());
        }
        if count == u16::MAX || directory_size == u32::MAX || directory_offset == u32::MAX {
            return Err("Zip files with zip64 extensions are not supported".into());
        }
        if usize::from(count) > limits.max_entries {
            return Err("The zip file has more entries than the launcher allows".into());
        }
        let directory_size = u64::from(directory_size);
        let directory_offset = u64::from(directory_offset);
        if directory_size > MAX_DIRECTORY
            || directory_offset
                .checked_add(directory_size)
                .is_none_or(|stop| stop > end_offset)
        {
            return Err(DAMAGED.into());
        }
        let mut directory = vec![0u8; directory_size as usize];
        input
            .seek(SeekFrom::Start(directory_offset))
            .and_then(|_| input.read_exact(&mut directory))
            .map_err(|_| DAMAGED)?;
        let entries = parse_directory(&directory, count, directory_offset, limits)?;
        let packed: u64 = entries.iter().map(|entry| entry.compressed).sum();
        if packed > directory_offset {
            return Err("The zip file has entries that overlap".into());
        }
        Ok(Self {
            file: input,
            directory_offset,
            entries,
        })
    }

    #[cfg(any(windows, test))]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The folders at the top of the archive, without Mac metadata.
    pub fn top_folders(&self) -> BTreeSet<String> {
        self.entries
            .iter()
            .filter(|entry| !entry.ignored)
            .filter(|entry| entry.path.len() > 1 || entry.kind == Kind::Dir)
            .map(|entry| entry.path[0].clone())
            .collect()
    }

    /// Writes the entries below the top folder `only` (or all entries) into `dest`, a folder that
    /// exists and is empty. `stop` is asked often; when it answers `true` the work ends with an
    /// error and leaves what it wrote. The caller removes `dest` after an error.
    pub fn extract(
        &self,
        dest: &Path,
        only: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        match fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_dir() => {}
            _ => return Err("The folder for the unpacked files is missing".into()),
        }
        let input = &self.file;
        let mut links: Vec<&[String]> = Vec::new();
        for entry in &self.entries {
            if entry.ignored || only.is_some_and(|top| entry.path[0] != top) {
                continue;
            }
            if stop() {
                return Err(
                    "The install was canceled; the previous version is still available".into(),
                );
            }
            if links
                .iter()
                .any(|link| entry.path.len() > link.len() && entry.path.starts_with(link))
            {
                return Err("The zip file writes through a link".into());
            }
            let target = dest.join(entry.path.iter().collect::<PathBuf>());
            match entry.kind {
                Kind::Dir => make_dirs(dest, &entry.path)?,
                Kind::File { executable } => {
                    make_dirs(dest, &entry.path[..entry.path.len() - 1])?;
                    let mut out = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&target)
                        .map_err(|_| {
                            "The zip file has a name twice, or the file could not be created"
                        })?;
                    let reader = self.reader(input, entry)?;
                    copy_checked(reader, &mut out, entry, stop)?;
                    out.sync_all().map_err(|_| write_failed())?;
                    set_mode(&target, if executable { 0o755 } else { 0o644 })?;
                }
                Kind::Symlink => {
                    make_dirs(dest, &entry.path[..entry.path.len() - 1])?;
                    let mut text = Vec::new();
                    let reader = self.reader(input, entry)?;
                    copy_checked(reader, &mut text, entry, stop)?;
                    let text = String::from_utf8(text).map_err(|_| DAMAGED)?;
                    if !link_stays_inside(&entry.path, &text) {
                        return Err("The zip file has a link that points outside the app".into());
                    }
                    make_link(&text, &target)?;
                    links.push(&entry.path);
                }
            }
        }
        Ok(())
    }

    /// A reader of the unpacked bytes of one entry, after the local header agrees with the list.
    fn reader<'a>(&self, input: &'a File, entry: &Entry) -> Result<Box<dyn Read + 'a>, String> {
        let mut input = input;
        let mut header = [0u8; 30];
        input
            .seek(SeekFrom::Start(entry.header_offset))
            .and_then(|_| input.read_exact(&mut header))
            .map_err(|_| DAMAGED)?;
        if header[..4] != [0x50, 0x4b, 0x03, 0x04] {
            return Err(DAMAGED.into());
        }
        let name_length = usize::from(le16(&header, 26));
        let extra_length = u64::from(le16(&header, 28));
        let mut name = vec![0u8; name_length];
        input.read_exact(&mut name).map_err(|_| DAMAGED)?;
        if name != entry.raw_name {
            return Err("The zip file has two different names for one entry".into());
        }
        let start = entry.header_offset + 30 + name_length as u64 + extra_length;
        if start
            .checked_add(entry.compressed)
            .is_none_or(|stop| stop > self.directory_offset)
        {
            return Err(DAMAGED.into());
        }
        input.seek(SeekFrom::Start(start)).map_err(|_| DAMAGED)?;
        let packed = BufReader::new(input.take(entry.compressed));
        Ok(match entry.method {
            0 => Box::new(packed),
            _ => Box::new(flate2::read::DeflateDecoder::new(packed)),
        })
    }
}

fn parse_directory(
    directory: &[u8],
    count: u16,
    directory_offset: u64,
    limits: Limits,
) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::with_capacity(usize::from(count));
    let mut total = 0u64;
    let mut at = 0usize;
    for _ in 0..count {
        if directory.len() < at + 46 || directory[at..at + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(DAMAGED.into());
        }
        let head = &directory[at..at + 46];
        let host = head[5];
        let flags = le16(head, 8);
        let method = le16(head, 10);
        let crc = le32(head, 16);
        let (compressed, size) = (le32(head, 20), le32(head, 24));
        let (name_length, extra_length, comment_length) = (
            usize::from(le16(head, 28)),
            usize::from(le16(head, 30)),
            usize::from(le16(head, 32)),
        );
        let start_disk = le16(head, 34);
        let attributes = le32(head, 38);
        let header_offset = le32(head, 42);
        let next = at + 46 + name_length + extra_length + comment_length;
        if directory.len() < next {
            return Err(DAMAGED.into());
        }
        let raw_name = directory[at + 46..at + 46 + name_length].to_vec();
        at = next;
        if flags & 0x2041 != 0 {
            return Err("Zip files with encrypted entries are not supported".into());
        }
        if compressed == u32::MAX || size == u32::MAX || header_offset == u32::MAX {
            return Err("Zip files with zip64 extensions are not supported".into());
        }
        if start_disk != 0 {
            return Err("Zip files in several parts are not supported".into());
        }
        if method != 0 && method != 8 {
            return Err("The zip file uses a compression method that is not supported".into());
        }
        if method == 0 && compressed != size {
            return Err(DAMAGED.into());
        }
        if u64::from(header_offset) >= directory_offset {
            return Err(DAMAGED.into());
        }
        let name = std::str::from_utf8(&raw_name)
            .map_err(|_| "The zip file has a name that is not valid text")?;
        let name = if limits.backslash_separates {
            name.replace('\\', "/")
        } else {
            name.to_owned()
        };
        let path = split_name(&name)?;
        // Unix hosts keep the file type and permissions in the upper half of the attributes.
        let mode = (host == 3).then_some(attributes >> 16);
        let type_bits = mode.map_or(0, |mode| mode & 0o170_000);
        let named_dir = name.ends_with('/') || attributes & 0x10 != 0;
        let kind = match type_bits {
            0o040_000 => Kind::Dir,
            0o120_000 if !named_dir => Kind::Symlink,
            0 | 0o100_000 if named_dir => Kind::Dir,
            0 | 0o100_000 => Kind::File {
                executable: mode.is_some_and(|mode| mode & 0o100 != 0),
            },
            _ => return Err("The zip file has an entry that is not a file, folder or link".into()),
        };
        if name.ends_with('/') && kind != Kind::Dir {
            return Err("The zip file has an entry that is not a file, folder or link".into());
        }
        let size = u64::from(size);
        let too_big = match kind {
            Kind::Dir => size != 0,
            Kind::Symlink => size == 0 || size > MAX_LINK,
            Kind::File { .. } => size > limits.max_file,
        };
        if too_big {
            return Err("The zip file has an entry with a size that is not allowed".into());
        }
        total = total
            .checked_add(size)
            .filter(|total| *total <= limits.max_total)
            .ok_or("The zip file unpacks to more than the launcher allows")?;
        let ignored = path[0] == "__MACOSX" || path[path.len() - 1] == ".DS_Store";
        entries.push(Entry {
            path,
            kind,
            ignored,
            method,
            crc,
            compressed: u64::from(compressed),
            size,
            header_offset: u64::from(header_offset),
            raw_name,
        });
    }
    Ok(entries)
}

/// The parts of an entry name, or an error when the name is not safe to unpack.
pub(crate) fn split_name(name: &str) -> Result<Vec<String>, String> {
    let bad = || Err("The zip file has a name that is not safe to unpack".to_owned());
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains(['\\', '\0']) {
        return bad();
    }
    let mut path = Vec::new();
    for part in trimmed.split('/') {
        match part {
            "" | ".." => return bad(),
            "." => continue,
            _ => {}
        }
        if part.len() > MAX_COMPONENT || part.chars().any(|c| c.is_control() || c == ':') {
            return bad();
        }
        path.push(part.to_owned());
    }
    if path.is_empty() || path.len() > MAX_DEPTH {
        return bad();
    }
    Ok(path)
}

/// Whether a link at `path` (its last part is the link itself) that points to `target` stays
/// inside the first folder of `path`. A link at the top never does.
///
/// `..` is only allowed at the start of the target. After a name, `..` would depend on where
/// that name really leads, and the name may be another link.
pub(crate) fn link_stays_inside(path: &[String], target: &str) -> bool {
    if path.len() < 2 || target.is_empty() || target.starts_with('/') {
        return false;
    }
    if target.contains(['\0', '\\']) {
        return false;
    }
    let mut depth = path.len() - 1;
    let mut named = false;
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if named || depth <= 1 {
                    return false;
                }
                depth -= 1;
            }
            _ => {
                named = true;
                depth += 1;
            }
        }
    }
    true
}

fn write_failed() -> &'static str {
    "The app could not be saved to disk; free space and try again"
}

/// Creates the folders of `path` one by one. A part that exists must be a real folder.
pub(crate) fn make_dirs(base: &Path, path: &[String]) -> Result<(), String> {
    let mut current = base.to_owned();
    for part in path {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_dir() => {}
            Ok(_) => return Err("The zip file uses one name for a folder and for a file".into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|_| write_failed())?;
                set_mode(&current, 0o755)?;
            }
            Err(_) => return Err(write_failed().into()),
        }
    }
    Ok(())
}

fn copy_checked(
    mut reader: impl Read,
    out: &mut impl Write,
    entry: &Entry,
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    let mut hasher = crc32fast::Hasher::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        if stop() {
            return Err("The install was canceled; the previous version is still available".into());
        }
        let count = reader.read(&mut buffer).map_err(|_| DAMAGED)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > entry.size {
            return Err("The zip file has an entry that unpacks to more than it says".into());
        }
        hasher.update(&buffer[..count]);
        out.write_all(&buffer[..count])
            .map_err(|_| write_failed())?;
    }
    if total != entry.size || hasher.finalize() != entry.crc {
        return Err("The zip file has an entry that does not match its checksum".into());
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|_| "The app files could not get their permissions".into())
}
#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}
#[cfg(unix)]
fn make_link(target: &str, path: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, path)
        .map_err(|_| "The zip file has a name twice, or a link could not be created".into())
}
#[cfg(not(unix))]
fn make_link(_target: &str, _path: &Path) -> Result<(), String> {
    Err("Links in a zip file cannot be unpacked on this system".into())
}

/// Builds small zip files for tests, including broken ones.
#[cfg(test)]
pub(crate) mod testzip {
    use std::io::Write;

    pub struct Part<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        /// The Unix file type and permissions, such as `0o100755`.
        pub mode: u32,
        pub deflate: bool,
        pub crc: Option<u32>,
        pub size: Option<u32>,
        pub flags: u16,
    }
    impl<'a> Part<'a> {
        pub fn file(name: &'a str, data: &'a [u8]) -> Self {
            Self::new(name, data, 0o100_644)
        }
        pub fn program(name: &'a str, data: &'a [u8]) -> Self {
            Self::new(name, data, 0o100_755)
        }
        pub fn dir(name: &'a str) -> Self {
            Self::new(name, b"", 0o040_755)
        }
        pub fn link(name: &'a str, target: &'a str) -> Self {
            Self::new(name, target.as_bytes(), 0o120_755)
        }
        fn new(name: &'a str, data: &'a [u8], mode: u32) -> Self {
            Self {
                name,
                data,
                mode,
                deflate: false,
                crc: None,
                size: None,
                flags: 0,
            }
        }
        pub fn deflated(mut self) -> Self {
            self.deflate = true;
            self
        }
    }

    pub fn zip(parts: &[Part]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for part in parts {
            let crc = part.crc.unwrap_or_else(|| crc32fast::hash(part.data));
            let (method, packed) = if part.deflate {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(part.data).unwrap();
                (8u16, encoder.finish().unwrap())
            } else {
                (0u16, part.data.to_vec())
            };
            let size = part.size.unwrap_or(part.data.len() as u32);
            let offset = out.len() as u32;
            let name = part.name.as_bytes();
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0]);
            out.extend_from_slice(&part.flags.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0, 0, 0x21, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name);
            out.extend_from_slice(&packed);
            directory.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 3, 20, 0]);
            directory.extend_from_slice(&part.flags.to_le_bytes());
            directory.extend_from_slice(&method.to_le_bytes());
            directory.extend_from_slice(&[0, 0, 0x21, 0]);
            directory.extend_from_slice(&crc.to_le_bytes());
            directory.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            directory.extend_from_slice(&size.to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            directory.extend_from_slice(&(part.mode << 16).to_le_bytes());
            directory.extend_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(name);
        }
        let directory_offset = out.len() as u32;
        out.extend_from_slice(&directory);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
        out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
        out.extend_from_slice(&directory_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::testzip::{zip, Part};
    use super::*;

    fn open(bytes: &[u8], limits: Limits) -> Result<Archive, String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.zip");
        fs::write(&path, bytes).unwrap();
        Archive::open(&path, limits)
    }
    fn never() -> bool {
        false
    }
    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn names_that_could_leave_the_folder_are_refused() {
        for bad in [
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a/..",
            "a//b",
            "a\\b",
            "C:/x",
            "a/b:c",
            "a/\u{7}b",
            "",
            "/",
            "./",
        ] {
            assert!(split_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(split_name("./A.app/x/").unwrap(), path(&["A.app", "x"]));
        assert!(split_name(&"a/".repeat(MAX_DEPTH + 1)).is_err());
        assert!(split_name(&"a".repeat(MAX_COMPONENT + 1)).is_err());
    }

    #[test]
    fn a_link_must_stay_below_the_first_folder() {
        let link = path(&["A.app", "Contents", "Frameworks", "F", "Current"]);
        for good in [
            "A",
            "./A",
            "../F/A",
            "../../Frameworks",
            "../../../Info.plist",
            "../x/y",
        ] {
            assert!(link_stays_inside(&link, good), "{good}");
        }
        for bad in [
            "",
            "x/../y",
            "a/../../../../..",
            "/tmp",
            "../../../../..",
            "../../../../../etc",
            "..\\x",
            "a\0b",
        ] {
            assert!(!link_stays_inside(&link, bad), "{bad:?}");
        }
        // A link at the top has no folder to stay in.
        assert!(!link_stays_inside(&path(&["Applications"]), "x"));
        assert!(!link_stays_inside(&path(&["A.app", "x"]), ".."));
        assert!(link_stays_inside(&path(&["A.app", "x"]), "y"));
    }

    #[test]
    fn a_plain_archive_is_listed_and_unpacked() {
        let bytes = zip(&[
            Part::dir("A.app/"),
            Part::file("A.app/Contents/Info.plist", b"plist").deflated(),
            Part::program("A.app/Contents/MacOS/a", &b"x".repeat(100_000)).deflated(),
            Part::file("__MACOSX/A.app/._x", b"meta"),
            Part::file("A.app/.DS_Store", b"meta"),
        ]);
        let archive = open(&bytes, LIMITS).unwrap();
        assert_eq!(archive.entries().len(), 5);
        assert_eq!(
            archive.top_folders().into_iter().collect::<Vec<_>>(),
            ["A.app"]
        );
        let dest = tempfile::tempdir().unwrap();
        archive.extract(dest.path(), Some("A.app"), &never).unwrap();
        assert_eq!(
            fs::read(dest.path().join("A.app/Contents/Info.plist")).unwrap(),
            b"plist"
        );
        assert_eq!(
            fs::read(dest.path().join("A.app/Contents/MacOS/a"))
                .unwrap()
                .len(),
            100_000
        );
        assert!(!dest.path().join("__MACOSX").exists());
        assert!(!dest.path().join("A.app/.DS_Store").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |name: &str| {
                fs::metadata(dest.path().join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o7777
            };
            assert_eq!(mode("A.app/Contents/MacOS/a"), 0o755);
            assert_eq!(mode("A.app/Contents/Info.plist"), 0o644);
            assert_eq!(mode("A.app/Contents"), 0o755);
        }
    }

    #[test]
    fn only_the_chosen_top_folder_is_unpacked() {
        let bytes = zip(&[
            Part::file("A.app/a", b"1"),
            Part::file("B.app/b", b"2"),
            Part::file("README", b"3"),
        ]);
        let archive = open(&bytes, LIMITS).unwrap();
        assert_eq!(
            archive.top_folders().into_iter().collect::<Vec<_>>(),
            ["A.app", "B.app"]
        );
        let dest = tempfile::tempdir().unwrap();
        archive.extract(dest.path(), Some("B.app"), &never).unwrap();
        assert!(dest.path().join("B.app/b").is_file());
        assert!(!dest.path().join("A.app").exists());
        assert!(!dest.path().join("README").exists());
    }

    #[test]
    fn broken_archives_are_refused_before_anything_is_written() {
        let refused = |parts: &[Part], what: &str| {
            let error = open(&zip(parts), LIMITS).err();
            assert!(error.is_some(), "{what}");
        };
        refused(&[Part::file("../x", b"")], "dot dot");
        refused(&[Part::file("/x", b"")], "absolute");
        refused(
            &[Part {
                flags: 1,
                ..Part::file("a/x", b"")
            }],
            "encrypted",
        );
        refused(
            &[Part {
                size: Some(u32::MAX),
                ..Part::file("a/x", b"")
            }],
            "zip64",
        );
        let device = Part {
            mode: 0o060_644,
            ..Part::file("a/x", b"")
        };
        refused(&[device], "device");
        let sized_dir = Part {
            size: Some(5),
            ..Part::dir("a/")
        };
        refused(&[sized_dir], "folder with a size");
        refused(&[Part::link("a/l", "")], "empty link");
        assert!(open(b"not a zip file at all, really", LIMITS).is_err());
        assert!(open(b"", LIMITS).is_err());
        let mut cut = zip(&[Part::file("a/x", b"1234")]);
        cut.truncate(cut.len() - 5);
        assert!(open(&cut, LIMITS).is_err());
    }

    #[test]
    fn the_limits_for_entries_and_size_are_enforced() {
        let many = zip(&[
            Part::file("a/1", b""),
            Part::file("a/2", b""),
            Part::file("a/3", b""),
        ]);
        let small = Limits {
            max_entries: 2,
            ..LIMITS
        };
        assert!(open(&many, small).is_err());
        assert!(open(&many, LIMITS).is_ok());
        let big = zip(&[Part::file("a/1", &[0; 600]), Part::file("a/2", &[0; 600])]);
        let total = Limits {
            max_total: 1000,
            ..LIMITS
        };
        assert!(open(&big, total).is_err());
        let one = Limits {
            max_file: 500,
            ..LIMITS
        };
        assert!(open(&big, one).is_err());
    }

    #[test]
    fn an_entry_that_lies_about_its_size_or_checksum_fails_while_unpacking() {
        let dest = |parts: &[Part]| {
            let archive = open(&zip(parts), LIMITS).unwrap();
            let dir = tempfile::tempdir().unwrap();
            archive.extract(dir.path(), None, &never)
        };
        assert!(dest(&[Part::file("a/x", b"fine")]).is_ok());
        let wrong_crc = Part {
            crc: Some(1),
            ..Part::file("a/x", b"data")
        };
        assert!(dest(&[wrong_crc]).unwrap_err().contains("checksum"));
        // Says 2 bytes, holds 4: the stored size and the data disagree.
        let too_small = Part {
            size: Some(2),
            deflate: true,
            ..Part::file("a/x", b"data")
        };
        assert!(dest(&[too_small])
            .unwrap_err()
            .contains("more than it says"));
        // A deflated entry that says 10 bytes and holds 4.
        let too_big = Part {
            size: Some(10),
            deflate: true,
            ..Part::file("a/x", b"data")
        };
        assert!(dest(&[too_big]).is_err());
    }

    #[test]
    fn a_zip_bomb_stops_at_the_size_it_declares() {
        // 8 MB of zeros packs to a few KB. The entry says 1 KB.
        let zeros = vec![0u8; 8 * 1024 * 1024];
        let bomb = Part {
            size: Some(1024),
            deflate: true,
            ..Part::file("a/x", &zeros)
        };
        let archive = open(&zip(&[bomb]), LIMITS).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(archive.extract(dir.path(), None, &never).is_err());
        let written = fs::metadata(dir.path().join("a/x")).unwrap().len();
        assert!(written <= 1024 + 64 * 1024, "{written}");
    }

    #[test]
    fn the_same_name_twice_and_a_file_that_is_also_a_folder_are_refused() {
        let dir = |parts: &[Part]| {
            let archive = open(&zip(parts), LIMITS).unwrap();
            let dir = tempfile::tempdir().unwrap();
            archive.extract(dir.path(), None, &never)
        };
        assert!(dir(&[Part::file("a/x", b"1"), Part::file("a/x", b"2")]).is_err());
        assert!(dir(&[Part::file("a/x", b"1"), Part::file("a/x/y", b"2")]).is_err());
        assert!(dir(&[Part::file("a", b"1"), Part::dir("a/")]).is_err());
        assert!(dir(&[Part::dir("a/"), Part::dir("a/")]).is_ok());
    }

    #[test]
    fn cancel_stops_the_unpacking() {
        let archive = open(&zip(&[Part::file("a/x", b"1")]), LIMITS).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let error = archive.extract(dir.path(), None, &|| true).unwrap_err();
        assert!(error.contains("canceled"));
    }

    #[cfg(unix)]
    #[test]
    fn links_inside_the_folder_are_kept_and_links_outside_are_refused() {
        let good = zip(&[
            Part::dir("A.app/"),
            Part::file("A.app/v/A/x", b"1"),
            Part::link("A.app/v/Current", "A"),
            Part::link("A.app/x", "v/Current/x"),
        ]);
        let dir = tempfile::tempdir().unwrap();
        open(&good, LIMITS)
            .unwrap()
            .extract(dir.path(), None, &never)
            .unwrap();
        assert_eq!(
            fs::read_link(dir.path().join("A.app/v/Current")).unwrap(),
            Path::new("A")
        );
        assert_eq!(fs::read(dir.path().join("A.app/x")).unwrap(), b"1");
        for target in ["/etc", "../..", "../../../etc/passwd", "a/../../.."] {
            let bad = zip(&[Part::dir("A.app/"), Part::link("A.app/l", target)]);
            let dir = tempfile::tempdir().unwrap();
            let result = open(&bad, LIMITS)
                .unwrap()
                .extract(dir.path(), None, &never);
            assert!(result.is_err(), "{target}");
        }
        let top = zip(&[Part::dir("A.app/"), Part::link("Applications", "A.app")]);
        let dir = tempfile::tempdir().unwrap();
        assert!(open(&top, LIMITS)
            .unwrap()
            .extract(dir.path(), None, &never)
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_written_through_a_link() {
        // `A.app/a` points to `.`, so `A.app/a/b/l` would really be `A.app/b/l`, one level up
        // from where its target `../../z` is resolved.
        let bytes = zip(&[
            Part::dir("A.app/"),
            Part::link("A.app/a", "."),
            Part::dir("A.app/a/b/"),
            Part::link("A.app/a/b/l", "../../z"),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let error = open(&bytes, LIMITS)
            .unwrap()
            .extract(dir.path(), None, &never)
            .unwrap_err();
        assert!(error.contains("through a link"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn the_unpack_folder_must_be_a_real_empty_target() {
        let archive = open(&zip(&[Part::file("a/x", b"1")]), LIMITS).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(archive
            .extract(&dir.path().join("missing"), None, &never)
            .is_err());
        std::os::unix::fs::symlink(dir.path(), dir.path().join("link")).unwrap();
        assert!(archive
            .extract(&dir.path().join("link"), None, &never)
            .is_err());
    }
}
