//! Whether an installed app is open. A Mac lets a program's files be moved and deleted while it
//! runs, and the app then fails later, for example when it loads a picture or saves a document.
//! So an update or a removal asks first.
use std::path::Path;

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
            length > 0 && Path::new(OsStr::from_bytes(&buffer[..length])).starts_with(&bundle)
        })
    })
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn is_running(_bundle: &Path) -> bool {
    false
}
