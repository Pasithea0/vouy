//! Safe Rust bindings to the Vouy Glide Zig native hot-path library (`glide_native_abi.h` v1).
//!
//! Architecture split:
//! - Rust owns policy, orchestration, safety guards, freshness verification, storage, and UI.
//! - Zig owns measured hot native paths: BGRA→RGB24 conversion, bilinear downscale, dHash,
//!   tile dirty-rect diffing, reusable display capture buffers, and low-level `SendInput`
//!   with atomic held-input tracking and guaranteed `release_all()`.
//!
//! When Zig is available at build time (`cfg(glide_zig_linked)`), every call crosses the
//! versioned C ABI (`GLIDE_NATIVE_ABI_VERSION == 1`) with explicit buffer ownership and
//! lock-free cancellation. If compiled on a host without Zig, a pure-Rust fallback keeps
//! all APIs compiling cleanly.

use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::fmt;

pub const GLIDE_NATIVE_ABI_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(i32)]
pub enum NativeStatus {
    Ok = 0,
    InvalidArg = 1,
    Cancelled = 2,
    OutOfMemory = 3,
    Unsupported = 4,
    Platform = 5,
    Stale = 6,
    Privilege = 7,
}

impl NativeStatus {
    pub fn from_code(code: i32) -> Self {
        match code {
            0 => Self::Ok,
            1 => Self::InvalidArg,
            2 => Self::Cancelled,
            3 => Self::OutOfMemory,
            4 => Self::Unsupported,
            5 => Self::Platform,
            6 => Self::Stale,
            7 => Self::Privilege,
            _ => Self::Platform,
        }
    }

    pub fn into_result(self) -> Result<(), NativeError> {
        if self == Self::Ok {
            Ok(())
        } else {
            Err(NativeError { status: self, detail: format!("{self:?}") })
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeError {
    pub status: NativeStatus,
    pub detail: String,
}

impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "glide-native {:?}: {}", self.status, self.detail)
    }
}

impl std::error::Error for NativeError {}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeDisplayInfo {
    pub display_id: u64,
    pub origin_x: i32,
    pub origin_y: i32,
    pub pixel_w: i32,
    pub pixel_h: i32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub is_primary: u8,
    pub _pad: [u8; 7],
}

impl NativeDisplayInfo {
    pub fn scale_x(&self) -> f64 {
        (self.dpi_x.max(96) as f64) / 96.0
    }

    pub fn scale_y(&self) -> f64 {
        (self.dpi_y.max(96) as f64) / 96.0
    }

