//! Wine/Proton: BL Launcher stays a Windows exe on Linux (docs/linux.md). Wine exports a few
//! functions Windows doesn't have: they convert paths between the Windows view and the host's,
//! and start host programs.

use std::ffi::{c_char, c_void, CStr, CString, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapFree};

fn export(module: &str, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    let module: Vec<u16> = module.encode_utf16().chain(Some(0)).collect();
    let name = CString::new(name).ok()?;
    unsafe {
        let h = GetModuleHandleW(module.as_ptr());
        if h.is_null() {
            return None;
        }
        GetProcAddress(h, name.as_ptr() as *const u8)
    }
}

/// True under Wine (Proton included).
pub fn active() -> bool {
    static WINE: OnceLock<bool> = OnceLock::new();
    *WINE.get_or_init(|| export("ntdll.dll", "wine_get_version").is_some())
}

/// The host path of a Windows path (`C:\users\…` → `/…/pfx/drive_c/users/…`).
pub fn unix_path(path: &Path) -> Option<String> {
    type F = unsafe extern "C" fn(*const u16) -> *mut c_char;
    let f: F = unsafe { std::mem::transmute(export("kernel32.dll", "wine_get_unix_file_name")?) };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let p = f(wide.as_ptr());
        if p.is_null() {
            return None;
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        HeapFree(GetProcessHeap(), 0, p as *const c_void);
        Some(s)
    }
}

/// The Windows path of a host path (`/home/…` → `Z:\home\…`); the file need not exist.
pub fn dos_path(unix: &str) -> Option<PathBuf> {
    type F = unsafe extern "C" fn(*const c_char) -> *mut u16;
    let f: F = unsafe { std::mem::transmute(export("kernel32.dll", "wine_get_dos_file_name")?) };
    let c = CString::new(unix).ok()?;
    unsafe {
        let p = f(c.as_ptr());
        if p.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let s = OsString::from_wide(std::slice::from_raw_parts(p, len));
        HeapFree(GetProcessHeap(), 0, p as *const c_void);
        Some(PathBuf::from(s))
    }
}

/// A host file's contents (e.g. under /proc), as text.
pub fn read(unix: &str) -> Option<String> {
    std::fs::read(dos_path(unix)?).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The host user's home folder (Wine passes it as `WINEHOMEDIR=\??\Z:\home\…`, not as HOME).
pub fn home() -> Option<String> {
    let dir = std::env::var("WINEHOMEDIR").ok()?;
    unix_path(Path::new(dir.strip_prefix(r"\??\").unwrap_or(&dir))).filter(|h| h.starts_with('/'))
}

/// Starts a host program; `argv[0]` is looked up in the host's PATH. Doesn't wait for it.
/// Err when it couldn't be started (not found, not executable).
pub fn spawn(argv: &[&str]) -> Result<(), String> {
    type F = unsafe extern "system" fn(*const *const c_char, i32) -> i32;
    let f: F = unsafe { std::mem::transmute(export("ntdll.dll", "__wine_unix_spawnvp").ok_or("Wine can't start host programs here")?) };
    let args: Vec<CString> = argv.iter().map(|a| CString::new(*a)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    let mut ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    match unsafe { f(ptrs.as_ptr(), 0) } {
        0 => Ok(()),
        status => Err(format!("Couldn't start {} (0x{status:08x})", argv.first().copied().unwrap_or_default())),
    }
}
