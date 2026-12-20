//! Built-in zero-config design, motion, icon, reference, and anti-slop tools for Vouy.
//!
//! Exposed natively through `libvouy.tools` so every model gets flagship art direction,
//! distinctive foundry font pairings, GPU-safe motion primitives, bespoke geometric SVG icons,
//! scraped design references, and cross-framework anti-AI-slop linting with zero external MCP setup.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct FontPairing {
    mood: &'static str,
    display: &'static str,
    body: &'static str,
    source: &'static str,
    tracking: &'static str,
    weights: &'static str,
    css: &'static str,
}

const FONT_PAIRINGS: &[FontPairing] = &[
    FontPairing {
        mood: "awwwards-kinetic",
        display: "Boska",
        body: "Switzer",
        source: "fontshare",
        tracking: "-0.035em",
        weights: "display 700-900 / body 500-600",
        css: "https://api.fontshare.com/v2/css?f[]=boska@700,900&f[]=switzer@500,600&display=swap",
    },
    FontPairing {
        mood: "bold-editorial",
        display: "Zodiak",
        body: "Switzer",
        source: "fontshare",
        tracking: "-0.035em",
        weights: "display 700-900 / body 500-600",
        css: "https://api.fontshare.com/v2/css?f[]=zodiak@700,800,900&f[]=switzer@500,600&display=swap",
    },
    FontPairing {
        mood: "poster-brutalist",
        display: "Tanker",
        body: "Switzer",
        source: "fontshare",
        tracking: "-0.02em",
        weights: "display 400 (ultra-heavy) / body 500-600",
        css: "https://api.fontshare.com/v2/css?f[]=tanker@400&f[]=switzer@500,600&display=swap",
    },
    FontPairing {
        mood: "luxury-drama",
        display: "Melodrama",
        body: "Archivo",
        source: "fontshare+google",
        tracking: "-0.03em",
        weights: "display 600-700 / body 500-600",
        css: "https://api.fontshare.com/v2/css?f[]=melodrama@600,700&display=swap",
    },
    FontPairing {
        mood: "experimental-modern",
        display: "Unbounded",
        body: "Bricolage Grotesque",
        source: "google",
        tracking: "-0.04em",
        weights: "display 700-900 / body 500-600",
        css: "https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:wght@500;600;700&family=Unbounded:wght@700;900&display=swap",
    },
    FontPairing {
        mood: "sharp-industrial",
        display: "Big Shoulders Display",
        body: "Switzer",
        source: "google+fontshare",
        tracking: "-0.02em",
        weights: "display 800-900 / body 500-600",
        css: "https://fonts.googleapis.com/css2?family=Big+Shoulders+Display:wght@800;900&display=swap",
    },
];

pub fn font_pair_search(mood: Option<&str>) -> String {
    let q = mood.unwrap_or("").trim().to_lowercase();
    let matches: Vec<Value> = FONT_PAIRINGS
        .iter()
        .filter(|p| q.is_empty() || p.mood.contains(&q) || p.display.to_lowercase().contains(&q))
        .map(|p| {
            json!({
                "mood": p.mood,
                "display": p.display,
                "body": p.body,
                "source": p.source,
                "tracking": p.tracking,
                "weights": p.weights,
                "css": p.css,
            })
        })
        .collect();
    let out = if matches.is_empty() {
        FONT_PAIRINGS
            .iter()
            .map(|p| json!({ "mood": p.mood, "display": p.display, "body": p.body, "css": p.css }))
            .collect()
    } else {
        matches
    };
    serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".into())
}