    pub fn primary(&self) -> bool {
        self.is_primary != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NativeFrameMeta {
    pub frame_id: u64,
    pub timestamp_ms: u64,
    pub display_id: u64,
    pub origin_x: i32,
    pub origin_y: i32,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub encoded_w: u32,
    pub encoded_h: u32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub dhash: u64,
    pub changed_ratio: f32,
    pub dirty_count: u32,
}

#[repr(C)]
#[derive(Debug)]
struct GlideBufferRaw {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    owner_tag: u32,
}

impl Default for GlideBufferRaw {
    fn default() -> Self {
        Self {
            ptr: std::ptr::null_mut(),
            len: 0,
            cap: 0,
            owner_tag: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
}

/// Returns `true` if the compiled Zig static library (`glide_native`) is linked.
pub fn is_zig_backend_active() -> bool {
    cfg!(glide_zig_linked)
}

/// Human-readable backend description for Settings → Glide and benchmark reports.
pub fn backend_summary() -> String {
    if is_zig_backend_active() {
        format!("Zig C ABI v{} (native linked)", abi_version())
    } else {
        format!("Rust fallback ABI v{}", abi_version())
    }
}

#[cfg(glide_zig_linked)]
mod ffi {
    use super::*;

    unsafe extern "C" {
        pub fn glide_native_abi_version() -> u32;
        pub fn glide_buffer_free(buf: *mut GlideBufferRaw);

        pub fn glide_cancel_token_create() -> *mut c_void;
        pub fn glide_cancel_token_cancel(tok: *mut c_void);
        pub fn glide_cancel_token_reset(tok: *mut c_void);
        pub fn glide_cancel_token_is_cancelled(tok: *const c_void) -> i32;
        pub fn glide_cancel_token_destroy(tok: *mut c_void);

        pub fn glide_bgra_to_rgb24(
            src_bgra: *const u8,
            width: u32,
            height: u32,
            dst_rgb: *mut u8,
            dst_cap: usize,
            cancel: *const c_void,
        ) -> i32;

        pub fn glide_downscale_bgra(
            src_bgra: *const u8,
            src_w: u32,
            src_h: u32,
            dst_bgra: *mut u8,
            dst_w: u32,
            dst_h: u32,
            cancel: *const c_void,
        ) -> i32;

        pub fn glide_compute_dhash_bgra(bgra: *const u8, width: u32, height: u32) -> u64;

        pub fn glide_diff_dirty_rects_bgra(
            prev_bgra: *const u8,
            curr_bgra: *const u8,
            width: u32,
            height: u32,
            tile_size: u32,
            channel_threshold: u8,
            out_rects: *mut NativeRect,
            max_rects: u32,
            out_count: *mut u32,
            out_changed_ratio: *mut f32,
        ) -> i32;

        pub fn glide_image_to_desktop_px(
            norm_x: f64,
            norm_y: f64,
            origin_x: i32,
            origin_y: i32,
            pixel_w: u32,
            pixel_h: u32,
            out_x: *mut i32,
            out_y: *mut i32,
        ) -> i32;

        pub fn glide_desktop_to_vdesk_abs(
            desktop_x: i32,
            desktop_y: i32,
            vdesk_x: i32,
            vdesk_y: i32,
            vdesk_w: i32,
            vdesk_h: i32,
            out_abs_x: *mut i32,
            out_abs_y: *mut i32,
        ) -> i32;

        pub fn glide_enum_displays(
            out_displays: *mut NativeDisplayInfo,
            max_displays: u32,
            out_count: *mut u32,
        ) -> i32;

        pub fn glide_capture_pool_create() -> *mut c_void;
        pub fn glide_capture_pool_destroy(pool: *mut c_void);
        pub fn glide_capture_pool_grab(
            pool: *mut c_void,
            display_id: u64,
            max_width: u32,
            cancel: *const c_void,
            out_meta: *mut NativeFrameMeta,
            out_dirty_rects: *mut NativeRect,
            max_dirty_rects: u32,
            out_bgra_copy: *mut GlideBufferRaw,
        ) -> i32;

        pub fn glide_input_move_px(desktop_x: i32, desktop_y: i32, cancel: *const c_void) -> i32;
        pub fn glide_input_mouse_button(button: u32, down: i32, cancel: *const c_void) -> i32;
        pub fn glide_input_click_px(
            desktop_x: i32,
            desktop_y: i32,
            button: u32,
            double_click: i32,
            cancel: *const c_void,
        ) -> i32;
        pub fn glide_input_wheel(delta_y: i32, cancel: *const c_void) -> i32;
        pub fn glide_input_key(vk: u16, down: i32, cancel: *const c_void) -> i32;
        pub fn glide_input_held_count() -> u32;
        pub fn glide_input_release_all() -> i32;
    }
}

pub fn abi_version() -> u32 {
    #[cfg(glide_zig_linked)]
    unsafe {
        ffi::glide_native_abi_version()
    }
    #[cfg(not(glide_zig_linked))]
    {
        GLIDE_NATIVE_ABI_VERSION
    }
}

/// Lock-free, thread-safe cancellation token shared across Rust and Zig.
pub struct CancelToken {
    #[cfg(glide_zig_linked)]
    raw: *mut c_void,
    #[cfg(not(glide_zig_linked))]
    cancelled: std::sync::atomic::AtomicBool,
}

unsafe impl Send for CancelToken {}
unsafe impl Sync for CancelToken {}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        #[cfg(glide_zig_linked)]
        {
            let raw = unsafe { ffi::glide_cancel_token_create() };
            assert!(!raw.is_null(), "glide_cancel_token_create returned null");
            Self { raw }
        }
        #[cfg(not(glide_zig_linked))]
        {
            Self {
                cancelled: std::sync::atomic::AtomicBool::new(false),
            }
        }
    }

    pub fn cancel(&self) {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_cancel_token_cancel(self.raw);
        }
        #[cfg(not(glide_zig_linked))]
        self.cancelled.store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn reset(&self) {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_cancel_token_reset(self.raw);
        }
        #[cfg(not(glide_zig_linked))]
        self.cancelled.store(false, std::sync::atomic::Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_cancel_token_is_cancelled(self.raw) != 0
        }
        #[cfg(not(glide_zig_linked))]
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }

    #[cfg(glide_zig_linked)]
    fn as_ptr(&self) -> *const c_void {
        self.raw as *const c_void
    }
}

impl Drop for CancelToken {
    fn drop(&mut self) {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_cancel_token_destroy(self.raw);
        }
    }
}

