//! Whether an installed app is open. A Mac lets a program's files be moved and deleted while it
//! runs, and the app then fails later, for example when it loads a picture or saves a document.
//! So an update or a removal asks first.
//!
//! macOS runs a downloaded app from a read-only copy of its folder under a random name in
//! `AppTranslocation` (App Translocation). The copy is a mount, and the mount names the real folder.
use std::path::Path;
#[cfg(target_os = "macos")]
use std::path::PathBuf;

pub(crate) fn message(name: &str, what: &str) -> String {
    format!("{name} is open. Quit it and try again; {what}")
}

/// Whether a program inside the app folder `bundle` runs, in this account or another one.
#[cfg(target_os = "macos")]
pub(crate) fn is_running(bundle: &Path) -> bool {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    // The system reports the real path (`/private/var` for `/var`).
    let Ok(bundle) = std::fs::canonicalize(bundle) else {
        return false;
    };
    // A few more than there are now, for programs that start in between.
    // SAFETY: without a buffer the call only returns the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0 as libc::pid_t; usize::try_from(count).unwrap_or(0) + 64];
    // SAFETY: the buffer has the size in bytes that is passed.
    let found = unsafe {
        libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int,
        )
    };
    pids.truncate(usize::try_from(found).unwrap_or(0));
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    pids.into_iter().any(|pid| {
        // SAFETY: the buffer has the size that is passed.
        let length =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        usize::try_from(length).is_ok_and(|length| {
            let program = Path::new(OsStr::from_bytes(&buffer[..length]));
            length > 0
                && (program.starts_with(&bundle)
                    || (is_translocated(program)
                        && mounted_from(program).is_some_and(|real| real.starts_with(&bundle))))
        })
    })
}

/// Whether macOS runs this program from its read-only copy of a downloaded app.
#[cfg(target_os = "macos")]
fn is_translocated(program: &Path) -> bool {
    program
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
}

/// What the file system of `path` is mounted from. For a translocated app this is its real folder.
#[cfg(target_os = "macos")]
fn mounted_from(path: &Path) -> Option<PathBuf> {
    use std::{ffi::CStr, ffi::CString, ffi::OsStr, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: the path ends with a zero, and the call fills `info` when it returns 0. A zeroed
    // `statfs` is valid, and the name in it ends with a zero.
    unsafe {
        if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        let info = info.assume_init_ref();
        let name = CStr::from_ptr(info.f_mntfromname.as_ptr());
        Some(PathBuf::from(OsStr::from_bytes(name.to_bytes())))
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn is_running(_bundle: &Path) -> bool {
    false
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_program_in_the_read_only_copy_is_recognised() {
        assert!(is_translocated(Path::new(
            "/private/var/folders/td/x/T/AppTranslocation/6FBC2262/d/A.app/Contents/MacOS/a"
        )));
        assert!(!is_translocated(Path::new(
            "/Users/me/Applications/Oxideshelf/A.app/Contents/MacOS/a"
        )));
        // The system volume is mounted from a disk, not from a folder of an app.
        assert!(mounted_from(Path::new("/bin/sh")).is_some());
        assert!(mounted_from(Path::new("/nonexistent")).is_none());
    }
}
