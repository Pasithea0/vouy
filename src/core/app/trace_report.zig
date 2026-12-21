//! The `/trace` report: a private diagnostic snapshot of one vouy session,
//! written as JSON Lines so that a program can read it.
//!
//! ## Format
//!
//! A trace is UTF-8 text with one JSON object per line, each line ending in
//! `\n`. Every object is a record, and its first key is `type`. The first
//! record is the `vouy_trace` header and the last is `end`; a file without an
//! `end` record was cut off while it was written. Records come in the order
//! below. A section with a list writes one summary record and then one record
//! per item.
//!
//! Conventions for every record:
//!
//! - A time is two fields: `<name>` is ISO 8601 UTC with milliseconds, such as
//!   `2026-11-11T19:14:21.123Z`, and `<name>_ms` is Unix time in
//!   milliseconds. Both are left out when the time is unknown or outside the
//!   years 1970 to 9999.
//! - A field with no value is left out; no field is `null`.
//! - Counts, sizes, and durations are integers; durations end in `_ms`.
//! - `source` is `parent` for the main agent, or `subagent` with a
//!   `subagent_id`.
//! - Text that may hold user, model, tool, or terminal content is marked
//!   "masked": obvious secrets in it are replaced with `[redacted]`. A byte that
//!   is not valid UTF-8 in any string is written as the text `\xNN`.
//! - Internal search tool names are written as `web_search`.
//!
//! A reader skips record types and fields it does not know. Adding a type or a
//! field keeps `format_version`; removing or renaming one, or changing what a
//! field means, raises it.
//!
//! ## Records
//!
//! - `vouy_trace`: `format_version` (1), `vouy_version`, `git_commit`,
//!   `update_channel` (`stable` or `dev`, the build's update channel),
//!   `written_at`, and `notice`, the privacy warning.
//! - `fatal_error`: only in a crash report, right after the header: `error`,
//!   the error's name, `message`, the same plain words vouy shows, and `at`, the
//!   time the error ended the session.
//! - `crash_report_truncated`: only in a crash report that was cut to fit
//!   `last_crash_max_bytes`, right before `end`: `limit_bytes`,
//!   `original_bytes` (the size before the cut), `dropped_transcript_records`
//!   (the `transcript` and `transcript_entry` records), and
//!   `dropped_other_records` (the trace log and every other record).
//! - `summary`: `os`, `arch`, `build` (`Debug`, `ReleaseSafe`, `ReleaseFast`,
//!   or `ReleaseSmall`), `model`, `fast_mode`, `permission_mode`, `workspace`.
//! - `current_state`: `session_id`, `session_dir`, `agent_step_limit`,
//!   `effort`, `input_tokens`, `output_tokens`, `web_search_requests`; `auth`
//!   {`source`, `refreshable`, `gateway_team`}; `process` {`pid`, `open_fds`,
//!   and `memory` {`pid`, `ppid`, `rss_kib`, `vsz_kib`, `elapsed`, `stat`}, or
//!   `memory_lines` with the `ps` output when it has another shape; `ps` gets
//!   2 seconds. A crash report writes `memory` as {`status`: `unavailable`}
//!   and runs no `ps`}; `worker` {`processing`, `queued`, `cancel_requested`,
//!   `pending_permission` (masked)}, or {`status`: `unavailable`} while
//!   another thread held the worker lock; `pending_questions` {`count`, `questions`: the first 3 as
//!   {`question` (masked), `options`, a count}}; `pending_images` {`count`,
//!   `images`: the first 3 as {`media_type`, `path` (masked)}};
//!   `project_context` {`enabled`, `loaded`, `bytes`}; `vouy_trace`, whether
//!   `VOUY_TRACE` is on; `trace_log` (masked), the debug log path; `stream`
//!   {`active`, `chunks`, `reads`, `lists`, `writes`, `edits`, `commands`,
//!   `subagents`, `last_activity`}; `terminal` {`cols`, `rows`}; `metrics`
//!   {`ansi_bytes`, `full_redraws`, `debounced_resizes`, `footer_updates`,
//!   `stream_chunks`}.
//! - `problems`: `count`, then that many `problem` records, each with a `kind`:
//!   `active_turn` {`processing`, `stream_active`, `queued`}: the trace was
//!   taken during a turn, so it may be partial; `interrupted_turn`
//!   {`in_flight_tool`, `completed_tools`, a count}; `session_title`
//!   {`status`, `reason`, `detail`}; `network_call`, for the newest 3 failed
//!   calls, with `call` holding the `network_call` fields; `os_error`, for
//!   the newest 3, with the `os_error` fields; `tool_call`, for
//!   the newest 5 calls that did not succeed, with `call` {`at`, `name`,
//!   `outcome`, `duration_ms`, `source`, `cause`, `call_id`}, from the kept
//!   failures that later successful calls do not remove; `compaction` {`event`,
//!   `turn_id`, `detail`}, for the newest 3 failures; `mcp_server` {`issue`
//!   (`failed`, `retrying`, `missing_env`, `invalid_env`, or `needs_login`,
//!   raised only once vouy read the saved logins),
//!   `name`, `variable`, `error` (masked), `reason`, for `needs_login` only:
//!   the newest reason in the `mcp_sign_in_event` records, left out when none
//!   is kept}; `model_catalog` {`event`,
//!   `detail`}, for the newest 3 failures; `sign_in` {`at`, `event`,
//!   `detail`}, for the newest 3 failed `sign_in_event` records;
//!   `worker_unavailable` {`reason`: `lock_busy`}, in place of `active_turn`
//!   while another thread held the worker lock.
//! - `last_shutdown`: `status` (`recorded`, `none`, or `unreadable`),
//!   `total_ms`, `recorded_at`, and `stages`, a list of {`name`, `step_ms`}.
//! - `last_crash`: `status` (`recorded`, `none`, `too_large`, `unreadable`, `stale`, `future`, or `undated`), the crash
//!   report that `writeCrashReport` saved. A missing file is `none`, and a file
//!   that cannot be read is `unreadable`. When `recorded`: `error`, `message`,
//!   and `pc_offset` when present (from the `fatal_error` record), `at` and
//!   `at_ms`, `vouy_version` and `git_commit` (from the header), `records` (the
//!   lines embedded), and `skipped` (the lines that are not JSON objects). Then
//!   a `last_crash_record` per embedded line, with the line's object as
//!   `record`.
//! - `compaction`: `retained`, `failed`, `overwritten_before`, the events the
//!   bounded ring dropped; then a `compaction_event` per retained event:
//!   `at`, `sequence`, `event`, `turn_id`, `step_id`, `subagent_id`, `failed`,
//!   `detail`, and `truncated`, whether the detail was cut when recorded.
//!   These are recorded even when `VOUY_TRACE` is off. A `detail` holds
//!   internal counters and names, and for a failed summary request the
//!   provider's error text, which is masked when it is recorded, so the trace
//!   does not mask it again.
//!   The `compaction` record also has `kept_failures`, the failed events
//!   kept apart from the ring, at most 32, which later events never push out
//!   (0 when none failed), and `session_failures`, every failed event this
//!   session. Then a `failed_compaction_event` per kept failure, oldest
//!   first, with the `compaction_event` fields and the same `sequence`; the
//!   `compaction` problems come from these.
//! - `interrupted_turn`, only when the last turn was interrupted by the user:
//!   `in_flight_tool`, `in_flight_args` (masked, the first 1200 bytes),
//!   `in_flight_args_bytes`, and `completed_tools`, a list of names. A
//!   `web_fetch` call has no `in_flight_args` or `in_flight_args_bytes`.
//! - `session_title`: `setting`, `title` (masked; left out when there is
//!   none), and `generation` {`status`, `session`, `model`, `reason`,
//!   `detail`, `elapsed_ms`}.
//! - `subagents`: `open`, the open subagents; `turns_retained` and
//!   `turns_total`, the subagent turns the bounded ring holds and the ones
//!   started this session; `registry_error`, when a host's registry could
//!   not be read; `registry` {`status`: `unavailable`, `reason`:
//!   `lock_busy`} while another thread held a host's locks, or {`status`:
//!   `skipped`, `reason`: `crash_report`} in a crash report, which reads no
//!   registry, and then each `activity` and `last_outcome` that the registry
//!   would say is `unknown`; `unmatched_subagent_ids`, the
//!   `subagent_id`s in the tool-call window whose turn the ring no longer
//!   holds. Then a `subagent`
//!   per open subagent, in the order they started, and per other subagent
//!   session with retained turns, such as a closed one: `open`, `name` (left
//!   out for a one-off), `session_id`, the name of its folder in the session
//!   store, `profile`, `state` (what the agent list says: `needs_approval`,
//!   `has_question`, `needs_you`, `working`, `finished`, `failed`,
//!   `stopped`, or `idle`; `unavailable` while another thread held its worker
//!   lock),
//!   `activity` (its host's work phase: `idle`, `running`,
//!   `awaiting_approval`, `interrupted`, `finished`, `closing`, or `unknown`
//!   when its host's registry has no entry for it), `last_outcome`
//!   (`completed`, `failed`, `cancelled`, `interrupted`, `lost`, `none`
//!   before its first work ends, or `unknown`), `last_reason` (masked), why
//!   that work failed, `model`, `effort`, `title` (masked), `status`
//!   (masked), its status row, such as a failed request that waits for the
//!   user, `task` (masked), the start of its newest retained turn's prompt:
//!   at most 240 bytes, without part of a secret that cut would split, and
//!   left out when none of it is kept, and `task_bytes`, that prompt's whole
//!   length,
//!   `turns_retained`,
//!   `turns_omitted`, and `tool_calls` {`retained`, `not_succeeded`}, its
//!   calls in the tool-call window. A subagent that is not open has only
//!   `open`, `session_id`, and the fields from `task` on. Masked text is cut
//!   at 400 bytes; a cut `last_reason`, `title`, or `status` comes with
//!   `<name>_bytes`, its whole masked length. A secret that a display cut
//!   short and marked with `...` or `…` is masked too.
//!   After each `subagent` comes a `subagent_turn` for each of its newest 8
//!   retained turns, newest first: `session_id`, `source` with the
//!   `subagent_id` that the turn's `tool_call`, `network_call`, and
//!   `compaction_event` records carry, `outcome` (`running`, or how the turn
//!   ended, such as `completed` or `failed`), `model`, `effort`,
//!   `started_at`, and `duration_ms` once it ended.
//! - `network`: `retained`, `ok`, `errors`, `avg_ms`, `min_ms`, `max_ms`;
//!   `session` {`calls`, `ok`, `errors`, `total_ms`}, totals that the bounded
//!   ring does not limit; `complete`, whether the ring holds every call, and
//!   when it does not, `oldest_retained_at`; `turns_retained`,
//!   `turns_evicted`. Then a `network_turn` per retained turn: `turn_id`,
//!   `calls`, `errors`, `subagent_calls`, `total_ms`, `first_started_at`.
//!   Then a `network_call` per retained call, oldest first: `at`, `model`,
//!   `kind` (`gateway` for every model call, whatever its provider, or
//!   `web_search` or `web_fetch_target`), `provider` (model calls only: the
//!   provider the call went to, `gateway`, `google`, `codex`, `grok`, or a
//!   custom connection's id), `source`, `error`, `status`, `duration_ms`,
//!   `response_bytes`, `input_tokens`, `output_tokens`, `web_search_requests`
//!   (web search calls
//!   only), `stop_reason`, `provider_stop_reason`, `turn_id`, `step_id`, and
//!   the masked `gateway_error`, `gateway_schema`, and `request_shape`. A
//!   gateway call that got a provider result also has `generation_id` (the
//!   gateway's ID for the generation), `served_by` (the provider that served
//!   it), and `effort` (the reasoning effort the request sent). The first two
//!   are cut to 256 bytes and `effort` to 64; each is left out when unknown or
//!   unsent. A call whose reply reported prompt cache use has
//!   `cache_read_tokens` and `cache_write_tokens`, and a gateway call that
//!   streamed reasoning, text, or a tool call's start has `first_output_ms`,
//!   the time from its start to that output, even when it then failed or was
//!   cancelled. Web search calls have none of the three.
//!   The `network` record also has `kept_failures`, the failed calls kept
//!   apart from the ring, at most 32, which later successful calls never
//!   push out (0 when none failed); `session.errors` counts every failed
//!   call. Then a `failed_network_call` per kept failure, oldest first, with
//!   the `network_call` fields; the `network_call` problems come from these.
//!   The `network` record also has `os_errors`, the network calls this
//!   session that failed with an OS error code that Zig has no name for and
//!   reports as `Unexpected`. Then an `os_error` per kept one, at most 16,
//!   oldest first: `at`, `call` (`lookup`, `connect`, `read`, `write`,
//!   `receive`, or `send`), and the code as `errno` and `errno_name`, such as
//!   `EINVAL`, when the call left one; a `lookup` has none. A request that
//!   failed with the error `Unexpected` in one of those calls has an
//!   `os_error` near the time it ended.
//! - `model_catalog`: `cache` {`state`, `entries`, `last_attempt_age_ms`, and
//!   after a failure `failure`, `retryable`, `http_status`,
//!   `anonymous_fallback`}; `selected_model` {`model`, `image_input`,
//!   `vision`, `file_input`, `tool_use`, `context_window`}; `events`. Then a
//!   `model_catalog_event` per event: `at`, `sequence`, `event`, `failed`,
//!   `detail`, `truncated`. Catalog events are recorded even when `VOUY_TRACE`
//!   is off.
//!   The `model_catalog` record also has `kept_failures`, the failed events
//!   kept apart from the ring, at most 32, which later events never push out
//!   (0 when none failed), and `session_failures`, every failed event this
//!   session. Then a `failed_model_catalog_event` per kept failure, oldest
//!   first, with the `model_catalog_event` fields and the same `sequence`;
//!   the `model_catalog` problems come from these.
//! - `sign_in`: `events`, the events the bounded ring holds, at most 32;
//!   `session_events`, every event this session; `kept_failures`, the failed
//!   events kept apart from the ring, at most 32, which later successful
//!   events never push out (a newer failure replaces the oldest);
//!   `session_failures`, every failed event this session. Then a
//!   `sign_in_event` per retained event, oldest first: `at`, `sequence`,
//!   `event`, `failed`, `detail`, and `truncated`, whether the detail was cut
//!   when recorded. Then a `failed_sign_in_event` per kept failure, oldest
//!   first, with the same fields and `sequence`. `event` is `lock_wait`, a
//!   wait for the vouy login's `auth.lock` that every vouy process sharing the
//!   login takes (`outcome` `taken`, `given_up`, or the name of another lock
//!   error, `waited_ms`, and for a failure `limit_ms`);
//!   `refresh`, one refresh of the saved vouy login (`mode`, then `outcome`
//!   `rotated` or `saved_login_used` with `saved_expired` and `ms`,
//!   `failed` with the `step` and `err` where it stopped and `ms`, or
//!   `no_saved_login` with only the `step`, `lock` or `load`, that found no
//!   login); `issuer`, its request to the issuer (`outcome` `rotated` with
//!   `ms`, or `failed` with the `step` and `err` where it stopped, `ms`, and
//!   `login_deleted`, whether vouy deleted the saved login after the request
//!   failed); `team_list`, a loaded team list (`outcome` `loaded`, `teams`,
//!   `pages`, and `limited`, the teams it marks limited); `team_check`, a
//!   team vouy cannot use as it is (`team`, its row in the list counted from 1,
//!   then `outcome` `refused`, `busy`, `needs_sso`, or `needs_sign_in`, with
//!   `reason`, `http_status`, and `tries`; or `outcome` `time_limit` with
//!   `limit_ms` and `unchecked`, the teams still unanswered when the checks
//!   stopped); `team_sso`, a team's own
//!   sign-in, such as its SAML single sign-on (`outcome` `opened`,
//!   `signed_in` with the `plan`, `selected`, `revoke_failed`, `cancelled`,
//!   or `failed` with `err`); `sign_in_start`, a sign-in the person asked
//!   to open that vouy refused (`outcome` `refused`, `provider`, and `reason`:
//!   `prompt_waits` while a prompt that passed its credential check or is
//!   queued waits to start, `work_active` while work runs or is queued, or
//!   `preparation` while a provider's preparation runs); or `prompt`, a prompt that stopped for its
//!   credential or went on after a sign-in (`outcome`, then `screen` `main` or `subagent`:
//!   `credential_failed` with `source`, `reason`, `retryable`, `err`, and
//!   `notice` `shown` or `not_shown`, but no `turn_id`; `waits_for_sign_in`
//!   with `turn_id`, when vouy holds the prompt for a sign-in after a failed
//!   credential or a failed or cancelled provider or team preparation; or
//!   `resumed` with `turn_id` and `trigger`: `auth_completion` after a
//!   sign-in, `submit` when Enter found the credential current, or `retry`
//!   when Enter started a new refresh). A `detail` holds only these names,
//!   counts, and durations, never a token or an account. Sign-in events are
//!   recorded even when `VOUY_TRACE` is off.
//! - `tool_calls`: `retained`, `outcomes` {`succeeded`, `rejected`,
//!   `command_failed`, `tool_failed`, `runtime_failed`}, `total_ms`, `session`
//!   {`calls`, `outcomes`, `total_ms`}, `complete`, `web_search_retained`,
//!   `failed_retained`, the number of `failed_tool_call` records, and
//!   `failed_complete`, whether they hold every call this session that did
//!   not succeed.
//!   Then a `tool_call` per retained local call, oldest first: `at`, `name`,
//!   `outcome`, `duration_ms`, `source`, `cause` (only for a call that did not
//!   succeed because an MCP server refused its parameters: which arguments it
//!   rejected, masked), `args` (masked), `args_bytes`, `args_omitted_bytes`; a call that succeeded has `result_preview` (masked,
//!   its first useful line, at most 180 bytes) and `result_bytes`, and any
//!   other call has `result` (masked), `result_bytes`, and
//!   `result_omitted_bytes`. A `web_fetch` call has no arguments or result.
//!   A call has `call_id`, the provider's ID for it, which the call's records
//!   in the session's `log.jsonl` also carry, when the provider gave one. A
//!   call that did not succeed has `failure_kept` (true) when the trace also
//!   has its `failed_tool_call` record.
//!   Then a `web_search_call` per provider-run search: `status` (`ok`, `err`,
//!   or `pending`).
//!   Then a `failed_tool_call` per kept failure, oldest first: the newest 32
//!   calls that did not succeed, which later successful calls do not remove.
//!   Each has `at`, `name`, `outcome`, `duration_ms`, `source`, `cause`, and
//!   `call_id` as a `tool_call` has them; `dir`, the folder the tool ran
//!   against, where a shell call runs when its arguments name no `cwd`; for a
//!   `shell` run whose command ran with the startup files the snapshot holds,
//!   which means admission resolves it to the user environment of the login
//!   shell, as for the default profile, `redefined`, the entries of the
//!   `shell` record's `redefined` list that its arguments name, left out when
//!   there are none;
//!   and `args` and `result` (each masked), with `args_bytes` and
//!   `result_bytes`. Each keeps up to 8 KiB of its value: a longer value keeps
//!   its first bytes in `args` or `result` and its last bytes in `args_tail`
//!   or `result_tail` (masked), and counts the bytes between them in
//!   `args_omitted_bytes` or `result_omitted_bytes`. A `web_fetch` call has no
//!   arguments or result.
//! - `permissions`: `grants`; then a `permission_grant` per grant: `tool`,
//!   `target` (masked). A report whose authority lock another thread held
//!   writes `status` (`unavailable`) and `reason` (`lock_busy`) in place of
//!   `grants`, and no `permission_grant`.
//! - `auto_reviews`: the auto-mode safety reviews this session. `reviews`
//!   counts the reviews vouy made or tried, `outcomes` {`clear`, `caution`,
//!   `unavailable`, `held`, `error`} splits them, and `reused` counts the
//!   holds vouy reused from an earlier review in the same turn without a new
//!   one; `held_retained`, `held_complete`, `recent_retained`,
//!   `recent_complete`. Then a `held_auto_review` for each of the newest 32
//!   reviews that did not clear, which cleared reviews never push out, and an
//!   `auto_review` for each of the newest 64 reviews; a review can be in both
//!   lists. Each, oldest first: `at`, `outcome`, `risk` (`low`, `medium`,
//!   `high`, or `critical`, when the reviewer decided), `reason` (why no
//!   decision came, or the error's name), `tool`, `origin` (`root` or
//!   `subagent`), `reused`, `elapsed_ms` (left out for a reused hold),
//!   `call_id`, `action_kind` (`command`, `shell_input`, `file_mutation`, or
//!   `tool`; left out when no review started and the call's arguments stand
//!   in for the action), `action` (masked; the first 240 bytes of the
//!   command, file path, or tool arguments), `action_bytes`,
//!   `action_omitted_bytes`, `rationale` (masked; the reviewer's, at most
//!   1024 bytes), `rationale_bytes`, `rationale_omitted_bytes`. Reviews are
//!   recorded even when `VOUY_TRACE` is off.
//! - `git`: the workspace's git state, read through safe git within 3
//!   seconds in all. A crash report writes only {`status`: `skipped`, `reason`:
//!   `crash_report`} and runs no git. `refused`, why vouy won't run git here; or `error`:
//!   `timeout` when the 3 seconds passed (with `timeout_ms`), `signal` when
//!   a signal ended a git command (with `signal`, its number), or why git
//!   could not run. With `timeout` or `signal`, `unfinished` maps each field
//!   git did not finish to `timeout` or `signal`; a git command still
//!   running at the limit is ended with its process group, the commands
//!   after it do not start, and the record keeps what finished. Then
//!   `repository` (left out when unfinished), and in a repository `branch`
//!   (left out when HEAD is detached or unborn) and these lists of git's
//!   lines, each left out when git printed nothing, failed, or printed more
//!   than 1 MiB: `status` (`git status --short --branch`, at most 60
//!   lines), `commits` (the last 5, one line each), `staged` and `unstaged`
//!   (`git diff --stat`, at most 30 lines each). A list that was cut has
//!   `<name>_lines_omitted`.
//! - `settings`: what the settings files and `VOUY_*` variables set, as
//!   `vouy config list --show-origin` prints it. `set`, `omitted` past the
//!   first 200, `unknown_keys`; or `unreadable`, the file vouy could not parse,
//!   with `reason`; or `error`. Then a `setting` per setting, lowest
//!   precedence first: `key`, `value` (masked, as `vouy config list` prints
//!   it), `origin` (`global`, `workspace`, `project`, `env`, or `default`),
//!   `file` or `variable`, and `workspace` for a workspace override. Then an
//!   `unknown_setting` per key vouy does not know: `key`, `file`.
//! - `skills`: `found`, `omitted` past the first 400, `load_problems`. Then
//!   a `skill` per skill vouy found: `name` (masked), `source`; then a
//!   `skill_problem` per skill or skills folder vouy could not load: `scope`
//!   (`candidate` or `root`), `path` (masked), `source`, `cause`
//!   (`invalid_metadata`, `linked_candidate_unavailable`, `unreadable`, or
//!   `oversized`), and for invalid metadata `metadata`, what is wrong with it.
//!   Every git line, setting key and value, skill name, and path is cut to
//!   400 bytes; a cut one ends in ` ... (<n> bytes)` with its full size.
//! - `runtime_context`: `term`, `term_program`, `lang` (each left out when
//!   unset), `tmux`, `cmux`, `mcp_servers`, `mcp_saved_logins` (`read` or
//!   `not_read`, left out with no MCP host); then an `mcp_server` per server:
//!   `name`, `state`, `transport`, `tools`, `signed_in`, `needs_login`,
//!   `error` (masked). A report does not wait for vouy to read the saved MCP
//!   logins. Until it has, `mcp_saved_logins` is `not_read`, every
//!   `mcp_server` leaves out `signed_in` and `needs_login`, which are not
//!   known yet, and no `mcp_server` problem says a server needs a login.
//! - `mcp_sign_ins`: `retained`, `dropped`, and `capacity`: how MCP sign-ins
//!   ended in this process, kept in a bounded ring that drops the oldest event
//!   and counts it. Then an `mcp_sign_in_event` per retained event, oldest
//!   first: `at`, `sequence`, `server`, `kind` (`signed_in`,
//!   `signed_in_unchecked`, `sign_in_failed`, `needs_login`, or `not_saved`),
//!   and `reason`, a fixed word: `none`, why a login is needed (`no_login`,
//!   `login_refused`, `refresh_refused`, `more_scopes`), why a sign-in ended
//!   without a token (`discovery`, `registration`, `response`, `mismatch`,
//!   `redemption`, `cancelled`, `refused`, `insecure_endpoint`,
//!   `internal_endpoint`, or `metadata_not_json`), or what vouy itself did
//!   (`browser_timeout`, `signed_out`, `config_changed`, `store_unreadable`,
//!   or `store_write_failed`). These are recorded even when `VOUY_TRACE` is
//!   off, and hold no text a server sent.
//! - `shell`: how vouy starts the agent's shell commands in the user's own
//!   environment, and what the user's startup files change in them.
//!   `login_shell`, the configured login shell, left out when unknown;
//!   `runs`, the shell vouy runs them with, which differs when vouy does not
//!   support the login shell; `start`, how a command starts: `snapshot_replay`
//!   (restored from the snapshot of the startup files' aliases and
//!   functions), `recapture` (the next command captures the startup files
//!   again, since they changed or a reload was asked), `full_startup` (every
//!   command reads the startup files, since the capture failed), `capturing`
//!   (the first command is capturing them), `not_started` (no command yet),
//!   or `unavailable`, with `start_error`; `start_command`, the shell's
//!   command line before `-c`; `snapshot` {`state` (`empty`, `capturing`,
//!   `ready`, or `failed`), then `failure` when it failed, else `dirty` and
//!   `names`, the number of aliases and functions}; and, only when the
//!   snapshot is ready, `redefined`, the common commands such as `ls` or
//!   `cat` that the startup files redefine, a list of {`name`, `kind`
//!   (`alias` or `function`), `alias_of` (masked), the first word an alias
//!   runs, left out when it is not plain text}. Alias and function bodies are
//!   never in the trace.
//! - `renderer_state`: `layout`, `cursor`, `transcript`, `projection`,
//!   `replaceable`, and `shadow_grid` with `visible_rows`, a list of {`row`,
//!   `text` (masked, with the pieces of a secret that a wrap splits also
//!   masked; all `[redacted]` past 1024 distinct secrets, and from the first
//!   row that finds the piece compare budget spent onward)}; `shadow_grid` is
//!   left out when vouy has none.
//! - `renderer_events`: `retained`, `capacity`, `overwritten_before`; then a
//!   `renderer_event` per event: `at`, `sequence`, `kind`, `detail` (masked),
//!   `truncated`. These are internal rendering decisions, not what the
//!   terminal showed.
//! - `transcript`: `entries` in the transcript and `emitted`; then a
//!   `transcript_entry` per entry that has text: `at`, `kind` (`raw`, `user`,
//!   `assistant`, `assistant_table`, `assistant_code_block`,
//!   `assistant_thematic_rule`, or `semantic_notice`), and `text` (masked),
//!   with ANSI escapes, blank lines, and banner lines removed. A command output
//!   entry's rows are masked with the values of the output lines that vouy keeps
//!   for it, so a piece of a secret that a wrap split is masked. They read
//!   `[redacted]` when vouy no longer keeps the line, when it holds more than 1024
//!   distinct secrets, or when the piece compare budget is spent while they are
//!   masked.
//! - `trace_log`, only when a debug trace log is set and not empty: `path`
//!   (masked), `bytes` read from its end (at most 6 KiB), `older_lines_cut`,
//!   `lines`; then a `trace_log_line` per line, at most 80: `text` (masked).
//! - `end`: `records`, the number of records before it.
//!
//! ## Adding a record type
//!
//! Pick a snake_case `type`, add it to the list above, and write it in
//! `build` with `begin`, the field helpers of `Records`, and `end`. A summary
//! record whose counts are known only after its items are written collects
//! them in a `Buffer` first, as `writeProblems` does.

