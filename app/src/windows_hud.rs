//! macOS-grade per-pixel-alpha HiDPI Windows floating Glide HUD pill +
//! custom dark frosted menus + hover tooltip + 60 FPS Live Cursor & Action Pill Overlay.
//!
//! Zero `SetWindowRgn` jaggies, zero flat Win32 `EDIT` boxes, zero light-mode popup menus.
//! Everything renders onto premultiplied BGRA32 DIB surfaces pushed via `UpdateLayeredWindow`
//! using analytic SDF geometry and white-on-black luminance coverage text masks.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};

const PILL_W_LOGICAL: i32 = 520;
const PILL_COMPACT_W_LOGICAL: i32 = 204;
const PILL_H_LOGICAL: i32 = 46;
const SHADOW_PAD_LOGICAL: i32 = 18;

const FLAG_VOICE_LIVE: i32 = 1;
const FLAG_BUSY: i32 = 2;
const FLAG_SPEAKING: i32 = 4;
const FLAG_SCREEN_WATCH: i32 = 8;
const FLAG_THINKING: i32 = 16;
const FLAG_MIC_MUTED: i32 = 32;

const BG_TOP_RGB: u32 = 0x2c303a;
const BG_BOT_RGB: u32 = 0x1b1e26;
const MENU_TOP_RGB: u32 = 0x262a34;
const MENU_BOT_RGB: u32 = 0x1a1d25;
const HOVER_RGB: u32 = 0xffffff;
const RIM_TOP_RGB: u32 = 0x868fa3;
const RIM_BOT_RGB: u32 = 0x525867;
const INK_RGB: u32 = 0xf2f4f8;
const MUTED_RGB: u32 = 0x9aa3b2;
const ACCENT_RGB: u32 = 0x4f8cff;
const ACCENT_CYAN_RGB: u32 = 0x38bdf8;
const DANGER_RGB: u32 = 0xff6b6b;

const BTN_NONE: usize = 0;
const BTN_VOICE: usize = 1;
const BTN_MUTE: usize = 2;
const BTN_MODEL: usize = 3;
const BTN_SCREEN: usize = 4;
const BTN_MENU: usize = 5;
const BTN_CLOSE: usize = 6;

const HUD_ANIM_TIMER_ID: usize = 41;
const OVERLAY_TIMER_ID: usize = 77;
const WM_APP_HUD_WAKE: u32 = 0x8000;
const WM_APP_OVERLAY_WAKE: u32 = 0x8001;
const WM_APP_OVERLAY_HIDE: u32 = 0x8002;
const WM_APP_MENU_SHOW: u32 = 0x8003;
const WM_APP_TIP_UPDATE: u32 = 0x8004;

const MENU_KIND_MODEL: usize = 1;
const MENU_KIND_MORE: usize = 2;

const ACTION_COPY: usize = 100;
const ACTION_DICTATION: usize = 101;
const ACTION_TOGGLE_SPACE: usize = 102;
const ACTION_TOGGLE_MUTE: usize = 103;
const ACTION_OPEN_WINDOW: usize = 104;
const ACTION_TOGGLE_SIZE: usize = 105;

#[derive(Clone)]
struct MenuItem {
    id: usize,
    label: String,
    checked: bool,
    separator_before: bool,
}

#[derive(Default)]
struct MenuShared {
    open: bool,
    kind: usize,
    items: Vec<MenuItem>,
    hover_idx: Option<usize>,
    anchor_x: i32,
    anchor_y: i32,
    w: i32,
    h: i32,
    scroll: usize,
    max_visible: usize,
}

#[derive(Default)]
struct HudShared {
    open: bool,
    compact: bool,
    dictating: bool,
    focused: bool,
    status: String,
    transcript: String,
    action_text: String,
    action_until_ms: u64,
    draft: String,
    caret: usize, // char index
    select_all: bool,
    scroll_px: i32,
    flags: i32,
    level: f32,
    models: Vec<String>,
    selected_model: String,
    events: VecDeque<String>,
    space_dot_hex: u32,
    space_label: String,
    hover_btn: usize,
    last_esc_ms: u64,
    dpi: u32,
    phase: f32,
    dragging: bool,
    drag_moved: bool,
    drag_start_sx: i32,
    drag_start_sy: i32,
    drag_win_x: i32,
    drag_win_y: i32,
    tip_text: String,
    tip_cx: i32,
    tip_top_y: i32,
    dirty: bool,
    tip_dirty: bool,
    menu_dirty: bool,
}

#[derive(Clone)]
struct OverlayShared {
    active: bool,
    cur_x: f32,
    cur_y: f32,
    target_x: f32,
    target_y: f32,
    status: String,
    ripple: f32,
    edge_alpha: f32,
    box_rect: Option<(f32, f32, f32, f32, String, bool)>,
    expires_ms: u64,
}

impl Default for OverlayShared {
    fn default() -> Self {
        Self {
            active: false,
            cur_x: 640.0,
            cur_y: 360.0,
            target_x: 640.0,
            target_y: 360.0,
            status: String::new(),
            ripple: 0.0,
            edge_alpha: 0.0,
            box_rect: None,
            expires_ms: 0,
        }
    }
}

struct SurfaceCache {
    w: i32,
    h: i32,
    dc: *mut c_void,
    dib: *mut c_void,
    bits: *mut u8,
    old_bmp: *mut c_void,
    prev_edge_alpha: f32,
    prev_dirty: Option<(i32, i32, i32, i32)>,
}

unsafe impl Send for SurfaceCache {}

impl Default for SurfaceCache {
    fn default() -> Self {
        Self {
            w: 0,
            h: 0,
            dc: std::ptr::null_mut(),
            dib: std::ptr::null_mut(),
            bits: std::ptr::null_mut(),
            old_bmp: std::ptr::null_mut(),
            prev_edge_alpha: -1.0,
            prev_dirty: None,
        }
    }
}

impl SurfaceCache {
    unsafe fn ensure(&mut self, w: i32, h: i32) -> bool {
        unsafe {
            if self.w == w && self.h == h && !self.dib.is_null() && !self.bits.is_null() {
                return true;
            }
            self.release();
            let screen_dc = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen_dc);
            let bmi = BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w,
                bi_height: -h,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            if dib.is_null() || bits.is_null() || dc.is_null() {
                if !dib.is_null() {
                    DeleteObject(dib);
                }
                if !dc.is_null() {
                    DeleteDC(dc);
                }
                return false;
            }
            let old_bmp = SelectObject(dc, dib);
            self.w = w;
            self.h = h;
            self.dc = dc;
            self.dib = dib;
            self.bits = bits as *mut u8;
            self.old_bmp = old_bmp;
            self.prev_edge_alpha = -1.0;
            self.prev_dirty = None;
            true
        }
    }

    unsafe fn release(&mut self) {
        unsafe {
            if !self.dc.is_null() {
                if !self.old_bmp.is_null() {
                    SelectObject(self.dc, self.old_bmp);
                }
                if !self.dib.is_null() {
                    DeleteObject(self.dib);
                }
                DeleteDC(self.dc);
            }
            *self = Self::default();
        }
    }
}

static HUD: OnceLock<Mutex<HudShared>> = OnceLock::new();
static MENU: OnceLock<Mutex<MenuShared>> = OnceLock::new();
static OVERLAY: OnceLock<Mutex<OverlayShared>> = OnceLock::new();
static OVERLAY_CACHE: OnceLock<Mutex<SurfaceCache>> = OnceLock::new();

static THREAD_STARTED: AtomicBool = AtomicBool::new(false);
static DPI: AtomicU32 = AtomicU32::new(96);
static COMPACT: AtomicBool = AtomicBool::new(false);
static HWND_PTR: AtomicUsize = AtomicUsize::new(0);
static MENU_PTR: AtomicUsize = AtomicUsize::new(0);
static TIP_PTR: AtomicUsize = AtomicUsize::new(0);
static OVERLAY_PTR: AtomicUsize = AtomicUsize::new(0);

fn state() -> &'static Mutex<HudShared> {
    HUD.get_or_init(|| {
        Mutex::new(HudShared {
            space_dot_hex: 0x34d399,
            space_label: "Local · Live".into(),
            flags: FLAG_VOICE_LIVE,
            dpi: 96,
            dirty: true,
            ..Default::default()
        })
    })
}

fn menu_state() -> &'static Mutex<MenuShared> {
    MENU.get_or_init(|| Mutex::new(MenuShared::default()))
}

fn overlay() -> &'static Mutex<OverlayShared> {
    OVERLAY.get_or_init(|| Mutex::new(OverlayShared::default()))
}

fn overlay_cache() -> &'static Mutex<SurfaceCache> {
    OVERLAY_CACHE.get_or_init(|| Mutex::new(SurfaceCache::default()))
}

fn current_dpi() -> u32 {
    DPI.load(Ordering::Relaxed).max(96)
}

fn scale_f(logical: f32) -> f32 {
    logical * (current_dpi() as f32 / 96.0)
}

fn scale_px(logical: i32) -> i32 {
    scale_f(logical as f32).round() as i32
}

pub fn push_event(ev: Value) {
    if let Ok(mut s) = state().lock() {
        s.events.push_back(ev.to_string());
    }
}

pub fn poll_event() -> Option<String> {
    state().lock().ok()?.events.pop_front()
}

pub fn is_open() -> bool {
    state().lock().map(|s| s.open).unwrap_or(false)
}

pub fn set_space(label: &str, dot_hex: u32) {
    if let Ok(mut s) = state().lock() {
        s.space_label = label.to_string();
        s.space_dot_hex = dot_hex;
        s.dirty = true;
    }
    wake_hud();
}

pub fn show(models_json: &str, selected: &str) {
    if let Ok(mut s) = state().lock() {
        s.open = true;
        s.focused = true;
        s.selected_model = selected.to_string();
        s.dirty = true;
        if let Ok(v) = serde_json::from_str::<Value>(models_json)
            && let Some(arr) = v["models"].as_array()
        {
            s.models = arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        }
    }
    ensure_window_thread();
    unsafe {
        let hwnd = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
            PostMessageW(hwnd, WM_APP_HUD_WAKE, 0, 0);
        }
    }
}

pub fn hide() {
    if let Ok(mut s) = state().lock() {
        s.open = false;
        s.focused = false;
        s.hover_btn = BTN_NONE;
        s.tip_text.clear();
        s.tip_dirty = true;
        s.dirty = true;
    }
    hide_menu();
    overlay_clear();
    unsafe {
        let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !tip.is_null() {
            ShowWindow(tip, SW_HIDE);
        }
        let hwnd = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn set_state(status: &str, transcript: &str, flags: i32, level: f32) {
    let changed = if let Ok(mut s) = state().lock() {
        let muted = (flags & FLAG_MIC_MUTED) != 0;
        let clean_transcript = if muted { "" } else { transcript };
        let c = s.status != status
            || s.transcript != clean_transcript
            || s.flags != flags
            || (s.level - level).abs() > 0.04;
        s.status = status.to_string();
        s.transcript = clean_transcript.to_string();
        s.flags = flags;
        s.level = level;
        if c {
            s.dirty = true;
        }
        c
    } else {
        false
    };
    if changed {
        wake_hud();
    }
}

/// Animate the 60 FPS click-through live cursor follower + short action status pill.
pub fn overlay_action(
    x_norm_or_px: Option<f64>,
    y_norm_or_px: Option<f64>,
    w_norm_or_px: Option<f64>,
    h_norm_or_px: Option<f64>,
    short_text: &str,
    is_circle: bool,
) {
    ensure_window_thread();
    let short: String = short_text.chars().take(34).collect();
    if let Ok(mut s) = state().lock() {
        s.action_text = short.clone();
        s.action_until_ms = now_ms() + 2600;
        s.dirty = true;
    }
    wake_hud();
    unsafe {
        let sw = GetSystemMetrics(0).max(1) as f64;
        let sh = GetSystemMetrics(1).max(1) as f64;
        let mut pt = Point::default();
        GetCursorPos(&mut pt);
        let to_px = |v: f64, dim: f64| -> f32 {
            if (0.0..=1.0).contains(&v) { (v * dim) as f32 } else { v as f32 }
        };
        let tx = x_norm_or_px.map(|v| to_px(v, sw)).unwrap_or(pt.x as f32);
        let ty = y_norm_or_px.map(|v| to_px(v, sh)).unwrap_or(pt.y as f32);
        let box_rect = match (w_norm_or_px, h_norm_or_px) {
            (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Some((
                tx,
                ty,
                to_px(w, sw).max(28.0),
                to_px(h, sh).max(28.0),
                short.clone(),
                is_circle,
            )),
            _ if is_circle => Some((tx, ty, 44.0, 44.0, short.clone(), true)),
            _ => None,
        };
        if let Ok(mut ov) = overlay().lock() {
            if !ov.active {
                ov.cur_x = pt.x as f32;
                ov.cur_y = pt.y as f32;
            }
            ov.active = true;
            ov.target_x = tx;
            ov.target_y = ty;
            ov.status = short;
            ov.ripple = 1.0;
            ov.edge_alpha = 1.0;
            ov.box_rect = box_rect;
            ov.expires_ms = now_ms() + 2800;
        }
        let ov_hwnd = OVERLAY_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !ov_hwnd.is_null() {
            PostMessageW(ov_hwnd, WM_APP_OVERLAY_WAKE, 0, 0);
        }
    }
}

/// Show a compact floating NoticePill toast directly above the Glide HUD bar
/// (auto-dismissed after 3.5 s) without altering the dark frosted capsule geometry.
pub fn show_notice(text: &str, is_warn: bool) {
    let clean: String = text.trim().chars().take(64).collect();
    if clean.is_empty() {
        return;
    }
    let display = if is_warn {
        format!("! {clean}")
    } else {
        clean
    };
    let mut hud_rect = Rect::default();
    let has_hud = unsafe {
        let hwnd = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
        !hwnd.is_null() && GetWindowRect(hwnd, &mut hud_rect) != 0
    };
    if let Ok(mut s) = state().lock() {
        s.action_text = display.chars().take(34).collect();
        s.action_until_ms = now_ms() + 3500;
        if has_hud {
            s.tip_text = display;
            s.tip_cx = (hud_rect.left + hud_rect.right) / 2;
            s.tip_top_y = hud_rect.top + scale_px(SHADOW_PAD_LOGICAL);
            s.tip_dirty = true;
        }
        s.dirty = true;
    }
    wake_hud();
    if has_hud {
        unsafe {
            let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
            if !tip.is_null() {
                PostMessageW(tip, WM_APP_TIP_UPDATE, 0, 0);
            }
        }
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(3500));
            let should_clear = state()
                .lock()
                .map(|s| s.hover_btn == BTN_NONE && now_ms() >= s.action_until_ms)
                .unwrap_or(false);
            if should_clear {
                if let Ok(mut s) = state().lock() {
                    s.tip_text.clear();
                    s.tip_dirty = true;
                }
                unsafe {
                    let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
                    if !tip.is_null() {
                        PostMessageW(tip, WM_APP_TIP_UPDATE, 0, 0);
                    }
                }
            }
        });
    }
}

