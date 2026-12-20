#!/usr/bin/env bun
/**
 * vouy-design-mcp — Built-in zero-dependency Design & Motion MCP Server for Vouy.
 * Gives any model museum-grade typography, real Memorables reference lookup,
 * bespoke geometric SVG icons, 60fps motion primitives, and anti-AI-slop linting.
 *
 * Transport: MCP JSON-RPC 2.0 over stdio.
 * Run: bun scripts/vouy-design-mcp.ts
 */
import { existsSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = resolve(import.meta.dir, "..");
const CATALOG_PATH = resolve(ROOT, "design-reference/memorables/meta/all-works-catalog.json");
const LINTER_PATH = resolve(ROOT, "scripts/vouy-ui-lint.ts");

const FONT_PAIRINGS = [
  {
    mood: "editorial-brutalist",
    display: "Clash Display",
    body: "Switzer",
    source: "fontshare",
    tracking: "-0.04em",
    weights: "display 500-700 / body 400-600",
    css: "https://api.fontshare.com/v2/css?f[]=clash-display@500,600,700&f[]=switzer@400,500,600&display=swap",
  },
  {
    mood: "gallery-minimal",
    display: "Cabinet Grotesk",
    body: "Satoshi",
    source: "fontshare",
    tracking: "-0.045em",
    weights: "display 500-800 / body 400-500",
    css: "https://api.fontshare.com/v2/css?f[]=cabinet-grotesk@500,700,800&f[]=satoshi@400,500,700&display=swap",
  },
  {
    mood: "experimental-modern",
    display: "Bricolage Grotesque",
    body: "Archivo",
    source: "google",
    tracking: "-0.04em",
    weights: "display 500-800 / body 400-600",
    css: "https://fonts.googleapis.com/css2?family=Archivo:wght@400;500;600;700&family=Bricolage+Grotesque:wght@500;700;800&display=swap",
  },
  {
    mood: "print-luxury",
    display: "Instrument Serif",
    body: "Archivo",
    source: "google",
    tracking: "-0.03em",
    weights: "display 400 / body 400-600",
    css: "https://fonts.googleapis.com/css2?family=Archivo:wght@400;500;600&family=Instrument+Serif&display=swap",
  },
  {
    mood: "poster-industrial",
    display: "Big Shoulders Display",
    body: "Switzer",
    source: "google+fontshare",
    tracking: "-0.02em",
    weights: "display 700-900 / body 400-500",
    css: "https://fonts.googleapis.com/css2?family=Big+Shoulders+Display:wght@700;800;900&display=swap",
  },
  {
    mood: "warm-authorial",
    display: "Fraunces",
    body: "Satoshi",
    source: "google+fontshare",
    tracking: "-0.035em",
    weights: "display 500-700 / body 400-500",
    css: "https://fonts.googleapis.com/css2?family=Fraunces:opsz,wght@9..144,500;9..144,700&display=swap",
  },
];

const MOTION_PRESETS: Record<string, { summary: string; code: string }> = {
  "strata-difference": {
    summary: "Giant display type using mix-blend-mode: difference gliding over parallax imagery.",
    code: `.title{position:relative;z-index:10;color:#fff;mix-blend-mode:difference;letter-spacing:-.045em;line-height:.9}`,
  },
  "coverflow-3d": {
    summary: "Single-perspective 3D spatial carousel with momentum drag and zero borders.",
    code: `.stage{perspective:1200px}.card{transform:translate3d(calc(var(--d)*260px),0,calc(abs(var(--d))*-180px)) rotateY(calc(var(--d)*-24deg));transition:transform 420ms cubic-bezier(.22,1,.36,1)}`,
  },
  "lag-columns": {
    summary: "Multi-column visual wall with opposing scroll lag driven by GPU translate3d.",
    code: `col.style.transform = \`translate3d(0, \${top * lag}px, 0)\`; // lag: 0.04, -0.05, 0.06, -0.03`,
  },
  "weight-wave": {
    summary: "Smooth variable-font weight wave modulated by pointer proximity or scroll.",
    code: `.char{font-variation-settings:"wght" calc(400 + 400 * var(--wave));transition:font-variation-settings 220ms cubic-bezier(.22,1,.36,1)}`,
  },
  "clip-reveal": {
    summary: "Snappy GPU-safe clip-path inset reveal (<280ms) with zero opacity blank frames.",
    code: `.reveal{clip-path:inset(4% 0 0 0);transform:translate3d(0,12px,0);transition:clip-path 280ms cubic-bezier(.22,1,.36,1),transform 280ms cubic-bezier(.22,1,.36,1)}.reveal.in{clip-path:inset(0);transform:translate3d(0,0,0)}`,
  },
};

const ICON_PATHS: Record<string, string> = {
  "arrow-right": '<path d="M5 12h14M13 6l6 6-6 6"/>',
  "arrow-up-right": '<path d="M7 17L17 7M9 7h8v8"/>',
  "plus": '<path d="M12 5v14M5 12h14"/>',
  "close": '<path d="M6 6l12 12M18 6L6 18"/>',
  "menu": '<path d="M4 8h16M4 16h16"/>',
  "play": '<path d="M8 6l10 6-10 6V6z"/>',
  "pause": '<path d="M8 6v12M16 6v12"/>',
  "search": '<circle cx="11" cy="11" r="6"/><path d="M15.5 15.5L20 20"/>',
  "grid": '<rect x="4" y="4" width="6.5" height="6.5" rx="1"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1"/>',
  "check": '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
};

const TOOLS = [
  {
    name: "font_pair_search",
    description: "Return distinctive non-AI foundry font pairings (Fontshare / Uncut / rare Google gems) by mood.",
    inputSchema: {
      type: "object",
      properties: { mood: { type: "string", description: "Optional mood keyword (e.g., editorial, minimal, luxury, poster, experimental)." } },
    },
  },
  {
    name: "motion_preset",
    description: "Return verified 60fps GPU-safe motion primitives inspired by Memorables Vault.",
    inputSchema: {
      type: "object",
      properties: { name: { type: "string", description: "Preset name or empty to list all." } },
    },
  },
  {
    name: "generate_icon_svg",
    description: "Generate a bespoke geometric SVG icon with unified 1.5 stroke and zero Lucide dependency.",
    inputSchema: {
      type: "object",
      properties: { name: { type: "string" }, size: { type: "number" } },
      required: ["name"],
    },
  },
  {
    name: "reference_search",
    description: "Search Vouy's 1,053 scraped Memorables works by keyword for real visual inspiration.",
    inputSchema: {
      type: "object",
      properties: { query: { type: "string" }, limit: { type: "number" } },
      required: ["query"],
    },
  },
  {
    name: "lint_ui",
    description: "Run Vouy's universal cross-framework anti-AI-slop linter on a file or directory.",
    inputSchema: {
      type: "object",
      properties: { target: { type: "string" } },
      required: ["target"],
    },
  },
];

function handleToolCall(name: string, args: Record<string, any>): string {
  if (name === "font_pair_search") {
    const q = String(args.mood || "").toLowerCase().trim();
    const hits = q ? FONT_PAIRINGS.filter((p) => p.mood.includes(q) || p.display.toLowerCase().includes(q)) : FONT_PAIRINGS;
    return JSON.stringify(hits.length ? hits : FONT_PAIRINGS, null, 2);
  }
  if (name === "motion_preset") {
    const key = String(args.name || "").trim();
    if (!key) return JSON.stringify(Object.keys(MOTION_PRESETS), null, 2);
    return JSON.stringify(MOTION_PRESETS[key] || { error: "Unknown preset", available: Object.keys(MOTION_PRESETS) }, null, 2);
  }
  if (name === "generate_icon_svg") {
    const icon = String(args.name || "").toLowerCase().trim();
    const size = Math.min(64, Math.max(12, Number(args.size) || 20));
    const inner = ICON_PATHS[icon];
    if (!inner) return JSON.stringify({ error: "Unknown icon", available: Object.keys(ICON_PATHS) });
    return `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`;
  }
  if (name === "reference_search") {
    if (!existsSync(CATALOG_PATH)) return JSON.stringify({ error: "Catalog not found" });
    const q = String(args.query || "").toLowerCase().trim();
    const limit = Math.min(20, Math.max(1, Number(args.limit) || 6));
    const items = JSON.parse(readFileSync(CATALOG_PATH, "utf8")) as Array<{ slug: string; title: string; description: string; url: string; img?: string; mp4?: string }>;
    const hits = items
      .filter((it) => `${it.slug} ${it.title} ${it.description}`.toLowerCase().includes(q))
      .slice(0, limit)
      .map((it) => ({ title: it.title, url: it.url, localImg: `design-reference/memorables/works/images/${it.slug}.webp`, hasMp4: Boolean(it.mp4) }));
    return JSON.stringify({ query: q, count: hits.length, results: hits }, null, 2);
  }
  if (name === "lint_ui") {
    const res = spawnSync("bun", [LINTER_PATH, String(args.target), "--json"], { encoding: "utf8" });
    return res.stdout || res.stderr || "{}";
  }
  return JSON.stringify({ error: `Unknown tool: ${name}` });
}

function send(obj: Record<string, any>) {
  process.stdout.write(JSON.stringify(obj) + "\n");
}

let buf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk: string) => {
  buf += chunk;
  const lines = buf.split("\n");
  buf = lines.pop() ?? "";
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    let msg: any;
    try {
      msg = JSON.parse(trimmed);
    } catch {
      continue;
    }
    const { id, method, params } = msg;
    if (method === "initialize") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: "2024-11-05",
          capabilities: { tools: {} },
          serverInfo: { name: "vouy-design-mcp", version: "1.0.0" },
        },
      });
    } else if (method === "tools/list") {
      send({ jsonrpc: "2.0", id, result: { tools: TOOLS } });
    } else if (method === "tools/call") {
      const text = handleToolCall(params?.name || "", params?.arguments || {});
      send({ jsonrpc: "2.0", id, result: { content: [{ type: "text", text }] } });
    } else if (id !== undefined) {
      send({ jsonrpc: "2.0", id, error: { code: -32601, message: `Method not found: ${method}` } });
    }
  }
});
