//! Opt-in zero-copy in-memory screen capture (ONLY invoked on vision fallback,
//! opaque canvases, explicit `#screen`, or user-enabled Watch Screen mode).
//!
//! Backends:
//! - Windows: Zig native C ABI v1 reusable capture pool (`glide_native::CapturePool`)
//!   with per-monitor DPI awareness (`EnumDisplayMonitors` + `GetDpiForMonitor`),
//!   negative-origin multi-display coordinate transforms, tile dirty-rect diffing,
//!   and stale-frame rejection (`FreshnessGuard`).
//!   DXGI Desktop Duplication and Windows Graphics Capture are tracked as future
//!   benchmarked alternatives (see `docs/glide-skydive-comparison.md`).
//! - macOS: `ScreenCaptureKit` hook (wired through `app/apple/glide_hud.swift`).
//! - Linux: PipeWire / `wlr-screencopy` hook.

use glide_native::{CancelToken, CapturePool, NativeDisplayInfo, NativeRect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    /// BGRA8 or encoded image bytes (in-memory, zero disk I/O).
    pub format: FrameFormat,
    pub bytes: Vec<u8>,
    pub dhash: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameFormat {
    Bgra8,
    Jpeg,
    Png,
    Bmp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureBackendKind {
    ZigReusableGdi,
    RustGdiFallback,
    WindowsGraphicsCapturePlanned,
    DxgiDuplicationPlanned,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub display_id: u64,
    pub origin_x: i32,
    pub origin_y: i32,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub is_primary: bool,
}

impl DisplayInfo {
    pub fn scale_x(&self) -> f64 {
        (self.dpi_x.max(96) as f64) / 96.0
    }

    pub fn scale_y(&self) -> f64 {
        (self.dpi_y.max(96) as f64) / 96.0
    }

    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.origin_x
            && y >= self.origin_y
            && x < self.origin_x + self.pixel_w as i32
            && y < self.origin_y + self.pixel_h as i32
    }
}

impl From<NativeDisplayInfo> for DisplayInfo {
    fn from(d: NativeDisplayInfo) -> Self {
        Self {
            display_id: d.display_id,
            origin_x: d.origin_x,
            origin_y: d.origin_y,
            pixel_w: d.pixel_w.max(1) as u32,
            pixel_h: d.pixel_h.max(1) as u32,
            dpi_x: d.dpi_x.max(96),
            dpi_y: d.dpi_y.max(96),
            is_primary: d.primary(),
        }
    }
}

/// Snapshot of all connected displays supporting negative origins and mixed per-monitor DPI.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DisplayTopology {
    pub displays: Vec<DisplayInfo>,
}

impl DisplayTopology {
    pub fn from_live() -> Result<Self, String> {
        let raw = glide_native::enum_displays().map_err(|e| e.to_string())?;
        Ok(Self {
            displays: raw.into_iter().map(DisplayInfo::from).collect(),
        })
    }

    pub fn from_displays(displays: Vec<DisplayInfo>) -> Self {
        Self { displays }
    }

    pub fn primary(&self) -> Option<&DisplayInfo> {
        self.displays.iter().find(|d| d.is_primary).or_else(|| self.displays.first())
    }

    pub fn display_by_id(&self, id: u64) -> Option<&DisplayInfo> {
        if id == 0 {
            return self.primary();
        }
        self.displays.iter().find(|d| d.display_id == id)
    }

    pub fn display_for_point(&self, x: i32, y: i32) -> Option<&DisplayInfo> {
        self.displays.iter().find(|d| d.contains_point(x, y))
    }

    /// Returns `(min_x, min_y, total_w, total_h)` of the combined virtual desktop.
    pub fn virtual_bounds(&self) -> Option<(i32, i32, i32, i32)> {
        if self.displays.is_empty() {
            return None;
        }
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = i32::MIN;
        let mut max_y = i32::MIN;
        for d in &self.displays {
            min_x = min_x.min(d.origin_x);
            min_y = min_y.min(d.origin_y);
            max_x = max_x.max(d.origin_x + d.pixel_w as i32);
            max_y = max_y.max(d.origin_y + d.pixel_h as i32);
        }
        Some((min_x, min_y, (max_x - min_x).max(1), (max_y - min_y).max(1)))
    }

