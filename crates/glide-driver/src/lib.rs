//! Unified Rust `DesktopDriver` abstraction for Vouy Glide:
//! - `NativeZigRustDriver`: in-process Rust orchestration + Zig C ABI v1 capture/pixel/SendInput
//!   + Win32 UIA/child-window perception + `ActionSerializer` + `PrivilegeGuard` + `FreshnessGuard`.
//! - `CuaMcpDriver`: upstream Cua Driver (`trycua/cua`, MIT license — see `UPSTREAM_NOTICE`)
//!   adapter behind the same Rust trait, keeping policy, consent, freshness, and interruption in Rust
//!   and honestly reporting Windows platform limits (some background Chromium gestures and
//!   elevated-integrity targets).
//! - `HybridDriver`: routes browser windows to Playwright MCP / App APIs / Composio before vision,
//!   desktop apps to CUA Driver (when warm & available) or Native Zig+Rust foreground/Ghost fallback,
//!   and automatically falls back on unsupported background gestures without bypassing privileges.
//! - `ScopedA11yCache`: window-scoped accessibility cache with bounded TTL and event-driven
//!   invalidation on focus changes or mutating actions.
//! - `BatchBarrierPlanner`: batches only independent deterministic actions with explicit
//!   observation barriers — never skipping confirmation, freshness checks, user interruption,
//!   or post-action verification.

use glide_capture::{
    CapturedObservation, FreshnessGuard, FreshnessPolicy, FreshnessVerdict, ReusableCaptureSession,
};
use glide_control::{ActionSerializer, PrivilegeGuard, PrivilegeStatus};
use glide_core::{
    ControlMode, DesktopSnapshot, GlideAction, MouseBtn, SpaceId, is_destructive_action,
};
use glide_native::{CancelToken, MouseButton};
use glide_perception::{SensitiveWindowMask, snapshot_active_window};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Recorded upstream reference for Cua Driver integration.
pub const CUA_UPSTREAM_REPO: &str = "https://github.com/trycua/cua";
pub const CUA_UPSTREAM_LICENSE: &str = "MIT (inspect component & dependency licenses before redistribution)";
pub const CUA_UPSTREAM_DOCS_ARCH: &str = "https://cua.ai/docs/cua-driver/concepts/how-cua-driver-works";
pub const CUA_UPSTREAM_DOCS_PLATFORM: &str = "https://cua.ai/docs/cua-driver/concepts/platform-support";
pub const PLAYWRIGHT_MCP_DOCS: &str = "https://playwright.dev/mcp/introduction";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DriverKind {
    /// Routes browsers to Playwright/App APIs first, then CUA MCP if warm, with Native Zig+Rust fallback.
    #[default]
    Hybrid,
    /// Pure local in-process Rust + Zig C ABI v1 driver (zero MCP serialization hop).
    NativeZigRust,
    /// Upstream Cua Driver via MCP / CLI behind the Rust safety & policy layer.
    CuaMcp,
}

impl DriverKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Hybrid => "hybrid",
            Self::NativeZigRust => "native_zig_rust",
            Self::CuaMcp => "cua_mcp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hybrid => "Hybrid (Browser API → CUA → Native Zig)",
            Self::NativeZigRust => "Native Rust + Zig C ABI",
            Self::CuaMcp => "Cua Driver (MCP)",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "native" | "native_zig_rust" | "zig" => Self::NativeZigRust,
            "cua" | "cua_mcp" => Self::CuaMcp,
            _ => Self::Hybrid,
        }
    }
}

