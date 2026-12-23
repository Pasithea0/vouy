# BRIEFING — vouy-hermes

Read this before touching code. It is the shared contract for every worker on this tree.

## Goal

Vouy is a desktop AI agent app: a Rust GUI (`app/`) driving a Zig engine (`src/`, the agent loop,
providers, tools, MCP). We are **replacing the engine** with a backend that does **no agent work of
its own**: it connects to a Hermes Agent instance the user already runs and drives it over Hermes's
gateway API. Agents = Hermes profiles. Chats = Hermes sessions. Memory = Hermes learning/memory.
Messaging (Telegram, etc.) = Hermes platform config, so Hermes does the sending.

Nothing Hermes-shaped is vendored, pinned or built here. We only speak to it over HTTP + WebSocket.

## What already exists

- `app/` — Vouy's Rust GUI. It never talks to the model directly: it spawns an engine binary
  (`app/src/engine.rs`, `Engine::spawn` → `<binary> acp`) and speaks **ACP** (JSON-RPC 2.0, newline
  delimited, over stdin/stdout). `docs/acp-client.md` in this repo documents exactly what the GUI
  sends and expects back.
- `app/src/engine.rs` honours `$VOUY_BIN` as the binary to spawn. That is our hook: the backend we
  write *is* that binary, speaking `acp`.
- `hermes/vendor/` — Hermes's own typed JSON-RPC client, generated wire contract and helpers,
  copied verbatim from NousResearch/hermes-agent v1.0.8 (MIT, © Nous Research; `vendor/LICENSE`
  must stay). **Read it, reuse it, never hand-edit it.** `gateway-contract.generated.ts` is the
  authority for method names, params, results and event payloads.

## Process model

    Vouy.app  --stdio ACP-->  vouy-hermes acp  --HTTP+WS-->  Hermes gateway (user's own)

One child process per window. No daemon, no database of our own, no state beyond a config file.

## Layout and file ownership

Foundation (owned by the dispatcher, do not edit): `hermes/package.json`, `hermes/tsconfig.json`,
`hermes/src/types.ts`, `hermes/src/config.ts`, `hermes/vendor/**`, `hermes/docs/**`.

Every other file belongs to exactly one leaf. If your task needs a change in a file you do not own,
stop and report it instead of editing.

    hermes/src/connect.ts     L1  connection: discovery, auth modes, REST, WS dial, JSON-RPC client
    hermes/src/gateway.ts     L1  HermesApi implementation over the wire + event fan-out
    hermes/test/fake-gateway.ts L1 an in-process fake Hermes (HTTP + WS) for every test
    hermes/src/acp.ts         L2  ACP server: framing, lifecycle, session mapping
    hermes/src/acp-map.ts     L2  Hermes events -> ACP session/update items
    hermes/src/main.ts        L2  entry point: `vouy-hermes acp` (and dispatch to later subcommands)
    hermes/src/profiles.ts    L3  agents: list/create/describe/configure, avatar, model
    hermes/src/memory.ts      L3  memory: read/edit learning entries and project facts
    hermes/src/messaging.ts   L4  platforms: list, configure, restart gateway
    hermes/src/pairing.ts     L4  Telegram onboarding: start/poll/cancel, persisted
    hermes/src/cli.ts         L5  `vouy-hermes connect|agents|chats|settings|messaging`
    hermes/src/settings-page.ts L5 local settings web page (plain HTML, no deps)

## Layers

`src/types.ts` defines `HermesApi`: the only thing the ACP layer (L2) is allowed to depend on, so it
can be built and tested against a stub before L1 lands. L1 implements it (`connect.ts` + `gateway.ts`).
L3/L4/L5 add capability files that take a connected `HermesApi` plus the low-level `rpc`/`rest`
handles (see `HermesApi.rpc`), never by editing L1's files.

## Talking to Hermes — what is proven to work

Gateway = the `hermes dashboard`/gateway process. `GET /api/status` is unauthenticated and tells you
`version`, `auth_required`, `auth_providers` (`session-token`, `umbrel`, `password`, `oidc`…),
`bound_host` and component health. Everything else is authenticated:

- **local** (backend and Hermes on one machine): `hermes gateway attach --json` prints
  `{ url: "ws://127.0.0.1:9120/api/ws", ticket, protocol, state }`; the ticket is a single-use
  WebSocket credential that expires in **30 s**, so mint immediately before dialling.
- **token** (a dashboard that publishes a private session token): REST sends
  `X-Hermes-Session-Token: <token>`; the socket appends `?token=<token>`.
- **password** (gated dashboard): `POST /api/auth/password-login` → access token, keep it in memory,
  rotate at `/api/auth/native/refresh` (Bearer), and mint one `?ticket=` per socket at
  `GET /api/auth/ws-ticket`.
- **sso/oidc**: out of scope for this tree — report, do not guess.

**The socket needs the ticket as a subprotocol, not only as a query string** (verified against
v1.0.8):

    new WebSocket(url, ['hermes-gateway-v1', `hermes-gateway-ticket.${ticket}`])

`GET /api/status` on the dashboard answers even when `auth_required: true`; a plain
`new WebSocket(url + '?ticket=…')` with no subprotocols fails with close code 1006.

Useful methods (see `vendor/gateway-contract.generated.ts` for exact params/results):
`profiles.list|create|describe|configure`, `session.list|create|resume|history|transcript|title`,
`prompt.submit`, `prompt.cancel`, `session.interrupt`, `session.steer`, `approval.pending|respond`,
`config.get|set`, `skills.list`-adjacent `skills.manage`, `learning.*`, `gateway.capabilities`,
`model.options`, `session.usage`. Events: `message.start|delta|complete`, `thinking.delta`,
`tool.start|progress|complete`, `todo.updated`, `approval.request`, `session.replay_gap`,
`sessions.changed`, `usage.bars`. `agents.list` does **not** exist on this backend — agents are
profiles.

## Rules for every leaf

1. Only touch the files you own — plus `hermes/test/<your-leaf>.test.ts`.
2. No runtime dependencies. Node ≥22 built-ins only (`node:crypto`, `node:http`, `node:child_process`,
   global `fetch`, global `WebSocket`). `vendor/` is the only third-party code.
3. No Umbrel, Docker, systemd or host detection anywhere. A URL and a credential is all we get.
   `hermes` found on `PATH` is a convenience, never a requirement.
4. Gate: `cd hermes && node --test` must pass. Tests must not touch a real gateway, the network, or
   `$HOME` outside a temp dir (set `VOUY_HERMES_STATE` to a temp dir).
5. Plain `.ts` run directly by node (type stripping): import with explicit `.ts` extensions, no
   enums, no namespaces, no decorators, no `satisfies`-heavy trickery. Type-only imports use
   `import type`.
6. Write like the codebase you are in: short factual comments that explain *why*, no banners, no
   emoji, no "as an AI". British-neutral plain English.
7. Commit on your branch. Do not merge, push, or open a PR.