/// RAII wrapper around a Zig-allocated `GlideBuffer`. Guaranteed to call `glide_buffer_free`
/// exactly once on drop.
pub struct OwnedBuffer {
    #[cfg(glide_zig_linked)]
    raw: GlideBufferRaw,
    #[cfg(not(glide_zig_linked))]
    data: Vec<u8>,
}

unsafe impl Send for OwnedBuffer {}
unsafe impl Sync for OwnedBuffer {}

impl OwnedBuffer {
    pub fn as_slice(&self) -> &[u8] {
        #[cfg(glide_zig_linked)]
        unsafe {
            if self.raw.ptr.is_null() || self.raw.len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(self.raw.ptr, self.raw.len)
            }
        }
        #[cfg(not(glide_zig_linked))]
        &self.data
    }

    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.as_slice().to_vec()
    }
}

impl Drop for OwnedBuffer {
    fn drop(&mut self) {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_buffer_free(&mut self.raw);
        }
    }
}

pub fn bgra_to_rgb24(
    src_bgra: &[u8],
    width: u32,
    height: u32,
    dst_rgb: &mut [u8],
    cancel: Option<&CancelToken>,
) -> Result<(), NativeError> {
    let needed_src = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    let needed_dst = (width as usize).saturating_mul(height as usize).saturating_mul(3);
    if width == 0 || height == 0 || src_bgra.len() < needed_src || dst_rgb.len() < needed_dst {
        return Err(NativeError {
            status: NativeStatus::InvalidArg,
            detail: "buffer too small for bgra_to_rgb24".into(),
        });
    }
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe {
            ffi::glide_bgra_to_rgb24(
                src_bgra.as_ptr(),
                width,
                height,
                dst_rgb.as_mut_ptr(),
                dst_rgb.len(),
                cptr,
            )
        };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let pixels = (width as usize) * (height as usize);
        for i in 0..pixels {
            if (i & 0x3FFF) == 0 && cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(NativeError {
                    status: NativeStatus::Cancelled,
                    detail: "cancelled".into(),
                });
            }
            dst_rgb[i * 3] = src_bgra[i * 4 + 2];
            dst_rgb[i * 3 + 1] = src_bgra[i * 4 + 1];
            dst_rgb[i * 3 + 2] = src_bgra[i * 4];
        }
        Ok(())
    }
}

