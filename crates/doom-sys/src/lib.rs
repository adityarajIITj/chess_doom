use anyhow::{bail, Result};
use minifb::{Key, Scale, Window, WindowOptions};
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

pub const DOOM_WIDTH: usize = 320;
pub const DOOM_HEIGHT: usize = 200;

const DOOM_FLAG_HIDE_SOUND_OPTIONS: c_int = 2;
const DOOM_FLAG_HIDE_MUSIC_OPTIONS: c_int = 4;

// Key constants matching PureDOOM's doom_key_t enum.
const DOOM_KEY_TAB: c_int = 9;
const DOOM_KEY_ENTER: c_int = 13;
const DOOM_KEY_ESCAPE: c_int = 27;
const DOOM_KEY_SPACE: c_int = 32;
const DOOM_KEY_BACKSPACE: c_int = 127;
const DOOM_KEY_CTRL: c_int = 0x80 + 0x1d;
const DOOM_KEY_LEFT_ARROW: c_int = 0xac;
const DOOM_KEY_UP_ARROW: c_int = 0xad;
const DOOM_KEY_RIGHT_ARROW: c_int = 0xae;
const DOOM_KEY_DOWN_ARROW: c_int = 0xaf;
const DOOM_KEY_SHIFT: c_int = 0x80 + 0x36;
const DOOM_KEY_ALT: c_int = 0x80 + 0x38;
const DOOM_KEY_F1: c_int = 0x80 + 0x3b;
const DOOM_KEY_F2: c_int = 0x80 + 0x3c;
const DOOM_KEY_F3: c_int = 0x80 + 0x3d;
const DOOM_KEY_F4: c_int = 0x80 + 0x3e;
const DOOM_KEY_F5: c_int = 0x80 + 0x3f;
const DOOM_KEY_F6: c_int = 0x80 + 0x40;
const DOOM_KEY_F7: c_int = 0x80 + 0x41;
const DOOM_KEY_F8: c_int = 0x80 + 0x42;
const DOOM_KEY_F9: c_int = 0x80 + 0x43;
const DOOM_KEY_F10: c_int = 0x80 + 0x44;
const DOOM_KEY_F11: c_int = 0x80 + 0x57;
const DOOM_KEY_F12: c_int = 0x80 + 0x58;

type GetTimeCb = extern "C" fn(*mut c_int, *mut c_int);
type PrintCb = extern "C" fn(*const c_char);
type ExitCb = extern "C" fn(c_int);

extern "C" {
    fn chessdoom_set_wad_buffer(ptr: *const u8, len: usize);
    fn chessdoom_get_wad_open_count() -> c_int;
    fn chessdoom_get_write_reject_count() -> c_int;
    #[cfg(test)]
    fn chessdoom_test_vfs_read_and_write_guard(name: *const c_char) -> c_int;
    fn chessdoom_configure_callbacks(
        gettime_cb: GetTimeCb,
        print_cb: PrintCb,
        exit_cb: ExitCb,
    );
    fn chessdoom_init(flags: c_int) -> c_int;
    fn chessdoom_update() -> c_int;
    fn chessdoom_force_update() -> c_int;
    fn chessdoom_get_framebuffer_rgba() -> *const u8;
    fn chessdoom_key_down(key: c_int);
    fn chessdoom_key_up(key: c_int);
}

static START_TIME: OnceLock<Instant> = OnceLock::new();
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static EXIT_CODE: AtomicI32 = AtomicI32::new(0);

extern "C" fn doom_gettime_cb(sec: *mut c_int, usec: *mut c_int) {
    let elapsed = START_TIME.get_or_init(Instant::now).elapsed();
    unsafe {
        if !sec.is_null() {
            *sec = elapsed.as_secs() as c_int;
        }
        if !usec.is_null() {
            *usec = elapsed.subsec_micros() as c_int;
        }
    }
}

extern "C" fn doom_print_cb(s: *const c_char) {
    if !s.is_null() {
        let msg = unsafe { CStr::from_ptr(s) }.to_string_lossy();
        eprint!("{msg}");
    }
}

extern "C" fn doom_exit_cb(code: c_int) {
    EXIT_CODE.store(code, Ordering::SeqCst);
    EXIT_REQUESTED.store(true, Ordering::SeqCst);
}

/// Validates basic WAD header signature (`IWAD` or `PWAD`) before passing to PureDOOM.
pub fn validate_wad_bytes(wad: &[u8]) -> Result<&'static str> {
    if wad.len() < 12 {
        bail!("decoded payload is too small ({} bytes) to be a valid WAD", wad.len());
    }
    match &wad[0..4] {
        b"IWAD" => Ok("IWAD"),
        b"PWAD" => Ok("PWAD"),
        other => bail!(
            "decoded payload does not have a valid WAD header (found {:?}, expected IWAD or PWAD)",
            other
        ),
    }
}

