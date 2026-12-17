# Vouy

A lightweight desktop coding agent for macOS, Windows, and Linux. Vouy combines a native interface and a built-in coding engine in one small app. Bring a local model or connect a hosted provider.

## Get started

1. Open **Settings → Providers** and choose a model.
2. Open a project and describe a change.
3. Review the diff and run the checks before you commit.

Send another request while Vouy works to queue it. Use **Crew** for a shared conversation with multiple agents. Set a run budget in **Settings → Agent & Runtime** to limit how much work a turn can do.

On macOS, click the microphone beside Send to dictate a draft. Press Enter or click the arrow to review the transcript. Press Escape or click × to cancel. Speech recognition stays on your Mac. Sending a message shares its text with your selected model.

## Build

Install Zig 0.17.1, stable Rust, and Bun. Run the command for your platform from the repository root.

| Platform | Command |
| --- | --- |
| macOS | `bun run build:mac` |
| Windows | `bun run build:windows` |
| Linux | `bun run build:linux` |

[Desktop setup](app/README.md) · [Run limits](docs/run-limits.md) · [SDK](sdk/README.md) · [License](LICENSE)
