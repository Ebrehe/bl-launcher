//! Xbox-style controllers (XInput): the launcher can be used from the couch.
//!
//! A background thread polls the first connected controller ~60 times a second, only while
//! the launcher is the foreground window (never while the game is in front). The left stick
//! moves the real mouse cursor; everything else goes to the window loop as `Input`s
//! (window.rs turns them into egui events, the app can take some first — see `App::gamepad`).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::Input::XboxController::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, SetCursorPos};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pad {
    A,
    B,
    X,
    Y,
    Start,
    Back,
    Lb,
    Rb,
    Up,
    Down,
    Left,
    Right,
}

impl Pad {
    pub fn is_direction(self) -> bool {
        matches!(self, Pad::Up | Pad::Down | Pad::Left | Pad::Right)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Input {
    /// A button went down (directions repeat while held) or up.
    Button(Pad, bool),
    /// Scroll in points (right stick, triggers); positive y shows what's above.
    Scroll(f32, f32),
    /// The left stick moved the cursor.
    Pointer,
}

static QUEUE: Mutex<Vec<Input>> = Mutex::new(Vec::new());
static HWND: AtomicIsize = AtomicIsize::new(0);

pub fn take() -> Vec<Input> {
    std::mem::take(&mut *QUEUE.lock().unwrap())
}

const BUTTONS: [(u16, Pad); 12] = [
    (XINPUT_GAMEPAD_A, Pad::A),
    (XINPUT_GAMEPAD_B, Pad::B),
    (XINPUT_GAMEPAD_X, Pad::X),
    (XINPUT_GAMEPAD_Y, Pad::Y),
    (XINPUT_GAMEPAD_START, Pad::Start),
    (XINPUT_GAMEPAD_BACK, Pad::Back),
    (XINPUT_GAMEPAD_LEFT_SHOULDER, Pad::Lb),
    (XINPUT_GAMEPAD_RIGHT_SHOULDER, Pad::Rb),
    (XINPUT_GAMEPAD_DPAD_UP, Pad::Up),
    (XINPUT_GAMEPAD_DPAD_DOWN, Pad::Down),
    (XINPUT_GAMEPAD_DPAD_LEFT, Pad::Left),
    (XINPUT_GAMEPAD_DPAD_RIGHT, Pad::Right),
];

/// Stick value → -1..1 with a dead zone, the rest rescaled so movement starts smoothly.
fn axis(v: i16, dead: i16) -> f32 {
    let v = v as f32;
    let d = dead as f32;
    if v.abs() <= d {
        0.0
    } else {
        (v.signum() * (v.abs() - d) / (32767.0 - d)).clamp(-1.0, 1.0)
    }
}

fn state(slot: u32) -> Option<XINPUT_GAMEPAD> {
    let mut s: XINPUT_STATE = unsafe { std::mem::zeroed() };
    (unsafe { XInputGetState(slot, &mut s) } == 0).then_some(s.Gamepad)
}

/// Starts polling; `wake` asks the window loop for a frame.
pub fn start(hwnd: isize, wake: impl Fn() + Send + 'static) {
    HWND.store(hwnd, Ordering::Relaxed);
    std::thread::spawn(move || {
        let mut slot: Option<u32> = None;
        let mut last_search = Instant::now() - Duration::from_secs(10);
        let mut prev: u16 = 0;
        // direction held: (pad, next repeat)
        let mut repeat: Option<(Pad, Instant)> = None;
        let mut frac = (0.0f32, 0.0f32);
        loop {
            // Looking for a controller on empty slots is slow; do it every 2 s.
            if slot.is_none() {
                if last_search.elapsed() < Duration::from_secs(2) {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                last_search = Instant::now();
                slot = (0..4).find(|&i| state(i).is_some());
                if slot.is_none() {
                    continue;
                }
            }
            let Some(g) = state(slot.unwrap()) else {
                slot = None;
                prev = 0;
                continue;
            };
            let ours = unsafe { GetForegroundWindow() } as isize == HWND.load(Ordering::Relaxed);
            if !ours {
                // Buttons pressed elsewhere (in the game) must not fire when coming back.
                prev = g.wButtons;
                repeat = None;
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let mut out = Vec::new();
            let now = Instant::now();
            for (mask, pad) in BUTTONS {
                let (was, is) = (prev & mask != 0, g.wButtons & mask != 0);
                if is && !was {
                    out.push(Input::Button(pad, true));
                    if pad.is_direction() {
                        repeat = Some((pad, now + Duration::from_millis(400)));
                    }
                } else if was && !is {
                    out.push(Input::Button(pad, false));
                    if repeat.map(|r| r.0) == Some(pad) {
                        repeat = None;
                    }
                }
            }
            if let Some((pad, at)) = repeat {
                if now >= at {
                    out.push(Input::Button(pad, true));
                    repeat = Some((pad, now + Duration::from_millis(110)));
                }
            }
            prev = g.wButtons;

            // Left stick: the cursor, faster the further it's pushed.
            let (lx, ly) = (axis(g.sThumbLX, 7849), axis(g.sThumbLY, 7849));
            if lx != 0.0 || ly != 0.0 {
                let mag = (lx * lx + ly * ly).sqrt().min(1.0);
                let speed = 2.0 + 22.0 * mag * mag;
                frac.0 += lx * speed;
                frac.1 -= ly * speed;
                let (dx, dy) = (frac.0.trunc() as i32, frac.1.trunc() as i32);
                frac.0 -= dx as f32;
                frac.1 -= dy as f32;
                if dx != 0 || dy != 0 {
                    let mut p = POINT { x: 0, y: 0 };
                    unsafe {
                        GetCursorPos(&mut p);
                        SetCursorPos(p.x + dx, p.y + dy);
                    }
                    out.push(Input::Pointer);
                }
            } else {
                frac = (0.0, 0.0);
            }

            // Right stick and triggers: scrolling.
            let (rx, ry) = (axis(g.sThumbRX, 8689), axis(g.sThumbRY, 8689));
            let trig = (g.bLeftTrigger as f32 - g.bRightTrigger as f32) / 255.0;
            let sx = -rx * rx.abs() * 24.0;
            let sy = ry * ry.abs() * 24.0 + trig * 40.0;
            if sx.abs() > 0.1 || sy.abs() > 0.1 {
                out.push(Input::Scroll(sx, sy));
            }

            if !out.is_empty() {
                QUEUE.lock().unwrap().extend(out);
                wake();
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

/// The cursor in the window's client area (physical pixels).
pub fn cursor_in_client() -> (i32, i32) {
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut p);
        ScreenToClient(HWND.load(Ordering::Relaxed) as _, &mut p);
    }
    (p.x, p.y)
}

/// Puts the cursor on a point of the window's client area (physical pixels).
pub fn move_cursor_to(x: i32, y: i32) {
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    let mut p = POINT { x, y };
    unsafe {
        ClientToScreen(HWND.load(Ordering::Relaxed) as _, &mut p);
        SetCursorPos(p.x, p.y);
    }
}
