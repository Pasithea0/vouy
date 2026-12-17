# Vouy desktop

Rust and GPUI draw the interface. Cargo builds and links the Zig engine automatically.

Install stable Rust and Zig 0.17.1. On macOS, use Xcode with the macOS 26 SDK or later for Glide. Windows builds need the Visual Studio C++ tools and Inno Setup 6. On Linux, see the system packages in the [build workflow](../.github/workflows/build.yml).

From this directory, run `cargo build --release --locked`. The executable is in `target/release`. Pass `--gui` to launch the desktop interface.

## Packages

Run **Actions → build → Run workflow** on GitHub. Each platform uploads its own artifact.

| Platform | Package |
| --- | --- |
| Windows x64 | VouySetup.exe and the standalone executable |
| macOS Apple silicon | Vouy-macos-arm64.dmg |
| Linux x64 | Vouy-x86_64.AppImage |

The macOS build is ad hoc signed. It is not notarized.
