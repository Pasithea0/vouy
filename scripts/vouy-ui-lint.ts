#!/usr/bin/env bun
/**
 * vouy-ui-lint — Deterministic Anti-AI-Slop & Craft Linter
 * Zero dependencies. Runs via Bun in milliseconds on any web/UI project.
 *
 * Usage:
 *   bun scripts/vouy-ui-lint.ts [target-dir] [--json]
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative } from "node:path";

type Severity = "error" | "warn";

interface Finding {
  file: string;
  line: number;
  rule: string;
  severity: Severity;
  message: string;
  snippet: string;
}

const TARGET_EXTS = new Set([
  ".html", ".css", ".scss", ".ts", ".tsx", ".js", ".jsx", ".vue", ".svelte", ".astro",
  ".swift", ".rs", ".dart", ".kt",
]);
const SKIP_DIRS = new Set(["node_modules", ".git", "dist", "build", ".next", "target", ".zig-cache", "design-reference"]);

const RULES: Array<{
  id: string;
  severity: Severity;
  regex: RegExp;
  message: string;
  exts?: Set<string>;
}> = [
  // Typography anti-slop
  {
    id: "banned-font",
    severity: "error",
    regex: /font-family\s*:[^;}\n]*\b(Inter|DM\s+Sans|Space\s+Grotesk|Roboto|Poppins)\b/gi,
    message: "Banned generic AI font. Use a characterful pairing (Instrument Serif, Editorial New, Geist, Manrope, Archivo, Plus Jakarta Sans, Outfit).",
  },
  {
    id: "thin-font-weight",
    severity: "error",
    regex: /font-weight\s*:\s*(?:100|200|300)\b|\bfont-(?:thin|extralight|light)\b/gi,
    message: "Ban thin/light font weights (<400). Use crisp 500–600 body and 700–900 display weights.",
  },
  {
    id: "google-banned-font",
    severity: "error",
    regex: /fonts\.googleapis\.com\/css2?\?[^"'\s>]*\b(Inter|DM\+Sans|Space\+Grotesk|Roboto|Poppins)\b/gi,
    message: "Loading a banned generic AI font from Google Fonts.",
  },
  // Icon anti-slop
  {
    id: "lucide-import",
    severity: "error",
    regex: /from\s+["']lucide(?:-react|-vue-next|-svelte)?["']/g,
    message: "Avoid Lucide icons. Build bespoke geometric SVG icons with unified stroke weight and optical padding.",
    exts: new Set([".ts", ".tsx", ".js", ".jsx", ".vue", ".svelte"]),
  },
  {
    id: "banned-ai-icon",
    severity: "warn",
    regex: /\b(Sparkles|SparkleIcon|Wand2|BotIcon|BrainCircuit|ZapIcon|lucide-sparkles|lucide-zap|lucide-bolt|lucide-brain|lucide-cpu)\b/g,
    message: "Avoid spark/wand/bolt/brain/chip cliché icons.",
  },
  // Motion physics anti-slop
  {
    id: "transition-all",
    severity: "error",
    regex: /transition\s*:\s*all\b|transition-all\b/g,
    message: "Ban `transition: all`. Animate GPU-safe properties only (`transform`, `opacity`, `clip-path`).",
  },
  {
    id: "sluggish-ease-in",
    severity: "warn",
    regex: /transition(?:-timing-function)?\s*:[^;}\n]*\bease-in\b(?!-out)/g,
    message: "Avoid `ease-in` on UI transitions. Use `cubic-bezier(0.22, 1, 0.36, 1)` or `cubic-bezier(0.23, 1, 0.32, 1)`.",
  },
  {
    id: "scale-zero-pop",
    severity: "warn",
    regex: /scale\(\s*0\s*\)|initial=\{\{[^}]*scale\s*:\s*0\b/g,
    message: "Avoid `scale(0)` pops. Start from `0.94`–`0.97` with opacity fade.",
  },
  // Raw unstyled controls
  {
    id: "raw-select",
    severity: "warn",
    regex: /<select\b/gi,
    message: "Avoid raw `<select>`. Use a custom accessible dropdown matching the surface system.",
    exts: new Set([".html", ".tsx", ".jsx", ".vue", ".svelte"]),
  },
  {
    id: "raw-range",
    severity: "warn",
    regex: /<input\b[^>]*type=["']range["']/gi,
    message: "Avoid raw `<input type=\"range\">`. Use a custom tactile scrubber or stepper.",
    exts: new Set([".html", ".tsx", ".jsx", ".vue", ".svelte"]),
  },
  // AI copy slop
  {
    id: "ai-cliche-copy",
    severity: "warn",
    regex: /\b(delve|tapestry|seamless(?:ly)?|elevate your|unleash the power|leverage AI|it's not just\b[^.<\n]+,\s*it's|revolutionize your)\b/gi,
    message: "AI cliché copy detected. Cut 70% of fluff and write direct, human copy.",
    exts: new Set([".html", ".tsx", ".jsx", ".vue", ".svelte"]),
  },
  {
    id: "generic-cta",
    severity: "warn",
    regex: />\s*Get\s+Started\s*</gi,
    message: "Replace vague `Get Started` CTA with a concrete action verb.",
    exts: new Set([".html", ".tsx", ".jsx", ".vue", ".svelte"]),
  },
  // Visual slop
  {
    id: "gradient-text-slop",
    severity: "error",
    regex: /background-clip\s*:\s*text|-webkit-text-fill-color\s*:\s*transparent/gi,
    message: "Ban gradient-highlighted text in headlines (classic AI SaaS tell). Use crisp solid monochrome type or mix-blend-mode: difference.",
  },
  {
    id: "inset-inner-shadow",
    severity: "error",
    regex: /box-shadow\s*:[^;}\n]*\binset\b/gi,
    message: "Ban inner shadows (`inset`) on UI surfaces. Separate layers with pure space and flat luminance, not fake bevels.",
  },
  {
    id: "wide-uppercase-kicker",
    severity: "error",
    regex: /letter-spacing\s*:\s*(?:0?\.(?:1[2-9]|[2-9]\d*)|[1-9]\d*\.?\d*)em/gi,
    message: "Ban wide letter-spacing (>= 0.12em). Avoid AI-slop thin tracked-out uppercase eyebrow labels.",
  },
  {
    id: "indicator-dot",
    severity: "warn",
    regex: /(?:class(?:Name)?=["'][^"']*\b(?:status-dot|dot-indicator|indicator-dot|badge-dot)\b[^"']*["']|width\s*:\s*[4-8]px[^;}\n]*height\s*:\s*[4-8]px[^;}\n]*border-radius\s*:\s*(?:50%|9999?px))/gi,
    message: "Avoid decorative indicator/status dots next to headings, labels, pills, or buttons.",
  },
  {
    id: "neon-blur-blob",
    severity: "warn",
    regex: /blur-\[(?:[6-9]\d|\d{3,})px\]|filter\s*:\s*blur\((?:[6-9]\d|\d{3,})px\)/g,
    message: "Avoid giant blurred neon background blobs. Use clean flat voids or authentic media.",
  },
];

function walk(dir: string, out: string[] = []): string[] {
  for (const entry of readdirSync(dir)) {
    if (SKIP_DIRS.has(entry) || entry === "bundled_skills.rs" || entry.includes(" 2.") || entry.includes(" 3.")) continue;
    const full = join(dir, entry);
    const st = statSync(full);
    if (st.isDirectory()) walk(full, out);
    else if (TARGET_EXTS.has(extname(full))) out.push(full);
  }
  return out;
}

function lintFile(file: string, root: string): Finding[] {
  const ext = extname(file);
  const text = readFileSync(file, "utf8");
  const lines = text.split(/\r?\n/);
  const rel = relative(root, file) || file;
  const findings: Finding[] = [];

  for (const rule of RULES) {
    if (rule.exts && !rule.exts.has(ext)) continue;
    rule.regex.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = rule.regex.exec(text)) !== null) {
      const lineIdx = text.slice(0, m.index).split(/\r?\n/).length - 1;
      findings.push({
        file: rel,
        line: lineIdx + 1,
        rule: rule.id,
        severity: rule.severity,
        message: rule.message,
        snippet: (lines[lineIdx] || "").trim().slice(0, 120),
      });
    }
  }
  return findings;
}

const args = process.argv.slice(2);
const asJson = args.includes("--json");
const target = args.find((a) => !a.startsWith("--")) || ".";
const st = statSync(target);
const files = st.isDirectory() ? walk(target) : [target];

const findings: Finding[] = [];
for (const f of files) findings.push(...lintFile(f, st.isDirectory() ? target : process.cwd()));

const errors = findings.filter((f) => f.severity === "error").length;
const warns = findings.filter((f) => f.severity === "warn").length;

if (asJson) {
  console.log(JSON.stringify({ filesScanned: files.length, errors, warnings: warns, findings }, null, 2));
} else {
  if (findings.length === 0) {
    console.log(`PASS  ${files.length} files scanned, 0 errors, 0 warnings.`);
  } else {
    for (const f of findings) {
      const tag = f.severity === "error" ? "ERR " : "WARN";
      console.log(`${tag} ${f.file}:${f.line} [${f.rule}] ${f.message}\n     ${f.snippet}`);
    }
    console.log(`\nSummary: ${files.length} files scanned, ${errors} errors, ${warns} warnings.`);
  }
}

process.exit(errors > 0 ? 1 : 0);