const std = @import("std");
const builtin = @import("builtin");
const build_options = @import("build_options");
const agents = @import("../agents/agents.zig");
const app_permission_runtime = @import("app_permission_runtime.zig");
const app_session_runtime = @import("app_session_runtime.zig");
const app_lifecycle = @import("app_lifecycle.zig");
const provider_runtime = @import("provider_runtime.zig");
const app_agents_runtime = @import("app_agents_runtime.zig");
const subagent_tool_host = @import("../subagent/tool_host.zig");
const io_mod = @import("../shared/io.zig");
const process_group = @import("../shared/process_group.zig");
const testing_close_hold = @import("../shared/testing_close_hold.zig");
const testing_event = @import("../shared/testing_event.zig");
const debug_trace = @import("../shared/debug_trace.zig");
const local_time = @import("../shared/local_time.zig");
const diagnostics = @import("../workspace/diagnostics.zig");
const mcp_tool_result = @import("../mcp/tool_result.zig");
const permissions = @import("../permissions/permissions.zig");
const cli_config = @import("../cli/cli_config.zig");
const config_runtime = @import("../config/config_runtime.zig");
const settings_entries = @import("../config/settings_entries.zig");
const output_contracts = @import("../output/output_contracts.zig");
const git_context = @import("../github/git_context.zig");
const skill_runtime = @import("../skills/skill_runtime.zig");
const profile_paths = @import("../shared/profile_paths.zig");
const shell_resolver = @import("../terminal/shell_resolver.zig");
const shell_snapshot = @import("../terminal/shell_snapshot.zig");
const display_width = @import("../shared/display_width.zig");
const text_utils = @import("../shared/text_utils.zig");
const tool_presentation = @import("../tooling/tool_presentation.zig");
const types = @import("../shared/types.zig");
const assistant_presentation = @import("../agent/assistant_presentation.zig");
const transcript_blocks = @import("../../ui/render_engine/transcript_blocks.zig");
const crash_panic = @import("crash_panic.zig");

pub const format_version: u32 = 1;

pub const notice_text = "Private diagnostic report. It may include prompts, file paths, command output, and file snippets.";
const tool_args_max_bytes: usize = 1200;
const result_preview_max_bytes: usize = 180;
const pending_items_shown: usize = 3;
const network_problems_shown: usize = 3;
const os_error_problems_shown: usize = 3;
const tool_problems_shown: usize = 5;
const compaction_problems_shown: usize = 3;
const model_catalog_problems_shown: usize = 3;
const sign_in_problems_shown: usize = 3;
const output_limit_problems_shown: usize = 5;
const trace_tail_bytes: usize = 6 * 1024;
const trace_max_lines: usize = 80;

const OptText = struct { v: []const u8 };
const Masked = struct { v: []const u8 };
const MaybeMasked = struct { v: ?[]const u8 };
const OptMasked = struct { v: []const u8 };
const MaskedTool = struct { v: []const u8 };
const OptMaskedTool = struct { v: []const u8 };
const NonZeroU64 = struct { v: u64 };
const TimeMs = struct { v: i64 };
const OptTimeMs = struct { v: ?i64 };
const SourceId = struct { v: u64 };

fn boolVal(v: bool) bool {
    return v;
}
fn textVal(v: []const u8) []const u8 {
    return v;
}
fn maybeText(v: ?[]const u8) ?[]const u8 {
    return v;
}
fn optText(v: []const u8) OptText {
    return .{ .v = v };
}
fn maskedVal(v: []const u8) Masked {
    return .{ .v = v };
}
fn maybeMasked(v: ?[]const u8) MaybeMasked {
    return .{ .v = v };
}
fn optMasked(v: []const u8) OptMasked {
    return .{ .v = v };
}
fn maskedToolVal(v: []const u8) MaskedTool {
    return .{ .v = v };
}
fn u64Val(v: u64) u64 {
    return v;
}
fn optU64(v: ?u64) ?u64 {
    return v;
}
fn nzU64(v: u64) NonZeroU64 {
    return .{ .v = v };
}
fn i64Val(v: i64) i64 {
    return v;
}
fn optI64(v: ?i64) ?i64 {
    return v;
}
fn timeMs(v: i64) TimeMs {
    return .{ .v = v };
}
fn optTimeMs(v: ?i64) OptTimeMs {
    return .{ .v = v };
}
fn sourceId(v: u64) SourceId {
    return .{ .v = v };
}

const FieldKind = enum(u8) {
    text,
    maybe_text,
    opt_text,
    masked,
    maybe_masked,
    opt_masked,
    masked_tool,
    opt_masked_tool,
    u8,
    u16,
    u32,
    u64,
    opt_u64,
    nz_u64,
    i32,
    i64,
    opt_i64,
    boolean,
    time,
    opt_time,
    source,
    parsed,
};

fn fieldKindFor(comptime T: type) FieldKind {
    return switch (T) {
        []const u8, []u8, [:0]const u8 => .text,
        ?[]const u8, ?[]u8, ?[:0]const u8 => .maybe_text,
        OptText => .opt_text,
        Masked => .masked,
        MaybeMasked => .maybe_masked,
        OptMasked => .opt_masked,
        MaskedTool => .masked_tool,
        OptMaskedTool => .opt_masked_tool,
        u8 => .u8,
        u16 => .u16,
        u32 => .u32,
        u64 => .u64,
        usize => if (@sizeOf(usize) == 8) .u64 else .u32,
        ?u64 => .opt_u64,
        NonZeroU64 => .nz_u64,
        i32 => .i32,
        i64 => .i64,
        ?i64 => .opt_i64,
        bool => .boolean,
        TimeMs => .time,
        OptTimeMs => .opt_time,
        SourceId => .source,
        std.json.Value => .parsed,
        else => @compileError("unsupported trace_report field type: " ++ @typeName(T)),
    };
}

fn fieldStream(comptime Row: type) []const u8 {
    const info = @typeInfo(Row).@"struct";
    comptime var total: usize = 0;
    inline for (info.field_names) |fname| total += 4 + fname.len;
    comptime var out: [total]u8 = undefined;
    comptime var pos: usize = 0;
    inline for (info.field_names, info.field_types) |fname, ftype| {
        const off: u16 = @intCast(@offsetOf(Row, fname));
        out[pos] = @backingInt(fieldKindFor(ftype));
        out[pos + 1] = @truncate(off);
        out[pos + 2] = @truncate(off >> 8);
        out[pos + 3] = @intCast(fname.len);
        @memcpy(out[pos + 4 ..][0..fname.len], fname);
        pos += 4 + fname.len;
    }
    const final = out;
    return &final;
}

/// Joins `prefix` and `suffix` into `buf` without allocating.
fn joinKey(buf: []u8, prefix: []const u8, suffix: []const u8) []const u8 {
    std.debug.assert(prefix.len + suffix.len <= buf.len);
    @memcpy(buf[0..prefix.len], prefix);
    @memcpy(buf[prefix.len..][0..suffix.len], suffix);
    return buf[0 .. prefix.len + suffix.len];
}

/// Writes trace records, one JSON object per line. `begin` starts a record
/// with its `type`, the field helpers add typed fields, and `end` finishes
/// the line. Every string goes through `text` or `masked`, which make it valid
/// UTF-8, because `std.json.Stringify` writes a byte slice that is not valid
/// UTF-8 as an array of numbers instead of a string.
const Records = struct {
    out: *std.Io.Writer,
    arena: std.mem.Allocator,
    json: std.json.Stringify,
    count: usize = 0,
    /// The saved crash report that this trace includes, set by `writeLastCrash`.
    included_crash: ?IncludedCrash = null,
    /// A `/trace` job's cancel flag, which a long part checks as it goes, so exit does not wait for it.
    cancel: ?*const std.atomic.Value(bool) = null,

    /// error.Canceled once the job that writes these records was cancelled.
    fn stopIfCancelled(self: *const Records) error{Canceled}!void {
        const flag = self.cancel orelse return;
        if (flag.load(.acquire)) return error.Canceled;
    }

    fn init(out: *std.Io.Writer, arena: std.mem.Allocator) Records {
        return .{ .out = out, .arena = arena, .json = .{ .writer = out } };
    }

    noinline fn begin(self: *Records, record_type: []const u8) !void {
        self.json = .{ .writer = self.out };
        try self.json.beginObject();
        try self.json.objectField("type");
        try self.json.write(record_type);
    }

    noinline fn end(self: *Records) !void {
        try self.json.endObject();
        try self.out.writeByte('\n');
        self.count += 1;
    }

    /// Starts an object written on its own, as the value in a place that a
    /// snapshot left for it. `endObject` ends it.
    noinline fn beginValue(self: *Records) !void {
        self.json = .{ .writer = self.out };
        try self.json.beginObject();
    }

    /// The bytes written so far, which is where the next byte goes: the
    /// report's writer keeps every byte (`std.Io.Writer.Allocating`).
    fn offset(self: *const Records) usize {
        return self.out.end;
    }

    noinline fn beginObject(self: *Records, name: []const u8) !void {
        try self.json.objectField(name);
        try self.json.beginObject();
    }

    noinline fn endObject(self: *Records) !void {
        try self.json.endObject();
    }

    noinline fn beginArray(self: *Records, name: []const u8) !void {
        try self.json.objectField(name);
        try self.json.beginArray();
    }

    noinline fn endArray(self: *Records) !void {
        try self.json.endArray();
    }

    /// Starts an object inside an array.
    noinline fn beginItem(self: *Records) !void {
        try self.json.beginObject();
    }

    noinline fn endItem(self: *Records) !void {
        try self.json.endObject();
    }

    /// A string inside an array.
    noinline fn itemText(self: *Records, value: []const u8) !void {
        try self.json.write(try validUtf8(self.arena, value));
    }

    noinline fn text(self: *Records, name: []const u8, value: []const u8) !void {
        try self.json.objectField(name);
        try self.json.write(try validUtf8(self.arena, value));
    }

    /// Text with obvious secrets replaced by `[redacted]`.
    noinline fn masked(self: *Records, name: []const u8, value: []const u8) !void {
        try self.text(name, try text_utils.maskSecretsCutShort(self.arena, value));
    }

    /// Text that is left out when it is empty.
    noinline fn optionalText(self: *Records, name: []const u8, value: []const u8) !void {
        if (value.len > 0) try self.text(name, value);
    }

    /// Masked text that is left out when it is empty.
    noinline fn optionalMasked(self: *Records, name: []const u8, value: []const u8) !void {
        if (value.len > 0) try self.masked(name, value);
    }

    /// A tool payload masked as `maskToolText` masks it.
    noinline fn maskedTool(self: *Records, name: []const u8, value: []const u8) !void {
        try self.text(name, try maskToolText(self.arena, value));
    }

    /// A masked tool payload that is left out when it is empty.
    noinline fn optionalMaskedTool(self: *Records, name: []const u8, value: []const u8) !void {
        if (value.len > 0) try self.maskedTool(name, value);
    }

    noinline fn uint(self: *Records, name: []const u8, value: u64) !void {
        try self.json.objectField(name);
        try self.json.write(value);
    }

    noinline fn int(self: *Records, name: []const u8, value: i64) !void {
        try self.json.objectField(name);
        try self.json.write(value);
    }

    inline fn number(self: *Records, name: []const u8, value: anytype) !void {
        // Text goes through `text`, which makes it valid UTF-8.
        const T = @TypeOf(value);
        const info = @typeInfo(T);
        comptime std.debug.assert(info == .int or info == .comptime_int);
        if (info == .comptime_int) {
            if (value < 0) return self.int(name, @as(i64, value));
            return self.uint(name, @as(u64, value));
        }
        if (info.int.signedness == .signed) return self.int(name, @intCast(value));
        return self.uint(name, @intCast(value));
    }

    /// A value that is already parsed JSON, written under `name` with the same
    /// fields and values.
    noinline fn parsedValue(self: *Records, name: []const u8, value: std.json.Value) !void {
        try self.json.objectField(name);
        try self.json.write(value);
    }

    noinline fn boolean(self: *Records, name: []const u8, value: bool) !void {
        try self.json.objectField(name);
        try self.json.write(value);
    }

    /// A time as `<name>` (ISO 8601 UTC) and `<name>_ms`; nothing when it is
    /// unknown or outside the years 1970 to 9999. A time can come from a file
    /// on disk, such as the last-shutdown report, so it is checked here.
    noinline fn time(self: *Records, name: []const u8, ms: i64) !void {
        // ISO 8601 writes a year past 9999 with more than four digits, and
        // `formatUtc` overflows on a year past 65535.
        if (ms <= 0 or ms > local_time.max_timestamp_ms) return;
        var buf: [40]u8 = undefined;
        try self.text(name, try formatUtc(&buf, ms));
        var key_buf: [64]u8 = undefined;
        try self.int(joinKey(&key_buf, name, "_ms"), ms);
    }

    /// Writes the source of a call: the parent agent or a subagent.
    noinline fn source(self: *Records, subagent_id: u64) !void {
        if (subagent_id == 0) return self.text("source", "parent");
        try self.text("source", "subagent");
        try self.uint("subagent_id", subagent_id);
    }

    /// Adds records that a `Buffer` collected.
    noinline fn appendBuffer(self: *Records, buffer: *Buffer) !void {
        try self.out.writeAll(buffer.bytes.written());
        self.count += buffer.records.count;
    }

    noinline fn emitDescs(self: *Records, stream: []const u8, base: [*]const u8) !void {
        var pos: usize = 0;
        while (pos < stream.len) {
            const kind: FieldKind = @fromBackingInt(@intCast(stream[pos]));
            const off: usize = @as(usize, stream[pos + 1]) | (@as(usize, stream[pos + 2]) << 8);
            const nlen: usize = stream[pos + 3];
            const n = stream[pos + 4 ..][0..nlen];
            pos += 4 + nlen;
            const p = base + off;
            switch (kind) {
                .text => try self.text(n, @as(*align(1) const []const u8, @ptrCast(p)).*),
                .maybe_text => if (@as(*align(1) const ?[]const u8, @ptrCast(p)).*) |v| try self.text(n, v),
                .opt_text => try self.optionalText(n, @as(*align(1) const OptText, @ptrCast(p)).v),
                .masked => try self.masked(n, @as(*align(1) const Masked, @ptrCast(p)).v),
                .maybe_masked => if (@as(*align(1) const MaybeMasked, @ptrCast(p)).v) |v| try self.masked(n, v),
                .opt_masked => try self.optionalMasked(n, @as(*align(1) const OptMasked, @ptrCast(p)).v),
                .masked_tool => try self.maskedTool(n, @as(*align(1) const MaskedTool, @ptrCast(p)).v),
                .opt_masked_tool => try self.optionalMaskedTool(n, @as(*align(1) const OptMaskedTool, @ptrCast(p)).v),
                .u8 => try self.uint(n, @as(*align(1) const u8, @ptrCast(p)).*),
                .u16 => try self.uint(n, @as(*align(1) const u16, @ptrCast(p)).*),
                .u32 => try self.uint(n, @as(*align(1) const u32, @ptrCast(p)).*),
                .u64 => try self.uint(n, @as(*align(1) const u64, @ptrCast(p)).*),
                .opt_u64 => if (@as(*align(1) const ?u64, @ptrCast(p)).*) |v| try self.uint(n, v),
                .nz_u64 => {
                    const v = @as(*align(1) const NonZeroU64, @ptrCast(p)).v;
                    if (v != 0) try self.uint(n, v);
                },
                .i32 => try self.int(n, @as(*align(1) const i32, @ptrCast(p)).*),
                .i64 => try self.int(n, @as(*align(1) const i64, @ptrCast(p)).*),
                .opt_i64 => if (@as(*align(1) const ?i64, @ptrCast(p)).*) |v| try self.int(n, v),
                .boolean => try self.boolean(n, @as(*align(1) const bool, @ptrCast(p)).*),
                .time => try self.time(n, @as(*align(1) const TimeMs, @ptrCast(p)).v),
                .opt_time => if (@as(*align(1) const OptTimeMs, @ptrCast(p)).v) |v| try self.time(n, v),
                .source => try self.source(@as(*align(1) const SourceId, @ptrCast(p)).v),
                .parsed => try self.parsedValue(n, @as(*align(1) const std.json.Value, @ptrCast(p)).*),
            }
        }
    }

    noinline fn emitRecord(self: *Records, record_type: []const u8, stream: []const u8, base: [*]const u8) !void {
        try self.begin(record_type);
        try self.emitDescs(stream, base);
        try self.end();
    }

    noinline fn emitObject(self: *Records, name: []const u8, stream: []const u8, base: [*]const u8) !void {
        try self.beginObject(name);
        try self.emitDescs(stream, base);
        try self.endObject();
    }

    noinline fn emitItem(self: *Records, stream: []const u8, base: [*]const u8) !void {
        try self.beginItem();
        try self.emitDescs(stream, base);
        try self.endItem();
    }

    noinline fn emitProblem(self: *Records, kind: []const u8, stream: []const u8, base: [*]const u8) !void {
        try beginProblem(self, kind);
        try self.emitDescs(stream, base);
        try self.end();
    }

    inline fn writeFields(self: *Records, row: anytype) !void {
        return self.emitDescs(comptime fieldStream(@TypeOf(row)), @ptrCast(&row));
    }

    inline fn writeRecord(self: *Records, record_type: []const u8, row: anytype) !void {
        return self.emitRecord(record_type, comptime fieldStream(@TypeOf(row)), @ptrCast(&row));
    }

    inline fn writeObject(self: *Records, name: []const u8, row: anytype) !void {
        return self.emitObject(name, comptime fieldStream(@TypeOf(row)), @ptrCast(&row));
    }

    inline fn writeItem(self: *Records, row: anytype) !void {
        return self.emitItem(comptime fieldStream(@TypeOf(row)), @ptrCast(&row));
    }

    inline fn writeProblem(self: *Records, kind: []const u8, row: anytype) !void {
        return self.emitProblem(kind, comptime fieldStream(@TypeOf(row)), @ptrCast(&row));
    }
};

/// Records collected before the summary record that counts them.
const Buffer = struct {
    bytes: std.Io.Writer.Allocating,
    records: Records,

    fn create(arena: std.mem.Allocator) !*Buffer {
        const buffer = try arena.create(Buffer);
        buffer.bytes = .init(arena);
        buffer.records = .init(&buffer.bytes.writer, arena);
        return buffer;
    }
};

fn validUtf8(arena: std.mem.Allocator, value: []const u8) ![]const u8 {
    if (std.unicode.utf8ValidateSlice(value)) return value;
    return text_utils.dupeValidUtf8(arena, value);
}

const formatUtc = local_time.formatUtc;

/// `ms` as a UTC clock time to the minute, such as `2026-11-18 01:42 UTC`. The
/// time must be one that `formatUtc` accepts, so check it first.
pub fn formatUtcMinute(buf: []u8, ms: i64) ![]const u8 {
    var iso_buf: [40]u8 = undefined;
    const iso = try formatUtc(&iso_buf, ms);
    return std.mem.print(buf, "{s} {s} UTC", .{ iso[0..10], iso[11..16] });
}

/// A saved crash report that a trace includes. A report is included only when it
/// has a time, so the time is always here.
pub const IncludedCrash = struct {
    /// When the crash was saved, in Unix milliseconds.
    at_ms: i64,
};

/// A trace, and the saved crash report that it includes, if any.
pub const BuiltTrace = struct {
    /// The trace's JSON Lines bytes. The caller owns them.
    bytes: []u8,
    /// The crash report that the trace includes as `last_crash`, or null.
    crash: ?IncludedCrash,
};

/// A part of a trace that reads a file or starts a child process, which a
/// snapshot leaves out and `fill` writes.
pub const Part = enum {
    /// The `process` object, whose `memory` comes from `ps`.
    process,
    /// The `last_shutdown` record, from the saved shutdown report.
    last_shutdown,
    /// The `last_crash` record, from the saved crash report, which can be 16 MB.
    last_crash,
    /// The `git` record.
    git,
    /// The `settings` records, from `settings.json` and `.vouy.json`.
    settings,
    /// The `shell` record, whose login shell comes from the user database.
    shell,
    /// The `trace_log` record, from the trace log's tail.
    trace_log,
};

/// A trace as the terminal's thread writes it, from what vouy holds in memory,
/// with reads that never wait and no file read (`RULES.md` R2.1). It leaves a
/// hole for each `Part`, which `finish` fills off that thread; a crash report
/// fills them without a child process. `fill` also writes the `end` record,
/// since a part can write any number of records.
pub const Snapshot = struct {
    /// The report with a hole for each part, and no `end` record. Owned.
    bytes: []u8,
    /// The holes, in the order they come in `bytes`.
    holes: [max_holes]Hole = undefined,
    hole_count: usize = 0,
    /// How many records `bytes` holds.
    records: usize = 0,
    /// The workspace that git runs in and the settings come from. Owned.
    workspace_root: []u8,
    /// The home folder the saved reports are under, or null when it is not
    /// known, which reads them as missing. Owned.
    home: ?[]u8 = null,
    /// The trace log that the trace includes the tail of, or null. Owned.
    trace_log_path: ?[]u8 = null,
    /// The shell snapshot's state, for the `shell` record. It holds no pointer
    /// into the shell snapshot.
    shell_view: shell_snapshot.TraceView = .{ .state = "empty", .dirty = false },
    /// The time every age check in the trace uses.
    now_ms: i64 = 0,

    pub const Span = struct { start: usize, end: usize };
    pub const Hole = struct { part: Part, at: Span };
    const max_holes = @typeInfo(Part).@"enum".field_names.len;

    fn holesInOrder(self: *const Snapshot) []const Hole {
        return self.holes[0..self.hole_count];
    }

    /// The span of the hole for `part`, or null when it has none.
    pub fn holeOf(self: *const Snapshot, part: Part) ?Span {
        for (self.holesInOrder()) |hole| if (hole.part == part) return hole.at;
        return null;
    }

    pub fn deinit(self: *Snapshot, alloc: std.mem.Allocator) void {
        alloc.free(self.bytes);
        alloc.free(self.workspace_root);
        if (self.home) |home| alloc.free(home);
        if (self.trace_log_path) |path| alloc.free(path);
        self.* = undefined;
    }

    /// A snapshot of `bytes` with no parts to add, for a test whose `finish`
    /// is a fake.
    pub fn initForTest(alloc: std.mem.Allocator, bytes: []const u8) !Snapshot {
        if (comptime !builtin.is_test) @compileError("initForTest is test-only");
        const owned = try alloc.dupe(u8, bytes);
        errdefer alloc.free(owned);
        return .{ .bytes = owned, .workspace_root = try alloc.dupe(u8, "") };
    }
};

/// Takes `/trace`'s snapshot of `app` on the terminal's thread. Every read
/// is one that never waits: a busy lock or a saved login vouy has not read yet
/// is written as unavailable. `alloc` owns the snapshot.
pub fn snapshot(alloc: std.mem.Allocator, app: anytype) !Snapshot {
    return takeSnapshot(alloc, app, null);
}

/// The finished trace: `taken` with its files read and `ps` and git run now,
/// for a `/trace` job off the terminal's thread. Returns error.Canceled once
/// `cancel` is set: before each part, or while git runs, which the cancel
/// ends. The caller owns the bytes.
pub fn finish(alloc: std.mem.Allocator, taken: *const Snapshot, cancel: *std.atomic.Value(bool)) !BuiltTrace {
    return fill(alloc, taken, .{ .run_children = cancel });
}

/// How `fill` writes the parts a snapshot leaves out.
const Fill = union(enum) {
    /// Runs `ps` and git, as `/trace` does, unless the flag says the job was
    /// cancelled.
    run_children: *std.atomic.Value(bool),
    /// Runs no child process, as a crash report does: it saves while the
    /// terminal is still raw, and is written before the terminal is released.
    crash_report,
};

/// `taken` with each part in its hole and the `end` record. The caller owns
/// the bytes.
fn fill(alloc: std.mem.Allocator, taken: *const Snapshot, how: Fill) !BuiltTrace {
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    var records = Records.init(&out.writer, arena_state.allocator());
    records.cancel = switch (how) {
        .run_children => |cancel| cancel,
        .crash_report => null,
    };
    var copied: usize = 0;
    for (taken.holesInOrder()) |hole| {
        try out.writer.writeAll(taken.bytes[copied..hole.at.start]);
        try stopIfCancelled(how);
        try writePart(&records, taken, hole.part, how);
        copied = hole.at.end;
    }
    try out.writer.writeAll(taken.bytes[copied..]);
    records.count += taken.records;
    try writeEnd(&records);
    return .{ .bytes = try out.toOwnedSlice(), .crash = records.included_crash };
}

/// Writes `part`, which reads a file or starts a child process, into its hole.
fn writePart(r: *Records, taken: *const Snapshot, part: Part, how: Fill) !void {
    switch (part) {
        .process => try writeProcess(r, how),
        .last_shutdown => try writeLastShutdownRead(r, app_lifecycle.readLastShutdownReportIn(r.arena, taken.home)),
        .last_crash => try writeLastCrashRead(r, readLastCrashReportIn(r.arena, taken.home), taken.now_ms),
        .git => try writeGit(r, taken.workspace_root, how),
        .settings => try writeSettings(r, taken.home, taken.workspace_root),
        .shell => try writeShell(r, &taken.shell_view, shell_resolver.configuredLoginShellInto(try r.arena.alloc(u8, std.Io.Dir.max_path_bytes))),
        .trace_log => if (taken.trace_log_path) |path| try writeTraceLog(r, path),
    }
}

/// error.Canceled once a cancelled `/trace` job would start a child process.
fn stopIfCancelled(how: Fill) error{Canceled}!void {
    switch (how) {
        .run_children => |cancel| if (cancel.load(.acquire)) return error.Canceled,
        .crash_report => {},
    }
}

/// Returns the trace as JSONL bytes that the caller owns. With `fatal`, the
/// report is a crash report, which also holds a `fatal_error` record right
/// after the header, naming the error that ended the session.
fn buildCrashReport(app: anytype, fatal: anyerror) !BuiltTrace {
    var taken = try takeSnapshot(app.alloc, app, fatal);
    defer taken.deinit(app.alloc);
    return fill(app.alloc, &taken, .crash_report);
}