pub fn motion_preset(name: Option<&str>) -> String {
    let presets = [
        (
            "strata-difference",
            "Giant display type using mix-blend-mode: difference gliding over parallax imagery.",
            ".title{position:relative;z-index:10;color:#fff;mix-blend-mode:difference;letter-spacing:-.045em;line-height:.9}",
        ),
        (
            "coverflow-3d",
            "Single-perspective 3D spatial carousel with momentum drag and zero borders.",
            ".stage{perspective:1200px}.card{transform:translate3d(calc(var(--d)*260px),0,calc(abs(var(--d))*-180px)) rotateY(calc(var(--d)*-24deg));transition:transform 420ms cubic-bezier(.22,1,.36,1)}",
        ),
        (
            "lag-columns",
            "Multi-column visual wall with opposing scroll lag driven by GPU translate3d.",
            "col.style.transform = `translate3d(0, ${top * lag}px, 0)`; // lag: 0.04, -0.05, 0.06, -0.03",
        ),
        (
            "weight-wave",
            "Smooth variable-font weight wave modulated by pointer proximity or scroll.",
            ".char{font-variation-settings:\"wght\" calc(400 + 400 * var(--wave));transition:font-variation-settings 220ms cubic-bezier(.22,1,.36,1)}",
        ),
        (
            "clip-reveal",
            "Snappy GPU-safe clip-path inset reveal (<280ms) with zero opacity blank frames.",
            ".reveal{clip-path:inset(4% 0 0 0);transform:translate3d(0,12px,0);transition:clip-path 280ms cubic-bezier(.22,1,.36,1),transform 280ms cubic-bezier(.22,1,.36,1)}.reveal.in{clip-path:inset(0);transform:translate3d(0,0,0)}",
        ),
        (
            "progressive-blur-header",
            "Stacked backdrop-filter + mask-image variable frosted blur with zero harsh seam (Apple/Rauno).",
            ".pb>i{position:absolute;inset:0;pointer-events:none}.pb>i:nth-child(1){backdrop-filter:blur(2px);mask-image:linear-gradient(to top,transparent 0%,#000 35%)}.pb>i:nth-child(2){backdrop-filter:blur(6px);mask-image:linear-gradient(to top,transparent 25%,#000 65%)}.pb>i:nth-child(3){backdrop-filter:blur(14px);mask-image:linear-gradient(to top,transparent 55%,#000 100%)}",
        ),
        (
            "segmented-flip-pill",
            "Zero-dependency GPU-composited FLIP segmented tab indicator (or Framer layoutId).",
            "const pr=seg.getBoundingClientRect(),br=btn.getBoundingClientRect();pill.style.width=`${br.width}px`;pill.style.transform=`translate3d(${br.left-pr.left}px,0,0)`;",
        ),
        (
            "magnetic-tactile-btn",
            "Damped pointer-pull button (0.22) with scale(0.97) press settle.",
            "el.addEventListener('pointermove',e=>{const r=el.getBoundingClientRect();el.style.transform=`translate3d(${(e.clientX-r.left-r.width/2)*.22}px,${(e.clientY-r.top-r.height/2)*.22}px,0)`});",
        ),
        (
            "oklch-silk-gradient",
            "Perceptual OKLCH gradient with eased stops (zero muddy gray midpoint) + compositor linear() spring.",
            "background:linear-gradient(135deg in oklch,oklch(16% .02 260) 0%,oklch(24% .06 258) 38%,oklch(44% .14 252) 74%,oklch(68% .16 242) 100%);--spring-snappy:linear(0,0.218 2.1%,0.862 6.5%,1.114 11.1%,1.193 14.2%,1.134 21.5%,0.985 31.9%,1);",
        ),
        (
            "ribbed-glass-refraction",
            "Fluted vertical glass light-streak overlay over vivid optical shader/media (no generic AI copy).",
            "background-image:repeating-linear-gradient(90deg,rgba(255,255,255,.06) 0 1px,rgba(0,0,0,.18) 1px 12px,rgba(255,255,255,.02) 12px 18px);backdrop-filter:blur(8px) saturate(1.25);",
        ),
    ];
    let key = name.unwrap_or("").trim();
    if key.is_empty() {
        let names: Vec<&str> = presets.iter().map(|p| p.0).collect();
        return serde_json::to_string_pretty(&names).unwrap_or_else(|_| "[]".into());
    }
    if let Some((n, summary, code)) = presets.iter().find(|p| p.0 == key) {
        serde_json::to_string_pretty(&json!({ "name": n, "summary": summary, "code": code }))
            .unwrap_or_else(|_| "{}".into())
    } else {
        let names: Vec<&str> = presets.iter().map(|p| p.0).collect();
        serde_json::to_string_pretty(&json!({ "error": "Unknown preset", "available": names }))
            .unwrap_or_else(|_| "{}".into())
    }
}

