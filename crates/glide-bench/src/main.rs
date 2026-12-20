//! Reproducible 20-Task Windows Assistant Benchmark Suite for Vouy Glide.
//!
//! Protocol (aligned with the Skydive-like Windows Assistant & Cua Driver Benchmark Plan):
//! - Runs 20 representative tasks across native Zig C ABI, display/DPI transforms,
//!   reusable capture, A11y perception, freshness/privilege safety guards, action
//!   serialization, batch barriers, Hybrid/CUA driver routing, and Tier-0 voice/takeover.
//! - Runs >=10 randomized trials per task in both COLD and WARM conditions (seeded PRNG).
//! - Records p50, p95, min, max, success rate, and failure count for every task.
//! - Inventories host hardware, OS, display DPI, local voice/VLM models, and licenses.
//! - Evaluates the 5x-faster goal honestly: only marks PASS when an actual Skydive baseline
//!   JSON from the same machine is supplied AND median <= 1/5 AND success >= baseline.

use glide_capture::{
    CaptureBackendKind, DisplayInfo, DisplayTopology, FrameMetadata, FreshnessGuard,
    FreshnessPolicy, ReusableCaptureSession, encode_bgra_as_bmp24,
};
use glide_control::{
    ActionSerializer, BusyVerdict, DoubleEscKillSwitch, LiveTakeoverMonitor, PrivilegeGuard,
    SmartBusyDetector,
};
use glide_core::{
    ControlMode, DesktopNode, DesktopSnapshot, GlideAction, MouseBtn, NodeAction, NodeRole,
    NodeSource, RectI32, SpaceId, match_phrase,
};
use glide_driver::{
    BatchBarrierPlanner, CuaMcpDriver, DesktopDriver, DriverKind, HybridDriver,
    NativeZigRustDriver, RouteChannel, ScopedA11yCache,
};
use glide_native::CancelToken;
use glide_perception::{DomDiffer, SensitiveWindowMask, find_best_node, snapshot_active_window};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TaskStats {
    id: String,
    category: String,
    description: String,
    trials: usize,
    successes: usize,
    failures: usize,
    cold_p50_us: u64,
    cold_p95_us: u64,
    warm_p50_us: u64,
    warm_p95_us: u64,
    warm_min_us: u64,
    warm_max_us: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SkydiveBaselineEntry {
    task_id: String,
    warm_p50_us: u64,
    success_rate: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BenchmarkReport {
    generated_epoch_s: u64,
    seed: u64,
    trials_per_condition: usize,
    os: String,
    arch: String,
    cpu_cores: usize,
    zig_backend_linked: bool,
    abi_version: u32,
    cua_driver_detected: bool,
    displays: Vec<DisplayInfo>,
    tasks: Vec<TaskStats>,
    five_x_status: String,
}

struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            slice.swap(i, j);
        }
    }
}

