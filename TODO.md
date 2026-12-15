# Vouy checklist

Everything asked for, in one place. "Not done yet" is the list of what is left. Everything below it is done.

## Not done yet

### Big features
- [x] In-app browser the agent can see: screenshots, console errors, DOM inspect, click-to-inspect element picker (`browser_inspect`, `browser_screenshot` host tools + Browser Console drawer & Inspect toggle)
- [x] macOS iOS Simulator: embedded iPhone bezel preview with lightweight JPEG live frames, last-device persistence, bottom screenshot strip, sidebar toggle, and `ios_simulator` host tool (only shown on macOS when Xcode simulators are installed)
- [x] Browser-style right-panel tabs with `+` dropdown picker (loads only open tabs)
- [x] Computer use: the agent controls apps on the Mac (`computer_use` host tool, gated by Settings → Agent & Runtime → Computer use)
- [x] Team models: several models working on one task at once (`team_ask` parallel multi-model host tool, Settings → Agent & Runtime → Agent Team)
- [x] Folios: a space where the agent creates and updates documents, specs, and pages (`folio` host tool + Folios right-panel tab with Copy, Save, Delete)
- [x] Cost per task (estimated cost per model and per task in Settings → Usage)
- [ ] Vouy anywhere: `vouy serve` on an always-on machine, tasks keep running with the laptop off (plan in docs/remote-engine.md)
- [ ] Triggers: start a Tide from a webhook, email, calendar event or mention

### Platforms
- [ ] Built-in browser on Linux and Windows (WebView2 / WebKitGTK); today macOS only, others open the system browser
- [ ] Menu bar / tray icon on Linux and Windows
- [ ] Build and run the Windows .exe and installer on a real Windows PC
- [ ] Port the Zig engine to Windows (in progress). Check with `zig build app-lib -Dtarget=x86_64-windows-msvc -Doptimize=Debug --prefix <tmp>`.
  - Done: file permissions (`src/win_permissions.zig` through `std_options_FilePermissions`, covers about 366 calls), signal handlers, setsid and chdir, argv and environment in `src/main.zig`, host name, MCP server process groups and kill
  - Left: waiting for child processes (`waitpid`, `W.IFEXITED`) in `src/mcp/io/process.zig`, `process_group.zig` and `child_wait.zig`; `poll` on pipes; then the shell tool, hooks, terminal and the MCP owner socket. About 28 files start, wait for or stop processes the Mac/Linux way, and each needs a real Windows version (WaitForSingleObject, GetExitCodeProcess, job objects), not a stub, or the agent cannot run commands on Windows
- [ ] Test the Linux build: window buttons, header clicks, drag, resize on GNOME and KDE
- [ ] More speed work: virtual list for very long chats, unload chats you have not opened in a while

### Sign-in and providers
- [ ] Hugging Face sign-in: needs a Vouy OAuth app registered on huggingface.co (its client id)
- [ ] Google Gemini sign-in: needs the Google OAuth client secret in `.google-oauth-client-secret`, then rebuild
- [ ] `vouy login openrouter` in the Zig CLI itself (shared keys already cover it)
- [ ] DeepSeek web sign-in (left for another agent, not started): use the free chat.deepseek.com account through a local OpenAI-compatible proxy, the way these GitHub projects do it. They reuse the web login token and solve DeepSeek's proof-of-work, and their own READMEs warn the account can be banned under DeepSeek's terms, so ask the owner before shipping it.
  - https://github.com/0xgetz/deepseek2api (Go, no dependencies, token pool)
  - https://github.com/Fly143/deepseek-free-api (Python, OpenAI and Anthropic APIs, tool calls, PoW solver)
  - https://github.com/anojndr/chat.deepseek.com-to-openai-api (FastAPI, no browser)
  - https://github.com/safe049/deepseek2api (Python, small)
  - https://github.com/afterburnerr/FreeDeepSeekAPI (Chrome cookie refresh)
  - Legit options today: OpenRouter's free DeepSeek models, or the DeepSeek API key provider
- Not possible: Qwen OAuth (free tier ended April 15, 2026), GitHub Models (retired 2026-07-30), Claude subscription, Qoder and Gemini CLI sign-in (terms)