pub fn generate_icon_svg(name: &str, size: Option<u32>) -> String {
    let icon = name.trim().to_lowercase();
    let px = size.unwrap_or(20).clamp(12, 64);
    let inner = match icon.as_str() {
        "arrow-right" => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
        "arrow-up-right" => r#"<path d="M7 17L17 7M9 7h8v8"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
        "menu" => r#"<path d="M4 8h16M4 16h16"/>"#,
        "play" => r#"<path d="M8 6l10 6-10 6V6z"/>"#,
        "pause" => r#"<path d="M8 6v12M16 6v12"/>"#,
        "search" => r#"<circle cx="11" cy="11" r="6"/><path d="M15.5 15.5L20 20"/>"#,
        "grid" => {
            r#"<rect x="4" y="4" width="6.5" height="6.5" rx="1"/><rect x="13.5" y="4" width="6.5" height="6.5" rx="1"/><rect x="4" y="13.5" width="6.5" height="6.5" rx="1"/><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1"/>"#
        }
        "check" => r#"<path d="M5 12.5l4.5 4.5L19 7.5"/>"#,
        _ => {
            return json!({
                "error": "Unknown icon",
                "available": ["arrow-right", "arrow-up-right", "plus", "close", "menu", "play", "pause", "search", "grid", "check"]
            })
            .to_string();
        }
    };
    format!(
        r#"<svg width="{px}" height="{px}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{inner}</svg>"#
    )
}

pub fn reference_search(workspace: &Path, query: &str, limit: Option<usize>) -> String {
    let catalog_path: PathBuf = workspace.join("design-reference/memorables/meta/all-works-catalog.json");
    let raw = match std::fs::read_to_string(&catalog_path) {
        Ok(s) => s,
        Err(_) => {
            return json!({
                "error": "Reference catalog not found",
                "expected": catalog_path.display().to_string()
            })
            .to_string();
        }
    };
    let items: Vec<Value> = serde_json::from_str(&raw).unwrap_or_default();
    let q = query.trim().to_lowercase();
    let cap = limit.unwrap_or(6).clamp(1, 20);
    let results: Vec<Value> = items
        .into_iter()
        .filter(|it| {
            let slug = it["slug"].as_str().unwrap_or("");
            let title = it["title"].as_str().unwrap_or("");
            let desc = it["description"].as_str().unwrap_or("");
            format!("{slug} {title} {desc}").to_lowercase().contains(&q)
        })
        .take(cap)
        .map(|it| {
            let slug = it["slug"].as_str().unwrap_or("");
            json!({
                "title": it["title"].as_str().unwrap_or(""),
                "url": it["url"].as_str().unwrap_or(""),
                "localImg": format!("design-reference/memorables/works/images/{slug}.webp"),
                "hasMp4": it["mp4"].is_string(),
            })
        })
        .collect();
    serde_json::to_string_pretty(&json!({
        "query": q,
        "count": results.len(),
        "results": results,
    }))
    .unwrap_or_else(|_| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_tools_return_expected_outputs() {
        let fonts = font_pair_search(Some("editorial"));
        assert!(fonts.contains("Zodiak"));

        let preset = motion_preset(Some("strata-difference"));
        assert!(preset.contains("mix-blend-mode:difference"));

        let svg = generate_icon_svg("arrow-up-right", Some(18));
        assert!(svg.contains("width=\"18\"") && svg.contains("stroke-width=\"1.5\""));
    }
}
