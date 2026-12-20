# Copilot Instructions for Vouy

Follow [AGENTS.md](../AGENTS.md) and [CONTRIBUTING.md](../CONTRIBUTING.md) for all changes in this repository.

Key rules:
- Core engine is in `src/` (Zig 0.17.1+); desktop app is in `app/src/` (Rust + GPUI). They communicate only through ACP.
- No comments in source files; prefer clear naming.
- Use Bun for JS/TS tooling (never npm, yarn, or pnpm).
- Keep UI black and white with semantic color only, no heavy borders or shadows, motion under 300 ms, and plain copy without em dashes.
- No telemetry, no analytics, and never log API keys or credentials.
- Verify changes with `cd app && cargo test --locked` and/or `zig build test` before finishing.
