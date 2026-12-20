# Changelog

All notable changes to Vouy are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.30] - 2026-12-19

### Added
- **Built-in Native Design & Anti-Slop Engine** (`app/src/design_tools.rs`, `app/src/engine.rs`, `app/src/app.rs`): Registered `font_pair_search`, `motion_preset`, `generate_icon_svg`, and `reference_search` natively inside `libvouy.tools` with zero external MCP setup required.
- **Built-in Design, Motion & Audit Skills** (`app/src/bundled_skills.rs`, `PACK_VERSION = "1.2.1"`): Added `vouy-design-motion`, `vouy-motion-lab`, `vouy-icon-craft`, and `vouy-ui-audit` — enforcing adaptive brand intensity (vivid, surreal collage, 3D, experimental, or editorial), rare foundry fonts (`Clash Display`, `Cabinet Grotesk`, `Switzer`, `Satoshi`, `Bricolage Grotesque`, `Big Shoulders Display`, `Fraunces`, `Instrument Serif`), bespoke geometric SVG icons, non-linear GPU-safe motion, and hard anti-AI-slop bans (no inner shadows, nested card borders, pill clusters, gradient-highlighted headline text, wide-tracked thin uppercase kickers, indicator dots, or Lucide icons).
- **Low-Token Design Rules in Core System Prompt** (`src/builtins/system_prompt.md`): Added a concise `# Design, motion, and anti-slop (UI work)` contract applied across all languages and frameworks (Web, Desktop, Mobile).
- **Universal Anti-AI-Slop Linter & MCP Wrapper** (`scripts/vouy-ui-lint.ts`, `scripts/vouy-design-mcp.ts`): Zero-dependency Bun linter scanning `html`, `css`, `scss`, `ts`, `tsx`, `js`, `jsx`, `vue`, `svelte`, `astro`, `swift`, `rs`, `dart`, and `kt`, plus a standalone stdio MCP wrapper for external agents.
- **Built-in Visual Self-Review Blueprint** (`docs/builtin-design-engine.md`): Documented the offscreen `preview_audit` pipeline using existing `libvouy.tools` + `contentType: "rich"` inline desktop/mobile PNG vision responses.
- **Built-in Cross-Device Skills Pack** (`app/src/bundled_skills.rs`): Bundled 7 version-managed skills installed non-destructively into `~/.vouy/skills/vouy-*` on startup and exposed through `bundled_skills::catalog()`:
  - `vouy-cross-device` — Native workflows across macOS, Windows, Linux, iOS Simulator, and remote hosts.
  - `vouy-office-suite` — Creating `.xlsx` spreadsheets (with formulas and charts), `.docx` reports, `.pptx` slide decks, and `.pdf` briefs for native preview and Folios.
  - `vouy-sites-builder` — End-to-end `/sites` workflow for building, live-previewing, verifying, and deploying responsive web pages.
  - `vouy-tides-automation` — Creating, scheduling, testing, and running recurring Tides automations with the native `tides` tool.
  - `vouy-attention-planner` — Breaking down projects, managing tasks, and maintaining notes in My Attention with the native `attention` tool.
  - `vouy-mcp-mastery` — Fast MCP server discovery and setup from LobeHub, Smithery, GitHub, and npm.
  - `vouy-deep-engineering` — Structured architecture, root-cause debugging, parallel verification, and refactoring.
- **Smart Task & Chat Title Refinement** (`app/src/greet.rs`): Added `smart_title(prompt, reply_hint)` to generate concise task titles immediately and refine generic prompts once the first assistant response arrives.
- **Cross-Platform Path Normalization & Project Cleanup** (`app/src/threads.rs`): Added `norm_path`, `is_hidden`, `forget`, and `delete_thread_row` for consistent sidebar project state across operating systems.
- **Launch & Promotion Playbook** (`docs/PROMOTION_PLAN.md`): Added a practical launch plan covering Hacker News, Reddit, X, Product Hunt, short-form demos, and launch-week rollout.

### Changed
- **Improved Task & Chat Title Generation** (`app/src/greet.rs`): Updated `short_title` to handle fenced code blocks, URLs (extracting hostnames), Unix/Windows file paths (extracting basenames), slash commands (`/sites`, `/plan`, `/goal`, `/forge`), `@mentions`, `$skills`, and multi-line prompts. Strips conversational filler while keeping action verbs, truncates cleanly at word boundaries up to 48 characters, and trims trailing prepositions and articles.
- **macOS Browser Preview Corners & Compositing** (`app/apple/preview.swift`): Switched `WKWebView` to opaque compositing (`drawsBackground = true`) with continuous 12px rounded corners (`cornerRadius = 12`, `masksToBounds = true`, `cornerCurve = .continuous`) matching the GPUI viewport and light/dark surface background colors.

### Fixed
- **Windows & Cross-Platform Sidebar Project Hiding/Deletion** (`app/src/threads.rs`): Normalized paths across `hidden`, `set_hidden`, `is_hidden`, `remember`, `forget`, `last_cwd`, `display_name`, and `build` (stripping `\\?\` / `\\?\UNC\`, converting `\` to `/`, normalizing drive-letter casing, and trimming trailing slashes) so hiding or removing a folder sticks reliably on Windows and never splits duplicate project groups.
- **Thread Deletion & Title Persistence** (`app/src/threads.rs`): Hardened `threads::delete` and `threads::persist_title` to create `~/.vouy/sessions/v2` when missing, open `index.jsonl` with `.create(true).append(true)`, ensure a trailing newline before appending, retry up to 5 times (50ms backoff) on Windows sharing violations, clear deleted threads from SQLite cache and archive state, and remove `~/.vouy/sessions/v2/<id>` best-effort.

## [0.1.28] - 2026-12-19

### Highlights
- Improved the CLI bridge, MCP marketplace browsing, Telegram bot integration, and mobile companion support.
- Refined the worked-steps dropdown, shimmer loading states, skills management, and marketplace layout.
- Added Crew Pets persistence and updated licensing notices across the desktop app, CLI, engine, and SDK.
- Fixed Windows session persistence, profile ACL inheritance, and staged file closing during session publication.
- Streamlined provider setup and first-launch onboarding.