### Smaller things
- [x] A nicer done sound shipped in the app (bundled warm chime in `app/assets/sounds/done.wav`, cross-platform playback, custom override supported)
- [ ] Old engine tests that still fail (session adapter v1 and permission tests, transcript notice link test)

## Done (latest pass)
- [x] Fixed Zig Windows-port compile error in `src/core/auth/browser_callback.zig` (`pointless discard` on macOS/Linux)
- [x] Fixed duplicate background notification bug in `app/src/app.rs` (second notification also ignored the notifications toggle)
- [x] Rendering speed & memory: lock-free `AtomicU8` cache for `reply_font()`, cached syntax-highlighted code blocks with Copy button in chat replies, pruned `shown_turns` and bounded `dir_cache` on idle session eviction
- [x] Cost per task and per model in Settings → Usage
- [x] Agent-visible Browser: WKWebView console log/error capture, PNG snapshots, DOM summary, click-to-inspect element overlay, Console drawer with "Fix errors" button, `browser_inspect` and `browser_screenshot` host tools
- [x] Folios: `folio` host tool + persistent `~/.vouy/folios/` storage + Folios tab in the right panel
- [x] Bundled harmonic done chime (`app/assets/sounds/done.wav`) across macOS, Linux, and Windows

## Done on Dec 15

- [x] Faster chats: long chats draw only the last 12 turns, with Show earlier to load more, so streaming stays smooth; no animation runs while idle
- [x] Sidebar and Settings icons 1.5 to 2 px bigger; the Settings icon 21 px
- [x] Projects stay after a restart, even a new or opened folder with no chat yet; Vouy reopens the last project you used
- [x] Notifications on macOS (real Vouy notifications, asks permission once) and Windows (toast): when a task finishes while you are in another app, when any task runs 2 minutes or longer, and when Vouy needs your OK or has a question
- [x] Auto update from vo.uy/agents (Settings, About), install script at vo.uy/agents/install
- [x] Crash reports kept local, with Show file and Copy report in Settings, About
- [x] Menu bar icon on macOS with Open, New task, Settings, Quit
- [x] Back and forward buttons, fork a chat, remember the last model, hooks, memory greetings

## Done on Dec 14

- [x] Closing the window and clicking the Dock icon opens Vouy again; on Windows and Linux closing the last window quits
- [x] Rename a project (sidebar project menu, display name only)
- [x] Route: when a model fails (rate limit, context too big, down), the same chat moves to the next model in your list and tries again (Settings, General, Route)
- [x] Bun build commands for Linux, Windows, and macOS; install commands are explicit opt-ins
- [x] Linux build setup detects Debian/Ubuntu, Fedora/RHEL, Arch/Manjaro, and openSUSE, installs native dependencies on request, and installs verified Zig/Rust under the user home when missing
- [x] Linux AppImage packaging and optional per-user install; Windows build dispatches the manual GitHub workflow and downloads artifacts
- [x] Window buttons drawn by Vouy on Linux and Windows (top right), Vouy wordmark top left
- [x] Linux build handoff documented in docs/linux-build-handoff.md

## Sign in without API keys

- [x] ChatGPT (Codex), Grok, OpenRouter, GitHub Copilot
- [x] Kimi Code: device-code sign-in at auth.kimi.com, copied from the official kimi-cli, token renews itself (not yet tried with a real account)
- [x] Ollama Cloud: Sign in runs `ollama signin`; cloud models listed from ollama.com and run through the local Ollama app
- [x] Xiaomi MiMo: account sign-in copied from MiMo Code (`mimo auth login`); the platform sends a key sealed to a one-time key pair

## Missing to make Vouy better

- [x] One command on Windows: `bun run build:windows` installs Build Tools, Windows SDK, Rust, Zig, NSIS, then builds Vouy.exe and VouySetup.exe (not yet run on a Windows PC)
- [x] Windows .exe icon (embedded when built on Windows) and Linux desktop file named uy.vo.app for the Wayland window icon
- [x] Link chips, tables, task lists
- [x] Site icons in link chips (fetched from each site, cached in ~/.vouy/cache/favicons), file chips that open in the Files panel, footnotes, math, GitHub callouts, super and subscript, definition lists, local images
- [x] Font choice for replies (Settings, General: Geist, System, Mono)
- [x] Provider error message: the engine already sends the provider's reason and the app shows it
- [x] Usage page (Settings, Usage: tokens per model and provider, last 7 days, all time)