pub fn overlay_clear() {
    if let Ok(mut s) = state().lock() {
        s.action_text.clear();
        s.action_until_ms = 0;
        s.dirty = true;
    }
    if let Ok(mut ov) = overlay().lock() {
        ov.active = false;
        ov.box_rect = None;
        ov.edge_alpha = 0.0;
        ov.ripple = 0.0;
    }
    unsafe {
        let ov_hwnd = OVERLAY_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !ov_hwnd.is_null() {
            PostMessageW(ov_hwnd, WM_APP_OVERLAY_HIDE, 0, 0);
        }
    }
    wake_hud();
}

pub fn screen_context() -> String {
    let mask = glide_perception::SensitiveWindowMask::default();
    let snap = glide_perception::snapshot_active_window(
        1,
        now_ms(),
        glide_core::SpaceId::default(),
        glide_core::ControlMode::Live,
        &mask,
    );
    snap.format_prompt()
}

pub fn exec_action(json_str: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(json_str) else { return false };
    let op = v["op"].as_str().unwrap_or("");
    let label = match op {
        "click" => "Clicking",
        "double_click" => "Double-clicking",
        "right_click" => "Right-clicking",
        "move" => "Moving cursor",
        "drag" => "Dragging",
        "type" => "Typing…",
        "key" => "Pressing key",
        "scroll" => "Scrolling",
        "open_app" => "Opening app",
        "open_url" => "Opening URL",
        "press" => "Pressing element",
        "set_value" => "Updating field",
        "annotate" | "callout" | "highlight" | "point" => v["text"].as_str().unwrap_or("Look here"),
        _ => "Glide working…",
    };
    let x = v["x"].as_f64();
    let y = v["y"].as_f64();
    let w = v["w"].as_f64().or_else(|| v["width"].as_f64());
    let h = v["h"].as_f64().or_else(|| v["height"].as_f64());
    let is_circle = v["kind"].as_str() == Some("circle") || op == "point";
    overlay_action(x, y, w, h, label, is_circle);

    match op {
        "click" | "double_click" | "right_click" => {
            let nx = x.unwrap_or(0.5).clamp(0.0, 1.0);
            let ny = y.unwrap_or(0.5).clamp(0.0, 1.0);
            unsafe {
                let sw = GetSystemMetrics(0).max(1) as f64;
                let sh = GetSystemMetrics(1).max(1) as f64;
                let px = (nx * sw).round() as i32;
                let py = (ny * sh).round() as i32;
                glide_control::windows_click_px(px, py, op == "right_click", op == "double_click").is_ok()
            }
        }
        "annotate" | "activity" | "callout" | "highlight" | "point" => true,
        _ => {
            let res = crate::computer::run(op, &v);
            res["ok"].as_bool().unwrap_or(false)
        }
    }
}

fn wake_hud() {
    unsafe {
        let hwnd = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !hwnd.is_null() {
            PostMessageW(hwnd, WM_APP_HUD_WAKE, 0, 0);
        }
    }
}