pub fn downscale_bgra(
    src_bgra: &[u8],
    src_w: u32,
    src_h: u32,
    dst_bgra: &mut [u8],
    dst_w: u32,
    dst_h: u32,
    cancel: Option<&CancelToken>,
) -> Result<(), NativeError> {
    if src_w == 0
        || src_h == 0
        || dst_w == 0
        || dst_h == 0
        || src_bgra.len() < (src_w as usize) * (src_h as usize) * 4
        || dst_bgra.len() < (dst_w as usize) * (dst_h as usize) * 4
    {
        return Err(NativeError {
            status: NativeStatus::InvalidArg,
            detail: "invalid dims or buffer for downscale_bgra".into(),
        });
    }
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe {
            ffi::glide_downscale_bgra(
                src_bgra.as_ptr(),
                src_w,
                src_h,
                dst_bgra.as_mut_ptr(),
                dst_w,
                dst_h,
                cptr,
            )
        };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        for dy in 0..dst_h as usize {
            if (dy & 0x1F) == 0 && cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(NativeError {
                    status: NativeStatus::Cancelled,
                    detail: "cancelled".into(),
                });
            }
            let sy = (dy * src_h as usize) / dst_h as usize;
            for dx in 0..dst_w as usize {
                let sx = (dx * src_w as usize) / dst_w as usize;
                let s_off = (sy * src_w as usize + sx) * 4;
                let d_off = (dy * dst_w as usize + dx) * 4;
                dst_bgra[d_off..d_off + 4].copy_from_slice(&src_bgra[s_off..s_off + 4]);
            }
        }
        Ok(())
    }
}

pub fn compute_dhash_bgra(bgra: &[u8], width: u32, height: u32) -> u64 {
    if width == 0 || height == 0 || bgra.len() < (width as usize) * (height as usize) * 4 {
        return 0;
    }
    #[cfg(glide_zig_linked)]
    unsafe {
        ffi::glide_compute_dhash_bgra(bgra.as_ptr(), width, height)
    }
    #[cfg(not(glide_zig_linked))]
    {
        let mut gray = [0u8; 72];
        for r in 0..8usize {
            let py = ((r * height as usize) / 8).min(height as usize - 1);
            for c in 0..9usize {
                let px = ((c * width as usize) / 9).min(width as usize - 1);
                let off = (py * width as usize + px) * 4;
                let b = bgra[off] as u16;
                let g = bgra[off + 1] as u16;
                let rr = bgra[off + 2] as u16;
                gray[r * 9 + c] = ((b + g * 2 + rr) >> 2) as u8;
            }
        }
        let mut hash = 0u64;
        let mut bit = 0u32;
        for r in 0..8usize {
            for c in 0..8usize {
                if gray[r * 9 + c] > gray[r * 9 + c + 1] {
                    hash |= 1u64 << bit;
                }
                bit += 1;
            }
        }
        hash
    }
}

