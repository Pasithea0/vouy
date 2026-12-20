//! Vision-free Semantic Screen Graph ("Desktop DOM") engine.
//!
//! Combines native OS Accessibility trees (macOS `AXUIElement`, Windows
//! `IUIAutomation` / Win32, Linux `AT-SPI2` + compositor IPC), Browser CDP
//! snapshots, sparse-app local OCR (`ocrs` adapter), sensitive-window masking,
//! and incremental DOM diffing (`~350 tokens` full, `~50–150 tokens` diff).

pub mod cdp;
pub mod differ;
pub mod mask;
pub mod ocr;

use glide_core::{ControlMode, DesktopNode, DesktopSnapshot, NodeRole, NodeSource, RectI32, SpaceId};

pub use cdp::{CdpTarget, build_ax_tree_request, build_dom_snapshot_request, parse_cdp_targets};
pub use differ::DomDiffer;
pub use mask::SensitiveWindowMask;
pub use ocr::{OcrEngine, OcrRegion, SparseOcrAdapter};

/// Capture the active desktop window's Semantic Screen Graph in milliseconds.
pub fn snapshot_active_window(
    seq: u64,
    ts_ms: u64,
    space: SpaceId,
    mode: ControlMode,
    mask: &SensitiveWindowMask,
) -> DesktopSnapshot {
    let (app_name, window_title, viewport, mut nodes) = capture_platform_window();
    let sensitive_masked = mask.is_sensitive(&app_name, &window_title);
    if sensitive_masked {
        nodes.clear();
    }
    // Assign deterministic IDs e1..eN
    for (idx, node) in nodes.iter_mut().enumerate() {
        if node.id.is_empty() {
            node.id = format!("e{}", idx + 1);
        }
    }
    DesktopSnapshot {
        seq,
        ts_ms,
        space,
        mode,
        app_name,
        window_title,
        viewport,
        nodes,
        sensitive_masked,
    }
}

/// Fuzzy-match a spoken/typed element label against the live snapshot (Tier 1, `<40 ms`, 0 tokens).
pub fn find_best_node<'a>(snapshot: &'a DesktopSnapshot, query: &str) -> Option<&'a DesktopNode> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() || snapshot.sensitive_masked {
        return None;
    }
    let mut best: Option<(&DesktopNode, f32)> = None;
    for node in &snapshot.nodes {
        let name = node.name.to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let mut score = if name == q {
            1.0
        } else if name.contains(&q) {
            0.88 - ((name.len().saturating_sub(q.len())) as f32 * 0.005).min(0.25)
        } else {
            token_overlap(&q, &name)
        };
        if matches!(
            node.role,
            NodeRole::Button | NodeRole::Link | NodeRole::MenuItem | NodeRole::Toggle | NodeRole::Checkbox | NodeRole::Input
        ) {
            score += 0.06;
        }
        if score >= 0.55 && best.map(|(_, s)| score > s).unwrap_or(true) {
            best = Some((node, score));
        }
    }
    best.map(|(n, _)| n)
}

fn token_overlap(a: &str, b: &str) -> f32 {
    let ta: Vec<&str> = a.split_whitespace().collect();
    if ta.is_empty() {
        return 0.0;
    }
    let hits = ta.iter().filter(|t| b.contains(*t)).count();
    hits as f32 / ta.len() as f32 * 0.8
}