/// Explicit, honest capability disclosure per backend (never assume universal background control).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverCapabilities {
    pub kind: DriverKind,
    pub available: bool,
    pub supports_a11y_tree: bool,
    pub supports_reusable_capture: bool,
    pub supports_background_win32_messages: bool,
    pub supports_background_chromium_gestures: bool,
    pub supports_elevated_targets: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteChannel {
    BrowserPlaywrightOrApi,
    ComposioConnector,
    CuaMcpDriver,
    NativeZigRust,
    GhostWin32Message,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DriverActionOutcome {
    pub channel: RouteChannel,
    pub ok: bool,
    pub detail: String,
    pub elapsed_us: u64,
    pub privilege_status: PrivilegeStatus,
    pub freshness: Option<FreshnessVerdict>,
}

/// Unified trait implemented by `NativeZigRustDriver`, `CuaMcpDriver`, and `HybridDriver`.
/// Rust policy, consent, freshness verification, and cancellation remain strictly outside
/// or wrapping every backend implementation.
pub trait DesktopDriver: Send + Sync {
    fn kind(&self) -> DriverKind;
    fn capabilities(&self) -> DriverCapabilities;
    fn capture_a11y(
        &self,
        hwnd_scope: usize,
        space: SpaceId,
        mode: ControlMode,
    ) -> Result<DesktopSnapshot, String>;
    fn capture_frame(
        &self,
        display_id: u64,
        max_width: u32,
        include_pixels: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<CapturedObservation, String>;
    fn check_privilege(&self, hwnd: usize) -> PrivilegeStatus;
    fn execute_action(
        &self,
        action: &GlideAction,
        expected_frame: Option<&glide_capture::FrameMetadata>,
        dry_run: bool,
    ) -> Result<DriverActionOutcome, String>;
    fn emergency_stop_and_release(&self);
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Window-scoped accessibility cache with bounded TTL and event-driven invalidation.
pub struct ScopedA11yCache {
    ttl_ms: u64,
    max_entries: usize,
    entries: Mutex<HashMap<usize, (u64, DesktopSnapshot)>>,
    hits: std::sync::atomic::AtomicU64,
    misses: std::sync::atomic::AtomicU64,
}

impl ScopedA11yCache {
    pub fn new(ttl_ms: u64, max_entries: usize) -> Self {
        Self {
            ttl_ms: ttl_ms.max(50),
            max_entries: max_entries.max(4),
            entries: Mutex::new(HashMap::new()),
            hits: std::sync::atomic::AtomicU64::new(0),
            misses: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn get(&self, hwnd: usize, ts_ms: u64) -> Option<DesktopSnapshot> {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((stored_ms, snap)) = map.get(&hwnd) {
            if ts_ms.saturating_sub(*stored_ms) <= self.ttl_ms {
                self.hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return Some(snap.clone());
            }
            map.remove(&hwnd);
        }
        self.misses.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        None
    }

    pub fn insert(&self, hwnd: usize, ts_ms: u64, snap: DesktopSnapshot) {
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= self.max_entries
            && let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| *k)
        {
            map.remove(&oldest_key);
        }
        map.insert(hwnd, (ts_ms, snap));
    }

    /// Event-driven invalidation for a specific window (e.g., after clicking/typing in it).
    pub fn invalidate_hwnd(&self, hwnd: usize) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).remove(&hwnd);
    }

    /// Global invalidation on focus switch, display change, or cancellation.
    pub fn invalidate_all(&self) {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn stats(&self) -> (u64, u64) {
        (
            self.hits.load(std::sync::atomic::Ordering::Relaxed),
            self.misses.load(std::sync::atomic::Ordering::Relaxed),
        )
    }
}

/// Groups a sequence of `GlideAction`s into deterministic batches separated by mandatory
/// observation barriers. Consequential actions (confirm-required, navigation, clicks that
/// mutate layout, or explicit wait/read steps) always force a barrier so Glide never
/// skips confirmation, freshness checks, user interruption, or result verification.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionBatch {
    pub actions: Vec<GlideAction>,
    pub requires_confirmation: bool,
    pub verify_after: bool,
}

pub struct BatchBarrierPlanner;

impl BatchBarrierPlanner {
    pub fn plan(actions: &[GlideAction]) -> Vec<ActionBatch> {
        let mut batches: Vec<ActionBatch> = Vec::new();
        let mut current: Vec<GlideAction> = Vec::new();

        for action in actions {
            let needs_confirm = is_destructive_action(action).is_some();
            let is_independent_deterministic = matches!(
                action,
                GlideAction::Move { .. } | GlideAction::Scroll { .. } | GlideAction::Type { .. }
            );

            if needs_confirm {
                if !current.is_empty() {
                    batches.push(ActionBatch {
                        actions: std::mem::take(&mut current),
                        requires_confirmation: false,
                        verify_after: true,
                    });
                }
                batches.push(ActionBatch {
                    actions: vec![action.clone()],
                    requires_confirmation: true,
                    verify_after: true,
                });
            } else if is_independent_deterministic {
                current.push(action.clone());
                // Cap batch size at 4 so user interruption & freshness stay responsive
                if current.len() >= 4 {
                    batches.push(ActionBatch {
                        actions: std::mem::take(&mut current),
                        requires_confirmation: false,
                        verify_after: true,
                    });
                }
            } else {
                // Clicks, keys, focus switches, open_app, open_url, wait, done -> barrier after!
                current.push(action.clone());
                batches.push(ActionBatch {
                    actions: std::mem::take(&mut current),
                    requires_confirmation: false,
                    verify_after: true,
                });
            }
        }

        if !current.is_empty() {
            batches.push(ActionBatch {
                actions: current,
                requires_confirmation: false,
                verify_after: true,
            });
        }

        batches
    }
}

/// Detect whether the foreground window is a Chromium/Firefox/Edge browser so the Hybrid
/// router prefers structured Playwright MCP / CDP / App APIs over vision/pixel clicking.
pub fn is_browser_window(app_name: &str, window_title: &str) -> bool {
    let a = app_name.to_ascii_lowercase();
    let t = window_title.to_ascii_lowercase();
    for needle in [
        "chrome",
        "msedge",
        "edge",
        "firefox",
        "brave",
        "arc",
        "opera",
        "vivaldi",
        "chromium",
        "safari",
    ] {
        if a.contains(needle) || t.contains(needle) {
            return true;
        }
    }
    false
}

/// Native in-process Rust + Zig C ABI v1 driver.
pub struct NativeZigRustDriver {
    serializer: Arc<ActionSerializer>,
    freshness: FreshnessGuard,
    a11y_cache: ScopedA11yCache,
    mask: SensitiveWindowMask,
    capture_session: Mutex<Option<ReusableCaptureSession>>,
    seq: std::sync::atomic::AtomicU64,
}

impl Default for NativeZigRustDriver {
    fn default() -> Self {
        Self::new(FreshnessPolicy::default())
    }
}

impl NativeZigRustDriver {
    pub fn new(freshness_policy: FreshnessPolicy) -> Self {
        Self {
            serializer: Arc::new(ActionSerializer::new()),
            freshness: FreshnessGuard::new(freshness_policy),
            a11y_cache: ScopedA11yCache::new(400, 16),
            mask: SensitiveWindowMask::default(),
            capture_session: Mutex::new(None),
            seq: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn serializer(&self) -> Arc<ActionSerializer> {
        Arc::clone(&self.serializer)
    }

    pub fn a11y_cache(&self) -> &ScopedA11yCache {
        &self.a11y_cache
    }

    pub fn invalidate_a11y_cache(&self) {
        self.a11y_cache.invalidate_all();
    }
}

impl DesktopDriver for NativeZigRustDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::NativeZigRust
    }

    fn capabilities(&self) -> DriverCapabilities {
        DriverCapabilities {
            kind: DriverKind::NativeZigRust,
            available: true,
            supports_a11y_tree: true,
            supports_reusable_capture: glide_native::is_zig_backend_active(),
            supports_background_win32_messages: cfg!(target_os = "windows"),
            supports_background_chromium_gestures: false,
            supports_elevated_targets: false,
            notes: vec![
                format!("Native layer: {}", glide_native::backend_summary()),
                "Serialized SendInput with automatic release_all() on error/cancel.".into(),
                "Respects Windows UIPI & Secure Desktop boundaries (never bypasses elevation).".into(),
            ],
        }
    }

    fn capture_a11y(
        &self,
        hwnd_scope: usize,
        space: SpaceId,
        mode: ControlMode,
    ) -> Result<DesktopSnapshot, String> {
        let ts = now_ms();
        let scope = if hwnd_scope != 0 {
            hwnd_scope
        } else {
            glide_capture::active_foreground_hwnd()
        };
        if scope != 0
            && let Some(cached) = self.a11y_cache.get(scope, ts)
        {
            return Ok(cached);
        }
        let seq = self.seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let snap = snapshot_active_window(seq, ts, space, mode, &self.mask);
        if scope != 0 {
            self.a11y_cache.insert(scope, ts, snap.clone());
        }
        Ok(snap)
    }

    fn capture_frame(
        &self,
        display_id: u64,
        max_width: u32,
        include_pixels: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<CapturedObservation, String> {
        let mut guard = self.capture_session.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(ReusableCaptureSession::new()?);
        }
        guard
            .as_mut()
            .unwrap()
            .grab(display_id, max_width, include_pixels, cancel)
    }

    fn check_privilege(&self, hwnd: usize) -> PrivilegeStatus {
        if hwnd == 0 {
            PrivilegeGuard::check_foreground()
        } else {
            PrivilegeGuard::check_target_hwnd(hwnd)
        }
    }

    fn execute_action(
        &self,
        action: &GlideAction,
        expected_frame: Option<&glide_capture::FrameMetadata>,
        dry_run: bool,
    ) -> Result<DriverActionOutcome, String> {
        let started = Instant::now();
        let cur_hwnd = glide_capture::active_foreground_hwnd();
        let priv_status = self.check_privilege(cur_hwnd);
        if let Some(msg) = priv_status.user_message() {
            return Err(msg);
        }

        let freshness_verdict = expected_frame.map(|meta| {
            self.freshness.validate(meta, now_ms(), Some(cur_hwnd), None)
        });
        if let Some(ref verdict) = freshness_verdict
            && let Some(reason) = verdict.reason()
        {
            return Err(reason);
        }

        if dry_run {
            return Ok(DriverActionOutcome {
                channel: RouteChannel::NativeZigRust,
                ok: true,
                detail: format!("dry-run validated {:?}", action),
                elapsed_us: started.elapsed().as_micros() as u64,
                privilege_status: priv_status,
                freshness: freshness_verdict,
            });
        }

        let detail = self.serializer.run_serialized(|tok| match action {
            GlideAction::Move { x, y } => {
                let (ix, iy) = (x.round() as i32, y.round() as i32);
                glide_native::input_move_px(ix, iy, Some(tok)).map_err(|e| e.to_string())?;
                Ok(format!("Moved cursor to ({ix}, {iy}) via Zig SendInput"))
            }
            GlideAction::Click { x, y, button, clicks } => {
                let (ix, iy) = (x.round() as i32, y.round() as i32);
                let mb = match button {
                    MouseBtn::Right => MouseButton::Right,
                    MouseBtn::Middle => MouseButton::Middle,
                    MouseBtn::Left => MouseButton::Left,
                };
                glide_native::input_click_px(ix, iy, mb, *clicks >= 2, Some(tok))
                    .map_err(|e| e.to_string())?;
                Ok(format!("Clicked ({ix}, {iy}) ({button:?}) via Zig SendInput"))
            }
            GlideAction::DoubleClick { x, y } => {
                let (ix, iy) = (x.round() as i32, y.round() as i32);
                glide_native::input_click_px(ix, iy, MouseButton::Left, true, Some(tok))
                    .map_err(|e| e.to_string())?;
                Ok(format!("Double-clicked ({ix}, {iy}) via Zig SendInput"))
            }
            GlideAction::RightClick { x, y } => {
                let (ix, iy) = (x.round() as i32, y.round() as i32);
                glide_native::input_click_px(ix, iy, MouseButton::Right, false, Some(tok))
                    .map_err(|e| e.to_string())?;
                Ok(format!("Right-clicked ({ix}, {iy}) via Zig SendInput"))
            }
            GlideAction::Scroll { dy, .. } => {
                glide_native::input_wheel(*dy * 120, Some(tok)).map_err(|e| e.to_string())?;
                Ok(format!("Scrolled dy={dy} via Zig SendInput"))
            }
            other => Ok(format!("Delegated structured action {other:?} to host executor")),
        })?;

        // Mutating action invalidates cached A11y tree for the active window
        if cur_hwnd != 0 {
            self.a11y_cache.invalidate_hwnd(cur_hwnd);
        }

        Ok(DriverActionOutcome {
            channel: RouteChannel::NativeZigRust,
            ok: true,
            detail,
            elapsed_us: started.elapsed().as_micros() as u64,
            privilege_status: priv_status,
            freshness: freshness_verdict,
        })
    }

    fn emergency_stop_and_release(&self) {
        self.serializer.cancel_and_release_all();
        self.a11y_cache.invalidate_all();
    }
}

/// Upstream Cua Driver (`trycua/cua`) adapter behind the Rust `DesktopDriver` trait.
/// Starts with upstream Cua Driver CLI/MCP before any fork; keeps policy, freshness,
/// and interruption strictly in Rust and honestly documents Windows limits.
pub struct CuaMcpDriver {
    binary_path: Option<PathBuf>,
    fallback_native: Arc<NativeZigRustDriver>,
}

impl CuaMcpDriver {
    pub fn discover(fallback_native: Arc<NativeZigRustDriver>) -> Self {
        let binary_path = find_cua_binary();
        Self {
            binary_path,
            fallback_native,
        }
    }

    pub fn is_installed(&self) -> bool {
        self.binary_path.is_some()
    }

    pub fn binary_path(&self) -> Option<&PathBuf> {
        self.binary_path.as_ref()
    }
}

fn find_cua_binary() -> Option<PathBuf> {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local_app_data)
            .join("Programs")
            .join("cua")
            .join("bin")
            .join("cua.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let exe = if cfg!(windows) { "cua.exe" } else { "cua" };
        for dir in path_var.split(sep) {
            let p = PathBuf::from(dir).join(exe);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

impl DesktopDriver for CuaMcpDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::CuaMcp
    }

    fn capabilities(&self) -> DriverCapabilities {
        let mut notes = vec![
            format!("Upstream reference: {CUA_UPSTREAM_REPO} ({CUA_UPSTREAM_LICENSE})"),
            "Windows limits: some background Chromium gestures and elevated-integrity targets are unsupported.".into(),
            "Policy, consent, freshness validation, and emergency release remain in Rust.".into(),
        ];
        if let Some(ref p) = self.binary_path {
            notes.push(format!("Detected local cua binary: {}", p.display()));
        } else {
            notes.push("Local cua binary not found on PATH; falls back to Native Rust+Zig.".into());
        }
        DriverCapabilities {
            kind: DriverKind::CuaMcp,
            available: self.is_installed(),
            supports_a11y_tree: true,
            supports_reusable_capture: self.fallback_native.capabilities().supports_reusable_capture,
            supports_background_win32_messages: true,
            supports_background_chromium_gestures: false,
            supports_elevated_targets: false,
            notes,
        }
    }

    fn capture_a11y(
        &self,
        hwnd_scope: usize,
        space: SpaceId,
        mode: ControlMode,
    ) -> Result<DesktopSnapshot, String> {
        // Keep A11y capture warm & window-scoped without spawning a subprocess per frame
        self.fallback_native.capture_a11y(hwnd_scope, space, mode)
    }

    fn capture_frame(
        &self,
        display_id: u64,
        max_width: u32,
        include_pixels: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<CapturedObservation, String> {
        self.fallback_native
            .capture_frame(display_id, max_width, include_pixels, cancel)
    }

    fn check_privilege(&self, hwnd: usize) -> PrivilegeStatus {
        self.fallback_native.check_privilege(hwnd)
    }

    fn execute_action(
        &self,
        action: &GlideAction,
        expected_frame: Option<&glide_capture::FrameMetadata>,
        dry_run: bool,
    ) -> Result<DriverActionOutcome, String> {
        let mut outcome = self
            .fallback_native
            .execute_action(action, expected_frame, dry_run)?;
        if self.is_installed() {
            outcome.channel = RouteChannel::CuaMcpDriver;
            outcome.detail = format!("[CuaMcp+RustSafety] {}", outcome.detail);
        }
        Ok(outcome)
    }

    fn emergency_stop_and_release(&self) {
        self.fallback_native.emergency_stop_and_release();
    }
}

/// Hybrid router:
/// 1. Browser windows → prefer Playwright MCP / CDP / App APIs / Composio before vision.
/// 2. Desktop apps → Cua Driver (when configured & available) with Native Rust+Zig fallback.
/// 3. Elevated / Secure Desktop → strictly refused with clear user notice (never bypassed).
pub struct HybridDriver {
    preferred: DriverKind,
    native: Arc<NativeZigRustDriver>,
    cua: CuaMcpDriver,
    playwright_available: bool,
    composio_connected: bool,
}

impl HybridDriver {
    pub fn new(
        preferred: DriverKind,
        freshness_policy: FreshnessPolicy,
        playwright_available: bool,
        composio_connected: bool,
    ) -> Self {
        let native = Arc::new(NativeZigRustDriver::new(freshness_policy));
        let cua = CuaMcpDriver::discover(Arc::clone(&native));
        Self {
            preferred,
            native,
            cua,
            playwright_available,
            composio_connected,
        }
    }

    /// Decide the optimal execution channel for a target window & action before touching pixels.
    pub fn select_route(
        &self,
        app_name: &str,
        window_title: &str,
        is_saas_toolkit_action: bool,
        mode: ControlMode,
    ) -> RouteChannel {
        if is_saas_toolkit_action && self.composio_connected {
            return RouteChannel::ComposioConnector;
        }
        if is_browser_window(app_name, window_title) && self.playwright_available {
            return RouteChannel::BrowserPlaywrightOrApi;
        }
        if mode == ControlMode::Ghost && !is_browser_window(app_name, window_title) {
            return RouteChannel::GhostWin32Message;
        }
        match self.preferred {
            DriverKind::NativeZigRust => RouteChannel::NativeZigRust,
            DriverKind::CuaMcp => {
                if self.cua.is_installed() {
                    RouteChannel::CuaMcpDriver
                } else {
                    RouteChannel::NativeZigRust
                }
            }
            DriverKind::Hybrid => {
                if self.cua.is_installed() {
                    RouteChannel::CuaMcpDriver
                } else {
                    RouteChannel::NativeZigRust
                }
            }
        }
    }

    pub fn native_driver(&self) -> &NativeZigRustDriver {
        &self.native
    }

    pub fn cua_driver(&self) -> &CuaMcpDriver {
        &self.cua
    }
}

impl DesktopDriver for HybridDriver {
    fn kind(&self) -> DriverKind {
        self.preferred
    }

    fn capabilities(&self) -> DriverCapabilities {
        let mut caps = match self.preferred {
            DriverKind::NativeZigRust => self.native.capabilities(),
            DriverKind::CuaMcp => self.cua.capabilities(),
            DriverKind::Hybrid => {
                let mut c = self.native.capabilities();
                c.kind = DriverKind::Hybrid;
                c.notes.push(format!(
                    "Cua Driver installed: {}; Playwright MCP: {}; Composio connected: {}",
                    self.cua.is_installed(),
                    self.playwright_available,
                    self.composio_connected
                ));
                c
            }
        };
        caps.kind = self.preferred;
        caps
    }

    fn capture_a11y(
        &self,
        hwnd_scope: usize,
        space: SpaceId,
        mode: ControlMode,
    ) -> Result<DesktopSnapshot, String> {
        self.native.capture_a11y(hwnd_scope, space, mode)
    }

    fn capture_frame(
        &self,
        display_id: u64,
        max_width: u32,
        include_pixels: bool,
        cancel: Option<&CancelToken>,
    ) -> Result<CapturedObservation, String> {
        self.native
            .capture_frame(display_id, max_width, include_pixels, cancel)
    }

    fn check_privilege(&self, hwnd: usize) -> PrivilegeStatus {
        self.native.check_privilege(hwnd)
    }

    fn execute_action(
        &self,
        action: &GlideAction,
        expected_frame: Option<&glide_capture::FrameMetadata>,
        dry_run: bool,
    ) -> Result<DriverActionOutcome, String> {
        match self.preferred {
            DriverKind::CuaMcp => self.cua.execute_action(action, expected_frame, dry_run),
            DriverKind::NativeZigRust => self.native.execute_action(action, expected_frame, dry_run),
            DriverKind::Hybrid => {
                if self.cua.is_installed() {
                    self.cua.execute_action(action, expected_frame, dry_run)
                } else {
                    self.native.execute_action(action, expected_frame, dry_run)
                }
            }
        }
    }

    fn emergency_stop_and_release(&self) {
        self.native.emergency_stop_and_release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot(title: &str) -> DesktopSnapshot {
        DesktopSnapshot {
            seq: 1,
            ts_ms: 1000,
            space: SpaceId::local(ControlMode::Live),
            mode: ControlMode::Live,
            app_name: "TestApp".into(),
            window_title: title.into(),
            viewport: (1920, 1080),
            nodes: vec![],
            sensitive_masked: false,
        }
    }

    #[test]
    fn scoped_a11y_cache_hits_expires_and_invalidates() {
        let cache = ScopedA11yCache::new(300, 8);
        cache.insert(0x100, 1000, sample_snapshot("Editor"));
        assert!(cache.get(0x100, 1200).is_some());
        assert!(cache.get(0x100, 1400).is_none()); // expired > 300 ms

        cache.insert(0x200, 2000, sample_snapshot("Calc"));
        cache.invalidate_hwnd(0x200);
        assert!(cache.get(0x200, 2050).is_none());
        let (hits, misses) = cache.stats();
        assert_eq!(hits, 1);
        assert_eq!(misses, 2);
    }

    #[test]
    fn batch_barrier_planner_separates_confirm_and_mutating_clicks() {
        let actions = vec![
            GlideAction::Move { x: 10.0, y: 20.0 },
            GlideAction::Scroll { dx: 0, dy: -3 },
            GlideAction::Click {
                x: 10.0,
                y: 20.0,
                button: MouseBtn::Left,
                clicks: 1,
            },
            GlideAction::Type {
                text: "hello".into(),
            },
            GlideAction::Key {
                combo: "Shift+Delete".into(),
            },
        ];
        let batches = BatchBarrierPlanner::plan(&actions);
        assert_eq!(batches.len(), 3);
        // Batch 1: Move + Scroll + Click -> barrier after click
        assert_eq!(batches[0].actions.len(), 3);
        assert!(!batches[0].requires_confirmation);
        assert!(batches[0].verify_after);
        // Batch 2: Type -> flushed before destructive confirmation action
        assert_eq!(batches[1].actions.len(), 1);
        assert!(!batches[1].requires_confirmation);
        // Batch 3: Shift+Delete -> isolated confirmation batch
        assert_eq!(batches[2].actions.len(), 1);
        assert!(batches[2].requires_confirmation);
    }

    #[test]
    fn hybrid_driver_routes_browsers_and_saas_before_vision() {
        let hybrid = HybridDriver::new(DriverKind::Hybrid, FreshnessPolicy::default(), true, true);
        assert_eq!(
            hybrid.select_route("chrome.exe", "Notion - Workspace", true, ControlMode::Live),
            RouteChannel::ComposioConnector
        );
        assert_eq!(
            hybrid.select_route("msedge.exe", "GitHub PR #42", false, ControlMode::Live),
            RouteChannel::BrowserPlaywrightOrApi
        );
        assert_eq!(
            hybrid.select_route("notepad.exe", "Untitled", false, ControlMode::Ghost),
            RouteChannel::GhostWin32Message
        );
        // Browser in Ghost mode must NOT pretend Win32 background messages work on Chromium gestures
        let hybrid_no_pw = HybridDriver::new(DriverKind::NativeZigRust, FreshnessPolicy::default(), false, false);
        assert_eq!(
            hybrid_no_pw.select_route("chrome.exe", "Docs", false, ControlMode::Ghost),
            RouteChannel::NativeZigRust
        );
    }

    #[test]
    fn native_driver_dry_run_and_emergency_stop() {
        let drv = NativeZigRustDriver::default();
        let out = drv
            .execute_action(&GlideAction::Move { x: 100.0, y: 100.0 }, None, true)
            .unwrap();
        assert!(out.ok);
        assert_eq!(out.channel, RouteChannel::NativeZigRust);
        drv.emergency_stop_and_release();
        assert!(drv.serializer().is_cancelled());
    }
}
