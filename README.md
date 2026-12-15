# Vouy

A fast, native AI coding and task workspace by Woozlit. Built with Rust (GPUI) and an embedded Zig engine in one single binary. No Electron, no web wrapper.

## What it does

- **One native app and engine:** Runs on Metal/Vulkan/DirectX with low memory use and the Zig core compiled straight into the executable.
- **Any model, any provider:** Switch models and reasoning effort across OpenAI, Anthropic, Gemini, Grok, OpenRouter, Ollama, LM Studio, Apple Intelligence on-device, and custom endpoints from one picker.
- **Built for real work:** Embedded live Browser preview, macOS iOS Simulator preview, Folios, Tides (scheduled tasks), background tasks, Currents (multi-model teams), persistent autonomous mode, and 24/7 macOS iMessage and email updates.
- **Self-hosted anywhere:** Run `vouy-app remote-serve` on your home server or VPS with salted password auth, 256-bit passkey pairing, AES-256-GCM encryption, and Cloudflare/Tailscale/ngrok tunnel support.

## Building

Requires **Zig 0.17.1**, **Rust**, and **Bun**.

```bash
# macOS (.app and .dmg)
bun run build:mac

# Linux (AppImage)
bun run build:linux

# Windows (.exe and installer)
bun run build:windows
```

## Self-hosting

See [SERVER.md](SERVER.md) for running your own encrypted Vouy instance on a home server or cloud machine.

## License

Strong copyleft under the **GNU Affero General Public License v3.0 (AGPL-3.0)**. Copyright (C) 2026 Woozlit (Vouy). See [LICENSE](LICENSE).
