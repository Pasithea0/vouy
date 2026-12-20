# Vouy Glide — Master One-Shot Technical Specification & Implementation Plan

> **Vision**: Transform **Vouy Glide** into the fastest, lightest, most capable **free & open-source** desktop AI operating layer for **Windows, macOS, and Linux** — engineered to beat **OpenAI Skydive Fastest by 5×–10×** without requiring vision models by default, without hijacking your mouse/keyboard, and with zero vendor lock-in.
>
> **Scope & Completeness**: This specification retains **100% of the Aurelion Master Architecture & Engineering Plan** (every principle, latency tier, OS primitive, voice model, OpenUI standard, execution space, InstaBox/Composio integration, Crew/Swarm command, safety invariant, and milestone) and maps every single piece directly onto **Vouy's actual dual-runtime codebase** (`app/` Rust Edition 2024 + `gpui 0.3.0` + `rusqlite 0.37` + `src/` Zig ACP engine) and **Vouy's visual design system** (`app/src/theme.rs`).

---

## 1. Core Principles & Competitive Positioning vs. OpenAI Skydive

OpenAI Skydive (Dec 14, 2026) is macOS-first, \$100–\$500/mo, geo-blocked in EEA/UK/CH, burns quota even while listening in silence, forces every step through a cloud video-vision round-trip, and hijacks your host cursor.

