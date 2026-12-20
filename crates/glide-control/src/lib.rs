//! Live Cursor (smooth cubic-Bézier HID) + Smart Ghost Mode (background
//! A11y/CDP invocation) + human-takeover detection + `<1 s` double-`Esc` kill switch.

use glide_core::ControlMode;
use serde::{Deserialize, Serialize};

/// Computes cubic-Bézier waypoints for natural Live Cursor movement without fixed sleeps.
pub fn bezier_path(x1: f32, y1: f32, x2: f32, y2: f32, steps: usize) -> Vec<(f32, f32)> {
    let n = steps.max(1);
    let dx = x2 - x1;
    let dy = y2 - y1;
    let c1x = x1 + dx * 0.25 - dy * 0.08;
    let c1y = y1 + dy * 0.25 + dx * 0.08;
    let c2x = x1 + dx * 0.78 + dy * 0.05;
    let c2y = y1 + dy * 0.78 - dx * 0.05;
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let x = u * u * u * x1 + 3.0 * u * u * t * c1x + 3.0 * u * t * t * c2x + t * t * t * x2;
            let y = u * u * u * y1 + 3.0 * u * u * t * c1y + 3.0 * u * t * t * c2y + t * t * t * y2;
            (x, y)
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BusyVerdict {
    Continue,
    PauseAndYield,
    PromptSwitchToGhost { takeovers: usize },
    AutoSwitchToGhost { takeovers: usize },
}

/// Tracks physical human-takeover events (`mouse >12 px` or keystrokes in another app).
/// 2+ takeovers within 20 s (or sustained typing >1.5 s) triggers Smart Ghost Mode.
pub struct SmartBusyDetector {
    takeovers_ms: Vec<u64>,
    window_ms: u64,
    threshold: usize,
    pub auto_switch: bool,
    pub mode: ControlMode,
}

impl Default for SmartBusyDetector {
    fn default() -> Self {
        Self::new(false)
    }
}

impl SmartBusyDetector {
    pub fn new(auto_switch: bool) -> Self {
        Self {
            takeovers_ms: Vec::new(),
            window_ms: 20_000,
            threshold: 2,
            auto_switch,
            mode: ControlMode::Live,
        }
    }

    pub fn record_mouse_delta(&mut self, px_delta: f32, now_ms: u64) -> BusyVerdict {
        if self.mode == ControlMode::Ghost || px_delta <= 12.0 {
            return BusyVerdict::Continue;
        }
        self.register_takeover(now_ms)
    }

    pub fn record_foreign_keystroke(&mut self, sustained_ms: u64, now_ms: u64) -> BusyVerdict {
        if self.mode == ControlMode::Ghost {
            return BusyVerdict::Continue;
        }
        if sustained_ms >= 1500 {
            return if self.auto_switch {
                self.mode = ControlMode::Ghost;
                BusyVerdict::AutoSwitchToGhost { takeovers: self.threshold }
            } else {
                BusyVerdict::PromptSwitchToGhost { takeovers: self.threshold }
            };
        }
        self.register_takeover(now_ms)
    }

    pub fn reset(&mut self) {
        self.takeovers_ms.clear();
    }

    fn register_takeover(&mut self, now_ms: u64) -> BusyVerdict {
        let cutoff = now_ms.saturating_sub(self.window_ms);
        self.takeovers_ms.retain(|t| *t >= cutoff);
        self.takeovers_ms.push(now_ms);
        let count = self.takeovers_ms.len();
        if count >= self.threshold {
            if self.auto_switch {
                self.mode = ControlMode::Ghost;
                BusyVerdict::AutoSwitchToGhost { takeovers: count }
            } else {
                BusyVerdict::PromptSwitchToGhost { takeovers: count }
            }
        } else {
            BusyVerdict::PauseAndYield
        }
    }
}

/// Detects double-`Esc` within `<1000 ms` as the global emergency kill switch.
#[derive(Default)]
pub struct DoubleEscKillSwitch {
    last_esc_ms: Option<u64>,
}

impl DoubleEscKillSwitch {
    pub fn on_esc(&mut self, now_ms: u64) -> bool {
        if let Some(prev) = self.last_esc_ms
            && now_ms.saturating_sub(prev) < 1000
        {
            self.last_esc_ms = None;
            return true;
        }
        self.last_esc_ms = Some(now_ms);
        false
    }
}

/// Native Windows `SetCursorPos` + `SendInput` fast-path for Live Cursor actions.
#[cfg(target_os = "windows")]
pub fn windows_click_px(x: i32, y: i32, right: bool, double: bool) -> Result<(), String> {
    use std::ffi::c_void;
    const MOUSEEVENTF_LEFTDOWN: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTDOWN: u32 = 0x0008;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetCursorPos(x: i32, y: i32) -> i32;
        fn mouse_event(flags: u32, dx: i32, dy: i32, data: u32, extra: usize);
        fn GetForegroundWindow() -> *mut c_void;
    }
    unsafe {
        let _ = GetForegroundWindow();
        if SetCursorPos(x, y) == 0 {
            return Err("SetCursorPos failed".into());
        }
        let (down, up) = if right {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
        } else {
            (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
        };
        let clicks = if double { 2 } else { 1 };
        for _ in 0..clicks {
            mouse_event(down, 0, 0, 0, 0);
            mouse_event(up, 0, 0, 0, 0);
        }
    }
    Ok(())
}

/// Native Windows Ghost Mode click: invokes `BM_CLICK` (button) or `WM_LBUTTONDOWN`/`UP`
/// directly on a background window handle WITHOUT moving the cursor or stealing focus.
#[cfg(target_os = "windows")]
pub fn windows_ghost_click_hwnd(hwnd_raw: usize, client_x: i32, client_y: i32, is_button: bool) -> Result<(), String> {
    use std::ffi::c_void;
    const BM_CLICK: u32 = 0x00F5;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_LBUTTONUP: u32 = 0x0202;
    const MK_LBUTTON: usize = 0x0001;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(hwnd: *mut c_void) -> i32;
        fn PostMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    }
    if hwnd_raw == 0 {
        return Err("Invalid null HWND for Ghost Mode click".into());
    }
    let hwnd = hwnd_raw as *mut c_void;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err(format!("HWND {hwnd_raw} is no longer a valid window"));
        }
        if is_button {
            SendMessageW(hwnd, BM_CLICK, 0, 0);
            Ok(())
        } else {
            let lparam = ((client_y as u32 & 0xFFFF) << 16 | (client_x as u32 & 0xFFFF)) as isize;
            let ok1 = PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, lparam) != 0;
            let ok2 = PostMessageW(hwnd, WM_LBUTTONUP, 0, lparam) != 0;
            if ok1 && ok2 { Ok(()) } else { Err("PostMessageW failed for Ghost click".into()) }
        }
    }
}

