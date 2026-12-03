//! Application::setScreenSaver: keep the display awake while a game is running
//! (unless Settings > Emulator > "Allow screensaver during emulation" is checked),
//! using an IOKit power assertion like other macOS apps.

use std::ffi::{c_char, c_void, CString};

type CFStringRef = *const c_void;
type IOPMAssertionID = u32;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, encoding: u32) -> CFStringRef;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(kind: CFStringRef, level: u32, name: CFStringRef, id: *mut IOPMAssertionID) -> i32;
    fn IOPMAssertionRelease(id: IOPMAssertionID) -> i32;
}

const UTF8: u32 = 0x0800_0100;
const LEVEL_ON: u32 = 255;

#[derive(Default)]
pub struct ScreenSaver {
    assertion: Option<IOPMAssertionID>,
}

impl ScreenSaver {
    /// `allow` = true lets the screensaver run (bsnes setScreenSaver(true)).
    pub fn set(&mut self, allow: bool) {
        match (allow, self.assertion) {
            (true, Some(id)) => {
                unsafe { IOPMAssertionRelease(id) };
                self.assertion = None;
            }
            (false, None) => unsafe {
                let kind = CString::new("PreventUserIdleDisplaySleep").unwrap();
                let name = CString::new("bsnes is running a game").unwrap();
                let k = CFStringCreateWithCString(std::ptr::null(), kind.as_ptr(), UTF8);
                let n = CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), UTF8);
                let mut id: IOPMAssertionID = 0;
                if IOPMAssertionCreateWithName(k, LEVEL_ON, n, &mut id) == 0 {
                    self.assertion = Some(id);
                }
                CFRelease(k);
                CFRelease(n);
            },
            _ => {}
        }
    }
}

impl Drop for ScreenSaver {
    fn drop(&mut self) {
        self.set(true);
    }
}