/// The snapshot `snapshot` takes, and with `fatal` the one a crash report
/// takes. `alloc` owns it.
fn takeSnapshot(alloc: std.mem.Allocator, app: anytype, fatal: ?anyerror) !Snapshot {
    const App = @TypeOf(app.*);
    // Read once, so every age check in this trace uses the same time.
    const now_ms = io_mod.milliTimestamp();
    var arena_state = std.heap.ArenaAllocator.init(alloc);
    defer arena_state.deinit();
    const arena = arena_state.allocator();

    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    var records = Records.init(&out.writer, arena);
    const r = &records;

    const agent = agents.screenAgentOf(app);
    // Only the UI loop thread writes the history; workers read copies, so this read needs no lock.
    const history = agent.session.agent.history.items;
    const permission_view = app_permission_runtime.Runtime(App).viewOf(app, agent);
    const permission_grants = try grantsForReport(app, agent, arena);
    // Taken once, so the failed calls and the shell record agree.
    const shell_view = try arena.create(shell_snapshot.TraceView);
    shell_view.* = shell_snapshot.processOwner().traceView();
    // Read once, so the problems and the runtime context say the same of each server and of its login.
    const mcp = if (comptime @hasDecl(App, "mcpHostStatusesForReport")) try mcpStatusesForReport(app, arena) else null;
    var holes: Holes = .{ .records = r };

    try writeHeader(r, App.app_version, io_mod.milliTimestamp());
    if (fatal) |err| try writeFatalError(r, err);
    try writeSummary(r, app, permissions.permissionModeLabel(permission_view.mode));
    holes.addSpan(.process, try writeCurrentState(r, app));
    try writeProblems(r, app, mcp);
    holes.add(.last_shutdown);
    // A crash report never embeds an older crash report, so the file cannot grow on each crash.
    if (fatal == null) holes.add(.last_crash);
    try writeCompaction(r);
    try writeInterruptedTurn(r, history);
    try writeSessionTitle(r, app);
    try writeSubagents(r, app, if (fatal == null) .read_when_free else .skip);
    try writeNetwork(r);
    try writeModelCatalog(r, app);
    try writeSignIn(r);
    try writeToolCalls(r, history, shell_view);
    try writePermissions(r, permission_grants);
    try writeAutoReviews(r);
    holes.add(.git);
    holes.add(.settings);
    try writeSkills(r, app);
    try writeRuntimeContext(r, mcp);
    try writeMcpSignIns(r, app);
    holes.add(.shell);
    // Prepared first: masking the transcript collects the secrets the visible rows need.
    const notebook = &app.shell.notebook;
    const command_lines = try commandLines(arena, notebook);
    var secrets: text_utils.SecretValues = .{};
    // One budget and one set of drop logs for the whole trace, shared by the
    // transcript and the visible rows.
    var masking: PieceMasking = .{};
    const transcript = try prepareTranscript(r, notebook.entries.items, &command_lines, &secrets, &masking);
    try writeRendererState(r, app, &secrets, &masking);
    try writeRendererEvents(r);
    try writeTranscript(r, transcript);
    const trace_log_path: ?[]u8 = if (traceLogPath()) |path| try alloc.dupe(u8, path) else null;
    errdefer if (trace_log_path) |path| alloc.free(path);
    if (trace_log_path != null) holes.add(.trace_log);
    const workspace_root = try alloc.dupe(u8, app.workspace_root);
    errdefer alloc.free(workspace_root);
    const home: ?[]u8 = if (io_mod.homeDir()) |dir| try alloc.dupe(u8, dir) else null;
    errdefer if (home) |dir| alloc.free(dir);
    var taken: Snapshot = .{
        .bytes = try out.toOwnedSlice(),
        .hole_count = holes.count,
        .records = r.count,
        .workspace_root = workspace_root,
        .home = home,
        .trace_log_path = trace_log_path,
        .shell_view = shell_view.*,
        .now_ms = now_ms,
    };
    taken.holes = holes.list;
    return taken;
}

/// The holes a snapshot leaves, as `takeSnapshot` writes them in order.
const Holes = struct {
    records: *Records,
    list: [Snapshot.max_holes]Snapshot.Hole = undefined,
    count: usize = 0,

    /// A hole for whole records, where the next record would start.
    fn add(self: *Holes, part: Part) void {
        const at = self.records.offset();
        self.addSpan(part, .{ .start = at, .end = at });
    }

    /// A hole that replaces `at`, such as the `null` the `process` object takes.
    fn addSpan(self: *Holes, part: Part, at: Snapshot.Span) void {
        self.list[self.count] = .{ .part = part, .at = at };
        self.count += 1;
    }
};

/// The trace log path a report names: only a path that a trace actually opened.
/// A refused path is never reported, even when `VOUY_TRACE_LOG` names it.
fn traceLogPath() ?[]const u8 {
    return debug_trace.activeLogPath();
}

fn writeHeader(r: *Records, vouy_version: []const u8, now_ms: i64) !void {
    try r.writeRecord("vouy_trace", .{
        .format_version = u64Val(format_version),
        .vouy_version = vouy_version,
        .git_commit = textVal(build_options.git_commit),
        .update_channel = textVal(build_options.update_channel),
        .written_at = timeMs(now_ms),
        .notice = textVal(notice_text),
    });
}

/// The `fatal_error` record: the name of the error that ended the session and
/// the same plain words vouy shows for it.
fn writeFatalError(r: *Records, err: anyerror) !void {
    var words: [128]u8 = undefined;
    try r.writeRecord("fatal_error", .{
        .@"error" = @errorName(err),
        .message = types.plainErrorText(@errorName(err), &words),
        .at = timeMs(io_mod.milliTimestamp()),
    });
}

fn writeEnd(r: *Records) !void {
    try r.writeRecord("end", .{ .records = r.count });
}

fn buildModeName() []const u8 {
    return switch (builtin.optimize) {
        .debug => "Debug",
        .safe => "ReleaseSafe",
        .fast => "ReleaseFast",
        .small => "ReleaseSmall",
    };
}

fn writeSummary(r: *Records, app: anytype, permission_mode: []const u8) !void {
    try r.writeRecord("summary", .{
        .os = textVal(@tagName(builtin.target.os.tag)),
        .arch = textVal(@tagName(builtin.target.cpu.arch)),
        .build = buildModeName(),
        .model = provider_runtime.model(app),
        .fast_mode = app.fast_mode,
        .permission_mode = permission_mode,
        .workspace = app.workspace_root,
    });
}

/// The worker's state for the report, read only while the worker lock is
/// free, so a trace never waits on a worker (`RULES.md` R2.1, R2.3). Null
/// means the state is unavailable.
fn workerStateForReport(worker: *worker_runtime.WorkerRuntime, alloc: std.mem.Allocator) ?worker_runtime.StateSnapshot {
    return worker.trySnapshotState(alloc) catch null;
}

/// The worker's pending questions for the report, read the same way.
fn pendingQuestionsForReport(worker: *worker_runtime.WorkerRuntime, alloc: std.mem.Allocator) ?worker_runtime.PendingQuestionBatchSnapshot {
    return worker.trySnapshotPendingQuestionBatch(alloc) catch null;
}

/// Writes the `worker` and `pending_questions` objects of `current_state`. A
/// report whose worker lock is busy writes `worker` as unavailable and leaves
/// the questions out.
fn writeWorkerState(r: *Records, worker: *worker_runtime.WorkerRuntime) !void {
    if (workerStateForReport(worker, r.arena)) |state| {
        defer state.deinit(r.arena);
        try r.writeObject("worker", .{
            .processing = state.processing,
            .queued = state.queued_count,
            .cancel_requested = state.cancel_requested,
            .pending_permission = maybeMasked(if (state.pending_permission_request) |req| req.label else null),
        });
    } else {
        try r.writeObject("worker", .{ .status = textVal("unavailable") });
    }
    if (pendingQuestionsForReport(worker, r.arena)) |questions| {
        defer questions.deinit(r.arena);
        try r.beginObject("pending_questions");
        try r.number("count", questions.entries.len);
        try r.beginArray("questions");
        for (questions.entries[0..@min(questions.entries.len, pending_items_shown)]) |entry| {
            try r.writeItem(.{
                .question = maskedVal(entry.question),
                .options = entry.options.len,
            });
        }
        try r.endArray();
        try r.endObject();
    }
}

/// Writes `current_state` with a `null` in place of its `process` object,
/// and returns where that `null` is, for `fill`.
noinline fn writeCurrentState(r: *Records, app: anytype) !Snapshot.Span {
    const App = @TypeOf(app.*);
    const agent = agents.screenAgentOf(app);
    try r.begin("current_state");
    if (comptime agents.hasAgentField(App, "session_persistence")) {
        const Sessions = app_session_runtime.Runtime(App);
        if (Sessions.activeSessionId(agent)) |id| try r.text("session_id", id);
        if (try Sessions.activeSessionDisplayPath(agent, r.arena)) |dir| try r.text("session_dir", dir);
    }
    if (comptime @hasField(App, "agent_step_limit")) try r.number("agent_step_limit", app.agent_step_limit);
    if (comptime agents.hasAgentField(App, "effort")) try r.text("effort", agent.effort.label());
    if (comptime agents.hasAgentField(App, "total_input_tokens") and agents.hasAgentField(App, "total_output_tokens")) {
        try r.number("input_tokens", agents.loadTotal(&agent.total_input_tokens));
        try r.number("output_tokens", agents.loadTotal(&agent.total_output_tokens));
    }
    if (comptime agents.hasAgentField(App, "total_web_search_requests")) {
        try r.number("web_search_requests", agents.loadTotal(&agent.total_web_search_requests));
    }
    try writeAuthState(r, app);
    try r.json.objectField("process");
    try r.json.write(null);
    const process_end = r.offset();
    const process_at: Snapshot.Span = .{ .start = process_end - "null".len, .end = process_end };
    if (comptime agents.hasAgentField(App, "worker")) try writeWorkerState(r, &agent.worker);
    if (comptime agents.hasAgentField(App, "pending_images")) {
        const images = agent.pending_images.items;
        if (images.len > 0) {
            try r.beginObject("pending_images");
            try r.number("count", images.len);
            try r.beginArray("images");
            for (images[0..@min(images.len, pending_items_shown)]) |image| {
                try r.writeItem(.{
                    .media_type = image.media_type,
                    .path = maskedVal(image.path),
                });
            }
            try r.endArray();
            try r.endObject();
        }
    }
    if (comptime @hasField(App, "context_enabled") and agents.hasAgentField(App, "context_snapshot")) {
        const context_bytes = agent.context_snapshot.modelVisibleBytes();
        try r.writeObject("project_context", .{
            .enabled = app.context_enabled,
            .loaded = context_bytes.len > 0,
            .bytes = context_bytes.len,
        });
    }
    try r.boolean("vouy_trace", envTruthy("VOUY_TRACE"));
    if (traceLogPath()) |path| try r.masked("trace_log", path);
    if (comptime agents.hasAgentField(App, "stream")) {
        const stream = &agent.stream;
        try r.writeObject("stream", .{
            .active = stream.active,
            .chunks = stream.chunks,
            .reads = stream.read_count,
            .lists = stream.list_count,
            .writes = stream.write_count,
            .edits = stream.edit_count,
            .commands = stream.command_count,
            .subagents = stream.subagent_count,
            .last_activity = maybeText(if (stream.last_activity_kind) |kind| @tagName(kind) else null),
        });
    }
    try r.writeObject("terminal", .{
        .cols = app.shell.layout.cols,
        .rows = app.shell.layout.rows,
    });
    try r.writeObject("metrics", .{
        .ansi_bytes = app.metrics.ansi_bytes,
        .full_redraws = app.metrics.full_redraws,
        .debounced_resizes = app.metrics.debounced_resizes,
        .footer_updates = app.metrics.footer_line_updates,
        .stream_chunks = app.metrics.stream_chunks,
    });
    try r.end();
    return process_at;
}

fn envTruthy(name: []const u8) bool {
    const raw = io_mod.getenv(name) orelse return false;
    const trimmed = std.mem.trim(u8, raw, " \t\r\n");
    return std.ascii.eqlIgnoreCase(trimmed, "1") or
        std.ascii.eqlIgnoreCase(trimmed, "true") or
        std.ascii.eqlIgnoreCase(trimmed, "yes") or
        std.ascii.eqlIgnoreCase(trimmed, "on");
}

/// Writes the `auth` object of `current_state`.
fn writeAuthState(r: *Records, app: anytype) !void {
    const App = @TypeOf(app.*);
    if (comptime !@hasField(App, "auth")) return;
    const auth_view = app.auth.view();
    try r.writeObject("auth", .{
        .source = auth_view.activeSourceLabel(),
        .refreshable = auth_view.refreshable,
        .gateway_team = auth_view.gatewayTeamStatus().label(),
    });
}

/// Writes the `process` object on its own, for the place a snapshot left in
/// `current_state`. A crash report runs no `ps` and records the memory as
/// unavailable, the object with a `status` that `/trace` gives a section it
/// cannot read.
fn writeProcess(r: *Records, how: Fill) !void {
    const pid = std.c.getpid();
    try r.beginValue();
    try r.number("pid", pid);
    if (countOpenFileDescriptors()) |fd_count| try r.number("open_fds", fd_count);
    if (how == .crash_report) {
        try r.writeObject("memory", .{ .status = textVal("unavailable") });
    } else if (processMemorySnapshot(r.arena, pid) catch null) |ps_output| {
        try writeProcessMemory(r, ps_output);
    }
    try r.endObject();
}

/// Writes `ps -o pid,ppid,rss,vsz,etime,stat` output as `memory`, or as
/// `memory_lines` when it has another shape.
fn writeProcessMemory(r: *Records, ps_output: []const u8) !void {
    const trimmed = std.mem.trim(u8, ps_output, " \t\r\n");
    if (trimmed.len == 0) return;
    if (parsePsMemory(trimmed)) |memory| {
        try r.writeObject("memory", memory);
        return;
    }
    try r.beginArray("memory_lines");
    var lines = std.mem.splitScalar(u8, trimmed, '\n');
    while (lines.next()) |line| try r.itemText(std.mem.trimEnd(u8, line, " \t\r"));
    try r.endArray();
}

const PsMemory = struct {
    pid: i64,
    ppid: i64,
    rss_kib: u64,
    vsz_kib: u64,
    elapsed: []const u8,
    stat: []const u8,
};

fn parsePsMemory(text: []const u8) ?PsMemory {
    var lines = std.mem.splitScalar(u8, text, '\n');
    const header = lines.next() orelse return null;
    const values = lines.next() orelse return null;
    if (lines.next() != null) return null;
    var names = std.mem.tokenizeAny(u8, header, " \t\r");
    for ([_][]const u8{ "PID", "PPID", "RSS", "VSZ", "ELAPSED", "STAT" }) |expected| {
        const name = names.next() orelse return null;
        if (!std.mem.eql(u8, name, expected)) return null;
    }
    if (names.next() != null) return null;
    var fields = std.mem.tokenizeAny(u8, values, " \t\r");
    const memory: PsMemory = .{
        .pid = std.fmt.parseInt(i64, fields.next() orelse return null, 10) catch return null,
        .ppid = std.fmt.parseInt(i64, fields.next() orelse return null, 10) catch return null,
        .rss_kib = std.fmt.parseInt(u64, fields.next() orelse return null, 10) catch return null,
        .vsz_kib = std.fmt.parseInt(u64, fields.next() orelse return null, 10) catch return null,
        .elapsed = fields.next() orelse return null,
        .stat = fields.next() orelse return null,
    };
    if (fields.next() != null) return null;
    return memory;
}

fn countOpenFileDescriptors() ?usize {
    const fd_dir = switch (builtin.target.os.tag) {
        .linux => "/proc/self/fd",
        .macos => "/dev/fd",
        else => return null,
    };
    var dir = std.Io.Dir.openDirAbsolute(io_mod.getIo(), fd_dir, .{ .iterate = true }) catch return null;
    defer dir.close(io_mod.getIo());

    var count: usize = 0;
    var it = dir.iterate();
    while (it.next(io_mod.getIo()) catch return null) |entry| {
        if (std.mem.eql(u8, entry.name, ".") or std.mem.eql(u8, entry.name, "..")) continue;
        count += 1;
    }
    return count;
}

/// How long a `/trace` job waits for `ps`, so exit, which awaits the job,
/// waits for it at most this long.
const ps_budget_ms: u32 = 2_000;

fn processMemorySnapshot(alloc: std.mem.Allocator, pid: std.c.pid_t) ![]u8 {
    const pid_text = try alloc.print("{d}", .{pid});
    defer alloc.free(pid_text);
    const result = try process_group.runChild(alloc, io_mod.getIo(), .{
        .argv = &.{ "ps", "-o", "pid,ppid,rss,vsz,etime,stat", "-p", pid_text },
        .timeout = .{ .duration = .{ .raw = .fromMilliseconds(ps_budget_ms), .clock = .awake } },
    });
    defer alloc.free(result.stderr);
    if (result.term != .exited or result.term.exited != 0) {
        alloc.free(result.stdout);
        return error.ProcessSnapshotFailed;
    }
    return result.stdout;
}

/// Writes the `problems` record and a `problem` record for each problem.
/// `mcp` is the MCP servers' statuses the report read once (`mcpStatusesForReport`), or null with no MCP host.
noinline fn writeProblems(r: *Records, app: anytype, mcp: anytype) !void {
    const later = try Buffer.create(r.arena);
    const p = &later.records;
    try writeActiveTurnProblem(p, app);
    try writeInterruptedTurnProblem(p, agents.screenAgentOf(app).session.agent.history.items);
    try writeSessionTitleProblem(p, app);
    try writeNetworkProblems(p);
    try writeOsErrorProblems(p);
    try writeToolProblems(p);
    try writeCompactionProblems(p);
    try writeMcpHostProblems(p, app, mcp);
    try writeModelCatalogProblems(p);
    try writeSignInProblems(p);
    try writeOutputLimitProblems(p);

    try r.writeRecord("problems", .{ .count = p.count });
    try r.appendBuffer(later);
}

noinline fn beginProblem(p: *Records, kind: []const u8) !void {
    try p.begin("problem");
    try p.text("kind", kind);
}

/// A report whose worker lock is busy says so, in place of the active turn.
fn writeWorkerUnavailableProblem(p: *Records) !void {
    try p.writeProblem("worker_unavailable", .{ .reason = textVal("lock_busy") });
}

fn writeActiveTurnProblem(p: *Records, app: anytype) !void {
    const agent = agents.screenAgentOf(app);
    const state = workerStateForReport(&agent.worker, p.arena) orelse {
        try writeWorkerUnavailableProblem(p);
        return;
    };
    defer state.deinit(p.arena);
    if (!state.processing and !agent.stream.active) return;
    try p.writeProblem("active_turn", .{
        .processing = state.processing,
        .stream_active = agent.stream.active,
        .queued = state.queued_count,
    });
}

fn writeInterruptedTurnProblem(p: *Records, history: []const types.HistoryTurn) !void {
    const entry = lastInterruptedTurn(history) orelse return;
    try p.writeProblem("interrupted_turn", .{
        .in_flight_tool = maybeText(if (entry.tool_call) |call| traceToolDisplayName(call.name) else null),
        .completed_tools = entry.completed_tool_names.len,
    });
}

fn writeSessionTitleProblem(p: *Records, app: anytype) !void {
    const App = @TypeOf(app.*);
    if (comptime !agents.hasAgentField(App, "session_persistence")) return;
    const Persistence = @TypeOf(agents.screenAgentOf(app).session_persistence);
    if (comptime !@hasField(Persistence, "title_generation")) return;
    const TitleGeneration = @TypeOf(agents.screenAgentOf(app).session_persistence.title_generation);
    if (comptime !@hasField(TitleGeneration, "last")) return;
    const last = &agents.screenAgentOf(app).session_persistence.title_generation.last;
    if (last.status != .failed and last.status != .dropped) return;
    try p.writeProblem("session_title", .{
        .status = @tagName(last.status),
        .reason = maybeText(if (last.reason) |reason| @tagName(reason) else null),
        .detail = optText(last.detail),
    });
}

/// The newest failed calls. They come from the kept failures, not the
/// window, so later successful calls never remove them.
fn writeNetworkProblems(p: *Records) !void {
    const calls = try p.arena.alloc(diagnostics.NetworkCall, diagnostics.failed_network_call_capacity);
    const count = diagnostics.snapshotFailedNetworkCalls(calls);
    var reported: usize = 0;
    var index = count;
    while (index > 0 and reported < network_problems_shown) {
        index -= 1;
        const call = &calls[index];
        reported += 1;
        try beginProblem(p, "network_call");
        try p.beginObject("call");
        try writeNetworkCallFields(p, call);
        try p.endObject();
        try p.end();
    }
}

/// The newest OS errors behind network calls that failed as `Unexpected`.
fn writeOsErrorProblems(p: *Records) !void {
    if (comptime !diagnostics.os_errors_kept) return;
    var notes: [diagnostics.os_error_capacity]diagnostics.OsError = undefined;
    const count = diagnostics.snapshotOsErrors(&notes);
    var index = count;
    while (index > count -| os_error_problems_shown) {
        index -= 1;
        try beginProblem(p, "os_error");
        try writeOsErrorFields(p, notes[index]);
        try p.end();
    }
}

noinline fn writeOsErrorFields(r: *Records, note: diagnostics.OsError) !void {
    try r.writeFields(.{
        .at = timeMs(note.at_ms),
        .call = @tagName(note.call),
        .errno = nzU64(note.errno),
        .errno_name = maybeText(if (note.errnoName()) |name| try r.arena.print("E{s}", .{name}) else null),
    });
}

/// The newest failed calls come from the kept failures, not the window, so
/// later successful calls never remove them.
fn writeToolProblems(p: *Records) !void {
    const calls = try p.arena.alloc(diagnostics.FailedToolCall, diagnostics.failed_tool_call_capacity);
    const count = diagnostics.snapshotFailedToolCalls(calls);
    var index = count;
    while (index > count -| tool_problems_shown) {
        index -= 1;
        try beginProblem(p, "tool_call");
        try p.beginObject("call");
        try writeFailedToolCallFields(p, &calls[index]);
        try p.endObject();
        try p.end();
    }
}

/// The newest failed compaction events, from the kept failures rather than
/// the window, so later events never remove them.
fn writeCompactionProblems(p: *Records) !void {
    const events = try p.arena.alloc(diagnostics.CompactionEvent, diagnostics.failed_compaction_event_capacity);
    const count = diagnostics.snapshotFailedCompactionEvents(events);
    var reported: usize = 0;
    var index = count;
    while (index > 0 and reported < compaction_problems_shown) {
        index -= 1;
        const event = &events[index];
        reported += 1;
        try p.writeProblem("compaction", .{
            .event = event.name(),
            .turn_id = nzU64(event.turn_id),
            .detail = maybeText(if (event.detail_len > 0) try neutralized(p.arena, event.detail()) else null),
        });
    }
}

/// The MCP servers' statuses for the report, or null with no MCP host, and
/// whether vouy had read the saved logins. It does not wait for that read,
/// which can wait on the Keychain (`RULES.md` R2.1, R2.3). Until it ends,
/// every server reads as signed out, so the report says the logins were not
/// read and states no server's login.
fn mcpStatusesForReport(app: anytype, alloc: std.mem.Allocator) @TypeOf(app.mcpHostStatusesForReport(alloc)) {
    if (comptime builtin.is_test) mcp_report_reads_for_test += 1;
    return app.mcpHostStatusesForReport(alloc);
}

/// Test-only: how many times a report read the MCP servers' statuses. Only the terminal's thread reads them.
pub var mcp_report_reads_for_test: if (builtin.is_test) usize else void = if (builtin.is_test) 0 else {};

/// The MCP servers that need someone to act: down, retrying, missing a
/// variable, or, once vouy read the saved logins, waiting for a login.
fn writeMcpHostProblems(p: *Records, app: anytype, mcp: anytype) !void {
    if (comptime @TypeOf(mcp) == @TypeOf(null)) return;
    const report = mcp orelse return;
    for (report.statuses) |s| {
        const issue: McpIssue = switch (s.state) {
            .failed => .failed,
            .retrying => .retrying,
            .missing_env => .missing_env,
            .invalid_env => .invalid_env,
            else => if (report.saved_logins_read and s.needs_login) .needs_login else continue,
        };
        try p.writeProblem("mcp_server", .{
            .issue = @tagName(issue),
            .name = s.name,
            .variable = s.missing,
            .@"error" = maybeMasked(s.last_error),
            .reason = if (issue == .needs_login) try signInReason(p.arena, app, s) else null,
        });
    }
}

const McpIssue = enum { failed, retrying, missing_env, invalid_env, needs_login };

/// Why server `s` needs a login, as the newest sign-in event says it, else
/// as its status says it, such as a reason another vouy's record of a drop
/// gave a new process; null when neither knows.
fn signInReason(arena: std.mem.Allocator, app: anytype, s: anytype) !?[]const u8 {
    if (comptime @hasDecl(@TypeOf(app.*), "mcpHostSignInEvents")) {
        const snap = try app.mcpHostSignInEvents(arena);
        if (snap.latestWhy(s.name)) |event| return event.reason.name();
    }
    if (comptime !@hasField(@TypeOf(s), "reason")) return null;
    return if (s.reason.kind == .none) null else @tagName(s.reason.kind);
}

/// Failed model-catalog loads, capability lookup misses, and image gate
/// rejections, so an unverifiable capability is never reported as no problem.
/// They come from the kept failures, so later catalog events never remove
/// them.
fn writeModelCatalogProblems(p: *Records) !void {
    var events: [diagnostics.failed_model_catalog_event_capacity]diagnostics.ModelCatalogEvent = undefined;
    const count = diagnostics.snapshotFailedModelCatalogEvents(&events);
    var reported: usize = 0;
    var index = count;
    while (index > 0 and reported < model_catalog_problems_shown) {
        index -= 1;
        const event = &events[index];
        reported += 1;
        try p.writeProblem("model_catalog", .{
            .event = event.name(),
            .detail = optText(event.detail()),
        });
    }
}

/// The newest failed sign-in events: a refresh, an issuer request, or an
/// `auth.lock` wait that failed, or a prompt that waits for a sign-in. They
/// come from the kept failures, so later sign-in events never remove them.
fn writeSignInProblems(p: *Records) !void {
    var events: [diagnostics.failed_sign_in_event_capacity]diagnostics.SignInEvent = undefined;
    const count = diagnostics.snapshotFailedSignInEvents(&events);
    var index = count;
    while (index > count -| sign_in_problems_shown) {
        index -= 1;
        const event = &events[index];
        try p.writeProblem("sign_in", .{
            .at = timeMs(event.timestamp_ms),
            .event = event.name(),
            .detail = optText(event.detail()),
        });
    }
}

/// The newest replies cut off at their output limit while they called tools.
/// The provider answered each with a success, so the network problems never
/// list them.
fn writeOutputLimitProblems(p: *Records) !void {
    var stops: [diagnostics.output_limit_stop_capacity]diagnostics.OutputLimitStop = undefined;
    const count = diagnostics.snapshotOutputLimitStops(&stops);
    var index = count;
    while (index > count -| output_limit_problems_shown) {
        index -= 1;
        const stop = &stops[index];
        try p.writeProblem("output_limit", .{
            .action = @tagName(stop.action),
            .model = stop.model(),
            .subagent_id = nzU64(stop.subagent_id),
            .turn_id = stop.turn_id,
            .step_id = stop.step_id,
            .max_output_tokens = optU64(if (stop.outputLimit()) |v| @as(u64, v) else null),
            .output_tokens = optU64(if (stop.outputTokens()) |v| @as(u64, v) else null),
            .raised_to = optU64(if (stop.raisedTo()) |v| @as(u64, v) else null),
            .complete_tool_calls = stop.complete_calls,
            .cut_tool_calls = stop.cut_calls,
            .cut_tool = maybeText(if (stop.cutTool()) |tool| traceToolDisplayName(tool) else null),
            .in_a_row = stop.in_a_row,
        });
    }
}

/// Writes the last-shutdown section for a read of the saved report. A report
/// that cannot be read as a regular file is `unreadable`.
fn writeLastShutdownRead(r: *Records, read: io_mod.FileRead) !void {
    switch (read) {
        .bytes => |bytes| try writeLastShutdown(r, bytes),
        .missing, .too_large => try writeLastShutdown(r, null),
        .unreadable => {
            try r.begin("last_shutdown");
            try r.text("status", "unreadable");
            try r.end();
        },
    }
}

/// `contents` is the saved last-shutdown report, or null when there is none.
fn writeLastShutdown(r: *Records, contents: ?[]const u8) !void {
    try r.begin("last_shutdown");
    const report = contents orelse {
        try r.text("status", "none");
        return r.end();
    };
    const parsed = std.json.parseFromSliceLeaky(std.json.Value, r.arena, report, .{}) catch {
        try r.text("status", "unreadable");
        return r.end();
    };
    if (parsed != .object) {
        try r.text("status", "unreadable");
        return r.end();
    }
    const root = parsed.object;
    try r.text("status", "recorded");
    if (root.get("total_ms")) |value| if (value == .integer) try r.number("total_ms", value.integer);
    if (root.get("recorded_at_ms")) |value| if (value == .integer) try r.time("recorded_at", value.integer);
    if (root.get("stages")) |stages| if (stages == .array) {
        try r.beginArray("stages");
        for (stages.array.items) |stage| {
            if (stage != .object) continue;
            try r.beginItem();
            if (stage.object.get("name")) |name| if (name == .string) try r.text("name", name.string);
            if (stage.object.get("step_ms")) |step| if (step == .integer) try r.number("step_ms", step.integer);
            try r.endItem();
        }
        try r.endArray();
    };
    try r.end();
}

