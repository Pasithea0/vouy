use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlashCmd {
    // Power modes
    Swarm { goal: String },
    Megacook { goal: String },
    Ultrasweep { target: Option<String> },
    Teach { topic: String },
    Ghost { task: String },
    Live { task: String },
    Record { name: String },
    Research { topic: String },
    Ship,
    Focus { duration: Option<String> },
    Vm { preset: Option<String> },
    Cloud { name: Option<String> },
    // Universal commands
    Status,
    Pause,
    Resume,
    Stop,
    Undo { count: usize },
    Model { spec: Option<String> },
    Space { target: Option<String> },
    Memory { arg: Option<String> },
    Voice { arg: Option<String> },
    Ui { change: String },
    Clip,
    Reset,
    Help,
    Unknown { name: String, rest: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextTag {
    // Local zero-cloud triggers
    Window,
    Tab,
    Clipboard,
    File(String),
    Screen,
    Vm,
    Cloud,
    // Composio Connect / SaaS toolkits (e.g. "gmail", "slack", "github", ...)
    Toolkit(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandAst {
    pub raw: String,
    pub slash: Option<SlashCmd>,
    /// Crew teammate IDs/handles referenced via `@name` (in order of appearance).
    pub mentions: Vec<String>,
    /// Inline `#context` / `#toolkit` tags.
    pub tags: Vec<ContextTag>,
    /// Remaining prompt text with leading slash command stripped.
    pub body: String,
}

impl CommandAst {
    pub fn wants_vision(&self) -> bool {
        self.tags.iter().any(|t| matches!(t, ContextTag::Screen))
    }

    pub fn toolkits(&self) -> Vec<&str> {
        self.tags
            .iter()
            .filter_map(|t| match t {
                ContextTag::Toolkit(k) => Some(k.as_str()),
                _ => None,
            })
            .collect()
    }
}

pub fn parse_command(input: &str) -> CommandAst {
    let trimmed = input.trim();
    let mut ast = CommandAst {
        raw: trimmed.to_string(),
        ..Default::default()
    };
    if trimmed.is_empty() {
        return ast;
    }

    let body = if let Some(after_slash) = trimmed.strip_prefix('/') {
        let mut split = after_slash.splitn(2, char::is_whitespace);
        let cmd_name = split.next().unwrap_or("").to_ascii_lowercase();
        let rest = split.next().unwrap_or("").trim().to_string();
        let opt_rest = (!rest.is_empty()).then(|| rest.clone());
        let slash = match cmd_name.as_str() {
            "swarm" => SlashCmd::Swarm { goal: rest.clone() },
            "megacook" => SlashCmd::Megacook { goal: rest.clone() },
            "ultrasweep" => SlashCmd::Ultrasweep { target: opt_rest },
            "teach" => SlashCmd::Teach { topic: rest.clone() },
            "ghost" => SlashCmd::Ghost { task: rest.clone() },
            "live" => SlashCmd::Live { task: rest.clone() },
            "record" => SlashCmd::Record { name: rest.clone() },
            "research" => SlashCmd::Research { topic: rest.clone() },
            "ship" => SlashCmd::Ship,
            "focus" => SlashCmd::Focus { duration: opt_rest },
            "vm" => SlashCmd::Vm { preset: opt_rest },
            "cloud" => SlashCmd::Cloud { name: opt_rest },
            "status" => SlashCmd::Status,
            "pause" => SlashCmd::Pause,
            "resume" => SlashCmd::Resume,
            "stop" => SlashCmd::Stop,
            "undo" => SlashCmd::Undo {
                count: rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n > 0)
                    .unwrap_or(1),
            },
            "model" => SlashCmd::Model { spec: opt_rest },
            "space" => SlashCmd::Space { target: opt_rest },
            "memory" => SlashCmd::Memory { arg: opt_rest },
            "voice" => SlashCmd::Voice { arg: opt_rest },
            "ui" => SlashCmd::Ui { change: rest.clone() },
            "clip" => SlashCmd::Clip,
            "reset" => SlashCmd::Reset,
            "help" => SlashCmd::Help,
            other => SlashCmd::Unknown { name: other.to_string(), rest: rest.clone() },
        };
        ast.slash = Some(slash);
        rest
    } else {
        trimmed.to_string()
    };

    let tokens: Vec<&str> = body.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        if let Some(handle) = tok.strip_prefix('@') {
            let clean = handle
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
                .to_ascii_lowercase();
            if !clean.is_empty() && !ast.mentions.contains(&clean) {
                ast.mentions.push(clean);
            }
        } else if let Some(tag) = tok.strip_prefix('#') {
            let clean = tag
                .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_' && c != '.' && c != '/' && c != '\\')
                .to_ascii_lowercase();
            if !clean.is_empty() {
                let parsed = match clean.as_str() {
                    "window" => ContextTag::Window,
                    "tab" => ContextTag::Tab,
                    "clipboard" => ContextTag::Clipboard,
                    "screen" => ContextTag::Screen,
                    "vm" => ContextTag::Vm,
                    "cloud" => ContextTag::Cloud,
                    "file" => {
                        let path = tokens
                            .get(i + 1)
                            .copied()
                            .unwrap_or("")
                            .to_string();
                        if !path.is_empty() {
                            i += 1;
                        }
                        ContextTag::File(path)
                    }
                    other => ContextTag::Toolkit(other.to_string()),
                };
                ast.tags.push(parsed);
            }
        }
        i += 1;
    }

    ast.body = body;
    ast
}

/// Static catalog of `/` slash commands for inline popover autocomplete.
pub const SLASH_CATALOG: &[(&str, &str)] = &[
    ("/swarm", "Spawn parallel Crew teammates across tabs, VMs, or cloud"),
    ("/megacook", "Autonomous deep execution in an isolated VM/cloud box"),
    ("/ultrasweep", "Multi-app cleanup & triage (#gmail, #slack, tabs, files)"),
    ("/teach", "Interactive tutor overlays without hijacking your cursor"),
    ("/ghost", "Force background Ghost Mode for this task"),
    ("/live", "Force Live Cursor Mode for this task"),
    ("/record", "Record a Semantic Screen Graph workflow as a <20 ms macro"),
    ("/research", "Parallel background tabs → OpenUI comparison table"),
    ("/ship", "Run tests/build, summarize diff, and open PR via #github"),
    ("/focus", "Silence notifications and tile workspace apps"),
    ("/vm", "Switch to or create a Local VM (omarchy, ubuntu, windows)"),
    ("/cloud", "Switch to or resume an InstaBox / BYO Cloud VM"),
    ("/status", "Current step, active space, elapsed time & telemetry"),
    ("/pause", "Pause active agent or @teammate"),
    ("/resume", "Resume paused agent or @teammate"),
    ("/stop", "Stop active agent (double-Esc stops everything)"),
    ("/undo", "Revert last n reversible actions"),
    ("/model", "Hot-swap harness or model mid-session"),
    ("/space", "Move session to local, vm, or cloud"),
    ("/memory", "Inspect, pin, or forget persistent memories"),
    ("/voice", "Toggle local TTS or switch teammate voice"),
    ("/ui", "Live-edit theme.toml / layout.toml with 1-click undo"),
    ("/clip", "Capture a clean 10s demo clip of pill + annotations"),
    ("/reset", "Start a fresh Glide thread"),
    ("/help", "Show compact command reference"),
];

pub const LOCAL_TAG_CATALOG: &[(&str, &str)] = &[
    ("#window", "Focused app's Semantic Screen Graph"),
    ("#tab", "Active browser tab DOM via CDP"),
    ("#clipboard", "Current clipboard text or file paths"),
    ("#file", "Attach local file content or metadata"),
    ("#screen", "Opt-in 1-shot vision capture for this turn"),
    ("#vm", "Reference active Local VM workspace"),
    ("#cloud", "Reference active InstaBox / Cloud workspace"),
];

pub const POPULAR_TOOLKITS: &[(&str, &str)] = &[
    ("#gmail", "Gmail (Composio Connect)"),
    ("#slack", "Slack (Composio Connect)"),
    ("#github", "GitHub (Composio Connect)"),
    ("#notion", "Notion (Composio Connect)"),
    ("#linear", "Linear (Composio Connect)"),
    ("#calendar", "Google Calendar (Composio Connect)"),
    ("#drive", "Google Drive (Composio Connect)"),
    ("#discord", "Discord (Composio Connect)"),
    ("#jira", "Jira (Composio Connect)"),
    ("#figma", "Figma (Composio Connect)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_power_mode_with_crew_and_tags() {
        let ast = parse_command("/swarm @Nova pull pricing from #tab and @Atlas update #notion #screen");
        assert_eq!(ast.slash, Some(SlashCmd::Swarm { goal: "@Nova pull pricing from #tab and @Atlas update #notion #screen".into() }));
        assert_eq!(ast.mentions, vec!["nova", "atlas"]);
        assert!(ast.wants_vision());
        assert_eq!(ast.toolkits(), vec!["notion"]);
        assert!(ast.tags.contains(&ContextTag::Tab));
    }

    #[test]
    fn parses_undo_count_and_file_tag() {
        let ast = parse_command("/undo 3 #file Cargo.toml");
        assert_eq!(ast.slash, Some(SlashCmd::Undo { count: 3 }));
        assert!(ast.tags.contains(&ContextTag::File("Cargo.toml".into())));
    }
}