## Done on Dec 13

- [x] Agent can ask questions with options (question card plus typed answer)
- [x] Agent keeps a visible to-do list (todo host tool, expandable above the composer)
- [x] Fixed: app tasks lost the built-in tools when the app added its own tool
- [x] Follow-up buttons under the last reply
- [x] Paste images into the composer
- [x] @ mentions for files, folders and connectors
- [x] Sidebar spinner for running tasks and a dot for finished-unseen ones
- [x] Search inside chats (titles and messages)
- [x] Archive tasks, with an Archived view
- [x] Spare engine warmed up for the next new task
- [x] Shortcut list on Cmd+/
- [x] Chat links open in the built-in browser; browser scrollbar hidden
- [x] Model picker: live OpenRouter, Ollama and custom API models, plus search
- [x] Providers: removed Use / In use and provider switching
- [x] Settings redesign: one list with new icons, cards, Back next to the window buttons
- [x] Built-in skills hidden from the Skills list
- [x] macOS disk image installer (app/installer/make-dmg.sh)

## Big features done

- [x] Usage page: tokens per provider and model

## Engine and agent

- [x] App runs the same Zig core engine as the CLI, built into one executable (`Vouy acp` children)
- [x] Tasks no longer spin forever when the model is unreachable or rate limited: 3 minute retry limit, then a visible error (the 5 hour Grok run was 264 rate-limit retries on the build before this fix)
- [x] Retry status ("Offline, retrying in 4s") shown in the chat with a stop hint
- [x] Generated task titles (engine titles the task after the first reply)
- [x] Apple on-device model writes files with real tool calls, no fallbacks, real 8K context
- [x] Second app copy no longer steals the Apple model's port
- [x] Skills stay private: the agent never lists or quotes them
- [x] CLI slash commands in the app: status, usage, cost, credits, doctor, version, mcp, hook, workspace, sessions, models, settings, skills, help, model, effort, fast, provider, permissions
- [x] Change model, effort, fast and permissions by typing `/model qwen3`, `/effort high`, `/fast on`, `/permissions auto`
- [x] App and CLI share sessions (same index; checked, both list the same sessions), skills and settings
- [x] Tides: scheduled tasks (every N minutes, hours, days, or daily at a time), sidebar page, `vouy tides` in the CLI, shared data
- [x] Each Tide has a permission level: Read only, Can edit files, Full access (set in the form, click to change on the row, `vouy tides access <id> <level>` in the CLI)
- [x] Tides keep running when the app is closed (background runner, optional LaunchAgent on macOS); a sleeping Mac runs missed Tides at wake
- [x] Tides background runner on Linux (systemd user unit) and Windows (Task Scheduler), not yet tried on those systems
- [x] Agent instructions rebuilt: understands long messages as a checklist, reads before editing, minimal additive changes, parallel tool calls, root-cause debugging, verifies with tests, compact repo trees, cleaner organized answers (shared by app and CLI)
- [x] Effort shows only for models that have it (engine sends each model's own levels)
- [x] Engine test build fixed: two session tests used a removed cancel API, and seven spec checks read files that were never added
- [x] Windows and Linux build commands (Windows exe still to run on a Windows PC)

## Chat and composer

- [x] Stop button is a filled square while running
- [x] Shimmer sweeps with no scaling
- [x] Lighter message text
- [x] Model selector with provider icons, names, and effort that shows only while hovering a model
- [x] Context ring with percentage, hover for tokens used
- [x] Errors show as a dismissible notice at the top, gone after 8 seconds
- [x] Plus, mode, model and send sit lower in the composer
- [x] Each chat keeps its own input and menus
- [x] No blue gradient in the chat
- [x] Popups without title labels (Project icon, Session mode, and so on)
- [x] Usage page (tokens per provider and model)
- [x] Sound when a task finishes (macOS Glass sound; drop a file at ~/.vouy/sounds/done.aiff to replace it)

## Sidebar and header

- [x] Project icon and colour picker
- [x] New task uses a compose icon (pen on a rounded square); settings is a rounded square with sliders
- [x] Brighter, easier to see icons
- [x] Sidebar scrolls
- [x] Delete a task (click twice), remove a project from the sidebar, pin and unpin
- [x] Collapse a project
- [x] New project folder with a name
- [x] Header "project / task" bigger and clickable to go back
- [x] Files explorer with syntax highlighting
- [x] Review tab with diffs, Tasks tab, Browser tab

## Extensions

- [x] Own Extensions page from the sidebar (not inside Settings)
- [x] Connectors catalog: 41 brands with real logos in 8 categories; 17 connect through official MCP servers (GitHub, Linear, Atlassian, Sentry, Vercel, Cloudflare, Supabase, Datadog, Figma, Canva, Webflow, Slack, Intercom, Stripe, HubSpot, Asana, Notion), the rest say Soon
- [x] Connector addresses checked: Linear, Sentry, Figma, GitHub confirmed; Cloudflare and Datadog corrected
- [x] Logos for Slack, Canva, 21st.dev and Paperclip (official files, made single-colour)
- [x] MCP servers: list, add (URL or command), remove, shared with the CLI
- [x] Skills (your own only), subagents (new from template), rules (global and project AGENTS.md) in one place
- [x] Import a skill from a git address (cloned into ~/.vouy/skills, so the CLI sees it too)
- [x] Hooks tab in Extensions: list, turn on, trust, enable and disable hooks through `vouy hook`

## Skills installed

- [x] 24 skills added to ~/.vouy/skills: Anthropic (frontend-design, canvas-design, theme-factory, web-artifacts-builder, brand-guidelines, algorithmic-art, webapp-testing, mcp-builder, skill-creator, doc-coauthoring, pdf, docx, xlsx, pptx), Vercel (web-design-guidelines, react-best-practices, composition-patterns, react-view-transitions), UI UX Pro Max (ui-ux-pro-max, design-system, ui-styling, banner-design, slides), Impeccable
- [x] Skill list in the prompt stays capped at 2% of the context window

## Providers and sign-in

- [x] Providers page with sign-in and API keys
- [x] Apple Intelligence on-device model
- [x] About 28 API-key providers: DeepSeek, xAI, Vercel AI Gateway, Xiaomi MiMo, Moonshot, Kimi Code, Z.ai and its Coding Plan, Qwen, MiniMax, Fireworks, DeepInfra, Hugging Face, Nebius, SambaNova, Cohere, Perplexity, Requesty and more
- [x] OpenRouter sign-in in the app (browser sign-in, key saved locally, sign out)
- [x] Keys shared with the CLI: providers the app saves a key for use `Vouy provider-key <name>`, so `vouy` uses the same keys. `Vouy login openrouter` signs in from a terminal
- Not possible: GitHub Models (retired 2026-07-30), Cloudflare (no sign-in for other apps), Copilot, Claude and Gemini CLI subscriptions (terms). DeepSeek, MiMo, Vercel and Kimi offer API keys only
- [x] Base URLs checked: MiniMax, MiMo, Nebius answer 401 without a key, Hugging Face and Vercel list models
- [x] Sign-in page in the browser: plain bold text "vouy", no V logo, normal fonts
- [x] "Woozlit" links to woozlit.com, "vouy" links to vo.uy

## Settings and system

- [x] 11 themes in Appearance, match the system, color picker for main color, background and text, background image, see-through sidebar switch, reset
- [x] Language picker, 20 languages
- [x] The name "Vouy" cannot be changed by a translation
- [x] Remove Hebrew
- [x] Skills moved out of Settings; internal skills hidden
- [x] Better Settings page
- [x] Settings switches for the done sound and keep awake (both on by default)
- [x] iMessage: text your phone when a task finishes (Settings, General, iMessage)
- [x] Keep the computer awake while a task runs
- [x] App menus at the top: Vouy, File, Edit, View, Window, Help

## Onboarding

- [x] Blue gradient welcome, theme, language, providers, notifications, done
- [x] No mascot, no wordmark bubble
- [x] Mascot floats above "Start with a project" when there is no project yet

## Brand

- [x] Logo and mascot: the dark blob with two tufts and sleepy eyes, used for the app icon and the menu bar