/// The most bytes of the saved crash report that `readLastCrashReport` reads.
/// A longer file reads as `too_large`.
const last_crash_max_bytes = 16 * 1024 * 1024;

/// The crash report that `writeCrashReport` saved under `home`, read for the
/// /trace report. The bytes are allocated in `alloc`. A home folder that is
/// not known reads as missing.
fn readLastCrashReportIn(alloc: std.mem.Allocator, home_dir: ?[]const u8) io_mod.FileRead {
    const home = home_dir orelse return .missing;
    const path = profile_paths.lastCrashReportPath(alloc, home) catch return .unreadable;
    defer alloc.free(path);
    return readLastCrashReportAt(alloc, path);
}

/// Reads the crash report at `path`, as `readLastCrashReport` does.
fn readLastCrashReportAt(alloc: std.mem.Allocator, path: []const u8) io_mod.FileRead {
    return io_mod.readRegularFile(alloc, path, last_crash_max_bytes);
}

/// Writes the last-crash section for a read of the saved report. A report that
/// cannot be read as a regular file is `unreadable`; one over the cap is
/// `too_large`; a missing one is `none`.
fn writeLastCrashRead(r: *Records, read: io_mod.FileRead, now_ms: i64) !void {
    switch (read) {
        .bytes => |bytes| try writeLastCrash(r, bytes, now_ms),
        .missing => try writeLastCrash(r, null, now_ms),
        .too_large => try writeLastCrashStatus(r, "too_large"),
        .unreadable => try writeLastCrashStatus(r, "unreadable"),
    }
}

/// `contents` is the saved crash report, or null when there is none. Its
/// first two lines must be the `vouy_trace` header and the `fatal_error` record.
/// Every JSON object line is then embedded as a `last_crash_record`; other
/// lines are counted as skipped.
fn writeLastCrash(r: *Records, contents: ?[]const u8, now_ms: i64) !void {
    const report = contents orelse return writeLastCrashStatus(r, "none");
    var objects: std.ArrayList(std.json.Value) = .empty;
    var skipped: usize = 0;
    var position: usize = 0;
    var header: ?std.json.Value = null;
    var fatal: ?std.json.Value = null;
    var lines = std.mem.splitScalar(u8, report, '\n');
    while (lines.next()) |raw| {
        const line = std.mem.trim(u8, raw, " \t\r");
        if (line.len == 0) continue;
        position += 1;
        // A report can be 16 MB, so a cancelled job stops while it reads one.
        if (position % crash_lines_per_cancel_check == 0) try r.stopIfCancelled();
        const object = try parseObjectLine(r.arena, line);
        if (position == 1) header = object;
        if (position == 2) fatal = object;
        if (object) |value| {
            try objects.append(r.arena, value);
        } else {
            skipped += 1;
        }
    }
    const head = recordOfType(header, "vouy_trace") orelse return writeLastCrashStatus(r, "unreadable");
    const crash = recordOfType(fatal, "fatal_error") orelse return writeLastCrashStatus(r, "unreadable");
    const crash_at_ms = crashTimeMs(crash);
    const known_at_ms = knownTime(crash_at_ms);
    const check = checkCrashReport(crash_at_ms, now_ms);
    if (check != .current) {
        // The report stays on disk, but `/trace` shows only its status and time.
        try r.begin("last_crash");
        try r.text("status", @tagName(check));
        if (known_at_ms) |ms| try r.time("at", ms);
        return r.end();
    }
    if (known_at_ms) |ms| r.included_crash = .{ .at_ms = ms };
    try r.begin("last_crash");
    try r.text("status", "recorded");
    try textField(r, "error", crash, "error");
    try maskedTextField(r, "message", crash, "message");
    try textField(r, "pc_offset", crash, "pc_offset");
    if (known_at_ms) |ms| try r.time("at", ms);
    try textField(r, "vouy_version", head, "vouy_version");
    try textField(r, "git_commit", head, "git_commit");
    try r.number("records", objects.items.len);
    try r.number("skipped", skipped);
    try r.end();
    for (objects.items, 1..) |object, index| {
        if (index % crash_lines_per_cancel_check == 0) try r.stopIfCancelled();
        try r.begin("last_crash_record");
        try r.parsedValue("record", try shownRecord(r.arena, object));
        try r.end();
    }
}

/// How many lines of a saved crash report a cancelled `/trace` job reads or writes before it stops.
const crash_lines_per_cancel_check = 256;

fn writeLastCrashStatus(r: *Records, status: []const u8) !void {
    try r.begin("last_crash");
    try r.text("status", status);
    try r.end();
}

/// How old a crash can be and still be shown in `/trace`: 24 hours.
const crash_report_max_age_ms: i64 = 24 * 60 * 60 * 1000;
/// How far a crash time may be ahead of the clock, for clock skew: 5 minutes.
const crash_report_max_skew_ms: i64 = 5 * 60 * 1000;

/// Whether `/trace` shows a saved crash report, and if not, the `status` that
/// it shows in its place.
const CrashReportCheck = enum {
    /// Shown: the crash is at most `crash_report_max_age_ms` old, and at most
    /// `crash_report_max_skew_ms` ahead of the clock.
    current,
    /// The crash was more than `crash_report_max_age_ms` before now.
    stale,
    /// The crash time is more than `crash_report_max_skew_ms` after now.
    future,
    /// The report has no usable time.
    undated,
};

/// The one place that decides which saved crash reports `/trace` shows. Times
/// outside the years 1970 to 9999 count as no time.
fn checkCrashReport(crash_at_ms: ?i64, now_ms: i64) CrashReportCheck {
    const at_ms = knownTime(crash_at_ms) orelse return .undated;
    if (at_ms > now_ms + crash_report_max_skew_ms) return .future;
    if (at_ms < now_ms - crash_report_max_age_ms) return .stale;
    return .current;
}

/// The time of a saved crash: the `fatal_error` line's `at_ms`. Null when the key
/// is missing or its value is not a whole number. Both writers set `at` and
/// `at_ms` together, so a report without `at_ms` has no time.
fn crashTimeMs(crash: std.json.ObjectMap) ?i64 {
    const value = crash.get("at_ms") orelse return null;
    return if (value == .integer) value.integer else null;
}

/// `ms` when `formatUtc` can write it, or null when it is unknown or outside
/// the years 1970 to 9999.
fn knownTime(ms: ?i64) ?i64 {
    const value = ms orelse return null;
    if (value <= 0 or value > local_time.max_timestamp_ms) return null;
    return value;
}

/// Writes `object[key]` as the text field `name`, with obvious secrets masked.
fn maskedTextField(r: *Records, name: []const u8, object: std.json.ObjectMap, key: []const u8) !void {
    if (object.get(key)) |value| if (value == .string) try r.masked(name, value.string);
}

/// The record as `/trace` shows it. The message of a `fatal_error` record is
/// masked as the `last_crash` message is. The change is made on a copy, so the
/// parsed record is not changed.
fn shownRecord(arena: std.mem.Allocator, object: std.json.Value) !std.json.Value {
    const crash = recordOfType(object, "fatal_error") orelse return object;
    const message = crash.get("message") orelse return object;
    if (message != .string) return object;
    var copy = try crash.clone(arena);
    try copy.put(arena, "message", .{ .string = try text_utils.maskSecretsCutShort(arena, message.string) });
    return .{ .object = copy };
}

/// The line's JSON object, or null when the line is not one. Running out of
/// memory is the only error.
fn parseObjectLine(arena: std.mem.Allocator, line: []const u8) !?std.json.Value {
    const value = std.json.parseFromSliceLeaky(std.json.Value, arena, line, .{}) catch |err| switch (err) {
        error.OutOfMemory => return err,
        else => return null,
    };
    return if (value == .object) value else null;
}

/// The object of `value` when it is a record of `record_type`, else null.
fn recordOfType(value: ?std.json.Value, record_type: []const u8) ?std.json.ObjectMap {
    const found = value orelse return null;
    if (found != .object) return null;
    const kind = found.object.get("type") orelse return null;
    if (kind != .string or !std.mem.eql(u8, kind.string, record_type)) return null;
    return found.object;
}

/// Writes `object[key]` as the text field `name` when it is a string.
fn textField(r: *Records, name: []const u8, object: std.json.ObjectMap, key: []const u8) !void {
    if (object.get(key)) |value| if (value == .string) try r.text(name, value.string);
}

/// The always-on compaction decisions and failures, so a shared trace
/// explains what compaction did even when VOUY_TRACE was off.
fn writeCompaction(r: *Records) !void {
    const events = try r.arena.alloc(diagnostics.CompactionEvent, diagnostics.compaction_ring_capacity);
    const count = diagnostics.snapshotCompactionEvents(events);
    const kept = try r.arena.alloc(diagnostics.CompactionEvent, diagnostics.failed_compaction_event_capacity);
    const kept_count = diagnostics.snapshotFailedCompactionEvents(kept);
    var failed: usize = 0;
    for (events[0..count]) |*event| {
        if (event.failed) failed += 1;
    }
    try r.writeRecord("compaction", .{
        .retained = count,
        .failed = failed,
        .overwritten_before = if (count > 0) events[0].sequence -| 1 else @as(u64, 0),
        .kept_failures = kept_count,
        // Read after the snapshot, so it is never less than `kept_failures`.
        .session_failures = diagnostics.compactionFailureCount(),
    });
    for (events[0..count]) |*event| {
        try r.begin("compaction_event");
        try writeCompactionEventFields(r, event);
        try r.end();
    }
    for (kept[0..kept_count]) |*event| {
        try r.begin("failed_compaction_event");
        try writeCompactionEventFields(r, event);
        try r.end();
    }
}

noinline fn writeCompactionEventFields(r: *Records, event: *const diagnostics.CompactionEvent) !void {
    // A detail holds internal counters and names, and for a failed
    // summary request the provider's error text, which was masked when
    // it was recorded (src/core/compactor/trace.zig).
    try r.writeFields(.{
        .at = timeMs(event.timestamp_ms),
        .sequence = event.sequence,
        .event = event.name(),
        .turn_id = nzU64(event.turn_id),
        .step_id = nzU64(event.step_id),
        .subagent_id = nzU64(event.subagent_id),
        .failed = event.failed,
        .detail = maybeText(if (event.detail_len > 0) try neutralized(r.arena, event.detail()) else null),
        .truncated = event.truncated,
    });
}

fn lastInterruptedTurn(items: []const types.HistoryTurn) ?types.InterruptedHistoryTurn {
    if (items.len == 0) return null;
    return switch (items[items.len - 1]) {
        .interrupted => |entry| entry,
        else => null,
    };
}

fn writeInterruptedTurn(r: *Records, history: []const types.HistoryTurn) !void {
    const entry = lastInterruptedTurn(history) orelse return;
    try r.begin("interrupted_turn");
    if (entry.tool_call) |call| {
        try r.text("in_flight_tool", traceToolDisplayName(call.name));
        // A web_fetch call keeps no arguments, as a finished one keeps none.
        if (call.arguments_json.len > 0 and !diagnostics.omitsToolPayloads(call.name)) {
            try r.maskedTool("in_flight_args", call.arguments_json[0..text_utils.secretSafePrefixLen(call.arguments_json, tool_args_max_bytes)]);
            try r.number("in_flight_args_bytes", call.arguments_json.len);
        }
    }
    try r.beginArray("completed_tools");
    for (entry.completed_tool_names) |name| try r.itemText(traceToolDisplayName(name));
    try r.endArray();
    try r.end();
}

/// The retained session title outcome, so a shared trace can explain why a
/// session has no generated title even when VOUY_TRACE was off.
fn writeSessionTitle(r: *Records, app: anytype) !void {
    const App = @TypeOf(app.*);
    if (comptime !agents.hasAgentField(App, "session_persistence")) return;
    const agent = agents.screenAgentOf(app);
    const Persistence = @TypeOf(agent.session_persistence);
    if (comptime !@hasField(Persistence, "title_generation")) return;
    const TitleGeneration = @TypeOf(agent.session_persistence.title_generation);
    if (comptime !@hasField(TitleGeneration, "last")) return;

    try r.begin("session_title");
    if (comptime @hasField(App, "session_title_generation")) try r.boolean("setting", app.session_title_generation);
    if (comptime agents.hasAgentField(App, "session_title")) {
        if (agent.session_title.items.len > 0) try r.masked("title", agent.session_title.items);
    }
    const generation = &agent.session_persistence.title_generation;
    if (generation.task) |task| {
        const elapsed: ?i64 = if (task.started_at_ms > 0) blk: {
            const d = io_mod.milliTimestamp() - task.started_at_ms;
            break :blk if (d >= 0) d else null;
        } else null;
        try r.writeObject("generation", .{
            .status = textVal("running"),
            .session = task.session_id,
            .model = task.model,
            .elapsed_ms = optI64(elapsed),
        });
    } else {
        const last = &generation.last;
        try r.writeObject("generation", .{
            .status = @tagName(last.status),
            .session = optText(last.sessionId()),
            .model = optText(last.model()),
            .reason = maybeText(if (last.reason) |reason| @tagName(reason) else null),
            .detail = optText(last.detail),
            .elapsed_ms = optI64(if (last.elapsed_ms >= 0) @as(i64, last.elapsed_ms) else null),
        });
    }
    try r.end();
}

/// Turns written for one subagent, newest first.
const subagent_turns_shown: usize = 8;
/// Bytes kept of a subagent's masked title, status row, task, and failure
/// reason.
const subagent_text_max_bytes: usize = 400;

/// What the subagent records read.
const SubagentsInput = struct {
    /// The app's subagents, in the order they started.
    rows: []const app_agents_runtime.TraceRow = &.{},
    /// Their hosts' registry entries.
    registry: []const subagent_tool_host.Runtime.TraceChild = &.{},
    /// Set when a host's registry could not be read.
    registry_error: ?anyerror = null,
    /// Whether every host's registry was read.
    registry_read: RegistryResult = .read,
    /// The retained subagent turns, oldest first.
    turns: []const diagnostics.SubagentTurn = &.{},
    turns_total: u64 = 0,
    /// The tool-call window, oldest first.
    calls: []const diagnostics.ToolCallMetric = &.{},
};

/// How a report reads its hosts' subagent registries.
const RegistryRead = enum {
    /// Each one, unless another thread holds its locks (`/trace`).
    read_when_free,
    /// None: a crash report reads no registry, which can be in the middle of
    /// a save while the crash report saves.
    skip,
};

/// What a report wrote of its hosts' registries.
const RegistryResult = enum { read, skipped, busy };

/// Each subagent with what the agent list and its host's registry say of
/// it, and its newest turns, so the `subagent_id` of a tool or network call
/// names one subagent. No read waits: a busy subagent worker reads as
/// unavailable, and so do the registries while another thread holds a host's
/// locks (`RULES.md` R2.1, R2.3).
fn writeSubagents(r: *Records, app: anytype, how: RegistryRead) !void {
    const App = @TypeOf(app.*);
    var input: SubagentsInput = .{};
    if (comptime @hasField(App, "child_agents")) {
        var rows: std.ArrayList(app_agents_runtime.TraceRow) = .empty;
        try app_agents_runtime.Runtime(App).traceRows(app, r.arena, &rows);
        input.rows = rows.items;
        switch (how) {
            .skip => input.registry_read = .skipped,
            .read_when_free => {
                var hosts: std.ArrayList(*subagent_tool_host.Runtime) = .empty;
                var registry: std.ArrayList(subagent_tool_host.Runtime.TraceChild) = .empty;
                for (rows.items) |row| {
                    const host = row.host orelse continue;
                    if (std.mem.findScalar(*subagent_tool_host.Runtime, hosts.items, host) != null) continue;
                    try hosts.append(r.arena, host);
                    const listing = host.tryTraceChildren(r.arena) catch |err| {
                        input.registry_error = err;
                        continue;
                    } orelse {
                        input.registry_read = .busy;
                        continue;
                    };
                    try registry.appendSlice(r.arena, listing);
                }
                input.registry = registry.items;
            },
        }
    }
    const turns = try r.arena.alloc(diagnostics.SubagentTurn, diagnostics.subagent_turn_capacity);
    input.turns = turns[0..diagnostics.snapshotSubagentTurns(turns)];
    input.turns_total = diagnostics.subagentTurnTotal();
    const calls = try r.arena.alloc(diagnostics.ToolCallMetric, diagnostics.tool_call_ring_capacity);
    input.calls = calls[0..diagnostics.snapshotToolCalls(calls)];
    try writeSubagentRecords(r, input);
}

fn writeSubagentRecords(r: *Records, input: SubagentsInput) !void {
    try r.begin("subagents");
    try r.writeFields(.{
        .open = input.rows.len,
        .turns_retained = input.turns.len,
        .turns_total = input.turns_total,
        .registry_error = maybeText(if (input.registry_error) |err| @errorName(err) else null),
    });
    switch (input.registry_read) {
        .read => {},
        .skipped => try r.writeObject("registry", .{
            .status = textVal("skipped"),
            .reason = textVal("crash_report"),
        }),
        .busy => try r.writeObject("registry", .{
            .status = textVal("unavailable"),
            .reason = textVal("lock_busy"),
        }),
    }
    var unmatched = false;
    for (input.calls, 0..) |call, index| {
        if (call.subagent_id == 0 or findSubagentTurn(input.turns, call.subagent_id) != null) continue;
        if (subagentIdSeenBefore(input.calls[0..index], call.subagent_id)) continue;
        if (!unmatched) try r.beginArray("unmatched_subagent_ids");
        unmatched = true;
        try r.json.write(call.subagent_id);
    }
    if (unmatched) try r.endArray();
    try r.end();

    for (input.rows) |row| {
        try r.begin("subagent");
        const child_opt = findTraceChild(input.registry, row.id);
        try r.writeFields(.{
            .open = boolVal(true),
            .name = optText(row.name),
            .session_id = row.id,
            .profile = row.profile,
            .state = row.state,
            .activity = textVal(if (child_opt) |c| (if (c.closing) "closing" else @tagName(c.phase)) else "unknown"),
            .last_outcome = textVal(if (child_opt) |c| (if (c.last_outcome) |o| @tagName(o) else "none") else "unknown"),
        });
        if (child_opt) |child| try writeSubagentText(r, "last_reason", child.last_failure);
        try r.writeFields(.{
            .model = optText(row.model),
            .effort = optText(row.effort),
        });
        try writeSubagentText(r, "title", row.title);
        try writeSubagentText(r, "status", row.status);
        try endSubagentRecord(r, input, row.id);
    }

    // A session with retained turns and no open subagent, such as a closed
    // one, listed once at its newest turn.
    var index = input.turns.len;
    while (index > 0) {
        index -= 1;
        const session_id = input.turns[index].sessionId();
        if (findTraceRow(input.rows, session_id)) continue;
        if (sessionListedAfter(input.turns, index, session_id)) continue;
        try r.begin("subagent");
        try r.writeFields(.{
            .open = boolVal(false),
            .session_id = session_id,
        });
        try endSubagentRecord(r, input, session_id);
    }
}

/// Ends subagent `session_id`'s record with its task, its retained turns,
/// and its calls in the tool-call window, then writes its newest turns,
/// newest first.
fn endSubagentRecord(r: *Records, input: SubagentsInput, session_id: []const u8) !void {
    var retained: usize = 0;
    var index = input.turns.len;
    while (index > 0) {
        index -= 1;
        const turn = &input.turns[index];
        if (!std.mem.eql(u8, turn.sessionId(), session_id)) continue;
        if (retained == 0 and turn.prompt_total_bytes > 0) {
            try r.optionalText("task", try maskedSubagentText(r, turn.prompt()));
            try r.number("task_bytes", turn.prompt_total_bytes);
        }
        retained += 1;
    }
    try r.number("turns_retained", retained);
    if (retained > subagent_turns_shown) try r.number("turns_omitted", retained - subagent_turns_shown);
    var calls: usize = 0;
    var not_succeeded: usize = 0;
    for (input.calls) |call| {
        if (call.subagent_id == 0) continue;
        const turn = findSubagentTurn(input.turns, call.subagent_id) orelse continue;
        if (!std.mem.eql(u8, turn.sessionId(), session_id)) continue;
        calls += 1;
        if (call.outcome != .succeeded) not_succeeded += 1;
    }
    try r.writeObject("tool_calls", .{
        .retained = calls,
        .not_succeeded = not_succeeded,
    });
    try r.end();

    var shown: usize = 0;
    index = input.turns.len;
    while (index > 0 and shown < subagent_turns_shown) {
        index -= 1;
        const turn = &input.turns[index];
        if (!std.mem.eql(u8, turn.sessionId(), session_id)) continue;
        shown += 1;
        try r.writeRecord("subagent_turn", .{
            .session_id = session_id,
            .source = sourceId(turn.subagent_id),
            .outcome = turn.outcome(),
            .model = optText(turn.model()),
            .effort = optText(turn.effort()),
            .started_at = timeMs(turn.started_at_ms),
            .duration_ms = optI64(if (turn.ended_at_ms != 0) @max(turn.ended_at_ms - turn.started_at_ms, 0) else null),
        });
    }
}

/// Writes `value` masked and cut, with `<name>_bytes` when it was cut, or
/// nothing when it is empty.
noinline fn writeSubagentText(r: *Records, name: []const u8, value: []const u8) !void {
    if (value.len == 0) return;
    const masked = try text_utils.maskSecretsCutShort(r.arena, value);
    const kept = text_utils.utf8PrefixByBytes(masked, subagent_text_max_bytes);
    try r.text(name, kept);
    if (kept.len < masked.len) {
        var key_buf: [64]u8 = undefined;
        try r.uint(joinKey(&key_buf, name, "_bytes"), masked.len);
    }
}

/// `value` with secrets masked, cut to `subagent_text_max_bytes` on a UTF-8
/// boundary. Masking comes first, so this cut never splits a secret the mask
/// would have found. A task comes already cut from the turn ring, which keeps
/// no part of a secret its cut splits (`text_utils.secretSafePrefixLen`), so
/// no part of a secret that cut shortened reaches the mask.
fn maskedSubagentText(r: *Records, value: []const u8) ![]const u8 {
    return text_utils.utf8PrefixByBytes(try text_utils.maskSecretsCutShort(r.arena, value), subagent_text_max_bytes);
}

fn findTraceChild(registry: []const subagent_tool_host.Runtime.TraceChild, id: []const u8) ?*const subagent_tool_host.Runtime.TraceChild {
    for (registry) |*child| if (std.mem.eql(u8, child.id, id)) return child;
    return null;
}

fn findTraceRow(rows: []const app_agents_runtime.TraceRow, id: []const u8) bool {
    for (rows) |row| if (std.mem.eql(u8, row.id, id)) return true;
    return false;
}

fn findSubagentTurn(turns: []const diagnostics.SubagentTurn, subagent_id: u64) ?*const diagnostics.SubagentTurn {
    for (turns) |*turn| if (turn.subagent_id == subagent_id) return turn;
    return null;
}

/// Whether a turn newer than `index` ran for `session_id`, so that session
/// is listed already.
fn sessionListedAfter(turns: []const diagnostics.SubagentTurn, index: usize, session_id: []const u8) bool {
    for (turns[index + 1 ..]) |*turn| if (std.mem.eql(u8, turn.sessionId(), session_id)) return true;
    return false;
}

fn subagentIdSeenBefore(calls: []const diagnostics.ToolCallMetric, subagent_id: u64) bool {
    for (calls) |call| if (call.subagent_id == subagent_id) return true;
    return false;
}

noinline fn writeNetworkCallFields(r: *Records, call: *const diagnostics.NetworkCall) !void {
    // Gateway text comes from outside vouy, so it is masked like tool output.
    try r.writeFields(.{
        .at = timeMs(call.started_at_ms),
        .model = call.model(),
        .kind = @tagName(call.kind),
        .provider = optText(call.providerName()),
        .source = sourceId(call.subagent_id),
        .@"error" = optText(call.errorName()),
        .status = nzU64(call.status),
        .duration_ms = call.duration_ms,
        .response_bytes = call.response_bytes,
        .input_tokens = call.input_tokens,
        .output_tokens = call.output_tokens,
        .cache_read_tokens = optU64(if (call.cache_read_tokens) |t| @as(u64, t) else null),
        .cache_write_tokens = optU64(if (call.cache_write_tokens) |t| @as(u64, t) else null),
        .first_output_ms = optU64(if (call.first_output_ms) |ms| @as(u64, ms) else null),
        .web_search_requests = optU64(if (call.is_web_search) @as(u64, call.web_search_requests) else null),
        .stop_reason = optText(call.terminalStopReason()),
        .provider_stop_reason = optText(call.providerStopReason()),
        .turn_id = nzU64(call.turn_id),
        .step_id = nzU64(call.step_id),
        .generation_id = optText(call.generationId()),
        .served_by = optText(call.servedBy()),
        .effort = optText(call.effort()),
        .gateway_error = optMasked(call.gatewayErrorMessage()),
        .gateway_schema = optMasked(call.gatewaySchemaDiagnostic()),
        .request_shape = optMasked(call.gatewayRequestShape()),
    });
}

/// Session-wide totals, the per-turn rollup, and whether the bounded ring
/// still holds every call, so a trace is never read as the whole session
/// when the ring has dropped older calls.
noinline fn writeNetwork(r: *Records) !void {
    const calls = try r.arena.alloc(diagnostics.NetworkCall, diagnostics.network_ring_capacity);
    const count = diagnostics.snapshotNetworkCalls(calls);
    // Before the totals, so `session.errors` is never less than
    // `kept_failures`.
    const kept = try r.arena.alloc(diagnostics.NetworkCall, diagnostics.failed_network_call_capacity);
    const kept_count = diagnostics.snapshotFailedNetworkCalls(kept);
    var ok_count: u64 = 0;
    var error_count: u64 = 0;
    var total_ms: u64 = 0;
    var max_ms: u32 = 0;
    var min_ms: u32 = std.math.maxInt(u32);
    for (calls[0..count]) |*call| {
        if (call.isError()) error_count += 1 else ok_count += 1;
        total_ms += call.duration_ms;
        max_ms = @max(max_ms, call.duration_ms);
        min_ms = @min(min_ms, call.duration_ms);
    }
    const lifetime = diagnostics.networkLifetimeStats();
    var rollups: [diagnostics.network_turn_rollup_capacity]diagnostics.NetworkTurnRollup = undefined;
    const rollup_count = diagnostics.snapshotNetworkTurnRollups(&rollups);
    const complete = count == 0 or lifetime.total_calls <= count;

    try r.begin("network");
    try r.writeFields(.{
        .retained = count,
        .ok = ok_count,
        .errors = error_count,
        .avg_ms = optU64(if (count > 0) total_ms / count else null),
        .min_ms = optU64(if (count > 0) @as(u64, min_ms) else null),
        .max_ms = optU64(if (count > 0) @as(u64, max_ms) else null),
    });
    try r.writeObject("session", .{
        .calls = lifetime.total_calls,
        .ok = lifetime.ok_calls,
        .errors = lifetime.error_calls,
        .total_ms = lifetime.total_duration_ms,
    });
    try r.writeFields(.{
        .complete = complete,
        .oldest_retained_at = optTimeMs(if (!complete) calls[0].started_at_ms else null),
        .turns_retained = rollup_count,
        .turns_evicted = lifetime.evicted_turns,
        .kept_failures = kept_count,
        .os_errors = diagnostics.osErrorCount(),
    });
    try r.end();

    for (rollups[0..rollup_count]) |*rollup| {
        try r.writeRecord("network_turn", .{
            .turn_id = rollup.turn_id,
            .calls = rollup.calls,
            .errors = rollup.error_calls,
            .subagent_calls = rollup.subagent_calls,
            .total_ms = rollup.total_duration_ms,
            .first_started_at = timeMs(rollup.first_started_at_ms),
        });
    }
    for (calls[0..count]) |*call| {
        try r.begin("network_call");
        try writeNetworkCallFields(r, call);
        try r.end();
    }
    for (kept[0..kept_count]) |*call| {
        try r.begin("failed_network_call");
        try writeNetworkCallFields(r, call);
        try r.end();
    }
    if (comptime !diagnostics.os_errors_kept) return;
    var notes: [diagnostics.os_error_capacity]diagnostics.OsError = undefined;
    for (notes[0..diagnostics.snapshotOsErrors(&notes)]) |note| {
        try r.begin("os_error");
        try writeOsErrorFields(r, note);
        try r.end();
    }
}

