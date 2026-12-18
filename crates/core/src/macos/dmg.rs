//! Opens a `.dmg` file with `hdiutil` and always lets it go again.
//!
//! The image is attached read-only, hidden from Finder (`-nobrowse`), without opening a window
//! (`-noautoopen`) and without checking it again (`-noverify`: the SHA-256 was checked when it
//! was downloaded). The program gets no input, so a licence prompt ends at once instead of
//! waiting, and it runs for a limited time. [`Mounted`] detaches the image when it is dropped,
//! also after an error.
use super::process::{run, RunError};
use std::{
    ffi::{OsStr, OsString},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

const HDIUTIL: &str = "/usr/bin/hdiutil";
const ATTACH_LIMIT: Duration = Duration::from_secs(120);
const DETACH_LIMIT: Duration = Duration::from_secs(60);
const NOT_OPENED: &str = "The disk image could not be opened";

pub(crate) fn attach_args(image: &Path, mount_dir: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "attach",
        "-readonly",
        "-nobrowse",
        "-noverify",
        "-noautoopen",
        "-plist",
        "-mountrandom",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    args.push(mount_dir.into());
    args.push(image.into());
    args
}

pub(crate) fn detach_args(target: &OsStr, force: bool) -> Vec<OsString> {
    let mut args = vec![OsString::from("detach"), target.to_owned()];
    if force {
        args.push("-force".into());
    }
    args.push("-quiet".into());
    args
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Volume {
    /// The whole disk, such as `/dev/disk4`.
    pub device: String,
    pub mount_point: Option<PathBuf>,
}

/// What `hdiutil attach -plist` printed: the disks and where they are mounted. Only mount points
/// below `mount_dir` count.
pub(crate) fn parse_attach(plist: &str, mount_dir: &Path) -> Vec<Volume> {
    let mut volumes = Vec::new();
    let mut from = 0;
    while let Some(found) = plist[from..].find("<key>dev-entry</key>") {
        let key = from + found;
        from = key + 1;
        let start = plist[..key].rfind("<dict>").unwrap_or(0);
        let end = plist[key..]
            .find("</dict>")
            .map_or(plist.len(), |at| key + at);
        let chunk = &plist[start..end];
        let Some(device) = string_after(chunk, "dev-entry").and_then(|d| whole_disk(&d)) else {
            continue;
        };
        let mount_point = string_after(chunk, "mount-point")
            .map(PathBuf::from)
            .filter(|point| point.is_absolute() && point.starts_with(mount_dir));
        volumes.push(Volume {
            device,
            mount_point,
        });
    }
    volumes
}

fn string_after(chunk: &str, key: &str) -> Option<String> {
    let marker = format!("<key>{key}</key>");
    let rest = chunk[chunk.find(&marker)? + marker.len()..].trim_start();
    let rest = rest.strip_prefix("<string>")?;
    let value = &rest[..rest.find("</string>")?];
    Some(
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// `/dev/disk4s2` becomes `/dev/disk4`. Anything that is not a disk is refused.
pub(crate) fn whole_disk(entry: &str) -> Option<String> {
    let number = entry.strip_prefix("/dev/disk")?;
    let digits = number.bytes().take_while(u8::is_ascii_digit).count();
    let (disk, slices) = number.split_at(digits);
    let slices_ok = slices
        .split('s')
        .skip(1)
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    (digits > 0 && (slices.is_empty() || (slices.starts_with('s') && slices_ok)))
        .then(|| format!("/dev/disk{disk}"))
}

/// An attached image. The disks are detached when this is dropped.
pub(crate) struct Mounted {
    dir: PathBuf,
    devices: Vec<String>,
    points: Vec<PathBuf>,
}

impl Mounted {
    /// Attaches `image`. `dir` is a new folder; the volumes are mounted in folders below it.
    /// The disk service of macOS is sometimes busy for a moment, so a failure is tried again.
    pub fn attach(image: &Path, dir: &Path) -> Result<Self, String> {
        for _ in 0..2 {
            match Self::attach_once(image, dir) {
                Err(error) if error == NOT_OPENED => thread::sleep(Duration::from_secs(1)),
                result => return result,
            }
        }
        Self::attach_once(image, dir)
    }

    fn attach_once(image: &Path, dir: &Path) -> Result<Self, String> {
        fs::create_dir(dir)
            .map_err(|_| "The launcher could not make a folder for the disk image")?;
        // The system shows mounts with the real path (`/private/var` for `/var`).
        let dir = fs::canonicalize(dir)
            .map_err(|_| "The launcher could not use the disk image folder")?;
        let mut mounted = Self {
            dir: dir.clone(),
            devices: Vec::new(),
            points: Vec::new(),
        };
        let output = run(
            Command::new(HDIUTIL).args(attach_args(image, &dir)),
            ATTACH_LIMIT,
        );
        let output = match output {
            Ok(output) => output,
            Err(RunError::Timeout) => {
                return Err("The disk image did not open in time; use the release page".into())
            }
            Err(RunError::Start) => {
                return Err("The launcher could not start hdiutil to open the disk image".into())
            }
        };
        let text = String::from_utf8_lossy(&output.stdout);
        for volume in parse_attach(&text, &dir) {
            if !mounted.devices.contains(&volume.device) {
                mounted.devices.push(volume.device);
            }
            mounted.points.extend(volume.mount_point);
        }
        if output.status.success() && !mounted.points.is_empty() {
            return Ok(mounted);
        }
        let said = format!("{}{}", text, String::from_utf8_lossy(&output.stderr)).to_lowercase();
        Err(if said.contains("licen") || said.contains("agree") {
            "This disk image asks you to accept a licence, which the launcher cannot do for you; use the release page"
        } else if output.status.success() {
            "The disk image has no volume that could be opened"
        } else if said.contains("not recognized") {
            // Trying again does not help here.
            "The file is not a disk image that macOS can open"
        } else {
            NOT_OPENED
        }
        .into())
    }

    pub fn mount_points(&self) -> &[PathBuf] {
        &self.points
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        // By folder where there is one: macOS gives the number of a detached disk to the next
        // image, so a second try by number could detach an image of another install.
        let mut folders = self.points.clone();
        if folders.is_empty() && self.devices.is_empty() {
            // Something may be mounted although the output was not understood.
            folders = fs::read_dir(&self.dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .collect();
        }
        for folder in &folders {
            detach(folder.as_os_str(), &|| is_mounted(folder, &self.dir));
        }
        if folders.is_empty() {
            for device in &self.devices {
                detach(OsStr::new(device), &|| true);
            }
        }
        for point in &self.points {
            let _ = fs::remove_dir(point);
        }
        // Never `remove_dir_all`: a volume that did not detach must not be touched.
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let _ = fs::remove_dir(entry.path());
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

/// Whether a volume is mounted at `folder`, which is inside `parent`: it is then on another disk.
fn is_mounted(folder: &Path, parent: &Path) -> bool {
    match (fs::metadata(folder), fs::metadata(parent)) {
        (Ok(folder), Ok(parent)) => folder.dev() != parent.dev(),
        _ => false,
    }
}

/// Detaches the image of `target`. `attached` is asked before every try.
fn detach(target: &OsStr, attached: &dyn Fn() -> bool) {
    for attempt in 0..3 {
        if !attached() {
            return;
        }
        let done = run(
            Command::new(HDIUTIL).args(detach_args(target, false)),
            DETACH_LIMIT,
        )
        .is_ok_and(|output| output.status.success());
        if done {
            return;
        }
        if attempt < 2 {
            // Spotlight or a virus scanner may still hold the volume for a moment.
            thread::sleep(Duration::from_millis(700));
        }
    }
    if !attached() {
        return;
    }
    let _ = run(
        Command::new(HDIUTIL).args(detach_args(target, true)),
        DETACH_LIMIT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0">
<dict>
	<key>system-entities</key>
	<array>
		<dict>
			<key>content-hint</key>
			<string>GUID_partition_scheme</string>
			<key>dev-entry</key>
			<string>/dev/disk4</string>
			<key>potentially-mountable</key>
			<false/>
		</dict>
		<dict>
			<key>content-hint</key>
			<string>Apple_HFS</string>
			<key>dev-entry</key>
			<string>/dev/disk4s1</string>
			<key>mount-point</key>
			<string>/private/var/folders/x/T/oxide/dmg.AbC1 &amp; more</string>
			<key>potentially-mountable</key>
			<true/>
		</dict>
		<dict>
			<key>dev-entry</key>
			<string>/dev/disk4s2</string>
			<key>mount-point</key>
			<string>/Volumes/Elsewhere</string>
		</dict>
	</array>
</dict>
</plist>"#;

    #[test]
    fn disks_and_mount_points_are_read_from_the_plist() {
        let volumes = parse_attach(PLIST, Path::new("/private/var/folders/x/T/oxide"));
        assert_eq!(volumes.len(), 3);
        assert!(volumes.iter().all(|v| v.device == "/dev/disk4"));
        assert_eq!(volumes[0].mount_point, None);
        assert_eq!(
            volumes[1].mount_point.as_deref(),
            Some(Path::new("/private/var/folders/x/T/oxide/dmg.AbC1 & more"))
        );
        // A mount point outside the folder that was asked for is not trusted.
        assert_eq!(volumes[2].mount_point, None);
    }

    #[test]
    fn nonsense_gives_no_volumes() {
        for text in [
            "",
            "hdiutil: attach failed",
            "<key>dev-entry</key>",
            "<key>dev-entry</key><string>/dev/sda1</string>",
        ] {
            assert!(parse_attach(text, Path::new("/x")).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn only_real_disks_are_detached() {
        assert_eq!(whole_disk("/dev/disk4s2").as_deref(), Some("/dev/disk4"));
        assert_eq!(whole_disk("/dev/disk12").as_deref(), Some("/dev/disk12"));
        assert_eq!(whole_disk("/dev/disk3s1s1").as_deref(), Some("/dev/disk3"));
        for bad in [
            "",
            "/dev/disk",
            "/dev/diskx",
            "/dev/sda",
            "disk4",
            "/dev/disk4s",
            "/dev/disk4x",
            "/dev/disk4s1/../x",
            "-force",
        ] {
            assert_eq!(whole_disk(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_image_is_attached_read_only_and_hidden_without_a_shell() {
        let args = attach_args(Path::new("/tmp/a b.dmg"), Path::new("/tmp/mnt"));
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args[0], "attach");
        for needed in [
            "-readonly",
            "-nobrowse",
            "-noverify",
            "-noautoopen",
            "-plist",
        ] {
            assert!(args.contains(&needed), "{needed}");
        }
        let at = args.iter().position(|a| *a == "-mountrandom").unwrap();
        assert_eq!(args[at + 1], "/tmp/mnt");
        // The file name is one argument, with its space.
        assert_eq!(args.last(), Some(&"/tmp/a b.dmg"));
        let detach = detach_args(OsStr::new("/dev/disk4"), true);
        assert_eq!(detach, ["detach", "/dev/disk4", "-force", "-quiet"]);
    }
}
