# Built-in Design Engine & Visual Self-Review Blueprint

Grounded in Vouy's existing `libvouy.tools` + `contentType: "rich"` vision pipeline (zero changes needed to Zig `src/builtins/tools.zig` SHA-256 contract or `src/acp/prompt.zig`).

## Architecture
- `app/src/design_tools.rs` (created): Native Rust implementations of `font_pair_search`, `motion_preset`, `generate_icon_svg`, and `reference_search` (zero external MCP/Bun dependency).
- `app/src/preview.rs` + `app/apple/preview.swift`: Add offscreen `@_cdecl("vouy_preview_audit_viewport")` -> `audit_viewport(url, width, height, wait_ms, out_png)` returning overflow, broken images, loaded fonts, console errors, and PNG path.
- `app/src/engine.rs`: Register `preview_audit` + the 5 design tool schemas in `Engine::initialize()`.
- `app/src/app.rs`: Dispatch those tool names inside `method == "libvouy/tool_call"`. `preview_audit` returns `contentType: "rich"` with base64 desktop (`1440×900`) + mobile (`390×844`) PNGs directly into the agent's turn for automatic visual self-critique & repair.

## Companion Scripts (Dev / External Hosts)
- `scripts/vouy-ui-lint.ts`: Cross-framework anti-AI-slop linter (`html`, `css`, `scss`, `ts`, `tsx`, `js`, `jsx`, `vue`, `svelte`, `astro`, `swift`, `rs`, `dart`, `kt`).
- `scripts/vouy-design-mcp.ts`: Standalone Bun stdio MCP wrapper for external agents.