/// Catalog cache state, the selected model's resolved capabilities, and the
/// always-on catalog events, so a shared trace explains why an image or a
/// capability-dependent feature was rejected.
fn writeModelCatalog(r: *Records, app: anytype) !void {
    const App = @TypeOf(app.*);
    var events: [diagnostics.model_catalog_ring_capacity]diagnostics.ModelCatalogEvent = undefined;
    const count = diagnostics.snapshotModelCatalogEvents(&events);
    const kept = try r.arena.alloc(diagnostics.ModelCatalogEvent, diagnostics.failed_model_catalog_event_capacity);
    const kept_count = diagnostics.snapshotFailedModelCatalogEvents(kept);

    try r.begin("model_catalog");
    if (comptime @hasField(App, "model_cache")) {
        const cache_state = app.model_cache.snapshotForTrace();
        try r.beginObject("cache");
        try r.writeFields(.{
            .state = cache_state.state,
            .entries = cache_state.entries,
            .last_attempt_age_ms = optI64(if (cache_state.last_attempt_age_ms) |age_ms| @max(age_ms, 0) else null),
        });
        if (cache_state.failure_category) |category| {
            try r.writeFields(.{
                .failure = category,
                .retryable = cache_state.failure_retryable,
                .http_status = optU64(if (cache_state.failure_http_status) |status| @as(u64, @backingInt(status)) else null),
                .anonymous_fallback = cache_state.anonymous_fallback,
            });
        }
        try r.endObject();
    }
    if (comptime @hasDecl(App, "resolvedModelCapabilities")) {
        const model = provider_runtime.model(app);
        const capabilities = app.resolvedModelCapabilities(model);
        try r.writeObject("selected_model", .{
            .model = model,
            .image_input = @tagName(capabilities.image_input_support),
            .vision = capabilities.supports_vision,
            .file_input = capabilities.supports_file_input,
            .tool_use = capabilities.supports_tool_use,
            .context_window = optU64(if (capabilities.context_window) |w| @as(u64, w) else null),
        });
    }
    try r.writeFields(.{
        .events = count,
        .kept_failures = kept_count,
        // Read after the cache state, so it is never less than `kept_failures`.
        .session_failures = diagnostics.modelCatalogFailureCount(),
    });
    try r.end();

    for (events[0..count]) |*event| {
        try r.begin("model_catalog_event");
        try writeModelCatalogEventFields(r, event);
        try r.end();
    }
    for (kept[0..kept_count]) |*event| {
        try r.begin("failed_model_catalog_event");
        try writeModelCatalogEventFields(r, event);
        try r.end();
    }
}

/// The always-on sign-in events and the failed ones kept apart from them, so
/// a shared trace shows why a prompt waited for a sign-in without VOUY_TRACE.
fn writeSignIn(r: *Records) !void {
    var events: [diagnostics.sign_in_ring_capacity]diagnostics.SignInEvent = undefined;
    const count = diagnostics.snapshotSignInEvents(&events);
    const kept = try r.arena.alloc(diagnostics.SignInEvent, diagnostics.failed_sign_in_event_capacity);
    const kept_count = diagnostics.snapshotFailedSignInEvents(kept);

    try r.writeRecord("sign_in", .{
        .events = count,
        // Read after the snapshots, so neither is ever less than what they hold.
        .session_events = diagnostics.signInEventCount(),
        .kept_failures = kept_count,
        .session_failures = diagnostics.signInFailureCount(),
    });

    for (events[0..count]) |*event| {
        try r.begin("sign_in_event");
        try writeSignInEventFields(r, event);
        try r.end();
    }
    for (kept[0..kept_count]) |*event| {
        try r.begin("failed_sign_in_event");
        try writeSignInEventFields(r, event);
        try r.end();
    }
}

noinline fn writeTraceEventFields(
    r: *Records,
    timestamp_ms: i64,
    sequence: u64,
    name: []const u8,
    failed: bool,
    detail: []const u8,
    truncated: bool,
) !void {
    try r.writeFields(.{
        .at = timeMs(timestamp_ms),
        .sequence = sequence,
        .event = name,
        .failed = failed,
        .detail = optText(detail),
        .truncated = truncated,
    });
}

fn writeSignInEventFields(r: *Records, event: *const diagnostics.SignInEvent) !void {
    try writeTraceEventFields(r, event.timestamp_ms, event.sequence, event.name(), event.failed, event.detail(), event.truncated);
}

fn writeModelCatalogEventFields(r: *Records, event: *const diagnostics.ModelCatalogEvent) !void {
    try writeTraceEventFields(r, event.timestamp_ms, event.sequence, event.name(), event.failed, event.detail(), event.truncated);
}

fn traceToolDisplayName(tool_name: []const u8) []const u8 {
    return if (tool_presentation.isProviderSearchAlias(tool_name))
        "web_search"
    else
        tool_name;
}

fn isTraceToolTokenByte(byte: u8) bool {
    return std.ascii.isAlphanumeric(byte) or byte == '_';
}

fn providerSearchAliasPrefixLen(token: []const u8) ?usize {
    var end: usize = 1;
    while (end <= token.len) : (end += 1) {
        if (!tool_presentation.isProviderSearchAlias(token[0..end])) continue;
        if (end == token.len or token[end] == '_') return end;
    }
    return null;
}

fn writeTraceTextNeutralized(writer: *std.Io.Writer, text: []const u8) !void {
    var token_start: usize = 0;
    var scan_index: usize = 0;
    var written_through: usize = 0;
    while (scan_index < text.len) {
        if (!isTraceToolTokenByte(text[scan_index])) {
            scan_index += 1;
            continue;
        }
        token_start = scan_index;
        while (scan_index < text.len and isTraceToolTokenByte(text[scan_index])) : (scan_index += 1) {}
        const alias_len = providerSearchAliasPrefixLen(text[token_start..scan_index]) orelse continue;
        try writer.writeAll(text[written_through..token_start]);
        try writer.writeAll("web_search");
        written_through = token_start + alias_len;
    }
    try writer.writeAll(text[written_through..]);
}

/// `text` with internal search tool names written as `web_search`.
fn neutralized(arena: std.mem.Allocator, text: []const u8) ![]const u8 {
    var out: std.Io.Writer.Allocating = .init(arena);
    try writeTraceTextNeutralized(&out.writer, text);
    return out.written();
}

const CallSummary = struct {
    started_at_ms: i64,
    name: []const u8,
    outcome: diagnostics.ToolCallOutcome,
    duration_ms: u32,
    subagent_id: u64,
    call_id: []const u8,
    result: []const u8,
};

fn writeToolCallFields(r: *Records, call: *const diagnostics.ToolCallMetric) !void {
    try writeCallFields(r, .{
        .started_at_ms = call.started_at_ms,
        .name = call.name(),
        .outcome = call.outcome,
        .duration_ms = call.duration_ms,
        .subagent_id = call.subagent_id,
        .call_id = call.callId(),
        .result = call.result(),
    });
}

fn writeFailedToolCallFields(r: *Records, call: *const diagnostics.FailedToolCall) !void {
    try writeCallFields(r, .{
        .started_at_ms = call.started_at_ms,
        .name = call.name(),
        .outcome = call.outcome,
        .duration_ms = call.duration_ms,
        .subagent_id = call.subagent_id,
        .call_id = call.callId(),
        .result = call.result.head(),
    });
}

/// The fields of a window or a kept call. `call.result` is the start of its
/// result, where an MCP refusal names its cause.
noinline fn writeCallFields(r: *Records, call: CallSummary) !void {
    // Why an MCP server refused the call's parameters, so the call doesn't
    // read as a limit or a crash. `invalidParamsCause` masks it.
    const cause: ?[]const u8 = if (call.outcome != .succeeded)
        try mcp_tool_result.invalidParamsCause(r.arena, call.result)
    else
        null;
    // The provider's ID, the `call_id` of the call's session-log records.
    try r.writeFields(.{
        .at = timeMs(call.started_at_ms),
        .name = traceToolDisplayName(call.name),
        .outcome = @tagName(call.outcome),
        .duration_ms = call.duration_ms,
        .source = sourceId(call.subagent_id),
        .cause = cause,
        .call_id = optText(call.call_id),
    });
}

fn writeOutcomeCounts(r: *Records, counts: []const u64) !void {
    try r.beginObject("outcomes");
    for (std.enums.values(diagnostics.ToolCallOutcome)) |outcome| {
        try r.number(@tagName(outcome), counts[@backingInt(outcome)]);
    }
    try r.endObject();
}

const ProviderToolCallSummary = struct {
    call_id: []const u8,
    status: ?types.PersistedToolStatus,
};

fn findPersistedToolResult(
    execution: types.ExecutionMemory,
    call_id: []const u8,
) ?types.PersistedToolResult {
    for (execution.tool_steps) |step| {
        for (step.tool_results) |result| {
            if (std.mem.eql(u8, result.tool_call_id, call_id)) return result;
        }
    }
    return null;
}

fn projectProviderToolCalls(
    history: []const types.HistoryTurn,
    output: []ProviderToolCallSummary,
) usize {
    if (output.len == 0) return 0;

    var count: usize = 0;
    for (history) |turn| {
        const execution: types.ExecutionMemory = switch (turn) {
            .assistant => |entry| entry.execution,
            .interrupted => |entry| entry.execution,
            .compacted_summary => continue,
        };
        for (execution.tool_steps) |step| {
            for (step.tool_calls) |call| {
                if (call.provenance != .provider_executed or
                    !tool_presentation.isProviderSearchAlias(call.name)) continue;
                const summary: ProviderToolCallSummary = .{
                    .call_id = call.id,
                    .status = if (findPersistedToolResult(execution, call.id)) |result|
                        result.status
                    else
                        null,
                };
                if (count < output.len) {
                    output[count] = summary;
                    count += 1;
                } else {
                    @memmove(
                        output[0 .. output.len - 1],
                        output[1..],
                    );
                    output[output.len - 1] = summary;
                }
            }
        }
    }
    return count;
}

fn providerToolStatusLabel(status: ?types.PersistedToolStatus) []const u8 {
    return if (status) |value| switch (value) {
        .success => "ok",
        .failure => "err",
    } else "pending";
}

noinline fn writeToolCalls(
    r: *Records,
    history: []const types.HistoryTurn,
    shell_view: ?*const shell_snapshot.TraceView,
) !void {
    const calls = try r.arena.alloc(diagnostics.ToolCallMetric, diagnostics.tool_call_ring_capacity);
    const count = diagnostics.snapshotToolCalls(calls);
    var provider_calls: [diagnostics.tool_call_ring_capacity]ProviderToolCallSummary = undefined;
    const provider_count = projectProviderToolCalls(history, &provider_calls);
    const failed_buf = try r.arena.alloc(diagnostics.FailedToolCall, diagnostics.failed_tool_call_capacity);
    const failed = failed_buf[0..diagnostics.snapshotFailedToolCalls(failed_buf)];

    var outcome_counts: [std.enums.values(diagnostics.ToolCallOutcome).len]u64 = @splat(0);
    var total_ms: u64 = 0;
    for (calls[0..count]) |*call| {
        outcome_counts[@backingInt(call.outcome)] += 1;
        total_ms += call.duration_ms;
    }
    const lifetime = diagnostics.toolCallLifetimeStats();

    try r.begin("tool_calls");
    try r.number("retained", count);
    try writeOutcomeCounts(r, &outcome_counts);
    try r.number("total_ms", total_ms);
    try r.beginObject("session");
    try r.number("calls", lifetime.total_calls);
    try writeOutcomeCounts(r, &lifetime.outcome_counts);
    try r.number("total_ms", lifetime.total_duration_ms);
    try r.endObject();
    try r.writeFields(.{
        .complete = lifetime.total_calls <= count,
        .web_search_retained = provider_count,
        .failed_retained = failed.len,
        .failed_complete = lifetime.failureCount() <= failed.len,
    });
    try r.end();

    for (calls[0..count]) |*call| {
        try r.begin("tool_call");
        try writeToolCallFields(r, call);
        if (call.outcome != .succeeded and failureIsKept(failed, call)) try r.boolean("failure_kept", true);
        try writeToolPayload(r, "args", call.args(), call.args_len, call.args_total_bytes);
        if (call.outcome == .succeeded) {
            try writeToolResultPreview(r, call.result(), call.result_total_bytes);
        } else {
            try writeToolPayload(r, "result", call.result(), call.result_len, call.result_total_bytes);
        }
        try r.end();
    }
    for (provider_calls[0..provider_count]) |call| {
        try r.begin("web_search_call");
        try r.text("status", providerToolStatusLabel(call.status));
        try r.end();
    }
    for (failed) |*call| try writeFailedToolCall(r, call, shell_view);
}

fn failureIsKept(failed: []const diagnostics.FailedToolCall, call: *const diagnostics.ToolCallMetric) bool {
    if (call.callId().len == 0) return false;
    for (failed) |*kept| {
        if (kept.started_at_ms == call.started_at_ms and std.mem.eql(u8, kept.callId(), call.callId())) return true;
    }
    return false;
}

/// A kept failure, whole up to its head and tail cuts. Unlike the window,
/// later successful calls never push these out.
fn writeFailedToolCall(
    r: *Records,
    call: *const diagnostics.FailedToolCall,
    shell_view: ?*const shell_snapshot.TraceView,
) !void {
    try r.begin("failed_tool_call");
    try writeFailedToolCallFields(r, call);
    try r.optionalText("dir", call.dir());
    // Only a command that read the startup files ran their aliases.
    if (shell_view) |view| {
        if (call.reads_startup_files) try writeRedefinedWordsInCall(r, view, call);
    }
    try writeKeptText(r, "args", &call.args);
    try writeKeptText(r, "result", &call.result);
    try r.end();
}

/// Lists the common commands a failed shell call used that the user's
/// startup files redefine, such as `ls` running eza.
fn writeRedefinedWordsInCall(
    r: *Records,
    view: *const shell_snapshot.TraceView,
    call: *const diagnostics.FailedToolCall,
) !void {
    var wrote = false;
    for (view.redefined()) |*entry| {
        if (!traceTextHasWord(call.args.head(), entry.name) and !traceTextHasWord(call.args.tail(), entry.name)) continue;
        if (!wrote) try r.beginArray("redefined");
        wrote = true;
        try writeRedefinedCommand(r, entry);
    }
    if (wrote) try r.endArray();
}

noinline fn writeRedefinedCommand(r: *Records, entry: *const shell_snapshot.RedefinedCommand) !void {
    try r.writeItem(.{
        .name = entry.name,
        .kind = @tagName(entry.kind),
        .alias_of = maybeMasked(entry.aliasTarget()),
    });
}

/// Whether `word` is a whole word of a tool call's JSON arguments. A JSON
/// escape such as `\n` separates words, as the newline it stands for does.
fn traceTextHasWord(text: []const u8, word: []const u8) bool {
    var index: usize = 0;
    while (index < text.len) {
        if (text[index] == '\\') {
            index += 2;
            continue;
        }
        if (isTraceWordSeparator(text[index])) {
            index += 1;
            continue;
        }
        const start = index;
        while (index < text.len and text[index] != '\\' and !isTraceWordSeparator(text[index])) index += 1;
        if (std.mem.eql(u8, text[start..index], word)) return true;
    }
    return false;
}

fn isTraceWordSeparator(byte: u8) bool {
    return switch (byte) {
        ' ', '\t', '\r', '\n', ';', '|', '&', '(', ')', '<', '>', '\'', '"', '`', '$', '{', '}', '!', ':', ',', '=', '[', ']' => true,
        else => false,
    };
}

/// Writes `<name>` (masked) and `<name>_bytes`, and for a value longer than
/// the kept bytes, `<name>_omitted_bytes` and `<name>_tail` (masked).
noinline fn writeKeptText(r: *Records, name: []const u8, kept: *const diagnostics.KeptText) !void {
    if (kept.total_bytes == 0) return;
    var key_buf: [64]u8 = undefined;
    try r.maskedTool(name, kept.head());
    try r.uint(joinKey(&key_buf, name, "_bytes"), kept.total_bytes);
    if (kept.omittedBytes() == 0) return;
    try r.uint(joinKey(&key_buf, name, "_omitted_bytes"), kept.omittedBytes());
    try r.optionalMaskedTool(joinKey(&key_buf, name, "_tail"), kept.tail());
}

/// Writes `<name>` (masked), `<name>_bytes`, and `<name>_omitted_bytes` when
/// the ring kept only the first `body_len` of `total_bytes`.
noinline fn writeToolPayload(r: *Records, name: []const u8, body: []const u8, body_len: u16, total_bytes: u32) !void {
    if (total_bytes == 0) return;
    // The ring cuts at a byte count; a character it cut in two is left out.
    const kept = if (total_bytes > body_len) withoutCutCharacter(body) else body;
    const masked = try maskToolText(r.arena, std.mem.trim(u8, kept, " \t\r\n"));
    const trimmed = std.mem.trim(u8, masked, " \t\r\n");
    if (trimmed.len == 0) return;
    var key_buf: [64]u8 = undefined;
    try r.text(name, trimmed);
    try r.uint(joinKey(&key_buf, name, "_bytes"), total_bytes);
    if (total_bytes > kept.len) try r.uint(joinKey(&key_buf, name, "_omitted_bytes"), total_bytes - kept.len);
}

/// `text` without a UTF-8 sequence that a cut at its end left incomplete.
fn withoutCutCharacter(text: []const u8) []const u8 {
    var start = text.len;
    var steps: usize = 0;
    while (start > 0 and steps < 4) : (steps += 1) {
        start -= 1;
        const byte = text[start];
        if (byte & 0b1100_0000 == 0b1000_0000) continue;
        const len = std.unicode.utf8ByteSequenceLength(byte) catch return text;
        return if (start + len > text.len) text[0..start] else text;
    }
    return text;
}

/// A tool payload with its secrets masked, also the part of one after a line
/// break, real or JSON-escaped (`trace tool payloads mask a secret that a line
/// break splits`).
fn maskToolText(arena: std.mem.Allocator, text: []const u8) ![]const u8 {
    return text_utils.maskToolSecrets(arena, text);
}

fn writeToolResultPreview(r: *Records, body: []const u8, total_bytes: u32) !void {
    if (total_bytes == 0) return;
    const masked = try maskToolText(r.arena, std.mem.trim(u8, body, " \t\r\n"));
    const trimmed = std.mem.trim(u8, masked, " \t\r\n");
    if (trimmed.len == 0) return;
    try r.text("result_preview", text_utils.utf8PrefixByBytes(firstUsefulPreviewLine(trimmed), result_preview_max_bytes));
    try r.number("result_bytes", total_bytes);
}

fn firstUsefulPreviewLine(text: []const u8) []const u8 {
    var it = std.mem.splitScalar(u8, text, '\n');
    while (it.next()) |line| {
        const trimmed = std.mem.trim(u8, line, " \t\r");
        if (trimmed.len == 0) continue;
        if (std.mem.eql(u8, trimmed, ":")) continue;
        return trimmed;
    }
    return text;
}

/// A copy of `agent`'s session approvals for the report, since a subagent's
/// worker can add one while the report is built. It copies them only while
/// the authority lock is free, so a trace never waits on it (`RULES.md`
/// R2.1, R2.3). Null means they are unavailable.
fn grantsForReport(app: anytype, agent: anytype, arena: std.mem.Allocator) !?[]types.PermissionGrant {
    return app_permission_runtime.Runtime(@TypeOf(app.*)).tryCopyGrants(app, agent, arena);
}

/// Writes the `permissions` record and a `permission_grant` per grant. Null
/// grants, from a report whose authority lock was busy, are written as
/// unavailable.
fn writePermissions(r: *Records, grants: ?[]const types.PermissionGrant) !void {
    const listed = grants orelse {
        return r.writeRecord("permissions", .{
            .status = textVal("unavailable"),
            .reason = textVal("lock_busy"),
        });
    };
    try r.writeRecord("permissions", .{ .grants = listed.len });
    for (listed) |grant| {
        try r.writeRecord("permission_grant", .{
            .tool = traceToolDisplayName(grant.tool_name),
            .target = maskedVal(grant.target_path),
        });
    }
}

fn writeAutoReviews(r: *Records) !void {
    const recent = try r.arena.alloc(diagnostics.AutoReview, diagnostics.auto_review_recent_capacity);
    const held = try r.arena.alloc(diagnostics.AutoReview, diagnostics.auto_review_held_capacity);
    try writeAutoReviewRecords(
        r,
        diagnostics.autoReviewCounts(),
        recent[0..diagnostics.snapshotAutoReviews(recent)],
        held[0..diagnostics.snapshotHeldAutoReviews(held)],
    );
}

fn writeAutoReviewRecords(
    r: *Records,
    counts: diagnostics.AutoReviewCounts,
    recent: []const diagnostics.AutoReview,
    held: []const diagnostics.AutoReview,
) !void {
    const total = counts.reviews + counts.reused;
    try r.begin("auto_reviews");
    try r.writeFields(.{
        .reviews = counts.reviews,
        .reused = counts.reused,
    });
    try r.writeObject("outcomes", .{
        .clear = counts.clear,
        .caution = counts.caution,
        .unavailable = counts.unavailable,
        .held = counts.held,
        .@"error" = counts.@"error",
    });
    // Every review that did not clear, reused holds included, reaches the
    // held ring.
    try r.writeFields(.{
        .held_retained = held.len,
        .held_complete = total - counts.clear <= held.len,
        .recent_retained = recent.len,
        .recent_complete = total <= recent.len,
    });
    try r.end();
    for (held) |*review| {
        try r.begin("held_auto_review");
        try writeAutoReviewFields(r, review);
        try r.end();
    }
    for (recent) |*review| {
        try r.begin("auto_review");
        try writeAutoReviewFields(r, review);
        try r.end();
    }
}

noinline fn writeAutoReviewFields(r: *Records, review: *const diagnostics.AutoReview) !void {
    try r.writeFields(.{
        .at = timeMs(review.at_ms),
        .outcome = @tagName(review.outcome),
        .risk = maybeText(if (review.risk != .none) @tagName(review.risk) else null),
        .reason = optText(review.reason()),
        .tool = traceToolDisplayName(review.toolName()),
        .origin = @tagName(review.origin),
        .reused = review.reused,
        .elapsed_ms = optU64(if (!review.reused) @as(u64, review.elapsed_ms) else null),
    });
    // Each send to the reviewer, so a held review shows each try, how long
    // it took, and what failed it.
    const attempts = review.attempts();
    if (attempts.len > 0) {
        try r.beginArray("attempts");
        for (attempts) |*attempt| {
            try r.writeItem(.{
                .result = @tagName(attempt.result),
                .elapsed_ms = attempt.elapsed_ms,
                .@"error" = optText(attempt.errorName()),
                .http_status = nzU64(attempt.http_status),
            });
        }
        try r.endArray();
    }
    try r.writeFields(.{
        .attempts_omitted = nzU64(review.attempts_omitted),
        .call_id = review.callId(),
        .action_kind = optText(review.actionKind()),
    });
    try writeToolPayload(r, "action", review.action(), review.action_len, review.action_total_bytes);
    try writeToolPayload(r, "rationale", review.rationale(), review.rationale_len, review.rationale_total_bytes);
}

/// Bytes of one git line, setting key or value, skill name, or skill path
/// the trace keeps.
const setup_line_max_bytes: usize = 400;
const git_status_max_lines: usize = 60;
const git_stat_max_lines: usize = 30;
/// How long a `/trace` job waits for git in all, so exit, which awaits the
/// job, waits for it at most this long.
const git_budget_ms: u32 = 3_000;
const settings_shown_max: usize = 200;
const skills_shown_max: usize = 400;

/// `text` with secrets masked, cut to `setup_line_max_bytes` on a UTF-8
/// boundary, and ending in its full size when it was cut.
fn setupLine(arena: std.mem.Allocator, text: []const u8) ![]const u8 {
    const masked = try text_utils.maskSecretsCutShort(arena, text);
    const kept = text_utils.utf8PrefixByBytes(masked, setup_line_max_bytes);
    if (kept.len == masked.len) return masked;
    return arena.print("{s} ... ({d} bytes)", .{ kept, masked.len });
}

fn writeGit(r: *Records, workspace_root: []const u8, how: Fill) !void {
    switch (how) {
        // A crash report runs no git: git may use its whole budget while the
        // terminal is still raw, and the report is written before the terminal
        // is released.
        .crash_report => return r.writeRecord("git", .{
            .status = textVal("skipped"),
            .reason = textVal("crash_report"),
        }),
        .run_children => {},
    }
    // The arena owns the parts.
    const parts = git_context.queryParts(r.arena, workspace_root, git_budget_ms, how.run_children) catch |err| switch (err) {
        error.Canceled => return error.Canceled,
        error.OutOfMemory => return r.writeRecord("git", .{ .@"error" = @errorName(err) }),
    };
    try writeGitParts(r, parts);
}

fn writeGitParts(r: *Records, parts: git_context.Parts) !void {
    try r.begin("git");
    if (parts.refused) |refusal| {
        try r.text("refused", @tagName(refusal));
        return r.end();
    }
    if (parts.timed_out) {
        try r.text("error", "timeout");
        try r.number("timeout_ms", git_budget_ms);
    } else if (parts.signal != null) {
        try r.text("error", "signal");
    }
    if (parts.signal) |signal| try r.number("signal", signal);
    if (parts.unfinished.count() > 0) {
        try r.beginObject("unfinished");
        for (std.enums.values(git_context.Part)) |part| {
            if (parts.unfinished.get(part)) |reason| try r.text(gitPartField(part), @tagName(reason));
        }
        try r.endObject();
    }
    const inside_known = !parts.unfinished.contains(.inside);
    if (inside_known) try r.boolean("repository", parts.in_git_repo);
    if (parts.in_git_repo or !inside_known) {
        if (parts.branch) |branch| try r.text("branch", try setupLine(r.arena, branch));
        try writeGitLines(r, "status", parts.status, git_status_max_lines);
        try writeGitLines(r, "commits", parts.log, git_status_max_lines);
        try writeGitLines(r, "staged", parts.staged, git_stat_max_lines);
        try writeGitLines(r, "unstaged", parts.unstaged, git_stat_max_lines);
    }
    try r.end();
}

/// The `git` record's field for what a git query reports.
fn gitPartField(part: git_context.Part) []const u8 {
    return switch (part) {
        .inside => "repository",
        .branch => "branch",
        .log => "commits",
        .status => "status",
        .staged => "staged",
        .unstaged => "unstaged",
    };
}

/// Writes `<name>`, the first `max_lines` lines git printed, and
/// `<name>_lines_omitted`; nothing when git printed nothing.
noinline fn writeGitLines(r: *Records, name: []const u8, text: ?[]const u8, max_lines: usize) !void {
    const body = text orelse return;
    try r.beginArray(name);
    var lines = std.mem.splitScalar(u8, body, '\n');
    var shown: usize = 0;
    var omitted: usize = 0;
    while (lines.next()) |line| {
        if (shown == max_lines) {
            omitted += 1;
            continue;
        }
        try r.itemText(try setupLine(r.arena, std.mem.trimEnd(u8, line, "\r")));
        shown += 1;
    }
    try r.endArray();
    if (omitted > 0) {
        var key_buf: [64]u8 = undefined;
        try r.uint(joinKey(&key_buf, name, "_lines_omitted"), omitted);
    }
}