    /// Translate normalized image coordinates `(0.0..=1.0, 0.0..=1.0)` from a captured display
    /// to physical desktop pixel coordinates (handles negative origins and mixed DPI).
    pub fn image_to_desktop_px(
        &self,
        display_id: u64,
        norm_x: f64,
        norm_y: f64,
    ) -> Result<(i32, i32), String> {
        let disp = self
            .display_by_id(display_id)
            .ok_or_else(|| format!("display {display_id} not found in topology"))?;
        glide_native::image_to_desktop_px(
            norm_x,
            norm_y,
            disp.origin_x,
            disp.origin_y,
            disp.pixel_w,
            disp.pixel_h,
        )
        .map_err(|e| e.to_string())
    }

    /// Translate encoded image pixel coordinates `(img_x, img_y)` within an `(encoded_w, encoded_h)`
    /// frame directly to physical desktop coordinates for that frame's display.
    pub fn frame_pixel_to_desktop_px(
        &self,
        meta: &FrameMetadata,
        img_x: f64,
        img_y: f64,
    ) -> Result<(i32, i32), String> {
        let norm_x = if meta.encoded_w <= 1 {
            0.0
        } else {
            img_x / (meta.encoded_w - 1) as f64
        };
        let norm_y = if meta.encoded_h <= 1 {
            0.0
        } else {
            img_y / (meta.encoded_h - 1) as f64
        };
        glide_native::image_to_desktop_px(
            norm_x,
            norm_y,
            meta.display.origin_x,
            meta.display.origin_y,
            meta.display.pixel_w,
            meta.display.pixel_h,
        )
        .map_err(|e| e.to_string())
    }

    /// Translate physical desktop pixel coordinates to Win32 `SendInput`
    /// `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` `0..=65535` units.
    pub fn desktop_to_vdesk_abs(&self, desktop_x: i32, desktop_y: i32) -> Result<(i32, i32), String> {
        let (vx, vy, vw, vh) = self
            .virtual_bounds()
            .ok_or_else(|| "empty display topology".to_string())?;
        glide_native::desktop_to_vdesk_abs(desktop_x, desktop_y, vx, vy, vw, vh)
            .map_err(|e| e.to_string())
    }
}

/// Complete provenance attached to every captured frame so downstream actions can validate
/// freshness, display geometry, DPI scaling, active foreground window, and dirty regions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameMetadata {
    pub frame_id: u64,
    pub captured_ms: u64,
    pub display: DisplayInfo,
    pub encoded_w: u32,
    pub encoded_h: u32,
    pub dhash: u64,
    pub active_hwnd: usize,
    pub dirty_rects: Vec<NativeRect>,
    pub changed_ratio: f32,
    pub backend: CaptureBackendKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapturedObservation {
    pub meta: FrameMetadata,
    pub frame: Option<CapturedFrame>,
}

/// Policy for rejecting stale frames before executing a desktop action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreshnessPolicy {
    /// Maximum allowed age between frame capture and action dispatch (default 1500 ms).
    pub max_age_ms: u64,
    /// Reject action if foreground HWND changed since the frame was captured.
    pub require_same_hwnd: bool,
    /// Maximum tolerated 64-bit dHash Hamming distance against a quick re-probe (0..=64).
    pub max_dhash_distance: u32,
}

