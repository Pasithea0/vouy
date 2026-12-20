<div align="center">

<img src="app/assets/icon/vouy-full.png" alt="Vouy" height="64" />

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/wordmark-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/wordmark-light.svg" />
  <img src="docs/images/wordmark-light.svg" alt="Vouy" height="36" />
</picture>

<br /><br />

**Native Zig + Rust AI coding and task workspace for macOS, Windows, and Linux.**

Single binary · 40+ cloud & local models · Multi-agent Crew · Glide voice & screen HUD · Native desktop & iOS control · Built-in Browser, Office & Folios · My Attention & Tides · Encrypted Remote Server

[Website](https://vo.uy) · [Complete Guide](VOUY_GUIDE.md) · [Changelog](CHANGELOG.md) · [Architecture](docs/architecture.md) · [Remote Engine](docs/remote-engine.md) · [JavaScript SDK](sdk/README.md) · [License](LICENSE)

</div>

---

## Why Vouy

Most AI coding tools wrap a browser in Electron, bog down on long sessions, and leave you juggling separate apps for planning, spreadsheets, browser debugging, and background jobs.

Vouy compiles a **Zig 0.17 core agent engine** and a **Rust GPUI desktop interface** (Metal, Vulkan, DirectX 11) into **one native executable**. No Electron, no Node runtime required to run the app, no forced account sign-in, and no telemetry. Your sessions, SQLite workspace, and API keys (`0600`) stay on your machine.

---

## Core Capabilities

### Single-Binary Native Architecture
- **Zig Core + Rust GPUI:** The desktop window spawns itself in `acp` mode (`Vouy acp`) and talks over newline-delimited JSON-RPC 2.0 (ACP) via stdio. If an engine process crashes, the UI stays up; the same engine runs standalone from the terminal or headless on a server.
- **Local-First Storage:** Preferences, project metadata, thread caches, drafts, and persistent memories live in a WAL-mode SQLite database (`~/.vouy/vouy.db`), alongside CRC-32C-verified session logs in `~/.vouy/sessions/v2/`.
- **Zero Artificial Step Caps:** Built for long autonomous runs with parallel read/subagent/host tool execution, atomic multi-edit `edit_file` (with TOCTOU-safe staging), structured context compaction, and delivery-aware crash/network recovery.

### Models, Local LLMs, CLI Bridge & Effort Control
- **40+ Providers & Custom Endpoints:** Built-in support for Anthropic, OpenAI / ChatGPT Codex, DeepSeek, Google Gemini, OpenRouter, xAI Grok, Qwen, Kimi Code, GitHub Copilot, Mistral, Groq, Cerebras, Together, Fireworks, Perplexity, and any custom OpenAI- or Anthropic-compatible `http://` or `https://` endpoint (`vLLM`, `llama.cpp`, LiteLLM).
- **Local & On-Device Models:** Direct integration with **Ollama**, **Ollama Cloud**, **LM Studio**, and on-device **Apple Intelligence** (`FoundationModels` on macOS 26+ via a local OpenAI-compatible bridge at `127.0.0.1:11436/v1`).
- **Fast Streaming CLI Bridge & Importer:** Connect local CLIs such as **Claude Code** (`stream-json` true SSE streaming) and **Antigravity** without UI stutter, or import existing sessions and projects from 8 external tools (Claude Code, Codex CLI, OpenCode, Antigravity, Gemini CLI, Cursor, Aider, Continue).
- **6-Level Effort Slider:** Tune reasoning depth from `Low` -> `Medium` -> `High` -> `Extra` -> `Max` -> `Ultracode`, backed by provider effort mapping, mid-session effort anchoring (preserving prompt caches), model fallback routing (`Route`), Anthropic prompt-cache warming, and a trivial-greeting fast-path.
- **Smart Composer:** Inline `/` commands (`/plan`, `/goal`, `/forge`, `/sites`, `/compact`, `/tide`, `/attention`, `/folio`, and more), `@` file/folder/MCP mentions, `$` skills and tools, expandable reasoning traces, and a live context-window meter.

### Multi-Agent Crew
- **Specialized Teammates:** Ships with 5 starter mates (`project-mate`, `design-mate`, `writing-mate`, `research-mate`, `qa-mate`), plus full customization for roles, instructions, avatars, colors, and target hosts.
- **Parallel Collaboration:** `@mention` teammates to trigger concurrent handoffs (up to `max_concurrent_agents`), track live `[[status: ...]]` progress, recover from interrupted runs via saved checkpoints, and pin **Crew Pets** to the sidebar.
- **Currents (`team_ask`):** Query multiple configured providers in parallel and synthesize their answers in one turn.

### Glide & Voice
- **Floating HUD & Live Screen Watch:** On macOS, Glide floats as a borderless glassmorphic pill (`NSGlassEffectView` on macOS 26+ / `NSVisualEffectView` fallback) across Spaces and fullscreen apps, with a 7-bar audio waveform, screen watching, and a global `Esc` x 2 emergency stop. Linux includes an in-app Glide workspace with 1-click local voice setup.
- **Local Dictation & Neural TTS:** Real-time speech-to-text via Apple `SFSpeechRecognizer` (macOS) or local **faster-whisper** (Linux), paired with **Kokoro-82M** neural TTS, Edge TTS, or native OS speech synthesis.

### Computer Use & iOS Simulator
- **Cross-Platform Desktop Automation:** 31 native actions covering window management, accessibility UI tree inspection, text clicking, pointer/keyboard/clipboard control, browser tab automation, batched actions, and click-through visual guidance overlays:
  - **macOS:** `CGEvent`, `AXUIElement`, AppleScript, and `GlideAnnotationOverlay`.
  - **Linux:** Native Wayland `RemoteDesktop` + `ScreenCast` portals, AT-SPI2, KWin/Hyprland/X11 window control, and a Qt6 click-through overlay.
  - **Windows:** Silent Win32 + .NET `UIAutomationClient` worker with a layered WinForms overlay.
- **iOS Simulator (macOS):** Boot, control, install, launch, screenshot, and tap inside Xcode simulators (`xcrun simctl` + `idb`) directly from a live iPhone bezel in the right sidepanel.

### Vouy Anywhere (Remote & Messaging)
- **Encrypted Personal Server:** Run `vouy-app remote-serve` on a home machine or VPS with `X25519` + `AES-256-GCM` encryption, salted SHA-256 + 256-bit passkey auth, rate limiting, built-in `cloudflared` / `tailscale` / `ngrok` tunnels, and QR pairing with Vouy mobile.
- **Messaging & Voice Bridges:** Run tasks and receive updates over **Telegram**, the 24/7 macOS **iMessage** bridge (with wake-on-message), **Email**, and **FaceTime Audio** / local voice calls.

### Built-in Browser Preview, Office Preview & Folios
- **Embedded Browser:** Native `WKWebView` (macOS, with continuous 12px rounded corners) and offscreen Chromium `QtWebEngine` (Linux) with URL navigation, DOM element inspection (click any element to attach its selector + screenshot to the composer), JS console capture, and one-click error fixing.
- **Native Office Preview:** Inspect `.xlsx`, `.csv`, and `.tsv` spreadsheets (grid, sheet tabs, formula bar, formatted headers and totals), `.docx` Word documents, `.pptx` slide decks, and `.pdf` files right inside the workspace.
- **Folios, Diffs & Files:** Versioned, exportable deliverables across 13 formats (`markdown`, `mdx`, `code`, `html`, `chart`, `table`, `spreadsheet`, `presentation`, `diagram`, `diff`, `3d`, `media`, `terminal`), alongside live Git Review diffs and a syntax-highlighted project file viewer.

### My Attention & Tides
- **My Attention:** Local SQLite-backed Notion-style workspace with **Tasks** (priorities, statuses, tags), **Pages** (Markdown notes and specs), and **Databases** (Table and Kanban Board views). Both you and the agent (via the `attention` tool) can create pages, update boards, and check off tasks.
- **Tides:** Scheduled background automations with an inline plain-English composer, per-Tide permission levels (`read` / `edit` / `full`), run history, and native OS background services (`LaunchAgent` on macOS, `systemd --user` on Linux, Task Scheduler on Windows) so jobs keep running even when the app is closed.

### Extensions, Connectors, Skills & Memory
- **1-Click MCP Marketplace:** Search and install MCP servers directly from **LobeHub**, **Smithery**, GitHub repositories, npm packages, or direct URLs, with hot reload and shared server pooling across sessions.
- **Cross-Platform OAuth Connectors:** One-click sign-in for GitHub, Linear, Cloudflare, Figma, Slack, Stripe, Supabase, Notion, Sentry, Datadog, and 30+ other services across macOS, Windows, and Linux.
- **Skills, Rules, Hooks & Memory:** Ships with 7 cross-device skills (`vouy-cross-device`, `vouy-office-suite`, `vouy-sites-builder`, `vouy-tides-automation`, `vouy-attention-planner`, `vouy-mcp-mastery`, `vouy-deep-engineering`), supports custom `SKILL.md` directories (including `.claude`, `.codex`, `.opencode`, `.agents`), scoped `AGENTS.md` instructions, trust-verified `hooks.json` lifecycle hooks, and SQLite memory with automatic secret/PII filtering.

---

## Quick Install

**macOS & Linux (CLI + Desktop App):**
```bash
curl -fsSL https://agents.vo.uy/install | sh
```
Pass `--cli` for the standalone CLI only, or `--app` on Linux to install the desktop AppImage.

**Windows (PowerShell):**
```powershell
irm https://agents.vo.uy/install.ps1 | iex
```

**Linux Headless Remote Server:**
```bash
curl -fsSL https://agents.vo.uy/install-server | sh
```

---

## CLI, SDK & Embeddable Targets

The same Zig core powers the terminal CLI, headless automation, and embeddable runtimes:

```bash
# Interactive terminal session
vouy

# Headless single-shot task with JSON or streaming events
vouy ask --effort high "Audit the auth middleware and write regression tests"
vouy ask --stream-events "Summarize recent git commits"

# Draft or create PRs and issues, manage Tides and Crew, or run diagnostics
vouy pr --create
vouy tides list
vouy crew list
vouy doctor --all
```

- **JavaScript / TypeScript SDK (`sdk/`):** Embed the Vouy engine programmatically via [sdk/README.md](sdk/README.md).
- **WASI WebAssembly & Node-API:** Build `vouy-core.wasm` (`zig build -Dwasm-surface=core`), `vouy-term.wasm` (`zig build -Dwasm-surface=term`), or the native Node-API addon `libvouy.node` (`zig build -Dnapi-surface=core`).

---

## Build from Source

Prerequisites: **Zig 0.17.1**, **stable Rust**, and **Bun** (all workspace scripts use Bun).

| Platform | Command | Output |
| --- | --- | --- |
| **macOS** | `bun run build:mac` | `app/dist/Vouy.app` + `.dmg` |
| **Windows** | `bun run build:windows` | `app/dist/Vouy.exe` + `VouySetup.exe` |
| **Linux** | `bun run build:linux` | `app/dist/Vouy-<arch>.AppImage` |

For a fast local macOS `.app` bundle without creating a `.dmg`:

```bash
./app/bundle.sh
```

Build the standalone Zig CLI or desktop binary directly:

```bash
zig build -Doptimize=ReleaseSafe
cd app && cargo build --release
```

Run tests:

```bash
zig build test-vouy
cargo test --manifest-path app/Cargo.toml
```

---

## Documentation

- [Complete Guide](VOUY_GUIDE.md) — Full walkthrough of harness internals, tools, shortcuts, CLI, and builds
- [Architecture](docs/architecture.md) — Single-binary Rust + Zig process model and ACP protocol flow
- [Remote Engine](docs/remote-engine.md) — Running Vouy on a remote host
- [Desktop Setup](app/README.md) — Native GPUI platform notes
- [JavaScript SDK](sdk/README.md) — Embedding Vouy in JS/TS apps
- [Changelog](CHANGELOG.md) — Release history

## Licensing

See [LICENSE](LICENSE) for the desktop app, CLI, engine, and JavaScript SDK terms, [LICENSES](LICENSES) for full license texts, and [app/assets/licenses](app/assets/licenses) for bundled fonts and icons.

[Terms of Service](https://vo.uy/terms) · [Privacy](https://vo.uy/privacy) · [Licenses](https://vo.uy/licenses)