pub fn diff_dirty_rects_bgra(
    prev_bgra: &[u8],
    curr_bgra: &[u8],
    width: u32,
    height: u32,
    tile_size: u32,
    channel_threshold: u8,
    max_rects: usize,
) -> Result<(Vec<NativeRect>, f32), NativeError> {
    let needed = (width as usize).saturating_mul(height as usize).saturating_mul(4);
    if width == 0 || height == 0 || prev_bgra.len() < needed || curr_bgra.len() < needed {
        return Err(NativeError {
            status: NativeStatus::InvalidArg,
            detail: "invalid dims or buffer for diff_dirty_rects_bgra".into(),
        });
    }
    #[cfg(glide_zig_linked)]
    {
        let cap = max_rects.max(1);
        let mut rects = vec![NativeRect::default(); cap];
        let mut out_count = 0u32;
        let mut out_ratio = 0.0f32;
        let rc = unsafe {
            ffi::glide_diff_dirty_rects_bgra(
                prev_bgra.as_ptr(),
                curr_bgra.as_ptr(),
                width,
                height,
                tile_size,
                channel_threshold,
                rects.as_mut_ptr(),
                cap as u32,
                &mut out_count,
                &mut out_ratio,
            )
        };
        NativeStatus::from_code(rc).into_result()?;
        rects.truncate((out_count as usize).min(cap));
        Ok((rects, out_ratio))
    }
    #[cfg(not(glide_zig_linked))]
    {
        let tile = tile_size.clamp(16, 256) as usize;
        let w = width as usize;
        let h = height as usize;
        let mut rects = Vec::new();
        let mut total = 0usize;
        let mut dirty = 0usize;
        let mut ty = 0usize;
        while ty < h {
            let th = (h - ty).min(tile);
            let mut tx = 0usize;
            while tx < w {
                let tw = (w - tx).min(tile);
                total += 1;
                let mut changed = false;
                'tile: for y in (ty..ty + th).step_by(2) {
                    for x in (tx..tx + tw).step_by(2) {
                        let off = (y * w + x) * 4;
                        if prev_bgra[off].abs_diff(curr_bgra[off]) > channel_threshold
                            || prev_bgra[off + 1].abs_diff(curr_bgra[off + 1]) > channel_threshold
                            || prev_bgra[off + 2].abs_diff(curr_bgra[off + 2]) > channel_threshold
                        {
                            changed = true;
                            break 'tile;
                        }
                    }
                }
                if changed {
                    dirty += 1;
                    if rects.len() < max_rects {
                        rects.push(NativeRect {
                            x: tx as i32,
                            y: ty as i32,
                            w: tw as i32,
                            h: th as i32,
                        });
                    }
                }
                tx += tile;
            }
            ty += tile;
        }
        let ratio = if total == 0 { 0.0 } else { dirty as f32 / total as f32 };
        Ok((rects, ratio))
    }
}

pub fn image_to_desktop_px(
    norm_x: f64,
    norm_y: f64,
    origin_x: i32,
    origin_y: i32,
    pixel_w: u32,
    pixel_h: u32,
) -> Result<(i32, i32), NativeError> {
    if pixel_w == 0 || pixel_h == 0 || !norm_x.is_finite() || !norm_y.is_finite() {
        return Err(NativeError {
            status: NativeStatus::InvalidArg,
            detail: "invalid coordinate arguments".into(),
        });
    }
    #[cfg(glide_zig_linked)]
    {
        let mut out_x = 0i32;
        let mut out_y = 0i32;
        let rc = unsafe {
            ffi::glide_image_to_desktop_px(
                norm_x,
                norm_y,
                origin_x,
                origin_y,
                pixel_w,
                pixel_h,
                &mut out_x,
                &mut out_y,
            )
        };
        NativeStatus::from_code(rc).into_result()?;
        Ok((out_x, out_y))
    }
    #[cfg(not(glide_zig_linked))]
    {
        let cx = norm_x.clamp(0.0, 1.0);
        let cy = norm_y.clamp(0.0, 1.0);
        let max_dx = (pixel_w - 1) as f64;
        let max_dy = (pixel_h - 1) as f64;
        Ok((
            origin_x + (cx * max_dx).round() as i32,
            origin_y + (cy * max_dy).round() as i32,
        ))
    }
}

pub fn desktop_to_vdesk_abs(
    desktop_x: i32,
    desktop_y: i32,
    vdesk_x: i32,
    vdesk_y: i32,
    vdesk_w: i32,
    vdesk_h: i32,
) -> Result<(i32, i32), NativeError> {
    if vdesk_w <= 1 || vdesk_h <= 1 {
        return Err(NativeError {
            status: NativeStatus::InvalidArg,
            detail: "invalid virtual desktop dimensions".into(),
        });
    }
    #[cfg(glide_zig_linked)]
    {
        let mut ax = 0i32;
        let mut ay = 0i32;
        let rc = unsafe {
            ffi::glide_desktop_to_vdesk_abs(
                desktop_x,
                desktop_y,
                vdesk_x,
                vdesk_y,
                vdesk_w,
                vdesk_h,
                &mut ax,
                &mut ay,
            )
        };
        NativeStatus::from_code(rc).into_result()?;
        Ok((ax, ay))
    }
    #[cfg(not(glide_zig_linked))]
    {
        let rx = (desktop_x - vdesk_x).clamp(0, vdesk_w - 1) as f64;
        let ry = (desktop_y - vdesk_y).clamp(0, vdesk_h - 1) as f64;
        let ax = ((rx * 65535.0) / (vdesk_w - 1) as f64).round() as i32;
        let ay = ((ry * 65535.0) / (vdesk_h - 1) as f64).round() as i32;
        Ok((ax.clamp(0, 65535), ay.clamp(0, 65535)))
    }
}

