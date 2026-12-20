#![allow(dead_code)]

use std::path::Path;

const MANAGED_VERSION_FILE: &str = ".vouy-managed-version";
pub const PACK_VERSION: &str = "1.0.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundledSkill {
    pub slug: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub category: &'static str,
    pub version: &'static str,
    pub content: &'static str,
}

static CATALOG: &[BundledSkill] = &[
    BundledSkill {
        slug: "vouy-cross-device",
        name: "vouy-cross-device",
        description: "Smart workflows across macOS, Windows, Linux, and iOS Simulator — native tools, path handling, shells, notifications, and remote engine.",
        category: "System",
        version: PACK_VERSION,
        content: SKILL_CROSS_DEVICE,
    },
    BundledSkill {
        slug: "vouy-office-suite",
        name: "vouy-office-suite",
        description: "Create and edit real .xlsx spreadsheets with formulas and charts, .docx reports, .pptx decks, and .pdf briefs, and showcase them in Preview/Folios.",
        category: "Productivity",
        version: PACK_VERSION,
        content: SKILL_OFFICE_SUITE,
    },
    BundledSkill {
        slug: "vouy-sites-builder",
        name: "vouy-sites-builder",
        description: "End-to-end /sites workflow — design, build, live-preview, verify, and deploy modern responsive websites.",
        category: "Web",
        version: PACK_VERSION,
        content: SKILL_SITES_BUILDER,
    },
    BundledSkill {
        slug: "vouy-tides-automation",
        name: "vouy-tides-automation",
        description: "Design, schedule, test, and run recurring Tides automations using the native tides tool.",
        category: "Automation",
        version: PACK_VERSION,
        content: SKILL_TIDES_AUTOMATION,
    },
    BundledSkill {
        slug: "vouy-attention-planner",
        name: "vouy-attention-planner",
        description: "Use the native attention tool (My Attention pages, todos, and databases) to break down goals, track tasks, and maintain project knowledge bases.",
        category: "Planning",
        version: PACK_VERSION,
        content: SKILL_ATTENTION_PLANNER,
    },
    BundledSkill {
        slug: "vouy-mcp-mastery",
        name: "vouy-mcp-mastery",
        description: "Fast, zero-friction MCP server discovery and setup across LobeHub, Smithery, GitHub, and npm without wasting turns.",
        category: "Extensions",
        version: PACK_VERSION,
        content: SKILL_MCP_MASTERY,
    },
    BundledSkill {
        slug: "vouy-deep-engineering",
        name: "vouy-deep-engineering",
        description: "Disciplined architecture, root-cause debugging, parallel verification, and clean refactoring for hard software engineering tasks.",
        category: "Engineering",
        version: PACK_VERSION,
        content: SKILL_DEEP_ENGINEERING,
    },
];

/// Return the built-in catalog of bundled cross-device skills for `$` autocomplete and Extensions UI.
pub fn catalog() -> &'static [BundledSkill] {
    CATALOG
}

/// Install or update bundled `vouy-*` skills into `~/.vouy/skills` non-destructively.
/// Fast and idempotent: skips disk writes when the managed version marker already matches,
/// and never overwrites a user-owned folder that lacks `.vouy-managed-version`.
pub fn ensure_bundled_skills() {
    let dir = crate::config::skills_dir();
    ensure_bundled_skills_in(&dir);
}

pub fn ensure_bundled_skills_in(skills_root: &Path) {
    if std::fs::create_dir_all(skills_root).is_err() {
        return;
    }
    for skill in CATALOG {
        let dir = skills_root.join(skill.slug);
        let skill_md = dir.join("SKILL.md");
        let marker = dir.join(MANAGED_VERSION_FILE);

        if dir.exists() {
            // Respect user-customized skills that do not carry our managed marker.
            if !marker.is_file() {
                continue;
            }
            if skill_md.is_file()
                && let Ok(current) = std::fs::read_to_string(&marker)
                && current.trim() == skill.version
            {
                continue;
            }
        } else if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }

        if std::fs::write(&skill_md, skill.content).is_ok() {
            let _ = std::fs::write(&marker, format!("{}\n", skill.version));
        }
    }
}

const SKILL_CROSS_DEVICE: &str = r#"---
name: vouy-cross-device
description: Smart workflows across macOS, Windows, Linux, and iOS Simulator — native tools, path handling, shells, notifications, and remote engine.
version: 1.0.0
---

# Vouy Cross-Device Workflows

