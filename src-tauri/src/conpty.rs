//! Runs a console program inside a hidden pseudo console (Windows ConPTY) and hands its output
//! to a callback line by line. Needed for the Venice Unleashed server: it writes its log only
//! to a real console (not to redirected stdout), and its log file is flushed in 4 KB blocks.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, COORD, HPCON};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject, EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTUPINFOEXW,
};

/// A process running in its own pseudo console. Dropping it closes the console.
pub struct ConProc {
    pid: u32,
    process: isize,
    hpc: HPCON,
    input: isize,
}

impl ConProc {
    /// Starts `exe args…` in `cwd`. Each output line (VT sequences removed) goes to `on_line`.
    pub fn spawn(exe: &Path, args: &[String], cwd: &Path, mut on_line: impl FnMut(String) + Send + 'static) -> Result<Self, String> {
        let quote = |s: &str| if s.contains([' ', '\t', '"']) { format!("\"{}\"", s.replace('"', "\\\"")) } else { s.to_string() };
        let mut cmdline: Vec<u16> = std::iter::once(quote(&exe.to_string_lossy()))
            .chain(args.iter().map(|a| quote(a)))
            .collect::<Vec<_>>()
            .join(" ")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let cwd_w: Vec<u16> = cwd.as_os_str().encode_wide().chain(Some(0)).collect();

        unsafe {
            let (mut pty_in, mut our_in, mut our_out, mut pty_out): (HANDLE, HANDLE, HANDLE, HANDLE) =
                (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            if CreatePipe(&mut pty_in, &mut our_in, std::ptr::null(), 0) == 0 || CreatePipe(&mut our_out, &mut pty_out, std::ptr::null(), 0) == 0 {
                return Err("Couldn't create the console pipes".into());
            }
            // Wide enough that log lines (and the server GUID) are never wrapped.
            let mut hpc: HPCON = 0;
            let hr = CreatePseudoConsole(COORD { X: 400, Y: 50 }, pty_in, pty_out, 0, &mut hpc);
            CloseHandle(pty_in);
            CloseHandle(pty_out);
            if hr < 0 {
                CloseHandle(our_in);
                CloseHandle(our_out);
                return Err(format!("Couldn't create a pseudo console (0x{hr:08x})"));
            }

            let mut size = 0usize;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut attrs = vec![0u8; size];
            let list = attrs.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = list;
            let ok = InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0
                && UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, hpc as *const _, std::mem::size_of::<HPCON>(), std::ptr::null_mut(), std::ptr::null()) != 0;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let created = ok
                && CreateProcessW(std::ptr::null(), cmdline.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, EXTENDED_STARTUPINFO_PRESENT, std::ptr::null(), cwd_w.as_ptr(), &si.StartupInfo, &mut pi) != 0;
            DeleteProcThreadAttributeList(list);
            if !created {
                let err = std::io::Error::last_os_error();
                ClosePseudoConsole(hpc);
                CloseHandle(our_in);
                CloseHandle(our_out);
                return Err(format!("Couldn't start {}: {err}", exe.display()));
            }
            CloseHandle(pi.hThread);

            // Output reader: ends when the pseudo console is closed.
            let out = our_out as isize;
            std::thread::spawn(move || {
                let mut strip = VtStrip::default();
                let mut buf = [0u8; 4096];
                loop {
                    let mut n = 0u32;
                    if ReadFile(out as HANDLE, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) == 0 || n == 0 {
                        break;
                    }
                    for line in strip.feed(&buf[..n as usize]) {
                        on_line(line);
                    }
                }
                CloseHandle(out as HANDLE);
            });

            Ok(ConProc { pid: pi.dwProcessId, process: pi.hProcess as isize, hpc, input: our_in as isize })
        }
    }

    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.process as HANDLE, 0) == WAIT_TIMEOUT }
    }

    /// Stops the process and its children (VU starts a crash handler).
    pub fn kill(&mut self) {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &self.pid.to_string()])
            .creation_flags(0x0800_0000)
            .status();
        unsafe {
            TerminateProcess(self.process as HANDLE, 1);
        }
    }
}

impl Drop for ConProc {
    fn drop(&mut self) {
        unsafe {
            ClosePseudoConsole(self.hpc);
            CloseHandle(self.input as HANDLE);
            CloseHandle(self.process as HANDLE);
        }
    }
}

/// Turns the pseudo console's VT stream into plain text lines.
#[derive(Default)]
struct VtStrip {
    state: u8, // 0 text, 1 after ESC, 2 CSI, 3 OSC, 4 OSC after ESC
    line: Vec<u8>,
}

impl VtStrip {
    fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        for &b in bytes {
            match (self.state, b) {
                (0, 0x1b) => self.state = 1,
                (0, b'\n') => out.push(self.take()),
                (0, b'\r') => {}
                (0, 0x07) => {}
                (0, _) => self.line.push(b),
                (1, b'[') => self.state = 2,
                (1, b']') => self.state = 3,
                (1, _) => self.state = 0,
                (2, 0x40..=0x7e) => {
                    // Cursor moves to column 1 / next line act as line breaks in ConPTY output.
                    if matches!(b, b'H' | b'E' | b'f') && !self.line.is_empty() {
                        out.push(self.take());
                    }
                    self.state = 0;
                }
                (2, _) => {}
                (3, 0x07) => self.state = 0,
                (3, 0x1b) => self.state = 4,
                (3, _) => {}
                (4, _) => self.state = 0,
                _ => self.state = 0,
            }
        }
        out.retain(|l| !l.trim().is_empty());
        out
    }

    fn take(&mut self) -> String {
        let s = String::from_utf8_lossy(&self.line).trim_end().to_string();
        self.line.clear();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::VtStrip;

    #[test]
    fn strips_vt_sequences() {
        let mut v = VtStrip::default();
        let lines = v.feed(b"\x1b[?25l\x1b]0;vu\x07[info] Server GUID: abc\r\n\x1b[32mgreen\x1b[0m\r\n");
        assert_eq!(lines, vec!["[info] Server GUID: abc".to_string(), "green".to_string()]);
    }
}
