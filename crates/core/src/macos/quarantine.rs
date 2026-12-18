//! The `com.apple.quarantine` mark. Browsers put it on every file they download, and Gatekeeper
//! checks a marked app the first time it is opened. The launcher puts the same mark on the apps
//! it installs. It never removes the mark and never changes a flag in it.
use std::path::Path;

pub(crate) const ATTRIBUTE: &str = "com.apple.quarantine";
/// Set by macOS itself once the person has agreed to open the app.
const USER_APPROVED: u32 = 0x40;

/// The text of the mark, as a browser writes it: flags, the time of the download in seconds
/// (hexadecimal), the name of the program and a random id.
pub(crate) fn value(now: u64, random: [u8; 16]) -> String {
    format!("0081;{now:x};Oxideshelf;{}", uuid(random))
}

fn uuid(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The flags of a mark, if it is one.
pub(crate) fn flags(value: &str) -> Option<u32> {
    let first = value.split(';').next()?;
    if first.is_empty() || first.len() > 4 {
        return None;
    }
    u32::from_str_radix(first, 16).ok()
}

/// Whether Gatekeeper still has to ask about an app with this mark.
pub(crate) fn needs_check(value: &str) -> bool {
    flags(value).is_some_and(|flags| flags & USER_APPROVED == 0)
}

/// Puts the mark on the folder of an app. Not on the files inside it: macOS looks at the app.
#[cfg(target_os = "macos")]
pub(crate) fn mark(path: &Path) -> Result<(), String> {
    use std::{ffi::CString, io::Read, os::unix::ffi::OsStrExt, time::SystemTime};
    const FAILED: &str =
        "The app could not be marked as downloaded, so it was not installed. Check the folder permissions and try again";
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let mut random = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut random))
        .map_err(|_| FAILED)?;
    let text = value(now, random);
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| FAILED)?;
    let name = CString::new(ATTRIBUTE).map_err(|_| FAILED)?;
    // SAFETY: both names are NUL-terminated and live for the call; the value is a byte buffer of
    // the given length. `XATTR_NOFOLLOW` keeps a link from being marked instead of the folder.
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            text.as_ptr().cast(),
            text.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(FAILED.into())
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn mark(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// The mark on a folder, if there is one.
#[cfg(target_os = "macos")]
pub(crate) fn read(path: &Path) -> Option<String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = CString::new(ATTRIBUTE).ok()?;
    let mut buffer = [0u8; 256];
    // SAFETY: the names are NUL-terminated; the buffer has the length that is passed.
    let length = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    let length = usize::try_from(length).ok()?;
    String::from_utf8(buffer.get(..length)?.to_vec()).ok()
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn read(_path: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_looks_like_the_one_of_a_browser() {
        let mark = value(0x5f0f_0b9a, [0xff; 16]);
        let parts: Vec<_> = mark.split(';').collect();
        assert_eq!(parts[0], "0081");
        assert_eq!(parts[1], "5f0f0b9a");
        assert_eq!(parts[2], "Oxideshelf");
        // A version 4 id with the variant bits of RFC 4122.
        assert_eq!(parts[3], "FFFFFFFF-FFFF-4FFF-BFFF-FFFFFFFFFFFF");
        assert_eq!(parts.len(), 4);
    }

    #[test]
    fn the_flags_say_whether_gatekeeper_still_has_to_ask() {
        assert!(needs_check(&value(1, [0; 16])));
        assert!(needs_check("0083;5f0f0b9a;Chrome;ABC"));
        // The person has approved the app: macOS sets the 0x40 flag.
        assert!(!needs_check("00c1;5f0f0b9a;Safari;ABC"));
        assert_eq!(flags("0081;1;x;y"), Some(0x81));
        for not_a_mark in ["", ";x", "zz;x", "123456;x"] {
            assert_eq!(flags(not_a_mark), None, "{not_a_mark:?}");
            assert!(!needs_check(not_a_mark));
        }
    }
}