impl Default for FreshnessPolicy {
    fn default() -> Self {
        Self {
            max_age_ms: 1500,
            require_same_hwnd: true,
            max_dhash_distance: 18,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FreshnessVerdict {
    Fresh,
    StaleAge { age_ms: u64, max_age_ms: u64 },
    FocusChanged { expected_hwnd: usize, actual_hwnd: usize },
    VisualDiverged { distance: u32, max_distance: u32 },
}

impl FreshnessVerdict {
    pub fn is_fresh(&self) -> bool {
        matches!(self, Self::Fresh)
    }

    pub fn reason(&self) -> Option<String> {
        match self {
            Self::Fresh => None,
            Self::StaleAge { age_ms, max_age_ms } => {
                Some(format!("Frame stale ({age_ms} ms > {max_age_ms} ms limit)"))
            }
            Self::FocusChanged {
                expected_hwnd,
                actual_hwnd,
            } => Some(format!(
                "Foreground window changed (0x{expected_hwnd:x} -> 0x{actual_hwnd:x})"
            )),
            Self::VisualDiverged {
                distance,
                max_distance,
            } => Some(format!(
                "Screen changed significantly before action (dHash distance {distance} > {max_distance})"
            )),
        }
    }
}

/// Validates that an action planned against `meta` is still valid against live desktop state.
pub struct FreshnessGuard {
    pub policy: FreshnessPolicy,
}

impl Default for FreshnessGuard {
    fn default() -> Self {
        Self::new(FreshnessPolicy::default())
    }
}

impl FreshnessGuard {
    pub fn new(policy: FreshnessPolicy) -> Self {
        Self { policy }
    }

    pub fn validate(
        &self,
        meta: &FrameMetadata,
        now_ms: u64,
        current_hwnd: Option<usize>,
        current_dhash: Option<u64>,
    ) -> FreshnessVerdict {
        let age_ms = now_ms.saturating_sub(meta.captured_ms);
        if age_ms > self.policy.max_age_ms {
            return FreshnessVerdict::StaleAge {
                age_ms,
                max_age_ms: self.policy.max_age_ms,
            };
        }
        if self.policy.require_same_hwnd
            && let Some(cur) = current_hwnd
            && meta.active_hwnd != 0
            && cur != 0
            && cur != meta.active_hwnd
        {
            return FreshnessVerdict::FocusChanged {
                expected_hwnd: meta.active_hwnd,
                actual_hwnd: cur,
            };
        }
        if let Some(cur_hash) = current_dhash {
            let dist = hamming_distance(meta.dhash, cur_hash);
            if dist > self.policy.max_dhash_distance {
                return FreshnessVerdict::VisualDiverged {
                    distance: dist,
                    max_distance: self.policy.max_dhash_distance,
                };
            }
        }
        FreshnessVerdict::Fresh
    }
}

/// Returns the current foreground HWND on Windows (or 0 on non-Windows).
pub fn active_foreground_hwnd() -> usize {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetForegroundWindow() -> *mut c_void;
        }
        unsafe { GetForegroundWindow() as usize }
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

/// Reusable capture session backed by Zig's `CapturePool` (zero per-frame pool realloc).
pub struct ReusableCaptureSession {
    pool: CapturePool,
    topology: DisplayTopology,
}

impl ReusableCaptureSession {
    pub fn new() -> Result<Self, String> {
        let pool = CapturePool::new().map_err(|e| e.to_string())?;
        let topology = DisplayTopology::from_live().unwrap_or_default();
        Ok(Self { pool, topology })
    }

    pub fn refresh_topology(&mut self) -> Result<&DisplayTopology, String> {
        self.topology = DisplayTopology::from_live()?;
        Ok(&self.topology)
    }

    pub fn topology(&self) -> &DisplayTopology {
        &self.topology
    }

    /// Grab a frame from `display_id` (0 = primary). Reuses internal BGRA buffers inside Zig
    /// and returns per-frame metadata, dirty rects, and optionally an in-memory BGRA8 frame.
    pub fn grab(
        &mut self,
        display_id: u64,
        max_width: u32,
        include_pixels: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<CapturedObservation, String> {
        let grabbed = self
            .pool
            .grab(display_id, max_width, include_pixels, cancel)
            .map_err(|e| e.to_string())?;

        let display = self
            .topology
            .display_by_id(grabbed.meta.display_id)
            .copied()
            .unwrap_or(DisplayInfo {
                display_id: grabbed.meta.display_id,
                origin_x: grabbed.meta.origin_x,
                origin_y: grabbed.meta.origin_y,
                pixel_w: grabbed.meta.pixel_w.max(1),
                pixel_h: grabbed.meta.pixel_h.max(1),
                dpi_x: grabbed.meta.dpi_x.max(96),
                dpi_y: grabbed.meta.dpi_y.max(96),
                is_primary: true,
            });

        let meta = FrameMetadata {
            frame_id: grabbed.meta.frame_id,
            captured_ms: grabbed.meta.timestamp_ms,
            display,
            encoded_w: grabbed.meta.encoded_w,
            encoded_h: grabbed.meta.encoded_h,
            dhash: grabbed.meta.dhash,
            active_hwnd: active_foreground_hwnd(),
            dirty_rects: grabbed.dirty_rects,
            changed_ratio: grabbed.meta.changed_ratio,
            backend: if glide_native::is_zig_backend_active() {
                CaptureBackendKind::ZigReusableGdi
            } else {
                CaptureBackendKind::RustGdiFallback
            },
        };

        let frame = grabbed.bgra.map(|buf| CapturedFrame {
            width: meta.encoded_w,
            height: meta.encoded_h,
            format: FrameFormat::Bgra8,
            bytes: buf.to_vec(),
            dhash: meta.dhash,
        });

        Ok(CapturedObservation { meta, frame })
    }
}

/// Computes a fast 64-bit difference hash (dHash) so identical frames are skipped.
pub fn compute_dhash(gray_9x8: &[u8; 72]) -> u64 {
    let mut hash = 0u64;
    let mut bit = 0u32;
    for row in 0..8 {
        for col in 0..8 {
            let a = gray_9x8[row * 9 + col];
            let b = gray_9x8[row * 9 + col + 1];
            if a > b {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// Encodes a fast in-memory 24-bit BMP snapshot of the primary Windows display
/// (zero subprocess spawn, zero disk I/O — `<15 ms`).
#[cfg(target_os = "windows")]
pub fn capture_primary_windows_bmp(max_width: u32) -> Result<CapturedFrame, String> {
    // Fast path: reuse Zig capture pool if linked, then encode BMP24 in-memory.
    if glide_native::is_zig_backend_active()
        && let Ok(mut sess) = ReusableCaptureSession::new()
        && let Ok(obs) = sess.grab(0, max_width, true, None)
        && let Some(bgra) = obs.frame
    {
        return encode_bgra_as_bmp24(&bgra.bytes, bgra.width, bgra.height, bgra.dhash);
    }

    use std::ffi::c_void;

    const SM_CXSCREEN: i32 = 0;
    const SM_CYSCREEN: i32 = 1;
    const SRCCOPY: u32 = 0x00CC_0020;
    const HALFTONE: i32 = 4;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;

    #[repr(C)]
    #[derive(Default)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
        fn CreateCompatibleBitmap(hdc: *mut c_void, w: i32, h: i32) -> *mut c_void;
        fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
        fn DeleteObject(obj: *mut c_void) -> i32;
        fn DeleteDC(hdc: *mut c_void) -> i32;
        fn SetStretchBltMode(hdc: *mut c_void, mode: i32) -> i32;
        fn StretchBlt(
            hdc_dest: *mut c_void, x_dest: i32, y_dest: i32, w_dest: i32, h_dest: i32,
            hdc_src: *mut c_void, x_src: i32, y_src: i32, w_src: i32, h_src: i32, rop: u32,
        ) -> i32;
        fn GetDIBits(
            hdc: *mut c_void, hbm: *mut c_void, start: u32, lines: u32,
            bits: *mut u8, bmi: *mut BitmapInfo, usage: u32,
        ) -> i32;
    }

    unsafe {
        let src_w = GetSystemMetrics(SM_CXSCREEN);
        let src_h = GetSystemMetrics(SM_CYSCREEN);
        if src_w <= 0 || src_h <= 0 {
            return Err("Invalid Windows screen dimensions".into());
        }
        let target_w = max_width.clamp(320, 2560).min(src_w as u32) as i32;
        let target_h = ((src_h as f64 * target_w as f64) / src_w as f64).round().max(1.0) as i32;

        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return Err("GetDC failed".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, target_w, target_h);
        if mem_dc.is_null() || bmp.is_null() {
            if !bmp.is_null() { DeleteObject(bmp); }
            if !mem_dc.is_null() { DeleteDC(mem_dc); }
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err("Failed to allocate compatible bitmap".into());
        }
        let old = SelectObject(mem_dc, bmp);
        SetStretchBltMode(mem_dc, HALFTONE);
        let blt_ok = StretchBlt(mem_dc, 0, 0, target_w, target_h, screen_dc, 0, 0, src_w, src_h, SRCCOPY) != 0;

        let row_stride = ((target_w as usize * 3 + 3) / 4) * 4;
        let img_size = row_stride * target_h as usize;
        let mut bmi = BitmapInfo {
            bmi_header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: target_w,
                bi_height: target_h,
                bi_planes: 1,
                bi_bit_count: 24,
                bi_compression: BI_RGB,
                bi_size_image: img_size as u32,
                ..Default::default()
            },
            bmi_colors: [0],
        };
        let mut pixels = vec![0u8; img_size];
        let lines = if blt_ok {
            GetDIBits(mem_dc, bmp, 0, target_h as u32, pixels.as_mut_ptr(), &mut bmi, DIB_RGB_COLORS)
        } else {
            0
        };

        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);

        if lines == 0 {
            return Err("GetDIBits failed".into());
        }

        let mut gray = [0u8; 72];
        for r in 0..8 {
            let py = ((r * target_h as usize) / 8).min(target_h as usize - 1);
            for c in 0..9 {
                let px = ((c * target_w as usize) / 9).min(target_w as usize - 1);
                let off = py * row_stride + px * 3;
                let b = pixels[off] as u16;
                let g = pixels[off + 1] as u16;
                let rr = pixels[off + 2] as u16;
                gray[r * 9 + c] = ((b + g * 2 + rr) / 4) as u8;
            }
        }
        let dhash = compute_dhash(&gray);

        let file_size = 54 + img_size as u32;
        let mut out = Vec::with_capacity(file_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&target_w.to_le_bytes());
        out.extend_from_slice(&target_h.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(img_size as u32).to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&pixels);

        Ok(CapturedFrame {
            width: target_w as u32,
            height: target_h as u32,
            format: FrameFormat::Bmp,
            bytes: out,
            dhash,
        })
    }
}

/// Convert top-down BGRA32 pixels into a standard bottom-up 24-bit BMP buffer in memory.
pub fn encode_bgra_as_bmp24(bgra: &[u8], w: u32, h: u32, dhash: u64) -> Result<CapturedFrame, String> {
    let width = w as usize;
    let height = h as usize;
    if width == 0 || height == 0 || bgra.len() < width * height * 4 {
        return Err("Invalid BGRA buffer for BMP24 encoding".into());
    }
    let row_stride = ((width * 3 + 3) / 4) * 4;
    let img_size = row_stride * height;
    let file_size = 54 + img_size as u32;
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(img_size as u32).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = row_stride - width * 3;
    let pad_bytes = [0u8; 3];
    for y in (0..height).rev() {
        let row = &bgra[y * width * 4..(y + 1) * width * 4];
        for px in row.chunks_exact(4) {
            out.push(px[0]); // B
            out.push(px[1]); // G
            out.push(px[2]); // R
        }
        if pad > 0 {
            out.extend_from_slice(&pad_bytes[..pad]);
        }
    }

    Ok(CapturedFrame {
        width: w,
        height: h,
        format: FrameFormat::Bmp,
        bytes: out,
        dhash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhash_detects_identical_and_changed_frames() {
        let mut a = [0u8; 72];
        for (i, v) in a.iter_mut().enumerate() {
            *v = (i * 3) as u8;
        }
        let h1 = compute_dhash(&a);
        assert_eq!(hamming_distance(h1, h1), 0);
        let mut b = a;
        b.reverse();
        let h2 = compute_dhash(&b);
        assert!(hamming_distance(h1, h2) > 10);
    }

    #[test]
    fn mixed_dpi_negative_origin_topology_transforms() {
        let left_4k = DisplayInfo {
            display_id: 10,
            origin_x: -3840,
            origin_y: -240,
            pixel_w: 3840,
            pixel_h: 2160,
            dpi_x: 192, // 200% scaling
            dpi_y: 192,
            is_primary: false,
        };
        let primary_1080 = DisplayInfo {
            display_id: 20,
            origin_x: 0,
            origin_y: 0,
            pixel_w: 1920,
            pixel_h: 1080,
            dpi_x: 120, // 125% scaling
            dpi_y: 120,
            is_primary: true,
        };
        let topo = DisplayTopology::from_displays(vec![left_4k, primary_1080]);
        assert_eq!(topo.primary().unwrap().display_id, 20);
        assert!((left_4k.scale_x() - 2.0).abs() < 0.001);
        assert!((primary_1080.scale_x() - 1.25).abs() < 0.001);

        let (lx, ly) = topo.image_to_desktop_px(10, 0.5, 0.5).unwrap();
        assert_eq!(lx, -1920);
        assert_eq!(ly, 840);
        assert_eq!(topo.display_for_point(lx, ly).unwrap().display_id, 10);

        let vb = topo.virtual_bounds().unwrap();
        assert_eq!(vb, (-3840, -240, 5760, 2160));
        let (ax, ay) = topo.desktop_to_vdesk_abs(-3840, -240).unwrap();
        assert_eq!((ax, ay), (0, 0));
    }

    #[test]
    fn freshness_guard_rejects_stale_focus_switch_and_divergence() {
        let guard = FreshnessGuard::new(FreshnessPolicy {
            max_age_ms: 1000,
            require_same_hwnd: true,
            max_dhash_distance: 8,
        });
        let meta = FrameMetadata {
            frame_id: 7,
            captured_ms: 10_000,
            display: DisplayInfo {
                display_id: 1,
                origin_x: 0,
                origin_y: 0,
                pixel_w: 1920,
                pixel_h: 1080,
                dpi_x: 120,
                dpi_y: 120,
                is_primary: true,
            },
            encoded_w: 960,
            encoded_h: 540,
            dhash: 0x0F0F_0F0F_0F0F_0F0F,
            active_hwnd: 0x1234,
            dirty_rects: vec![],
            changed_ratio: 0.0,
            backend: CaptureBackendKind::ZigReusableGdi,
        };

        assert_eq!(guard.validate(&meta, 10_500, Some(0x1234), Some(meta.dhash)), FreshnessVerdict::Fresh);
        assert!(matches!(
            guard.validate(&meta, 11_500, Some(0x1234), Some(meta.dhash)),
            FreshnessVerdict::StaleAge { age_ms: 1500, max_age_ms: 1000 }
        ));
        assert!(matches!(
            guard.validate(&meta, 10_200, Some(0x9999), Some(meta.dhash)),
            FreshnessVerdict::FocusChanged { expected_hwnd: 0x1234, actual_hwnd: 0x9999 }
        ));
        assert!(matches!(
            guard.validate(&meta, 10_200, Some(0x1234), Some(!meta.dhash)),
            FreshnessVerdict::VisualDiverged { distance: 64, max_distance: 8 }
        ));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reusable_capture_session_grabs_and_encodes_bmp() {
        let mut session = ReusableCaptureSession::new().unwrap();
        let obs1 = session.grab(0, 640, true, None).unwrap();
        assert_eq!(obs1.meta.frame_id, 1);
        assert!(obs1.meta.display.pixel_w >= 640);
        let bgra = obs1.frame.expect("pixels requested");
        let bmp = encode_bgra_as_bmp24(&bgra.bytes, bgra.width, bgra.height, bgra.dhash).unwrap();
        assert_eq!(&bmp.bytes[0..2], b"BM");

        let obs2 = session.grab(0, 640, false, None).unwrap();
        assert_eq!(obs2.meta.frame_id, 2);
        assert!(obs2.frame.is_none());
    }
}
