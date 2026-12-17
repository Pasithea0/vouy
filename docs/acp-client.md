# How the app acts as an ACP client

This page maps ACP messages to what you see on screen. Code is in `app/src`.

| File | Part |
| --- | --- |
| `engine.rs` | Transport: spawn, read lines, match replies to requests |
| `app.rs` | Routes messages, sends prompts, answers permissions |
| `session.rs` | Reducer: turns `session/update` into transcript items |
| `view_chat.rs` | Draws the items |

## Transport

`Engine::spawn` starts the child with `acp` and three threads' worth of work:

- a reader on stdout that parses each line as JSON
- a reader on stderr that keeps the last few KB, shown if the engine dies
- a writer behind a mutex on stdin

Each incoming line is sorted by `method` and `id`:

- method and id: a request from the engine, sent to the app as `Incoming::Request`
- method only: a notification, `Incoming::Notification`
- id only: a reply, matched to a pending `oneshot` by id
- when stdout closes, pending calls fail with "The engine stopped." and the app gets `Incoming::Exited` with the last stderr line

The app gets `Incoming` values over a channel and handles them in `VouyApp::incoming`. Every engine has a `key`, and `owners` maps that key to a session id so messages without a `sessionId` still land in the right session.

## Reducer

`Session::apply(update)` in `session.rs` is a plain function over `sessionUpdate`. It mutates `items`, a list of:

- `User`, `Agent`, `Thought`
- `Tool` (a `ToolCall`)
- `Plan`
- `Notice`, `Error`

| `sessionUpdate` | Effect |
| --- | --- |
| `agent_message_chunk` | Appends to the last `Agent` item if it has the same `messageId` (or none), otherwise starts a new one |
| `agent_thought_chunk` | Appends to the open `Thought`, or starts one with a timer |
| `user_message_chunk` | Appends or starts a `User` item. While a turn runs, an update that repeats the last user text is dropped, unless `_meta.vouy.steering` is set, so the app's own echo is not doubled |
| `tool_call` | Closes open thoughts, then inserts or replaces a `Tool` by `toolCallId` |
| `tool_call_update` | Patches title, status, `rawInput`, output, diffs and locations on that tool |
| `plan` | Replaces `plan`, and updates the `Plan` item of the current turn or adds one |
| `available_commands_update` | Fills the slash command list |
| `config_option_update` | Replaces config options (model, mode) |
| `session_info_update` | Sets the title, and the sidebar row follows |
| `usage_update` | Stores `used` and `size` |
| `notice` | Adds a `Notice` with `severity`, `title`, `detail` |
| `current_mode_update` | Sets the current value of the option with category `mode` |

Tool output is read from `content`. Text blocks become output. Blocks of type `diff` become `Diff { path, old, new }`. For a finished tool the final text replaces the stream, while a running tool appends.

Thinking time: a `Thought` records when it started. It closes when a non-thought item arrives or the turn ends, and stores the seconds it took.

## Drawing

`render_transcript` in `view_chat.rs` walks `items` and builds blocks.

- `User` is a message with a copy button. A user message can be edited and resent.
- `Agent` goes through `markdown.rs`.
- `Thought` is a collapsible row. It shimmers while open and shows the seconds when done.
- Consecutive `Tool` items whose kind is `read` or `search` are merged into one explore row, such as "Read 4 files" or "Explored 3 files and 2 searches". Open it to see each call. While one is running the row shows the live call.
- Other tools get one row with a verb from the `kind`: `execute` (Ran), `edit` (Edited), `fetch` (Fetched), `delete` (Deleted), `move` (Moved). Titles containing "subagent", or starting with "agent" or "task", are shown as an agent run. Unknown kinds show the title as sent.
- The row label is the command, path, pattern, query or URL taken from `rawInput` or `locations`. Failed tools turn red.
- Edit tools show their diffs when opened, as added and removed lines.
- `Plan` is the to-do list. While the turn runs, a progress line above the composer shows "n of total" and the current entry.
- `Notice` shows by severity. `Error` shows in red with an alert icon.

The transcript scrolls to the bottom while a turn runs. A 500 ms timer repaints running sessions, so timers and shimmer keep moving.

## Permissions

On `session/request_permission`, `app.rs` stores a `Permission` on the session: the JSON-RPC id, the engine handle, the tool title and kind, a subject, and the options as `(optionId, name, kind)`.

`render_permission` shows "Allow Vouy to run this command?" (or edit this file, delete this, open this link, use this tool, by tool kind), the command or path in monospace, and one button per option. The first option is the primary button. Choosing one calls `answer`, which replies with `selected` and that `optionId`. A new empty thread cannot hide a pending request, since an empty thread means no items and no permission.

If the engine sends any other request, the app replies with error `-32601`.

## Prompts and commands

- `send` builds `prompt` with a `text` block and one `resource_link` per attached file (`file://` URI). The first prompt of a draft gives the thread its title (first 60 characters) until `session_info_update` replaces it.
- While a turn runs, `send` sends a steering prompt and does not wait for it.
- `Cmd/Ctrl .` and the stop button send `session/cancel`.
- Model and mode chips come from `configOptions`, grouped by `category`. Picking a value sends `session/set_config_option`, updates the chip at once, and takes the engine's returned list as truth.
- Typing `/` opens the command menu. App commands run locally: `new`, `settings`, `skills`, `providers`, `shortcuts`. Commands from `available_commands_update` are put into the composer as `/name ` so you can add arguments and send them as a normal prompt.
- When a turn ends, the app marks the session idle, refreshes the sidebar from disk, and sends a desktop notification if the window is in the background and notifications are on.

## Opening old threads

`open` sends `session/load` with the id and `cwd`. The engine replays history as updates, which go through the same reducer. Until that finishes the session is not marked loaded.

## Building another client

You do not need this app. Run `vouy acp`, send `initialize`, then `session/new`, and handle the updates in the table above. Declare no `fs` or `terminal` capability and the engine does that work itself.
