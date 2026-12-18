# Vouy: AI coding agent for your desktop

Vouy is an AI coding agent for macOS, Windows, and Linux. Ask it to fix a bug, write tests, or refactor code in your project. See what changed before you commit, and choose whether to use a local model or a hosted provider.

## Get started

1. Open Vouy and choose a model in **Settings → Providers**.
2. Open your project and ask for a change. Try “Add a test for empty input.”
3. Review the diff and run your tests before you commit.

Use **Crew** to work with several agents in one conversation. You can also queue another request while Vouy works.

## Build from source

Install Zig 0.17.1, stable Rust, and Bun. From the repository root, run the command for your platform:

| Platform | Command |
| --- | --- |
| macOS | `bun run build:mac` |
| Windows | `bun run build:windows` |
| Linux | `bun run build:linux` |

[Website](https://vo.uy) · [Desktop setup](app/README.md) · [JavaScript SDK](sdk/README.md) · [License](LICENSE)

## Terms and licensing

Read the [license notice](LICENSE) for the desktop app, CLI, engine and JavaScript SDK. The [license directory](LICENSES) contains the full texts. [Asset notices](app/assets/licenses) cover bundled fonts and icons.

[Terms of service](https://vo.uy/terms) · [Privacy](https://vo.uy/privacy) · [Licenses](https://vo.uy/licenses)