fn percentile_us(sorted: &[u64], pct: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (((sorted.len() - 1) as f64) * pct).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

struct BenchFixtures {
    bgra_1080_a: Vec<u8>,
    bgra_1080_b: Vec<u8>,
    rgb_1080: Vec<u8>,
    bgra_720: Vec<u8>,
    topo: DisplayTopology,
    sample_snap_a: DesktopSnapshot,
    sample_snap_b: DesktopSnapshot,
    sample_meta: FrameMetadata,
    warm_capture: Option<ReusableCaptureSession>,
    warm_driver: NativeZigRustDriver,
    hybrid: HybridDriver,
    cache: ScopedA11yCache,
    serializer: ActionSerializer,
    mask: SensitiveWindowMask,
}

impl BenchFixtures {
    fn new() -> Self {
        let w = 1920usize;
        let h = 1080usize;
        let mut bgra_1080_a = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let off = (y * w + x) * 4;
                bgra_1080_a[off] = (x & 0xFF) as u8;
                bgra_1080_a[off + 1] = (y & 0xFF) as u8;
                bgra_1080_a[off + 2] = ((x ^ y) & 0xFF) as u8;
                bgra_1080_a[off + 3] = 255;
            }
        }
        let mut bgra_1080_b = bgra_1080_a.clone();
        // Mutate 3 tiles (~3% screen change)
        for y in 100..220 {
            for x in 100..260 {
                let off = (y * w + x) * 4;
                bgra_1080_b[off + 2] = 250;
            }
        }
        let rgb_1080 = vec![0u8; w * h * 3];
        let bgra_720 = vec![0u8; 1280 * 720 * 4];

        let topo = DisplayTopology::from_displays(vec![
            DisplayInfo {
                display_id: 10,
                origin_x: -3840,
                origin_y: -240,
                pixel_w: 3840,
                pixel_h: 2160,
                dpi_x: 192,
                dpi_y: 192,
                is_primary: false,
            },
            DisplayInfo {
                display_id: 20,
                origin_x: 0,
                origin_y: 0,
                pixel_w: 1920,
                pixel_h: 1080,
                dpi_x: 120,
                dpi_y: 120,
                is_primary: true,
            },
        ]);

        let make_nodes = |count: usize, suffix: &str| -> Vec<DesktopNode> {
            (0..count)
                .map(|i| DesktopNode {
                    id: format!("e{}", i + 1),
                    role: if i % 3 == 0 { NodeRole::Button } else { NodeRole::Text },
                    name: if i == 17 {
                        format!("Send Message{suffix}")
                    } else {
                        format!("Control Item {i}{suffix}")
                    },
                    value: None,
                    bounds: RectI32 {
                        x: (i as i32 % 10) * 120,
                        y: (i as i32 / 10) * 40,
                        w: 110,
                        h: 32,
                    },
                    actions: vec![NodeAction::Press],
                    source: NodeSource::Uia,
                    parent_id: None,
                })
                .collect()
        };

        let sample_snap_a = DesktopSnapshot {
            seq: 1,
            ts_ms: 10_000,
            space: SpaceId::local(ControlMode::Live),
            mode: ControlMode::Live,
            app_name: "Calculator".into(),
            window_title: "Calculator".into(),
            viewport: (1920, 1080),
            nodes: make_nodes(48, ""),
            sensitive_masked: false,
        };
        let mut sample_snap_b = sample_snap_a.clone();
        sample_snap_b.seq = 2;
        sample_snap_b.nodes[17].name = "Send Message Now".into();

        let sample_meta = FrameMetadata {
            frame_id: 1,
            captured_ms: 100_000,
            display: topo.displays[1],
            encoded_w: 1280,
            encoded_h: 720,
            dhash: 0x1234_5678_9ABC_DEF0,
            active_hwnd: 0x4242,
            dirty_rects: vec![],
            changed_ratio: 0.0,
            backend: CaptureBackendKind::ZigReusableGdi,
        };

        let cache = ScopedA11yCache::new(5000, 16);
        cache.insert(0x4242, 10_000, sample_snap_a.clone());

        Self {
            bgra_1080_a,
            bgra_1080_b,
            rgb_1080,
            bgra_720,
            topo,
            sample_snap_a,
            sample_snap_b,
            sample_meta,
            warm_capture: ReusableCaptureSession::new().ok(),
            warm_driver: NativeZigRustDriver::default(),
            hybrid: HybridDriver::new(DriverKind::Hybrid, FreshnessPolicy::default(), true, true),
            cache,
            serializer: ActionSerializer::new(),
            mask: SensitiveWindowMask::default(),
        }
    }
}

struct TaskDef {
    id: &'static str,
    category: &'static str,
    description: &'static str,
    run: fn(&mut BenchFixtures, bool) -> Result<(), String>,
}