#[cfg(target_os = "windows")]
fn capture_platform_window() -> (String, String, (u32, u32), Vec<DesktopNode>) {
    use std::ffi::c_void;
    use std::sync::Mutex;

    #[repr(C)]
    #[derive(Default, Copy, Clone)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    type EnumChildProc = unsafe extern "system" fn(hwnd: *mut c_void, lparam: isize) -> i32;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowTextW(hwnd: *mut c_void, buf: *mut u16, max_count: i32) -> i32;
        fn GetWindowTextLengthW(hwnd: *mut c_void) -> i32;
        fn GetClassNameW(hwnd: *mut c_void, buf: *mut u16, max_count: i32) -> i32;
        fn GetWindowRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
        fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        fn IsWindowEnabled(hwnd: *mut c_void) -> i32;
        fn EnumChildWindows(parent: *mut c_void, func: EnumChildProc, lparam: isize) -> i32;
        fn GetSystemMetrics(index: i32) -> i32;
    }

    fn read_text(hwnd: *mut c_void) -> String {
        unsafe {
            let len = GetWindowTextLengthW(hwnd);
            if len <= 0 || len > 512 {
                return String::new();
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
            if got <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..got as usize]).trim().to_string()
        }
    }

    fn read_class(hwnd: *mut c_void) -> String {
        unsafe {
            let mut buf = [0u16; 128];
            let got = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if got <= 0 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..got as usize])
        }
    }

    static COLLECT: Mutex<Vec<DesktopNode>> = Mutex::new(Vec::new());

    unsafe extern "system" fn visit_child(hwnd: *mut c_void, _lparam: isize) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let name = read_text(hwnd);
            let cls = read_class(hwnd).to_ascii_lowercase();
            let role = if cls.contains("button") {
                NodeRole::Button
            } else if cls.contains("edit") || cls.contains("richedit") {
                NodeRole::Input
            } else if cls.contains("combo") {
                NodeRole::ComboBox
            } else if cls.contains("list") {
                NodeRole::List
            } else if cls.contains("static") {
                NodeRole::Text
            } else {
                NodeRole::Group
            };
            if name.is_empty() && matches!(role, NodeRole::Group | NodeRole::Text) {
                return 1;
            }
            let mut r = Rect::default();
            if GetWindowRect(hwnd, &mut r) == 0 {
                return 1;
            }
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            if w <= 2 || h <= 2 {
                return 1;
            }
            let mut actions = Vec::new();
            if IsWindowEnabled(hwnd) != 0 {
                match role {
                    NodeRole::Button => actions.push(glide_core::NodeAction::Press),
                    NodeRole::Input => {
                        actions.push(glide_core::NodeAction::SetValue);
                        actions.push(glide_core::NodeAction::Focus);
                    }
                    _ => actions.push(glide_core::NodeAction::Focus),
                }
            }
            if let Ok(mut list) = COLLECT.lock() {
                if list.len() >= 180 {
                    return 0;
                }
                list.push(DesktopNode {
                    id: String::new(),
                    role,
                    name,
                    value: None,
                    bounds: RectI32 { x: r.left, y: r.top, w, h },
                    actions,
                    source: NodeSource::Uia,
                    parent_id: None,
                });
            }
            1
        }
    }

    unsafe {
        let fg = GetForegroundWindow();
        let sw = GetSystemMetrics(0).max(640) as u32;
        let sh = GetSystemMetrics(1).max(480) as u32;
        if fg.is_null() {
            return ("Desktop".into(), String::new(), (sw, sh), Vec::new());
        }
        let title = read_text(fg);
        let app = read_class(fg);
        if let Ok(mut list) = COLLECT.lock() {
            list.clear();
        }
        EnumChildWindows(fg, visit_child, 0);
        let nodes = COLLECT.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        (app, title, (sw, sh), nodes)
    }
}

#[cfg(not(target_os = "windows"))]
fn capture_platform_window() -> (String, String, (u32, u32), Vec<DesktopNode>) {
    // macOS AXUIElement FFI is provided by `app/apple/glide_hud.swift` via `app/src/preview.rs`.
    // Linux AT-SPI2 / compositor IPC is bridged via `app/src/computer.rs` & `cu_linux_daemon.py`.
    ("Desktop".into(), String::new(), (1440, 900), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use glide_core::NodeAction;

    #[test]
    fn tier1_fuzzy_lookup_prefers_exact_button_match() {
        let snap = DesktopSnapshot {
            seq: 1,
            ts_ms: 0,
            space: SpaceId::default(),
            mode: ControlMode::Ghost,
            app_name: "Notion".into(),
            window_title: "Invoice Q4".into(),
            viewport: (1440, 900),
            sensitive_masked: false,
            nodes: vec![
                DesktopNode {
                    id: "e1".into(),
                    role: NodeRole::Text,
                    name: "Export PDF instructions".into(),
                    value: None,
                    bounds: RectI32 { x: 0, y: 0, w: 100, h: 20 },
                    actions: vec![],
                    source: NodeSource::Ax,
                    parent_id: None,
                },
                DesktopNode {
                    id: "e2".into(),
                    role: NodeRole::Button,
                    name: "Export PDF".into(),
                    value: None,
                    bounds: RectI32 { x: 1300, y: 30, w: 90, h: 28 },
                    actions: vec![NodeAction::Press],
                    source: NodeSource::Ax,
                    parent_id: None,
                },
            ],
        };
        assert_eq!(find_best_node(&snap, "export pdf").unwrap().id, "e2");
    }
}
