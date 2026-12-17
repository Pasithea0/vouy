# Vouy anywhere: one engine, many places

The goal: your agent keeps working when your laptop is closed. You run the same Vouy core engine on a machine that is always on (a home server, a small cloud box, a Raspberry Pi class device) and connect the desktop app, the CLI or your phone to it.

## What already exists

- One engine. The app and the CLI are the same Zig core engine. The app runs it as `Vouy acp` children and talks to it over ACP (JSON-RPC over stdio).
- Shared state in `~/.vouy`: sessions, skills, settings, MCP servers, keys.
- Monitors: the engine already schedules recurring work (`src/core/monitor`). Tides builds on them.

## Plan

1. **Headless host.** `vouy serve` runs the engine with no window. It keeps sessions, Tides and MCP connections alive, and accepts ACP over a WebSocket on one port instead of stdio. The ACP messages stay exactly the same, so nothing in the agent changes.
2. **Pairing, not passwords.** `vouy serve` prints a one-time pairing code. The app adds the host under Settings > Hosts by entering that code. The host keeps a device key per paired app and you can revoke it. All traffic is TLS. Keys and provider tokens stay on the host and never travel to the app.
3. **The app picks where a task runs.** Each project is either Local or on a host. The composer's place chip ("Local" today) becomes a picker. Tasks on a host keep running when the app quits. The app reconnects and replays history through the existing `_vouy/session/history` pages.
4. **Files.** A host task works on the host's copy of the repo. Review and Files read through ACP from the host, so the right panel works the same.
5. **Tides on the host.** Scheduled and triggered work (every morning, on a new ticket, when tagged) runs on the host, so it runs even when every laptop is off. Results land in the sidebar on every connected device.
6. **Triggers.** Webhooks into the host (GitHub, Linear, email, calendar) start a Tide. Mentions in Slack or Discord can start one through the matching connector.
7. **Packaging.** A single static binary for Linux x86_64 and arm64, a Docker image, and a one-line install. The same binary is the desktop app on macOS and Windows.

## Order of work

1. `vouy serve` with ACP over WebSocket and pairing.
2. Hosts in the app, and the place picker in the composer.
3. Tides running on the host.
4. Webhook triggers.
5. Phone app as a thin ACP client.