/// The settings under `home`, the home the snapshot took on the terminal's thread, so the job's thread does not
/// look up `HOME`. The `VOUY_*` overrides it lists come from `io_mod.getenv`, which reads the environment vouy started
/// with; vouy sets that before any thread starts, and no thread changes it.
fn writeSettings(r: *Records, home: ?[]const u8, workspace_root: []const u8) !void {
    var paths = config_runtime.discoverPathsFromHome(r.arena, home, workspace_root) catch |err| {
        return r.writeRecord("settings", .{ .@"error" = @errorName(err) });
    };
    defer paths.deinit(r.arena);
    try writeSettingsFrom(r, paths, workspace_root);
}

fn writeSettingsFrom(r: *Records, paths: config_runtime.Paths, workspace_root: []const u8) !void {
    var failed_file: ?[]const u8 = null;
    var loaded = cli_config.load(r.arena, paths, workspace_root, .all, &failed_file) catch |err| {
        return r.writeRecord("settings", .{
            .unreadable = failed_file orelse "settings",
            .reason = cli_config.loadFailureReason(err),
        });
    };
    defer loaded.deinit(r.arena);
    try writeSettingRecords(r, loaded.entries.items, loaded.unknown, workspace_root);
}

/// The settings in `vouy config list --show-origin` order, each value as that
/// command prints it.
fn writeSettingRecords(
    r: *Records,
    entries: []const settings_entries.Entry,
    unknown: []const output_contracts.ConfigUnknownSetting,
    workspace_root: []const u8,
) !void {
    const shown = entries[0..@min(entries.len, settings_shown_max)];
    try r.writeRecord("settings", .{
        .set = entries.len,
        .omitted = nzU64(entries.len - shown.len),
        .unknown_keys = unknown.len,
    });
    for (shown) |*entry| {
        const value: output_contracts.ConfigSnapshot = .{
            .entries = entry[0..1],
            .workspace_root = workspace_root,
            .value_only = true,
        };
        try r.writeRecord("setting", .{
            .key = try setupLine(r.arena, entry.key),
            .value = try setupLine(r.arena, std.mem.trimEnd(u8, try value.render(r.arena, .text), "\n")),
            .origin = @tagName(entry.origin),
            .variable = maybeText(if (entry.origin == .env) entry.variable.? else null),
            .file = maybeText(switch (entry.origin) {
                .project => ".vouy.json",
                .global, .workspace => profile_paths.displayText("~/.vouy/settings.json"),
                .env, .default => null,
            }),
            .workspace = maybeText(if (entry.origin == .workspace) workspace_root else null),
        });
    }
    for (unknown) |entry| {
        const key = if (entry.key.parent) |parent| try r.arena.print("{s}.{s}", .{ parent, entry.key.name }) else entry.key.name;
        try r.writeRecord("unknown_setting", .{
            .key = try setupLine(r.arena, key),
            .file = entry.file,
        });
    }
}

fn writeSkills(r: *Records, app: anytype) !void {
    if (comptime !@hasField(@TypeOf(app.*), "skills")) return;
    try writeSkillRecords(r, app.skills.items, app.skills.diagnostics);
}

fn writeSkillRecords(
    r: *Records,
    skills: []const skill_runtime.Skill,
    problems: []const skill_runtime.SkillDiagnostic,
) !void {
    const shown = skills[0..@min(skills.len, skills_shown_max)];
    try r.writeRecord("skills", .{
        .found = skills.len,
        .omitted = nzU64(skills.len - shown.len),
        .load_problems = problems.len,
    });
    for (shown) |skill| {
        try r.writeRecord("skill", .{
            .name = try setupLine(r.arena, skill.name),
            .source = skill_runtime.skillSourceLabel(skill.source),
        });
    }
    for (problems) |problem| {
        try r.writeRecord("skill_problem", .{
            .scope = @tagName(problem.scope),
            .path = try setupLine(r.arena, problem.path),
            .source = skill_runtime.skillSourceLabel(problem.source),
            .cause = @tagName(std.meta.activeTag(problem.cause)),
            .metadata = maybeText(switch (problem.cause) {
                .invalid_metadata => |cause| @tagName(cause),
                else => null,
            }),
        });
    }
}

/// `mcp` as `writeProblems` takes it.
fn writeRuntimeContext(r: *Records, mcp: anytype) !void {
    if (comptime @TypeOf(mcp) == @TypeOf(null)) return writeTerminalContext(r, 0, null);
    const report = mcp orelse return writeTerminalContext(r, 0, null);
    try writeTerminalContext(r, report.statuses.len, if (report.saved_logins_read) "read" else "not_read");
    for (report.statuses) |s| {
        if (report.saved_logins_read) {
            try r.writeRecord("mcp_server", .{
                .name = s.name,
                .state = @tagName(s.state),
                .transport = @tagName(s.transport),
                .tools = s.tools,
                .signed_in = s.signed_in,
                .needs_login = s.needs_login,
                .@"error" = maybeMasked(s.last_error),
            });
        } else {
            // Not known until the saved logins are read.
            try r.writeRecord("mcp_server", .{
                .name = s.name,
                .state = @tagName(s.state),
                .transport = @tagName(s.transport),
                .tools = s.tools,
                .@"error" = maybeMasked(s.last_error),
            });
        }
    }
}

/// The `runtime_context` record: the terminal, the MCP server count, and
/// `mcp_saved_logins`, left out with no MCP host.
fn writeTerminalContext(r: *Records, mcp_servers: usize, saved_logins: ?[]const u8) !void {
    try r.writeRecord("runtime_context", .{
        .term = io_mod.getenv("TERM"),
        .term_program = io_mod.getenv("TERM_PROGRAM"),
        .lang = io_mod.getenv("LANG"),
        .tmux = io_mod.getenv("TMUX") != null,
        .cmux = io_mod.getenv("CMUX_WORKSPACE_ID") != null,
        .mcp_servers = u64Val(mcp_servers),
        .mcp_saved_logins = saved_logins,
    });
}

/// The `mcp_sign_ins` record and its events: how this process's MCP sign-ins
/// ended, from a ring that is kept whether or not `VOUY_TRACE` is on.
fn writeMcpSignIns(r: *Records, app: anytype) !void {
    if (comptime !@hasDecl(@TypeOf(app.*), "mcpHostSignInEvents")) return;
    const snap = try app.mcpHostSignInEvents(r.arena);
    try r.writeRecord("mcp_sign_ins", .{
        .retained = snap.events.len,
        .dropped = snap.dropped,
        .capacity = snap.capacity,
    });
    for (snap.events) |*event| {
        try r.writeRecord("mcp_sign_in_event", .{
            .at = timeMs(event.at_ms),
            .sequence = event.sequence,
            .server = event.server(),
            .kind = @tagName(event.kind),
            .reason = event.reason.name(),
        });
    }
}

/// How a `user` profile shell command starts, by the snapshot's state.
const ShellStart = enum { snapshot_replay, recapture, full_startup, capturing, not_started };

/// The `shell` record: how vouy starts the agent's shell commands and what the
/// user's startup files change in them, so a report can tell a shell setup
/// from a bug.
fn writeShell(r: *Records, view: *const shell_snapshot.TraceView, configured: ?[]const u8) !void {
    try r.begin("shell");
    if (configured) |path| try r.text("login_shell", path);
    const is_ready = std.mem.eql(u8, view.state, "ready");
    const is_failed = std.mem.eql(u8, view.state, "failed");
    if (shellCommandLines(r.arena, configured)) |commands| {
        try r.text("runs", commands.path);
        const start: ShellStart = if (is_ready and !view.dirty)
            .snapshot_replay
        else if (is_ready)
            .recapture
        else if (is_failed)
            .full_startup
        else if (std.mem.eql(u8, view.state, "capturing"))
            .capturing
        else
            .not_started;
        try r.text("start", @tagName(start));
        try r.text("start_command", if (start == .snapshot_replay) commands.replay else commands.full);
    } else |err| {
        try r.text("start", "unavailable");
        try r.text("start_error", @errorName(err));
    }
    if (is_failed) {
        try r.writeObject("snapshot", .{
            .state = view.state,
            .failure = view.failure,
        });
    } else {
        try r.writeObject("snapshot", .{
            .state = view.state,
            .dirty = view.dirty,
            .names = view.names_total,
        });
    }
    // Without a snapshot, which commands the startup files redefine is unknown.
    if (is_ready) {
        try r.beginArray("redefined");
        for (view.redefined()) |*entry| try writeRedefinedCommand(r, entry);
        try r.endArray();
    }
    try r.end();
}

const ShellCommandLines = struct {
    path: []const u8,
    /// A `user` profile command without a snapshot, up to its `-c`.
    full: []const u8,
    /// A `user` profile command restored from the snapshot, up to its `-c`.
    replay: []const u8,
};

fn shellCommandLines(arena: std.mem.Allocator, configured: ?[]const u8) !ShellCommandLines {
    const environment = try shell_resolver.environment(arena, configured, null);
    const path = switch (environment) {
        .user => |value| value,
        else => return error.UnsupportedShell,
    };
    return .{
        .path = path,
        .full = try invocationBeforeCommand(arena, try shell_resolver.capturedInvocation(arena, environment, "")),
        .replay = try invocationBeforeCommand(arena, try shell_resolver.snapshotInvocation(arena, path, "")),
    };
}

fn invocationBeforeCommand(arena: std.mem.Allocator, invocation: shell_resolver.Invocation) ![]const u8 {
    var out: std.Io.Writer.Allocating = .init(arena);
    for (invocation.argv()) |arg| {
        if (std.mem.eql(u8, arg, "-c") or std.mem.eql(u8, arg, "-Command")) break;
        if (out.written().len > 0) try out.writer.writeByte(' ');
        try out.writer.writeAll(arg);
    }
    return out.toOwnedSlice();
}

noinline fn writeRendererState(
    r: *Records,
    app: anytype,
    secrets: *const text_utils.SecretValues,
    masking: *PieceMasking,
) !void {
    const shell = &app.shell;
    const commit = shell.transcriptCommitDiagnostic();
    try r.begin("renderer_state");
    try r.writeObject("layout", .{
        .cols = shell.layout.cols,
        .rows = shell.layout.rows,
        .content_bottom = shell.layout.content_bottom,
        .divider_top = shell.layout.divider_top_row,
        .input_row = shell.layout.input_row,
    });
    try r.writeObject("cursor", .{
        .row = shell.cursor_row,
        .col = shell.cursor_col,
        .viewport_top = shell.viewport_top_row,
        .owned_top = shell.owned_top_row,
        .last_visible_top = shell.last_visible_transcript_top_row,
        .last_start_line = shell.last_visible_transcript_start_line,
        .partial_skip = shell.last_visible_transcript_partial_skip_rows,
    });
    try r.writeObject("transcript", .{
        .bytes = shell.notebook.transcript.items.len,
        .entries = shell.notebook.entries.items.len,
        .last_rendered_cols = shell.notebook.last_rendered_cols,
        .dirty = shell.transcript_band_dirty,
        .has_painted = shell.has_painted_transcript,
        .commit_state = @tagName(commit.state),
        .committed_start_line = optU64(if (commit.stable_start_line) |line| @as(u64, line) else null),
        .pending_compact = shell.pending_scroll_compact,
    });
    try r.writeObject("projection", .{
        .view = commit.visual_offset,
        .history = commit.history_visual_offset,
        .total_rows = commit.total_visual_rows,
        .source_bytes = commit.source_bytes,
        .recovery = shell.normalBufferRecoveryPending(),
        .catchup = shell.historyCatchupPending(),
    });
    try r.writeObject("replaceable", .{
        .active = shell.notebook.replaceable_last_line,
        .row = shell.replaceable_row,
        .start = shell.notebook.replaceable_start,
    });
    if (shell.shadow_vt) |grid| {
        try r.beginObject("shadow_grid");
        try r.writeFields(.{
            .cols = grid.cols,
            .rows = grid.rows,
            .cursor_row = grid.cursor_row,
            .cursor_col = grid.cursor_col,
            .cursor_visible = grid.cursor_visible,
            .sync_active = grid.sync_active,
        });
        // The secrets on screen are whole in the transcript, so their values
        // mask the pieces that a wrap leaves in a row.
        if (secrets.overflow) {
            masking.log(.visible_rows_overflow, "visible rows redacted: more than {d} secret values, so every row is [redacted]", .{text_utils.SecretValues.max_values});
        } else if (secrets.inexact) {
            masking.log(.visible_rows_inexact, "visible rows redacted: a secret value's edges are not known, so every row is [redacted]", .{});
        }
        try r.beginArray("visible_rows");
        var row: u16 = 1;
        var budget_spent = false;
        while (row <= grid.rows) : (row += 1) {
            // rowTextTrimmed appends with the grid's own allocator.
            var row_text: std.ArrayList(u8) = .empty;
            defer row_text.deinit(grid.alloc);
            try grid.rowTextTrimmed(row, &row_text);
            const trimmed = std.mem.trimEnd(u8, row_text.items, " \t\r");
            if (trimmed.len == 0) continue;
            try r.beginItem();
            try r.number("row", row);
            if (secrets.overflow or secrets.inexact or budget_spent) {
                try r.text("text", "[redacted]");
            } else if (try maskVisibleRow(r.arena, trimmed, secrets.values.items, masking, row)) |masked| {
                try r.text("text", masked);
            } else {
                budget_spent = true;
                try r.text("text", "[redacted]");
            }
            try r.endItem();
        }
        try r.endArray();
        try r.endObject();
    }
    try r.end();
}

/// Masks the secrets of one visible row and the pieces of `values` in it, with
/// the trace's shared budget. Null when the budget is spent, so the row, and
/// every row after it, reads `[redacted]`.
fn maskVisibleRow(
    arena: std.mem.Allocator,
    text: []const u8,
    values: []const []const u8,
    masking: *PieceMasking,
    row: u16,
) !?[]const u8 {
    // The row's secrets and its pieces of `values` are both found in the row
    // itself (`maskSecretsAndPieces`).
    const masked = text_utils.maskSecretsAndPieces(arena, text, values, &masking.budget, null) catch |err| {
        if (err != error.SecretPieceBudgetSpent) return err;
        masking.log(.budget_spent, "secret piece compare budget spent at visible row {d}: it and the rows after it read [redacted]", .{row});
        return null;
    };
    return masked;
}

noinline fn writeRendererEvents(r: *Records) !void {
    const events = try r.arena.alloc(diagnostics.RenderEvent, diagnostics.render_ring_capacity);
    const count = diagnostics.snapshotRenderEvents(events);
    try r.writeRecord("renderer_events", .{
        .retained = count,
        .capacity = u64Val(diagnostics.render_ring_capacity),
        .overwritten_before = if (count > 0) events[0].sequence -| 1 else @as(u64, 0),
    });
    for (events[0..count]) |*event| {
        try r.writeRecord("renderer_event", .{
            .at = timeMs(event.timestamp_ms),
            .sequence = event.sequence,
            .kind = @tagName(event.kind),
            .detail = maskedVal(event.detail()),
            .truncated = event.truncated,
        });
    }
}

/// The `transcript_entry` records of a transcript, built before the
/// `transcript` record that counts them is written. See `prepareTranscript`.
const PreparedTranscript = struct { entries: usize, later: *Buffer };

/// What one /trace drops while it masks secret pieces, and the compare budget
/// that all of its pieces share. A drop is logged once per /trace and reason, at
/// the first entry or row that hits it, so the log says what was lost without a
/// line for every row.
const PieceMasking = struct {
    /// The bytes that `maskSecretPieces` may still compare across this trace.
    budget: usize = text_utils.max_piece_compare_bytes,
    logged: std.EnumSet(Drop) = .empty,

    const Drop = enum { no_line, own_values_overflow, own_values_inexact, budget_spent, visible_rows_overflow, visible_rows_inexact };

    /// Writes `detail` to the trace log the first time `reason` happens.
    fn log(self: *PieceMasking, reason: Drop, comptime detail: []const u8, args: anytype) void {
        if (self.logged.contains(reason)) return;
        self.logged.insert(reason);
        debug_trace.logf("trace", detail, args);
    }
};

/// The command output lines of each entry id, in the order vouy shows them. See
/// `commandLines`.
const CommandLines = std.array_hash_map.Auto(u32, std.ArrayList([]const u8));

/// The command output lines of the shown and folded blocks, by entry id. A
/// command output entry holds only the rows vouy wrapped its line into, so a
/// secret that a wrap split is whole only in its line, and masking reads the
/// lines from here. An entry can show more than one line.
fn commandLines(arena: std.mem.Allocator, notebook: anytype) !CommandLines {
    var lines: CommandLines = .empty;
    for (notebook.command_output_blocks.items) |block| try addCommandLines(arena, &lines, block.lines.items);
    for (notebook.folded_command_blocks.items) |block| try addCommandLines(arena, &lines, block.lines.items);
    return lines;
}

/// Adds the lines that have an entry id to `lines`.
fn addCommandLines(arena: std.mem.Allocator, lines: *CommandLines, block_lines: anytype) !void {
    for (block_lines) |line| {
        const id = line.entry_id orelse continue;
        try putCommandLine(arena, lines, id, line.text);
    }
}

/// Appends `text` to the lines of entry `id`.
fn putCommandLine(arena: std.mem.Allocator, lines: *CommandLines, id: u32, text: []const u8) !void {
    const slot = try lines.getOrPut(arena, id);
    if (!slot.found_existing) slot.value_ptr.* = .empty;
    try slot.value_ptr.append(arena, text);
}

/// Builds the `transcript_entry` records of `entries` into a buffer. Building
/// them before `renderer_state` is written lets the walk that masks their text
/// also collect the secret values that the visible rows need.
noinline fn prepareTranscript(
    r: *Records,
    entries: anytype,
    command_lines: *const CommandLines,
    secrets: *text_utils.SecretValues,
    masking: *PieceMasking,
) !PreparedTranscript {
    const later = try Buffer.create(r.arena);
    for (entries) |entry| try writeTranscriptEntry(&later.records, entry, command_lines, secrets, masking);
    return .{ .entries = entries.len, .later = later };
}

/// Writes the `transcript` record, then the entries that `prepareTranscript`
/// built.
noinline fn writeTranscript(r: *Records, transcript: PreparedTranscript) !void {
    try r.writeRecord("transcript", .{
        .entries = transcript.entries,
        .emitted = transcript.later.records.count,
    });
    try r.appendBuffer(transcript.later);
}

/// Writes the `transcript_entry` record of `entry`, when its text has any
/// after filtering. The secret values that its text masks go in `secrets`.
fn writeTranscriptEntry(
    r: *Records,
    entry: anytype,
    command_lines: *const CommandLines,
    secrets: *text_utils.SecretValues,
    masking: *PieceMasking,
) !void {
    const arena = r.arena;
    const kind: []const u8 = switch (entry) {
        .raw_bytes => "raw",
        .user_turn => "user",
        .assistant_turn => "assistant",
        .assistant_table => "assistant_table",
        .assistant_code_block => "assistant_code_block",
        .assistant_thematic_rule => "assistant_thematic_rule",
        .question_answers => "question_answers",
        .semantic_notice => "semantic_notice",
    };
    const text = try entryText(arena, entry);
    if (text.len == 0) return;

    const body = switch (entry) {
        .assistant_thematic_rule => try thematicRuleText(arena, text),
        .raw_bytes => |e| if (e.class == .command_output)
            try commandOutputBody(arena, e.id, text, command_lines, secrets, masking)
        else
            try entryBody(arena, e.id, text, secrets, masking),
        else => try entryBody(arena, entry.id(), text, secrets, masking),
    };
    if (body.len == 0) return;

    try r.writeRecord("transcript_entry", .{
        .at = timeMs(entry.createdAtMs()),
        .kind = kind,
        .text = body,
    });
}

/// Each answered question and its answer as whole lines, not rows wrapped
/// to a width: masking reads one line at a time, so a secret split across rows
/// would leave its tail unmasked (`trace transcript masks whole secrets in
/// answered questions of any length`).
fn questionAnswersText(arena: std.mem.Allocator, answers: []const types.QuestionAnswer) ![]const u8 {
    var out: std.Io.Writer.Allocating = .init(arena);
    for (answers, 1..) |answer, number| {
        try out.writer.print("{d}) {s}\n{s}\n", .{ number, answer.question, answer.answer });
    }
    return out.written();
}

/// The text one transcript entry holds, before it is masked.
fn entryText(arena: std.mem.Allocator, entry: anytype) ![]const u8 {
    return switch (entry) {
        .raw_bytes => |e| e.bytes,
        .user_turn => |e| e.turn.text,
        .assistant_turn => |e| e.segments.text.items,
        .assistant_table => |e| blk: {
            var table_text: std.ArrayList(u8) = .empty;
            try assistant_presentation.renderTablePayload(arena, e.table, &table_text);
            break :blk table_text.items;
        },
        .assistant_code_block => |e| blk: {
            var code_text: std.ArrayList(u8) = .empty;
            try assistant_presentation.renderCodeBlockPayload(arena, e.block, &code_text);
            break :blk code_text.items;
        },
        .assistant_thematic_rule => blk: {
            var rule_text: std.ArrayList(u8) = .empty;
            try assistant_presentation.writeHorizontalRule(arena, &rule_text);
            break :blk rule_text.items;
        },
        .question_answers => |e| try questionAnswersText(arena, e.answers),
        .semantic_notice => |e| try transcript_blocks.renderSemanticNotice(
            arena,
            .{
                .topic = e.topic,
                .tone = e.tone,
                .body = e.body,
                .visibility = e.visibility,
                .detail = e.detail,
                .detail_visibility = e.detail_visibility,
            },
            .{},
            std.math.maxInt(u16),
        ),
    };
}

/// The body of a command output entry, whose `rows` are the lines vouy wrapped
/// its output line into. The entry's own lines give the values that mask its
/// rows, because a wrap can split a secret across rows and a line is the one
/// place it is whole. Those lines also go into `secrets`, since the visible rows
/// need every value. The entry reads `[redacted]` when vouy no longer keeps its
/// line, when the line holds more than `max_values` distinct secrets, or when
/// the compare budget runs out while its rows are masked: its rows could hold a
/// piece that no mask recognizes.
fn commandOutputBody(
    arena: std.mem.Allocator,
    id: u32,
    rows: []const u8,
    command_lines: *const CommandLines,
    secrets: *text_utils.SecretValues,
    masking: *PieceMasking,
) ![]const u8 {
    const lines = command_lines.get(id) orelse {
        masking.log(.no_line, "command output entry {d} written as [redacted]: no shown or folded block keeps its line", .{id});
        return "[redacted]";
    };
    // The lines are read as one text, since a password can run on past a
    // line break, as after a shell line continuation. Escape codes go first:
    // a key right after one has a token byte before it, so findSecretSpan
    // would not match it.
    // Each line's own values are kept too: a password across lines can hold
    // a key's value, which a wrapped row can show a piece of.
    var joined: std.ArrayList(u8) = .empty;
    var own: text_utils.SecretValues = .{};
    for (lines.items, 0..) |line, index| {
        const stripped = try stripAnsiEscapes(arena, line);
        if (index > 0) try joined.append(arena, '\n');
        try joined.appendSlice(arena, stripped);
        try own.collect(arena, stripped);
        try secrets.collect(arena, stripped);
    }
    try own.collect(arena, joined.items);
    try secrets.collect(arena, joined.items);
    if (own.overflow) {
        masking.log(.own_values_overflow, "command output entry {d} written as [redacted]: its line holds more than {d} distinct secret values", .{ id, text_utils.SecretValues.max_values });
        return "[redacted]";
    }
    // A value whose edges are not known can leave a piece in a wrapped row
    // that matches no edge of it.
    if (own.inexact) {
        masking.log(.own_values_inexact, "command output entry {d} written as [redacted]: the edges of a secret value in its line are not known", .{id});
        return "[redacted]";
    }
    const body = timelineText(arena, rows, secrets, .{ .values = own.values.items, .masking = masking }) catch |err| {
        if (err != error.SecretPieceBudgetSpent) return err;
        masking.log(.budget_spent, "secret piece compare budget spent at command output entry {d}: it and the entries after it read [redacted] where their pieces need comparing", .{id});
        return "[redacted]";
    };
    return body;
}

/// The body of an entry that is not command output. A line break in its text
/// can split a key or token, and masking reads one line at a time, so the
/// values also come from the text with those breaks taken out, and their
/// pieces are masked in each line, as `commandOutputBody` masks wrapped rows
/// (`trace transcript masks a secret that a line break splits`). The entry
/// reads `[redacted]` when it holds more than `max_values` distinct secrets or
/// the compare budget runs out while its lines are masked.
fn entryBody(
    arena: std.mem.Allocator,
    id: u32,
    text: []const u8,
    secrets: *text_utils.SecretValues,
    masking: *PieceMasking,
) ![]const u8 {
    const stripped = if (std.mem.findScalar(u8, text, 0x1b) == null) text else try stripAnsiEscapes(arena, text);
    const joined = try text_utils.joinLinesInsideSecrets(arena, stripped);
    if (joined.ptr == stripped.ptr) return timelineText(arena, text, secrets, null);
    var own: text_utils.SecretValues = .{};
    try own.collect(arena, joined);
    if (own.values.items.len == 0) return timelineText(arena, text, secrets, null);
    try secrets.collect(arena, joined);
    if (own.overflow) {
        masking.log(.own_values_overflow, "transcript entry {d} written as [redacted]: it holds more than {d} distinct secret values", .{ id, text_utils.SecretValues.max_values });
        return "[redacted]";
    }
    if (own.inexact) {
        masking.log(.own_values_inexact, "transcript entry {d} written as [redacted]: the edges of a secret value in it are not known", .{id});
        return "[redacted]";
    }
    return timelineText(arena, text, secrets, .{ .values = own.values.items, .masking = masking }) catch |err| {
        if (err != error.SecretPieceBudgetSpent) return err;
        masking.log(.budget_spent, "secret piece compare budget spent at transcript entry {d}: it reads [redacted]", .{id});
        return "[redacted]";
    };
}

/// The values that mask the pieces of a command output entry's rows, and the
/// budget and drop logs they are charged to.
const RowPieces = struct {
    values: []const []const u8,
    masking: *PieceMasking,
};

/// The entry's lines without ANSI escapes, blank lines, or banner lines,
/// with obvious secrets masked, joined by line breaks. The secret values that
/// are masked are collected in `secrets`. When `pieces` is given, which is only
/// for the rows of a command output entry, the pieces of its values are masked
/// too: a wrap splits a secret, so only those rows can hold a piece of one.
/// The pieces and the secrets are found in the same text and masked at once
/// (`maskSecretsAndPieces`). A piece mask that runs out of budget returns
/// `error.SecretPieceBudgetSpent`.
fn timelineText(
    arena: std.mem.Allocator,
    text: []const u8,
    secrets: *text_utils.SecretValues,
    pieces: ?RowPieces,
) ![]const u8 {
    const stripped = try stripAnsiEscapes(arena, text);
    var kept: std.ArrayList(u8) = .empty;
    var it = std.mem.splitScalar(u8, stripped, '\n');
    while (it.next()) |line| {
        const trimmed = std.mem.trimEnd(u8, line, " \t\r");
        if (trimmed.len == 0) continue;
        if (isBannerNoiseLine(trimmed)) continue;
        if (kept.items.len > 0) try kept.append(arena, '\n');
        try kept.appendSlice(arena, trimmed);
    }
    // The kept lines are masked once, with the secrets found in them as one
    // text, where a password can run on past a line break, as after a shell
    // line continuation or inside quotes, and in each line as a text of its
    // own, as a JSON line after a line of prose is read, and with the pieces,
    // all found in the kept text itself (`maskSecretsAndPieces`). Each line's
    // own values are collected too, since a password across lines can hold
    // a key's value, which a wrapped visible row can show a piece of.
    if (pieces) |p| return text_utils.maskSecretsAndPieces(arena, kept.items, p.values, &p.masking.budget, secrets);
    var no_compares: usize = 0;
    return text_utils.maskSecretsAndPieces(arena, kept.items, &.{}, &no_compares, secrets);
}

