# Vouy feature decisions

## Keep in this build

| Feature | What changed | How to check it |
| --- | --- | --- |
| Character Alpha | Off by default, including upgrades with a saved character. Crew uses initials. | Opt in under Appearance and reset appearance. Confirm that all character art disappears. |
| Queue controls | Pause pending Crew turns without interrupting the current one. | Pause a queue, remove a message and resume. |
| Quiet diagnostic output | Crew drains stderr while retaining the last 8 KiB. A failed process with partial text reports an error. | Check a noisy process, a failed turn and cancellation during silence. |
| Pixel Horizon | A blue ASCII horizon fades into the canvas. Hover to move the letters or click for a wave. The field settles back automatically. | Try both themes, switch on reduced motion, then open a conversation. |
| Personal welcome | English greetings rotate between general and role-specific prompts. With memory and Use my name enabled, some show a short local account name. | Turn off memory to stop using the name and role. Hide the title to remove the greeting. |
| Quiet setup | Shorter entrance motion and a capped delay for long provider lists. | Compare the last option with the first on a long list. |
| Console summary | Show the latest 200 entries, grouping adjacent repeats. Fix errors prepares up to eight distinct recent errors, 500 characters each. | Repeat a failing request, open Console and inspect the draft before sending it. |
| Browser inspection | Return up to 24 distinct console rows and 4,096 characters of console text. | Verify the newest messages survive a noisy log. DOM data has a separate path. |
| Focused review | Default to one model. Allow up to three on explicit requests. Skip duplicate endpoint and model pairs. | Check a single review, provider aliases and a four-model request against local mock providers. |
| Crew routing | Reject unknown named teammates and oversized groups. Exclude repeated trailing delegation messages from history. | Try a misspelled name. Confirm no substitute starts work. |
| Small-context Crew | Apple on-device agents receive the last three history entries. Other agents receive up to six. | Compare a follow-up that needs the previous turn with one that needs an older decision. |

## Remove

- Liquid Glass on the greeting and the separate animated color sweep. Keep sidebar transparency independent.
- Repeated full console dumps and mandatory checklist updates for small tasks.
- Silent substitution of a different teammate when an explicitly named agent is missing.

## Approve for a local pilot

| Proposal | Decision criterion |
| --- | --- |
| Run receipt | Show actual provider usage, tools, elapsed time and retry count. Mark missing cost data as unknown. |
| Shared Crew budget | Reserve a portion of one parent budget before each delegation. Test cancellation and simultaneous requests. |
| Replay bench | Compare identical tasks in clean worktrees. Measure completion, elapsed time, peak memory, tokens and billed cost. |
| Console privacy | Preview redactions of credentials, cookies and identifiers before logs leave the machine. |
| Resume checkpoint | Reuse verified steps after interruption only if their inputs are unchanged. |
| Preferred name | Let users choose a display name independently from the Mac login and memory settings. |

## Hold

- Automatic multi-model voting on every task. It multiplies billed requests.
- Unattended retries after a tool writes files. Check the resulting state first.
- Claims of outperforming other coding tools. Require the same tasks, budgets and verification criteria across products.

## Release checks

Run the desktop tests with a clean home directory. Exercise Crew history, duplicate consultations and long Unicode errors. Check the engine step and context limits separately. For a quality comparison, use a one-page greeting, a failing regression test, and a two-agent handoff. Inspect the resulting files and run the relevant checks before counting a success.

See [run limits](run-limits.md) for what the desktop budget covers. A consultation cap limits requests per call. It does not impose a shared monetary limit across agents.
