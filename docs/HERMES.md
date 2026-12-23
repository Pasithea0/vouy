# Running Vouy on Hermes

Vouy's own engine is gone from this fork's path. What the window talks to now is `vouy-hermes`, a
backend that owns no agent logic: it connects to a Hermes Agent you already run and drives it over
Hermes's own gateway.

That means the things you already have are the things you get — your agents are Hermes profiles,
your chats are Hermes sessions, what they remember is Hermes's memory, and Telegram (or WhatsApp, or
Matrix) is configured on Hermes, so Hermes answers your phone with Vouy closed.

```
Vouy.app ──stdio ACP──▶ vouy-hermes acp ──HTTP + WebSocket──▶ your Hermes gateway
```

## Point Vouy at it

Build the backend once:

```bash
cd hermes
bun build src/main.ts --compile --outfile bin/vouy-hermes     # one self-contained binary
```

Put it beside the app (the GUI looks for `vouy-hermes` in its own folder, then in `hermes/bin`), or
be explicit:

```bash
VOUY_BIN=/path/to/vouy-hermes ./Vouy.app
```

No Hermes is bundled, pinned or downloaded: this fork has nothing to keep up to date. Connecting to
a newer Hermes is the whole upgrade path.

## Connecting

Run `vouy-hermes connect` once — from a terminal, or with the settings page (`vouy-hermes settings`,
a page on 127.0.0.1). Three ways in, all chosen from what the gateway reports about itself:

| Where Hermes runs | What to give it |
| --- | --- |
| This same machine | nothing. `hermes` on `PATH` lets the backend mint a ticket for its own gateway. |
| Another machine, dashboard gated | the address plus a session token (`--token`), or a username and password where the dashboard offers password sign-in (`--user`/`--password`). |
| Another machine, SSO-only dashboard | not supported yet; the CLI says so instead of guessing. |

The address and credential are the only things this fork stores, in `~/.vouy/hermes.json` (mode 0600).
Everything else — agents, chats, memory, platform credentials — stays in Hermes, where you already
manage it.

## What works today

| | Where it comes from | State |
| --- | --- | --- |
| Agents (roster, model, linked chat) | gateway socket, `profiles.list` | works |
| Chats (list, open, transcript) | socket, `session.list` / `session.history` | works |
| Turns, streaming text and thinking | socket, `prompt.submit` + events | works |
| Tool calls, diffs, plans in the transcript | socket tool events → ACP updates | works |
| Approvals ("run this command?") | socket approvals → ACP permission cards | works |
| Model and mode chips | `model.options` + profile config | works (132 models on the machine this was built against) |
| Stop a turn (`Cmd/Ctrl .`) | `session.interrupt` | works |
| Memory (read, edit, forget) | dashboard REST, profile-scoped | works when the dashboard accepts a REST credential; on a gated dashboard that only offers SSO it reports why it cannot |
| Messaging (platforms, pairing, allow-list, restart) | dashboard REST | same condition as memory |

The socket and the REST API are authorised separately. A local ticket opens the socket only, so on a
dashboard that gates REST behind a cookie sign-in, agents and chats work while memory and messaging
say what they need. That is a limitation of this build, not of the design: point it at a token- or
password-authenticated dashboard and both work.

## Health check

```bash
node hermes/scripts/live-check.ts        # a real turn against a real Hermes, end to end
```

It prints the agent's answer and the event kinds it received, and exits non-zero with the reason when
anything in the chain is broken.

## Not done yet

- Deleting the Zig engine from the tree. The agent path no longer goes through it — the window spawns
  `vouy-hermes` — but the same static library also backs the tray status item, the pet windows, the
  macOS preview view and some config helpers (`tray.rs`, `pet_window.rs`, `preview.rs`,
  `config.rs`, `engine_ffi.rs`). Removing it means porting those to Rust or Swift, which is a piece
  of work on its own, not a deletion. Until then the fork keeps building the engine and simply never
  asks it for an agent turn. If no backend is found the GUI falls back to the built-in engine, so put
  `vouy-hermes` beside the app (or set `VOUY_BIN`) to be sure which one is answering.
- SSO sign-in (Umbrel's own login, OIDC). Everything above it is already mode-agnostic.
- A Hermes page inside the app's own settings. The backend's settings page covers it today.