fn hide_menu() {
    if let Ok(mut m) = menu_state().lock() {
        m.open = false;
        m.hover_idx = None;
    }
    unsafe {
        let menu = MENU_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !menu.is_null() {
            ShowWindow(menu, SW_HIDE);
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

fn char_to_byte(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(s.len())
}

fn pill_dims() -> (i32, i32, i32, i32) {
    let compact = COMPACT.load(Ordering::Relaxed);
    let pad = scale_px(SHADOW_PAD_LOGICAL);
    let pw = scale_px(if compact { PILL_COMPACT_W_LOGICAL } else { PILL_W_LOGICAL });
    let ph = scale_px(PILL_H_LOGICAL);
    (pw, ph, pad, pw + pad * 2)
}

fn win_size() -> (i32, i32) {
    let (_pw, ph, pad, total_w) = pill_dims();
    (total_w, ph + pad * 2)
}

/// Button centers in *pill-local* pixel coordinates (without shadow pad).
fn button_centers_pill(pw: i32, ph: i32, compact: bool) -> [(usize, i32, i32); 6] {
    let cy = ph / 2;
    if compact {
        [
            (BTN_VOICE, scale_px(26), cy),
            (BTN_MUTE, pw - scale_px(138), cy),
            (BTN_MODEL, pw - scale_px(108), cy),
            (BTN_SCREEN, pw - scale_px(78), cy),
            (BTN_MENU, pw - scale_px(48), cy),
            (BTN_CLOSE, pw - scale_px(22), cy),
        ]
    } else {
        [
            (BTN_VOICE, scale_px(26), cy),
            (BTN_MUTE, pw - scale_px(138), cy),
            (BTN_MODEL, pw - scale_px(108), cy),
            (BTN_SCREEN, pw - scale_px(78), cy),
            (BTN_MENU, pw - scale_px(48), cy),
            (BTN_CLOSE, pw - scale_px(22), cy),
        ]
    }
}

fn hit_test_pill(wx: i32, wy: i32) -> (bool, usize, bool) {
    let (pw, ph, pad, _) = pill_dims();
    let compact = COMPACT.load(Ordering::Relaxed);
    let px = wx - pad;
    let py = wy - pad;
    let r = ph as f32 * 0.5;
    let cx = px as f32 - pw as f32 * 0.5;
    let cy = py as f32 - r;
    let dx = cx.abs() - (pw as f32 * 0.5 - r);
    let dy = cy.abs();
    let dist = dx.max(0.0).hypot(dy) + dx.min(0.0) - r;
    if dist > 2.0 {
        return (false, BTN_NONE, false);
    }
    let btn_r = scale_px(14);
    let btn_r2 = btn_r * btn_r;
    for (id, bx, by) in button_centers_pill(pw, ph, compact) {
        let ddx = px - bx;
        let ddy = py - by;
        if ddx * ddx + ddy * ddy <= btn_r2 {
            return (true, id, false);
        }
    }
    let in_text = !compact && px >= scale_px(44) && px <= pw - scale_px(154);
    (true, BTN_NONE, in_text)
}

fn tooltip_for_btn(btn: usize, flags: i32, selected_model: &str) -> String {
    match btn {
        BTN_VOICE => if (flags & FLAG_VOICE_LIVE) != 0 { "Pause Glide" } else { "Resume Glide" }.into(),
        BTN_MUTE => if (flags & FLAG_MIC_MUTED) != 0 { "Unmute mic (Ctrl+M)" } else { "Mute mic (Ctrl+M)" }.into(),
        BTN_MODEL => {
            let short = selected_model
                .split(" · ")
                .next()
                .unwrap_or("Model")
                .chars()
                .take(26)
                .collect::<String>();
            if short.is_empty() { "Choose model".into() } else { format!("Model · {short}") }
        }
        BTN_SCREEN => if (flags & FLAG_SCREEN_WATCH) != 0 { "Stop watching screen" } else { "Watch screen" }.into(),
        BTN_MENU => "More".into(),
        BTN_CLOSE => if (flags & FLAG_BUSY) != 0 || (flags & FLAG_SPEAKING) != 0 { "Stop" } else { "Close" }.into(),
        _ => String::new(),
    }
}

fn toggle_compact(hwnd: *mut c_void) {
    let (_old_w, _old_h) = win_size();
    if let Ok(mut s) = state().lock() {
        s.compact = !s.compact;
        COMPACT.store(s.compact, Ordering::Relaxed);
        s.hover_btn = BTN_NONE;
        s.tip_text.clear();
        s.tip_dirty = true;
        s.dirty = true;
    }
    let (new_w, new_h) = win_size();
    unsafe {
        let mut r = Rect::default();
        GetWindowRect(hwnd, &mut r);
        let mid_x = (r.left + r.right) / 2;
        let new_x = (mid_x - new_w / 2).max(0);
        SetWindowPos(hwnd, std::ptr::null_mut(), new_x, r.top, new_w, new_h, SWP_NOZORDER | SWP_NOACTIVATE);
        render_hud_frame(hwnd);
    }
}

fn submit_draft() {
    let text = {
        let Ok(mut s) = state().lock() else { return };
        let t = s.draft.trim().to_string();
        if t.is_empty() {
            return;
        }
        s.draft.clear();
        s.caret = 0;
        s.select_all = false;
        s.scroll_px = 0;
        s.dirty = true;
        t
    };
    push_event(json!({ "type": "submit", "text": text }));
    wake_hud();
}

fn copy_text_to_clipboard() {
    let text = state()
        .lock()
        .map(|s| {
            if !s.draft.is_empty() {
                s.draft.clone()
            } else {
                s.transcript.clone()
            }
        })
        .unwrap_or_default();
    if !text.is_empty() {
        let _ = crate::computer::run("clipboard_set", &json!({ "text": text }));
    }
}

fn paste_from_clipboard() {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let mut pasted = String::new();
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 2048 {
                    len += 1;
                }
                pasted = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        let cleaned: String = pasted.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        if !cleaned.is_empty()
            && let Ok(mut s) = state().lock()
        {
            if s.select_all {
                s.draft.clear();
                s.caret = 0;
                s.select_all = false;
            }
            let b = char_to_byte(&s.draft, s.caret);
            s.draft.insert_str(b, &cleaned);
            s.caret += char_len(&cleaned);
            s.dirty = true;
        }
    }
}

fn open_custom_menu(kind: usize, btn_id: usize) {
    let hwnd = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
    if hwnd.is_null() {
        return;
    }
    let (items, anchor_x, anchor_y) = {
        let Ok(s) = state().lock() else { return };
        let (pw, ph, pad, _) = pill_dims();
        let mut wr = Rect::default();
        unsafe { GetWindowRect(hwnd, &mut wr) };
        let bx = button_centers_pill(pw, ph, s.compact)
            .into_iter()
            .find(|(id, _, _)| *id == btn_id)
            .map(|(_, x, _)| wr.left + pad + x)
            .unwrap_or((wr.left + wr.right) / 2);
        let by = wr.top + pad - scale_px(6);

        let list = if kind == MENU_KIND_MODEL {
            if s.models.is_empty() {
                vec![MenuItem {
                    id: 1000,
                    label: "Active model · Instant".into(),
                    checked: true,
                    separator_before: false,
                }]
            } else {
                s.models
                    .iter()
                    .enumerate()
                    .map(|(i, m)| MenuItem {
                        id: 1000 + i,
                        label: m.clone(),
                        checked: *m == s.selected_model,
                        separator_before: false,
                    })
                    .collect()
            }
        } else {
            let muted = (s.flags & FLAG_MIC_MUTED) != 0;
            let has_copy = !s.draft.is_empty() || !s.transcript.is_empty();
            let mut v = vec![
                MenuItem {
                    id: ACTION_TOGGLE_MUTE,
                    label: if muted { "Unmute mic".into() } else { "Mute mic".into() },
                    checked: muted,
                    separator_before: false,
                },
                MenuItem {
                    id: ACTION_TOGGLE_SPACE,
                    label: format!("Space: {}", s.space_label),
                    checked: false,
                    separator_before: false,
                },
                MenuItem {
                    id: ACTION_DICTATION,
                    label: "Dictation".into(),
                    checked: s.dictating,
                    separator_before: true,
                },
            ];
            if has_copy {
                v.push(MenuItem {
                    id: ACTION_COPY,
                    label: "Copy".into(),
                    checked: false,
                    separator_before: false,
                });
            }
            v.push(MenuItem {
                id: ACTION_OPEN_WINDOW,
                label: "Open Glide window".into(),
                checked: false,
                separator_before: true,
            });
            v.push(MenuItem {
                id: ACTION_TOGGLE_SIZE,
                label: if s.compact { "Expand bar".into() } else { "Collapse bar".into() },
                checked: false,
                separator_before: false,
            });
            v
        };
        (list, bx, by)
    };

    let row_h = scale_px(30);
    let sep_h = scale_px(9);
    let pad_m = scale_px(14);
    let inner_pad = scale_px(6);
    let max_vis = 12usize.min(items.len().max(1));
    let mut max_lbl_chars = 16usize;
    for it in &items {
        max_lbl_chars = max_lbl_chars.max(char_len(&it.label));
    }
    let menu_w_logical = ((max_lbl_chars as i32 * 7 + 56).clamp(200, 320)) + SHADOW_PAD_LOGICAL * 2;
    let menu_w = scale_px(menu_w_logical);
    let mut content_h = inner_pad * 2;
    for (idx, it) in items.iter().take(max_vis).enumerate() {
        if it.separator_before && idx > 0 {
            content_h += sep_h;
        }
        content_h += row_h;
    }
    let menu_h = content_h + pad_m * 2;

    if let Ok(mut m) = menu_state().lock() {
        // Toggle off if clicking same open menu button
        if m.open && m.kind == kind {
            drop(m);
            hide_menu();
            return;
        }
        m.open = true;
        m.kind = kind;
        m.items = items;
        m.hover_idx = None;
        m.anchor_x = anchor_x;
        m.anchor_y = anchor_y;
        m.w = menu_w;
        m.h = menu_h;
        m.scroll = 0;
        m.max_visible = max_vis;
    }
    unsafe {
        let menu_hwnd = MENU_PTR.load(Ordering::Relaxed) as *mut c_void;
        if !menu_hwnd.is_null() {
            PostMessageW(menu_hwnd, WM_APP_MENU_SHOW, 0, 0);
        }
    }
}

fn ensure_window_thread() {
    if THREAD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("vouy-glide-hud-win".into())
        .spawn(run_win_hud_loop)
        .ok();
}

// ---------- Subpixel Anti-Aliased Software Canvas (Premultiplied BGRA32) ----------

struct Canvas {
    w: i32,
    h: i32,
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            px: vec![0u8; (w.max(1) * h.max(1) * 4) as usize],
        }
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, rgb: u32, alpha: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || alpha <= 0.001 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        let sr = ((rgb >> 16) & 0xff) as f32;
        let sg = ((rgb >> 8) & 0xff) as f32;
        let sb = (rgb & 0xff) as f32;
        let idx = ((y * self.w + x) * 4) as usize;
        let inv = 1.0 - a;
        let out_b = sb * a + self.px[idx] as f32 * inv;
        let out_g = sg * a + self.px[idx + 1] as f32 * inv;
        let out_r = sr * a + self.px[idx + 2] as f32 * inv;
        let out_a = a + (self.px[idx + 3] as f32 / 255.0) * inv;
        self.px[idx] = out_b.clamp(0.0, 255.0) as u8;
        self.px[idx + 1] = out_g.clamp(0.0, 255.0) as u8;
        self.px[idx + 2] = out_r.clamp(0.0, 255.0) as u8;
        self.px[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
    }

    /// Blend premultiplied BGRA directly onto an existing raw buffer slice (for cached overlay).
    #[inline]
    fn blend_raw(buf: &mut [u8], stride_w: i32, h: i32, x: i32, y: i32, rgb: u32, alpha: f32) {
        if x < 0 || y < 0 || x >= stride_w || y >= h || alpha <= 0.001 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        let sr = ((rgb >> 16) & 0xff) as f32;
        let sg = ((rgb >> 8) & 0xff) as f32;
        let sb = (rgb & 0xff) as f32;
        let idx = ((y * stride_w + x) * 4) as usize;
        let inv = 1.0 - a;
        buf[idx] = (sb * a + buf[idx] as f32 * inv).clamp(0.0, 255.0) as u8;
        buf[idx + 1] = (sg * a + buf[idx + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
        buf[idx + 2] = (sr * a + buf[idx + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
        let out_a = a + (buf[idx + 3] as f32 / 255.0) * inv;
        buf[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
    }

    fn draw_round_shadow(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, spread: f32, max_alpha: f32) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);
        let min_x = (x0 - spread).floor().max(0.0) as i32;
        let max_x = (x1 + spread).ceil().min((self.w - 1) as f32) as i32;
        let min_y = (y0 - spread).floor().max(0.0) as i32;
        let max_y = (y1 + spread).ceil().min((self.h - 1) as f32) as i32;
        let inv_s = 1.0 / spread.max(1.0);
        for y in min_y..=max_y {
            let py = (y as f32 + 0.5 - cy).abs() - (hh - r);
            for x in min_x..=max_x {
                let px = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let dist = px.max(0.0).hypot(py.max(0.0)) + px.max(py).min(0.0) - r;
                if dist > -1.0 && dist < spread {
                    let t = (1.0 - (dist / spread).clamp(0.0, 1.0)).max(0.0);
                    let a = t * t * (1.0 + 0.3 * inv_s.min(1.0)) * max_alpha;
                    self.blend_pixel(x, y, 0x05070b, a.min(max_alpha));
                }
            }
        }
    }

    fn fill_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, rgb_top: u32, rgb_bot: u32, a_top: f32, a_bot: f32) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);
        let min_x = (x0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(self.w - 1);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_y = (y1.ceil() as i32 + 1).min(self.h - 1);
        let inv_h = 1.0 / (y1 - y0).max(1.0);
        for y in min_y..=max_y {
            let t = ((y as f32 - y0) * inv_h).clamp(0.0, 1.0);
            let rgb = lerp_rgb(rgb_top, rgb_bot, t);
            let alpha = a_top * (1.0 - t) + a_bot * t;
            let py = (y as f32 + 0.5 - cy).abs() - (hh - r);
            for x in min_x..=max_x {
                let px = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let dist = px.max(0.0).hypot(py.max(0.0)) + px.max(py).min(0.0) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    /// Soft inner frosted blue ambient sheen along the bottom inside of the capsule pill.
    fn fill_capsule_bottom_glow(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, glow_cx: f32, intensity: f32) {
        if intensity <= 0.005 {
            return;
        }
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);
        let pill_w = (x1 - x0).max(1.0);
        let pill_h = (y1 - y0).max(1.0);
        let min_x = x0.floor().max(0.0) as i32;
        let max_x = x1.ceil().min((self.w - 1) as f32) as i32;
        let min_y = (y0 + pill_h * 0.18).floor().max(0.0) as i32;
        let max_y = y1.ceil().min((self.h - 1) as f32) as i32;
        for y in min_y..=max_y {
            let fy = y as f32 + 0.5;
            let vert = ((fy - y0) / pill_h).clamp(0.0, 1.0);
            let v_pow = (vert * vert).clamp(0.0, 1.0);
            let py = (fy - cy).abs() - (hh - r);
            for x in min_x..=max_x {
                let fx = x as f32 + 0.5;
                let px = (fx - cx).abs() - (hw - r);
                let dist = px.max(0.0).hypot(py.max(0.0)) + px.max(py).min(0.0) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let dx = (fx - glow_cx) / (pill_w * 0.62);
                    let horiz = (1.0 - dx * dx).clamp(0.0, 1.0);
                    let t_col = (0.5 + dx * 0.45).clamp(0.0, 1.0);
                    let rgb = lerp_rgb(ACCENT_RGB, ACCENT_CYAN_RGB, t_col);
                    self.blend_pixel(x, y, rgb, cov * v_pow * horiz * intensity);
                }
            }
        }
    }

    fn stroke_round_rect_grad(
        &mut self,
        x0: f32, y0: f32, x1: f32, y1: f32,
        radius: f32, thickness: f32,
        rgb_top: u32, rgb_bot: u32,
        a_top: f32, a_bot: f32,
    ) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let r = radius.min(hw).min(hh);
        let half_t = thickness * 0.5;
        let min_x = (x0.floor() as i32 - 2).max(0);
        let max_x = (x1.ceil() as i32 + 2).min(self.w - 1);
        let min_y = (y0.floor() as i32 - 2).max(0);
        let max_y = (y1.ceil() as i32 + 2).min(self.h - 1);
        let inv_h = 1.0 / (y1 - y0).max(1.0);
        for y in min_y..=max_y {
            let t = ((y as f32 - y0) * inv_h).clamp(0.0, 1.0);
            let rgb = lerp_rgb(rgb_top, rgb_bot, t);
            let alpha = a_top * (1.0 - t) + a_bot * t;
            let py = (y as f32 + 0.5 - cy).abs() - (hh - r);
            for x in min_x..=max_x {
                let px = (x as f32 + 0.5 - cx).abs() - (hw - r);
                let dist = px.max(0.0).hypot(py.max(0.0)) + px.max(py).min(0.0) - r;
                let edge = dist.abs() - half_t;
                let cov = (0.5 - edge).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    fn stroke_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32, thickness: f32, rgb: u32, alpha: f32) {
        self.stroke_round_rect_grad(x0, y0, x1, y1, radius, thickness, rgb, rgb, alpha, alpha);
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, rgb: u32, alpha: f32) {
        let min_x = ((cx - r - 1.5).floor() as i32).max(0);
        let max_x = ((cx + r + 1.5).ceil() as i32).min(self.w - 1);
        let min_y = ((cy - r - 1.5).floor() as i32).max(0);
        let max_y = ((cy + r + 1.5).ceil() as i32).min(self.h - 1);
        for y in min_y..=max_y {
            let dy = y as f32 + 0.5 - cy;
            for x in min_x..=max_x {
                let dx = x as f32 + 0.5 - cx;
                let dist = dx.hypot(dy) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, rgb: u32, alpha: f32) {
        let half_t = thickness * 0.5;
        let pad = r + half_t + 1.5;
        let min_x = ((cx - pad).floor() as i32).max(0);
        let max_x = ((cx + pad).ceil() as i32).min(self.w - 1);
        let min_y = ((cy - pad).floor() as i32).max(0);
        let max_y = ((cy + pad).ceil() as i32).min(self.h - 1);
        for y in min_y..=max_y {
            let dy = y as f32 + 0.5 - cy;
            for x in min_x..=max_x {
                let dx = x as f32 + 0.5 - cx;
                let dist = (dx.hypot(dy) - r).abs() - half_t;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    fn stroke_arc_bottom(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, rgb: u32, alpha: f32) {
        let half_t = thickness * 0.5;
        let pad = r + half_t + 1.5;
        let min_x = ((cx - pad).floor() as i32).max(0);
        let max_x = ((cx + pad).ceil() as i32).min(self.w - 1);
        let min_y = (cy.floor() as i32).max(0);
        let max_y = ((cy + pad).ceil() as i32).min(self.h - 1);
        for y in min_y..=max_y {
            let dy = y as f32 + 0.5 - cy;
            for x in min_x..=max_x {
                let dx = x as f32 + 0.5 - cx;
                let dist = (dx.hypot(dy) - r).abs() - half_t;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    fn draw_segment(&mut self, ax: f32, ay: f32, bx: f32, by: f32, thickness: f32, rgb: u32, alpha: f32) {
        let half_t = thickness * 0.5;
        let min_x = (ax.min(bx) - half_t - 1.5).floor().max(0.0) as i32;
        let max_x = (ax.max(bx) + half_t + 1.5).ceil().min((self.w - 1) as f32) as i32;
        let min_y = (ay.min(by) - half_t - 1.5).floor().max(0.0) as i32;
        let max_y = (ay.max(by) + half_t + 1.5).ceil().min((self.h - 1) as f32) as i32;
        let vx = bx - ax;
        let vy = by - ay;
        let len2 = (vx * vx + vy * vy).max(1e-5);
        for y in min_y..=max_y {
            let py = y as f32 + 0.5 - ay;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5 - ax;
                let t = ((px * vx + py * vy) / len2).clamp(0.0, 1.0);
                let dist = (px - vx * t).hypot(py - vy * t) - half_t;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, rgb, cov * alpha);
                }
            }
        }
    }

    fn fill_triangle(&mut self, ax: f32, ay: f32, bx: f32, by: f32, cx: f32, cy: f32, rgb: u32, alpha: f32) {
        let min_x = ax.min(bx).min(cx).floor().max(0.0) as i32;
        let max_x = ax.max(bx).max(cx).ceil().min((self.w - 1) as f32) as i32;
        let min_y = ay.min(by).min(cy).floor().max(0.0) as i32;
        let max_y = ay.max(by).max(cy).ceil().min((self.h - 1) as f32) as i32;
        let edge = |px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32| {
            (px - x1) * (y2 - y1) - (py - y1) * (x2 - x1)
        };
        let area = edge(cx, cy, ax, ay, bx, by);
        if area.abs() < 1e-4 {
            return;
        }
        let sign = if area > 0.0 { 1.0 } else { -1.0 };
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                // 2x2 supersampling for silky crisp edges
                let mut hit = 0.0;
                for sy in [0.25, 0.75] {
                    for sx in [0.25, 0.75] {
                        let px = x as f32 + sx;
                        let py = y as f32 + sy;
                        if edge(px, py, ax, ay, bx, by) * sign >= 0.0
                            && edge(px, py, bx, by, cx, cy) * sign >= 0.0
                            && edge(px, py, cx, cy, ax, ay) * sign >= 0.0
                        {
                            hit += 0.25;
                        }
                    }
                }
                if hit > 0.0 {
                    self.blend_pixel(x, y, rgb, hit * alpha);
                }
            }
        }
    }
}

fn lerp_rgb(a: u32, b: u32, t: f32) -> u32 {
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    let r = (ch(a, 16) * (1.0 - t) + ch(b, 16) * t).round() as u32;
    let g = (ch(a, 8) * (1.0 - t) + ch(b, 8) * t).round() as u32;
    let bl = (ch(a, 0) * (1.0 - t) + ch(b, 0) * t).round() as u32;
    (r << 16) | (g << 8) | bl
}

/// Pure white-on-black coverage-mask text measurement & premultiplied-alpha blitting.
/// Guarantees razor-sharp, halo-free typography over translucent glass & gradients.
unsafe fn measure_text_px(text: &str, font_px: i32, weight: i32) -> (i32, i32) {
    if text.is_empty() {
        return (0, font_px.abs().max(12));
    }
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen_dc);
        let font_name = to_wide("Segoe UI");
        let font = CreateFontW(-font_px.abs(), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, font_name.as_ptr());
        let old_font = SelectObject(dc, font);
        let tw = to_wide(text);
        let mut sz = Size { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, tw.as_ptr(), (tw.len() - 1) as i32, &mut sz);
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        (sz.cx, sz.cy)
    }
}

unsafe fn draw_text_aa(
    dst: &mut Canvas,
    text: &str,
    x: i32,
    y_center: i32,
    max_w: i32,
    font_px: i32,
    weight: i32,
    rgb: u32,
    alpha: f32,
    x_offset: i32,
) -> i32 {
    if text.is_empty() || max_w <= 2 || alpha <= 0.005 {
        return 0;
    }
    unsafe {
        let tw = to_wide(text);
        let char_count = (tw.len() - 1) as i32;
        if char_count <= 0 {
            return 0;
        }
        let screen_dc = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen_dc);
        let font_name = to_wide("Segoe UI");
        let font = CreateFontW(-font_px.abs(), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, font_name.as_ptr());
        let old_font = SelectObject(dc, font);
        let mut sz = Size { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, tw.as_ptr(), char_count, &mut sz);
        let bw = max_w.clamp(1, dst.w);
        let bh = (sz.cy + 6).clamp(8, dst.h);
        let bmi = BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: bw,
            bi_height: -bh,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            let old_bmp = SelectObject(dc, dib);
            let slice = std::slice::from_raw_parts_mut(bits as *mut u8, (bw * bh * 4) as usize);
            slice.fill(0);
            SetBkMode(dc, 1); // TRANSPARENT
            SetTextColor(dc, 0x00ff_ffff);
            let mut tr = Rect {
                left: -x_offset,
                top: 0,
                right: bw + sz.cx + 8,
                bottom: bh,
            };
            DrawTextW(dc, tw.as_ptr(), char_count, &mut tr, 0x0000_0020 | 0x0000_0004 | 0x0000_0800);
            let dy0 = y_center - bh / 2;
            for yy in 0..bh {
                let row = (yy * bw * 4) as usize;
                let dy = dy0 + yy;
                for xx in 0..bw {
                    let i = row + (xx * 4) as usize;
                    let cov = slice[i].max(slice[i + 1]).max(slice[i + 2]);
                    if cov > 0 {
                        dst.blend_pixel(x + xx, dy, rgb, (cov as f32 / 255.0) * alpha);
                    }
                }
            }
            SelectObject(dc, old_bmp);
            DeleteObject(dib);
        }
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        sz.cx
    }
}

unsafe fn draw_text_aa_raw(
    buf: &mut [u8],
    stride_w: i32,
    buf_h: i32,
    text: &str,
    x: i32,
    y_center: i32,
    max_w: i32,
    font_px: i32,
    weight: i32,
    rgb: u32,
    alpha: f32,
) {
    if text.is_empty() || max_w <= 2 || alpha <= 0.005 {
        return;
    }
    unsafe {
        let tw = to_wide(text);
        let char_count = (tw.len() - 1) as i32;
        if char_count <= 0 {
            return;
        }
        let screen_dc = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen_dc);
        let font_name = to_wide("Segoe UI");
        let font = CreateFontW(-font_px.abs(), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 4, 0, font_name.as_ptr());
        let old_font = SelectObject(dc, font);
        let mut sz = Size { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, tw.as_ptr(), char_count, &mut sz);
        let bw = max_w.clamp(1, stride_w);
        let bh = (sz.cy + 6).clamp(8, buf_h);
        let bmi = BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: bw,
            bi_height: -bh,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            let old_bmp = SelectObject(dc, dib);
            let slice = std::slice::from_raw_parts_mut(bits as *mut u8, (bw * bh * 4) as usize);
            slice.fill(0);
            SetBkMode(dc, 1);
            SetTextColor(dc, 0x00ff_ffff);
            let mut tr = Rect { left: 0, top: 0, right: bw, bottom: bh };
            DrawTextW(dc, tw.as_ptr(), char_count, &mut tr, 0x0000_0020 | 0x0000_0004 | 0x0000_0800);
            let dy0 = y_center - bh / 2;
            for yy in 0..bh {
                let row = (yy * bw * 4) as usize;
                let dy = dy0 + yy;
                for xx in 0..bw {
                    let i = row + (xx * 4) as usize;
                    let cov = slice[i].max(slice[i + 1]).max(slice[i + 2]);
                    if cov > 0 {
                        Canvas::blend_raw(buf, stride_w, buf_h, x + xx, dy, rgb, (cov as f32 / 255.0) * alpha);
                    }
                }
            }
            SelectObject(dc, old_bmp);
            DeleteObject(dib);
        }
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

fn draw_aa_icon(c: &mut Canvas, kind: usize, cx: f32, cy: f32, s: f32, rgb: u32, flags: i32, level: f32) {
    let voice_live = (flags & FLAG_VOICE_LIVE) != 0;
    let mic_muted = (flags & FLAG_MIC_MUTED) != 0;
    let busy_or_speaking = (flags & FLAG_BUSY) != 0 || (flags & FLAG_SPEAKING) != 0;
    match kind {
        BTN_VOICE => {
            if voice_live && !mic_muted && level > 0.04 {
                c.fill_circle(cx, cy, (9.4 + level * 4.5) * s, ACCENT_RGB, 0.24);
            }
            c.stroke_circle(cx, cy, 8.1 * s, 1.3 * s, rgb, 0.90);
            if voice_live {
                // Crisp `||` pause bars inside thin circle (matches attached screenshot)
                c.draw_segment(cx - 2.3 * s, cy - 3.0 * s, cx - 2.3 * s, cy + 3.0 * s, 1.45 * s, rgb, 0.94);
                c.draw_segment(cx + 2.3 * s, cy - 3.0 * s, cx + 2.3 * s, cy + 3.0 * s, 1.45 * s, rgb, 0.94);
            } else {
                // Clean play triangle when paused
                c.fill_triangle(
                    cx - 2.2 * s, cy - 3.6 * s,
                    cx - 2.2 * s, cy + 3.6 * s,
                    cx + 3.7 * s, cy,
                    rgb, 0.92,
                );
            }
        }
        BTN_MUTE => {
            // Sleek outline microphone capsule + U-cradle + stand
            let alpha = if mic_muted { 0.95 } else { 0.88 };
            c.stroke_round_rect(cx - 2.6 * s, cy - 6.6 * s, cx + 2.6 * s, cy + 0.9 * s, 2.6 * s, 1.3 * s, rgb, alpha);
            c.stroke_arc_bottom(cx, cy - 1.4 * s, 4.9 * s, 1.3 * s, rgb, alpha);
            c.draw_segment(cx, cy + 3.5 * s, cx, cy + 6.4 * s, 1.3 * s, rgb, alpha);
            c.draw_segment(cx - 2.8 * s, cy + 6.4 * s, cx + 2.8 * s, cy + 6.4 * s, 1.3 * s, rgb, alpha);
            if mic_muted {
                // Crisp diagonal mute slash with subtle dark cutout behind for instant readability
                c.draw_segment(cx - 6.0 * s, cy - 5.4 * s, cx + 6.0 * s, cy + 5.6 * s, 3.0 * s, BG_BOT_RGB, 0.95);
                c.draw_segment(cx - 6.0 * s, cy - 5.4 * s, cx + 6.0 * s, cy + 5.6 * s, 1.55 * s, DANGER_RGB, 0.98);
            }
        }
        BTN_MODEL => {
            // Crisp geometric CPU / model chip icon
            c.stroke_round_rect(cx - 4.9 * s, cy - 4.9 * s, cx + 4.9 * s, cy + 4.9 * s, 2.0 * s, 1.3 * s, rgb, 0.88);
            c.fill_round_rect(cx - 1.9 * s, cy - 1.9 * s, cx + 1.9 * s, cy + 1.9 * s, 0.7 * s, rgb, rgb, 0.86, 0.86);
            for d in [-2.1 * s, 2.1 * s] {
                c.draw_segment(cx + d, cy - 7.1 * s, cx + d, cy - 5.1 * s, 1.15 * s, rgb, 0.80);
                c.draw_segment(cx + d, cy + 5.1 * s, cx + d, cy + 7.1 * s, 1.15 * s, rgb, 0.80);
                c.draw_segment(cx - 7.1 * s, cy + d, cx - 5.1 * s, cy + d, 1.15 * s, rgb, 0.80);
                c.draw_segment(cx + 5.1 * s, cy + d, cx + 7.1 * s, cy + d, 1.15 * s, rgb, 0.80);
            }
        }
        BTN_SCREEN => {
            // Exact SF-style monitor outline + stand from attached screenshot
            c.stroke_round_rect(cx - 7.1 * s, cy - 5.3 * s, cx + 7.1 * s, cy + 3.5 * s, 2.1 * s, 1.35 * s, rgb, 0.92);
            c.draw_segment(cx, cy + 3.7 * s, cx, cy + 6.7 * s, 1.35 * s, rgb, 0.92);
            c.draw_segment(cx - 3.6 * s, cy + 6.7 * s, cx + 3.6 * s, cy + 6.7 * s, 1.35 * s, rgb, 0.92);
        }
        BTN_MENU => {
            for dx in [-4.6 * s, 0.0, 4.6 * s] {
                c.fill_circle(cx + dx, cy, 1.35 * s, rgb, 0.92);
            }
        }
        BTN_CLOSE => {
            if busy_or_speaking {
                c.fill_round_rect(cx - 4.2 * s, cy - 4.2 * s, cx + 4.2 * s, cy + 4.2 * s, 1.6 * s, rgb, rgb, 0.95, 0.95);
            } else {
                c.draw_segment(cx - 4.2 * s, cy - 4.2 * s, cx + 4.2 * s, cy + 4.2 * s, 1.45 * s, rgb, 0.90);
                c.draw_segment(cx + 4.2 * s, cy - 4.2 * s, cx - 4.2 * s, cy + 4.2 * s, 1.45 * s, rgb, 0.90);
            }
        }
        _ => {}
    }
}

unsafe fn push_layered_canvas(hwnd: *mut c_void, canvas: &Canvas, dst_pos: Option<(i32, i32)>) {
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmi = BitmapInfoHeader {
            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            bi_width: canvas.w,
            bi_height: -canvas.h,
            bi_planes: 1,
            bi_bit_count: 32,
            bi_compression: 0,
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, 0, &mut bits, std::ptr::null_mut(), 0);
        if !dib.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(canvas.px.as_ptr(), bits as *mut u8, canvas.px.len());
            let old_bmp = SelectObject(mem_dc, dib);
            let pt_dst_val = dst_pos.map(|(x, y)| Point { x, y });
            let pt_dst = pt_dst_val.as_ref().map(|p| p as *const Point).unwrap_or(std::ptr::null());
            let sz = Size { cx: canvas.w, cy: canvas.h };
            let pt_src = Point { x: 0, y: 0 };
            let blend = BlendFunction {
                blend_op: 0,
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: 1,
            };
            UpdateLayeredWindow(hwnd, screen_dc, pt_dst, &sz, mem_dc, &pt_src, 0, &blend, ULW_ALPHA);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(dib);
        }
        DeleteDC(mem_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

// ---------- Pill Rendering ----------

unsafe fn render_hud_frame(hwnd: *mut c_void) {
    let (pw, ph, pad, total_w) = pill_dims();
    let total_h = ph + pad * 2;
    let s_scale = ph as f32 / PILL_H_LOGICAL as f32;
    let now = now_ms();

    let (compact, focused, flags, level, hover_btn, phase, draft, caret, select_all, scroll_px, display_text, is_placeholder, is_live_transcript, is_busy_text) = {
        let Ok(mut s) = state().lock() else { return };
        s.dirty = false;
        let muted = (s.flags & FLAG_MIC_MUTED) != 0;
        let busy = (s.flags & FLAG_BUSY) != 0;
        let speaking = (s.flags & FLAG_SPEAKING) != 0;
        let action_fresh = !s.action_text.is_empty() && now < s.action_until_ms;

        let (disp, placeholder, live_tr, busy_txt) = if !s.draft.is_empty() {
            (s.draft.clone(), false, false, false)
        } else if !muted && !s.transcript.trim().is_empty() {
            (s.transcript.trim().to_string(), false, true, false)
        } else if action_fresh {
            (s.action_text.clone(), false, false, true)
        } else if busy {
            (
                if !s.status.is_empty() { s.status.clone() } else { "Working…".into() },
                false,
                false,
                true,
            )
        } else if speaking {
            ("Speaking…".into(), false, false, true)
        } else {
            ("Glide".into(), true, false, false)
        };

        (
            s.compact,
            s.focused,
            s.flags,
            s.level,
            s.hover_btn,
            s.phase,
            s.draft.clone(),
            s.caret,
            s.select_all,
            s.scroll_px,
            disp,
            placeholder,
            live_tr,
            busy_txt,
        )
    };

    let mut canvas = Canvas::new(total_w, total_h);
    let x0 = pad as f32;
    let y0 = pad as f32;
    let x1 = (pad + pw) as f32;
    let y1 = (pad + ph) as f32;
    let r = ph as f32 * 0.5;

    // 1. Soft multi-layer ambient drop shadow
    canvas.draw_round_shadow(x0, y0 + 5.0 * s_scale, x1, y1 + 5.0 * s_scale, r, 14.0 * s_scale, 0.42);

    // 2. Frosted dark charcoal glass capsule base
    canvas.fill_round_rect(x0, y0, x1, y1, r, BG_TOP_RGB, BG_BOT_RGB, 0.88, 0.92);

    // 3. Soft blue bottom ambient sheen (matches attached screenshot + animates when live/busy)
    let voice_live = (flags & FLAG_VOICE_LIVE) != 0;
    let mic_muted = (flags & FLAG_MIC_MUTED) != 0;
    let active_glow = (flags & FLAG_BUSY) != 0 || (flags & FLAG_SPEAKING) != 0;
    let glow_intensity = if active_glow {
        0.24 + 0.08 * (phase * 2.2).sin().abs()
    } else if voice_live && !mic_muted {
        0.13 + (level * 0.24).min(0.24)
    } else {
        0.07
    };
    let drift = if active_glow {
        (phase * 1.4).sin() * pw as f32 * 0.28
    } else {
        -pw as f32 * 0.14
    };
    canvas.fill_capsule_bottom_glow(x0 + 1.0, y0 + 1.0, x1 - 1.0, y1 - 1.0, r - 1.0, x0 + pw as f32 * 0.5 + drift, glow_intensity);

    // 4. Delicate top inner glass specular highlight + crisp 1px outer rim
    canvas.stroke_round_rect_grad(
        x0 + 1.2, y0 + 1.2, x1 - 1.2, y1 - 1.2, r - 1.2, 1.0 * s_scale,
        0xffffff, 0xffffff, 0.10, 0.0,
    );
    canvas.stroke_round_rect_grad(
        x0 + 0.5, y0 + 0.5, x1 - 0.5, y1 - 0.5, r - 0.5, 1.05 * s_scale,
        RIM_TOP_RGB, RIM_BOT_RGB, 0.72, 0.46,
    );

    // 5. Center text + crisp blue caret (matches attached screenshot!)
    if !compact {
        let tx = pad + scale_px(48);
        let max_w = pw - scale_px(206);
        let font_px = scale_px(16);
        let cy = pad + ph / 2;
        let caret_on = !focused || ((now / 530) % 2 == 0) || !draft.is_empty();

        if !draft.is_empty() {
            let prefix_byte = char_to_byte(&draft, caret.min(char_len(&draft)));
            let (caret_x_rel, _) = unsafe { measure_text_px(&draft[..prefix_byte], font_px, 400) };
            let (total_txt_w, _) = unsafe { measure_text_px(&draft, font_px, 400) };
            let mut next_scroll = scroll_px;
            if caret_x_rel - next_scroll > max_w - scale_px(6) {
                next_scroll = caret_x_rel - (max_w - scale_px(6));
            }
            if caret_x_rel - next_scroll < 0 {
                next_scroll = caret_x_rel;
            }
            next_scroll = next_scroll.max(0);
            if total_txt_w <= max_w - scale_px(4) {
                next_scroll = 0;
            }
            if next_scroll != scroll_px
                && let Ok(mut s) = state().lock()
            {
                s.scroll_px = next_scroll;
            }
            if select_all {
                let sel_w = total_txt_w.min(max_w);
                canvas.fill_round_rect(
                    (tx - scale_px(2)) as f32,
                    (cy - scale_px(10)) as f32,
                    (tx + sel_w + scale_px(2)) as f32,
                    (cy + scale_px(10)) as f32,
                    3.0 * s_scale,
                    ACCENT_RGB,
                    ACCENT_RGB,
                    0.35,
                    0.35,
                );
            }
            unsafe {
                draw_text_aa(&mut canvas, &draft, tx, cy, max_w, font_px, 400, INK_RGB, 0.96, next_scroll);
            }
            if focused && caret_on && !select_all {
                let cx_pos = (tx + caret_x_rel - next_scroll).clamp(tx, tx + max_w);
                canvas.fill_round_rect(
                    cx_pos as f32,
                    (cy - scale_px(10)) as f32,
                    cx_pos as f32 + 1.8 * s_scale,
                    (cy + scale_px(10)) as f32,
                    0.9 * s_scale,
                    ACCENT_RGB,
                    ACCENT_RGB,
                    0.95,
                    0.95,
                );
            }
        } else if is_live_transcript {
            let (full_w, _) = unsafe { measure_text_px(&display_text, font_px, 400) };
            let tail_scroll = (full_w - (max_w - scale_px(10))).max(0);
            unsafe {
                draw_text_aa(&mut canvas, &display_text, tx, cy, max_w, font_px, 400, INK_RGB, 0.95, tail_scroll);
            }
            let dot_x = (tx - scale_px(4)) as f32;
            canvas.fill_circle(dot_x, cy as f32, 2.0 * s_scale, ACCENT_CYAN_RGB, 0.9);
        } else if is_busy_text {
            unsafe {
                draw_text_aa(&mut canvas, &display_text, tx, cy, max_w, font_px, 500, INK_RGB, 0.92, 0);
            }
        } else {
            // Exact match to screenshot: slim vertical blue cursor bar + `"Glide"`
            let _ = is_placeholder;
            let bar_alpha = if focused && caret_on { 0.92 } else { 0.58 };
            canvas.fill_round_rect(
                (tx - scale_px(3)) as f32,
                (cy - scale_px(9)) as f32,
                (tx - scale_px(3)) as f32 + 1.7 * s_scale,
                (cy + scale_px(9)) as f32,
                0.85 * s_scale,
                ACCENT_RGB,
                ACCENT_RGB,
                bar_alpha,
                bar_alpha,
            );
            unsafe {
                draw_text_aa(&mut canvas, "Glide", tx + scale_px(1), cy, max_w, font_px, 400, INK_RGB, 0.90, 0);
            }
        }
    }

    // 6. Anti-aliased vector icon buttons
    for (btn_id, bx, by) in button_centers_pill(pw, ph, compact) {
        let cx = (pad + bx) as f32;
        let cy = (pad + by) as f32;
        let is_hover = hover_btn == btn_id;
        if is_hover {
            let hover_tint = if btn_id == BTN_MUTE && mic_muted { DANGER_RGB } else { HOVER_RGB };
            let hover_a = if btn_id == BTN_MUTE && mic_muted { 0.18 } else { 0.13 };
            canvas.fill_circle(cx, cy, 13.5 * s_scale, hover_tint, hover_a);
        }
        let color = match btn_id {
            BTN_VOICE => if voice_live { INK_RGB } else { MUTED_RGB },
            BTN_MUTE => if mic_muted { DANGER_RGB } else if is_hover { INK_RGB } else { 0xc9d0dd },
            BTN_MODEL => if (flags & FLAG_THINKING) != 0 { ACCENT_RGB } else if is_hover { INK_RGB } else { 0xc9d0dd },
            BTN_SCREEN => if (flags & FLAG_SCREEN_WATCH) != 0 { ACCENT_RGB } else if is_hover { INK_RGB } else { 0xcfd5e2 },
            BTN_MENU => if is_hover { INK_RGB } else { 0xcfd5e2 },
            BTN_CLOSE => if (flags & FLAG_BUSY) != 0 || (flags & FLAG_SPEAKING) != 0 { ACCENT_RGB } else if is_hover { INK_RGB } else { 0xcfd5e2 },
            _ => INK_RGB,
        };
        draw_aa_icon(&mut canvas, btn_id, cx, cy, s_scale, color, flags, level);
    }

    unsafe {
        push_layered_canvas(hwnd, &canvas, None);
    }
}

unsafe fn render_tooltip_frame(tip_hwnd: *mut c_void) {
    let (text, cx, top_y) = {
        let Ok(mut s) = state().lock() else { return };
        s.tip_dirty = false;
        (s.tip_text.clone(), s.tip_cx, s.tip_top_y)
    };
    if text.is_empty() || !is_open() {
        unsafe { ShowWindow(tip_hwnd, SW_HIDE) };
        return;
    }
    let font_px = scale_px(12);
    let (tw, _th) = unsafe { measure_text_px(&text, font_px, 500) };
    let pad = scale_px(8);
    let pill_w = (tw + scale_px(18)).max(scale_px(44));
    let pill_h = scale_px(24);
    let w = pill_w + pad * 2;
    let h = pill_h + pad * 2;
    let s_scale = scale_f(1.0);
    let mut canvas = Canvas::new(w, h);
    canvas.draw_round_shadow(pad as f32, pad as f32 + 2.0 * s_scale, (pad + pill_w) as f32, (pad + pill_h) as f32 + 2.0 * s_scale, pill_h as f32 * 0.5, 6.0 * s_scale, 0.35);
    canvas.fill_round_rect(pad as f32, pad as f32, (pad + pill_w) as f32, (pad + pill_h) as f32, pill_h as f32 * 0.5, MENU_TOP_RGB, MENU_BOT_RGB, 0.94, 0.96);
    canvas.stroke_round_rect_grad(pad as f32 + 0.5, pad as f32 + 0.5, (pad + pill_w) as f32 - 0.5, (pad + pill_h) as f32 - 0.5, pill_h as f32 * 0.5 - 0.5, 1.0 * s_scale, RIM_TOP_RGB, RIM_BOT_RGB, 0.65, 0.42);
    unsafe {
        draw_text_aa(&mut canvas, &text, pad + scale_px(9), pad + pill_h / 2, pill_w - scale_px(12), font_px, 500, INK_RGB, 0.94, 0);
        let sw = GetSystemMetrics(0).max(800);
        let dst_x = (cx - w / 2).clamp(4, sw - w - 4);
        let dst_y = (top_y - h + pad - scale_px(2)).max(4);
        push_layered_canvas(tip_hwnd, &canvas, Some((dst_x, dst_y)));
        ShowWindow(tip_hwnd, SW_SHOWNOACTIVATE);
    }
}

fn menu_row_rects(w: i32) -> (Vec<(usize, i32, i32, i32, i32)>, Vec<i32>) {
    let Ok(m) = menu_state().lock() else { return (Vec::new(), Vec::new()) };
    let pad_m = scale_px(14);
    let inner_pad = scale_px(6);
    let row_h = scale_px(30);
    let sep_h = scale_px(9);
    let mut rows = Vec::new();
    let mut seps = Vec::new();
    let mut y = pad_m + inner_pad;
    let start = m.scroll;
    let end = (start + m.max_visible).min(m.items.len());
    for i in start..end {
        let it = &m.items[i];
        if it.separator_before && i > start {
            seps.push(y + sep_h / 2);
            y += sep_h;
        }
        rows.push((i, pad_m + inner_pad, y, w - pad_m - inner_pad, y + row_h));
        y += row_h;
    }
    (rows, seps)
}

unsafe fn render_menu_frame(hwnd: *mut c_void) {
    let (open, w, h, items, hover_idx, anchor_x, anchor_y) = {
        let Ok(m) = menu_state().lock() else { return };
        (m.open, m.w, m.h, m.items.clone(), m.hover_idx, m.anchor_x, m.anchor_y)
    };
    if !open || w <= 0 || h <= 0 {
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        return;
    }
    let s_scale = scale_f(1.0);
    let pad_m = scale_px(14);
    let mut canvas = Canvas::new(w, h);
    let x0 = pad_m as f32;
    let y0 = pad_m as f32;
    let x1 = (w - pad_m) as f32;
    let y1 = (h - pad_m) as f32;
    let r = 12.0 * s_scale;
    canvas.draw_round_shadow(x0, y0 + 5.0 * s_scale, x1, y1 + 5.0 * s_scale, r, 12.0 * s_scale, 0.45);
    canvas.fill_round_rect(x0, y0, x1, y1, r, MENU_TOP_RGB, MENU_BOT_RGB, 0.94, 0.96);
    canvas.stroke_round_rect_grad(x0 + 0.5, y0 + 0.5, x1 - 0.5, y1 - 0.5, r - 0.5, 1.0 * s_scale, RIM_TOP_RGB, RIM_BOT_RGB, 0.65, 0.42);

    let (rows, seps) = menu_row_rects(w);
    for sy in seps {
        canvas.draw_segment(x0 + 10.0 * s_scale, sy as f32, x1 - 10.0 * s_scale, sy as f32, 1.0, 0xffffff, 0.10);
    }
    let font_px = scale_px(13);
    for (idx, rx0, ry0, rx1, ry1) in rows {
        let Some(item) = items.get(idx) else { continue };
        let hovered = hover_idx == Some(idx);
        if hovered {
            canvas.fill_round_rect(rx0 as f32, ry0 as f32 + 1.0, rx1 as f32, ry1 as f32 - 1.0, 7.0 * s_scale, ACCENT_RGB, ACCENT_RGB, 0.24, 0.24);
        }
        let cy = (ry0 + ry1) / 2;
        if item.checked {
            let cx = rx0 as f32 + 11.0 * s_scale;
            let cfy = cy as f32;
            canvas.draw_segment(cx - 3.6 * s_scale, cfy + 0.2 * s_scale, cx - 1.0 * s_scale, cfy + 3.0 * s_scale, 1.6 * s_scale, ACCENT_RGB, 0.98);
            canvas.draw_segment(cx - 1.0 * s_scale, cfy + 3.0 * s_scale, cx + 4.2 * s_scale, cfy - 3.2 * s_scale, 1.6 * s_scale, ACCENT_RGB, 0.98);
        }
        let txt_x = rx0 + scale_px(24);
        let max_w = (rx1 - txt_x - scale_px(8)).max(12);
        let txt_rgb = if hovered { INK_RGB } else if item.checked { INK_RGB } else { 0xd9dee9 };
        unsafe {
            draw_text_aa(&mut canvas, &item.label, txt_x, cy, max_w, font_px, if item.checked { 600 } else { 400 }, txt_rgb, 0.96, 0);
        }
    }

    unsafe {
        let sw = GetSystemMetrics(0).max(800);
        let dst_x = (anchor_x - w / 2).clamp(4, sw - w - 4);
        let dst_y = (anchor_y - h + pad_m).max(4);
        push_layered_canvas(hwnd, &canvas, Some((dst_x, dst_y)));
    }
}

fn dispatch_menu_item(item: &MenuItem) {
    let hud = HWND_PTR.load(Ordering::Relaxed) as *mut c_void;
    let kind = menu_state().lock().map(|m| m.kind).unwrap_or(0);
    hide_menu();
    if kind == MENU_KIND_MODEL {
        if let Ok(mut s) = state().lock() {
            s.selected_model = item.label.clone();
            s.dirty = true;
        }
        push_event(json!({ "type": "model", "model": item.label }));
        wake_hud();
        return;
    }
    match item.id {
        ACTION_TOGGLE_MUTE => push_event(json!({ "type": "toggle_mute" })),
        ACTION_TOGGLE_SPACE => {
            push_event(json!({ "type": "toggle_mode" }));
            if let Ok(mut s) = state().lock() {
                if s.space_label.contains("Ghost") {
                    s.space_label = "Local · Live".into();
                } else {
                    s.space_label = "Local · Ghost".into();
                }
                s.dirty = true;
            }
            wake_hud();
        }
        ACTION_DICTATION => {
            let enabled = if let Ok(mut s) = state().lock() {
                s.dictating = !s.dictating;
                s.dictating
            } else {
                false
            };
            push_event(json!({ "type": "dictation", "enabled": enabled }));
        }
        ACTION_COPY => copy_text_to_clipboard(),
        ACTION_OPEN_WINDOW => push_event(json!({ "type": "open_window" })),
        ACTION_TOGGLE_SIZE => {
            if !hud.is_null() {
                toggle_compact(hud);
            }
        }
        _ => {}
    }
}

// ---------- Window Procs ----------

unsafe extern "system" fn menu_wnd_proc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_APP_MENU_SHOW => {
                render_menu_frame(hwnd);
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                0
            }
            WM_ACTIVATE => {
                if (w & 0xFFFF) == 0 {
                    hide_menu();
                }
                0
            }
            WM_KEYDOWN if w == VK_ESCAPE => {
                hide_menu();
                0
            }
            WM_MOUSEWHEEL => {
                let delta = ((w >> 16) as i16) as i32;
                let changed = if let Ok(mut m) = menu_state().lock() {
                    if m.items.len() > m.max_visible {
                        let max_scroll = m.items.len() - m.max_visible;
                        let prev = m.scroll;
                        if delta < 0 {
                            m.scroll = (m.scroll + 1).min(max_scroll);
                        } else if delta > 0 {
                            m.scroll = m.scroll.saturating_sub(1);
                        }
                        m.scroll != prev
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    render_menu_frame(hwnd);
                }
                0
            }
            WM_MOUSEMOVE => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let mw = menu_state().lock().map(|m| m.w).unwrap_or(0);
                let (rows, _) = menu_row_rects(mw);
                let hit = rows
                    .into_iter()
                    .find(|(_, rx0, ry0, rx1, ry1)| x >= *rx0 && x <= *rx1 && y >= *ry0 && y <= *ry1)
                    .map(|(idx, _, _, _, _)| idx);
                let changed = if let Ok(mut m) = menu_state().lock() {
                    if m.hover_idx != hit {
                        m.hover_idx = hit;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    render_menu_frame(hwnd);
                }
                0
            }
            WM_LBUTTONUP => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let mw = menu_state().lock().map(|m| m.w).unwrap_or(0);
                let (rows, _) = menu_row_rects(mw);
                let hit = rows
                    .into_iter()
                    .find(|(_, rx0, ry0, rx1, ry1)| x >= *rx0 && x <= *rx1 && y >= *ry0 && y <= *ry1)
                    .map(|(idx, _, _, _, _)| idx);
                if let Some(idx) = hit
                    && let Some(item) = menu_state().lock().ok().and_then(|m| m.items.get(idx).cloned())
                {
                    dispatch_menu_item(&item);
                } else {
                    hide_menu();
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

unsafe extern "system" fn tip_wnd_proc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg == WM_APP_TIP_UPDATE {
            render_tooltip_frame(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

unsafe extern "system" fn hud_wnd_proc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_APP_HUD_WAKE => {
                render_hud_frame(hwnd);
                0
            }
            WM_TIMER if w == HUD_ANIM_TIMER_ID => {
                let (should_render, tip_dirty) = if let Ok(mut s) = state().lock() {
                    if !s.open {
                        (false, false)
                    } else {
                        let anim = (s.flags & (FLAG_BUSY | FLAG_SPEAKING | FLAG_VOICE_LIVE)) != 0;
                        if anim {
                            s.phase = (s.phase + 0.08) % (std::f32::consts::TAU * 4.0);
                        }
                        let expired_action = s.action_until_ms > 0 && now_ms() >= s.action_until_ms;
                        if expired_action {
                            s.action_text.clear();
                            s.action_until_ms = 0;
                            s.dirty = true;
                        }
                        let caret_blink = s.focused && s.draft.is_empty();
                        let need = s.dirty
                            || (s.flags & (FLAG_BUSY | FLAG_SPEAKING)) != 0
                            || ((s.flags & FLAG_VOICE_LIVE) != 0 && (s.flags & FLAG_MIC_MUTED) == 0 && s.level > 0.04)
                            || (caret_blink && (now_ms() % 530) < 60);
                        (need, s.tip_dirty)
                    }
                } else {
                    (false, false)
                };
                if should_render {
                    render_hud_frame(hwnd);
                }
                if tip_dirty {
                    let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
                    if !tip.is_null() {
                        PostMessageW(tip, WM_APP_TIP_UPDATE, 0, 0);
                    }
                }
                0
            }
            WM_SETFOCUS => {
                if let Ok(mut s) = state().lock() {
                    s.focused = true;
                    s.dirty = true;
                }
                render_hud_frame(hwnd);
                0
            }
            WM_KILLFOCUS => {
                if let Ok(mut s) = state().lock() {
                    s.focused = false;
                    s.select_all = false;
                    s.dirty = true;
                }
                render_hud_frame(hwnd);
                0
            }
            WM_SETCURSOR => {
                let mut pt = Point::default();
                GetCursorPos(&mut pt);
                ScreenToClient(hwnd, &mut pt);
                let (_inside, btn, in_text) = hit_test_pill(pt.x, pt.y);
                let cur = if btn != BTN_NONE {
                    IDC_HAND
                } else if in_text {
                    IDC_IBEAM
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(std::ptr::null_mut(), cur));
                1
            }
            WM_LBUTTONDOWN => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let (inside, btn, in_text) = hit_test_pill(x, y);
                if inside {
                    let mut spt = Point::default();
                    GetCursorPos(&mut spt);
                    let mut wr = Rect::default();
                    GetWindowRect(hwnd, &mut wr);
                    if let Ok(mut s) = state().lock() {
                        s.dragging = btn == BTN_NONE;
                        s.drag_moved = false;
                        s.drag_start_sx = spt.x;
                        s.drag_start_sy = spt.y;
                        s.drag_win_x = wr.left;
                        s.drag_win_y = wr.top;
                        if in_text {
                            s.focused = true;
                            s.select_all = false;
                            s.dirty = true;
                        }
                    }
                    if in_text {
                        SetForegroundWindow(hwnd);
                        SetFocus(hwnd);
                    }
                    SetCapture(hwnd);
                    render_hud_frame(hwnd);
                }
                0
            }
            WM_MOUSEMOVE => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let (dragging, dsx, dsy, dwx, dwy, already_moved) = state()
                    .lock()
                    .map(|s| (s.dragging, s.drag_start_sx, s.drag_start_sy, s.drag_win_x, s.drag_win_y, s.drag_moved))
                    .unwrap_or((false, 0, 0, 0, 0, false));
                if dragging {
                    let mut spt = Point::default();
                    GetCursorPos(&mut spt);
                    let dx = spt.x - dsx;
                    let dy = spt.y - dsy;
                    if already_moved || dx.abs() > 4 || dy.abs() > 4 {
                        if let Ok(mut s) = state().lock() {
                            s.drag_moved = true;
                            s.hover_btn = BTN_NONE;
                            s.tip_text.clear();
                            s.tip_dirty = true;
                        }
                        let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
                        if !tip.is_null() {
                            ShowWindow(tip, SW_HIDE);
                        }
                        SetWindowPos(hwnd, std::ptr::null_mut(), dwx + dx, dwy + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                        return 0;
                    }
                }
                let (_inside, hit, _in_text) = hit_test_pill(x, y);
                let mut wr = Rect::default();
                GetWindowRect(hwnd, &mut wr);
                let (pw, ph, pad, _) = pill_dims();
                let changed = if let Ok(mut s) = state().lock() {
                    let prev = s.hover_btn;
                    s.hover_btn = hit;
                    let tip = tooltip_for_btn(hit, s.flags, &s.selected_model);
                    let bcx = button_centers_pill(pw, ph, s.compact)
                        .into_iter()
                        .find(|(id, _, _)| *id == hit)
                        .map(|(_, bx, _)| wr.left + pad + bx)
                        .unwrap_or(wr.left + pad + pw / 2);
                    if s.tip_text != tip || s.tip_cx != bcx {
                        s.tip_text = tip;
                        s.tip_cx = bcx;
                        s.tip_top_y = wr.top + pad;
                        s.tip_dirty = true;
                    }
                    if prev != hit {
                        s.dirty = true;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    let mut tme = TrackMouseEventStruct {
                        cb_size: std::mem::size_of::<TrackMouseEventStruct>() as u32,
                        dw_flags: TME_LEAVE,
                        hwnd_track: hwnd,
                        dw_hover_time: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    render_hud_frame(hwnd);
                    let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
                    if !tip.is_null() {
                        PostMessageW(tip, WM_APP_TIP_UPDATE, 0, 0);
                    }
                }
                0
            }
            WM_MOUSELEAVE => {
                if let Ok(mut s) = state().lock() {
                    s.hover_btn = BTN_NONE;
                    s.tip_text.clear();
                    s.tip_dirty = true;
                    s.dirty = true;
                }
                render_hud_frame(hwnd);
                let tip = TIP_PTR.load(Ordering::Relaxed) as *mut c_void;
                if !tip.is_null() {
                    ShowWindow(tip, SW_HIDE);
                }
                0
            }
            WM_LBUTTONUP => {
                let x = (l & 0xFFFF) as i16 as i32;
                let y = ((l >> 16) & 0xFFFF) as i16 as i32;
                let drag_moved = if let Ok(mut s) = state().lock() {
                    let m = s.drag_moved;
                    s.dragging = false;
                    s.drag_moved = false;
                    m
                } else {
                    false
                };
                ReleaseCapture();
                if drag_moved {
                    return 0;
                }
                let (_inside, hit, _in_text) = hit_test_pill(x, y);
                let flags = state().lock().map(|s| s.flags).unwrap_or(0);
                match hit {
                    BTN_VOICE => push_event(json!({ "type": "toggle_voice" })),
                    BTN_MUTE => push_event(json!({ "type": "toggle_mute" })),
                    BTN_MODEL => open_custom_menu(MENU_KIND_MODEL, BTN_MODEL),
                    BTN_SCREEN => push_event(json!({ "type": "toggle_screen" })),
                    BTN_MENU => open_custom_menu(MENU_KIND_MORE, BTN_MENU),
                    BTN_CLOSE => {
                        if (flags & FLAG_BUSY) != 0 || (flags & FLAG_SPEAKING) != 0 {
                            push_event(json!({ "type": "stop" }));
                            overlay_clear();
                        } else {
                            push_event(json!({ "type": "close" }));
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_KEYDOWN => {
                let ctrl = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
                match w {
                    VK_RETURN => {
                        submit_draft();
                    }
                    VK_ESCAPE => {
                        let now = now_ms();
                        let (stop_now, had_draft) = if let Ok(mut s) = state().lock() {
                            let hd = !s.draft.is_empty();
                            if now.saturating_sub(s.last_esc_ms) < 500 {
                                s.last_esc_ms = 0;
                                s.draft.clear();
                                s.caret = 0;
                                s.select_all = false;
                                s.dirty = true;
                                (true, hd)
                            } else {
                                s.last_esc_ms = now;
                                if hd {
                                    s.draft.clear();
                                    s.caret = 0;
                                    s.select_all = false;
                                    s.dirty = true;
                                }
                                (false, hd)
                            }
                        } else {
                            (false, false)
                        };
                        let _ = had_draft;
                        if stop_now {
                            let _ = glide_native::input_release_all();
                            push_event(json!({ "type": "stop" }));
                            overlay_clear();
                            show_notice("Stopped · All inputs released", false);
                        }
                    }
                    VK_BACK => {
                        if let Ok(mut s) = state().lock() {
                            if s.select_all {
                                s.draft.clear();
                                s.caret = 0;
                                s.select_all = false;
                            } else if s.caret > 0 {
                                if ctrl {
                                    let chars: Vec<char> = s.draft.chars().collect();
                                    let mut idx = s.caret.min(chars.len());
                                    while idx > 0 && chars[idx - 1].is_whitespace() {
                                        idx -= 1;
                                    }
                                    while idx > 0 && !chars[idx - 1].is_whitespace() {
                                        idx -= 1;
                                    }
                                    let end_b = char_to_byte(&s.draft, s.caret);
                                    let start_b = char_to_byte(&s.draft, idx);
                                    s.draft.replace_range(start_b..end_b, "");
                                    s.caret = idx;
                                } else {
                                    let end_b = char_to_byte(&s.draft, s.caret);
                                    let start_b = char_to_byte(&s.draft, s.caret - 1);
                                    s.draft.replace_range(start_b..end_b, "");
                                    s.caret -= 1;
                                }
                            }
                            s.dirty = true;
                        }
                    }
                    VK_DELETE => {
                        if let Ok(mut s) = state().lock() {
                            if s.select_all {
                                s.draft.clear();
                                s.caret = 0;
                                s.select_all = false;
                            } else if s.caret < char_len(&s.draft) {
                                let start_b = char_to_byte(&s.draft, s.caret);
                                let end_b = char_to_byte(&s.draft, s.caret + 1);
                                s.draft.replace_range(start_b..end_b, "");
                            }
                            s.dirty = true;
                        }
                    }
                    VK_LEFT => {
                        if let Ok(mut s) = state().lock() {
                            s.caret = s.caret.saturating_sub(1);
                            s.select_all = false;
                            s.dirty = true;
                        }
                    }
                    VK_RIGHT => {
                        if let Ok(mut s) = state().lock() {
                            s.caret = (s.caret + 1).min(char_len(&s.draft));
                            s.select_all = false;
                            s.dirty = true;
                        }
                    }
                    VK_HOME => {
                        if let Ok(mut s) = state().lock() {
                            s.caret = 0;
                            s.select_all = false;
                            s.dirty = true;
                        }
                    }
                    VK_END => {
                        if let Ok(mut s) = state().lock() {
                            s.caret = char_len(&s.draft);
                            s.select_all = false;
                            s.dirty = true;
                        }
                    }
                    0x41 if ctrl => {
                        // Ctrl+A
                        if let Ok(mut s) = state().lock() {
                            s.select_all = !s.draft.is_empty();
                            s.dirty = true;
                        }
                    }
                    0x43 if ctrl => copy_text_to_clipboard(), // Ctrl+C
                    0x56 if ctrl => paste_from_clipboard(),   // Ctrl+V
                    0x4D if ctrl => push_event(json!({ "type": "toggle_mute" })), // Ctrl+M
                    _ => {}
                }
                render_hud_frame(hwnd);
                0
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(w as u32)
                    && ch >= ' '
                    && ch != '\x7f'
                {
                    if let Ok(mut s) = state().lock() {
                        if s.select_all {
                            s.draft.clear();
                            s.caret = 0;
                            s.select_all = false;
                        }
                        let b = char_to_byte(&s.draft, s.caret);
                        s.draft.insert(b, ch);
                        s.caret += 1;
                        s.dirty = true;
                    }
                    render_hud_frame(hwnd);
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// ---------- Cached 60 FPS Per-Pixel Alpha Live Cursor & Action Pill Overlay ----------

unsafe fn render_overlay_frame(hwnd: *mut c_void) {
    unsafe {
        let sw = GetSystemMetrics(0).max(1);
        let sh = GetSystemMetrics(1).max(1);
        let now = now_ms();
        let snap = {
            let Ok(mut ov) = overlay().lock() else { return };
            if !ov.active || now >= ov.expires_ms {
                ov.active = false;
                ov.box_rect = None;
                ov.edge_alpha = 0.0;
                KillTimer(hwnd, OVERLAY_TIMER_ID);
                ShowWindow(hwnd, SW_HIDE);
                if let Ok(mut cache) = overlay_cache().lock() {
                    cache.prev_dirty = None;
                    cache.prev_edge_alpha = -1.0;
                }
                return;
            }
            ov.cur_x += (ov.target_x - ov.cur_x) * 0.26;
            ov.cur_y += (ov.target_y - ov.cur_y) * 0.26;
            ov.ripple = (ov.ripple - 0.035).max(0.0);
            let rem = ov.expires_ms.saturating_sub(now) as f32;
            ov.edge_alpha = if rem < 450.0 { (rem / 450.0).clamp(0.0, 1.0) } else { 1.0 };
            ov.clone()
        };

        let Ok(mut cache) = overlay_cache().lock() else { return };
        if !cache.ensure(sw, sh) {
            return;
        }
        let buf = std::slice::from_raw_parts_mut(cache.bits, (sw * sh * 4) as usize);
        let alpha = snap.edge_alpha;

        // If waking fresh from idle, wipe any stale cached pixels once.
        let fresh_wake = cache.prev_edge_alpha < 0.0;
        if fresh_wake {
            buf.fill(0);
            cache.prev_dirty = None;
        }

        // Clear only previous dirty dynamic region for ultra-low CPU
        let mut dirty_touched_edge = false;
        if let Some((dx0, dy0, dx1, dy1)) = cache.prev_dirty.take() {
            let cx0 = dx0.clamp(0, sw - 1);
            let cx1 = dx1.clamp(0, sw - 1);
            let cy0 = dy0.clamp(0, sh - 1);
            let cy1 = dy1.clamp(0, sh - 1);
            if cx0 < 5 || cy0 < 5 || cx1 >= sw - 5 || cy1 >= sh - 5 {
                dirty_touched_edge = true;
            }
            let row_bytes = ((cx1 - cx0 + 1) * 4) as usize;
            for yy in cy0..=cy1 {
                let off = ((yy * sw + cx0) * 4) as usize;
                buf[off..off + row_bytes].fill(0);
            }
        }

        // Redraw subtle screen-edge blue glow whenever edge alpha changes or was touched
        let edge_changed = fresh_wake || dirty_touched_edge || (alpha - cache.prev_edge_alpha).abs() > 0.015;
        if edge_changed {
            cache.prev_edge_alpha = alpha;
            for edge in 0..5 {
                let top_off = (edge * sw * 4) as usize;
                let bot_off = ((sh - 1 - edge) * sw * 4) as usize;
                buf[top_off..top_off + (sw * 4) as usize].fill(0);
                buf[bot_off..bot_off + (sw * 4) as usize].fill(0);
            }
            for y in 0..sh {
                for edge in 0..5 {
                    let lo = ((y * sw + edge) * 4) as usize;
                    let hi = ((y * sw + (sw - 1 - edge)) * 4) as usize;
                    buf[lo..lo + 4].fill(0);
                    buf[hi..hi + 4].fill(0);
                }
            }
            for edge in 0..5 {
                let a = (1.0 - edge as f32 / 5.0) * 0.30 * alpha;
                for x in 0..sw {
                    Canvas::blend_raw(buf, sw, sh, x, edge, ACCENT_RGB, a);
                    Canvas::blend_raw(buf, sw, sh, x, sh - 1 - edge, ACCENT_RGB, a);
                }
                for y in 0..sh {
                    Canvas::blend_raw(buf, sw, sh, edge, y, ACCENT_RGB, a);
                    Canvas::blend_raw(buf, sw, sh, sw - 1 - edge, y, ACCENT_RGB, a);
                }
            }
        }

        let cx = snap.cur_x;
        let cy = snap.cur_y;
        let font_px = scale_px(13);
        let pill_w = if snap.status.is_empty() {
            0.0
        } else {
            let (tw, _) = measure_text_px(&snap.status, font_px, 600);
            ((tw + 36) as f32).clamp(92.0, 280.0)
        };
        let pill_h = 28.0_f32;
        let pill_x = (cx + 18.0).min((sw - pill_w as i32 - 14) as f32).max(12.0);
        let pill_y = (cy + 16.0).min((sh - 44) as f32).max(12.0);

        let mut min_x = cx - 44.0;
        let mut max_x = (cx + 44.0).max(pill_x + pill_w + 10.0);
        let mut min_y = cy - 44.0;
        let mut max_y = (cy + 44.0).max(pill_y + pill_h + 10.0);

        if let Some((bx, by, bw, bh, _, _)) = &snap.box_rect {
            min_x = min_x.min(bx - bw * 0.5 - 8.0);
            max_x = max_x.max(bx + bw * 0.5 + 8.0);
            min_y = min_y.min(by - bh * 0.5 - 8.0);
            max_y = max_y.max(by + bh * 0.5 + 8.0);
        }

        let rx0 = (min_x.floor() as i32).clamp(0, sw - 1);
        let ry0 = (min_y.floor() as i32).clamp(0, sh - 1);
        let rx1 = (max_x.ceil() as i32).clamp(0, sw - 1);
        let ry1 = (max_y.ceil() as i32).clamp(0, sh - 1);
        let dw = (rx1 - rx0 + 1).max(1);
        let dh = (ry1 - ry0 + 1).max(1);

        let mut local = Canvas::new(dw, dh);
        let ox = rx0 as f32;
        let oy = ry0 as f32;

        if let Some((bx, by, bw, bh, _, is_circle)) = &snap.box_rect {
            if *is_circle {
                let r = bw.max(*bh) * 0.5;
                local.fill_circle(*bx - ox, *by - oy, r, ACCENT_RGB, 0.14 * alpha);
                local.stroke_circle(*bx - ox, *by - oy, r, 2.4, ACCENT_RGB, 0.90 * alpha);
            } else {
                local.fill_round_rect(bx - bw * 0.5 - ox, by - bh * 0.5 - oy, bx + bw * 0.5 - ox, by + bh * 0.5 - oy, 10.0, ACCENT_RGB, ACCENT_RGB, 0.12 * alpha, 0.12 * alpha);
                local.stroke_round_rect(bx - bw * 0.5 - ox, by - bh * 0.5 - oy, bx + bw * 0.5 - ox, by + bh * 0.5 - oy, 10.0, 2.4, ACCENT_RGB, 0.90 * alpha);
            }
        }

        if snap.ripple > 0.01 {
            let rr = 9.0 + (1.0 - snap.ripple) * 26.0;
            local.stroke_circle(cx - ox, cy - oy, rr, 2.0, ACCENT_RGB, snap.ripple * 0.78 * alpha);
        }

        // Sleek Glide Cursor arrow with subtle blue halo
        let lcx = cx - ox;
        let lcy = cy - oy;
        local.fill_circle(lcx, lcy, 12.0, ACCENT_RGB, 0.22 * alpha);
        local.fill_triangle(lcx, lcy, lcx + 1.2, lcy + 16.5, lcx + 12.5, lcy + 10.8, 0xffffff, 0.96 * alpha);
        local.fill_triangle(lcx + 1.5, lcy + 2.2, lcx + 2.3, lcy + 14.0, lcx + 10.3, lcy + 10.2, ACCENT_RGB, 0.98 * alpha);

        // Floating dark frosted short action text pill next to cursor
        if !snap.status.is_empty() {
            let px0 = pill_x - ox;
            let py0 = pill_y - oy;
            local.draw_round_shadow(px0, py0 + 2.0, px0 + pill_w, py0 + pill_h + 2.0, 14.0, 6.0, 0.34 * alpha);
            local.fill_round_rect(px0, py0, px0 + pill_w, py0 + pill_h, 14.0, BG_TOP_RGB, BG_BOT_RGB, 0.92 * alpha, 0.95 * alpha);
            local.stroke_round_rect_grad(px0 + 0.5, py0 + 0.5, px0 + pill_w - 0.5, py0 + pill_h - 0.5, 13.5, 1.0, RIM_TOP_RGB, RIM_BOT_RGB, 0.70 * alpha, 0.44 * alpha);
            local.fill_circle(px0 + 13.0, py0 + pill_h * 0.5, 3.2, ACCENT_CYAN_RGB, 0.95 * alpha);
        }

        // Blit local premultiplied canvas onto cached full-screen buffer
        for yy in 0..dh {
            let src_row = (yy * dw * 4) as usize;
            let dst_row = (((ry0 + yy) * sw + rx0) * 4) as usize;
            for xx in 0..dw {
                let si = src_row + (xx * 4) as usize;
                let sa = local.px[si + 3];
                if sa > 0 {
                    let di = dst_row + (xx * 4) as usize;
                    let inv = (255 - sa) as u32;
                    buf[di] = (local.px[si] as u32 + (buf[di] as u32 * inv) / 255).min(255) as u8;
                    buf[di + 1] = (local.px[si + 1] as u32 + (buf[di + 1] as u32 * inv) / 255).min(255) as u8;
                    buf[di + 2] = (local.px[si + 2] as u32 + (buf[di + 2] as u32 * inv) / 255).min(255) as u8;
                    buf[di + 3] = (sa as u32 + (buf[di + 3] as u32 * inv) / 255).min(255) as u8;
                }
            }
        }

        if !snap.status.is_empty() {
            draw_text_aa_raw(
                buf, sw, sh, &snap.status,
                (pill_x + 22.0) as i32, (pill_y + pill_h * 0.5) as i32,
                (pill_w - 28.0) as i32, font_px, 600, INK_RGB, 0.95 * alpha,
            );
        }

        cache.prev_dirty = Some((rx0, ry0, rx1, ry1));

        let screen_dc = GetDC(std::ptr::null_mut());
        let pt_dst = Point { x: 0, y: 0 };
        let sz = Size { cx: sw, cy: sh };
        let pt_src = Point { x: 0, y: 0 };
        let blend = BlendFunction {
            blend_op: 0,
            blend_flags: 0,
            source_constant_alpha: 255,
            alpha_format: 1,
        };
        UpdateLayeredWindow(hwnd, screen_dc, &pt_dst, &sz, cache.dc, &pt_src, 0, &blend, ULW_ALPHA);
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }
}

unsafe extern "system" fn overlay_wnd_proc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            WM_APP_OVERLAY_WAKE => {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetTimer(hwnd, OVERLAY_TIMER_ID, 16, std::ptr::null());
                render_overlay_frame(hwnd);
                0
            }
            WM_APP_OVERLAY_HIDE => {
                KillTimer(hwnd, OVERLAY_TIMER_ID);
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_TIMER if w == OVERLAY_TIMER_ID => {
                render_overlay_frame(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn run_win_hud_loop() {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let sw = GetSystemMetrics(0).max(800);
        let sh = GetSystemMetrics(1).max(600);

        // 1. 60 FPS click-through live cursor & short action pill overlay
        let ov_cls = to_wide("VouyGlideOverlayWin");
        RegisterClassW(&WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(overlay_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: ov_cls.as_ptr(),
        });
        let ov_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            ov_cls.as_ptr(), to_wide("Vouy Glide Overlay").as_ptr(),
            WS_POPUP, 0, 0, sw, sh,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null_mut(),
        );
        if !ov_hwnd.is_null() {
            OVERLAY_PTR.store(ov_hwnd as usize, Ordering::Relaxed);
        }

        // 2. Dark frosted custom popup menu window
        let menu_cls = to_wide("VouyGlideMenuWin");
        RegisterClassW(&WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(menu_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: menu_cls.as_ptr(),
        });
        let menu_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            menu_cls.as_ptr(), to_wide("Glide Menu").as_ptr(),
            WS_POPUP, 0, 0, 220, 120,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null_mut(),
        );
        if !menu_hwnd.is_null() {
            MENU_PTR.store(menu_hwnd as usize, Ordering::Relaxed);
        }

        // 3. Hover tooltip pill window
        let tip_cls = to_wide("VouyGlideTipWin");
        RegisterClassW(&WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(tip_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: tip_cls.as_ptr(),
        });
        let tip_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            tip_cls.as_ptr(), to_wide("Glide Tip").as_ptr(),
            WS_POPUP, 0, 0, 140, 40,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null_mut(),
        );
        if !tip_hwnd.is_null() {
            TIP_PTR.store(tip_hwnd as usize, Ordering::Relaxed);
        }

        // 4. Main per-pixel-alpha stadium capsule Glide HUD bar
        let cls = to_wide("VouyGlideHudWin");
        RegisterClassW(&WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(hud_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: std::ptr::null_mut(),
            h_cursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: cls.as_ptr(),
        });

        let mut work = Rect::default();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut _ as *mut c_void, 0) == 0 {
            work = Rect { left: 0, top: 0, right: sw, bottom: sh };
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cls.as_ptr(), to_wide("Glide").as_ptr(),
            WS_POPUP, 0, 0, PILL_W_LOGICAL + SHADOW_PAD_LOGICAL * 2, PILL_H_LOGICAL + SHADOW_PAD_LOGICAL * 2,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            return;
        }
        HWND_PTR.store(hwnd as usize, Ordering::Relaxed);

        let dpi = GetDpiForWindow(hwnd).max(96);
        DPI.store(dpi, Ordering::Relaxed);
        if let Ok(mut s) = state().lock() {
            s.dpi = dpi;
        }
        let (win_w, win_h) = win_size();
        let pad = scale_px(SHADOW_PAD_LOGICAL);
        let x = (work.left + work.right - win_w) / 2;
        let y = work.bottom - (win_h - pad) - scale_px(32);
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, win_w, win_h, SWP_NOZORDER | SWP_NOACTIVATE);
        SetTimer(hwnd, HUD_ANIM_TIMER_ID, 33, std::ptr::null()); // 30 FPS smooth glow & caret

        render_hud_frame(hwnd);
        if is_open() {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(hwnd);
        }

        let mut msg = Msg::default();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

// --- Win32 constants & FFI ---

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const SW_SHOW: i32 = 5;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const ULW_ALPHA: u32 = 0x0000_0002;
const CF_UNICODETEXT: u32 = 13;

const WM_DESTROY: u32 = 0x0002;
const WM_ACTIVATE: u32 = 0x0006;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_SETCURSOR: u32 = 0x0020;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_TIMER: u32 = 0x0113;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOUSELEAVE: u32 = 0x02A3;

const VK_BACK: usize = 0x08;
const VK_RETURN: usize = 0x0D;
const VK_CONTROL: i32 = 0x11;
const VK_ESCAPE: usize = 0x1B;
const VK_END: usize = 0x23;
const VK_HOME: usize = 0x24;
const VK_LEFT: usize = 0x25;
const VK_RIGHT: usize = 0x27;
const VK_DELETE: usize = 0x2E;

const TME_LEAVE: u32 = 0x0002;
const SPI_GETWORKAREA: u32 = 0x0030;
const IDC_ARROW: *const u16 = 32512 as *const u16;
const IDC_IBEAM: *const u16 = 32513 as *const u16;
const IDC_HAND: *const u16 = 32649 as *const u16;

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
#[derive(Default)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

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
struct TrackMouseEventStruct {
    cb_size: u32,
    dw_flags: u32,
    hwnd_track: *mut c_void,
    dw_hover_time: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassW(wc: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32, class_name: *const u16, window_name: *const u16, style: u32,
        x: i32, y: i32, w: i32, h: i32, parent: *mut c_void, menu: *mut c_void,
        instance: *mut c_void, param: *mut c_void,
    ) -> *mut c_void;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
    fn SetWindowPos(hwnd: *mut c_void, after: *mut c_void, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn UpdateLayeredWindow(
        hwnd: *mut c_void, hdc_dst: *mut c_void, pt_dst: *const Point, size: *const Size,
        hdc_src: *mut c_void, pt_src: *const Point, cr_key: u32, blend: *const BlendFunction, flags: u32,
    ) -> i32;
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn SystemParametersInfoW(action: u32, param: u32, pv_param: *mut c_void, win_ini: u32) -> i32;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
    fn ScreenToClient(hwnd: *mut c_void, pt: *mut Point) -> i32;
    fn GetCursorPos(pt: *mut Point) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn SetFocus(hwnd: *mut c_void) -> *mut c_void;
    fn SetCapture(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseCapture() -> i32;
    fn GetKeyState(vkey: i32) -> i16;
    fn TrackMouseEvent(tme: *mut TrackMouseEventStruct) -> i32;
    fn LoadCursorW(instance: *mut c_void, name: *const u16) -> *mut c_void;
    fn SetCursor(cursor: *mut c_void) -> *mut c_void;
    fn SetTimer(hwnd: *mut c_void, id: usize, elapse: u32, func: *const c_void) -> usize;
    fn KillTimer(hwnd: *mut c_void, id: usize) -> i32;
    fn DrawTextW(hdc: *mut c_void, text: *const u16, count: i32, rect: *mut Rect, format: u32) -> i32;
    fn OpenClipboard(hwnd: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn PostQuitMessage(code: i32);
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: *mut c_void, bmi: *const BitmapInfoHeader, usage: u32,
        bits: *mut *mut c_void, section: *mut c_void, offset: u32,
    ) -> *mut c_void;
    fn SetTextColor(hdc: *mut c_void, color: u32) -> u32;
    fn SetBkMode(hdc: *mut c_void, mode: i32) -> i32;
    fn CreateFontW(
        h: i32, w: i32, esc: i32, orient: i32, weight: i32,
        italic: u32, underline: u32, strike: u32, charset: u32,
        out_prec: u32, clip_prec: u32, quality: u32, pitch: u32, face: *const u16,
    ) -> *mut c_void;
    fn GetTextExtentPoint32W(hdc: *mut c_void, text: *const u16, len: i32, size: *mut Size) -> i32;
    fn SelectObject(hdc: *mut c_void, obj: *mut c_void) -> *mut c_void;
    fn DeleteObject(obj: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GlobalLock(hmem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hmem: *mut c_void) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_buttons_do_not_overlap_even_compact() {
        for compact in [false, true] {
            let pw = if compact { PILL_COMPACT_W_LOGICAL } else { PILL_W_LOGICAL };
            let btns = button_centers_pill(pw, PILL_H_LOGICAL, compact);
            for i in 0..btns.len() {
                for j in (i + 1)..btns.len() {
                    let dx = (btns[i].1 - btns[j].1).abs();
                    assert!(dx >= 24, "buttons {} and {} too close ({dx}px) in compact={compact}", btns[i].0, btns[j].0);
                }
            }
        }
    }

    #[test]
    fn mute_tooltip_reflects_flag() {
        assert_eq!(tooltip_for_btn(BTN_MUTE, FLAG_VOICE_LIVE, ""), "Mute mic (Ctrl+M)");
        assert_eq!(tooltip_for_btn(BTN_MUTE, FLAG_VOICE_LIVE | FLAG_MIC_MUTED, ""), "Unmute mic (Ctrl+M)");
    }

    #[test]
    fn hit_test_outside_shadow_is_click_through() {
        let (inside, btn, in_text) = hit_test_pill(0, 0);
        assert!(!inside);
        assert_eq!(btn, BTN_NONE);
        assert!(!in_text);
    }

    #[test]
    fn geometry_helpers_never_deadlock_while_state_locked() {
        let _guard = state().lock().unwrap();
        let (pw, ph, pad, _total_w) = pill_dims();
        let _ = win_size();
        let _ = button_centers_pill(pw, ph, false);
        let _ = hit_test_pill(pad + 26, pad + ph / 2);
    }
}
