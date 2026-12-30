//! Windows' dialog for choosing a folder: the file dialog, which looks and works like Explorer,
//! with `FOS_PICKFOLDERS`. `windows-sys` has no COM interfaces, so the methods used are declared
//! here at their places in the interfaces' tables.

use crate::actions::wide;
use std::ffi::c_void;
use std::io;
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows_sys::Win32::UI::Shell::{
    FOS_DONTADDTORECENT, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PICKFOLDERS, FileOpenDialog, SIGDN_FILESYSPATH,
};
use windows_sys::core::{GUID, HRESULT};

const IID_FILE_OPEN_DIALOG: GUID = GUID::from_u128(0xd57c7288_d4ad_4768_be02_9d969532d960);

/// `IFileOpenDialog`, up to the last method used.
#[repr(C)]
struct DialogMethods {
    unknown: UnknownMethods,
    show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
    /// SetFileTypes, SetFileTypeIndex, GetFileTypeIndex, Advise, Unadvise.
    _types: [usize; 5],
    set_options: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    get_options: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    /// SetDefaultFolder, SetFolder, GetFolder, GetCurrentSelection, SetFileName, GetFileName.
    _folders: [usize; 6],
    set_title: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
    /// SetOkButtonLabel, SetFileNameLabel.
    _labels: [usize; 2],
    get_result: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

/// `IShellItem`, up to the last method used.
#[repr(C)]
struct ItemMethods {
    unknown: UnknownMethods,
    /// BindToHandler, GetParent.
    _others: [usize; 2],
    get_display_name: unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> HRESULT,
}

#[repr(C)]
struct UnknownMethods {
    /// QueryInterface, AddRef.
    _others: [usize; 2],
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

/// A COM object whose method table is a `T`, released on drop.
struct Object<T>(*mut *const T);

impl<T> Object<T> {
    fn methods(&self) -> &T {
        // SAFETY: a COM object starts with the pointer to its method table, and is alive until
        // it is released in `drop`.
        unsafe { &**self.0 }
    }

    fn this(&self) -> *mut c_void {
        self.0.cast()
    }
}

impl<T> Drop for Object<T> {
    fn drop(&mut self) {
        // SAFETY: every interface's table starts with `IUnknown`'s; the reference is ours.
        unsafe { ((**self.0.cast::<*const UnknownMethods>()).release)(self.this()) };
    }
}

fn check(result: HRESULT) -> io::Result<()> {
    if result >= 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(result)) }
}

fn dialog(title: &str) -> io::Result<Object<DialogMethods>> {
    let mut object = std::ptr::null_mut();
    // SAFETY: valid ids and a writable pointer, which a success sets to an object with the
    // interface asked for, owned by us.
    let dialog = unsafe {
        check(CoCreateInstance(&FileOpenDialog, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_FILE_OPEN_DIALOG, &mut object))?;
        Object::<DialogMethods>(object.cast())
    };
    let title = wide(title);
    let mut options = 0;
    // SAFETY: the object is alive, `options` is writable, and the title is NUL-terminated and
    // copied by the call.
    unsafe {
        check((dialog.methods().get_options)(dialog.this(), &mut options))?;
        options |= FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT;
        check((dialog.methods().set_options)(dialog.this(), options))?;
        check((dialog.methods().set_title)(dialog.this(), title.as_ptr()))?;
    }
    Ok(dialog)
}

/// Asks for a folder and returns its path; none if cancelled. Blocks until the dialog closes, and
/// needs COM on this thread ([`crate::actions::in_background`]). `owner` takes no input meanwhile.
pub fn pick(owner: isize, title: &str) -> io::Result<Option<String>> {
    let dialog = dialog(title)?;
    // SAFETY: the object is alive; an owner that has gone only makes the call fail.
    let shown = unsafe { (dialog.methods().show)(dialog.this(), owner as HWND) };
    if shown as u32 == 0x8007_0000 | ERROR_CANCELLED {
        return Ok(None);
    }
    check(shown)?;
    let mut item = std::ptr::null_mut();
    let mut name = std::ptr::null_mut();
    // SAFETY: the objects are alive while used and the pointers writable. The name is
    // NUL-terminated and ours to free, once it was copied.
    unsafe {
        check((dialog.methods().get_result)(dialog.this(), &mut item))?;
        let item = Object::<ItemMethods>(item.cast());
        check((item.methods().get_display_name)(item.this(), SIGDN_FILESYSPATH, &mut name))?;
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        CoTaskMemFree(name.cast());
        Ok(Some(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The methods are where this file says: the options and title set are accepted and read back.
    #[test]
    fn the_dialog_asks_for_folders() {
        std::thread::spawn(|| {
            let _com = crate::actions::ComApartment::enter();
            let dialog = dialog("Test").unwrap();
            let mut options = 0;
            // SAFETY: the object is alive and `options` is writable.
            check(unsafe { (dialog.methods().get_options)(dialog.this(), &mut options) }).unwrap();
            assert_ne!(options & FOS_PICKFOLDERS, 0);
            // Nothing was chosen yet.
            let mut item = std::ptr::null_mut();
            // SAFETY: as above.
            assert!(unsafe { (dialog.methods().get_result)(dialog.this(), &mut item) } < 0);
        })
        .join()
        .unwrap();
    }
}
