//! What a pet needs from the system that GPUI has no call for. Everything is in
//! points from the top left of the main screen. A platform that cannot do a
//! thing does nothing, and `limits` says so in Settings.

use gpui::{App, Window};

use crate::pet::Rect;

/// Whether an open window can be moved and resized from here.
pub const MOVES: bool = cfg!(any(vouy_preview, windows));

/// Whether a bubble sits on the system's own glass.
pub const GLASS: bool = cfg!(vouy_preview);

/// The missing parts, in words for Settings.
pub fn limits() -> Option<String> {
    use crate::i18n::tr;
    if cfg!(target_os = "linux") {
        return Some(if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
            tr("Your desktop uses Wayland, which decides where windows go. The pet may not return to its spot or stay on top.")
        } else {
            tr("Some Linux desktops do not keep small windows on top or see-through.")
        });
    }
    None
}

#[cfg(vouy_preview)]
mod imp {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;

    unsafe extern "C" {
        fn vouy_pet_setup(view: *mut c_void, top: i32, keys: i32, x: f64, y: f64, w: f64, h: f64);
        fn vouy_pet_glass(view: *mut c_void, radius: f64, dark: i32);
        fn vouy_pet_forget(view: *mut c_void);
        fn vouy_pet_place(view: *mut c_void, x: f64, y: f64, w: f64, h: f64);
        fn vouy_pet_frame(view: *mut c_void, out: *mut f64) -> i32;
        fn vouy_pet_screens(out: *mut f64, max: i32) -> i32;
        fn vouy_pet_pressed() -> i32;
    }

    fn rect(v: &[f64]) -> Rect {
        Rect::new(v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32)
    }

    pub fn id(window: &Window) -> Option<usize> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::AppKit(h) => Some(h.ns_view.as_ptr() as usize),
            _ => None,
        }
    }

    // Safety, here and below: ids come from `id` and are given up with `forget`
    // before their window closes, and all of this runs on the main thread.
    pub fn setup(id: usize, top: bool, keys: bool, body: Rect, _: &App) {
        unsafe { vouy_pet_setup(id as *mut c_void, top as i32, keys as i32, body.x as f64, body.y as f64, body.w as f64, body.h as f64) }
    }

    pub fn glass(id: usize, radius: f32, dark: bool) {
        unsafe { vouy_pet_glass(id as *mut c_void, radius as f64, dark as i32) }
    }

    pub fn forget(id: usize) {
        unsafe { vouy_pet_forget(id as *mut c_void) }
    }

    pub fn place(id: usize, r: Rect, _: &App) {
        unsafe { vouy_pet_place(id as *mut c_void, r.x as f64, r.y as f64, r.w as f64, r.h as f64) }
    }

    pub fn frame(id: usize) -> Option<Rect> {
        let mut out = [0f64; 4];
        (unsafe { vouy_pet_frame(id as *mut c_void, out.as_mut_ptr()) } != 0).then(|| rect(&out))
    }

    pub fn screens(_: &App) -> Vec<Rect> {
        let mut out = [0f64; 4 * 16];
        let n = unsafe { vouy_pet_screens(out.as_mut_ptr(), 16) }.clamp(0, 16) as usize;
        out.chunks(4).take(n).map(rect).collect()
    }

    pub fn pressed() -> bool {
        unsafe { vouy_pet_pressed() != 0 }
    }

    pub fn drag(window: &Window) {
        window.start_window_move();
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Default)]
    struct Edges {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
        fn GetWindowRect(hwnd: isize, out: *mut Edges) -> i32;
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
        fn GetAsyncKeyState(key: i32) -> i16;
        fn ReleaseCapture() -> i32;
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    }

    const TOPMOST: isize = -1;
    const NOT_TOPMOST: isize = -2;
    const NO_SIZE: u32 = 0x1;
    const NO_MOVE: u32 = 0x2;
    const NO_ORDER: u32 = 0x4;
    const NO_ACTIVATE: u32 = 0x10;
    const EX_STYLE: i32 = -20;
    const EX_NO_ACTIVATE: isize = 0x0800_0000;

    pub fn id(window: &Window) -> Option<usize> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as usize),
            _ => None,
        }
    }

    fn scale(id: usize) -> f32 {
        (unsafe { GetDpiForWindow(id as isize) }).max(96) as f32 / 96.
    }

    // These calls send messages straight back to the window, so they wait until
    // GPUI is not in the middle of anything.
    fn free(cx: &App, f: impl FnOnce() + 'static) {
        cx.spawn(async move |_| f()).detach();
    }

    pub fn setup(id: usize, top: bool, keys: bool, _: Rect, cx: &App) {
        free(cx, move || unsafe {
            if !keys {
                SetWindowLongPtrW(id as isize, EX_STYLE, GetWindowLongPtrW(id as isize, EX_STYLE) | EX_NO_ACTIVATE);
            }
            SetWindowPos(id as isize, if top { TOPMOST } else { NOT_TOPMOST }, 0, 0, 0, 0, NO_SIZE | NO_MOVE | NO_ACTIVATE);
        });
    }

    pub fn glass(_: usize, _: f32, _: bool) {}

    pub fn forget(_: usize) {}

    pub fn place(id: usize, r: Rect, cx: &App) {
        free(cx, move || {
            let s = scale(id);
            let p = |v: f32| (v * s).round() as i32;
            unsafe { SetWindowPos(id as isize, 0, p(r.x), p(r.y), p(r.w), p(r.h), NO_ORDER | NO_ACTIVATE) };
        });
    }

    pub fn frame(id: usize) -> Option<Rect> {
        let mut e = Edges::default();
        let s = scale(id);
        (unsafe { GetWindowRect(id as isize, &mut e) } != 0).then(|| Rect::new(e.left as f32 / s, e.top as f32 / s, (e.right - e.left) as f32 / s, (e.bottom - e.top) as f32 / s))
    }

    pub fn screens(cx: &App) -> Vec<Rect> {
        super::displays(cx)
    }

    pub fn pressed() -> bool {
        unsafe { GetAsyncKeyState(1) < 0 }
    }

    pub fn drag(window: &Window) {
        if let Some(id) = id(window) {
            unsafe {
                ReleaseCapture();
                // WM_SYSCOMMAND with SC_MOVE from the caption.
                PostMessageW(id as isize, 0x0112, 0xf012, 0);
            }
        }
    }
}

#[cfg(not(any(vouy_preview, windows)))]
mod imp {
    use super::*;

    pub fn id(_: &Window) -> Option<usize> {
        None
    }

    pub fn setup(_: usize, _: bool, _: bool, _: Rect, _: &App) {}

    pub fn glass(_: usize, _: f32, _: bool) {}

    pub fn forget(_: usize) {}

    pub fn place(_: usize, _: Rect, _: &App) {}

    pub fn frame(_: usize) -> Option<Rect> {
        None
    }

    pub fn screens(cx: &App) -> Vec<Rect> {
        super::displays(cx)
    }

    pub fn pressed() -> bool {
        false
    }

    pub fn drag(window: &Window) {
        window.start_window_move();
    }
}

#[cfg(not(vouy_preview))]
fn displays(cx: &App) -> Vec<Rect> {
    let main = cx.primary_display().map(|d| d.id());
    let mut all = cx.displays();
    all.sort_by_key(|d| Some(d.id()) != main);
    all.iter()
        .map(|d| {
            let b = d.visible_bounds();
            Rect::new(b.origin.x.into(), b.origin.y.into(), b.size.width.into(), b.size.height.into())
        })
        .collect()
}

pub use imp::*;