**Vouy Glide flips every assumption:**
1. **Free & Open Source** — Zero paid tiers, zero subscriptions to us, zero telemetry (preserving Vouy's existing `LICENSE` and offline-first local guarantees). Bring your own harness, AI subscription, API key, or local model.
2. **Vision-Free by Default ("Semantic Screen Graph")** — Every UI element, text node, state, value, role, and invokable action on macOS, Windows, and Linux is exposed as a compact structured **Desktop DOM**. Fast text-only models (500–2000 tok/s) drive the computer in **<50–150 ms/step** — **5×+ faster than Skydive Fastest** and **95% fewer tokens**. Vision is used automatically only when strictly needed (opaque canvases, images, design tools, games) or when explicitly opted in via Settings / `#screen`.
3. **Live Cursor Default + Smart Ghost Mode** — When working locally, Glide takes direct control of the computer by default (Skydive-style, smooth Bézier cursor with instant human-takeover priority). Users can explicitly request **Ghost Mode** (`/ghost` or *"do this in the background"*) to run without touching their mouse/keyboard via OS Accessibility Action Patterns & Browser CDP — **and** Glide smartly detects when you're actively working (**2+ mouse/keyboard takeovers within 20 s** or sustained typing in another window) and offers a 1-tap prompt on the pill to switch that task to Ghost Mode in the background.
4. **3-Space Execution (`Local` · Optional `Local VM` Add-On · `Cloud`)** — Crystal-clear separation between acting on your host PC, running in an isolated **Local VM** via a **separate, optional lightweight VM add-on** (zero bloat in the base app; supports Windows, macOS, Linux, and **Omarchy Linux** with per-VM CPU/RAM/storage sliders), or connecting a free **InstaBox / BYO Cloud Computer**.
5. **Teammates & Multi-Agent Swarm (Built on Vouy Crew)** — Extends Vouy's `app/src/crew.rs` & `app/src/view_crew.rs` into persistent named teammates (distinct local voices, personas, harnesses, default spaces) and **parallel agent swarms** across windows, tabs, VMs, or cloud boxes.
6. **Native OpenUI Generative Responses** — Toggleable in Settings (`On / Auto / Off`): renders streaming **OpenUI Lang** (3× faster, 67% fewer tokens than JSON) directly into native GPUI interactive cards, forms, tables, charts, and action buttons styled with Vouy's `Theme`.
7. **Persistent Memory, Self-Evolution & Live UI Self-Editing** — Extends Vouy's bundled SQLite (`app/src/db.rs` + `app/src/memory.rs`) with FTS5 + ONNX mini-embeddings, auto-compiles repeated workflows into **<20 ms zero-token local macros**, and lets you **reshape Vouy's own UI/UX live by voice or text** via typed `theme.toml` + `layout.toml` hot-reload over `app/src/theme.rs`.
8. **Native Rust + GPUI `0.3.0` + Zig ACP Engine (Future-Proofed for `gpui-fast` & `zgx`)** — Runs natively on Vouy's existing `gpui = "0.3.0"` + `gpui_platform = "0.3.0"` (`font-kit`, `wayland`, `x11`) with zero WebView bloat (~20–35 MB idle RAM target, 120 FPS Metal/DX12/Vulkan). Isolating all state/ViewModels/ASTs inside framework-agnostic crates (`crates/glide-core`, `crates/glide-ui-model`, `crates/glide-openui`) guarantees that upgrading to [`longbridge/gpui-fast`](https://github.com/longbridge/gpui-fast) (`v0.1.23+`, Apache-2.0 — **−82% to −88% CPU**, `0.73 ms` vs `5.91 ms` animated frames, `2%` CPU on 30 FPS live updates) or `zeronsh/zgx` later requires **zero core rewrites**.

### Head-to-Head Comparison

| Dimension | OpenAI Skydive (Fastest) | Vouy Glide (Target) |
| --- | --- | --- |
| **Price & Access** | \$500/mo Pro (2.7 hrs/wk), macOS-only, geo-blocked | **Free & open source**, Win/Mac/Linux, global, unlimited |
| **How It Sees the Screen** | Continuous cloud video stream into GPT-6 vision | **Structured Semantic Screen Graph (Desktop DOM + Browser CDP + Local OCR)**; vision only when strictly needed |
| **Per-Step Speed** | ~250–600 ms cloud vision round-trip | **<15 ms** local macro · **<40 ms** direct A11y/CDP · **<100–150 ms** text-model DOM planning (**5×–10× faster**) |
| **Local Multitasking** | Hijacks your mouse & keyboard | **Live Cursor default** + **Smart Ghost Mode** (explicit `/ghost` or auto-detected when you reclaim the cursor while working) |
| **AI Backends** | OpenAI GPT-6 only | **Any Harness/Sub/API/Local**: Vouy Zig Engine + Native SSE (OpenRouter, Groq, Cerebras, OpenAI, Anthropic, Google, Ollama) + Codex, Antigravity, Claude Code, OpenCode, Pi, OpenClaw, Custom/MCP |
| **Voice (STT + TTS)** | Cloud audio (burns quota in silence) | **100% local CPU ONNX** (Silero VAD v5 + Moonshine v2 + Mach Boom/Phonon/Kokoro), **0 tokens in silence** |
| **Interactive Responses** | Plain text + screen drawings | **OpenUI Lang** native interactive cards/forms/charts/tables + full-screen 60 FPS GPU annotations |
| **Isolation & Scale** | Host desktop only, single agent | **Local + 1-Click Local VMs (Win/Mac/Linux/Omarchy) + BYO Cloud VMs** + **Crew Teammates & Swarm** |
| **Learning & Customization** | Basic memory reset + custom instructions | **Self-evolving macro compiler, SQLite+FTS5+embedding memory, live voice-editable UI/UX** |
| **Interoperability** | Closed | Standalone app **AND** `vouy mcp` server (extending Zig `src/mcp/`) for any external agent |

---

## 2. Audit of Current Vouy Glide & Exact Bottlenecks Replaced

Every bottleneck below was verified directly in the cloned repository:

| Current Location | Current Behavior | Latency Cost | Replacement in This Spec |
| --- | --- | --- | --- |
| `app/src/view_glide.rs:220-239` | Spawns a fresh `vouy ask --no-save` CLI subprocess per turn | +400–1500 ms cold spawn, config/key reload, TLS handshake | Persistent keep-alive HTTP/2 SSE pool (`glide-harness`) + warm ACP session pool (`app/src/engine.rs`) |
| `app/src/view_glide.rs:141-179` | Spawns `curl` subprocess for Ollama with `"stream": false`, reads disk image & base64-encodes every turn | +300–1200 ms + full-response blocking | In-process streaming HTTP (`keep_alive: -1`) + incremental JSON action dispatch on first complete action object |
| `app/src/view_glide.rs:257-325, 663` | `1800ms` timer (`0.55 FPS`); macOS spawns `screencapture`→PNG→`sips`→JPEG; Linux spawns `spectacle`/`grim`→`ffmpeg`; **Windows returns `None`** | 400–1200 ms/frame, stale state, broken Windows Watch mode | Vision-free **Semantic Screen Graph** (`glide-perception`) + opt-in zero-copy in-memory capture (`glide-capture`: `ScreenCaptureKit` / `DXGI` / `PipeWire`, `<15 ms`) |
| `app/src/computer.rs:740-786` | macOS `read_ui` / `inspect_state` / `list_apps` spawn `osascript` (`entire contents of front window` capped at 60 elements) | 200–1500 ms per call | Direct `AXUIElement` FFI in `app/apple/glide_hud.swift` (`vouy_glide_ax_tree`) → **1–5 ms** |
| `app/src/cu_windows_daemon.ps1:86-96` | PowerShell stdin/stdout IPC + `SmoothMove` `Thread.Sleep(6)` per step | 80–300 ms per action | Native Rust `windows` crate `IUIAutomation` + `SendInput` in `glide-perception` / `glide-control` → **<10 ms** |
| `app/src/view_glide.rs:925` | Hardcoded `60ms` sleep between every action | +60 ms × N steps | Event-driven AX/DOM/window readiness polling (5–10 ms backoff) |
| `app/src/view_glide.rs:543, 791` | Polls voice every `60–80ms`, waits `550ms` (Instant) or `850ms` (Thinking) after silence before starting inference | +550–850 ms dead air | `Silero VAD v5` + `Moonshine v2` streaming tokens + `PhraseWindow` speculative execution mid-utterance |
| `app/src/view_glide.rs:851-950` | Single-shot `{say, actions[]}` blind execution, no post-action verification | Fragile on dynamic UI | Closed-loop DOM-diff verification (up to 150 ms dirty check) + 1 auto-retry before Tier-3 escalation |

---

## 3. Aligned Workspace Architecture & Existing-Subsystem Integration

### Single-Binary Dual Runtime (Preserved)
- **Rust (`app/`, Edition 2024)**: Window process (`gpui 0.3.0`), Glide pill/HUD, Crew UI, Settings, and all `crates/glide-*` crates.
- **Zig (`src/`, `build.zig`)**: Core agent loop, filesystem/shell/web tools, skills, permissions (`src/core/permissions`), session storage (`sessions/v2/index.jsonl`), and MCP server (`src/mcp/`), linked into `vouy-app` via `app/build.rs` (`vouy_entry`).
- **Clean `UiShell` Boundary**: `crates/glide-core`, `crates/glide-ui-model`, and `crates/glide-openui` depend on **zero GPUI types**. Only `app/src/view_*.rs` binds them to `gpui 0.3.0`. Upgrading to `gpui-fast` or `zgx` later touches only the view bindings.

- **Existing Floating HUD Bar Preserved + Ported to Windows**: Keep the current floating Glide HUD bar UI/UX on macOS ([glide_hud.swift](file:///C:/Users/ravth/vouy/app/apple/glide_hud.swift)) and Linux **unchanged** as the default bar experience, **port that exact same floating bar to Windows** (currently missing because `preview::supported()` is `false` on Windows), and layer in only the specific UI/UX additions called out in this plan (Space dot/selector, `/`, `@`, `#` inline popover, Smart Ghost Mode 1-tap busy prompt, progressive-disclosure OpenUI cards & Swarm Mission Control drawer, and `/ui` live customization).
- **App-Wide Integration (Not Siloed to Glide)**:
  - **Composio Connect → `Extensions → Connectors` (`app/src/view_extensions.rs`, `Tab::Connectors`)**: Replaces the current connector stubs so connected apps (`#gmail`, `#slack`, `#github`, `#notion`, `#linear`, `#calendar`, `#drive`, `#discord`, `#jira`, `#figma`, etc.) work uniformly across **Chat, Crew, Glide, and Tides**.
  - **`@` Mentions → Vouy Crew (`app/src/crew.rs`)**: `@` links directly to the existing app-wide **Crew** teammate registry (`~/.vouy/crew.json`) across Chat, Crew, and Glide — never a separate teammate list.
  - **CLI Harnesses → `app/src/integrations.rs`**: Extends Vouy's existing `CLIENTS` (`Claude Code`, `Antigravity`, `OpenCode`, `Muse Code`) with `Codex`, `Pi`, and `OpenClaw` so connected subscriptions work everywhere in Vouy.

### Exact Repository Layout

```text
vouy/
├── Cargo.toml                      # NEW: Cargo workspace root (`members = ["app", "crates/*", "daemon/vouy-daemon"]`)
├── build.zig / src/                # EXISTING Zig engine (ACP, agent, tools, skills, permissions, `src/mcp/` extended for `vouy mcp`)
├── app/                            # EXISTING `vouy-app` binary (`gpui 0.3.0`, `rusqlite 0.37`)
│   ├── Cargo.toml                  # Updated to depend on workspace `crates/glide-*`
│   ├── apple/glide_hud.swift       # UNCHANGED base bar UX; extended with `vouy_glide_ax_tree`, `vouy_glide_ax_perform`, `vouy_glide_sck_frame`, `vouy_glide_input_hook`
│   └── src/
│       ├── preview.rs              # Extended `extern "C"` FFI + Windows floating HUD bar parity (matching macOS/Linux bar 1:1)
│       ├── view_glide.rs           # Keeps macOS/Linux HUD bar UX + adds Windows bar, Space dot, `/`/`@`/`#` popover, OpenUI cards, Swarm drawer
│       ├── view_settings.rs        # Adds dedicated `Section::Glide` page (visible when Computer use is enabled) for ALL Glide settings & toggles
│       ├── view_extensions.rs      # Replaces `Tab::Connectors` stubs with live Composio Connect (2,000+ apps, OAuth, app-wide `#` tools)
│       ├── integrations.rs         # Extends existing `CLIENTS` (Claude Code, Antigravity, OpenCode, Muse Code) with Codex, Pi, OpenClaw
│       ├── view_crew.rs            # Existing Crew UI → Teammate voice/harness/space editors & Swarm Mission Control
│       ├── crew.rs                 # Shared app-wide `@` teammate registry (`BotProfile` extended with serde defaults)
│       ├── view_chat.rs            # Shares `@` Crew mentions, `#` Composio connectors, and optional OpenUI cards with Glide
│       ├── computer.rs             # Thin facade delegating to `glide-perception` & `glide-control` (keeps legacy fallback flag)
│       ├── theme.rs                # 11 presets + live `theme.toml`/`layout.toml` override layer + 5 material finishes
│       ├── db.rs                   # Schema migrations v4 (FTS5, embeddings, playbooks, macros, action_log) & v5 (spaces, vm_profiles)
│       ├── memory.rs               # Reuses `contains_secret()`, adds hybrid FTS5 + ONNX vector retrieval & macro compiler
│       ├── oauth.rs                # Extended with InstaBox OAuth (`iboa_...`) & Composio OAuth handoff
│       ├── remote_server.rs        # Extended with encrypted P2P `vouy-daemon` mesh (existing `x25519-dalek` + `aes-gcm`)
│       ├── engine.rs               # Keeps persistent warm ACP pool for Tier-3 / Zig tool runs
│       ├── linux_voice.rs          # Thin adapter over `glide-voice`
│       ├── dictation.rs            # Thin adapter over `glide-voice`
│       └── windows_dictation.rs    # Thin adapter over `glide-voice`
├── crates/
│   ├── glide-core/                 # Orchestrator, 4-tier router, `/`/`@`/`#` parser, PhraseWindow, DesktopPlan, safety validator, Time-Travel undo
│   ├── glide-perception/           # Semantic Screen Graph: macOS AXUIElement, Windows IUIAutomation, Linux AT-SPI2, CDP bridge, `ocrs` OCR, DOM differ
│   ├── glide-capture/              # Opt-in zero-copy GPU capture: ScreenCaptureKit (macOS), DXGI/WGC (Windows), PipeWire/screencopy (Linux)
│   ├── glide-control/              # Ghost Mode (A11y/CDP/OS-API), Live Cursor (Bézier HID), global takeover hook, Smart Busy Detector, double-Esc
│   ├── glide-voice/                # `ort` ONNX pipeline: Silero VAD v5, Moonshine v2, whisper.cpp, Mach Boom/Phonon/Kokoro/PiVo, AEC, lazy unload
│   ├── glide-harness/              # Keep-alive HTTP/2 SSE + Dual-Model Router + Codex, Antigravity, Claude Code, OpenCode/Pi/OpenClaw, Ollama, ACP
│   ├── glide-tools/                # Composio Connect MCP client (`https://connect.composio.dev/mcp`, 7 meta-tools) + local `#` context resolvers
│   ├── glide-openui/               # Streaming OpenUI Lang parser, AST, auto-repair state machine, GPUI render bridge
│   ├── glide-spaces/               # 3-Space Manager: Local, optional Local VM add-on (Omarchy/Win/Mac/Linux), InstaBox API + BYO Cloud
│   ├── glide-swarm/                # Parallel Swarm coordinator (`/swarm`, `/megacook`, `/ultrasweep`), input-field lock manager, Mission Control state
│   ├── glide-ui-model/             # Framework-agnostic ViewModels, typed `theme.toml` & `layout.toml` schema + file watcher + undo stack
│   └── glide-shortcuts/            # Tier-0 `<15ms` deterministic matcher, community TOML macro packs, `/record` workflow compiler
├── daemon/
│   └── vouy-daemon/                # ~6 MB static Rust guest agent for Local VMs, InstaBox, and BYO Cloud/Mesh
├── vm-templates/                   # Declarative cloud-init & hypervisor configs (`omarchy-arch.toml`, `ubuntu-24.04.toml`, `windows-11.toml`, `macos-arm64.toml`)
└── .github/workflows/build.yml     # Extended with matrix CI + signed installers (`.dmg`, `.msi`, `.AppImage`, `.deb`) + benchmark job
```

---

## 4. Core Data Contracts & Rust Trait Specifications

All crates share strongly typed contracts in `crates/glide-core` and `crates/glide-ui-model`:

### 4.1 Semantic Screen Graph (`crates/glide-perception`)
```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopSnapshot {
    pub seq: u64,
    pub ts_ms: u64,
    pub space: SpaceId,
    pub mode: ControlMode,            // Live | Ghost
    pub app_name: String,
    pub window_title: String,
    pub viewport: (u32, u32),
    pub nodes: Vec<DesktopNode>,
    pub sensitive_masked: bool,       // true if password manager / auth prompt redacted
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopNode {
    pub id: String,                   // Stable deterministic ID: "e1", "e2", ..., "ocr1"
    pub role: NodeRole,               // Button, Input, Link, Cell, MenuItem, Toggle, Tab, Text, Table, ...
    pub name: String,
    pub value: Option<String>,
    pub bounds: RectI32,              // (x, y, w, h) in logical screen coords
    pub actions: Vec<NodeAction>,     // Press, SetValue, Focus, Toggle, Select, Scroll
    pub source: NodeSource,           // Ax, Uia, AtSpi, Cdp, Ocr
    pub parent_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopDomDiff {
    pub base_seq: u64,
    pub new_seq: u64,
    pub added: Vec<DesktopNode>,
    pub removed: Vec<String>,
    pub changed: Vec<DesktopNode>,
    pub compact_prompt_text: String,  // 50–150 tokens for incremental turns, ~350 tokens full
}
```

### 4.2 Execution Plan & Action Schema (`crates/glide-core`)
```rust
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DesktopPlan {
    pub say: Option<String>,
    pub openui: Option<String>,       // Optional OpenUI Lang payload
    pub actions: Vec<GlideAction>,
    pub requires_confirm: bool,       // Triggered by Destructive Action Gate
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GlideAction {
    Press { id: String },                                     // Deterministic DOM press (Ghost or Live)
    SetValue { id: String, value: String },                   // Direct AX/UIA/CDP value set
    Focus { id: String },
    Toggle { id: String },
    Click { x: f32, y: f32, button: MouseBtn, clicks: u8 },   // Normalized 0..1 fallback
    Move { x: f32, y: f32 },
    Drag { x: f32, y: f32, to_x: f32, to_y: f32 },
    Type { text: String },
    Key { combo: String },
    Scroll { dy: i32, dx: i32 },
    OpenApp { app: String },
    OpenUrl { url: String, background: bool },
    BrowserCdp { tab_id: Option<String>, op: CdpOp },
    Annotate { kind: AnnotKind, x: f32, y: f32, w: f32, h: f32, text: String, ttl_ms: u32 },
    ToolCall { toolkit: String, tool: String, args: serde_json::Value }, // Composio / local MCP
    WaitReady { expect_diff: bool, timeout_ms: u32 },
}
```

### 4.3 `PhraseWindow` & `CommandAst` (`crates/glide-core`)
- **`PhraseWindow`** (ported from `meatproxy`): Sliding buffer over live Moonshine v2 partial transcripts. Emits a `QuickCommand` match **mid-sentence** once confidence crosses threshold (e.g., *"open Spotify"*, *"switch to VS Code"*, *"scroll down"*, *"pause"*, *"undo that"*), firing Tier 0 in `<15 ms` before silence even arrives.
- **`CommandAst`**: Single-pass zero-allocation tokenizer for the pill input parsing:
  - Leading `/` slash commands (`SlashCmd`)
  - Inline `@teammate` mentions (supports chaining: `@nova ... and @atlas ...`)
  - Inline `#context` / `#toolkit` tags (`#window`, `#tab`, `#clipboard`, `#file <path>`, `#screen`, `#vm`, `#cloud`, `#gmail`, `#slack`, `#github`, etc.)

---

## 5. Vision-Free Perception (`glide-perception`) & Opt-In Capture (`glide-capture`)

### 5.1 OS Accessibility Backends
| OS | Implementation | Performance Target |
| --- | --- | --- |
| **macOS (14+)** | Swift `AXUIElementCopyAttributeValues` batch walker in `app/apple/glide_hud.swift`, exposed via `vouy_glide_ax_tree(buf, cap)` in `app/src/preview.rs`; `NSWorkspace` + `CGWindowListCopyWindowInfo` for app/window metadata | **1–5 ms** per active window |
| **Windows (10/11)** | Native Rust `windows` crate `IUIAutomation` with `IUIAutomationCacheRequest` (batch-fetches `ControlType`, `Name`, `Value`, `BoundingRectangle`, supported `ControlPatterns` in 1 COM round-trip) + `EnumWindows` | **2–8 ms** per active window |
| **Linux (Wayland + X11)** | Direct D-Bus `AT-SPI2` (`zbus`/`atspi`) with compositor IPC (`hyprctl`, `niri msg`, `swaymsg`, KWin D-Bus, GNOME Shell) + X11 EWMH fallback | **3–10 ms** per active window |

### 5.2 Browser DOM Bridge (CDP + WebExtension)
- Auto-discovers Chrome/Brave/Arc/Edge/Chromium remote debugging targets (or launches/attaches via user-approved CDP port) over WebSocket (`tokio-tungstenite`).
- Calls `Accessibility.getFullAXTree` + `DOMSnapshot.captureSnapshot` on active or background tabs; assigns deterministic `[eN]` IDs and supports zero-focus-steal `Runtime.callFunctionOn` / `Input.dispatchMouseEvent` / `DOM.focus`.
- Lightweight WebExtension bridge for Safari (macOS) and Firefox (all OSes).

### 5.3 Local Sparse-App OCR (`ocrs`) & Incremental Diffing
- When a window yields `<5` interactive AX/UIA/AT-SPI nodes, `glide-perception` runs CPU ONNX **`ocrs`** (~20 ms) strictly on **dirty window regions** and injects `[ocr1]`, `[ocr2]` text nodes with bounding boxes.
- **Incremental DOM Differ**: Hashes each node by `(role, name, value, quantized_bounds)`. Turn 1 emits the compact full DOM (~350 tokens); Turn 2+ emits only `+added`, `-removed`, `~changed` (~50–150 tokens).

### 5.4 Opt-In Zero-Copy GPU Capture (`glide-capture`)
Triggered **only** when: (1) `<5` semantic/OCR nodes exist (Photoshop, Blender, games, video), (2) user asks a visual question (*"is this logo centered?"*), or (3) user passes `#screen` or enables *"Always allow vision fallback"* in Settings.
- **macOS**: `ScreenCaptureKit` (`SCStream`) into an in-memory ring buffer → hardware-scaled JPEG/WebP (`<10 ms`, zero disk I/O).
- **Windows**: `DXGI Desktop Duplication` / `Windows.Graphics.Capture` into memory → fixes the currently unimplemented `None` capture in `view_glide.rs:322-325` (`<10 ms`).
- **Linux**: PipeWire / `xdg-desktop-portal` ScreenCast stream (`wlr-screencopy` on wlroots) into shared memory (`<15 ms`).
- **Perceptual Diffing**: 64-bit dHash skips re-encoding identical frames and crops only dirty regions for follow-up verification.

---

## 6. Live Cursor Default & Smart Ghost Mode (`glide-control`)

### 6.1 Modes & Smart Busy Detection State Machine
- **Default**: `ControlMode::Live` (smooth cubic-Bézier cursor movement + subtle halo + instant human priority).
- **Explicit Ghost**: `/ghost <task>`, clicking the pill toggle to `Ghost`, or saying *"do this in the background"*.
- **Smart Busy Detector**:
  - Global low-level input listener (`CGEventTap` on macOS, `WH_MOUSE_LL`/`WH_KEYBOARD_LL` on Windows, `evdev`/portal on Linux) tracks physical user events distinct from injected synthetic events.
  - Any physical mouse delta `>12 px` or keystroke in another window immediately pauses Live execution (yielding control in `<10 ms`) and pushes a timestamp into a 20-second ring buffer.
  - When `takeovers_in_20s >= 2` (or sustained typing `>1.5 s` in another window), Glide pauses Live Cursor and shows a minimal 1-tap pill prompt: *"You're busy — continue in Ghost Mode (background)?"* (`[Switch to Ghost]` · `[Keep Live]`).
  - Settings toggle: `auto_ghost_when_busy` (boolean in `db.rs` prefs) skips the prompt and transitions automatically.

### 6.2 Ghost Mode Execution Primitives (Zero Cursor Movement)
1. **macOS**: `AXUIElementPerformAction(el, kAXPressAction)` / `AXUIElementSetAttributeValue(el, kAXValueAttribute, ...)` on background windows.
2. **Windows**: UIA `InvokePattern.Invoke()`, `ValuePattern.SetValue()`, `TogglePattern.Toggle()`, `SelectionItemPattern.Select()` + Win32 `PostMessage`.
3. **Linux**: AT-SPI2 `Action::do_action()` + `EditableText::set_text_contents()`.
4. **Browser**: CDP background tab navigation, clicking, form filling, and extraction using the user's real browser profile/cookies.
5. **OS Scripting Fast-Path**: Direct Rust filesystem/clipboard/window-tiling + D-Bus/AppleScript/COM/PowerShell where native APIs exist.
6. **Legacy Canvas Fallback**: If an app exposes neither AX patterns nor CDP, Glide offers a 1-tap choice to run in a **Local VM** (if installed) or briefly borrow Live Cursor.

### 6.3 Global Kill Switch
- Pressing **`Escape` twice within `<1000 ms`** anywhere on the OS immediately aborts all in-flight LLM streams, clears action queues, halts Swarm teammates, stops TTS, and dismisses overlays.

---

## 7. The 4-Tier Speed Engine (`glide-core` + `glide-shortcuts`)

| Tier | Latency Target | Token Cost | Trigger & Execution Path |
| --- | --- | --- | --- |
| **Tier 0 — Speculative Local Macros** | **<15 ms** | **0** | `PhraseWindow` matches mid-sentence (`open`, `switch`, `search`, media, window tiling, user/community TOML packs, and **auto-compiled learned macros**). Dispatches immediately without waiting for silence. |
| **Tier 1 — Direct Semantic Resolution** | **<40 ms** | **0** | Fuzzy-matches command against the cached `DesktopSnapshot` (`Jaro-Winkler` + token overlap on `name`/`role`, e.g., *"click Export PDF"*, *"toggle dark mode"*, *"highlight Save"*) and invokes `AXPress`/UIA/CDP locally. |
| **Tier 2 — Text-DOM Streaming Agent** | **80–150 ms** | **~150–400** | Sends `DesktopDomDiff` to an ultra-fast text model (Cerebras / Groq / Gemini Flash-Lite / local 3B–8B Ollama) via persistent HTTP/2 SSE. **Streaming Partial Action Parser** dispatches Action #1 the instant its JSON object closes while Actions #2–#6 are still streaming; TTS starts on the first sentence boundary. |
| **Tier 3 — Deep / Vision Escalation** | **250–600 ms** | **Adaptive** | Escalates to a frontier model (or Zig ACP agent with full shell/fs/MCP tools, or opt-in `glide-capture` vision frame) only when Tier 0–2 cannot resolve the step or after a failed closed-loop verification retry. |

---

## 8. Three Execution Spaces (`glide-spaces` + `daemon/vouy-daemon`)

### 8.1 Space Pill UX (Mapped to Vouy Theme Accent Hues)
- Left side of the floating pill shows a single `6px` dot + compact label:
  - **Emerald `#34d399`** (`Moss` hue): `Local · Live` or `Local · Ghost`
  - **Amber `#fb923c`** (`Ember` hue): `VM · Omarchy` / `VM · Windows` / `VM · macOS` / `VM · Ubuntu`
  - **Sky `#58a6ff`** (`Midnight` hue): `Cloud · InstaBox` / `Cloud · Hetzner-01`
- Natural voice/text routing: *"Spin up an Omarchy Linux VM with 4 cores and 8 GB RAM and build this repo there"* creates, boots, and targets that VM. Ambiguous destructive/long tasks pop a 1-tap OpenUI space-picker card.

### 8.2 Optional Local VM Add-On (Zero Base-App Bloat)
- Base `vouy-app` binary includes **zero VM images or hypervisor binaries**.
- Users opt in via `Settings → Spaces → Install Vouy VM Runtime` (or `vouy vm install`).
- **Presets (`vm-templates/`)**: **Omarchy Linux (Arch + Hyprland)** (first-class preset), Ubuntu/Debian, Windows 11, macOS (Apple Silicon hosts).
- **Per-VM Controls**: CPU cores, RAM (GiB), Storage (GiB), optional shared host folders; 1-click Create, Snapshot, Clone, Pause, Delete.
- **Zero-Cost Native Hypervisors**:
  - **macOS**: Apple `Virtualization.framework` (ARM64 near-native speed).
  - **Windows**: `WSL2` / `Hyper-V` + `QEMU-WHPX`.
  - **Linux**: `KVM` + `QEMU` / `incus`.

### 8.3 Cloud Computer Engine (InstaBox Free Default + BYO Cloud)
- **InstaBox (`instabox.sh`) First-Class Free Tier (\$0.00/mo, never billed)**:
  - 1 cloud machine up to **4 vCPU / 8 GiB RAM / 20 GiB disk**, **5 snapshots**, **100 GiB/mo egress**, built-in `agent-browser` + desktop support, auto-pause after 30 min idle (saved memory free), 120–480 min continuous run.
  - **Auth**: InstaBox OAuth (`iboa_...` via `app/src/oauth.rs`), API key (`ibk_...` in `~/.vouy/keys.json` `0600`), or existing `instabox` CLI.
  - **Lifecycle**: `https://api.instabox.sh/v1/machines` (create/resume/snapshot/rollback) + `POST /v1/machines/{id}/connections` (short-lived SSH certs) → auto-tunnels `vouy-daemon`.
- **BYO Cloud / Self-Hosted**: SSH, Tailscale, Docker, Fly.io, Hetzner, Oracle Cloud Free Tier, GitHub Codespaces, or E2B via a single `vouy daemon` install command.

### 8.4 Guest Agent Wire Protocol (`daemon/vouy-daemon`)
- Single ~6 MB static Rust binary (`musl` on Linux, native on Windows/macOS).
- Transport: `vsock` (Local VM) or Noise/AES-GCM over TCP/SSH tunnel (Cloud & Cross-Device Mesh, reusing `x25519-dalek` + `aes-gcm` already in `app/Cargo.toml`).
- Multiplexed length-prefixed JSON/bincode RPC frames: `dom.snapshot`, `dom.diff_stream`, `control.exec`, `capture.frame`, `shell.run`, `fs.sync`.

---

## 9. Teammates & Multi-Agent Swarm (`glide-swarm` + App-Wide Vouy Crew)

### 9.1 Single App-Wide `@` Crew Registry (`app/src/crew.rs`)
`@` mentions in Glide, Chat (`view_chat.rs`), and Crew (`view_crew.rs`) all resolve against the **exact same `BotProfile` registry** (`~/.vouy/crew.json`). Extend existing `BotProfile` with `#[serde(default)]` fields so existing Crew profiles load seamlessly:
```rust
pub voice_id: Option<String>,          // Kokoro/Phonon voice ID
pub voice_speed: Option<f32>,          // 0.8..1.4
pub voice_pitch: Option<f32>,          // -0.2..0.2
pub harness: Option<String>,           // "native" | "vouy-acp" | "codex" | "antigravity" | "claude" | "opencode" | "ollama"
pub default_space: Option<String>,     // "local:ghost" | "local:live" | "vm:omarchy" | "cloud:instabox"
pub ghost_default: bool,               // default true for background researchers
pub toolkits: Vec<String>,             // e.g. ["github", "linear", "slack"]
```
- Preserves Vouy's `docs/feature-decisions.md` invariant: **never silently substitute an unknown `@teammate`**.

### 9.2 Parallel Swarm Coordinator (`crates/glide-swarm`)
- Supports **on-screen multi-agent** (color-coded named badge + cursor halo per agent, backed by a per-window/per-input-field mutex lock manager so agents never collide) and **multi-VM / cloud swarms** (2–8 concurrent tasks).
- **Swarm Mission Control**: Collapsible GPUI drawer inside `view_glide.rs` / `view_crew.rs` displaying compact `t.field` cards with live DOM/mini-preview, current step, elapsed time, and per-agent **Pause / Steer / Take Over / Stop** buttons.

---

## 10. Native OpenUI Streaming Renderer (`crates/glide-openui`)

- **Standard**: OpenUI Lang (`openui.com`) — streams interactive UI **3× faster and with 67% fewer tokens** than JSON schemas across any LLM.
- **Settings**: `openui_mode` pref in `db.rs`: `Auto` (default — structured tables, forms, comparisons, charts, confirmations), `On`, or `Off`.
- **Streaming Parser + Auto-Repair**: Incremental line/token state machine produces a typed `OpenUiNode` tree (`Card`, `Grid`, `Form`, `Input`, `Toggle`, `Slider`, `Select`, `DatePicker`, `Table`, `BarChart`, `LineChart`, `Sparkline`, `ProgressRing`, `ActionBar`, `ConfirmGate`), auto-closing incomplete blocks mid-stream for flicker-free rendering.
- **Vouy GPUI Binding**: Maps every `OpenUiNode` directly onto Vouy's `Theme` (`t.field`, `t.composer`, `t.line_strong`, `t.accent`, `t.danger`, `t.good`, `rounded(px(14.))`, `app/src/ui/ring.rs`) — zero WebView. Submitting a Form or clicking an ActionBar button dispatches a structured `OpenUiEvent` straight back into the active agent turn.

---

## 11. Universal ToS-Compliant Harness & Provider Registry (`crates/glide-harness` + `app/src/integrations.rs`)

Extends Vouy's existing `app/src/integrations.rs` (`CLIENTS`: `Claude Code`, `Antigravity`, `OpenCode`, `Muse Code`), `model_catalog.rs`, `settings.json`, and `keys.json` (`0600`) so every harness works across **Chat, Crew, Glide, and Tides**:

| Harness | Subscription / Auth | Transport | Key Details |
| --- | --- | --- | --- |
| **Built-in Native Engine** *(Fastest)* | OpenRouter, Groq, Cerebras, OpenAI, Anthropic, Google AI Studio | Persistent Rust HTTP/2 SSE (`reqwest` keep-alive) | **Dual-Model Routing** (e.g., Cerebras/Groq/Gemini Flash-Lite for `<100 ms` Tier-2 DOM steps + frontier model for Tier-3 planning) |
| **Vouy Zig Engine** | All providers in `~/.vouy/settings.json` | Persistent warm ACP JSON-RPC (`app/src/engine.rs`) | Reuses `VOUY_PROMPT_CACHING`, `VOUY_CACHE_WARMING`, `VOUY_TRIVIAL_FAST_PATH`, Zig tools, skills & permissions |
| **Codex CLI** | ChatGPT Plus / Pro / Business | `codex app-server --stdio` JSON-RPC | Ported from `meatproxy`; 1-click ChatGPT browser OAuth |
| **Antigravity CLI** | Google AI Pro / Ultra | Official unmodified Antigravity CLI wrapper | Explicitly ToS-compliant (never scrapes OAuth tokens) |
| **OpenCode / Pi / OpenClaw** | Google AI Ultra Pilot, GitHub Copilot, or any provider | Structured CLI stdio / ACP | Whitelisted in Google's AI Ultra third-party pilot |
| **Claude Code CLI** | Claude Pro / Max | `claude -p --output-format stream-json` | Uses existing Claude Code sign-in |
| **Local / Offline** | \$0 / 100% Private (Ollama, `llama.cpp`, LM Studio, vLLM) | Persistent local HTTP (`keep_alive: -1`) | Vision-free DOM lets fast 3B–8B text models (Qwen3, Llama, Gemma) drive the entire OS |
| **No-LLM Local Mode** | \$0 / Zero AI Required | Tier 0 + Tier 1 only | Offline voice dictation, macros, and Accessibility-tree clicking with no model |

---

## 12. 100% Local Real-Time Voice Stack (`crates/glide-voice`)

Unified in-process Rust **`ort` (ONNX Runtime)** audio pipeline replacing the fragmented `linux_voice.rs`, macOS Swift speech, and `windows_dictation.rs` implementations — zero Python, zero PyTorch, **0 cloud tokens in silence**:

- **Audio Capture/Playback**: `cpal` lock-free ring buffers at 16 kHz mono (capture) / 24 kHz (playback).
- **VAD**: **Silero VAD v5** (2 MB ONNX, `<1 ms/frame`) — gates STT so idle CPU stays `<0.5%`.
- **Streaming STT**: **Moonshine v2 Tiny/Base** (27–61 MB ONNX, `<50 ms` incremental word streaming, 120–250 MB RAM, MIT) + optional **`whisper.cpp`** (`large-v3-turbo-q5_0`) for 99 languages.
- **Streaming Human-Like TTS**:
  - Default ultra-light: **Mach Boom** (18.2 MB, 107 MB RAM, 4.28 UTMOS, Apache-2.0) or **Phonon 31m** (43 ms first audio @ 4 threads, 363 MB RAM, **4.43 UTMOS**, Apache-2.0).
  - Multi-voice (Crew Teammates): **Kokoro-82M ONNX** (54 natural voices, multilingual, **4.47+ UTMOS**, Apache-2.0).
  - Ultra-low-spec fallback: **PiVo-1.4M** (5 ms first audio, 147 MB RAM, 4.36 UTMOS, Apache-2.0).
- **AEC + `<15 ms` Barge-In**: WebRTC-style Acoustic Echo Cancellation prevents TTS self-triggering; user speech cuts playback in `<15 ms` and steers the active turn.
- **Lazy Unload & 1-Click Downloader**: Models download to `~/.vouy/models/voice/` with SHA-256 verification and auto-unload after configurable idle timeout to keep tray RAM at **~20–35 MB**.

---

## 13. Persistent Memory, Macro Compiler & Live UI Self-Editing

### 13.1 SQLite Schema Migrations (`app/src/db.rs`, `LATEST: 3 → 5`)
Reuses Vouy's bundled `rusqlite = "0.37"` and `app/src/memory.rs::contains_secret()` redaction before every write:
- **Migration v4 (Memory, Playbooks, Macros, Undo)**:
  ```sql
  CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(content, tags, content='memories', content_rowid='id');
  CREATE TABLE IF NOT EXISTS memory_embeddings(memory_id INTEGER PRIMARY KEY, model TEXT NOT NULL, dim INTEGER NOT NULL, vec BLOB NOT NULL);
  CREATE TABLE IF NOT EXISTS app_playbooks(id INTEGER PRIMARY KEY AUTOINCREMENT, app_id TEXT NOT NULL, quirk TEXT NOT NULL, confidence REAL NOT NULL DEFAULT 1.0, updated_ms INTEGER NOT NULL);
  CREATE TABLE IF NOT EXISTS compiled_macros(id TEXT PRIMARY KEY, trigger_phrase TEXT NOT NULL, app_scope TEXT NOT NULL DEFAULT '', steps_json TEXT NOT NULL, run_count INTEGER NOT NULL DEFAULT 0, avg_ms INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL);
  CREATE TABLE IF NOT EXISTS action_log(id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, space TEXT NOT NULL, step_json TEXT NOT NULL, before_dom_hash TEXT NOT NULL, undo_json TEXT, ts_ms INTEGER NOT NULL);
  ```
- **Migration v5 (Spaces & VM Profiles)**:
  ```sql
  CREATE TABLE IF NOT EXISTS spaces(id TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, config_json TEXT NOT NULL, last_used_ms INTEGER NOT NULL DEFAULT 0);
  ```
- **Self-Evolving Macro Compiler**: Tracks recurring normalized `(intent, app_id, action_sequence)` tuples. After 2+ successful runs (or `/record <name>` / *"remember how you just did that as 'morning setup'"*), compiles the Semantic Screen Graph steps into `compiled_macros` for **<20 ms, 0-token** Tier-0 execution.

### 13.2 Live UI Self-Editing (`crates/glide-ui-model` + `app/src/theme.rs`)
- Typed `~/.vouy/theme.toml` + `~/.vouy/layout.toml` hot-reloaded on save via file watcher, overriding `app/src/theme.rs` defaults at 120 FPS:
  - `preset` (any of Vouy's 11 presets), `material` (`liquid_glass | frosted_glass | acrylic | black | normal`), `blur_level` (`0.0..1.0`), `opacity` (`0.0..1.0`), `accent_hex`, `pill_width`, `pill_height`, `corner_radius`, `anchor` (`bottom_center | top_center | floating_orb`), `font_scale`, `waveform_style`, `annotation_color`, `annotation_stroke_px`, `show_elapsed_timer`, `per_app_overrides`.
- Every `/ui <change>` or voice restyle validates against the schema, snapshots previous TOML into an in-memory/SQLite undo stack, and offers **1-click Undo / Reset to Default**.

---

## 14. Visual Look, Pill UX & Unstoppable Differentiators

### 14.1 Vouy Visual Design Language (Zero AI Slop)
- **No AI Slop**: Zero purple/rainbow gradients, zero sparkle icons, zero neon borders, zero cluttered 10-badge bars (enforces `docs/feature-decisions.md` restraint & reduced-motion compliance).
- **11 Vouy Presets** (`app/src/theme.rs`): Dark (`Graphite`, `Pitch`, `Midnight`, `Moss`, `Ember`, `Plum`) & Light (`Paper`, `Linen`, `Sky`, `Sage`, `Rose`) + custom hex accent + `rounded_canvas` + `dither_backdrop` + optional `Pixel Horizon` backdrop.
- **5 Material Finishes** (with live Blur & Opacity sliders): **Liquid Glass** (off on greeting per `feature-decisions.md`), **Frosted Glass**, **Acrylic**, **Black** (OLED `#000000` + `1px` `line_strong`), **Normal**.
- **Floating HUD Bar Continuity (macOS & Linux Unchanged + Windows Parity)**:
  - Keep the **current floating Glide HUD bar** on macOS (`GlideHUDController` in `app/apple/glide_hud.swift`: compact/expandable glass pill, `Model` submenu, `Dictation`, `Copy`, `Mic`, `Screen`, `Stop`, `Close`, blue wave activity sweep) and Linux **unchanged** in feel and layout.
  - **Port this exact same floating bar to Windows** (native topmost Acrylic/Mica borderless panel with identical controls, compact/expand toggle, and activity sweep, enabling HUD mode on Windows where `preview::supported()` currently returns `false`).
  - **Additive Plan Enhancements (Only Where Specified)**:
    1. Subtle **Space selector dot/label** (`Local · Live/Ghost` · `VM` · `Cloud`) integrated cleanly at the left edge of the bar (`Moss` / `Ember` / `Midnight` hue).
    2. Inline **`/`, `@`, `#` keyboard-first popover** (`t.menu` + `t.line_strong`) above/below the input field.
    3. **Smart Ghost Mode 1-tap prompt** when busy (`[Switch to Ghost]` · `[Keep Live]`).
    4. **Progressive disclosure**: OpenUI interactive response cards (`t.field`, `rounded(px(14.))`), Swarm Mission Control drawer, VM Spaces Manager, and Memory/Macros stay hidden until invoked.
    5. **`/ui` live customization**: Users can still customize pill size, material, blur, opacity, anchor, or orb mode via `theme.toml`/`layout.toml` with 1-click reset to the default Vouy bar.
- **60 FPS Click-Through GPU Annotations**: Keeps and refines `app/apple/glide_hud.swift`, `cu_overlay.py`, and `cu_windows_daemon.ps1` with clean thin rings, crisp arrows, subtle dimmed spotlight, minimal floating callout card, and gentle cursor halo.

### 14.2 Five Unstoppable Differentiators
1. **Workflow Recorder ("Watch Me Once")**: `/record <name>` captures Semantic Screen Graph events (not fragile pixels) into parameterized `<20 ms` Tier-0 macros.
2. **Time-Travel Action Log & Safe Undo**: Logs before/after DOM state in `action_log`; `/undo [n]` or *"undo that"* reverts reversible actions (file moves, text edits, closed tabs, clipboard).
3. **Cross-Device Encrypted Mesh (Tailscale / LAN)**: Control studio desktop from laptop (or offload heavy VM tasks) over P2P `vouy-daemon` extending `app/src/remote_server.rs` (`x25519-dalek` + `aes-gcm`).
4. **Built-In "Share 10s Demo Clip" (`/clip`)**: 1-click clean cropped video/GIF capture of the pill + live annotations.
5. **Dual Mode (`vouy mcp`)**: Extends Zig `src/mcp/` (stdio + Streamable HTTP) exposing Desktop DOM, Ghost Mode, Overlay & VMs so Claude Code, Cursor, Codex, or OpenCode can drive any OS through Vouy.

---

## 15. Complete Command Grammar (`/`, `@`, `#`) & Composio Connect (`crates/glide-tools`)

Typing `/`, `@`, or `#` inside the 3-element pill opens a keyboard-first inline popover (`t.menu` + `t.line_strong`). All commands also work by voice.

- **Power Mode Slash Commands**:
  - `/swarm <goal>` — Parallel Crew teammates across tabs, windows, Local VMs, or Cloud boxes + Mission Control.
  - `/megacook <goal>` — Autonomous deep execution (auto-spins Omarchy VM or InstaBox Cloud VM if needed, verifies until done, returns OpenUI summary).
  - `/ultrasweep [target]` — Multi-app cleanup & triage (`#gmail`, `#slack`, stale browser tabs, Desktop/Downloads, idle apps).
  - `/teach <topic>` — Interactive Tutor Mode with live click-through spotlights, numbered rings, and callouts (no mouse hijack).
  - `/ghost <task>` / `/live <task>` — Force Ghost Mode or Live Cursor for a single task.
  - `/record <name>` — "Watch Me Once" workflow recorder → `<20 ms` Tier-0 macro.
  - `/research <topic>` — Parallel background CDP browser tabs → OpenUI comparison table.
  - `/ship` — Run tests/build in active repo or VM, summarize diff, open/update PR via `#github`.
  - `/focus [duration]` — Silence notifications, tile workspace apps, queue `#slack`/`#gmail` digests.
  - `/vm [preset]` / `/cloud [name]` — Switch to or spin up a Local VM (`omarchy`, `ubuntu`, `windows`) or InstaBox Cloud VM.
- **Universal Agent Slash Commands**:
  - `/status` · `/pause` · `/resume` · `/stop` · `/undo [n]` · `/model [harness/model]` · `/space [local|vm|cloud]` · `/memory [show|forget|pin]` · `/voice [on|off|mute|<voice>]` · `/ui <change>` · `/clip` · `/reset` · `/help`
- **`@` Crew Teammates (App-Wide)**: Directly queries Vouy's existing Crew registry (`app/src/crew.rs` / `~/.vouy/crew.json`) with fuzzy autocomplete (`@atlas`, `@nova`, `@pixel`, `@ops`, `@all`) across **Glide, Chat, and Crew**; supports multi-teammate chaining (`@nova pull pricing from #tab and @atlas update the spreadsheet in #vm`).
- **`#` Composio Connect (Lives in `Extensions → Connectors`) & Local Context (`crates/glide-tools`)**:
  - **App-Wide `Extensions → Connectors` Hub (`app/src/view_extensions.rs`, `Tab::Connectors`)**: Replaces the current connector stubs with **Composio Connect (`https://connect.composio.dev/mcp`)** — Free Hobby Tier (**\$0/mo, no credit card, 100,000 tool calls/mo**, 20,000 managed OAuth apps + unlimited BYO across 2,000+ toolkits) via Streamable HTTP MCP (`x-consumer-api-key`) using **7 meta-tools** (`COMPOSIO_SEARCH_TOOLS`, on-demand browser OAuth, parallel execution).
  - **Works Everywhere in Vouy**: Users connect/manage `#gmail`, `#slack`, `#github`, `#notion`, `#linear`, `#calendar`, `#drive`, `#discord`, `#jira`, `#figma` once on the **Connectors** page, and every connected app is immediately callable via `#<app>` in **Chat, Crew, Glide (in Ghost Mode with zero browser UI), and Tides** (auto-opening the OAuth approval link if unlinked).
  - **Local `#` Triggers (Zero Cloud)**: `#window`, `#tab`, `#clipboard`, `#file <path>`, `#screen` (1-shot opt-in vision capture), `#vm`, `#cloud`.

---

## 16. Safety, Privacy & Guardrails

1. **Instant Human Priority**: Live Cursor pauses in `<10 ms` on mouse movement `>12 px` or keystroke in another window.
2. **Double-`Esc` (<1 s) Global Kill Switch**: Immediately halts all agents/swarms, cuts voice, clears overlays.
3. **Destructive Action Gate**: OpenUI confirmation card (or voice *"confirm"*) before sending messages/emails, deleting files, submitting payments, or modifying security settings (integrates with Zig `src/core/permissions`).
4. **Sensitive Window Exclusion**: Password managers (1Password, Bitwarden, Keychain, KeePass), auth prompts, and user-excluded apps are masked inside `glide-perception` before any text or image leaves memory.
5. **Zero Unwanted Cloud Leakage & Air-Gapped Mode**: Local voice + local Semantic Screen Graph + local SQLite memory; optional **100% Air-Gapped Mode** blocks all outbound non-localhost sockets when using Ollama/local-only.
6. **Prompt-Injection Defense**: Screen/DOM text strictly tagged as untrusted data; `DesktopPlan` validator enforces strict action schemas, coordinate bounds, rate limits, and loop detection; `memory.rs::contains_secret()` filters secrets on all writes.

---

## 17. One-Shot Phased Implementation Plan & Verification Gates

### Dedicated Glide Settings Page (`app/src/view_settings.rs` → `Section::Glide`)
- Shown in the Settings sidebar **whenever `crate::config::computer_use_enabled()` is true** (with a direct link from Runtime / Computer Use when enabled).
- Houses **all** Glide toggles and settings in one clean page:
  - **Control & Speed**: Default Control Mode (`Live` vs `Ghost`), `auto_ghost_when_busy`, Vision fallback (`Always allow vision fallback`).
  - **Interface & OpenUI**: OpenUI responses (`Auto / On / Off`), Material finish (`Liquid Glass`, `Frosted Glass`, `Acrylic`, `Black`, `Normal`), Glass Blur & Opacity sliders (`0.0–1.0`), `/ui` Reset to Default.
  - **Spaces & Cloud**: Local VM Runtime add-on (install/status, `Omarchy`/`Ubuntu`/`Windows`/`macOS` presets, per-VM CPU/RAM/Storage sliders), InstaBox OAuth/API key & BYO Cloud.
  - **Local Voice Stack**: VAD/STT/TTS model selector (`Silero VAD v5`, `Moonshine v2`, `whisper.cpp`, `Mach Boom`, `Phonon 31m`, `Kokoro-82M`, `PiVo-1.4M`), 1-click SHA-256 download, lazy unload timeout.
  - **Safety Guardrails**: Destructive action confirmation gate, sensitive window exclusion list, 100% Air-Gapped mode.

### Phase 1 — Workspace, Core Speed Engine, Windows HUD Bar Parity & Inline Grammar
- **Files to Create/Edit**:
  - Root `Cargo.toml` workspace wrapping `app/` + `crates/glide-core`, `crates/glide-shortcuts`, `crates/glide-ui-model`.
  - Port `PhraseWindow`, `DesktopPlan`, `QuickCommand`, and safety validator into `crates/glide-core`.
  - Replace `vouy ask` & `curl` subprocess spawns in `app/src/view_glide.rs` with persistent keep-alive HTTP/2 SSE + incremental streaming JSON action dispatch.
  - **Keep macOS (`app/apple/glide_hud.swift`) and Linux floating HUD bar UI/UX unchanged**, and **port that exact same floating bar to Windows** (`app/src/preview.rs` + Windows native Acrylic/Mica floating panel) so Glide HUD works identically across all 3 OSes.
  - Add the plan's targeted bar/view additions: subtle Space dot (`Local`), `/`, `@` (linked to `app/src/crew.rs`), `#` inline popover, and live-reloaded `theme.toml`/`layout.toml` over `app/src/theme.rs` with 5 material finishes & undo stack.
- **Verification Gate**:
  - `cargo test --workspace` passes unit tests for `PhraseWindow`, `CommandAst`, `DesktopPlan` validator, Tier-0 shortcuts, and theme hot-reload.
  - `vouy-app` launches `<150 ms` (~25 MB idle RAM), zero subprocess spawns per inference turn, existing macOS/Linux HUD bar renders unchanged, and Windows floating HUD bar matches 1:1 across `Graphite` and `Paper` presets.

### Phase 2 — Vision-Free Perception, Smart Ghost Mode & Zero-Copy Capture
- **Files to Create/Edit**:
  - `crates/glide-perception`: macOS `AXUIElement` FFI (`app/apple/glide_hud.swift` + `app/src/preview.rs`), Windows native `IUIAutomation`, Linux `AT-SPI2` + compositor IPC, Browser CDP bridge, CPU ONNX `ocrs` OCR, incremental `DesktopDomDiff`.
  - `crates/glide-control`: Ghost Mode direct A11y/CDP/OS-API invocation, Live Bézier cursor, global human-takeover hook, Smart Busy Detector (`2+ takeovers / 20 s`), double-`Esc` kill switch.
  - `crates/glide-capture`: Opt-in `ScreenCaptureKit` (macOS), `DXGI`/`WGC` (Windows — fixes missing Watch frame), `PipeWire`/`wlr-screencopy` (Linux) with dHash dirty-frame skip.
  - Thin `app/src/computer.rs` to dispatch through `glide-perception` + `glide-control`.
- **Verification Gate**:
  - Click, type, and drive background native apps + browser tabs in `<40 ms` **without moving the host cursor**.
  - `#screen` capture-to-bytes `<15 ms` on macOS, Windows, and Linux; Windows & Linux compile green in CI.

### Phase 3 — Unified 100% Local ONNX Voice Stack
- **Files to Create/Edit**:
  - `crates/glide-voice`: `cpal` audio I/O, `ort` Silero VAD v5, Moonshine v2 streaming STT, optional `whisper.cpp`, Mach Boom / Phonon 31m / Kokoro-82M / PiVo-1.4M streaming TTS, AEC + `<15 ms` barge-in, 1-click SHA-256 model downloader, lazy idle unload.
  - Wire `app/src/linux_voice.rs`, `dictation.rs`, `windows_dictation.rs`, and `view_glide.rs` to `glide-voice` + `PhraseWindow`.
- **Verification Gate**:
  - Local voice round-trip `<250 ms` to first TTS audio, `<15 ms` barge-in cut, `0` cloud tokens burned in silence, idle RAM `<35 MB`.

### Phase 4 — Universal Harnesses, Composio `#` Tools, OpenUI & 60 FPS Overlays
- **Files to Create/Edit**:
  - `crates/glide-harness` + `app/src/integrations.rs`: Keep-alive OpenRouter/Groq/Cerebras/OpenAI/Anthropic/Google/Ollama SSE + Dual-Model Router + persistent ACP pool (`app/src/engine.rs`) + extend `integrations.rs` (`Claude Code`, `Antigravity`, `OpenCode`, `Muse Code`) with `Codex` (`codex app-server --stdio`), `Pi`, and `OpenClaw` + opt-in `#screen` vision fallback (shared across Chat, Crew, Glide, Tides).
  - `crates/glide-tools` + `app/src/view_extensions.rs`: Wire **Composio Connect** (`https://connect.composio.dev/mcp`, 7 meta-tools, OAuth handoff) directly into **`Tab::Connectors`** on the Extensions page (replacing the current connector stubs) so connected apps work across **Chat, Crew, Glide, and Tides**, plus local `#window`/`#tab`/`#clipboard`/`#file`/`#screen`/`#vm`/`#cloud` resolvers.
  - `crates/glide-openui`: Streaming OpenUI Lang parser + auto-repair + GPUI component bindings in `view_glide.rs` (and optional in `view_chat.rs`).
  - Polish 60 FPS click-through GPU overlays (`glide_hud.swift`, `cu_overlay.py`, `cu_windows_daemon.ps1`) with reduced-motion support.
- **Verification Gate**:
  - Multi-step cross-app tasks complete **vision-free** in `<150 ms/step`; `Extensions → Connectors` connects & invokes `#gmail`/`#github` Composio tools cleanly across Glide and Chat; OpenUI cards/forms/tables/charts stream natively in Vouy theme.

### Phase 5 — 3-Space Execution (Local VMs + InstaBox Cloud), Crew Teammates & Swarm
- **Files to Create/Edit**:
  - `daemon/vouy-daemon`: ~6 MB static guest agent (`vsock` + encrypted TCP/SSH RPC).
  - `crates/glide-spaces` + `vm-templates/`: Optional Local VM Runtime add-on (`Virtualization.framework` / WSL2+Hyper-V+QEMU-WHPX / KVM+`incus`, Omarchy Linux preset, per-VM CPU/RAM/storage sliders) + InstaBox free Cloud VM API/OAuth (`app/src/oauth.rs`, `api.instabox.sh/v1/machines`, 5 snapshots) + BYO SSH/Tailscale/Docker/Fly/Hetzner/Oracle/Codespaces/E2B.
  - `crates/glide-swarm` + `app/src/crew.rs` / `view_crew.rs`: Extended `BotProfile`, `@teammate` routing & chaining, `/swarm`, `/megacook`, `/ultrasweep`, input-field lock manager, multi-agent cursor halos, Mission Control drawer.
- **Verification Gate**:
  - Spin up & control an isolated Omarchy VM or InstaBox Cloud VM without touching host cursor; run 2+ `@teammates` simultaneously via `/swarm` with distinct local voices.

### Phase 6 — Self-Evolving Memory, Macro Compiler, `/ui`, `vouy mcp` & Signed Release
- **Files to Create/Edit**:
  - `app/src/db.rs` (migrations v4 & v5) + `app/src/memory.rs`: SQLite FTS5 + ONNX mini-embeddings, Per-App Playbooks, Self-Evolving Macro Compiler, `/record` workflow recorder, Time-Travel Action Log & `/undo`.
  - Live `/ui` voice/text restyling + `/clip` 10-second cropped demo recorder.
  - Cross-device encrypted mesh in `app/src/remote_server.rs`.
  - Extend Zig `src/mcp/` for `vouy mcp` (stdio + Streamable HTTP exposing Desktop DOM, Ghost Mode, Overlay & VMs).
  - `.github/workflows/build.yml`: Signed `.dmg`, `.msi`, `.AppImage`, `.deb` + automated Skydive comparison benchmark suite (p50/p95 capture `<15 ms`, direct action `<10 ms`, Tier-0 `<15 ms`, Tier-1 `<40 ms`, Tier-2 `<150 ms`).
- **Verification Gate**:
  - Repeated task auto-compiles to `<20 ms` zero-token macro; `/ui` restyles pill live with 1-click undo; `vouy mcp` drives desktop from Claude Code/Cursor; CI matrix green across macOS, Windows, and Linux.
