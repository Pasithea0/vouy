# Vouy desktop app

The desktop client is Rust + GPUI, with the Zig core engine linked into the app binary. The window is native and does not use a web view for its interface.

## Build commands

Run these from `app/` with Bun installed:

| Command | Result |
| --- | --- |
| `bun run build:linux` | Builds the native Linux app and `dist/Vouy-x86_64.AppImage` on Linux |
| `bun run build:windows` | Manually starts the Windows GitHub Actions build, waits for it, then downloads its artifacts to `dist/windows/` |
| `bun run build:mac` | Builds `dist/Vouy.app` on macOS |
| `bun run install:linux` | Installs the previously built AppImage under `~/.local/bin` and adds a desktop entry |
| `bun run install:windows` | Launches `dist/windows/VouySetup.exe` on Windows |
| `bun run install:mac` | Copies the previously built app to `/Applications/Vouy.app` |

Build commands print the artifact location. Install commands are separate and only run when explicitly requested. `build:windows` starts a GitHub Actions run only when that command is invoked; the workflow itself remains manual-only. It requires `gh auth login` access to this repository. The installer is `dist/windows/VouySetup.exe`.

The setup script detects Debian/Ubuntu, Fedora/RHEL, Arch/Manjaro, and openSUSE. It checks for `pkg-config`, CMake, Clang, and the xkbcommon/xkbcommon-x11, Wayland, Vulkan, X11/XCB, fontconfig/freetype, OpenSSL, and ALSA development packages before requesting administrator approval to install missing packages. AppImage packaging also needs FUSE2, tar, and xz. On unsupported distributions, install those equivalents manually. If needed, it installs stable Rust through rustup and downloads Zig 0.17.1 from ziglang.org, verifies its SHA-256, then installs it under `~/.local/opt` and `~/.local/bin`. No system toolchain is overwritten. On macOS, install Xcode Command Line Tools first; the script installs Rust and Zig if missing.

Linux outputs are native to the machine doing the build. Windows builds use GitHub's Windows runner rather than unreliable cross-compilation of GPUI. The CI workflow builds Linux and Windows in parallel and only starts from the GitHub Actions page or the explicit Bun command above.

## Manual build

```sh
cargo build --release
```

Needs stable Rust and Zig 0.17.1 or newer. `build.rs` runs `zig build app-lib` in the repo root and links `libvouy_app` into the Rust binary. Set `VOUY_ZIG_TARGET` to pass a `-Dtarget` to Zig when cross compiling.

`./bundle.sh` creates a macOS app bundle on macOS and a binary folder on Linux or Windows. The Bun commands above are preferred because they also prepare dependencies and package platform outputs.

## Media in AI replies

Markdown images and standalone links to image or video files can appear as previews in chat. Local image files render immediately; remote images and videos load only after a click. Local links can also use paths relative to the current project.

Inline video playback on Linux uses Python with `PySide6.QtWebEngineWidgets` and the codecs available in that build. Use **Open externally** for unsupported codecs or platforms.

## Native window controls

Linux uses server-side window decorations, leaving the close, minimize, and maximize controls to the desktop environment/window manager. Windows uses the native system title bar and its standard right-side controls. macOS keeps native traffic-light controls. Vouy does not draw fake window buttons.

## One executable

The engine is linked into the app. `main` calls `core_engine::run_if_requested()` first. If the first argument is `acp`, `login`, `logout` or `--version`, it hands the arguments to the engine entry point (`vouy_entry`, from `src/app_entry.zig`) and exits with its code. Otherwise it starts the window.

To run a task, the app starts its own binary again with `acp` and talks to that child process over stdin and stdout. Set `VOUY_BIN` to point the app at a different engine binary for testing.

## Source map

| File | Job |
| --- | --- |
| `src/main.rs` | Entry, window, actions, key bindings |
| `src/core_engine.rs` | Runs the engine in engine mode |
| `src/engine.rs` | Child process, JSON-RPC reader and writer |
| `src/app.rs` | App state, sessions, sending prompts, permissions |
| `src/session.rs` | Applies `session/update` to a transcript |
| `src/threads.rs` | Reads the thread list from `~/.vouy/sessions` |
| `src/markdown.rs` | Markdown rendering |
| `src/chat_media.rs` | Image and video previews in AI replies |
| `src/view_chat.rs` | Transcript, composer, slash menu, model menu |
| `src/view_sidebar.rs` | Projects and threads |
| `src/view_settings.rs` | General, Providers, Skills, Shortcuts, About |
| `src/config.rs` | Reads and writes `~/.vouy` files |

Assets: Geist fonts (OFL) and Hugeicons (MIT) in `assets/`, with license texts in `assets/licenses`.

## Where state lives

- Threads and messages: `~/.vouy/sessions`
- Provider choice and models: `~/.vouy/settings.json`
- API keys: `~/.vouy/keys.json`, mode 0600
- App settings: `~/.vouy/app.json`
- Proxy: `~/.vouy/desktop.json`
- Skills: `~/.vouy/skills`
