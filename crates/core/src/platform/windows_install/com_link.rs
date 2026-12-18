//! Writes a Windows shortcut (`.lnk`) with the shell's own `IShellLink` interface, so that the
//! file is exactly what Explorer and the Start menu expect. The few calls it needs are declared
//! here by hand; this avoids a dependency for them.
use std::{
    ffi::{c_void, OsStr},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
};

type Hresult = i32;

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `00021401-0000-0000-C000-000000000046`
const CLSID_SHELL_LINK: Guid = Guid {
    data1: 0x0002_1401,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
/// `000214F9-0000-0000-C000-000000000046`
const IID_SHELL_LINK_W: Guid = Guid {
    data1: 0x0002_14F9,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};
/// `0000010B-0000-0000-C000-000000000046`
const IID_PERSIST_FILE: Guid = Guid {
    data1: 0x0000_010B,
    data2: 0,
    data3: 0,
    data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
};

const COINIT_APARTMENTTHREADED: u32 = 2;
const CLSCTX_INPROC_SERVER: u32 = 1;
/// The longest description that a shortcut keeps.
const MAX_DESCRIPTION: usize = 250;

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> Hresult;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        interface: *const Guid,
        out: *mut *mut c_void,
    ) -> Hresult;
}

type Wide = *const u16;

/// The three functions that every COM interface starts with.
#[repr(C)]
struct UnknownVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// `IShellLinkW`. The functions that are not used are only there to keep the order.
#[repr(C)]
struct ShellLinkVtbl {
    base: UnknownVtbl,
    get_path: usize,
    get_id_list: usize,
    set_id_list: usize,
    get_description: usize,
    set_description: unsafe extern "system" fn(*mut c_void, Wide) -> Hresult,
    get_working_directory: usize,
    set_working_directory: unsafe extern "system" fn(*mut c_void, Wide) -> Hresult,
    get_arguments: usize,
    set_arguments: usize,
    get_hotkey: usize,
    set_hotkey: usize,
    get_show_cmd: usize,
    set_show_cmd: usize,
    get_icon_location: usize,
    set_icon_location: usize,
    set_relative_path: usize,
    resolve: usize,
    set_path: unsafe extern "system" fn(*mut c_void, Wide) -> Hresult,
}

/// `IPersistFile`.
#[repr(C)]
struct PersistFileVtbl {
    base: UnknownVtbl,
    get_class_id: usize,
    is_dirty: usize,
    load: usize,
    save: unsafe extern "system" fn(*mut c_void, Wide, i32) -> Hresult,
    save_completed: usize,
    get_current_file: usize,
}

/// A COM object: its first field points to the table of its functions.
#[repr(C)]
struct Object<T> {
    vtbl: *const T,
}

/// An interface pointer that is released when it goes out of scope.
struct Interface<T>(*mut Object<T>);

impl<T> Interface<T> {
    fn vtbl(&self) -> &T {
        // SAFETY: the pointer came from a successful COM call, so it points to a live object
        // whose first field is the table of its functions, and it stays live until `drop`.
        unsafe { &*(*self.0).vtbl }
    }
    fn raw(&self) -> *mut c_void {
        self.0.cast()
    }
}

impl<T> Drop for Interface<T> {
    fn drop(&mut self) {
        // SAFETY: every table starts with the three functions of `IUnknown`.
        unsafe {
            let unknown = &*(*self.0).vtbl.cast::<UnknownVtbl>();
            (unknown.release)(self.0.cast());
        }
    }
}

/// Leaves COM when it goes out of scope, if this thread entered it.
pub(super) struct ComScope(bool);

impl ComScope {
    pub(super) fn enter() -> Self {
        // SAFETY: plain call with a null reserved pointer. Success (also "already entered")
        // must be matched by `CoUninitialize`; a failure (another mode) must not be.
        Self(unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) } >= 0)
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful `CoInitializeEx` of `enter`.
            unsafe { CoUninitialize() }
        }
    }
}

pub(super) fn wide(text: &OsStr) -> Result<Vec<u16>, Hresult> {
    let mut units: Vec<u16> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(-1);
    }
    units.push(0);
    Ok(units)
}

fn check(result: Hresult) -> Result<(), Hresult> {
    if result < 0 {
        Err(result)
    } else {
        Ok(())
    }
}

fn create<T>(class: &Guid, interface: &Guid) -> Result<Interface<T>, Hresult> {
    let mut out: *mut c_void = ptr::null_mut();
    // SAFETY: `out` is a valid place for the answer; the GUIDs live through the call.
    check(unsafe {
        CoCreateInstance(
            class,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            interface,
            &mut out,
        )
    })?;
    if out.is_null() {
        return Err(-1);
    }
    Ok(Interface(out.cast()))
}

/// Saves a shortcut at `link_file` that starts `target` in `working_dir`. `description` is the
/// text that Windows shows as the comment of the shortcut.
pub(super) fn save_shortcut(
    link_file: &Path,
    target: &Path,
    working_dir: &Path,
    description: &str,
) -> Result<(), Hresult> {
    let link_file = wide(link_file.as_os_str())?;
    let target = wide(target.as_os_str())?;
    let working_dir = wide(working_dir.as_os_str())?;
    let description = wide(OsStr::new(
        &description
            .chars()
            .take(MAX_DESCRIPTION)
            .collect::<String>(),
    ))?;

    let _com = ComScope::enter();
    let link = create::<ShellLinkVtbl>(&CLSID_SHELL_LINK, &IID_SHELL_LINK_W)?;
    let vtbl = link.vtbl();
    // SAFETY: the strings end with a zero and live through the calls; the functions belong to
    // the interface that `link` holds.
    unsafe {
        check((vtbl.set_path)(link.raw(), target.as_ptr()))?;
        check((vtbl.set_working_directory)(
            link.raw(),
            working_dir.as_ptr(),
        ))?;
        check((vtbl.set_description)(link.raw(), description.as_ptr()))?;
    }
    let mut out: *mut c_void = ptr::null_mut();
    // SAFETY: asks the same object for its `IPersistFile`; `out` is a valid place.
    check(unsafe { (vtbl.base.query_interface)(link.raw(), &IID_PERSIST_FILE, &mut out) })?;
    if out.is_null() {
        return Err(-1);
    }
    let file = Interface::<PersistFileVtbl>(out.cast());
    // SAFETY: as above; the second argument asks to remember the file as the current one.
    check(unsafe { (file.vtbl().save)(file.raw(), link_file.as_ptr(), 1) })
}