pub fn enum_displays() -> Result<Vec<NativeDisplayInfo>, NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let mut buf = [NativeDisplayInfo::default(); 16];
        let mut count = 0u32;
        let rc = unsafe { ffi::glide_enum_displays(buf.as_mut_ptr(), 16, &mut count) };
        NativeStatus::from_code(rc).into_result()?;
        Ok(buf[..(count as usize).min(16)].to_vec())
    }
    #[cfg(not(glide_zig_linked))]
    {
        Ok(vec![NativeDisplayInfo {
            display_id: 1,
            origin_x: 0,
            origin_y: 0,
            pixel_w: 1920,
            pixel_h: 1080,
            dpi_x: 96,
            dpi_y: 96,
            is_primary: 1,
            _pad: [0; 7],
        }])
    }
}

pub struct GrabbedFrame {
    pub meta: NativeFrameMeta,
    pub dirty_rects: Vec<NativeRect>,
    pub bgra: Option<OwnedBuffer>,
}

/// Thread-confined reusable capture pool backed by Zig's `CapturePool`.
/// Reuses `prev_bgra` and `curr_bgra` buffers across consecutive frames.
/// Safe to `Send` across threads when exclusively owned (e.g. behind a `Mutex`).
pub struct CapturePool {
    #[cfg(glide_zig_linked)]
    raw: *mut c_void,
    #[cfg(not(glide_zig_linked))]
    _dummy: (),
}

unsafe impl Send for CapturePool {}

impl CapturePool {
    pub fn new() -> Result<Self, NativeError> {
        #[cfg(glide_zig_linked)]
        {
            let raw = unsafe { ffi::glide_capture_pool_create() };
            if raw.is_null() {
                return Err(NativeError {
                    status: NativeStatus::OutOfMemory,
                    detail: "glide_capture_pool_create failed".into(),
                });
            }
            Ok(Self { raw })
        }
        #[cfg(not(glide_zig_linked))]
        {
            Ok(Self { _dummy: () })
        }
    }

    pub fn grab(
        &mut self,
        display_id: u64,
        max_width: u32,
        include_bgra_copy: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<GrabbedFrame, NativeError> {
        #[cfg(glide_zig_linked)]
        {
            let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
            let mut meta = NativeFrameMeta::default();
            let mut dirty = [NativeRect::default(); 64];
            let mut raw_buf = GlideBufferRaw::default();
            let buf_ptr = if include_bgra_copy {
                &mut raw_buf as *mut GlideBufferRaw
            } else {
                std::ptr::null_mut()
            };
            let rc = unsafe {
                ffi::glide_capture_pool_grab(
                    self.raw,
                    display_id,
                    max_width,
                    cptr,
                    &mut meta,
                    dirty.as_mut_ptr(),
                    dirty.len() as u32,
                    buf_ptr,
                )
            };
            NativeStatus::from_code(rc).into_result()?;
            let dirty_len = (meta.dirty_count as usize).min(dirty.len());
            Ok(GrabbedFrame {
                meta,
                dirty_rects: dirty[..dirty_len].to_vec(),
                bgra: if include_bgra_copy && !raw_buf.ptr.is_null() {
                    Some(OwnedBuffer { raw: raw_buf })
                } else {
                    None
                },
            })
        }
        #[cfg(not(glide_zig_linked))]
        {
            let _ = (display_id, max_width, include_bgra_copy, cancel);
            Err(NativeError {
                status: NativeStatus::Unsupported,
                detail: "capture pool requires Zig native library".into(),
            })
        }
    }
}

impl Drop for CapturePool {
    fn drop(&mut self) {
        #[cfg(glide_zig_linked)]
        unsafe {
            ffi::glide_capture_pool_destroy(self.raw);
        }
    }
}

pub fn input_move_px(
    desktop_x: i32,
    desktop_y: i32,
    cancel: Option<&CancelToken>,
) -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe { ffi::glide_input_move_px(desktop_x, desktop_y, cptr) };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let _ = (desktop_x, desktop_y, cancel);
        Err(NativeError {
            status: NativeStatus::Unsupported,
            detail: "input_move_px requires Zig native library".into(),
        })
    }
}