/// Key bindings forwarded from `minifb` into PureDOOM.
const KEY_MAP: &[(Key, c_int)] = &[
    (Key::Enter, DOOM_KEY_ENTER),
    (Key::Escape, DOOM_KEY_ESCAPE),
    (Key::Space, DOOM_KEY_SPACE),
    (Key::Tab, DOOM_KEY_TAB),
    (Key::Backspace, DOOM_KEY_BACKSPACE),
    (Key::Up, DOOM_KEY_UP_ARROW),
    (Key::Down, DOOM_KEY_DOWN_ARROW),
    (Key::Left, DOOM_KEY_LEFT_ARROW),
    (Key::Right, DOOM_KEY_RIGHT_ARROW),
    (Key::LeftCtrl, DOOM_KEY_CTRL),
    (Key::RightCtrl, DOOM_KEY_CTRL),
    (Key::LeftShift, DOOM_KEY_SHIFT),
    (Key::RightShift, DOOM_KEY_SHIFT),
    (Key::LeftAlt, DOOM_KEY_ALT),
    (Key::RightAlt, DOOM_KEY_ALT),
    (Key::W, b'w' as c_int),
    (Key::A, b'a' as c_int),
    (Key::S, b's' as c_int),
    (Key::D, b'd' as c_int),
    (Key::E, b'e' as c_int),
    (Key::Q, b'q' as c_int),
    (Key::Y, b'y' as c_int),
    (Key::N, b'n' as c_int),
    (Key::Key1, b'1' as c_int),
    (Key::Key2, b'2' as c_int),
    (Key::Key3, b'3' as c_int),
    (Key::Key4, b'4' as c_int),
    (Key::Key5, b'5' as c_int),
    (Key::Key6, b'6' as c_int),
    (Key::Key7, b'7' as c_int),
    (Key::Key8, b'8' as c_int),
    (Key::Key9, b'9' as c_int),
    (Key::Key0, b'0' as c_int),
    (Key::Minus, b'-' as c_int),
    (Key::Equal, b'=' as c_int),
    (Key::Comma, b',' as c_int),
    (Key::Period, b'.' as c_int),
    (Key::F1, DOOM_KEY_F1),
    (Key::F2, DOOM_KEY_F2),
    (Key::F3, DOOM_KEY_F3),
    (Key::F4, DOOM_KEY_F4),
    (Key::F5, DOOM_KEY_F5),
    (Key::F6, DOOM_KEY_F6),
    (Key::F7, DOOM_KEY_F7),
    (Key::F8, DOOM_KEY_F8),
    (Key::F9, DOOM_KEY_F9),
    (Key::F10, DOOM_KEY_F10),
    (Key::F11, DOOM_KEY_F11),
    (Key::F12, DOOM_KEY_F12),
];

/// Returns how many times PureDOOM has opened the in-memory WAD buffer.
pub fn wad_open_count() -> i32 {
    unsafe { chessdoom_get_wad_open_count() }
}

/// Returns how many write/append/update `open()` attempts were blocked by the zero-disk VFS.
pub fn write_reject_count() -> i32 {
    unsafe { chessdoom_get_write_reject_count() }
}

/// Headlessly initializes PureDOOM from RAM, advances `frames` frames, and verifies
/// non-empty 320x200 RGBA framebuffer output with zero disk I/O.
pub fn verify_doom_headless_boot(wad: &[u8], frames: usize) -> Result<usize> {
    let wad_kind = validate_wad_bytes(wad)?;
    eprintln!(
        "Headless PureDOOM RAM boot ({wad_kind}, {} bytes, {frames} frames)...",
        wad.len()
    );

    START_TIME.get_or_init(Instant::now);
    EXIT_REQUESTED.store(false, Ordering::SeqCst);
    EXIT_CODE.store(0, Ordering::SeqCst);

    let init_rc = unsafe {
        chessdoom_set_wad_buffer(wad.as_ptr(), wad.len());
        chessdoom_configure_callbacks(doom_gettime_cb, doom_print_cb, doom_exit_cb);
        chessdoom_init(DOOM_FLAG_HIDE_SOUND_OPTIONS | DOOM_FLAG_HIDE_MUSIC_OPTIONS)
    };
    if init_rc != 0 || EXIT_REQUESTED.load(Ordering::SeqCst) {
        bail!(
            "PureDOOM exited during initialization with code {}",
            EXIT_CODE.load(Ordering::SeqCst)
        );
    }
    if wad_open_count() < 1 {
        bail!("PureDOOM did not open the in-memory WAD buffer");
    }

    for _ in 0..frames {
        let rc = unsafe { chessdoom_force_update() };
        if rc != 0 || EXIT_REQUESTED.load(Ordering::SeqCst) {
            bail!(
                "PureDOOM exited during headless frame update with code {}",
                EXIT_CODE.load(Ordering::SeqCst)
            );
        }
    }

    let non_black = unsafe {
        let rgba = chessdoom_get_framebuffer_rgba();
        if rgba.is_null() {
            bail!("doom_get_framebuffer(4) returned NULL");
        }
        let slice = std::slice::from_raw_parts(rgba, DOOM_WIDTH * DOOM_HEIGHT * 4);
        slice
            .chunks_exact(4)
            .filter(|px| px[0] != 0 || px[1] != 0 || px[2] != 0)
            .count()
    };

    if non_black == 0 {
        bail!("PureDOOM rendered an entirely black framebuffer");
    }
    Ok(non_black)
}

