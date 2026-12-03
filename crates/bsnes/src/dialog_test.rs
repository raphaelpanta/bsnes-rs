//! GUI self-test for native file dialogs: with `BSNES_TEST_DIALOG_FILE=<path>`, a helper thread
//! types into the real macOS Open panel the app shows (Cmd+Shift+G, the path, Return, Return),
//! posting keyboard events to this process only (`CGEventPostToPid`), the way a user would.

use objc2::runtime::NSObjectProtocol;
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::NSApplication;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Set by the file-dialog helpers when a native panel returns.
pub static PANEL_RETURNED: AtomicBool = AtomicBool::new(false);

type CGEventRef = *mut c_void;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreateKeyboardEvent(source: *const c_void, keycode: u16, down: bool) -> CGEventRef;
    fn CGEventSetFlags(event: CGEventRef, flags: u64);
    fn CGEventKeyboardSetUnicodeString(event: CGEventRef, len: usize, chars: *const u16);
    fn CGEventPostToPid(pid: i32, event: CGEventRef);
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(cf: *const c_void);
}

#[link(name = "System")]
extern "C" {
    static _dispatch_main_q: u8;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// On the main thread (serviced while the panel runs modally): activate the app and make the
/// modal Open panel the key window, so the posted keys reach it even if another app was active.
extern "C" fn focus_panel(_: *mut c_void) {
    // dispatched to the main queue, so this always holds
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    if app.respondsToSelector(sel!(activate)) {
        // macOS 14+
        app.activate();
    } else {
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
    if let Some(panel) = app.modalWindow() {
        panel.orderFrontRegardless();
        panel.makeKeyAndOrderFront(None);
    }
}

fn activate() {
    unsafe {
        dispatch_async_f(std::ptr::addr_of!(_dispatch_main_q) as *const c_void, std::ptr::null_mut(), focus_panel);
    }
}

const COMMAND: u64 = 0x0010_0000;
const SHIFT: u64 = 0x0002_0000;
const KEY_G: u16 = 5;
const KEY_RETURN: u16 = 36;

fn post(keycode: u16, flags: u64, text: Option<char>) {
    let pid = std::process::id() as i32;
    for down in [true, false] {
        unsafe {
            let e = CGEventCreateKeyboardEvent(std::ptr::null(), keycode, down);
            if e.is_null() {
                return;
            }
            CGEventSetFlags(e, flags);
            if let Some(c) = text {
                let mut buf = [0u16; 2];
                let s = c.encode_utf16(&mut buf);
                CGEventKeyboardSetUnicodeString(e, s.len(), s.as_ptr());
            }
            CGEventPostToPid(pid, e);
            CFRelease(e as *const c_void);
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Start the typing thread if `BSNES_TEST_DIALOG_FILE` is set.
pub fn start() {
    let Ok(path) = std::env::var("BSNES_TEST_DIALOG_FILE") else { return };
    std::thread::spawn(move || {
        // give the app time to open the panel, then type until the panel returns
        std::thread::sleep(Duration::from_millis(2500));
        for attempt in 1..=6 {
            if PANEL_RETURNED.load(Ordering::SeqCst) {
                return;
            }
            activate();
            std::thread::sleep(Duration::from_millis(500));
            eprintln!("dialog test: typing {} into the Open panel (attempt {})", path, attempt);
            post(KEY_G, COMMAND | SHIFT, None);
            std::thread::sleep(Duration::from_millis(1200));
            for c in path.chars() {
                post(0, 0, Some(c));
            }
            std::thread::sleep(Duration::from_millis(600));
            post(KEY_RETURN, 0, None);
            std::thread::sleep(Duration::from_millis(1200));
            if !PANEL_RETURNED.load(Ordering::SeqCst) {
                post(KEY_RETURN, 0, None);
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(10) {
                if PANEL_RETURNED.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}
