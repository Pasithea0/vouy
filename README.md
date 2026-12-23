# Vouy, running on Hermes

This fork of [Vouy](https://github.com/mohameodo/vouy) does not ship its own agent. The window opens,
and behind it is **your** Hermes Agent: your profiles are the agents, your sessions are the chats, your
memory, your tools, your messaging accounts and your rooms. Nothing is copied into Vouy, and nothing
runs twice.

```
Vouy.app ──stdio ACP──▶ vouy-hermes acp ──HTTP + WebSocket──▶ your Hermes gateway
```

`vouy-hermes` ([`hermes/`](hermes/)) is a small backend that owns no agent logic: it speaks the Agent
Client Protocol to the window and Hermes's gateway protocol to the agent, and translates. It is
connect-only — it never starts, restarts or configures Hermes, and it keeps no state of its own except
a local chat-list mirror the window reads.

## What comes from Hermes

| In the window | In Hermes |
| --- | --- |
| Agents in the picker, their models | profiles |
| Chats, transcripts, titles, pins | sessions |
| What an agent remembers | its memory, editable from the backend's settings page |
| Telegram, WhatsApp, Slack, Discord, Matrix, email | your Hermes messaging config — Hermes answers your phone with Vouy closed |
| Tools, skills, approvals, subagents | Hermes's own toolbelt and delegation |

## What works today

Verified against a live gateway, not against a mock:

- Streaming turns, thinking, tool calls, diffs and plans; stop a turn mid-flight.
- Approvals and questions: when the agent asks something, the window shows the card and the answer
  goes back into the turn.
- Images, PDFs and any other file you paste or drop — attached in Hermes, not thrown away.
- Every stored chat, not only the ones alive in the gateway process, in the sidebar (a mirror of
  Hermes's sessions in the format the window reads).
- Slash commands in the palette (`/title`, `/new`, `/compact`, …) and chat titles that follow renames.
- Search across chats, rename, pin, archive, mark unread, delete, usage with per-model cost, and the
  inbox count — from the CLI and the settings page.
- Subagent chats: pick a child in the sidebar and its pane fills from Hermes's own child stream —
  text, tool calls, a live "working" state — and you can message it, stop it, or answer what it asks.

`docs/HERMES.md` has the details, including what each screen needs and the two places the window still
reads its own local store.

## Setup

### 1. Run the backend (nothing to build)

Needs **node 22.18+** and nothing else; it is TypeScript that node runs as it is.

```bash
cd hermes
node --test                        # the backend's own tests (376)
node src/main.ts status            # what it points at, and whether that answers
node src/main.ts --help            # every command
```

`hermes/bin/vouy-hermes status` is the same command with two words fewer — it runs `src/main.ts` with
your `node`, and prints the usage when given no command. The window looks for the backend beside the
app, in `hermes/bin`, then on `PATH`; `VOUY_BIN` overrides that.

Build it into one file only when shipping: `bun build src/main.ts --compile --outfile bin/vouy-hermes`
(smaller; overwrites the launcher, `git checkout bin/vouy-hermes` restores it) or
`sh scripts/build-sea.sh` after `npm i -g esbuild postject` (bigger, names its output
`bin/vouy-hermes-<os>-<arch>`). One or the other — see `docs/HERMES.md` → "Building the backend into
one file".

### 2. Point it at your Hermes

No Hermes yet? Nothing is bundled: install the Hermes Agent app, or `docker compose up -d` the
optional [`docker-compose.yml`](docker-compose.yml) that supplies one on any Docker host (see
`docs/HERMES.md` → "If you have no Hermes yet"). Vouy connects and never installs or starts a backend
of its own — that is the whole point of this fork.

- **Same machine, no credentials.** With `hermes` on `PATH`, the backend asks the local gateway for a
  ticket and connects the way the terminal does. Nothing to configure.
- **Somewhere else, or behind a proxy.** Give it the URL and a token or password, and it saves that as
  the one Vouy uses:

  ```bash
  vouy-hermes connect https://hermes.example.com --token "$HERMES_TOKEN"
  # or: --user <name> --password <password>
  vouy-hermes status
  ```

### 3. Build the app

Requirements are upstream's, and on macOS the first one is the one that catches people out:

- **stable Rust** (`rustup`).
- **Xcode, the whole app — not only the Command Line Tools.** gpui compiles its Metal shaders with
  `xcrun metal`, which only exists inside Xcode. If the build stops with `unable to find utility
  "metal"`, this is why:

  ```bash
  sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
  sudo xcodebuild -license accept
  xcrun metal --version          # must print a version, not "unable to find utility"
  ```

- **Zig 0.17** — the embedded engine is Zig, so the Rust build calls it. `bun run build:mac` downloads
  0.17.1 into `~/.local` when it is missing, `cargo run` finds that copy too, and `VOUY_ZIG=/path/to/zig`
  overrides both.

```bash
bun run build:mac       # or build:windows / build:linux — sets up Zig, then builds and bundles
cd app && cargo run     # the day-to-day loop
```

For a development loop the backend does not need building: the app climbs the tree from
`app/target/debug` and runs `hermes/bin/vouy-hermes` from the checkout. If it finds nothing, or what it
finds does not answer, it shows a page with Retry and Manage servers rather than pretending to work, so
`node src/main.ts status` in `hermes/` is the way to be sure which backend is answering.

## Command line

```bash
vouy-hermes                       # usage: what the commands are
vouy-hermes status                # what this is connected to, and whether it answers
vouy-hermes discover              # who answers on this machine and its network
vouy-hermes index                 # refresh the window's chat list
vouy-hermes search "silo mount"   # search every chat
vouy-hermes sessions list         # chats with pin/archive/unread marks
vouy-hermes sessions rename <id> "New title"
vouy-hermes sessions delete <id> --yes
vouy-hermes usage --days 7        # tokens and per-model cost
vouy-hermes settings --port 8899  # pages for memory, messaging, models, usage, inbox
```

Every verb takes `--json`, and every write says what it will change before it changes it.

## Layout

| Path | What it is |
| --- | --- |
| `hermes/src` | the backend: gateway client, ACP bridge, CLI, settings pages |
| `hermes/test` | its tests, including a fake gateway and a stub Hermes |
| `docs/HERMES.md` | what is carried, how each screen is served, what is not done |
| `docs/acp-client.md` | the ACP surface the window speaks |
| `app/` | the desktop window, unchanged upstream code except where it spawns a backend |

## Not done yet

- **Teams.** Hermes has rooms (`groups.*`) with profiles seated in them; the window's Crew still runs
  local agent CLIs from `~/.vouy`. Wiring Crew to rooms is the next piece.
- **Subagent chats.** Hermes emits a child's stream; the window's subchat panel expects a request the
  backend only answers now for the parent turn.
- The window's own Search and Settings → Usage read the local store, so they miss Hermes's snippets
  and totals; `vouy-hermes search` and `vouy-hermes usage` are the honest answers until that GUI code
  is repointed.
- SSO (Umbrel's own login, OIDC). Everything above it is already host-agnostic.

## Credits

- Vouy, © 2026 Woozlit, AGPL-3.0-or-later — this fork keeps its notices and redistributes under the
  same license. Upstream docs, guide and changelog are still the reference for the window itself.
- [murmur](https://github.com/getumbrel/murmur), MIT — the reference for how a small frontend drives a
  Hermes gateway without owning the agent.
- Hermes Agent's gateway client, MIT © Nous Research — vendored in `hermes/`.