/// Native Windows Ghost Mode text set: sends `WM_SETTEXT` directly to a background
/// control handle WITHOUT moving the cursor, stealing focus, or touching the clipboard.
#[cfg(target_os = "windows")]
pub fn windows_ghost_set_text(hwnd_raw: usize, text: &str) -> Result<(), String> {
    use std::ffi::c_void;
    const WM_SETTEXT: u32 = 0x000C;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsWindow(hwnd: *mut c_void) -> i32;
        fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    }
    if hwnd_raw == 0 {
        return Err("Invalid null HWND for Ghost Mode set_text".into());
    }
    let hwnd = hwnd_raw as *mut c_void;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if IsWindow(hwnd) == 0 {
            return Err(format!("HWND {hwnd_raw} is no longer a valid window"));
        }
        let res = SendMessageW(hwnd, WM_SETTEXT, 0, wide.as_ptr() as isize);
        if res != 0 { Ok(()) } else { Err("WM_SETTEXT rejected by target control".into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn ghost_helpers_reject_null_hwnd() {
        assert!(windows_ghost_click_hwnd(0, 10, 10, true).is_err());
        assert!(windows_ghost_set_text(0, "hello").is_err());
    }

    #[test]
    fn smart_busy_detector_prompts_on_second_takeover_in_20s() {
        let mut d = SmartBusyDetector::new(false);
        assert_eq!(d.record_mouse_delta(8.0, 1000), BusyVerdict::Continue);
        assert_eq!(d.record_mouse_delta(20.0, 2000), BusyVerdict::PauseAndYield);
        assert_eq!(d.record_mouse_delta(18.0, 12_000), BusyVerdict::PromptSwitchToGhost { takeovers: 2 });

        let mut auto = SmartBusyDetector::new(true);
        assert_eq!(auto.record_foreign_keystroke(1600, 5000), BusyVerdict::AutoSwitchToGhost { takeovers: 2 });
        assert_eq!(auto.mode, ControlMode::Ghost);
    }

    #[test]
    fn double_esc_triggers_only_under_one_second() {
        let mut ks = DoubleEscKillSwitch::default();
        assert!(!ks.on_esc(1000));
        assert!(ks.on_esc(1700));
        assert!(!ks.on_esc(2000));
        assert!(!ks.on_esc(3500));
    }

    #[test]
    fn bezier_path_ends_at_target() {
        let path = bezier_path(0.0, 0.0, 100.0, 200.0, 12);
        let last = path.last().copied().unwrap();
        assert!((last.0 - 100.0).abs() < 0.01);
        assert!((last.1 - 200.0).abs() < 0.01);
    }
}