fn thematicRuleText(arena: std.mem.Allocator, text: []const u8) ![]const u8 {
    const stripped = try stripAnsiEscapes(arena, text);
    return std.mem.trimEnd(u8, stripped, " \t\r\n");
}

fn isBannerNoiseLine(line: []const u8) bool {
    if (line.len == 0) return true;
    if (std.mem.find(u8, line, "\xe2\x96\x91") != null) return true;
    for (line) |c| {
        if (std.ascii.isAlphanumeric(c)) return false;
    }
    return true;
}

fn stripAnsiEscapes(alloc: std.mem.Allocator, input: []const u8) ![]u8 {
    var out: std.ArrayList(u8) = .empty;
    errdefer out.deinit(alloc);
    try out.ensureTotalCapacity(alloc, input.len);

    var i: usize = 0;
    while (i < input.len) {
        const c = input[i];
        if (c == 0x1b and i + 1 < input.len) {
            i = display_width.ansiSequenceEnd(input, i);
            continue;
        }
        if (c == '\r') {
            i += 1;
            continue;
        }
        try out.append(alloc, c);
        i += 1;
    }

    return out.toOwnedSlice(alloc);
}

/// Writes the end of the debug trace log at `path`; nothing when it cannot be
/// read or is empty. The open refuses a FIFO before any read, so `/trace` never
/// waits for a writer that is not there.
fn writeTraceLog(r: *Records, path: []const u8) !void {
    var file = io_mod.openExistingReadOnlyRegularFile(std.Io.Dir.cwd(), path, .follow) catch return;
    defer file.close(io_mod.getIo());
    const stat = file.stat(io_mod.getIo()) catch return;
    // The size is the file system's, so it stays in its own type: a `usize` of 32 bits cannot hold every size.
    const total_size: u64 = stat.size;
    if (total_size == 0) return;

    const read_size: usize = @intCast(@min(total_size, trace_tail_bytes));
    const offset: u64 = total_size - read_size;
    const buf = try r.arena.alloc(u8, read_size);
    const n = file.readPositionalAll(io_mod.getIo(), buf, offset) catch return;
    if (n == 0) return;

    // A read that starts after the file's start begins inside a line, which
    // can hold the end of a secret without the start `maskSecrets` matches
    // on, so that partial line is left out.
    var body = buf[0..n];
    if (offset > 0) body = if (std.mem.findScalar(u8, body, '\n')) |line_end| body[line_end + 1 ..] else body[0..0];

    var lines: std.ArrayList([]const u8) = .empty;
    var it = std.mem.splitScalar(u8, body, '\n');
    while (it.next()) |line| {
        const trimmed = std.mem.trimEnd(u8, line, " \t\r");
        if (trimmed.len == 0) continue;
        try lines.append(r.arena, trimmed);
    }
    const start = lines.items.len -| trace_max_lines;

    try r.writeRecord("trace_log", .{
        .path = maskedVal(path),
        .bytes = n,
        .older_lines_cut = offset > 0,
        .lines = lines.items.len - start,
    });
    for (lines.items[start..]) |line| {
        try r.writeRecord("trace_log_line", .{
            .text = try neutralized(r.arena, try text_utils.maskSecretsCutShort(r.arena, line)),
        });
    }
}

fn traceFilePermissions() std.Io.File.Permissions {
    return switch (builtin.target.os.tag) {
        .windows => .default_file,
        else => std.Io.File.Permissions.fromMode(0o600),
    };
}

/// A trace written under a temporary name, `<final>.partial`, in the folder its final name is in. Nothing is under
/// `final_path` until `publishTrace` renames the whole, synced file there, so a reader finds no file there or a
/// whole one, even when vouy ends in the middle of the write. The caller owns both paths.
pub const WrittenTrace = struct {
    temp_path: []u8,
    final_path: []u8,

    pub fn deinit(self: *WrittenTrace, alloc: std.mem.Allocator) void {
        alloc.free(self.temp_path);
        alloc.free(self.final_path);
        self.* = undefined;
    }
};

/// The name a trace has while it is written. Only `removeStalePartialTraces` and the job that wrote it remove one.
const partial_trace_suffix = ".partial";

/// How old a `.partial` trace must be before a later trace removes it: older than any trace that another vouy still
/// writes, so a trace that a closed vouy left is removed, and one that runs now is not.
const stale_partial_trace_age_ms: i64 = 10 * 60 * 1000;

/// Writes `contents` to a new private `vouy-trace-<UTC time>-<random>.jsonl.partial` in the temp folder. The caller
/// publishes it with `publishTrace` or removes it with `discardTrace`.
pub fn writeTrace(alloc: std.mem.Allocator, contents: []const u8) !WrittenTrace {
    const tmp_dir = io_mod.tempDir();
    return writeTraceIn(alloc, std.mem.trimEnd(u8, tmp_dir, "/"), contents);
}

/// `writeTrace` in folder `dir`, an absolute path with no trailing slash. It first removes the `.partial` traces in
/// `dir` that a closed vouy left, which fails the write only when shutdown cancelled the job: then it writes nothing.
pub fn writeTraceIn(alloc: std.mem.Allocator, dir: []const u8, contents: []const u8) !WrittenTrace {
    const now_ms = io_mod.milliTimestamp();
    try removeStalePartialTraces(dir, now_ms);
    const now_secs: i64 = std.math.clamp(@divFloor(now_ms, 1000), 0, @divFloor(local_time.max_timestamp_ms, 1000));
    const epoch_secs: std.time.epoch.EpochSeconds = .{ .secs = @intCast(now_secs) };
    const day_seconds = epoch_secs.getDaySeconds();
    const year_day = epoch_secs.getEpochDay().calculateYearDay();
    const month_day = year_day.calculateMonthDay();
    var attempts: u8 = 0;
    while (attempts < 8) : (attempts += 1) {
        var random_bytes: [6]u8 = undefined;
        io_mod.getIo().random(&random_bytes);
        const random_hex = std.fmt.bytesToHex(random_bytes, .lower);
        const final_path = try alloc.print("{s}/vouy-trace-{d}-{d:0>2}-{d:0>2}-{d:0>2}{d:0>2}{d:0>2}-{s}.jsonl", .{
            dir,
            year_day.year,
            month_day.month.numeric(),
            month_day.day_index + 1,
            day_seconds.getHoursIntoDay(),
            day_seconds.getMinutesIntoHour(),
            day_seconds.getSecondsIntoMinute(),
            random_hex,
        });
        errdefer alloc.free(final_path);
        const temp_path = try std.mem.concat(alloc, u8, &.{ final_path, partial_trace_suffix });
        errdefer alloc.free(temp_path);
        // The rename would replace a trace that already has the name.
        if (std.Io.Dir.cwd().access(io_mod.getIo(), final_path, .{})) |_| {
            alloc.free(temp_path);
            alloc.free(final_path);
            continue;
        } else |_| {}

        var file = std.Io.Dir.createFileAbsolute(io_mod.getIo(), temp_path, .{
            .truncate = false,
            .exclusive = true,
            .permissions = traceFilePermissions(),
        }) catch |err| switch (err) {
            error.PathAlreadyExists => {
                alloc.free(temp_path);
                alloc.free(final_path);
                continue;
            },
            else => return err,
        };
        defer file.close(io_mod.getIo());
        // A write that fails, or that a cancelled job's task stops, leaves no part of a trace behind.
        errdefer deleteTraceFile(temp_path, "partial trace file left");
        try file.writeStreamingAll(io_mod.getIo(), contents);
        try file.sync(io_mod.getIo());
        return .{ .temp_path = temp_path, .final_path = final_path };
    }
    return error.PathAlreadyExists;
}

/// Gives `written` its final name, whole: a rename in one folder, which a reader sees all at once.
pub fn publishTrace(written: *const WrittenTrace) !void {
    try std.Io.Dir.renameAbsolute(written.temp_path, written.final_path, io_mod.getIo());
}

/// Removes `written`, which a cancelled or closing job did not publish. The delete is blocked from a cancel, so
/// the shutdown that cancels the job's task cannot leave the temporary file behind.
pub fn discardTrace(written: *const WrittenTrace) void {
    deleteTraceFile(written.temp_path, "unpublished trace file left");
}

/// Deletes the trace file at `path`, blocked from a cancel: shutdown cancels the job's task, and a cancel still
/// pending must not stop the delete and leave the file. A failure leaves the file and the trace line `left_line`.
fn deleteTraceFile(path: []const u8, comptime left_line: []const u8) void {
    const io = io_mod.getIo();
    const protection = io.swapCancelProtection(.blocked);
    defer _ = io.swapCancelProtection(protection);
    std.Io.Dir.deleteFileAbsolute(io, path) catch |err|
        debug_trace.logf("core", left_line ++ " err={s}", .{@errorName(err)});
}

/// Removes the `vouy-trace-*.jsonl.partial` files in `dir` older than `stale_partial_trace_age_ms`: traces that an vouy
/// which ended in the middle of the write left. It runs in the trace job, never on the terminal's thread, and a
/// failure leaves the files and a trace line. It returns only shutdown's cancel of the job, so the job stops before
/// it writes a trace no one will read.
fn removeStalePartialTraces(dir_path: []const u8, now_ms: i64) error{Canceled}!void {
    var dir = std.Io.Dir.openDirAbsolute(io_mod.getIo(), dir_path, .{ .iterate = true }) catch |err| {
        if (err == error.Canceled) return error.Canceled;
        debug_trace.logf("core", "stale trace files not checked err={s}", .{@errorName(err)});
        return;
    };
    defer dir.close(io_mod.getIo());
    var entries = dir.iterate();
    while (entries.next(io_mod.getIo()) catch |err| {
        if (err == error.Canceled) return error.Canceled;
        debug_trace.logf("core", "stale trace files not checked err={s}", .{@errorName(err)});
        return;
    }) |entry| {
        if (entry.kind != .file) continue;
        if (!std.mem.startsWith(u8, entry.name, "vouy-trace-") or !std.mem.endsWith(u8, entry.name, ".jsonl" ++ partial_trace_suffix)) continue;
        const stat = dir.statFile(io_mod.getIo(), entry.name, .{}) catch |err| {
            if (err == error.Canceled) return error.Canceled;
            continue;
        };
        if (!partialTraceIsStale(stat.mtime.nanoseconds, now_ms)) continue;
        dir.deleteFile(io_mod.getIo(), entry.name) catch |err| {
            if (err == error.Canceled) return error.Canceled;
            debug_trace.logf("core", "stale trace file left err={s}", .{@errorName(err)});
            continue;
        };
        debug_trace.logf("core", "stale trace file removed", .{});
    }
}

/// Whether a `.partial` trace last changed at `mtime_ns`, the file system's own time, is stale at `now_ms`. The time
/// comes from outside vouy and can be anything its type holds, so the check compares in that type, with no cast or
/// subtraction that can fail (R3.1). A time before 1970, which no trace vouy writes has, or one after the cutoff, also
/// one in the future, keeps the file.
fn partialTraceIsStale(mtime_ns: i96, now_ms: i64) bool {
    const cutoff_ns = @as(i96, now_ms -| stale_partial_trace_age_ms) * std.time.ns_per_ms;
    return mtime_ns >= 0 and mtime_ns <= cutoff_ns;
}

/// A saved crash report: its absolute path, which the caller owns and frees with
/// `app.alloc`, and whether the disk confirmed the save. `synced` is false when
/// the report is in place but its folder could not be synced, so a power loss
/// may lose it.
pub const SavedCrashReport = struct {
    path: []u8,
    synced: bool,
};

/// Saves the crash report to `~/.vouy/diagnostics/last-crash.jsonl`. The file holds
/// the same private data as a `/trace` report, and vouy overwrites it on each crash.
/// A failed write is logged to the debug trace and returned as its error, so the
/// caller can tell the person. A report too long for `/trace` to read is cut
/// first, by `capCrashReportBytes`.
pub fn writeCrashReport(app: anytype, err: anyerror) anyerror!SavedCrashReport {
    return writeCrashReportInner(app, err) catch |write_err| {
        debug_trace.logf("core", "crash report write failed err={s}", .{@errorName(write_err)});
        return write_err;
    };
}

fn writeCrashReportInner(app: anytype, err: anyerror) !SavedCrashReport {
    const alloc = app.alloc;
    const home = io_mod.homeDir() orelse return error.NoHomeDir;
    const path = try profile_paths.lastCrashReportPath(alloc, home);
    errdefer alloc.free(path);

    const built = try buildCrashReport(app, err);
    defer alloc.free(built.bytes);
    const report = try capCrashReportBytes(alloc, built.bytes, last_crash_max_bytes);
    defer alloc.free(report);
    if (report.len != built.bytes.len) {
        debug_trace.logf("core", "crash report truncated original_bytes={d} kept_bytes={d} limit_bytes={d}", .{ built.bytes.len, report.len, last_crash_max_bytes });
    }

    var home_dir = io_mod.VerifiedDir{
        .dir = try std.Io.Dir.openDirAbsolute(io_mod.getIo(), profile_paths.rootParent(home), .{ .iterate = true }),
    };
    defer home_dir.close();
    var vouy_dir = try openCrashFolder(&home_dir, profile_paths.rootName(), error.CrashRootUnsafe);
    defer vouy_dir.close();
    var diagnostics_dir = try openCrashFolder(&vouy_dir, profile_paths.diagnostics_dir_name, error.CrashDiagnosticsUnsafe);
    defer diagnostics_dir.close();
    const synced = try replaceCrashReport(alloc, &diagnostics_dir, report, .{});
    return .{ .path = path, .synced = synced };
}

/// Opens `name` under `parent` as a private folder, as `openOrCreateVerifiedPrivateDir`
/// does. A link or a non-folder there returns `unsafe`, which names the folder
/// that failed, so the person is told which path to fix.
fn openCrashFolder(parent: *io_mod.VerifiedDir, name: []const u8, unsafe: anyerror) !io_mod.VerifiedDir {
    return io_mod.openOrCreateVerifiedPrivateDir(parent, name) catch |err| {
        if (err == error.DurablePathUnsafe) return unsafe;
        return err;
    };
}

/// Replaces the saved crash report in `diagnostics_dir` and returns whether the
/// disk confirmed it. A failure before the rename returns the error that stopped
/// it, so the person sees its real cause (for example `NoSpaceLeft`), not the
/// wrapper `DurableReplacePreRenameFailed`. A failure after the rename leaves the
/// new report in place, so it counts as saved, but not synced. A link or a
/// non-file at the report's path returns `CrashReportFileUnsafe`.
fn replaceCrashReport(alloc: std.mem.Allocator, diagnostics_dir: *io_mod.VerifiedDir, report: []const u8, ops: io_mod.DurableOps) !bool {
    var cause: ?anyerror = null;
    var with_cause = ops;
    with_cause.pre_rename_cause = &cause;
    io_mod.durableReplaceVerifiedWithOps(alloc, diagnostics_dir, profile_paths.last_crash_report_file_name, report, with_cause) catch |err| switch (err) {
        error.DurableReplacePostRenameFailed => return false,
        error.DurableReplacePreRenameFailed => return cause orelse err,
        error.DurablePathUnsafe => return error.CrashReportFileUnsafe,
        else => return err,
    };
    return true;
}

/// The most bytes a `crash_report_truncated` record takes: its fixed text and
/// four integers of at most 20 digits each.
const crash_truncated_record_max_bytes: usize = 256;

/// Which records of a crash report `capCrashReportBytes` may drop. The head and
/// the end always stay.
const CrashRecordKind = enum { head, end, transcript, trace_log, other };

fn crashRecordKind(line: []const u8) CrashRecordKind {
    const record_type = recordTypeOf(line) orelse return .other;
    if (std.mem.eql(u8, record_type, "vouy_trace") or std.mem.eql(u8, record_type, "fatal_error")) return .head;
    if (std.mem.eql(u8, record_type, "end")) return .end;
    if (std.mem.eql(u8, record_type, "transcript") or std.mem.eql(u8, record_type, "transcript_entry")) return .transcript;
    if (std.mem.eql(u8, record_type, "trace_log") or std.mem.eql(u8, record_type, "trace_log_line")) return .trace_log;
    return .other;
}

/// The `type` of a record line. `Records.begin` writes `type` first, so a line
/// that does not start that way has none.
fn recordTypeOf(line: []const u8) ?[]const u8 {
    const prefix = "{\"type\":\"";
    if (!std.mem.startsWith(u8, line, prefix)) return null;
    const rest = line[prefix.len..];
    const name_end = std.mem.findScalar(u8, rest, '"') orelse return null;
    return rest[0..name_end];
}

/// One record line of a crash report, without its newline.
const CrashRecord = struct {
    line: []const u8,
    kind: CrashRecordKind,
    dropped: bool = false,
};

/// A crash report split for `capCrashReportBytes`. `head` and `end` are always
/// kept; `middle` holds the records between them, in order. Each `*_bytes` counts
/// its lines with their newlines, so sizes add up exactly.
const CrashParts = struct {
    head: std.ArrayList([]const u8) = .empty,
    middle: std.ArrayList(CrashRecord) = .empty,
    end: ?[]const u8 = null,
    head_bytes: usize = 0,
    middle_bytes: usize = 0,
    end_bytes: usize = 0,

    fn deinit(self: *CrashParts, alloc: std.mem.Allocator) void {
        self.head.deinit(alloc);
        self.middle.deinit(alloc);
    }
};

fn splitCrashReport(alloc: std.mem.Allocator, report: []const u8) !CrashParts {
    var parts: CrashParts = .{};
    errdefer parts.deinit(alloc);
    var lines = std.mem.splitScalar(u8, report, '\n');
    while (lines.next()) |line| {
        if (line.len == 0) continue;
        const cost = line.len + 1;
        switch (crashRecordKind(line)) {
            .head => {
                try parts.head.append(alloc, line);
                parts.head_bytes += cost;
            },
            .end => {
                // A second `end` is an ordinary record: `end` is the one the reader checks last.
                if (parts.end == null) {
                    parts.end = line;
                    parts.end_bytes = cost;
                } else {
                    try parts.middle.append(alloc, .{ .line = line, .kind = .other });
                    parts.middle_bytes += cost;
                }
            },
            else => |kind| {
                try parts.middle.append(alloc, .{ .line = line, .kind = kind });
                parts.middle_bytes += cost;
            },
        }
    }
    return parts;
}

/// The cut state of a crash report: which middle records are dropped, and the
/// size the report has with those drops and its `crash_report_truncated` record.
const CrashCut = struct {
    parts: *CrashParts,
    original_bytes: usize,
    max_bytes: usize,
    /// Bytes of the middle records that are not dropped.
    kept_middle_bytes: usize,
    dropped_transcript: usize = 0,
    dropped_other: usize = 0,

    fn notice(self: *const CrashCut, buf: []u8) []const u8 {
        return crashTruncatedRecord(buf, self.max_bytes, self.original_bytes, self.dropped_transcript, self.dropped_other);
    }

    fn size(self: *const CrashCut) usize {
        var buf: [crash_truncated_record_max_bytes]u8 = undefined;
        return self.parts.head_bytes + self.parts.end_bytes + self.kept_middle_bytes + self.notice(&buf).len;
    }

    fn fits(self: *const CrashCut) bool {
        // The reader rejects a file of exactly `max_bytes`, so the report must be shorter.
        return self.size() < self.max_bytes;
    }

    fn drop(self: *CrashCut, index: usize) void {
        const record = &self.parts.middle.items[index];
        record.dropped = true;
        self.kept_middle_bytes -= record.line.len + 1;
        switch (record.kind) {
            .transcript => {
                self.dropped_transcript += 1;
            },
            else => {
                self.dropped_other += 1;
            },
        }
    }
};

/// The `crash_report_truncated` record, with its newline. Its values are integers,
/// so it is formatted here, not written through `Records`.
fn crashTruncatedRecord(buf: []u8, limit_bytes: usize, original_bytes: usize, dropped_transcript: usize, dropped_other: usize) []const u8 {
    // The fixed text and four integers of at most 20 digits fit `buf`.
    return std.mem.print(buf, "{{\"type\":\"crash_report_truncated\",\"limit_bytes\":{d},\"original_bytes\":{d},\"dropped_transcript_records\":{d},\"dropped_other_records\":{d}}}\n", .{ limit_bytes, original_bytes, dropped_transcript, dropped_other }) catch unreachable;
}

/// `report` cut to fit in `max_bytes`, which the caller frees. A report that is
/// already shorter than `max_bytes` is returned as it is. The cut drops the
/// oldest transcript records first, then the trace log, then the other records,
/// oldest first, and writes a `crash_report_truncated` record in their place. If
/// even that is too long, only the head records that fit are kept.
fn capCrashReportBytes(alloc: std.mem.Allocator, report: []const u8, max_bytes: usize) ![]u8 {
    if (report.len < max_bytes) return alloc.dupe(u8, report);

    var parts = try splitCrashReport(alloc, report);
    defer parts.deinit(alloc);
    var cut: CrashCut = .{
        .parts = &parts,
        .original_bytes = report.len,
        .max_bytes = max_bytes,
        .kept_middle_bytes = parts.middle_bytes,
    };
    drops: for ([_]CrashRecordKind{ .transcript, .trace_log, .other }) |kind| {
        for (parts.middle.items, 0..) |record, index| {
            if (record.kind != kind) continue;
            if (cut.fits()) break :drops;
            cut.drop(index);
        }
    }
    if (!cut.fits()) return headOnlyCrashReport(alloc, &parts, max_bytes);
    return writeCutCrashReport(alloc, &parts, &cut);
}

fn writeCrashLine(w: *std.Io.Writer, line: []const u8) !void {
    try w.writeAll(line);
    try w.writeByte('\n');
}

/// The records that `capCrashReportBytes` keeps: the head, the middle that is not
/// dropped, the notice, and the end.
fn writeCutCrashReport(alloc: std.mem.Allocator, parts: *const CrashParts, cut: *const CrashCut) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    for (parts.head.items) |line| try writeCrashLine(&out.writer, line);
    for (parts.middle.items) |record| {
        if (!record.dropped) try writeCrashLine(&out.writer, record.line);
    }
    var buf: [crash_truncated_record_max_bytes]u8 = undefined;
    try out.writer.writeAll(cut.notice(&buf));
    if (parts.end) |line| try writeCrashLine(&out.writer, line);
    std.debug.assert(out.written().len < cut.max_bytes);
    return out.toOwnedSlice();
}

/// The head records that fit in `max_bytes`, in order. Used only when the head
/// and the notice do not fit, so no notice is written.
fn headOnlyCrashReport(alloc: std.mem.Allocator, parts: *const CrashParts, max_bytes: usize) ![]u8 {
    var out: std.Io.Writer.Allocating = .init(alloc);
    defer out.deinit();
    var used: usize = 0;
    for (parts.head.items) |line| {
        if (used + line.len + 1 >= max_bytes) break;
        try writeCrashLine(&out.writer, line);
        used += line.len + 1;
    }
    return out.toOwnedSlice();
}

// Tests read the records back the way a program would: each line on its own,
// with std.json.

const TestTrace = struct {
    arena: std.heap.ArenaAllocator,
    records: []const std.json.ObjectMap,

    /// Parses `bytes` as records and checks each is one line holding one
    /// JSON object whose first key is a string `type`.
    fn parse(bytes: []const u8) !TestTrace {
        var arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        errdefer arena.deinit();
        const a = arena.allocator();
        var list: std.ArrayList(std.json.ObjectMap) = .empty;
        if (bytes.len > 0) {
            try std.testing.expect(bytes[bytes.len - 1] == '\n');
            var lines = std.mem.splitScalar(u8, bytes[0 .. bytes.len - 1], '\n');
            while (lines.next()) |line| {
                const value = std.json.parseFromSliceLeaky(std.json.Value, a, line, .{}) catch |err| {
                    std.debug.print("trace test: {s} in line\n  {s}\n", .{ @errorName(err), line });
                    return err;
                };
                try std.testing.expect(value == .object);
                const keys = value.object.keys();
                try std.testing.expect(keys.len > 0);
                try std.testing.expectEqualStrings("type", keys[0]);
                try std.testing.expect(value.object.get("type").? == .string);
                try list.append(a, value.object);
            }
        }
        return .{ .arena = arena, .records = list.items };
    }

    fn deinit(self: *TestTrace) void {
        self.arena.deinit();
    }

    fn count(self: *const TestTrace, record_type: []const u8) usize {
        var n: usize = 0;
        for (self.records) |record| {
            if (std.mem.eql(u8, record.get("type").?.string, record_type)) n += 1;
        }
        return n;
    }

    /// The `index`th record of a type; fails when there is none.
    fn nth(self: *const TestTrace, record_type: []const u8, index: usize) !std.json.ObjectMap {
        var seen: usize = 0;
        for (self.records) |record| {
            if (!std.mem.eql(u8, record.get("type").?.string, record_type)) continue;
            if (seen == index) return record;
            seen += 1;
        }
        std.debug.print("trace test: no {s} record number {d}\n", .{ record_type, index });
        return error.TestRecordMissing;
    }

    fn one(self: *const TestTrace, record_type: []const u8) !std.json.ObjectMap {
        try std.testing.expectEqual(@as(usize, 1), self.count(record_type));
        return self.nth(record_type, 0);
    }
};

fn fieldProblem(key: []const u8, err: anyerror) anyerror {
    std.debug.print("trace test: field {s}: {s}\n", .{ key, @errorName(err) });
    return err;
}

/// Fails, naming the field, when `record` has `key`.
fn expectAbsent(record: std.json.ObjectMap, key: []const u8) !void {
    if (record.get(key) != null) return fieldProblem(key, error.TestFieldPresent);
}

/// Fails, printing both, when `actual` does not start with `prefix`.
fn expectStartsWith(actual: []const u8, prefix: []const u8) !void {
    if (std.mem.startsWith(u8, actual, prefix)) return;
    std.debug.print("trace test: expected a start of\n  {s}\nfound\n  {s}\n", .{ prefix, actual });
    return error.TestUnexpectedResult;
}

fn expectEndsWith(actual: []const u8, suffix: []const u8) !void {
    if (std.mem.endsWith(u8, actual, suffix)) return;
    std.debug.print("trace test: expected an end of\n  {s}\nfound\n  {s}\n", .{ suffix, actual });
    return error.TestUnexpectedResult;
}

/// Fails, printing where, when `needle` is in `haystack`.
fn expectNotIn(haystack: []const u8, needle: []const u8) !void {
    const at = std.mem.find(u8, haystack, needle) orelse return;
    const from = at -| 160;
    std.debug.print("trace test: found {s} at {d}: {s}\n", .{ needle, at, haystack[from..@min(haystack.len, at + needle.len + 40)] });
    return error.TestUnexpectedResult;
}

fn testString(record: std.json.ObjectMap, key: []const u8) ![]const u8 {
    const value = record.get(key) orelse return fieldProblem(key, error.TestFieldMissing);
    if (value != .string) return fieldProblem(key, error.TestFieldNotString);
    return value.string;
}

fn testInt(record: std.json.ObjectMap, key: []const u8) !i64 {
    const value = record.get(key) orelse return fieldProblem(key, error.TestFieldMissing);
    if (value != .integer) return fieldProblem(key, error.TestFieldNotInteger);
    return value.integer;
}

fn testBool(record: std.json.ObjectMap, key: []const u8) !bool {
    const value = record.get(key) orelse return fieldProblem(key, error.TestFieldMissing);
    if (value != .bool) return fieldProblem(key, error.TestFieldNotBool);
    return value.bool;
}

fn testObject(record: std.json.ObjectMap, key: []const u8) !std.json.ObjectMap {
    const value = record.get(key) orelse return fieldProblem(key, error.TestFieldMissing);
    if (value != .object) return fieldProblem(key, error.TestFieldNotObject);
    return value.object;
}