/// Boots PureDOOM strictly from the in-memory WAD slice and displays it in a `minifb` window.
pub fn run_doom_from_memory(wad: &[u8]) -> Result<()> {
    let wad_kind = validate_wad_bytes(wad)?;
    eprintln!("Booting PureDOOM from RAM ({wad_kind}, {} bytes)...", wad.len());

    START_TIME.get_or_init(Instant::now);
    EXIT_REQUESTED.store(false, Ordering::SeqCst);
    EXIT_CODE.store(0, Ordering::SeqCst);

    let init_rc = unsafe {
        chessdoom_set_wad_buffer(wad.as_ptr(), wad.len());
        chessdoom_configure_callbacks(doom_gettime_cb, doom_print_cb, doom_exit_cb);
        chessdoom_init(DOOM_FLAG_HIDE_SOUND_OPTIONS | DOOM_FLAG_HIDE_MUSIC_OPTIONS)
    };

    if init_rc != 0 || EXIT_REQUESTED.load(Ordering::SeqCst) {
        let code = EXIT_CODE.load(Ordering::SeqCst);
        bail!("PureDOOM exited during initialization with code {code}");
    }

    eprintln!(
        "In-memory WAD opened {} time(s) (zero disk I/O).",
        wad_open_count()
    );

    let mut window = Window::new(
        "ChessDOOM (PureDOOM from PGN RAM)",
        DOOM_WIDTH,
        DOOM_HEIGHT,
        WindowOptions {
            scale: Scale::X2,
            resize: false,
            ..WindowOptions::default()
        },
    )?;
    window.set_target_fps(35);

    let mut prev_pressed = vec![false; KEY_MAP.len()];
    let mut fb_u32 = vec![0u32; DOOM_WIDTH * DOOM_HEIGHT];

    while window.is_open() && !EXIT_REQUESTED.load(Ordering::SeqCst) {
        for (i, &(mf_key, doom_key)) in KEY_MAP.iter().enumerate() {
            let down = window.is_key_down(mf_key);
            if down != prev_pressed[i] {
                prev_pressed[i] = down;
                unsafe {
                    if down {
                        chessdoom_key_down(doom_key);
                    } else {
                        chessdoom_key_up(doom_key);
                    }
                }
            }
        }

        let update_rc = unsafe { chessdoom_update() };
        if update_rc != 0 {
            break;
        }
        unsafe {
            let rgba = chessdoom_get_framebuffer_rgba();
            if !rgba.is_null() {
                let slice = std::slice::from_raw_parts(rgba, DOOM_WIDTH * DOOM_HEIGHT * 4);
                for (dst, px) in fb_u32.iter_mut().zip(slice.chunks_exact(4)) {
                    *dst = ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | (px[2] as u32);
                }
            }
        }

        window.update_with_buffer(&fb_u32, DOOM_WIDTH, DOOM_HEIGHT)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn validates_wad_headers() {
        assert!(validate_wad_bytes(b"short").is_err());
        assert!(validate_wad_bytes(b"MZ\x90\x00\x00\x00\x00\x00\x00\x00\x00\x00").is_err());
        assert_eq!(
            validate_wad_bytes(b"IWAD\x00\x00\x00\x00\x0c\x00\x00\x00").unwrap(),
            "IWAD"
        );
        assert_eq!(
            validate_wad_bytes(b"PWAD\x00\x00\x00\x00\x0c\x00\x00\x00").unwrap(),
            "PWAD"
        );
    }

    #[test]
    fn vfs_serves_ram_wad_and_blocks_writes() {
        let fake_wad = b"IWAD\x00\x00\x00\x00\x0c\x00\x00\x00FAKE_PAYLOAD_DATA";
        unsafe {
            chessdoom_set_wad_buffer(fake_wad.as_ptr(), fake_wad.len());
            for name in ["./doom1.wad", "C:\\games\\DOOM1.WAD", "doom.wad", "DOOM2.WAD"] {
                let c = CString::new(name).unwrap();
                assert_eq!(
                    chessdoom_test_vfs_read_and_write_guard(c.as_ptr()),
                    0,
                    "VFS check failed for {name}"
                );
            }
            let bogus = CString::new("default.cfg").unwrap();
            assert_eq!(chessdoom_test_vfs_read_and_write_guard(bogus.as_ptr()), -2);
        }
        assert_eq!(wad_open_count(), 4);
        assert!(write_reject_count() >= 4);
    }

    #[test]
    #[ignore]
    fn headless_boot_with_env_wad() {
        let path = std::env::var("CHESSDOOM_TEST_WAD").expect("set CHESSDOOM_TEST_WAD");
        let wad = std::fs::read(path).expect("failed to read test WAD");
        let lit = verify_doom_headless_boot(&wad, 10).expect("PureDOOM headless boot failed");
        assert!(lit > 1000, "expected rendered title/frame pixels, got {lit}");
    }
}
