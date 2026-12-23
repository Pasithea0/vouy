<div align="center">

<a href="https://vo.uy">
  <img src="site/og.png" alt="Vouy, an AI desktop agent for building apps, launching sites and getting everyday work done" width="100%" />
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

> **This fork runs on Hermes.** Its engine is replaced by a backend that drives a Hermes Agent you
> already run: your agents, chats, memory and messaging stay in Hermes. See
> [docs/HERMES.md](docs/HERMES.md) and [`hermes/`](hermes/).

</div>

---

## Meet Vouy

**One desktop app where AI does the work with you: code, websites, documents, data and design.**

Open a folder, say what you want, and watch Vouy do it. It reads your project, makes the change, runs the check and shows you what it did. You can undo any turn. It runs on **macOS, Windows and Linux**, and your files, history and keys stay on your computer. Only what a model needs goes to the provider you pick, or to nobody when you use a local model.

<img src="docs/images/readme-home.webp" alt="The Vouy home screen with a message box, a project picker and ideas to start from" width="100%" />

**Jump to:** [Chat](#work-in-a-chat) · [Undo](#change-your-mind-safely) · [Side panel](#open-everything-beside-the-chat) · [Crew](#meet-the-crew) · [Pets](#keep-a-pet-on-your-desktop) · [Models](#use-the-model-you-like) · [Schedules](#let-work-run-on-its-own) · [Phone](#reach-it-from-anywhere) · [Install](#download-and-install) · [Terminal](#use-it-from-the-terminal)

---

## Work in a chat

<img src="docs/images/readme-chat.webp" alt="A Vouy chat showing a finished change, a code block and a command that is running" width="100%" />

- **See each step.** Vouy tells you what it reads, edits and runs while it works. The plan sits above the message box.
- **Add anything.** Drop in photos, videos, PDFs, documents and code. Click a photo or video to open it full size, and play videos without leaving the app.
- **Find it again.** Every chat gets a short name from what you asked for. Pin the ones you need, search them all, or look for a word inside one.
- **Try another model.** Run the last message again with a different model.
- **Save your best prompts** and use them in any chat.
- **Export a chat** as a Markdown file to share or keep.
- **Talk instead of typing** with Glide voice dictation.

## Change your mind safely

- **Undo any turn.** One click puts your files back the way they were before it. This works in folders without Git too.
- **Try it on the side.** Start a task in its own copy of the project, on its own branch. Merge it when you like it, or remove it when you don't.
- **Review every change.** See each edited file line by line, then commit from the same panel.
- **Stay in charge.** You choose what Vouy may do without asking.

Undo covers files in your project. It leaves out ignored files such as `.env`, very large files and Git commits.

## Open everything beside the chat

The side panel opens real files from your project. Vouy edits the same files, and the page updates as it works.

| Open | What you can do |
| --- | --- |
| **Sheets** | Edit CSV files, use formulas and draw charts |
| **Data** | Browse Excel workbooks, SQLite databases and JSON lines |
| **Whiteboard** | Sketch ideas, connect them and let Vouy add to the board |
| **Documents** | Write in Markdown with a clean page view |
| **Design** | Edit SVG designs and see them as you change them |
| **3D models** | Turn, zoom and inspect OBJ, STL, GLB and GLTF files |
| **Browser** | Preview your site, click a part of the page and ask for a change |
| **iOS Simulator** | See and test your iPhone app, on a Mac with Xcode |
| **Folios** | Reports, slides and small apps Vouy makes for you |
| **Memory** | Read and edit what Vouy has learned about a project |

## Meet the Crew

<img src="docs/images/readme-crew.webp" alt="The Vouy Crew: six furry 3D characters in a line, each with its own job" width="100%" />

Hand a bigger goal to a team. Each teammate does one job and passes the work on.

| Teammate | Job |
| --- | --- |
| **Scout** | Finds the code and facts |
| **Maker** | Makes the change |
| **Critic** | Reviews the change |
| **Tester** | Runs the check, and sends the work back if it fails |
| **Writer** | Updates docs and copy |
| **Keeper** | Watches for scope and risks |

- **Chat with them.** They type, reply, react to messages and sometimes write to you first about work that really happened.
- **Dress them up.** Pick from 12 fur colors and 21 hats, glasses, scarves, capes and shoes.
- **Add your own teammates** with their own name, role, instructions and model.
- **Safe by design.** Scout, Critic and Keeper can only read. They can't edit files or run commands.

## Keep a pet on your desktop

A small friend that lives on your screen. It shows when Vouy is working and what it is doing. Click it to ask for something without opening the app.

<img src="docs/images/readme-pet.webp" alt="Six new characters in hats, scarves, capes and glasses" width="100%" />

- **Pick anyone.** Vouy, every Crew member, or a new character you put together.
- **Make it yours.** Choose the fur, clothes, name, size and mood.
- **Keep more than one** and drag each to where you want it.

## Use the model you like

Connect any of **60 model providers**, sign in with an account you already have, or run a model on your own computer.

- **Cloud:** Anthropic, OpenAI, Google Gemini, xAI, DeepSeek, Mistral, Groq, OpenRouter, Qwen, Kimi, GitHub Copilot and many more.
- **On your computer:** Ollama, LM Studio, llama.cpp, vLLM, Jan and Apple Intelligence.
- **Already use Claude Code or Antigravity?** Vouy can work through the one you have installed.

Moving over is quick. Vouy can bring in your setup from Claude Code, Codex CLI, OpenCode, Antigravity, Gemini CLI, Cursor, Aider and Continue.

## Let work run on its own

- **Tides** run a task on a schedule, even while the app is closed.
- **My Attention** keeps tasks, notes, tables and boards next to your projects.
- **Memory** keeps useful facts about you and each project, so you don't repeat yourself. You can edit it or turn it off.
- **Project rules** go in a `VOUY.md` file, and Vouy follows them every time.

## Reach it from anywhere

Message your workspace from your phone's browser with **Remote Server**, or through Telegram, iMessage or email. Vouy can also use other apps on your desktop when you ask it to.

Need more? Add **connectors**, **MCP servers**, **skills** and **plugins** from the Extensions page.

## Make it look like yours

Eleven themes, light and dark, with a living letter sky behind the home screen. The app speaks 22 languages, including Arabic and Persian.

| Shortcut | What it does |
| --- | --- |
| `Cmd` `Shift` `P` | Open the command list |
| `Cmd` `N` | Start a new task |
| `Cmd` `K` | Search your tasks |
| `Cmd` `F` | Find in this task |
| `Cmd` `Shift` `S` | Use a saved prompt |
| `Cmd` `J` | Show or hide the side panel |
| `Cmd` `.` | Stop the task |
| `Cmd` `/` | See every shortcut |

On Windows and Linux, use `Ctrl` in place of `Cmd`.

---

## Download and install

**Desktop app:** get the macOS, Windows or Linux installer from [vo.uy/download](https://vo.uy/download) or [GitHub Releases](https://github.com/mohameodo/vouy/releases/latest).

**Your first five minutes:**

1. Open Vouy and pick a model. Sign in, paste a key, or choose one that runs on your computer.
2. Open a folder. An empty one is fine.
3. Ask for something small, such as "Explain this project" or "Make a landing page for my bakery".
4. Look at the result in the side panel. Undo it if it isn't what you wanted.

**Terminal only, without the desktop app:**

macOS and Linux:
```bash
curl -fsSL https://vo.uy/install | sh
```
Add `-s -- --app` after `sh` to install the desktop app too.

Windows (PowerShell):
```powershell
irm https://vo.uy/install.ps1 | iex
```

## Use it from the terminal

```bash
# Start a session
vouy

# Ask for one thing
vouy ask --effort high "Polish the checkout flow and check the mobile layout"

# Check your setup, schedules and Crew
vouy doctor --all
vouy tides list
vouy crew list

# Open a pull request
vouy pr --create
```

The [complete guide](VOUY_GUIDE.md) covers every feature, tool and command.

---

## About

Vouy is an AI desktop agent for building apps, launching sites and getting everyday work done. It runs on macOS, Windows and Linux.

Woozlit makes and owns Vouy. Read more on the [about page](https://vo.uy/about), or email [contact@vo.uy](mailto:contact@vo.uy). For help with the app, email [support@vo.uy](mailto:support@vo.uy).

---

## Sponsors

Vouy is looking for its first sponsor. Want your name here? [Send us a message](https://vo.uy/sponsors#ask).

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
