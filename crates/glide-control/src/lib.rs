//! Live Cursor (smooth cubic-Bézier HID) + Smart Ghost Mode (background
//! A11y/CDP invocation) + human-takeover detection + `<1 s` double-`Esc` kill switch +
//! serialized action execution + guaranteed zero-stuck-input release +
//! Windows secure-desktop / elevated-target privilege guards.

use glide_core::ControlMode;
use glide_native::{CancelToken, MouseButton};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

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

/// RAII guard guaranteeing `glide_native::input_release_all()` runs when a scope exits
/// (on normal completion, error, cancellation, or panic), preventing stuck buttons or keys.
pub struct HeldInputGuard {
    released: bool,
}

impl HeldInputGuard {
    pub fn new() -> Self {
        Self { released: false }
    }

    pub fn release_now(&mut self) {
        if !self.released {
            let _ = glide_native::input_release_all();
            self.released = true;
        }
    }
}

impl Default for HeldInputGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for HeldInputGuard {
    fn drop(&mut self) {
        self.release_now();
    }
}

/// Strictly serializes all desktop actions with lock-free cancellation and automatic
/// release of all held keys/buttons whenever an action errors, cancels, or yields.
pub struct ActionSerializer {
    gate: Mutex<()>,
    cancel: Arc<CancelToken>,
}

impl Default for ActionSerializer {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionSerializer {
    pub fn new() -> Self {
        Self {
            gate: Mutex::new(()),
            cancel: Arc::new(CancelToken::new()),
        }
    }

    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    pub fn reset_cancel(&self) {
        self.cancel.reset();
    }

    /// Emergency stop / interrupt: trips the lock-free cancel token and immediately releases
    /// every tracked mouse button and keyboard virtual key.
    pub fn cancel_and_release_all(&self) {
        self.cancel.cancel();
        let _ = glide_native::input_release_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Executes `f` strictly serialized under `self.gate` and protected by `HeldInputGuard`.
    pub fn run_serialized<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&CancelToken) -> Result<T, String>,
    {
        if self.cancel.is_cancelled() {
            let _ = glide_native::input_release_all();
            return Err("Action cancelled by user or safety guard".into());
        }
        let _lock = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if self.cancel.is_cancelled() {
            let _ = glide_native::input_release_all();
            return Err("Action cancelled before dispatch".into());
        }
        let mut held_guard = HeldInputGuard::new();
        let result = f(&self.cancel);
        if result.is_err() || self.cancel.is_cancelled() {
            held_guard.release_now();
        } else {
            // Even on success, ensure no stray held button/key leaks past an action boundary
            held_guard.release_now();
        }
        result
    }
}

/// Read-only privilege and secure-desktop boundary assessment.
/// Glide strictly respects Windows UIPI and Secure Desktop boundaries and NEVER attempts
/// to bypass elevation or UAC prompts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrivilegeStatus {
    Allowed,
    SecureDesktopActive,
    TargetElevated { pid: u32 },
    UnknownTarget,
}

impl PrivilegeStatus {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    pub fn user_message(&self) -> Option<String> {
        match self {
            Self::Allowed => None,
            Self::SecureDesktopActive => Some(
                "Secure desktop (UAC / lock screen) is active — Glide paused to protect system security."
                    .into(),
            ),
            Self::TargetElevated { pid } => Some(format!(
                "Target window (PID {pid}) runs with elevated administrator privileges — Glide will not inject input across privilege boundaries."
            )),
            Self::UnknownTarget => Some("No valid foreground target window".into()),
        }
    }
}

pub struct PrivilegeGuard;

impl PrivilegeGuard {
    /// Checks whether the active input desktop is secure (UAC/lock screen) or the given
    /// foreground HWND belongs to an elevated process that our non-elevated process must not control.
    pub fn check_target_hwnd(hwnd_raw: usize) -> PrivilegeStatus {
        #[cfg(target_os = "windows")]
        {
            if is_secure_desktop_active_win32() {
                return PrivilegeStatus::SecureDesktopActive;
            }
            if hwnd_raw == 0 {
                return PrivilegeStatus::Allowed;
            }
            if let Some(pid) = is_hwnd_elevated_above_self_win32(hwnd_raw) {
                return PrivilegeStatus::TargetElevated { pid };
            }
            PrivilegeStatus::Allowed
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = hwnd_raw;
            PrivilegeStatus::Allowed
        }
    }

    pub fn check_foreground() -> PrivilegeStatus {
        #[cfg(target_os = "windows")]
        {
            use std::ffi::c_void;
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetForegroundWindow() -> *mut c_void;
            }
            let hwnd = unsafe { GetForegroundWindow() as usize };
            Self::check_target_hwnd(hwnd)
        }
        #[cfg(not(target_os = "windows"))]
        {
            PrivilegeStatus::Allowed
        }
    }
}

#[cfg(target_os = "windows")]
fn is_secure_desktop_active_win32() -> bool {
    use std::ffi::c_void;
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> *mut c_void;
        fn CloseDesktop(hdesk: *mut c_void) -> i32;
    }
    unsafe {
        let h = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if h.is_null() {
            // When UAC / Winlogon / Lock Screen owns the input desktop, OpenInputDesktop fails.
            return true;
        }
        CloseDesktop(h);
        false
    }
}

