//! macOS pasteboard (plain text) via the Objective-C runtime.

use std::ffi::{c_char, c_void, CStr};

type Id = *mut c_void;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}
#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Id;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(p: *mut c_void);
}

unsafe fn sel(name: &CStr) -> Id {
    unsafe { sel_registerName(name.as_ptr()) }
}

struct Pool(*mut c_void);
impl Pool {
    fn new() -> Self {
        Pool(unsafe { objc_autoreleasePoolPush() })
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) }
    }
}

unsafe fn pasteboard() -> Id {
    unsafe {
        let send: extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        send(objc_getClass(c"NSPasteboard".as_ptr()), sel(c"generalPasteboard"))
    }
}

unsafe fn nsstring(s: &str) -> Id {
    unsafe {
        let send: extern "C" fn(Id, Id, *const c_void, usize, usize) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let alloc: extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        let autorelease: extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        let obj = alloc(objc_getClass(c"NSString".as_ptr()), sel(c"alloc"));
        // NSUTF8StringEncoding = 4
        let obj = send(obj, sel(c"initWithBytes:length:encoding:"), s.as_ptr() as *const c_void, s.len(), 4);
        if obj.is_null() {
            return obj;
        }
        autorelease(obj, sel(c"autorelease"))
    }
}

/// Changes every time any app writes to the pasteboard.
pub fn change_count() -> i64 {
    let _pool = Pool::new();
    unsafe {
        let pb = pasteboard();
        if pb.is_null() {
            return 0;
        }
        let send: extern "C" fn(Id, Id) -> i64 = std::mem::transmute(objc_msgSend as *const c_void);
        send(pb, sel(c"changeCount"))
    }
}

pub fn get_text() -> Option<String> {
    let _pool = Pool::new();
    unsafe {
        let pb = pasteboard();
        if pb.is_null() {
            return None;
        }
        let send: extern "C" fn(Id, Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        let s = send(pb, sel(c"stringForType:"), nsstring("public.utf8-plain-text"));
        if s.is_null() {
            return None;
        }
        let utf8: extern "C" fn(Id, Id) -> *const c_char = std::mem::transmute(objc_msgSend as *const c_void);
        let p = utf8(s, sel(c"UTF8String"));
        if p.is_null() {
            return None;
        }
        Some(CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

pub fn set_text(text: &str) {
    let _pool = Pool::new();
    unsafe {
        let pb = pasteboard();
        if pb.is_null() {
            return;
        }
        let clear: extern "C" fn(Id, Id) -> i64 = std::mem::transmute(objc_msgSend as *const c_void);
        clear(pb, sel(c"clearContents"));
        let set: extern "C" fn(Id, Id, Id, Id) -> bool = std::mem::transmute(objc_msgSend as *const c_void);
        set(pb, sel(c"setString:forType:"), nsstring(text), nsstring("public.utf8-plain-text"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let old = super::get_text();
        super::set_text("yansi ğüş test");
        assert_eq!(super::get_text().as_deref(), Some("yansi ğüş test"));
        if let Some(o) = old {
            super::set_text(&o);
        }
    }
}

/// The user's double-click speed (System Settings > Mouse), in seconds.
pub fn double_click_interval() -> f64 {
    let _pool = Pool::new();
    unsafe {
        let send: extern "C" fn(Id, Id) -> f64 = std::mem::transmute(objc_msgSend as *const c_void);
        let v = send(objc_getClass(c"NSEvent".as_ptr()), sel(c"doubleClickInterval"));
        if v.is_finite() && v > 0.05 && v < 5.0 { v } else { 0.5 }
    }
}
