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

## Run it, every day

Requirements: **node 22.18 or newer** (`node -v`). That is all the backend needs — it is TypeScript
that node runs as it is, so while you work there is nothing to build.

```bash
cd hermes

node src/main.ts status            # what Vouy is pointed at, and whether it answers
node src/main.ts discover          # who answers on this machine and its network
node src/main.ts agents            # the first page, as text
node src/main.ts --help            # every command, with its options

node --test                        # the backend suite (376 tests, ~10 s)
node --test test/servers.test.ts   # one file, while you work on it
```

`hermes/bin/vouy-hermes status` is the same thing with two words fewer: it finds `node`, says so
plainly if that node is older than 22.18, and runs `src/main.ts`. With no command it prints the usage.
`vouy-hermes acp` is the one the window runs — it waits on stdin, so on a terminal it looks silent.

To run the window against the checkout instead of a built binary:

```bash
cd app && cargo run
# or, from anywhere:
VOUY_BIN=/path/to/checkout/hermes/bin/vouy-hermes /path/to/Vouy.app/Contents/MacOS/Vouy
```

The first screen is the server page: it asks `status`, then `discover`, and offers what answered.

## Building the backend into one file

Only when you ship it. **These are alternatives — pick one, do not run both.**

With bun (smaller, ~60 MB). This overwrites the launcher script, which is committed:

```bash
cd hermes
bun build src/main.ts --compile --outfile bin/vouy-hermes
git checkout bin/vouy-hermes      # put the launcher back afterwards
```

With node's single-executable support (bigger, ~150 MB, and the path where bun cannot run — it needs
SSE4.2). It needs two tools, and it names its output after the platform:

```bash
npm i -g esbuild postject
cd hermes
sh scripts/build-sea.sh           # → bin/vouy-hermes-<os>-<arch>
```

The window looks for a file named exactly `vouy-hermes`: rename that output, copy it beside the app, or
point at it with `VOUY_BIN` as above. Either way it looks beside the app, then in `hermes/bin`, then on
`PATH`. If it finds none, or the one it finds does not answer, it shows a page with Retry and Manage
servers — it does not quietly fall back to an engine.

No Hermes is bundled, pinned or downloaded: this fork has nothing to keep up to date. Connecting to
a newer Hermes is the whole upgrade path.

## Building the window

macOS needs three things, and the second is the one that catches people:

- stable **Rust** via `rustup`;
- **Xcode**, the whole app — not only the Command Line Tools. gpui compiles its Metal shaders with
  `xcrun metal`, which ships inside Xcode:

  ```bash
  sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
  sudo xcodebuild -license accept
  xcrun metal --version      # a version, not "unable to find utility"
  ```

- **Zig 0.17**: the embedded engine is Zig and the Rust build calls it. `bun run build:mac` downloads
  0.17.1 into `~/.local` when missing; `cargo run` uses that copy; `VOUY_ZIG=/path/to/zig` overrides.

```bash
bun run build:mac     # or build:windows / build:linux
cd app && cargo run   # day to day
```

From `app/target/debug` the app walks up the tree to `hermes/bin/vouy-hermes`, so `cargo run` in a
checkout needs no `VOUY_BIN`. If it finds nothing, or the backend it finds does not answer, it says so
on the server page instead of starting without one.

## Connecting

On the same machine as Hermes there is nothing to set up. Launch Vouy, or run `vouy-hermes connect`
with no arguments: it asks the gateway on this machine who it is, signs in with a ticket Hermes mints
for its own programs, and that is the whole setup.

| Where Hermes runs | What to give it |
| --- | --- |
| This same machine | nothing. `vouy-hermes connect`, or just open the app. |
| Another machine, dashboard gated | `vouy-hermes connect http://box.local:9120 --token <token>`, or `--user`/`--password` where the dashboard offers password sign-in. |
| Another machine, SSO-only dashboard | not supported yet; the CLI says so instead of guessing. |

Every call is authorised by its own single-use ticket: the socket gets one, each dashboard request
gets another. Nothing reusable is written to disk, and a ticket read off the machine is useless a
second later.

A remote address and credential are the only things this fork stores, in `~/.vouy/hermes.json` (mode
0600). A local connection stores nothing but the choice itself, since the gateway's port can move.
Everything else — agents, chats, memory, platform credentials — stays in Hermes, where you already
manage it.

### Finding one instead of typing an address

The first run does not ask for an address it could look up itself. It asks `status` once, then
`discover`: this machine's gateway, `127.0.0.1`, this machine's LAN address and `umbrel.local` on the
ports a Hermes dashboard uses, plus anything mDNS advertises when `avahi-browse` is installed. Each
address is fingerprinted through the unauthenticated probe, so the list shows what answered — `Hermes
1.0.8`, or `Murmur`, which answers as Hermes and needs its dashboard password. Nothing is guessed
and no credential is tried.

```bash
vouy-hermes discover --json      # {candidates:[{url,label,kind,version,auth,needs}]}
vouy-hermes probe http://box.local:9120 --json
vouy-hermes servers add --name box --url http://box.local:9120 --token … --verify
vouy-hermes servers use box     # writes it into hermes.json: nothing else left to do
vouy-hermes servers list --json # names, addresses and the way in; never the credential
```

