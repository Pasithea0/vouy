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

Three ways to get a `vouy-hermes` to point at, pick one:

```bash
cd hermes
bun build src/main.ts --compile --outfile bin/vouy-hermes   # one file, ~60 MB, no runtime needed
sh scripts/build-sea.sh                                     # same idea via node, ~150 MB, needs esbuild
                                                            # and postject; use it where bun cannot run
```

Or none of them: `hermes/bin/vouy-hermes` is a launcher that runs the same code with the node already
on the machine, so a checkout works as it stands.

Either way the window finds it the same way: beside the app, in `hermes/bin`, or on `PATH`.

Put it beside the app (the GUI looks for `vouy-hermes` in its own folder, then in `hermes/bin`), or
be explicit:

```bash
VOUY_BIN=/path/to/vouy-hermes ./Vouy.app
```

No Hermes is bundled, pinned or downloaded: this fork has nothing to keep up to date. Connecting to
a newer Hermes is the whole upgrade path.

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
| Memory (read, edit, forget) | dashboard REST, profile-scoped | works |
| Messaging (platforms, pairing, allow-list, restart) | dashboard REST | works |

The socket and the REST API are authorised separately, and a connection needs both: a ticket minted
for the socket is refused by the dashboard. Locally both are minted by `hermes gateway tickets
--serve`; remotely a session token or a password covers both.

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
