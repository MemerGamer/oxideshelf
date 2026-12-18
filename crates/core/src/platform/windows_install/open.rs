//! Starts an installed app the way the file manager does, with `ShellExecuteExW`. Windows then
//! checks a file from the internet (SmartScreen) first, and the path stays Unicode all the way,
//! so a folder like `C:\Users\Ősz` works.
use super::com_link::{wide, ComScope};
use std::{
    ffi::c_void,
    io,
    path::Path,
    ptr,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

/// Wait for the start to finish on this thread, which has no message loop and ends after it.
const SEE_MASK_NOASYNC: u32 = 0x100;
const SW_SHOWNORMAL: i32 = 1;
/// The person closed a question of Windows, for example the one of SmartScreen.
const ERROR_CANCELLED: i32 = 1223;
/// A start that fails does so at once. After this time Windows is asking the person something.
const WAIT: Duration = Duration::from_secs(3);

/// `SHELLEXECUTEINFOW`, as 64-bit Windows lays it out.
#[repr(C)]
struct ExecuteInfo {
    size: u32,
    mask: u32,
    window: *mut c_void,
    verb: *const u16,
    file: *const u16,
    parameters: *const u16,
    directory: *const u16,
    show: i32,
    instance: *mut c_void,
    id_list: *mut c_void,
    class: *const u16,
    class_key: *mut c_void,
    hot_key: u32,
    icon_or_monitor: *mut c_void,
    process: *mut c_void,
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteExW(info: *mut ExecuteInfo) -> i32;
}

/// Starts `program` in its own folder. No arguments are passed. A question of Windows may stay
/// open for as long as the person likes, so the call runs on its own thread.
pub(crate) fn open_program(program: &Path) -> io::Result<()> {
    let program = program.to_owned();
    let (send, done) = mpsc::channel();
    thread::Builder::new()
        .name("open-app".into())
        .spawn(move || {
            let _ = send.send(execute(&program));
        })?;
    match done.recv_timeout(WAIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => Ok(()),
        Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("the start ended early")),
    }
}

fn execute(program: &Path) -> io::Result<()> {
    let invalid = |_| io::Error::from(io::ErrorKind::InvalidInput);
    let folder = program
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let file = wide(program.as_os_str()).map_err(invalid)?;
    let directory = wide(folder.as_os_str()).map_err(invalid)?;
    let _com = ComScope::enter();
    let mut info = ExecuteInfo {
        size: std::mem::size_of::<ExecuteInfo>() as u32,
        mask: SEE_MASK_NOASYNC,
        window: ptr::null_mut(),
        verb: ptr::null(),
        file: file.as_ptr(),
        parameters: ptr::null(),
        directory: directory.as_ptr(),
        show: SW_SHOWNORMAL,
        instance: ptr::null_mut(),
        id_list: ptr::null_mut(),
        class: ptr::null(),
        class_key: ptr::null_mut(),
        hot_key: 0,
        icon_or_monitor: ptr::null_mut(),
        process: ptr::null_mut(),
    };
    // SAFETY: `info` has the layout and the size that Windows expects, and the strings end with
    // a zero and live through the call.
    if unsafe { ShellExecuteExW(&mut info) } != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_CANCELLED) {
        return Ok(());
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::windows_install::tree::locked_file;
    use std::{fs, process::Command, time::Instant};

    #[test]
    fn a_program_in_a_folder_with_any_name_starts() {
        const NAME: &str = "oxideshelf-open-test.exe";
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("Ősz テスト %41 & co");
        fs::create_dir(&folder).unwrap();
        let program = folder.join(NAME);
        // Without arguments this program waits for input, so the test can see that it runs.
        let shell = std::env::var_os("ComSpec").unwrap();
        fs::copy(shell, &program).unwrap();
        open_program(&program).unwrap();
        let start = Instant::now();
        let mut runs = false;
        while !runs && start.elapsed() < Duration::from_secs(20) {
            runs = locked_file(&folder).is_some();
            thread::sleep(Duration::from_millis(100));
        }
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/IM", NAME])
            .output();
        while locked_file(&folder).is_some() && start.elapsed() < Duration::from_secs(40) {
            thread::sleep(Duration::from_millis(100));
        }
        assert!(runs);
    }
}