pub fn input_mouse_button(
    button: MouseButton,
    down: bool,
    cancel: Option<&CancelToken>,
) -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe { ffi::glide_input_mouse_button(button as u32, i32::from(down), cptr) };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let _ = (button, down, cancel);
        Err(NativeError {
            status: NativeStatus::Unsupported,
            detail: "input_mouse_button requires Zig native library".into(),
        })
    }
}

pub fn input_click_px(
    desktop_x: i32,
    desktop_y: i32,
    button: MouseButton,
    double_click: bool,
    cancel: Option<&CancelToken>,
) -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe {
            ffi::glide_input_click_px(
                desktop_x,
                desktop_y,
                button as u32,
                i32::from(double_click),
                cptr,
            )
        };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let _ = (desktop_x, desktop_y, button, double_click, cancel);
        Err(NativeError {
            status: NativeStatus::Unsupported,
            detail: "input_click_px requires Zig native library".into(),
        })
    }
}

pub fn input_wheel(delta_y: i32, cancel: Option<&CancelToken>) -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe { ffi::glide_input_wheel(delta_y, cptr) };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let _ = (delta_y, cancel);
        Err(NativeError {
            status: NativeStatus::Unsupported,
            detail: "input_wheel requires Zig native library".into(),
        })
    }
}

pub fn input_key(vk: u16, down: bool, cancel: Option<&CancelToken>) -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let cptr = cancel.map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let rc = unsafe { ffi::glide_input_key(vk, i32::from(down), cptr) };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        let _ = (vk, down, cancel);
        Err(NativeError {
            status: NativeStatus::Unsupported,
            detail: "input_key requires Zig native library".into(),
        })
    }
}

pub fn input_held_count() -> u32 {
    #[cfg(glide_zig_linked)]
    unsafe {
        ffi::glide_input_held_count()
    }
    #[cfg(not(glide_zig_linked))]
    {
        0
    }
}

