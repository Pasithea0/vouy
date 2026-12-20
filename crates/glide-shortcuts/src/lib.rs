//! Tier-0 `<15 ms` deterministic macro matcher, community TOML macro packs
//! (`~/.vouy/macros/*.toml`), and `/record` Semantic Screen Graph workflow compiler.

use std::path::Path;

use glide_core::{GlideAction, QuickCommand, QuickIntent, match_phrase};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledMacro {
    pub id: String,
    pub trigger_phrase: String,
    #[serde(default)]
    pub app_scope: String,
    #[serde(default)]
    pub description: String,
    pub actions: Vec<GlideAction>,
    #[serde(default)]
    pub run_count: u64,
    #[serde(default)]
    pub avg_ms: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MacroPack {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub macros: Vec<CompiledMacro>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tier0Hit {
    Quick(QuickCommand),
    Macro(CompiledMacro),
}

pub struct ShortcutEngine {
    macros: Vec<CompiledMacro>,
}

impl Default for ShortcutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ShortcutEngine {
    pub fn new() -> Self {
        Self { macros: builtin_macros() }
    }

    pub fn load_pack_toml(&mut self, toml_str: &str) -> Result<usize, String> {
        let pack: MacroPack = toml::from_str(toml_str).map_err(|e| format!("Invalid macro pack TOML: {e}"))?;
        let count = pack.macros.len();
        for m in pack.macros {
            self.register_macro(m);
        }
        Ok(count)
    }

    pub fn load_dir(&mut self, dir: &Path) -> usize {
        let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
        let mut total = 0;
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml")
                && let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(n) = self.load_pack_toml(&text)
            {
                total += n;
            }
        }
        total
    }

    pub fn register_macro(&mut self, m: CompiledMacro) {
        if let Some(existing) = self.macros.iter_mut().find(|x| x.id == m.id) {
            *existing = m;
        } else {
            self.macros.push(m);
        }
    }

    pub fn macros(&self) -> &[CompiledMacro] {
        &self.macros
    }

    /// Match Tier-0 `<15 ms` zero-token command or learned/community macro.
    pub fn resolve(&self, input: &str, active_app: &str) -> Option<Tier0Hit> {
        let norm = input.trim().trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        let app_l = active_app.to_ascii_lowercase();
        for m in &self.macros {
            let scope_ok = m.app_scope.is_empty() || app_l.contains(&m.app_scope.to_ascii_lowercase());
            if scope_ok && m.trigger_phrase.to_ascii_lowercase() == norm {
                return Some(Tier0Hit::Macro(m.clone()));
            }
        }
        match_phrase(&norm).map(Tier0Hit::Quick)
    }

    /// Convert a Tier-0 `QuickIntent` directly into concrete `GlideAction`s.
    pub fn expand_quick(intent: &QuickIntent) -> Vec<GlideAction> {
        match intent {
            QuickIntent::OpenApp(app) => vec![GlideAction::OpenApp { app: app.clone() }],
            QuickIntent::SwitchApp(app) => vec![GlideAction::OpenApp { app: app.clone() }],
            QuickIntent::OpenUrl(url) => vec![GlideAction::OpenUrl { url: url.clone(), background: false }],
            QuickIntent::Scroll { dy } => vec![GlideAction::Scroll { dy: *dy, dx: 0 }],
            QuickIntent::ToggleDarkMode => vec![],
            QuickIntent::Pause
            | QuickIntent::Resume
            | QuickIntent::Stop
            | QuickIntent::Undo
            | QuickIntent::GhostMode
            | QuickIntent::LiveMode
            | QuickIntent::ClickText(_) => vec![],
        }
    }
}

/// Records Semantic Screen Graph steps during `/record <name>` ("Watch Me Once")
/// and compiles them into a deterministic Tier-0 macro.
#[derive(Default)]
pub struct WorkflowRecorder {
    recording_name: Option<String>,
    app_scope: String,
    steps: Vec<GlideAction>,
}

impl WorkflowRecorder {
    pub fn start(&mut self, name: impl Into<String>, app_scope: impl Into<String>) {
        self.recording_name = Some(name.into().trim().to_string());
        self.app_scope = app_scope.into();
        self.steps.clear();
    }

    pub fn is_recording(&self) -> bool {
        self.recording_name.is_some()
    }

    pub fn push_step(&mut self, action: GlideAction) {
        if self.recording_name.is_some() {
            self.steps.push(action);
        }
    }

    pub fn finish(&mut self) -> Option<CompiledMacro> {
        let name = self.recording_name.take()?;
        let trigger = name.to_ascii_lowercase();
        let id = trigger.replace(' ', "-");
        let actions = std::mem::take(&mut self.steps);
        if actions.is_empty() {
            return None;
        }
        Some(CompiledMacro {
            id,
            trigger_phrase: trigger,
            app_scope: std::mem::take(&mut self.app_scope),
            description: format!("Recorded workflow '{name}'"),
            actions,
            run_count: 0,
            avg_ms: 12,
        })
    }
}

/// Detects recurring normalized action signatures so the Self-Evolving Macro
/// Compiler promotes workflows executed 2+ times into Tier-0 local macros.
#[derive(Default)]
pub struct RepetitionDetector {
    counts: std::collections::HashMap<String, (usize, String, String, Vec<GlideAction>)>,
}

impl RepetitionDetector {
    pub fn observe(&mut self, trigger: &str, app_scope: &str, actions: &[GlideAction]) -> Option<CompiledMacro> {
        if actions.is_empty() {
            return None;
        }
        let norm = trigger.trim().to_ascii_lowercase();
        let sig = format!("{norm}|{app_scope}|{}", serde_json::to_string(actions).unwrap_or_default());
        let entry = self
            .counts
            .entry(sig)
            .or_insert_with(|| (0, norm.clone(), app_scope.to_string(), actions.to_vec()));
        entry.0 += 1;
        if entry.0 == 2 {
            return Some(CompiledMacro {
                id: format!("auto-{}", norm.replace(' ', "-")),
                trigger_phrase: entry.1.clone(),
                app_scope: entry.2.clone(),
                description: "Auto-compiled from repeated workflow".into(),
                actions: entry.3.clone(),
                run_count: 2,
                avg_ms: 15,
            });
        }
        None
    }
}

fn builtin_macros() -> Vec<CompiledMacro> {
    vec![
        CompiledMacro {
            id: "builtin-new-tab".into(),
            trigger_phrase: "new tab".into(),
            app_scope: String::new(),
            description: "Open a new browser tab".into(),
            actions: vec![GlideAction::Key {
                combo: if cfg!(target_os = "macos") { "cmd+t".into() } else { "ctrl+t".into() },
            }],
            run_count: 0,
            avg_ms: 8,
        },
        CompiledMacro {
            id: "builtin-close-tab".into(),
            trigger_phrase: "close tab".into(),
            app_scope: String::new(),
            description: "Close current tab".into(),
            actions: vec![GlideAction::Key {
                combo: if cfg!(target_os = "macos") { "cmd+w".into() } else { "ctrl+w".into() },
            }],
            run_count: 0,
            avg_ms: 8,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_toml_macro_pack_and_resolves_scoped_trigger() {
        let mut engine = ShortcutEngine::new();
        let pack = r#"
name = "dev"
version = "1.0"
[[macros]]
id = "morning-setup"
trigger_phrase = "morning setup"
app_scope = ""
description = "Open browser"
actions = [{ op = "open_url", url = "https://github.com", background = false }]
"#;
        assert_eq!(engine.load_pack_toml(pack).unwrap(), 1);
        assert!(matches!(engine.resolve("morning setup", "VS Code"), Some(Tier0Hit::Macro(_))));
    }

    #[test]
    fn records_and_auto_compiles_repeated_workflows() {
        let mut rec = WorkflowRecorder::default();
        rec.start("export pdf", "Notion");
        rec.push_step(GlideAction::Press { id: "e5".into() });
        let m = rec.finish().unwrap();
        assert_eq!(m.trigger_phrase, "export pdf");
        assert_eq!(m.actions.len(), 1);

        let mut det = RepetitionDetector::default();
        assert!(det.observe("run build", "Terminal", &[GlideAction::Type { text: "cargo test".into() }]).is_none());
        let auto = det.observe("run build", "Terminal", &[GlideAction::Type { text: "cargo test".into() }]);
        assert!(auto.is_some());
    }
}
