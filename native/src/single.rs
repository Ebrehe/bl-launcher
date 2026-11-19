//! One launcher at a time: a second start (e.g. Play in Steam while it is open) brings the
//! running window to the front and exits.

use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow, SetForegroundWindow, ShowWindow, SW_RESTORE};

fn hwnd_file() -> std::path::PathBuf {
    crate::session::data_dir().join("window.txt")
}

/// True when this is the only launcher; otherwise focuses the running one.
pub fn acquire() -> bool {
    let name: Vec<u16> = std::ffi::OsStr::new("Local\\BL-Launcher-Native").encode_wide().chain(Some(0)).collect();
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if h.is_null() || GetLastError() != ERROR_ALREADY_EXISTS {
            return true; // the handle stays open for the life of the process
        }
    }
    if let Some(hwnd) = std::fs::read_to_string(hwnd_file()).ok().and_then(|t| t.trim().parse::<isize>().ok()) {
        unsafe {
            let w = hwnd as windows_sys::Win32::Foundation::HWND;
            if IsWindow(w) != 0 {
                if IsIconic(w) != 0 {
                    ShowWindow(w, SW_RESTORE);
                }
                SetForegroundWindow(w);
            }
        }
    }
    false
}

/// Remembers the main window so a second start can focus it.
pub fn set_window(hwnd: isize) {
    let _ = std::fs::create_dir_all(crate::session::data_dir());
    let _ = std::fs::write(hwnd_file(), hwnd.to_string());
}