/// Releases every tracked mouse button and virtual key immediately.
/// Safe to call repeatedly on error, cancellation, stop, or user takeover.
pub fn input_release_all() -> Result<(), NativeError> {
    #[cfg(glide_zig_linked)]
    {
        let rc = unsafe { ffi::glide_input_release_all() };
        NativeStatus::from_code(rc).into_result()
    }
    #[cfg(not(glide_zig_linked))]
    {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_version_and_cancel_token_roundtrip() {
        assert_eq!(abi_version(), GLIDE_NATIVE_ABI_VERSION);
        let tok = CancelToken::new();
        assert!(!tok.is_cancelled());
        tok.cancel();
        assert!(tok.is_cancelled());
        tok.reset();
        assert!(!tok.is_cancelled());
    }

    #[test]
    fn pixel_conversion_cancellation_and_dirty_rects() {
        let w = 64u32;
        let h = 64u32;
        let mut frame_a = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            frame_a[i * 4] = 20;
            frame_a[i * 4 + 1] = 80;
            frame_a[i * 4 + 2] = 200;
            frame_a[i * 4 + 3] = 255;
        }
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        bgra_to_rgb24(&frame_a, w, h, &mut rgb, None).unwrap();
        assert_eq!(&rgb[0..3], &[200, 80, 20]);

        // Pre-cancelled token must return Cancelled cleanly
        let tok = CancelToken::new();
        tok.cancel();
        let err = bgra_to_rgb24(&frame_a, w, h, &mut rgb, Some(&tok)).unwrap_err();
        assert_eq!(err.status, NativeStatus::Cancelled);

        // Downscale 64x64 -> 32x32
        let mut small = vec![0u8; 32 * 32 * 4];
        downscale_bgra(&frame_a, w, h, &mut small, 32, 32, None).unwrap();
        assert_eq!(small[2], 200);

        // Dirty rect diffing
        let mut frame_b = frame_a.clone();
        let (rects0, ratio0) = diff_dirty_rects_bgra(&frame_a, &frame_b, w, h, 32, 8, 16).unwrap();
        assert!(rects0.is_empty());
        assert_eq!(ratio0, 0.0);

        // Mutate top-left tile only
        frame_b[0] = 250;
        let (rects1, ratio1) = diff_dirty_rects_bgra(&frame_a, &frame_b, w, h, 32, 8, 16).unwrap();
        assert_eq!(rects1.len(), 1);
        assert_eq!(rects1[0], NativeRect { x: 0, y: 0, w: 32, h: 32 });
        assert!((ratio1 - 0.25).abs() < 0.01);

        // dHash distinguishes gradients (decreasing left-to-right sets all 64 bits)
        let mut grad = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let v = 255u8.saturating_sub((x * 4) as u8);
                let off = (y * w as usize + x) * 4;
                grad[off] = v;
                grad[off + 1] = v;
                grad[off + 2] = v;
                grad[off + 3] = 255;
            }
        }
        assert_ne!(compute_dhash_bgra(&frame_a, w, h), compute_dhash_bgra(&grad, w, h));
    }

    #[test]
    fn negative_origin_multi_monitor_coordinate_transforms() {
        // Left monitor at (-1920, -200), size 1920x1080
        let (x, y) = image_to_desktop_px(0.5, 0.5, -1920, -200, 1920, 1080).unwrap();
        assert_eq!(x, -960);
        assert_eq!(y, 340);

        // Virtual desktop spans (-1920, 0) width 3840 height 1080
        let (ax0, ay0) = desktop_to_vdesk_abs(-1920, 0, -1920, 0, 3840, 1080).unwrap();
        assert_eq!((ax0, ay0), (0, 0));
        let (ax1, ay1) = desktop_to_vdesk_abs(1919, 1079, -1920, 0, 3840, 1080).unwrap();
        assert_eq!((ax1, ay1), (65535, 65535));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_live_display_enum_capture_pool_and_release_all() {
        assert!(is_zig_backend_active(), "expected Zig native backend to link on Windows");
        let displays = enum_displays().unwrap();
        assert!(!displays.is_empty(), "expected at least one display");
        let primary = displays.iter().find(|d| d.primary()).unwrap_or(&displays[0]);
        assert!(primary.pixel_w >= 640 && primary.pixel_h >= 480);
        assert!(primary.dpi_x >= 96 && primary.dpi_y >= 96);

        let mut pool = CapturePool::new().unwrap();
        let f1 = pool.grab(primary.display_id, 640, true, None).unwrap();
        assert_eq!(f1.meta.frame_id, 1);
        assert_eq!(f1.meta.encoded_w, 640);
        assert!(f1.meta.timestamp_ms > 0);
        let buf1 = f1.bgra.expect("requested BGRA copy");
        assert_eq!(buf1.len(), (f1.meta.encoded_w * f1.meta.encoded_h * 4) as usize);
        drop(buf1); // verify Zig free does not crash

        // Second grab reuses pool buffers and computes dirty rects
        let f2 = pool.grab(primary.display_id, 640, false, None).unwrap();
        assert_eq!(f2.meta.frame_id, 2);
        assert!(f2.bgra.is_none());

        // Safe no-op release_all guarantees 0 held inputs
        input_release_all().unwrap();
        assert_eq!(input_held_count(), 0);
    }
}
