# Architecture

Vouy has two parts built into one executable.

- The engine, in Zig (`build.zig`, `src/`). It runs the agent, the tools, MCP, skills and session storage. It speaks ACP.
- The app, in Rust (`app/`). It draws the UI and acts as an ACP client.

## Process model

```
Vouy (window process, Rust + GPUI)
  |
  |  spawns itself with `acp`, one child per session
  v
Vouy (engine mode, Zig code linked into the same binary)
  stdin/stdout: newline-delimited JSON-RPC (ACP)
  |
  v
model providers, tools, MCP servers, files in ~/.vouy
```

`app/build.rs` compiles the engine with `zig build app-lib` and links it as a static library. `src/app_entry.zig` exports `vouy_entry`, which calls the engine's normal `main`. In `app/src/main.rs`, `core_engine::run_if_requested()` checks the first argument. For `acp`, `login`, `logout` or `--version` it runs the engine and exits. Anything else opens the window.

`app/src/engine.rs` runs `current_exe() acp` as a child process with piped stdio. `VOUY_BIN` overrides the path. The child gets an environment with:

- a `PATH` that includes `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`
- provider API keys from `keys.json`, under the variable name in each provider's `auth.env`
- proxy variables from `desktop.json`, if set

The app starts one engine process per session. A new empty draft session is started ahead of time so the first prompt is fast. Closing the app, or dropping a session, kills its child.

Why a child process and not a direct call: the UI stays responsive, an engine crash does not take the window down, and the engine stays a normal ACP server that any other client can use.

## ACP flow

ACP is JSON-RPC 2.0 over stdio, one JSON object per line.

1. `initialize`. The app sends `protocolVersion: 1`, `clientInfo` (`vouy-app`), and capabilities. The app declares no file system or terminal methods (`fs` read and write are false, `terminal` is false) because the engine does its own file and shell work. It also opts in to session notices and config option updates.
2. `session/new` with `cwd` and `mcpServers`. The reply has `sessionId` and `configOptions` (model, mode and similar).
3. `session/prompt` with `sessionId` and a `prompt` array of content blocks: `text`, and `resource_link` for attached files. The call stays open while the agent works and returns when the turn ends.
4. While the prompt runs, the engine sends `session/update` notifications. The app builds the transcript from them.
5. When a tool needs approval, the engine sends the request `session/request_permission`. The app answers with the chosen option, or `cancelled`.
6. The app can send `session/cancel` (stop), `session/set_config_option` (change model or mode) and `session/load` (reopen a saved thread, which replays history as updates).

Sending a prompt while one is running is a steer. The app sets `_meta.vouy.steer = true` on that `session/prompt`, and the engine feeds it into the running turn.

### Update kinds

`session/update` carries `update.sessionUpdate`. The app handles:

| Kind | Meaning |
| --- | --- |
| `agent_message_chunk` | Answer text |
| `agent_thought_chunk` | Reasoning text |
| `user_message_chunk` | User text, used when replaying a thread or for steering |
| `tool_call` | A tool started |
| `tool_call_update` | Status, input, output, diffs or locations changed |
| `plan` | The to-do list |
| `available_commands_update` | Slash commands from the engine |
| `config_option_update` | Model, mode and other options changed |
| `session_info_update` | Thread title |
| `usage_update` | Context used and size |
| `notice` | An info or warning message from the engine |
| `current_mode_update` | Mode changed |

Unknown kinds are ignored. See [acp-client.md](acp-client.md) for how each one is drawn.

### Permission requests

`session/request_permission` includes the `toolCall` (title, kind, `rawInput`) and a list of `options`, each with `optionId`, `name` and `kind`. The app shows the options as buttons. The reply is either `{"outcome": {"outcome": "selected", "optionId": "..."}}` or `{"outcome": {"outcome": "cancelled"}}`. Any other request from the engine gets a "Method not found" error.

## Inside the engine

Under `src/`:

| Path | Job |
| --- | --- |
| `main.zig` | CLI entry and subcommands |
| `acp/` | ACP server, JSON-RPC, prompt handling, session pairing |
| `core/agent`, `core/runner` | Agent loop |
| `core/skills` | Skill loading and invocation |
| `core/mcp` | MCP client and tool catalog |
| `core/session`, `core/session_manager` | Session storage |
| `core/permissions` | Approval rules |
| `tools/` | Built in tools: filesystem, shell, web, agent, skills, monitor |
| `ui/` | Terminal UI used by the plain CLI |
| `app_entry.zig` | Entry point for the desktop app |

## Where data lives

All under `~/.vouy`:

| Path | Written by | What |
| --- | --- | --- |
| `sessions/` | engine | Saved sessions. `sessions/v2/index.jsonl` lists them. |
| `settings.json` | app and engine | Active provider, models, provider definitions. The app keeps timestamped backups before it writes. |
| `keys.json` | app | API keys, mode 0600 |
| `*-auth.json` | engine | Sign-in state for providers that use `vouy login` |
| `skills/` | app and engine | One folder per skill, each with a `SKILL.md` |
| `app.json` | app | First run and notification preferences |
| `desktop.json` | app | Proxy settings |

The sidebar reads `sessions/v2/index.jsonl`, keeps root sessions only, and groups them by workspace path. Rows marked `del` are removed.

Nothing is sent to an analytics service. Keys never leave the machine except in requests to the provider you picked.