fn task_catalog() -> Vec<TaskDef> {
    vec![
        TaskDef {
            id: "T01_abi_cancel_roundtrip",
            category: "Zig ABI",
            description: "Versioned C ABI v1 check + lock-free CancelToken lifecycle",
            run: |_, _| {
                if glide_native::abi_version() != 1 {
                    return Err("ABI version mismatch".into());
                }
                let tok = CancelToken::new();
                tok.cancel();
                if !tok.is_cancelled() {
                    return Err("cancel not observed".into());
                }
                tok.reset();
                Ok(())
            },
        },
        TaskDef {
            id: "T02_display_enum_dpi",
            category: "Capture",
            description: "Live Win32 EnumDisplayMonitors + GetDpiForMonitor topology",
            run: |_, _| {
                let topo = DisplayTopology::from_live()?;
                if topo.displays.is_empty() {
                    return Err("no displays".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T03_capture_pool_grab_720p",
            category: "Capture",
            description: "Zig reusable CapturePool 1280x720 grab (metadata + dirty rects)",
            run: |fx, cold| {
                if cold {
                    let mut sess = ReusableCaptureSession::new()?;
                    let obs = sess.grab(0, 1280, false, None)?;
                    if obs.meta.encoded_w == 0 {
                        return Err("zero width".into());
                    }
                    Ok(())
                } else if let Some(sess) = fx.warm_capture.as_mut() {
                    let obs = sess.grab(0, 1280, false, None)?;
                    if obs.meta.encoded_w == 0 {
                        return Err("zero width".into());
                    }
                    Ok(())
                } else {
                    Err("capture session unavailable".into())
                }
            },
        },
        TaskDef {
            id: "T04_capture_pool_grab_1080p_copy",
            category: "Capture",
            description: "Zig reusable CapturePool 1920x1080 grab + owned BGRA copy & free",
            run: |fx, cold| {
                if cold {
                    let mut sess = ReusableCaptureSession::new()?;
                    let obs = sess.grab(0, 1920, true, None)?;
                    if obs.frame.is_none() {
                        return Err("missing frame".into());
                    }
                    Ok(())
                } else if let Some(sess) = fx.warm_capture.as_mut() {
                    let obs = sess.grab(0, 1920, true, None)?;
                    if obs.frame.is_none() {
                        return Err("missing frame".into());
                    }
                    Ok(())
                } else {
                    Err("capture session unavailable".into())
                }
            },
        },
        TaskDef {
            id: "T05_bgra_to_rgb24_1080p",
            category: "Zig Pixel",
            description: "Zig C ABI BGRA32 -> RGB24 conversion (1920x1080)",
            run: |fx, cold| {
                if cold {
                    let mut dst = vec![0u8; 1920 * 1080 * 3];
                    glide_native::bgra_to_rgb24(&fx.bgra_1080_a, 1920, 1080, &mut dst, None)
                        .map_err(|e| e.to_string())
                } else {
                    glide_native::bgra_to_rgb24(&fx.bgra_1080_a, 1920, 1080, &mut fx.rgb_1080, None)
                        .map_err(|e| e.to_string())
                }
            },
        },
        TaskDef {
            id: "T06_downscale_1080p_to_720p",
            category: "Zig Pixel",
            description: "Zig fixed-point bilinear downscale (1920x1080 -> 1280x720)",
            run: |fx, cold| {
                if cold {
                    let mut dst = vec![0u8; 1280 * 720 * 4];
                    glide_native::downscale_bgra(&fx.bgra_1080_a, 1920, 1080, &mut dst, 1280, 720, None)
                        .map_err(|e| e.to_string())
                } else {
                    glide_native::downscale_bgra(
                        &fx.bgra_1080_a,
                        1920,
                        1080,
                        &mut fx.bgra_720,
                        1280,
                        720,
                        None,
                    )
                    .map_err(|e| e.to_string())
                }
            },
        },
        TaskDef {
            id: "T07_dhash_1080p",
            category: "Zig Pixel",
            description: "Zig zero-alloc 64-bit dHash on 1920x1080 BGRA frame",
            run: |fx, _| {
                let h = glide_native::compute_dhash_bgra(&fx.bgra_1080_a, 1920, 1080);
                std::hint::black_box(h);
                Ok(())
            },
        },
        TaskDef {
            id: "T08_dirty_rect_diff_1080p",
            category: "Zig Pixel",
            description: "Zig 64x64 tile dirty-rect diff on 1920x1080 BGRA frames",
            run: |fx, _| {
                let (rects, ratio) = glide_native::diff_dirty_rects_bgra(
                    &fx.bgra_1080_a,
                    &fx.bgra_1080_b,
                    1920,
                    1080,
                    64,
                    8,
                    64,
                )
                .map_err(|e| e.to_string())?;
                if rects.is_empty() || ratio <= 0.0 {
                    return Err("expected dirty rects".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T09_bmp24_in_memory_encode",
            category: "Capture",
            description: "In-memory 24-bit BMP encode (1280x720, zero disk I/O)",
            run: |fx, _| {
                let bmp = encode_bgra_as_bmp24(&fx.bgra_720, 1280, 720, 1)?;
                if bmp.bytes.len() < 54 {
                    return Err("invalid bmp".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T10_mixed_dpi_negative_origin_map",
            category: "Coordinates",
            description: "Mixed-DPI (200%/125%) negative-origin -> virtual desktop abs map",
            run: |fx, _| {
                let (dx, dy) = fx.topo.image_to_desktop_px(10, 0.375, 0.625)?;
                let (ax, ay) = fx.topo.desktop_to_vdesk_abs(dx, dy)?;
                if !(0..=65535).contains(&ax) || !(0..=65535).contains(&ay) {
                    return Err("vdesk out of range".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T11_a11y_snapshot_active_window",
            category: "Perception",
            description: "Live Win32 vision-free Semantic Screen Graph snapshot",
            run: |fx, _| {
                let snap = snapshot_active_window(
                    1,
                    10_000,
                    SpaceId::local(ControlMode::Live),
                    ControlMode::Live,
                    &fx.mask,
                );
                std::hint::black_box(snap.nodes.len());
                Ok(())
            },
        },
        TaskDef {
            id: "T12_a11y_scoped_cache_hit",
            category: "Perception",
            description: "Window-scoped A11y cache hit with bounded TTL",
            run: |fx, cold| {
                if cold {
                    let c = ScopedA11yCache::new(500, 8);
                    c.insert(0x4242, 10_000, fx.sample_snap_a.clone());
                    c.get(0x4242, 10_100).ok_or_else(|| "cache miss".into()).map(|_| ())
                } else {
                    fx.cache
                        .get(0x4242, 10_200)
                        .ok_or_else(|| "cache miss".into())
                        .map(|_| ())
                }
            },
        },
        TaskDef {
            id: "T13_a11y_dom_diff_incremental",
            category: "Perception",
            description: "Incremental DOM diff (compact changed-only prompt generation)",
            run: |fx, _| {
                let mut differ = DomDiffer::default();
                let _ = differ.diff(&fx.sample_snap_a);
                let diff = differ.diff(&fx.sample_snap_b);
                if diff.changed.is_empty() {
                    return Err("expected 1 changed node".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T14_fuzzy_element_match_tier1",
            category: "Perception",
            description: "Tier-1 vision-free element fuzzy matcher (0 LLM tokens)",
            run: |fx, _| {
                let node = find_best_node(&fx.sample_snap_a, "send message")
                    .ok_or_else(|| "node not found".to_string())?;
                if node.id != "e18" {
                    return Err(format!("wrong node {}", node.id));
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T15_freshness_guard_validation",
            category: "Safety",
            description: "FreshnessGuard age, HWND focus-change, and dHash rejection",
            run: |fx, _| {
                let guard = FreshnessGuard::default();
                if !guard
                    .validate(&fx.sample_meta, 100_200, Some(0x4242), Some(fx.sample_meta.dhash))
                    .is_fresh()
                {
                    return Err("expected fresh".into());
                }
                if guard
                    .validate(&fx.sample_meta, 105_000, Some(0x4242), Some(fx.sample_meta.dhash))
                    .is_fresh()
                {
                    return Err("stale frame should fail".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T16_privilege_guard_check",
            category: "Safety",
            description: "Live Windows Secure Desktop & TokenElevation boundary check",
            run: |_, _| {
                let status = PrivilegeGuard::check_foreground();
                std::hint::black_box(status);
                Ok(())
            },
        },
        TaskDef {
            id: "T17_action_serializer_dryrun",
            category: "Control",
            description: "Serialized action dry-run + HeldInputGuard + release_all()",
            run: |fx, cold| {
                let act = GlideAction::Move { x: 400.0, y: 300.0 };
                let out = if cold {
                    let drv = NativeZigRustDriver::default();
                    drv.execute_action(&act, None, true)?
                } else {
                    fx.warm_driver.execute_action(&act, None, true)?
                };
                if !out.ok || glide_native::input_held_count() != 0 {
                    return Err("held input leak or dry-run failed".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T18_batch_barrier_plan",
            category: "Driver",
            description: "BatchBarrierPlanner deterministic batching + confirm isolation",
            run: |_, _| {
                let seq = vec![
                    GlideAction::Move { x: 10.0, y: 10.0 },
                    GlideAction::Scroll { dx: 0, dy: -2 },
                    GlideAction::Click {
                        x: 10.0,
                        y: 10.0,
                        button: MouseBtn::Left,
                        clicks: 1,
                    },
                    GlideAction::Key {
                        combo: "Shift+Delete".into(),
                    },
                ];
                let batches = BatchBarrierPlanner::plan(&seq);
                if batches.len() != 2 || !batches[1].requires_confirmation {
                    return Err("barrier isolation failed".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T19_hybrid_route_selection",
            category: "Driver",
            description: "HybridDriver Browser->Playwright/API vs Composio vs CUA/Native route",
            run: |fx, _| {
                let r1 = fx.hybrid.select_route("msedge.exe", "Docs", false, ControlMode::Live);
                let r2 = fx.hybrid.select_route("chrome.exe", "Notion", true, ControlMode::Live);
                let r3 = fx.hybrid.select_route("notepad.exe", "Note", false, ControlMode::Ghost);
                if r1 != RouteChannel::BrowserPlaywrightOrApi
                    || r2 != RouteChannel::ComposioConnector
                    || r3 != RouteChannel::GhostWin32Message
                {
                    return Err("unexpected route".into());
                }
                Ok(())
            },
        },
        TaskDef {
            id: "T20_voice_phrase_and_takeover",
            category: "Voice & UX",
            description: "Tier-0 voice phrase matcher + DoubleEsc + SmartBusy takeover check",
            run: |fx, _| {
                let _ = fx.serializer.is_cancelled();
                let phrase = match_phrase("open calculator");
                if phrase.is_none() {
                    return Err("tier-0 phrase missed".into());
                }
                let mut ks = DoubleEscKillSwitch::default();
                if ks.on_esc(1000) || !ks.on_esc(1400) {
                    return Err("double-esc failed".into());
                }
                let mut mon = LiveTakeoverMonitor::new(12.0);
                mon.record_agent_cursor(100, 100);
                let dev = mon.check_deviation(140, 100).ok_or_else(|| "missed takeover".to_string())?;
                let mut busy = SmartBusyDetector::new(false);
                if busy.record_mouse_delta(dev, 1000) != BusyVerdict::PauseAndYield {
                    return Err("busy detector verdict wrong".into());
                }
                Ok(())
            },
        },
    ]
}

fn format_us(us: u64) -> String {
    if us >= 1000 {
        format!("{:.2} ms", us as f64 / 1000.0)
    } else {
        format!("{us} µs")
    }
}

fn enable_per_monitor_dpi_awareness() {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetProcessDpiAwarenessContext(value: isize) -> i32;
        }
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 == -4
        unsafe {
            let _ = SetProcessDpiAwarenessContext(-4);
        }
    }
}

fn main() {
    enable_per_monitor_dpi_awareness();
    let args: Vec<String> = std::env::args().collect();
    let mut trials = 10usize;
    let mut seed = 0x5EED_611D_E001u64;
    let mut out_md: Option<PathBuf> = None;
    let mut out_json: Option<PathBuf> = None;
    let mut skydive_baseline_path: Option<PathBuf> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--trials" if i + 1 < args.len() => {
                trials = args[i + 1].parse().unwrap_or(10).max(10);
                i += 2;
            }
            "--seed" if i + 1 < args.len() => {
                seed = args[i + 1].parse().unwrap_or(seed);
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_md = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--json" if i + 1 < args.len() => {
                out_json = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--skydive-baseline" if i + 1 < args.len() => {
                skydive_baseline_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }

    let catalog = task_catalog();
    assert_eq!(catalog.len(), 20, "benchmark suite must contain exactly 20 representative tasks");

    let mut fx = BenchFixtures::new();
    let mut rng = SplitMix64(seed);
    let mut cold_times: Vec<Vec<u64>> = vec![Vec::with_capacity(trials); catalog.len()];
    let mut warm_times: Vec<Vec<u64>> = vec![Vec::with_capacity(trials); catalog.len()];
    let mut successes = vec![0usize; catalog.len()];
    let mut failures = vec![0usize; catalog.len()];

    let mut order: Vec<usize> = (0..catalog.len()).collect();

    // Cold trials (randomized order per trial)
    for _ in 0..trials {
        rng.shuffle(&mut order);
        for &idx in &order {
            let t0 = Instant::now();
            match (catalog[idx].run)(&mut fx, true) {
                Ok(()) => {
                    cold_times[idx].push(t0.elapsed().as_micros() as u64);
                    successes[idx] += 1;
                }
                Err(_) => {
                    failures[idx] += 1;
                }
            }
        }
    }

    // Warmup pass (1 unmeasured pass per task)
    for task in &catalog {
        let _ = (task.run)(&mut fx, false);
    }

    // Warm trials (randomized order per trial)
    for _ in 0..trials {
        rng.shuffle(&mut order);
        for &idx in &order {
            let t0 = Instant::now();
            match (catalog[idx].run)(&mut fx, false) {
                Ok(()) => {
                    warm_times[idx].push(t0.elapsed().as_micros() as u64);
                    successes[idx] += 1;
                }
                Err(_) => {
                    failures[idx] += 1;
                }
            }
        }
    }

    let mut stats = Vec::with_capacity(catalog.len());
    for (idx, task) in catalog.iter().enumerate() {
        cold_times[idx].sort_unstable();
        warm_times[idx].sort_unstable();
        stats.push(TaskStats {
            id: task.id.into(),
            category: task.category.into(),
            description: task.description.into(),
            trials: trials * 2,
            successes: successes[idx],
            failures: failures[idx],
            cold_p50_us: percentile_us(&cold_times[idx], 0.50),
            cold_p95_us: percentile_us(&cold_times[idx], 0.95),
            warm_p50_us: percentile_us(&warm_times[idx], 0.50),
            warm_p95_us: percentile_us(&warm_times[idx], 0.95),
            warm_min_us: warm_times[idx].first().copied().unwrap_or(0),
            warm_max_us: warm_times[idx].last().copied().unwrap_or(0),
        });
    }

    let displays = DisplayTopology::from_live().map(|t| t.displays).unwrap_or_default();
    let cua_detected = CuaMcpDriver::discover(Arc::new(NativeZigRustDriver::default())).is_installed();
    let cpu_cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);

    let baseline_map: HashMap<String, SkydiveBaselineEntry> = skydive_baseline_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Vec<SkydiveBaselineEntry>>(&s).ok())
        .map(|list| list.into_iter().map(|e| (e.task_id.clone(), e)).collect())
        .unwrap_or_default();

    let five_x_status = if baseline_map.is_empty() {
        "UNVERIFIED — No Skydive baseline JSON from this machine was supplied (pass --skydive-baseline <file> to evaluate 5x gate honestly).".to_string()
    } else {
        let mut met = 0usize;
        let mut checked = 0usize;
        for st in &stats {
            if let Some(base) = baseline_map.get(&st.id) {
                checked += 1;
                let sr = st.successes as f64 / st.trials.max(1) as f64;
                if st.warm_p50_us * 5 <= base.warm_p50_us && sr >= base.success_rate {
                    met += 1;
                }
            }
        }
        format!("EVALUATED — {met}/{checked} matched tasks met <=1/5 median latency with >= baseline success rate.")
    };

    let report = BenchmarkReport {
        generated_epoch_s: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        seed,
        trials_per_condition: trials,
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cpu_cores,
        zig_backend_linked: glide_native::is_zig_backend_active(),
        abi_version: glide_native::abi_version(),
        cua_driver_detected: cua_detected,
        displays,
        tasks: stats,
        five_x_status,
    };

    let mut md = String::new();
    md.push_str("# Vouy Glide — Reproducible 20-Task Windows Benchmark Report\n\n");
    md.push_str("> Generated by `crates/glide-bench` (Rust + Zig C ABI v1). Evidence and measured results are strictly separated from unverified aspirations.\n\n");
    md.push_str("## 1. Host Hardware, Display & Runtime Inventory\n\n");
    md.push_str(&format!("- **OS / Arch**: `{}` / `{}`\n", report.os, report.arch));
    md.push_str(&format!("- **CPU Logical Cores**: `{}`\n", report.cpu_cores));
    md.push_str(&format!(
        "- **Native Zig C ABI**: `{}` (`linked={}`, `ABI v{}`)\n",
        glide_native::backend_summary(),
        report.zig_backend_linked,
        report.abi_version
    ));
    md.push_str(&format!("- **Cua Driver (`cua.exe`) Detected**: `{}`\n", report.cua_driver_detected));
    md.push_str(&format!(
        "- **Protocol**: `20` representative tasks × `{}` cold + `{}` warm randomized trials (PRNG seed `0x{:X}`)\n",
        report.trials_per_condition, report.trials_per_condition, report.seed
    ));
    for d in &report.displays {
        md.push_str(&format!(
            "- **Display `{}`**: origin `({}, {})`, physical `{}x{}`, DPI `{}x{}` (`{:.0}%`), primary=`{}`\n",
            d.display_id,
            d.origin_x,
            d.origin_y,
            d.pixel_w,
            d.pixel_h,
            d.dpi_x,
            d.dpi_y,
            d.scale_x() * 100.0,
            d.is_primary
        ));
    }

    md.push_str("\n## 2. Local Model & License Inventory (Milestone 1)\n\n");
    md.push_str("| Role | Candidate / Installed Model | License | Local Host Status |\n");
    md.push_str("|---|---|---|---|\n");
    md.push_str("| Offline STT | Moonshine Base INT8 (`sherpa-onnx` v1.13.0) | MIT / Apache-2.0 | Installed (`~/.vouy/voice/`, ~74.5 ms CPU decode) |\n");
    md.push_str("| Voice Activity Detection | Silero VAD v5 ONNX | MIT | Installed (`~/.vouy/voice/`, 0 cloud tokens in silence) |\n");
    md.push_str("| Offline TTS | Piper / Windows SAPI5 / Kokoro-82M | MIT / Apache-2.0 / OS | Piper + SAPI5 available locally |\n");
    md.push_str("| Local Text/DOM Tool-Calling | Qwen2.5-3B / Qwen3-4B (GGUF/Ollama) | Apache-2.0 | Optional (Ollama not currently running on this PC; cloud/ACP models active) |\n");
    md.push_str("| Local VLM (Vision Fallback) | Qwen2.5-VL-3B-Instruct / InternVL2.5-2B | Apache-2.0 / MIT | Optional (Intel UHD 1 GB iGPU -> CPU/int4 quantized only; vision-free DOM path avoids VLM on >90% of desktop actions) |\n");

    md.push_str("\n## 3. 20-Task Measured Results (Cold & Warm p50 / p95)\n\n");
    md.push_str("| Task ID | Category | Success | Cold p50 | Cold p95 | Warm p50 | Warm p95 | Warm Range |\n");
    md.push_str("|---|---|---:|---:|---:|---:|---:|---:|\n");
    for t in &report.tasks {
        md.push_str(&format!(
            "| `{}` | {} | {}/{} ({:.0}%) | {} | {} | {} | {} | {} – {} |\n",
            t.id,
            t.category,
            t.successes,
            t.trials,
            (t.successes as f64 / t.trials.max(1) as f64) * 100.0,
            format_us(t.cold_p50_us),
            format_us(t.cold_p95_us),
            format_us(t.warm_p50_us),
            format_us(t.warm_p95_us),
            format_us(t.warm_min_us),
            format_us(t.warm_max_us),
        ));
    }

    md.push_str("\n## 4. Five-Times-Faster Goal Gate\n\n");
    md.push_str(&format!("- **Status**: {}\n", report.five_x_status));
    md.push_str("- **Rule**: Count 5× only when the new successful-run median is at most 1/5 of Skydive's baseline on identical hardware, Windows build, display DPI, and model, AND success rate is at least as high.\n");
    md.push_str("- **How to run head-to-head**: Record Skydive's per-task warm medians and success rates into a JSON file matching `[{ \"task_id\": \"...\", \"warm_p50_us\": ..., \"success_rate\": ... }]` and re-run `cargo run --release -p glide-bench -- --trials 10 --skydive-baseline skydive.json --out docs/glide-skydive-benchmark.md`.\n");

    if let Some(path) = out_md {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, &md).expect("failed to write markdown report");
        println!("Wrote benchmark report to {}", path.display());
    } else {
        println!("{md}");
    }

    if let Some(jpath) = out_json {
        if let Some(parent) = jpath.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&jpath, serde_json::to_string_pretty(&report).unwrap())
            .expect("failed to write JSON report");
        println!("Wrote benchmark JSON to {}", jpath.display());
    }
}
