# Vouy Glide vs. Skydive-Like Windows Assistant & Cua Driver Plan — Architecture Comparison

> **Methodological Rule**: Observed evidence from external artifacts is kept strictly separate from design proposals, implemented Vouy Glide code, and measured benchmark numbers. No Skydive runtime speeds are fabricated or assumed.

---

## 1. Observed External Evidence (Separate from Implementation)

From the user's inspection notes (version-specific WindowsApps package `OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0`):

- **Packaged layout**: Parent Electron app (`app.asar` with `.vite\build\early-bootstrap-*.js` routing `openNativeCompanion`, `better-sqlite3`, and `node-pty`) paired with a native companion folder `resources\skydive\` (`Skydive.exe`, Swift runtime DLLs `swiftCore.dll`, `swift_Concurrency.dll`, `swiftWinSDK.dll`, and WinUI XAML files).
- **Inspectable XAML markup**: `Skydive.xaml`, `ComposerMaterial.xaml`, `TaskPill.xaml`, `TaskNotes.xaml`, `TaskWorkingTitle.xaml`, `TaskActivity.xaml`, `NoticePill.xaml`, `Feedback.xaml`, `Welcome.xaml`, `ReceiptPractice.xaml` (UI markup only — not voice/model internals).
- **Binary string/symbol observations**: Strings in `Skydive.exe` mention `SendInput`, `Windows.Graphics.Capture`, `GraphicsCaptureItem`, Swift-mangled `DesktopControl` names (`WindowsPointerDevice`, `PointerDeliveryMonitor`, `Keyboard`, `PacketKeyboard`, `InputTarget`, `DrawingCanvas`) and `DesktopCapture` names (`FrameWindows`, `VideoWindows`, `ScreenVideoEncoder`, `ScreenAudioEncoder`).
- **Unknowns**: Original Swift source, model routing, audio pipeline, and actual end-to-end latency on this PC were not recovered or benchmarked.
- **Upstream Cua Driver references**:
  - Architecture: https://cua.ai/docs/cua-driver/concepts/how-cua-driver-works
  - Platform support & Windows limits: https://cua.ai/docs/cua-driver/concepts/platform-support
  - Repository (MIT license; inspect component/dependency licenses before redistribution): https://github.com/trycua/cua (`libs/cua-driver`, `libs/cua-driver-bench`)
  - Browser structured snapshots before vision: https://playwright.dev/mcp/introduction

---

## 2. Side-by-Side Comparison: Proposed Plan vs. Existing Vouy Glide vs. Integrated Implementation

| Capability Area | Proposed Rust + Zig & Cua Plan | Existing Vouy Glide (before this branch merge) | Integrated Vouy Glide (this branch: `glide-merge-5e3dfed`) |
|---|---|---|---|
| **Native Hot Layer (Zig + Versioned C ABI)** | Zig owns capture, pixel conversion, and low-level input behind a versioned C ABI with explicit buffer ownership, errors, thread rules, and cancellation; tested from both languages. | Pure Rust/Win32 GDI + PowerShell daemon fallback; no Zig layer or C ABI contract. | **Implemented**: `native/glide-zig/` (Zig `0.17.1`, `GLIDE_NATIVE_ABI_VERSION = 1`, `glide_native_abi.h`, `pixel.zig`, `capture.zig`, `input.zig`, `ffi.zig`) statically linked via MSVC target into `crates/glide-native/`. Tested from **both** Zig (`zig build test`, 4/4 pass) and Rust (`cargo test -p glide-native`, 4/4 pass). |
| **Capture & Multi-DPI Coordinates** | Capture authorized display/window with timestamp, display ID, pixel dimensions, DPI; reuse buffers, diff frames; handle mixed-DPI & negative origins. | `GetSystemMetrics` primary-screen 24-bit BMP without reusable pool, per-monitor DPI, or multi-display negative-origin mapping. | **Implemented**: `glide_native::CapturePool` + `glide_capture::ReusableCaptureSession` reusing `prev_bgra`/`curr_bgra` buffers across frames, `EnumDisplayMonitors` + `GetDpiForMonitor` (`DisplayTopology`), `FrameMetadata` (frame ID, ms timestamp, display ID, DPI, origin, HWND, dHash, tile dirty rects, changed ratio), negative-origin `image_to_desktop_px` & `desktop_to_vdesk_abs` (`0..65535`). DXGI Desktop Duplication & WGC tracked as benchmarked next-step candidates. |
| **Stale-Frame Rejection** | Validate actions against current frame; reject stale frames on age, focus change, or visual divergence. | dHash helper existed but no unified pre-action `FreshnessGuard`. | **Implemented**: `glide_capture::FreshnessGuard` + `FreshnessPolicy` (configurable `750 / 1500 / 3000 ms` max age in Settings → Glide, foreground HWND focus-change check, and dHash Hamming divergence threshold). |
| **Serialized Input, Zero Stuck Inputs & Takeover** | Serialize actions; release held keys/buttons on error or cancellation; yield when user intervenes; respect privilege boundaries & secure desktops. | `SmartBusyDetector` + `DoubleEscKillSwitch` + `mouse_event`, no held-key tracker or privilege/secure-desktop check. | **Implemented**: `glide_control::ActionSerializer`, RAII `HeldInputGuard` calling Zig `glide_input_release_all()` (atomic held-button + held-VK release), `LiveTakeoverMonitor`, and read-only `PrivilegeGuard` (`OpenInputDesktop` secure-desktop check + `OpenProcessToken`/`TokenElevation` UIPI check — refuses elevated targets cleanly without ever bypassing privileges). Wired into `computer.rs`, `view_glide.rs::stop_glide()`, and `windows_hud.rs` double-Esc. |
| **Cua Driver Windows Backend & Hybrid Router** | Start with upstream Cua Driver via MCP behind a Rust trait; keep custom native backend for comparison & fallback; keep policy in Rust; route browsers to Playwright/APIs before vision; never assume universal background control. | Direct Win32/PowerShell execution + Composio MCP connectors; no unified `DesktopDriver` trait or Cua adapter. | **Implemented**: `crates/glide-driver/` (`DesktopDriver` trait, `NativeZigRustDriver`, `CuaMcpDriver` discovering local `cua.exe` with honest Windows limits disclosure & MIT notice, `HybridDriver` routing SaaS→Composio → Browser→Playwright/API → Desktop→CUA/Native, `ScopedA11yCache` with bounded TTL & invalidation, `BatchBarrierPlanner` isolating destructive confirmation & observation barriers). |
| **Overlay & Task UX** | Compact Windows overlay with text/voice composer, task pills, notes, activity, annotations, notice pills, feedback, and visible stop/pause controls; non-blocking across DPIs. | Dark frosted stadium capsule (`windows_hud.rs`), inline click-to-type, live Moonshine INT8 dictation, mic mute (`Ctrl+M`), dark Model Picker, 60 FPS cursor follower & annotations. | **Preserved & Extended**: Dark frosted capsule look preserved untouched; added `windows_hud::show_notice()` floating `NoticePill` toast (auto-hides in 3.5 s); added SQLite migration `7` (`glide_tasks`, `glide_task_activity`, `glide_feedback` with `contains_secret` scrubbing); added compact Task Card (`TaskWorkingTitle`, `TaskNotes`, `TaskActivity`, live Mic/Capture/Driver pills, 👍/👎 Feedback) in `view_glide.rs`; added Native Driver & Windows Safety section in `Settings → Glide`. |
| **Offline Local Voice & Models** | Offline STT/TTS with barge-in and explicit mic state; evaluate permissive local VLM/tool-calling models; no recurring API fee aim. | Native Rust `sherpa-onnx` v1.13.0 + Moonshine Base INT8 + Silero VAD v5 (~74.5 ms CPU decode) + Piper/SAPI5 TTS + Ollama keep-alive streaming adapter. | **Integrated & Inventoried**: Existing ultra-fast Moonshine Base INT8 + Silero VAD v5 kept active; Milestone 1 model & license matrix documented in `docs/glide-skydive-benchmark.md`. |
| **Milestones 1–4 & 5× Benchmark Protocol** | 20 representative tasks, ≥10 randomized warm & cold trials, p50/p95 & success/failure reporting; count 5× only if median ≤ 1/5 of Skydive baseline and success ≥ baseline. | Ad-hoc tests only; no reproducible 20-task benchmark harness. | **Implemented**: `crates/glide-bench/` runs 20 representative tasks × 10 cold + 10 warm randomized trials (seeded PRNG), writes `docs/glide-skydive-benchmark.md` & `.json`, and honestly marks 5× status `UNVERIFIED` until a real Skydive baseline JSON from this same machine is supplied via `--skydive-baseline`. |

---

## 3. Architecture Map (Integrated Repository Paths)

Instead of fragmenting into a separate `Downloads/skydive-like` repository, every proposed component lives cleanly inside the Vouy workspace so it integrates directly with Chat, Glide, Tides, Crew, Composio MCP, and Settings:

- `native/glide-zig/` — Zig `0.17.1` hot-path static library (`include/glide_native_abi.h`, `src/pixel.zig`, `src/capture.zig`, `src/input.zig`, `src/ffi.zig`, `build.zig`)
- `crates/glide-native/` — Rust MSVC FFI wrapper + `build.rs` auto-building Zig (`x86_64-windows-msvc` `ReleaseFast`) + Rust↔Zig cross-language tests
- `crates/glide-capture/` — `DisplayTopology`, `FrameMetadata`, `ReusableCaptureSession`, `FreshnessGuard`, in-memory BMP24 encoder
- `crates/glide-control/` — `ActionSerializer`, `HeldInputGuard`, `PrivilegeGuard`, `LiveTakeoverMonitor`, `SmartBusyDetector`, `DoubleEscKillSwitch`, Zig-backed `SendInput`
- `crates/glide-driver/` — `DesktopDriver` trait, `NativeZigRustDriver`, `CuaMcpDriver`, `HybridDriver`, `ScopedA11yCache`, `BatchBarrierPlanner`
- `crates/glide-bench/` — 20-task randomized warm/cold benchmark suite & Milestone 1–4 report generator
- `app/src/db.rs` — Schema migration `7`: `glide_tasks`, `glide_task_activity`, `glide_feedback` with automatic secret scrubbing
- `app/src/windows_hud.rs` — Unchanged dark frosted capsule + floating `NoticePill` toast (`show_notice`) + double-Esc Zig `input_release_all()`
- `app/src/computer.rs` — `PrivilegeGuard`, `HeldInputGuard`, `emergency_stop_and_release()`, metadata-rich Zig capture screenshots
- `app/src/view_glide.rs` — Persistent `TaskWorkingTitle`, `TaskNotes`, `TaskActivity`, live Mic/Capture/Driver indicators, inline `NoticePill`, and 👍/👎 Feedback
- `app/src/view_settings.rs` — `Settings → Glide → Native driver & Windows backend` (Driver backend picker, Zig C ABI v1 live status + display DPI, Cua Driver status, Stale-Frame max age, Release All Inputs safety trigger)

---

## 4. Planned Next Benchmark Experiments (Fork Gate & Capture Comparison)

Following the Cua Driver discipline ("fork only after an upstream baseline exposes a bottleneck; compare rather than assume"):

1. **DXGI Desktop Duplication vs. Windows Graphics Capture vs. Zig Reusable GDI**: Add optional DXGI `IDXGIOutputDuplication` (hardware dirty rects) and `Windows.Graphics.Capture` backends behind `glide_native::CapturePool` and compare warm/cold p50/p95 on this exact PC (`1920x1080 @ 125% DPI`, Intel UHD iGPU) before choosing a default.
2. **Upstream Cua Driver MCP Baseline**: Benchmark live `cua.exe` MCP transport & A11y round-trips against `NativeZigRustDriver` using `glide-bench` before considering any upstream Cua patch stack.
3. **Head-to-Head Skydive Baseline**: Collect ≥10 randomized warm & cold trials of Skydive on this exact PC and pass `--skydive-baseline skydive.json` to `glide-bench` to verify the 5× latency & reliability gate honestly.