A server that was saved and has stopped answering is a page with **Retry** and **Manage servers**,
not a quiet fall back to nothing. The same page is in **Settings → Hermes server**.

### If you have no Hermes yet

This fork does not install one, and it will not start one for you: it connects, and when there is
nothing to connect to it says so (`hermes was not found on PATH…`) rather than opening an empty
window. Two ways to get a backend:

- **The Hermes Agent app** (Umbrel) — install it, then `vouy-hermes connect`. Vouy finds the gateway
  it already runs and keeps your profiles, chats and models exactly where they are.
- **Any machine with Docker** — the [`docker-compose.yml`](../docker-compose.yml) in this repo is one
  optional service: the same Hermes image, no Umbrel assumptions. `cp .env.example .env`, set a
  password, `docker compose up -d`, then:

  ```bash
  vouy-hermes connect http://127.0.0.1:9119 --user vouy --password "$VOUY_HERMES_PASSWORD"
  ```

  It publishes Hermes on loopback only. Put it on another machine or behind TLS and give Vouy that
  address instead — the compose file's port line says how.

## What works today

| | Where it comes from | State |
| --- | --- | --- |
| Agents (roster, model, linked chat) | gateway socket, `profiles.list` | works |
| Chats (list, open, transcript) | socket, `session.list {scope:"stored"}` / `session.history` | works — every stored chat, not only the ones alive in the gateway process |
| Chat list in the window's sidebar | `session.list` mirrored into `~/.vouy/sessions/v2/index.jsonl` | works — see below |
| Turns, streaming text and thinking | socket, `prompt.submit` + events | works |
| Images, PDFs and files you paste or drop | `image.attach_bytes`, `pdf.attach`, `file.attach`, then the text turn | works |
| The agent's questions ("which colour?") | socket `clarify` → ACP permission card | works — the pick is sent back, not dropped |
| Slash commands (`/title`, `/new`, `/compact`…) | `commands.catalog` → palette, `command.dispatch` | works — 189 on the machine this was built against |
| Chat titles | `session.info` after a rename or a `/title` | works, and the sidebar follows |
| Tool calls, diffs, plans in the transcript | socket tool events → ACP updates | works |
| Approvals ("run this command?") | socket approvals → ACP permission cards | works |
| Model and mode chips | `model.options` + profile config | works (132 models on the machine this was built against) |
| Stop a turn (`Cmd/Ctrl .`) | `session.interrupt` | works |
| Memory (read, edit, forget) | dashboard REST, profile-scoped | works |
| Messaging (platforms, pairing, allow-list, restart) | dashboard REST | works |
| Search across chats | REST `/api/sessions/search` | `vouy-hermes search`, and the settings page |
| Rename, pin, archive, mark unread, delete | `session.mutate` | `vouy-hermes sessions …` |
| Usage, spend, context breakdown | `session.stats`, `session.context_breakdown`, `/api/analytics/usage` | `vouy-hermes usage`, settings page |
| Inbox (work done while the window was closed) | `inbox.list` | `status` count, settings page |

The socket and the REST API are authorised separately, and a connection needs both: a ticket minted
for the socket is refused by the dashboard. Locally both are minted by `hermes gateway tickets
--serve`; remotely a session token or a password covers both.

### Why the sidebar needs a mirror

The window's chat list, its search box and Settings → Usage never ask the backend for a list: they
read `~/.vouy/sessions/v2/index.jsonl`, a store the retired engine used to write. So the backend
writes it too — `vouy-hermes index` appends one line per chat that the window has not seen, or whose
title changed, in the same append-only format with the same crc32c the app itself writes. It is
idempotent, it skips chats that have no name yet, and a chat with no folder is listed under home
(chats started from the CLI or Telegram have no folder). Clicking a row opens the Hermes session it
names. Transcripts are not copied: they stay in Hermes.


## Health check

```bash
node hermes/scripts/live-check.ts        # a real turn against a real Hermes, end to end
```

It prints the agent's answer and the event kinds it received, and exits non-zero with the reason when
anything in the chain is broken.

## Everyday commands

```bash
vouy-hermes                      # who this is connected to, and whether the gateway answers
vouy-hermes index                # refresh the window's chat list from Hermes
vouy-hermes search "silo mount"  # full-text search across every chat
vouy-hermes sessions list        # chats with pin/archive/unread marks
vouy-hermes sessions rename <id> "New title"
vouy-hermes sessions delete <id> --yes
vouy-hermes usage --days 7       # tokens in/out/cached, spend per day
vouy-hermes settings --port 8899 # the pages for memory, messaging, models, usage, inbox
```

Every verb also takes `--json`, and every write names exactly what it will change before it changes
it. A chat that moved under you is a refusal, not a silent overwrite: the command says so and asks
you to run it again.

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
- The window's own Search and Settings → Usage still read the local store, so they see the chats the
  mirror wrote but not the snippets and totals Hermes holds. `vouy-hermes search` and `usage` are the
  honest answers until that GUI code is repointed.
- A chat deleted in Hermes stays in the sidebar: the mirror only adds and updates rows, so it never
  touches a row someone else wrote. Deleting the stale row in the window is one click.
- MCP servers are Hermes profile configuration (its own config file), not something a session can
  bring: the window's per-session `mcpServers` list is ignored by design.