Use this skill whenever a task spans macOS, Windows, Linux, iOS Simulator, or a connected Vouy remote engine.

## 1. Detect the Environment First
- Check the active OS, architecture, and shell before running platform-specific commands.
- **macOS**: Prefer `zsh`, `pbcopy`/`pbpaste`, `open`, `xcrun simctl`, `swiftc`, and `brew`.
- **Windows**: Prefer PowerShell (`pwsh` or `powershell`) with `-NoProfile`, `winget`, and explicit UTF-8 encoding (`[Console]::OutputEncoding = [Text.UTF8Encoding]::UTF8`). Avoid assuming POSIX utilities like `grep`, `sed`, or `awk` exist.
- **Linux**: Check whether the desktop is Wayland or X11 before clipboard or window commands (`wl-copy` vs `xclip`/`xsel`, `xdg-open`).

## 2. Path & Line-Ending Hygiene
- Never hardcode `/` or `\` separators in cross-platform code; use `std::path::PathBuf` (Rust), `path.join` (JS/TS), or `pathlib.Path` (Python).
- On Windows, handle extended-length prefixes (`\\?\`), drive-letter casing (`C:` vs `c:`), and file-locking (close handles before rename/delete, retry briefly on sharing violations).
- Preserve existing line endings (`LF` vs `CRLF`) when editing files in cross-platform repos.

## 3. iOS Simulator & Companion Workflows
- List available runtimes and booted devices via `xcrun simctl list devices available` before launching builds.
- Capture simulator screenshots cleanly (`xcrun simctl io booted screenshot <path>`) to verify UI changes visually.
- When running against a remote Vouy engine or companion device, keep artifact paths relative to the workspace and verify port bindings (`127.0.0.1` vs `0.0.0.0`) intentionally.

## 4. Native Notifications & Non-Blocking Feedback
- For long-running builds, tests, or deploys, report concise progress milestones and avoid blocking the user on interactive prompts that hang headless shells.
"#;

const SKILL_OFFICE_SUITE: &str = r#"---
name: vouy-office-suite
description: Create and edit real .xlsx spreadsheets with formulas and charts, .docx reports, .pptx decks, and .pdf briefs, and showcase them in Preview/Folios.
version: 1.0.0
---

# Vouy Office Suite & Folios

Use this skill when creating, editing, or polishing business documents: `.xlsx`, `.docx`, `.pptx`, and `.pdf`.

## 1. Real Native Formats (Never Fake CSV/TXT)
- **Spreadsheets (`.xlsx`)**: Use `openpyxl` or `xlsxwriter` (Python) or `exceljs` (Node). Always include real Excel formulas (`=SUM(...)`, `=AVERAGE(...)`, `=IF(...)`, `=XLOOKUP(...)`), number formats (`$#,##0`, `0.0%`), frozen header rows, auto-fitted column widths, clean alternating row shading, and embedded native charts where appropriate.
- **Reports (`.docx`)**: Use `python-docx` or `docx` (Node). Structure with consistent heading hierarchy, styled tables, callout boxes, page margins, and clean typography.
- **Presentations (`.pptx`)**: Use `python-pptx` or `pptxgenjs`. Enforce generous whitespace, 16:9 widescreen layout, max 3-5 concise bullets per slide, visual contrast, and native charts/tables rather than dense walls of text.
- **PDF Briefs (`.pdf`)**: Generate clean HTML/CSS print layouts rendered via headless browser / WeasyPrint, or `reportlab`, with explicit `@page` margins, page numbers, and crisp vector typography.

