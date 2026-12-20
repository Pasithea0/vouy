<div align="center">

<img src="app/assets/icon/vouy-full.png" alt="Vouy" height="68" />

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/wordmark-dark.svg" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/wordmark-light.svg" />
  <img src="docs/images/wordmark-light.svg" alt="Vouy" height="38" />
</picture>

<br /><br />

**One fast native workspace for coding, browsing, planning, and shipping with AI.**

[English](README.md) · [Español](docs/readme/README.es.md) · [Français](docs/readme/README.fr.md) · [Deutsch](docs/readme/README.de.md) · [日本語](docs/readme/README.ja.md) · [中文](docs/readme/README.zh.md) · [العربية](docs/readme/README.ar.md) · [Português](docs/readme/README.pt.md) · [한국어](docs/readme/README.ko.md)

<br />

[![Release](https://img.shields.io/github/v/release/mohameodo/vouy?style=flat-square&label=release&color=111111)](https://github.com/mohameodo/vouy/releases)
[![Open Issues](https://img.shields.io/github/issues/mohameodo/vouy?style=flat-square&label=issues&color=111111)](https://github.com/mohameodo/vouy/issues)
[![Open PRs](https://img.shields.io/github/issues-pr/mohameodo/vouy?style=flat-square&label=pull%20requests&color=111111)](https://github.com/mohameodo/vouy/pulls)
[![Stars](https://img.shields.io/github/stars/mohameodo/vouy?style=flat-square&label=stars&color=111111)](https://github.com/mohameodo/vouy/stargazers)
[![License](https://img.shields.io/github/license/mohameodo/vouy?style=flat-square&color=111111)](LICENSE)

[Website](https://vo.uy) · [Issues](https://github.com/mohameodo/vouy/issues) · [Pull Requests](https://github.com/mohameodo/vouy/pulls) · [Complete Guide](VOUY_GUIDE.md) · [Changelog](CHANGELOG.md)

</div>

---

## Why people switch to Vouy

Most AI coding tools ship a heavy browser wrapped in Electron. They eat memory, slow down during long sessions, and still leave you bouncing between your editor, terminal, browser, notes app, spreadsheets, and cron scripts.

**Vouy puts everything into a single native binary built with Zig and Rust (GPUI).**

It opens fast, scrolls at full refresh rate on Metal, Vulkan, and DirectX 11, and keeps working even on huge codebases and long multi-step tasks. No Electron, no required Node runtime, no forced cloud account, and no telemetry. Your history, drafts, SQLite database, and API keys stay right on your computer.

---

## What it feels like to use

- **Actually fast.** The agent engine is written in Zig 0.17 and the desktop app is rendered directly on your GPU with Rust GPUI. Tool calls, file reads, diffs, and streaming responses stay responsive even when an agent works through dozens of steps.
- **Built for real work, not just chat.** You get a live embedded browser (click any element to inspect and fix it), native previews for `.xlsx`, `.docx`, `.pptx`, and `.pdf`, syntax-highlighted file viewing, Git diffs, and exportable Folios right beside your conversation.
- **Use any model you already trust.** Connect 40+ cloud providers (Anthropic, OpenAI, DeepSeek, Gemini, OpenRouter, xAI, Qwen, Mistral, Groq, Copilot, and custom endpoints) or run completely locally with Ollama, LM Studio, and on-device Apple Intelligence.
- **One calm place to run projects.** Plan tasks and notes in **My Attention** (tasks, Markdown pages, tables, and Kanban boards), schedule recurring background jobs with **Tides** (which keep running even when the app is closed), and let specialized **Crew** teammates split work in parallel.
- **Works across your whole machine and phone.** Control desktop windows with **Computer Use**, test apps inside the **iOS Simulator** (macOS), talk hands-free with **Glide** voice HUD, or connect from anywhere through the encrypted **Remote Server** and Telegram, iMessage, or Email bridges.
- **Stays sharp on long runs.** Atomic multi-edits, structured context compaction, persistent memory, project rules (`AGENTS.md`), MCP marketplace extensions, and reusable skills help even smaller or faster models finish big jobs reliably.

---

## Install in one line

**macOS & Linux (desktop app + CLI):**
```bash
curl -fsSL https://agents.vo.uy/install | sh
```
Use `--cli` for the terminal tool only, or `--app` on Linux for the AppImage.

**Windows (PowerShell):**
```powershell
irm https://agents.vo.uy/install.ps1 | iex
```

**Linux headless remote server:**
```bash
curl -fsSL https://agents.vo.uy/install-server | sh
```

---

## Using the terminal

The same Zig core runs straight from your shell:

```bash
# Open an interactive session
vouy

# Run a focused task from the command line
vouy ask --effort high "Review the auth middleware and add regression tests"

# Check setup, background jobs, and teammates
vouy doctor --all
vouy tides list
vouy crew list
vouy pr --create
```

Want to embed Vouy in another app? Check the [JavaScript / TypeScript SDK](sdk/README.md), WebAssembly targets (`zig build -Dwasm-surface=core`), or Node-API addon (`zig build -Dnapi-surface=core`).

---

## How it works inside

- **Single binary, clean boundary:** The Rust GPUI app spawns the Zig engine in `acp` mode and talks over newline-delimited JSON-RPC 2.0 (ACP) via stdio. If an engine process restarts, the UI stays open.
- **Local-first storage:** Settings, project metadata, caches, drafts, and memories live in WAL-mode SQLite (`~/.vouy/vouy.db`). Session logs live in `~/.vouy/sessions/v2/`.
- **Smart reasoning control:** Dial effort smoothly from `Low` to `Ultracode`, preserve prompt caches across turns, and route tasks to the right model automatically.

For the full deep dive, read [docs/architecture.md](docs/architecture.md) and [VOUY_GUIDE.md](VOUY_GUIDE.md).

---

## Build from source

Requirements: **Zig 0.17.1**, **stable Rust**, and **Bun**.

| Platform | Command | Output |
| --- | --- | --- |
| macOS | `bun run build:mac` | `app/dist/Vouy.app` and `.dmg` |
| Windows | `bun run build:windows` | `app/dist/Vouy.exe` and `VouySetup.exe` |
| Linux | `bun run build:linux` | `app/dist/Vouy-<arch>.AppImage` |

Quick local macOS bundle:
```bash
./app/bundle.sh
```

Run tests:
```bash
zig build test-vouy
cargo test --manifest-path app/Cargo.toml
```

---

## Contribute, report bugs, and open PRs

Contributions of all sizes are welcome. Whether you found a bug, want a cleaner workflow, or have a great idea to share:

- **Report a bug or request a feature:** [Open an issue](https://github.com/mohameodo/vouy/issues/new)
- **Browse open issues:** [github.com/mohameodo/vouy/issues](https://github.com/mohameodo/vouy/issues)
- **Review or open a pull request:** [github.com/mohameodo/vouy/pulls](https://github.com/mohameodo/vouy/pulls)
- **Contribution guide:** [CONTRIBUTING.md](CONTRIBUTING.md)

---

## Docs & Licensing

- [Complete Guide](VOUY_GUIDE.md)
- [Architecture](docs/architecture.md)
- [Remote Engine](docs/remote-engine.md)
- [Desktop Notes](app/README.md)
- [JavaScript SDK](sdk/README.md)
- [Changelog](CHANGELOG.md)

See [LICENSE](LICENSE), [LICENSES](LICENSES), and [app/assets/licenses](app/assets/licenses) for license details.

[Terms](https://vo.uy/terms) · [Privacy](https://vo.uy/privacy) · [Licenses](https://vo.uy/licenses)
