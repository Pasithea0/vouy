# AGENTS.md

Instructions for AI coding agents and automated contributors working in this repository.

## Project Overview

Vouy is a cross-platform AI coding agent with two main halves:

- **Core engine (`src/`, Zig 0.17.1+)**: agent runtime, orchestrator, tools, subagents, skills, provider clients, and ACP server.
- **Desktop app (`app/src/`, Rust + GPUI)**: native UI for macOS, Windows, and Linux, talking to the engine over ACP.
- **JavaScript SDK (`sdk/`)**: TypeScript/JavaScript client libraries.
- **Scripts & docs (`scripts/`, `docs/`)**: build, boundary verification, release packaging, and architecture docs.

Read `docs/architecture.md` and `CONTRIBUTING.md` before making structural changes.

## Build and Test Commands

```sh
# Build the desktop app (also compiles the Zig engine via app/build.rs)
cd app && cargo build --release --locked

# Run Rust desktop unit tests
cd app && cargo test --locked

# Build or test the Zig engine directly (from repo root)
zig build
zig build test

# Verify release packaging rules
node scripts/check-release.mjs
```

- Use **Bun** for JavaScript/TypeScript tooling. Do not use `npm`, `yarn`, or `pnpm` in this repository.
- Run the relevant boundary check scripts in `scripts/check-*-boundary.sh` when modifying engine modules.

## Architecture Rules

1. **Strict engine/app separation**: The desktop app (`app/src/`) communicates with the Zig engine (`src/`) through ACP only. Do not bypass ACP or couple UI code to engine internals.
2. **Respect module boundaries**: Keep engine subsystems isolated according to `scripts/check_boundaries.py` and `scripts/check-*-boundary.sh`.
3. **Where to put changes**:
   - New ACP update kind: `app/src/session.rs`, then `app/src/view_chat.rs`
   - New setting: `app/src/config.rs`, then `app/src/view_settings.rs`
   - New shortcut: `app/src/main.rs`, then `app/src/view_settings.rs`
   - New app slash command: `APP_COMMANDS` and `run_command` in `app/src/view_chat.rs`
   - New tool or skill behavior: `src/tools/` or `src/core/skills/`

## Code Style

- **No comments in source files.** Write clear, self-explanatory names and small functions instead of comments.
- Keep diffs minimal and focused on a single task. Do not refactor unrelated code.
- Never ship mock, placeholder, or fake data in production paths.
- Never commit local credentials, `.env` files, build caches (`app/target`, `app/dist`, `.zig-cache`), or private/local test directories.

## UI and Copy Guidelines

- **Color**: Primarily black and white. Use color only when it carries meaning (errors, diffs, status).
- **Layout**: No heavy borders, no drop shadows, and no unnecessary card boxes. Use spacing and subtle surface contrast to group elements.
- **Motion**: Keep animations fast (under 300 ms) and lightweight. Avoid per-character text reshaping or heavy per-frame allocations.
- **Assets**: Use the Geist fonts and Hugeicons already in `app/assets/`. Any new third-party asset must include its license in `app/assets/licenses/`.
- **Copy**: Short, plain sentences. No em dashes, no filler words, and no marketing hype.

## Privacy and Security

- Zero telemetry and zero analytics.
- API keys, OAuth tokens, and user credentials stay on the local device and must never be logged or sent to external services.
- Treat permission prompts, sandboxing, path traversal checks, and auto-update SHA-256 verification as security-critical.

## Workflow for Agents

1. Inspect the relevant files before editing; do not guess APIs, struct fields, or protocol payloads.
2. Make focused edits and verify them with the appropriate build and test commands (`cargo test --locked`, `zig build`, etc.).
3. If you change UI code, verify it renders cleanly at both normal window sizes and the minimum window size (`820x540`).
4. Before committing or opening a PR, review `git status` and `git diff` to ensure no unintended files are included.
5. Write short, plain commit messages describing the change. Do not add automated co-author trailers or promotional footers.