#[cfg(target_os = "windows")]
fn is_process_elevated_win32(hproc: *mut std::ffi::c_void) -> Option<bool> {
    use std::ffi::c_void;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_ELEVATION_CLASS: u32 = 20;

    #[repr(C)]
    struct TokenElevation {
        token_is_elevated: u32,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(proc_handle: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(
            token: *mut c_void,
            info_class: u32,
            info: *mut c_void,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    unsafe {
        let mut token: *mut c_void = std::ptr::null_mut();
        if OpenProcessToken(hproc, TOKEN_QUERY, &mut token) == 0 || token.is_null() {
            return None;
        }
        let mut elev = TokenElevation { token_is_elevated: 0 };
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TOKEN_ELEVATION_CLASS,
            (&mut elev as *mut TokenElevation).cast::<c_void>(),
            std::mem::size_of::<TokenElevation>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        if ok != 0 {
            Some(elev.token_is_elevated != 0)
        } else {
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn is_hwnd_elevated_above_self_win32(hwnd_raw: usize) -> Option<u32> {
    use std::ffi::c_void;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const ERROR_ACCESS_DENIED: u32 = 5;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentProcessId() -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd_raw as *mut c_void, &mut pid);
        if pid == 0 || pid == GetCurrentProcessId() {
            return None;
        }
        let self_elevated = is_process_elevated_win32(GetCurrentProcess()).unwrap_or(false);
        if self_elevated {
            return None;
        }
        let target = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if target.is_null() {
            if GetLastError() == ERROR_ACCESS_DENIED {
                return Some(pid);
            }
            return None;
        }
        let target_elevated = is_process_elevated_win32(target).unwrap_or(false);
        CloseHandle(target);
        if target_elevated {
            Some(pid)
        } else {
            None
        }
    }
}

/// Detects physical human pointer intervention between Glide steps so Glide yields immediately.
#[derive(Default)]
pub struct LiveTakeoverMonitor {
    last_agent_pos: Option<(i32, i32)>,
    threshold_px: f32,
}

impl LiveTakeoverMonitor {
    pub fn new(threshold_px: f32) -> Self {
        Self {
            last_agent_pos: None,
            threshold_px: threshold_px.max(4.0),
        }
    }

    pub fn record_agent_cursor(&mut self, x: i32, y: i32) {
        self.last_agent_pos = Some((x, y));
    }

    pub fn clear(&mut self) {
        self.last_agent_pos = None;
    }

    /// Returns the cursor displacement in pixels if the user moved the mouse beyond `threshold_px`.
    pub fn check_deviation(&self, observed_x: i32, observed_y: i32) -> Option<f32> {
        let (ax, ay) = self.last_agent_pos?;
        let dx = (observed_x - ax) as f32;
        let dy = (observed_y - ay) as f32;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > self.threshold_px {
            Some(dist)
        } else {
            None
        }
    }

    /// Reads the live Win32 cursor position and checks whether the human moved the mouse.
    #[cfg(target_os = "windows")]
    pub fn check_live_cursor(&self) -> Option<f32> {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(pt: *mut Point) -> i32;
        }
        let mut pt = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } != 0 {
            self.check_deviation(pt.x, pt.y)
        } else {
            None
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn check_live_cursor(&self) -> Option<f32> {
        None
    }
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

/// Native Windows `SendInput` (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`) fast-path
/// backed by the Zig native C ABI v1 layer with automatic held-input cleanup.
#[cfg(target_os = "windows")]
pub fn windows_click_px(x: i32, y: i32, right: bool, double: bool) -> Result<(), String> {
    let priv_status = PrivilegeGuard::check_foreground();
    if let Some(msg) = priv_status.user_message() {
        return Err(msg);
    }
    let _guard = HeldInputGuard::new();
    if glide_native::is_zig_backend_active() {
        let btn = if right { MouseButton::Right } else { MouseButton::Left };
        return glide_native::input_click_px(x, y, btn, double, None).map_err(|e| e.to_string());
    }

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
    if let Some(msg) = PrivilegeGuard::check_target_hwnd(hwnd_raw).user_message() {
        return Err(msg);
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
    if let Some(msg) = PrivilegeGuard::check_target_hwnd(hwnd_raw).user_message() {
        return Err(msg);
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
    fn action_serializer_blocks_when_cancelled_and_releases_inputs() {
        let ser = ActionSerializer::new();
        let ok = ser.run_serialized(|tok| {
            assert!(!tok.is_cancelled());
            Ok(42)
        });
        assert_eq!(ok.unwrap(), 42);
        assert_eq!(glide_native::input_held_count(), 0);

        ser.cancel_and_release_all();
        assert!(ser.is_cancelled());
        let err = ser.run_serialized(|_| Ok(1)).unwrap_err();
        assert!(err.contains("cancelled"));
        assert_eq!(glide_native::input_held_count(), 0);

        ser.reset_cancel();
        assert!(!ser.is_cancelled());
    }

    #[test]
    fn live_takeover_monitor_detects_physical_mouse_move() {
        let mut mon = LiveTakeoverMonitor::new(12.0);
        mon.record_agent_cursor(500, 500);
        assert!(mon.check_deviation(505, 504).is_none());
        let dev = mon.check_deviation(530, 500).expect("30px move must trigger takeover");
        assert!(dev > 29.0);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn privilege_guard_runs_without_error_on_normal_desktop() {
        let status = PrivilegeGuard::check_target_hwnd(0);
        assert_eq!(status, PrivilegeStatus::Allowed);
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