/// Writes records into memory for a test; `trace()` parses them.
const TestWriter = struct {
    arena: std.heap.ArenaAllocator,
    out: std.Io.Writer.Allocating,
    records: Records,

    fn create() !*TestWriter {
        const self = try std.testing.allocator.create(TestWriter);
        self.arena = std.heap.ArenaAllocator.init(std.testing.allocator);
        self.out = .init(self.arena.allocator());
        self.records = .init(&self.out.writer, self.arena.allocator());
        return self;
    }

    fn destroy(self: *TestWriter) void {
        self.arena.deinit();
        std.testing.allocator.destroy(self);
    }

    fn trace(self: *TestWriter) !TestTrace {
        return TestTrace.parse(self.out.written());
    }
};

// The crash report that `writeCrashReport` saves: a header, the fatal error,
// and one record from the session.
const crash_test_header =
    \\{"type":"vouy_trace","format_version":1,"vouy_version":"9.9.9","git_commit":"abc1234","written_at":"2023-11-14T22:13:20.000Z","written_at_ms":1700000000000,"notice":"private"}
    \\
;
const crash_test_fatal =
    \\{"type":"fatal_error","error":"InvalidTranscriptTransition","message":"invalid transcript transition","at":"2023-11-14T22:13:20.123Z","at_ms":1700000000123}
    \\
;
const crash_test_renderer =
    \\{"type":"renderer_event","sequence":1,"kind":"commit","detail":"ok"}
    \\
;

/// The fixed clock for these tests: one hour after the crash in the fixtures, so
/// they are current. Tests never read the real clock.
const crash_test_now_ms: i64 = 1_700_000_000_123 + 60 * 60 * 1000;

fn failTempSyncWithNoSpace(_: ?*anyopaque, _: std.Io.File) anyerror!void {
    return error.NoSpaceLeft;
}

fn failDirSyncAfterRename(_: ?*anyopaque, _: std.Io.Dir) anyerror!void {
    return error.InjectedSyncFailure;
}

/// A record line that is `total` bytes long: `prefix`, then `x` padding, then the
/// closing `"}` and a newline.
fn testRecordLine(arena: std.mem.Allocator, prefix: []const u8, total: usize) ![]u8 {
    var line: std.ArrayList(u8) = .empty;
    try line.appendSlice(arena, prefix);
    const closing = "\"}\n";
    for (0..total -| (prefix.len + closing.len)) |_| try line.append(arena, 'x');
    try line.appendSlice(arena, closing);
    return line.items;
}

/// A crash report in the order `buildReport` writes it: the header, the fatal
/// error, the transcript summary, `entries` transcript entries of about
/// `entry_bytes` each, `extra` (one record line, or empty), the trace log, and
/// the end. The end's count is not checked by these tests.
fn testCrashReport(arena: std.mem.Allocator, entries: usize, entry_bytes: usize, extra: []const u8) ![]u8 {
    var report: std.ArrayList(u8) = .empty;
    try report.appendSlice(arena, crash_test_header);
    try report.appendSlice(arena, crash_test_fatal);
    try report.appendSlice(arena, try arena.print("{{\"type\":\"transcript\",\"entries\":{d},\"emitted\":{d}}}\n", .{ entries, entries }));
    for (0..entries) |index| {
        const prefix = try arena.print("{{\"type\":\"transcript_entry\",\"text\":\"e{d:0>4}", .{index});
        try report.appendSlice(arena, try testRecordLine(arena, prefix, entry_bytes));
    }
    try report.appendSlice(arena, extra);
    try report.appendSlice(arena, "{\"type\":\"trace_log\",\"path\":\"/tmp/vouy.log\",\"bytes\":40,\"older_lines_cut\":false,\"lines\":2}\n");
    try report.appendSlice(arena, "{\"type\":\"trace_log_line\",\"text\":\"first\"}\n");
    try report.appendSlice(arena, "{\"type\":\"trace_log_line\",\"text\":\"second\"}\n");
    try report.appendSlice(arena, "{\"type\":\"end\",\"records\":0}\n");
    return report.items;
}

/// The `process` object `writeProcess` writes on its own, parsed in `w`'s arena.
fn testProcessObject(w: *TestWriter, how: Fill) !std.json.ObjectMap {
    try writeProcess(&w.records, how);
    const parsed = try std.json.parseFromSliceLeaky(std.json.Value, w.arena.allocator(), w.out.written(), .{});
    return parsed.object;
}

const TestTranscriptEntry = @import("../../ui/transcript/runtime.zig").TranscriptEntry;
const worker_runtime = @import("../agent/worker_runtime.zig");

/// `count` lines, each a fake `ghp_` token with its own digits, to fill a secret
/// set past a limit.
fn fakeTokenLines(arena: std.mem.Allocator, count: usize) ![]const u8 {
    var out: std.ArrayList(u8) = .empty;
    for (0..count) |index| {
        try out.appendSlice(arena, try arena.print("ghp_{s}{d:0>4}\n", .{ text_utils.repeat("A", 32), index }));
    }
    return out.items;
}

// A narrow table cell shows only the column minimum of a token per row, so the piece rule must reach that size.
// A table's layout (boxed grid, borderless grid, or cards) depends on the
// screen width, so the rows are checked at every width up to 120 columns.
/// Waits for the test's cancel, which is the only thing that ends the wait, then takes that cancel again and
/// discards `written` with it pending, as a job does when shutdown cancels its task during the write.
fn discardWhileCancelRequested(io: std.Io, written: *const WrittenTrace) error{Canceled}!void {
    var never_set: std.Io.Event = .unset;
    never_set.wait(io) catch |err| switch (err) {
        error.Canceled => {
            io.recancel();
            discardTrace(written);
            return io.checkCancel();
        },
    };
    unreachable; // nothing sets `never_set`
}

fn testSubagentTurn(subagent_id: u64, session_id: []const u8, outcome: []const u8, prompt: []const u8) diagnostics.SubagentTurn {
    var turn: diagnostics.SubagentTurn = .{ .subagent_id = subagent_id, .started_at_ms = 1_000 * @as(i64, @intCast(subagent_id)) };
    @memcpy(turn.session_id_buf[0..session_id.len], session_id);
    turn.session_id_len = @intCast(session_id.len);
    @memcpy(turn.model_buf[0.."openai/gpt-5".len], "openai/gpt-5");
    turn.model_len = "openai/gpt-5".len;
    @memcpy(turn.effort_buf[0.."high".len], "high");
    turn.effort_len = "high".len;
    // A longer prompt goes through the ring's own cut (`testRingTurn`).
    std.debug.assert(prompt.len <= turn.prompt_buf.len);
    @memcpy(turn.prompt_buf[0..prompt.len], prompt);
    turn.prompt_len = @intCast(prompt.len);
    turn.prompt_total_bytes = @intCast(prompt.len);
    if (outcome.len > 0) {
        @memcpy(turn.outcome_buf[0..outcome.len], outcome);
        turn.outcome_len = @intCast(outcome.len);
        turn.ended_at_ms = turn.started_at_ms + 25;
    }
    return turn;
}

/// Subagent turn 1 of `session_id` with `prompt`, as the turn ring keeps
/// it. Resets the trace's rings.
fn testRingTurn(session_id: []const u8, prompt: []const u8) diagnostics.SubagentTurn {
    diagnostics.resetForTest();
    defer diagnostics.resetForTest();
    diagnostics.recordSubagentTurnStart(.{
        .subagent_id = 1,
        .session_id = session_id,
        .model = "openai/gpt-5",
        .effort = "high",
        .prompt = prompt,
        .started_at_ms = 1_000,
    });
    var turns: [1]diagnostics.SubagentTurn = undefined;
    const kept = diagnostics.snapshotSubagentTurns(&turns);
    std.debug.assert(kept == 1);
    return turns[0];
}

fn testSubagentRow(id: []const u8, name: []const u8) app_agents_runtime.TraceRow {
    return .{
        .id = id,
        .name = name,
        .profile = "agent",
        .title = "",
        .state = "idle",
        .model = "openai/gpt-5",
        .effort = "high",
        .status = "",
        .host = null,
    };
}

/// Bytes of a prompt the turn ring keeps.
const ring_prompt_bytes = @typeInfo(@FieldType(diagnostics.SubagentTurn, "prompt_buf")).array.len;

/// A secret the leak checks plant, and the length of its fixed start: a
/// record that shows that start and the next byte shows part of the secret.
/// Each body is capitals and digits, which `subagentFiller` never writes.
const PlantedSecret = struct { text: []const u8, fixed: usize };

const planted_secrets = [_]PlantedSecret{
    .{ .text = "ghp_" ++ text_utils.repeat("Q7Z3", 9), .fixed = "ghp_".len },
    .{ .text = "sk-" ++ text_utils.repeat("Q7Z3", 4), .fixed = "sk-".len },
    .{ .text = "AKIA" ++ text_utils.repeat("Q7Z3", 4), .fixed = "AKIA".len },
    .{ .text = "https://Q7Z3W9X2:V5T8R1N4Q7Z3@example.com", .fixed = "https://".len },
    // A URL credential may hold raw UTF-8, here "ä", before its `@`.
    .{ .text = "https://ADMIN:P\u{e4}7Z3W9X2Q7Z3@example.com", .fixed = "https://".len },
};

/// Fails, naming the secret, when a string anywhere in `trace` shows the
/// fixed start of a planted secret and the byte after it.
fn expectNoPlantedSecret(trace: *const TestTrace) !void {
    for (trace.records) |record| try expectNoPlantedSecretIn(.{ .object = record });
}

fn expectNoPlantedSecretIn(value: std.json.Value) anyerror!void {
    switch (value) {
        .string => |text| for (planted_secrets) |secret| try expectNotIn(text, secret.text[0 .. secret.fixed + 1]),
        .array => |items| for (items.items) |item| try expectNoPlantedSecretIn(item),
        .object => |fields| {
            var entries = fields.iterator();
            while (entries.next()) |entry| try expectNoPlantedSecretIn(entry.value_ptr.*);
        },
        else => {},
    }
}

/// `len` bytes of filler made from `fuzzed`, repeated as needed: each byte
/// below 0x80 becomes a lowercase letter, a space, or a symbol, so the filler
/// never holds a capital or a digit, and the other bytes stay as they are.
fn subagentFiller(arena: std.mem.Allocator, fuzzed: []const u8, len: usize) ![]u8 {
    const alphabet = "abcdefghijklmnopqrstuvwxyz -_.=:/@\"'\\\n\r\t\x00\x1b\x7f";
    const out = try arena.alloc(u8, len);
    for (out, 0..) |*byte, index| {
        const source: u8 = if (fuzzed.len == 0) 'a' else fuzzed[index % fuzzed.len];
        byte.* = if (source < 0x80) alphabet[source % alphabet.len] else source;
    }
    return out;
}

/// `filler` cut to put `secret` across byte `cut`, `inside` bytes of it
/// before the cut, with `separator` on each side.
fn plantAcross(arena: std.mem.Allocator, filler: []const u8, secret: []const u8, separator: []const u8, cut: usize, inside: usize) ![]u8 {
    return std.mem.concat(arena, u8, &.{ filler[0 .. cut - inside - separator.len], separator, secret, separator, filler[0..20] });
}

/// What the fuzz check puts on each side of a planted secret: a space, a
/// line break, or CJK text with no space.
const planted_separators = [_][]const u8{ " ", "\n", "\u{4e2d}\u{6587}" };

/// The `task` a trace shows for one subagent turn whose prompt holds
/// `secret` across the turn ring's cut, `inside` bytes of it before the cut.
/// Fails when any record shows part of a planted secret.
fn taskWithSecretAcrossCut(arena: std.mem.Allocator, secret: []const u8, inside: usize) ![]const u8 {
    const filler = text_utils.repeat("plan the work ", 20);
    const w = try TestWriter.create();
    defer w.destroy();
    const prompt = try plantAcross(w.records.arena, filler, secret, " ", ring_prompt_bytes, inside);
    const turn = testRingTurn("child-secret", prompt);
    try writeSubagentRecords(&w.records, .{ .turns = &.{turn}, .turns_total = 1 });
    var trace = try w.trace();
    defer trace.deinit();
    try expectNoPlantedSecret(&trace);
    return arena.dupe(u8, try testString(try trace.one("subagent"), "task"));
}

/// The one `subagent` record a trace writes for `turn`, a turn with no
/// open subagent.
fn testTaskRecord(w: *TestWriter, turn: diagnostics.SubagentTurn) !struct { TestTrace, std.json.ObjectMap } {
    try writeSubagentRecords(&w.records, .{ .turns = &.{turn}, .turns_total = 1 });
    var trace = try w.trace();
    errdefer trace.deinit();
    return .{ trace, try trace.one("subagent") };
}

/// Writes a subagent whose name, model, and effort are fuzzed filler, and
/// whose task, title, status row, and failure reason hold each planted secret
/// across the cut of the turn ring or of the trace. Checks that every record
/// is one JSON line, that no record shows part of a secret, and what a reader
/// gets back.
fn checkSubagentText(fuzzed: []const u8) !void {
    // Where each secret crosses the cut, and what is around it, follow
    // from the input.
    var choices = std.Random.DefaultPrng.init(std.hash.Wyhash.hash(0, fuzzed));
    const choice = choices.random();
    for (planted_secrets) |secret| {
        const w = try TestWriter.create();
        defer w.destroy();
        const a = w.records.arena;
        const inside = 1 + choice.uintLessThan(usize, secret.text.len);
        const separator = planted_separators[choice.uintLessThan(usize, planted_separators.len)];
        const words = try subagentFiller(a, fuzzed, subagent_text_max_bytes);
        const prompt = try plantAcross(a, words, secret.text, separator, ring_prompt_bytes, inside);
        const text = try plantAcross(a, words, secret.text, separator, subagent_text_max_bytes, inside);
        const name = try subagentFiller(a, fuzzed, fuzzed.len);
        const registry = [_]subagent_tool_host.Runtime.TraceChild{
            .{ .id = try a.dupe(u8, "child-fuzz"), .phase = .running, .last_outcome = .failed, .last_failure = text, .closing = false },
        };
        var row = testSubagentRow("child-fuzz", name);
        row.title = text;
        row.status = text;
        row.model = name;
        row.effort = name;
        const turn = testRingTurn("child-fuzz", prompt);
        // The ring keeps a start of the prompt that fits.
        try std.testing.expect(std.mem.startsWith(u8, prompt, turn.prompt()));
        try std.testing.expect(turn.prompt().len <= ring_prompt_bytes);
        try writeSubagentRecords(&w.records, .{ .rows = &.{row}, .registry = &registry, .turns = &.{turn}, .turns_total = 1 });
        try std.testing.expectEqual(@as(usize, 3), std.mem.count(u8, w.out.written(), "\n"));

        var trace = try w.trace();
        defer trace.deinit();
        try expectNoPlantedSecret(&trace);
        const ta = trace.arena.allocator();
        const record = try trace.one("subagent");
        inline for (.{ "name", "model", "effort" }) |field| {
            if (name.len == 0) {
                try expectAbsent(record, field);
            } else {
                try std.testing.expectEqualStrings(try text_utils.dupeValidUtf8(ta, name), try testString(record, field));
            }
        }
        const masked = try text_utils.maskSecretsCutShort(ta, text);
        const kept = text_utils.utf8PrefixByBytes(masked, subagent_text_max_bytes);
        inline for (.{ "last_reason", "title", "status" }) |field| {
            try std.testing.expectEqualStrings(try text_utils.dupeValidUtf8(ta, kept), try testString(record, field));
            if (kept.len < masked.len) {
                try std.testing.expectEqual(@as(i64, @intCast(masked.len)), try testInt(record, field ++ "_bytes"));
            } else try expectAbsent(record, field ++ "_bytes");
        }
        const task = text_utils.utf8PrefixByBytes(try text_utils.maskSecretsCutShort(ta, turn.prompt()), subagent_text_max_bytes);
        if (task.len == 0) {
            // The ring kept nothing, such as a first word that holds a URL.
            try expectAbsent(record, "task");
        } else {
            try std.testing.expectEqualStrings(try text_utils.dupeValidUtf8(ta, task), try testString(record, "task"));
        }
        try std.testing.expectEqual(@as(i64, @intCast(prompt.len)), try testInt(record, "task_bytes"));
        try std.testing.expectEqual(@as(i64, 1), try testInt(try trace.one("subagent_turn"), "subagent_id"));
    }
}

/// The most bytes of an input that `fuzzSubagentText` reads. A saved input past it
/// reads as empty.
const subagent_task_line_buffer_bytes = 512;

fn fuzzSubagentText(_: void, smith: *std.testing.Smith) !void {
    var buffer: [subagent_task_line_buffer_bytes]u8 = undefined;
    const len = smith.slice(&buffer);
    try checkSubagentText(buffer[0..len]);
}

fn recordTraceTestCall(
    name: []const u8,
    outcome: diagnostics.ToolCallOutcome,
    call_id: []const u8,
    arguments_json: []const u8,
    model_output: []const u8,
) void {
    diagnostics.recordToolCallResult(.{
        .name = name,
        .arguments_json = arguments_json,
        .model_output = model_output,
        .outcome = outcome,
        .started_at_ms = io_mod.milliTimestamp(),
        .call_id = call_id,
        .dir = "/Users/example/project",
    });
}

/// A failed shell run that `tool_runtime` resolved to the user's startup
/// files, as it records one.
fn recordTraceTestRun(call_id: []const u8, arguments_json: []const u8, model_output: []const u8) void {
    diagnostics.recordToolCallResult(.{
        .name = "shell",
        .arguments_json = arguments_json,
        .model_output = model_output,
        .outcome = .command_failed,
        .started_at_ms = io_mod.milliTimestamp(),
        .call_id = call_id,
        .dir = "/Users/example/project",
        .reads_startup_files = true,
    });
}

fn traceTestShellView(state: []const u8) shell_snapshot.TraceView {
    var view: shell_snapshot.TraceView = .{ .state = state, .dirty = false, .names_total = 7 };
    view.redefined_buf[0] = .{ .name = "cat", .kind = .function };
    view.redefined_buf[1] = .{ .name = "ls", .kind = .alias };
    @memcpy(view.redefined_buf[1].target_buf[0..3], "eza");
    view.redefined_buf[1].target_len = 3;
    view.redefined_len = 2;
    return view;
}

/// A record's `redefined` list as `<name> <kind>[ <alias_of>];` entries.
fn testRedefined(arena: std.mem.Allocator, record: std.json.ObjectMap) ![]const u8 {
    const value = record.get("redefined") orelse return fieldProblem("redefined", error.TestFieldMissing);
    if (value != .array) return fieldProblem("redefined", error.TestFieldNotArray);
    var out: std.Io.Writer.Allocating = .init(arena);
    for (value.array.items) |item| {
        try out.writer.print("{s} {s}", .{ try testString(item.object, "name"), try testString(item.object, "kind") });
        if (item.object.get("alias_of")) |target| try out.writer.print(" {s}", .{target.string});
        try out.writer.writeByte(';');
    }
    return out.written();
}

fn testAutoReview(outcome: diagnostics.AutoReviewOutcome, call_id: []const u8, action: []const u8, rationale: []const u8) diagnostics.AutoReview {
    var review: diagnostics.AutoReview = .{ .at_ms = 1000, .elapsed_ms = 42, .outcome = outcome, .risk = if (outcome == .caution) .high else .none };
    @memcpy(review.call_id_buf[0..call_id.len], call_id);
    review.call_id_len = @intCast(call_id.len);
    @memcpy(review.tool_name_buf[0.."shell".len], "shell");
    review.tool_name_len = "shell".len;
    const kept_action = action[0..@min(action.len, review.action_buf.len)];
    @memcpy(review.action_buf[0..kept_action.len], kept_action);
    review.action_len = @intCast(kept_action.len);
    review.action_total_bytes = @intCast(action.len);
    const kept_rationale = rationale[0..@min(rationale.len, review.rationale_buf.len)];
    @memcpy(review.rationale_buf[0..kept_rationale.len], kept_rationale);
    review.rationale_len = @intCast(kept_rationale.len);
    review.rationale_total_bytes = @intCast(rationale.len);
    return review;
}

/// Records one review with `input` in every text field, writes it and git,
/// setting, and skill records that hold `input`, and checks each record is
/// one valid JSON line with its text bounded.
fn checkReviewAndSetupRecords(input: []const u8) !void {
    diagnostics.resetSession();
    defer diagnostics.resetSession();
    const outcomes = std.enums.values(diagnostics.AutoReviewOutcome);
    const outcome = outcomes[input.len % outcomes.len];
    diagnostics.recordAutoReview(.{
        .outcome = outcome,
        .risk = if (outcome == .clear or outcome == .caution) .high else .none,
        .reused = input.len % 2 == 1 and outcome == .caution,
        .elapsed_ms = 7,
        .call_id = input,
        .tool_name = input,
        .action_kind = input,
        .action = input,
        .reason = input,
        .rationale = input,
        .at_ms = 1_700_000_000_000,
    });
    const w = try TestWriter.create();
    defer w.destroy();
    try writeAutoReviews(&w.records);
    try writeGitParts(&w.records, .{ .in_git_repo = true, .branch = @constCast(input), .status = @constCast(input), .log = @constCast(input) });
    const entries = [_]settings_entries.Entry{.{ .key = input, .value = .{ .string = input }, .origin = .env, .variable = "VOUY_MODEL" }};
    try writeSettingRecords(&w.records, &entries, &.{}, input);
    const skills = [_]skill_runtime.Skill{.{ .name = input, .description = "", .path = input, .source = .workspace_agents }};
    const problems = [_]skill_runtime.SkillDiagnostic{.{ .path = input, .source = .workspace_agents, .scope = .candidate, .cause = .unreadable }};
    try writeSkillRecords(&w.records, &skills, &problems);

    var trace = try w.trace();
    defer trace.deinit();
    try std.testing.expectEqual(@as(usize, if (outcome == .clear) 0 else 1), trace.count("held_auto_review"));
    const review = try trace.nth("auto_review", 0);
    // An escaped byte is at most 4 bytes of text.
    try std.testing.expect((try testString(review, "call_id")).len <= 4 * 96);
    if (review.get("action")) |action| {
        try std.testing.expect(action.string.len <= 4 * 240);
        try std.testing.expectEqual(@as(i64, @intCast(input.len)), try testInt(review, "action_bytes"));
    }
    const line_bound = 4 * setup_line_max_bytes + " ... ( bytes)".len + 20;
    const git = try trace.one("git");
    try std.testing.expect((try testString(git, "branch")).len <= line_bound);
    const status = git.get("status").?.array.items;
    try std.testing.expect(status.len <= git_status_max_lines);
    for (status) |line| try std.testing.expect(line.string.len <= line_bound);
    const omitted: usize = if (git.get("status_lines_omitted")) |value| @intCast(value.integer) else 0;
    try std.testing.expectEqual(std.mem.count(u8, input, "\n") + 1, status.len + omitted);
    const setting = try trace.one("setting");
    try std.testing.expect((try testString(setting, "key")).len <= line_bound);
    try std.testing.expect((try testString(setting, "value")).len <= line_bound);
    try std.testing.expect((try testString(try trace.one("skill"), "name")).len <= line_bound);
    try std.testing.expect((try testString(try trace.one("skill_problem"), "path")).len <= line_bound);
}

/// The most bytes of an input that `fuzzReviewAndSetupRecords` reads. A saved input past it
/// reads as empty.
const trace_review_records_buffer_bytes = 2048;

fn fuzzReviewAndSetupRecords(_: void, smith: *std.testing.Smith) !void {
    var buffer: [trace_review_records_buffer_bytes]u8 = undefined;
    const len = smith.slice(&buffer);
    try checkReviewAndSetupRecords(buffer[0..len]);
}

/// Seeded text made of pieces that stress JSON escaping, UTF-8 repair, and
/// secret masking, with an occasional raw byte.
fn randomTraceText(random: std.Random, buf: []u8) []const u8 {
    const pieces = [_][]const u8{
        "a",    " ",        "\"",           "\\",       "\n",         "\r",        "\t",               "\x00",     "\x1f",
        "\x7f", "/",        "{",            "]",        "\u{e9}",     "\u{754c}",  "\u{1f600}",        "\u{2028}", "\xff",
        "\xc3", "\xe2\x94", "\xed\xa0\x80", "\xc0\x80", "exa_search", "PASSWORD=", "abcdefghijklmnop", "Bearer ",  "sk-",
    };
    var len: usize = 0;
    const count = random.uintAtMost(usize, 24);
    var byte: [1]u8 = undefined;
    for (0..count) |_| {
        const piece: []const u8 = if (random.uintLessThan(u8, 8) == 0) blk: {
            byte[0] = random.int(u8);
            break :blk &byte;
        } else pieces[random.uintLessThan(usize, pieces.len)];
        if (len + piece.len > buf.len) break;
        @memcpy(buf[len..][0..piece.len], piece);
        len += piece.len;
    }
    return buf[0..len];
}

/// Writes `input` through every string helper and checks what a reader gets.
fn checkTextRoundTrip(input: []const u8) !void {
    const w = try TestWriter.create();
    defer w.destroy();
    try w.records.begin("probe");
    try w.records.text("plain", input);
    try w.records.masked("masked", input);
    try w.records.text("neutral", try neutralized(w.records.arena, input));
    try w.records.beginArray("items");
    try w.records.itemText(input);
    try w.records.endArray();
    try w.records.end();
    try std.testing.expectEqual(@as(usize, 1), std.mem.count(u8, w.out.written(), "\n"));

    var trace = try w.trace();
    defer trace.deinit();
    const a = trace.arena.allocator();
    const record = try trace.one("probe");
    const plain = try text_utils.dupeValidUtf8(a, input);
    try std.testing.expectEqualStrings(plain, try testString(record, "plain"));
    try std.testing.expectEqualStrings(plain, record.get("items").?.array.items[0].string);
    const masked = try text_utils.dupeValidUtf8(a, try text_utils.maskSecretsCutShort(a, input));
    try std.testing.expectEqualStrings(masked, try testString(record, "masked"));
    const neutral = try testString(record, "neutral");
    try std.testing.expect(std.mem.count(u8, neutral, "web_search") >= std.mem.count(u8, input, "web_search"));
    if (std.unicode.utf8ValidateSlice(input)) try std.testing.expectEqualStrings(input, try testString(record, "plain"));
}

/// The most bytes of an input that `fuzzRecordText` reads. A saved input past it
/// reads as empty.
const trace_record_text_buffer_bytes = 2048;

fn fuzzRecordText(_: void, smith: *std.testing.Smith) !void {
    var buffer: [trace_record_text_buffer_bytes]u8 = undefined;
    const len = smith.slice(&buffer);
    try checkTextRoundTrip(buffer[0..len]);
}

/// The first `problem` record of `kind`, or null.
fn problemOfKind(trace: *const TestTrace, kind: []const u8) ?std.json.ObjectMap {
    for (trace.records) |record| {
        if (!std.mem.eql(u8, record.get("type").?.string, "problem")) continue;
        const found = record.get("kind") orelse continue;
        if (std.mem.eql(u8, found.string, kind)) return record;
    }
    return null;
}

/// Waits for the test's cancel, then writes the trace with the cancel still pending, as a job's write that
/// shutdown cancelled before it began (R7.3).
fn writeTraceInTask(io: std.Io, alloc: std.mem.Allocator, dir: []const u8, contents: []const u8) anyerror!WrittenTrace {
    var never_set: std.Io.Event = .unset;
    never_set.wait(io) catch |err| switch (err) {
        error.Canceled => {
            io.recancel();
            return writeTraceIn(alloc, dir, contents);
        },
    };
    unreachable; // nothing sets `never_set`
}

fn deleteWhileCancelRequested(io: std.Io, path: []const u8) error{Canceled}!void {
    var never_set: std.Io.Event = .unset;
    never_set.wait(io) catch |err| switch (err) {
        error.Canceled => {
            io.recancel();
            deleteTraceFile(path, "test trace file left");
            return io.checkCancel();
        },
    };
    unreachable; // nothing sets `never_set`
}

