<div align="center">

<a href="https://vo.uy">
  <img src="site/og.png" alt="Vouy — One AI agent for everything you design, build, and ship" width="100%" />
</a>

<br /><br />

[English](README.md) · [Español](docs/readme/README.es.md) · [Français](docs/readme/README.fr.md) · [Deutsch](docs/readme/README.de.md) · [日本語](docs/readme/README.ja.md) · [中文](docs/readme/README.zh.md) · [العربية](docs/readme/README.ar.md) · [Português](docs/readme/README.pt.md) · [한국어](docs/readme/README.ko.md)

<br />

[![Release](https://img.shields.io/github/v/release/mohameodo/vouy?style=flat-square&label=release&color=111111)](https://github.com/mohameodo/vouy/releases)
[![Open Issues](https://img.shields.io/github/issues/mohameodo/vouy?style=flat-square&label=issues&color=111111)](https://github.com/mohameodo/vouy/issues)
[![Open PRs](https://img.shields.io/github/issues-pr/mohameodo/vouy?style=flat-square&label=pull%20requests&color=111111)](https://github.com/mohameodo/vouy/pulls)
[![Stars](https://img.shields.io/github/stars/mohameodo/vouy?style=flat-square&label=stars&color=111111)](https://github.com/mohameodo/vouy/stargazers)
[![License](https://img.shields.io/github/license/mohameodo/vouy?style=flat-square&label=license&color=111111)](LICENSE)

[Website](https://vo.uy) · [Download](https://github.com/mohameodo/vouy/releases/latest) · [Issues](https://github.com/mohameodo/vouy/issues) · [Pull Requests](https://github.com/mohameodo/vouy/pulls) · [Guide](VOUY_GUIDE.md) · [Changelog](CHANGELOG.md) · [Sponsors](https://vo.uy/sponsors)

</div>

---

## Meet Vouy

**One calm AI desktop agent for everything you design, build, and ship.**

Most AI tools trap you in a slow browser tab and still make you juggle your editor, terminal, preview window, notes, spreadsheets, and background scripts.

Vouy brings all of it into one fast desktop workspace on **macOS, Windows, and Linux**. Open a folder, describe what you want, and watch Vouy design, build, preview, test, and refine real work right beside you — with your files, history, and keys staying private on your computer.

---

## What you can do with Vouy

- **Go from idea to finished product in one window.** Build websites, apps, scripts, and documents without bouncing between five tools. Preview live pages in the built-in browser, click any element to inspect or tweak it, and review every file change cleanly before you commit.
- **Work with real files, not just chat bubbles.** Open spreadsheets (`.xlsx`), Word docs (`.docx`), slide decks (`.pptx`), PDFs, images, and code right beside your conversation, and export polished Folios when you are ready to share.
- **Bring any AI model you love.** Connect 40+ cloud providers (Anthropic, OpenAI, Gemini, DeepSeek, OpenRouter, xAI, Qwen, Mistral, Groq, Copilot, and more) or run completely offline with Ollama, LM Studio, and on-device Apple Intelligence.
- **Run a whole team in parallel.** Split big jobs across **Crew** sub-agents (each with the best model for its job), follow every sub-task in nested sidebar threads, and let **Tides** handle recurring background work on a schedule even while the app is closed.
- **Stay organized in My Attention.** Keep tasks, Markdown notes, tables, and Kanban boards in the same workspace as your projects — plus pin important threads and save per-project rules in `VOUY.md` or `vouy.toon`.
- **Use it hands-free or from your phone.** Talk naturally with **Glide** voice dictation, let Vouy interact with desktop windows or the iOS Simulator, or message your workspace from anywhere via **Remote Server**, Telegram, iMessage, or Email.
- **Built-in design craft.** Every agent ships with curated typography, motion, and anti-clutter visual QA so websites and interfaces look genuinely designed instead of generic.

---

## Download & Install

**Desktop app:** Grab the latest macOS, Windows, or Linux installer from [vo.uy/download](https://vo.uy/download) or [GitHub Releases](https://github.com/mohameodo/vouy/releases/latest).

**Standalone CLI (no desktop app):**

macOS & Linux:
```bash
curl -fsSL https://vo.uy/install | sh
```
*(Pass `-s -- --app` to also install the desktop app.)*

Windows (PowerShell):
```powershell
irm https://vo.uy/install.ps1 | iex
```

---

## Quick terminal commands

Vouy also works straight from your terminal whenever you want it:

```bash
# Start an interactive session
vouy

# Ask Vouy to finish a focused task
vouy ask --effort high "Polish the checkout flow and verify mobile layout"

# Check your setup, scheduled Tides, and Crew
vouy doctor --all
vouy tides list
vouy crew list
vouy pr --create
```

---

## Sponsors

<a href="https://memorabl.es" rel="sponsored noopener"><strong>Memorables</strong></a>: a hand-picked library of web, interface, motion, 3D and branding work, with every piece credited to the person who made it.

Want to sponsor Vouy? [Open an issue](https://github.com/mohameodo/vouy/issues/new?title=Sponsor%20Vouy) and tell us who you are. Issues are public, so leave out private details.

---

## Contribute, report bugs, and open PRs

Ideas, bug reports, and pull requests of every size are welcome:

- **Report a bug or suggest a feature:** [Choose an issue template](https://github.com/mohameodo/vouy/issues/new/choose)
- **Browse open issues:** [github.com/mohameodo/vouy/issues](https://github.com/mohameodo/vouy/issues)
- **Review or open a pull request:** [github.com/mohameodo/vouy/pulls](https://github.com/mohameodo/vouy/pulls)
- **Contribution guide:** [CONTRIBUTING.md](CONTRIBUTING.md)

<details>
<summary><strong>For developers: build from source &amp; architecture</strong></summary>

Requirements: Zig 0.17.1, stable Rust, and Bun.

| Platform | Command | Output |
| --- | --- | --- |
| macOS | `bun run build:mac` | `app/dist/Vouy.app` and `.dmg` |
| Windows | `bun run build:windows` | `app/dist/Vouy.exe` and `VouySetup.exe` |
| Linux | `bun run build:linux` | `app/dist/Vouy-<arch>.AppImage` |

```bash
# Local macOS bundle
./app/bundle.sh

# Tests
zig build test-vouy
cargo test --manifest-path app/Cargo.toml
```

Deep dives: [Architecture](docs/architecture.md) · [Complete Guide](VOUY_GUIDE.md) · [Remote Engine](docs/remote-engine.md) · [Desktop Notes](app/README.md)

</details>

---

<div align="center">

[Terms](https://vo.uy/terms) · [Privacy](https://vo.uy/privacy) · [Licenses](https://vo.uy/licenses)

</div>
