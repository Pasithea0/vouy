# Contributing

Thanks for helping with Vouy. This page covers setup and the rules the code follows.

## Setup

You need Zig 0.17.1 or newer and stable Rust.

```sh
cd app
cargo build --release
```

The Rust build compiles the engine for you through `app/build.rs`. For the engine alone, run `zig build` in the repo root. Bundle the app with `app/bundle.sh`.

The repo has two parts. Engine code is in `src/` (Zig). App code is in `app/src/` (Rust). Read [docs/architecture.md](docs/architecture.md) first.

## Before you send a change

- Build the app in release mode and open it.
- If you touched the UI, check it in a real window at a normal size and at the minimum size (820 by 540).
- If you touched the engine, run the Zig tests for the area you changed.
- Keep a change small and about one thing.

## Rules

Code:

- No comments in source files. Name things so they read clearly.
- Bun only for any JavaScript tooling. Never npm, yarn or pnpm.
- Keep the engine and app in separate halves. The app talks to the engine only through ACP.

Copy (button labels, messages, docs):

- Short, plain sentences.
- No em dashes.
- No filler words and no marketing language.

UI (all of it is in [docs/ui-style.md](docs/ui-style.md); the main chat is the reference):

- Black and white. Color only where it means something, such as an error.
- No borders and no card boxes. Separate things with spacing and small differences in brightness.
- Motion stays under 300 ms. No long fades or bounces.
- Use the Geist fonts and Hugeicons already in `app/assets`. If you add an asset, add its license to `app/assets/licenses`.
- Keep one control for one job. Do not stack several filter controls.

Privacy:

- No analytics and no telemetry.
- Keys stay on the device. Do not log them.

## Where to put things

| Change | Place |
| --- | --- |
| New ACP update kind | `app/src/session.rs`, then `view_chat.rs` |
| New setting | `app/src/config.rs`, then `view_settings.rs` |
| New shortcut | `app/src/main.rs`, then the list in `view_settings.rs` |
| New slash command in the app | `APP_COMMANDS` and `run_command` in `view_chat.rs` |
| New tool or skill behavior | `src/tools` or `src/core/skills` |

## Reporting problems

Open an issue with your OS, what you did, what you expected and what happened. Say which provider you used. Do not paste API keys.

## License

The license is to be decided. Until then, send changes only if you are fine with that being settled later.

## Before pushing

Review the staged diff and run `node scripts/check-release.mjs`. Check the destination with `git remote -v` and preview the push with `git push --dry-run <remote> HEAD`. Keep local credentials and generated fixtures out of commits.

Run `node scripts/check-release.mjs <staging-directory>` on the unpacked release. Standalone test folders stay in development checkouts. Review the license history in [LICENSE](LICENSE) before publishing.