## 2. Verification & Preview/Folios Showcase
- After generating a document, verify it opens cleanly and has zero formula errors (`#REF!`, `#DIV/0!`, `#VALUE!`) or clipped layouts.
- Save outputs in a predictable workspace location (e.g., `deliverables/` or the user's requested path) and open or reference the file so the user can inspect it immediately in Vouy's built-in Preview / Folios pane.

## 3. Data Integrity
- Never fabricate metrics when the user provided source data; label any illustrative or projected numbers clearly as projections.
"#;

const SKILL_SITES_BUILDER: &str = r#"---
name: vouy-sites-builder
description: End-to-end /sites workflow — design, build, live-preview, verify, and deploy modern responsive websites.
version: 1.0.0
---

# Vouy `/sites` Builder

Use this skill for end-to-end website design, implementation, live preview, visual QA, and deployment.

## 1. Design Direction Before Code
- Establish a cohesive visual identity before writing markup: color tokens (surface, ink, accent, muted), typography pairing, spacing scale, and responsive breakpoints (mobile, tablet, desktop).
- Avoid generic template aesthetics: craft an intentional hero hierarchy, tactile hover/focus states, crisp SVG iconography, and balanced negative space.

## 2. Fast Modern Architecture
- Match stack complexity to the request:
  - Single-page marketing / landing / portfolio: clean semantic HTML + modern CSS + lightweight JS (or Vite + React/Tailwind if interactive state is needed).
  - Multi-page app or dynamic site: framework already present in the repo, or Vite/Next/Astro as requested.
- Ensure semantic landmarks (`<header>`, `<main>`, `<section>`, `<footer>`), accessible contrast ratios, keyboard focus rings, and responsive layout with zero horizontal overflow.

## 3. Live Preview & Visual Verification
- Start the local dev server and open it in Vouy's built-in Browser Preview so the user sees live progress immediately.
- Verify the rendered page for:
  - Zero console errors or failed network assets.
  - Clean layout across desktop and narrow viewports.
  - Working navigation, forms, tabs, and interactive controls.

## 4. Production Build & Deploy Readiness
- Run the production build (`npm run build` / `bun run build`) and verify clean output with no broken relative asset paths before handing off or deploying.
"#;

const SKILL_TIDES_AUTOMATION: &str = r#"---
name: vouy-tides-automation
description: Design, schedule, test, and run recurring Tides automations using the native tides tool.
version: 1.0.0
---

# Vouy Tides Automations

Use this skill when building, scheduling, testing, or debugging recurring workflows with Vouy's native `tides` tool.

## 1. Design Resilient Automations
- Give every Tide a clear, descriptive name, an explicit workspace/directory, and a self-contained prompt that does not rely on ephemeral chat context.
- Specify exact inputs, expected output format, and failure behavior (e.g., what to do if an API is unreachable or there are no new items to report).
- Choose an appropriate schedule (cron expression or interval) and confirm timezone expectations with the user when wall-clock timing matters.

## 2. Use the Native `tides` Tool
- Always inspect existing Tides before creating a new one to avoid duplicates.
- Prefer creating/updating Tides via the native `tides` tool rather than ad-hoc OS cron/launchd scripts unless the user explicitly asks for system-level cron.

## 3. Test Before Trusting
- Dry-run or trigger a manual test execution right after creating or editing a Tide.
- Inspect the run output and logs to confirm:
  - Required credentials, CLI tools, and paths resolve cleanly in the non-interactive Tide environment.
  - Output is concise, actionable, and free of noisy boilerplate.
"#;

const SKILL_ATTENTION_PLANNER: &str = r#"---
name: vouy-attention-planner
description: Use the native attention tool (My Attention pages, todos, and databases) to break down goals, track tasks, and maintain project knowledge bases.
version: 1.0.0
---

# Vouy My Attention Planner

Use this skill to organize complex goals, roadmaps, research notes, and task trackers inside Vouy's native **My Attention** workspace using the `attention` tool.

## 1. Structure Knowledge Cleanly
- **Pages**: Use for specs, architecture decisions, meeting notes, and living project briefs. Keep headings scannable and link related items.
- **Todos / Tasks**: Break ambiguous goals into concrete, verb-led deliverables with clear acceptance criteria and priority/status.
- **Databases**: Use structured rows and typed columns (Status, Priority, Owner, Due Date, Area, Links) for backlogs, content calendars, bug trackers, and CRM/launch boards.

## 2. Keep State Synchronized
- Before creating a new page or database, inspect existing My Attention items so you extend the user's current structure instead of creating fragmented duplicates.
- Update task statuses as milestones complete so My Attention stays a truthful single source of truth.

## 3. Actionable Decomposition
- When breaking down a large goal:
  1. Define the target outcome in 1-2 sentences.
  2. Group work into 3-5 logical milestones.
  3. List concrete next actions that can be executed immediately.
"#;

const SKILL_MCP_MASTERY: &str = r#"---
name: vouy-mcp-mastery
description: Fast, zero-friction MCP server discovery and setup across LobeHub, Smithery, GitHub, and npm without wasting turns.
version: 1.0.0
---

# Vouy MCP Mastery

Use this skill when discovering, installing, configuring, or troubleshooting Model Context Protocol (MCP) servers in Vouy.

## 1. Fast Discovery Without Wasted Turns
- Identify the exact service or capability needed (e.g., Postgres, Linear, Notion, Figma, Playwright, GitHub, Cloudflare).
- Prefer official or widely maintained packages from npm (`@modelcontextprotocol/server-*`, vendor official packages), Smithery, LobeHub MCP directory, or verified GitHub repos.
- Check prerequisites (`node`/`npx`, `uvx`/`python`, `docker`) in a single quick check before writing config.

## 2. Clean Configuration & Secret Hygiene
- Configure stdio or HTTP/SSE MCP servers cleanly in Vouy's MCP settings with explicit `command`, `args`, and `env` keys.
- Never hardcode or echo real API keys/tokens into chat logs or committed repo files; prompt the user to supply secrets via environment variables or Vouy's secure settings UI.
- On Windows, account for `cmd /c npx ...` or resolved executable paths when spawning stdio MCP servers if `npx` is a `.cmd` shim.

## 3. Smoke-Test Immediately
- Verify the MCP server starts cleanly, completes handshake/tool listing, and responds to one read-only tool call before declaring setup complete.
- If startup fails, inspect stderr for missing runtime, wrong package name, or invalid env var and fix directly.
"#;

const SKILL_DEEP_ENGINEERING: &str = r#"---
name: vouy-deep-engineering
description: Disciplined architecture, root-cause debugging, parallel verification, and clean refactoring for hard software engineering tasks.
version: 1.0.0
---

# Vouy Deep Engineering

Use this skill for complex architecture, stubborn bugs, performance regressions, concurrency issues, and multi-file refactors.

## 1. Understand Before Editing
- Read the surrounding module, call sites, data flow, and tests before proposing changes.
- Form a falsifiable hypothesis for any bug; reproduce it or trace the exact invariant violation before patching. Never ship blind symptom-masking workarounds.

## 2. Disciplined Implementation
- Make minimal, well-scoped, idiomatic changes that match the repository's existing patterns and error-handling conventions.
- Watch out for edge cases: empty inputs, Unicode/UTF-8 boundaries, cross-platform paths, race conditions, lock ordering, resource cleanup, and backward compatibility of persisted state.
- Avoid over-engineering: prefer clear, composable functions over unnecessary abstraction layers.

## 3. Parallel Verification & Proof
- Run the fastest targeted checks first (`cargo test <module>`, `cargo check`, `bun test`, `pytest -k ...`, typecheck/lint), then broader suite verification.
- Add focused regression tests for every bug fix and non-trivial behavior change.
- Report concrete verification results honestly — never claim tests passed without running them.
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_contains_seven_cross_device_skills() {
        let items = catalog();
        assert_eq!(items.len(), 7);
        for item in items {
            assert!(item.slug.starts_with("vouy-"));
            assert!(item.content.contains(&format!("name: {}", item.name)));
            assert!(item.content.contains("description:"));
        }
    }

    #[test]
    fn ensure_bundled_skills_installs_updates_and_respects_user_owned() {
        let root = std::env::temp_dir().join(format!(
            "vouy-bundled-skills-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // Pre-create a user-owned skill with the same slug (no managed version marker)
        let custom_dir = root.join("vouy-cross-device");
        std::fs::create_dir_all(&custom_dir).unwrap();
        std::fs::write(custom_dir.join("SKILL.md"), "USER CUSTOM SKILL").unwrap();

        ensure_bundled_skills_in(&root);

        // User-owned skill must NOT be overwritten
        assert_eq!(std::fs::read_to_string(custom_dir.join("SKILL.md")).unwrap(), "USER CUSTOM SKILL");
        // Other managed skills must be installed with SKILL.md and marker
        let sites_dir = root.join("vouy-sites-builder");
        assert!(sites_dir.join("SKILL.md").is_file());
        assert_eq!(std::fs::read_to_string(sites_dir.join(MANAGED_VERSION_FILE)).unwrap().trim(), PACK_VERSION);

        // Simulate older managed version -> should update
        std::fs::write(sites_dir.join("SKILL.md"), "OLD CONTENT").unwrap();
        std::fs::write(sites_dir.join(MANAGED_VERSION_FILE), "0.9.0\n").unwrap();
        ensure_bundled_skills_in(&root);
        assert!(std::fs::read_to_string(sites_dir.join("SKILL.md")).unwrap().contains("Vouy `/sites` Builder"));
        assert_eq!(std::fs::read_to_string(sites_dir.join(MANAGED_VERSION_FILE)).unwrap().trim(), PACK_VERSION);

        let _ = std::fs::remove_dir_all(&root);
    }
}
