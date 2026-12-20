use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuickIntent {
    OpenApp(String),
    SwitchApp(String),
    OpenUrl(String),
    Scroll { dy: i32 },
    Pause,
    Resume,
    Stop,
    Undo,
    GhostMode,
    LiveMode,
    ClickText(String),
    ToggleDarkMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuickCommand {
    pub intent: QuickIntent,
    pub confidence: f32,
    pub matched_text: String,
}

/// Sliding partial-transcript matcher (ported concept from `meatproxy` `PhraseWindow`).
/// Fires Tier-0 local macros mid-sentence without waiting for a silence timeout.
pub struct PhraseWindow {
    last_fired: Option<String>,
    last_fired_ms: u64,
    cooldown_ms: u64,
}

impl Default for PhraseWindow {
    fn default() -> Self {
        Self::new(900)
    }
}

impl PhraseWindow {
    pub fn new(cooldown_ms: u64) -> Self {
        Self {
            last_fired: None,
            last_fired_ms: 0,
            cooldown_ms,
        }
    }

    pub fn reset(&mut self) {
        self.last_fired = None;
        self.last_fired_ms = 0;
    }

    /// Inspect a streaming partial transcript; returns a `QuickCommand` as soon as
    /// a high-confidence deterministic phrase completes.
    pub fn observe(&mut self, partial: &str, now_ms: u64) -> Option<QuickCommand> {
        let norm = partial.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        if let Some(prev) = &self.last_fired
            && prev == &norm
            && now_ms.saturating_sub(self.last_fired_ms) < self.cooldown_ms
        {
            return None;
        }
        let cmd = match_phrase(&norm)?;
        if cmd.confidence < 0.85 {
            return None;
        }
        self.last_fired = Some(norm);
        self.last_fired_ms = now_ms;
        Some(cmd)
    }
}

pub fn match_phrase(norm: &str) -> Option<QuickCommand> {
    let s = norm.trim().trim_end_matches(['.', '!', '?']).trim();
    if s.is_empty() {
        return None;
    }
    let mk = |intent, confidence| {
        Some(QuickCommand {
            intent,
            confidence,
            matched_text: s.to_string(),
        })
    };

    if matches!(s, "stop" | "stop everything" | "halt" | "cancel") {
        return mk(QuickIntent::Stop, 0.99);
    }
    if matches!(s, "pause" | "hold on" | "wait a second") {
        return mk(QuickIntent::Pause, 0.94);
    }
    if matches!(s, "resume" | "continue" | "keep going") {
        return mk(QuickIntent::Resume, 0.94);
    }
    if matches!(s, "undo" | "undo that" | "revert that") {
        return mk(QuickIntent::Undo, 0.96);
    }
    if s.contains("in the background") || matches!(s, "ghost mode" | "switch to ghost") {
        return mk(QuickIntent::GhostMode, 0.90);
    }
    if matches!(s, "live mode" | "switch to live") {
        return mk(QuickIntent::LiveMode, 0.92);
    }
    if matches!(s, "scroll down" | "page down") {
        return mk(QuickIntent::Scroll { dy: -420 }, 0.96);
    }
    if matches!(s, "scroll up" | "page up") {
        return mk(QuickIntent::Scroll { dy: 420 }, 0.96);
    }
    if s.contains("toggle dark mode") || s.contains("turn on dark mode") || s.contains("turn off dark mode") {
        return mk(QuickIntent::ToggleDarkMode, 0.92);
    }

    for prefix in ["open ", "launch ", "start "] {
        if let Some(target) = s.strip_prefix(prefix) {
            let t = target.trim();
            if t.is_empty() || t.split_whitespace().count() > 3 {
                return None;
            }
            if t.starts_with("http://") || t.starts_with("https://") || t.contains(".com") || t.contains(".org") || t.contains(".dev") || t.contains(".sh") {
                let url = if t.starts_with("http") { t.to_string() } else { format!("https://{t}") };
                return mk(QuickIntent::OpenUrl(url), 0.91);
            }
            return mk(QuickIntent::OpenApp(t.to_string()), 0.90);
        }
    }

    for prefix in ["switch to ", "focus "] {
        if let Some(target) = s.strip_prefix(prefix) {
            let t = target.trim();
            if !t.is_empty() && t.split_whitespace().count() <= 3 {
                return mk(QuickIntent::SwitchApp(t.to_string()), 0.90);
            }
        }
    }

    for prefix in ["click ", "press "] {
        if let Some(target) = s.strip_prefix(prefix) {
            let t = target.trim();
            if !t.is_empty() && t.split_whitespace().count() <= 5 {
                return mk(QuickIntent::ClickText(t.to_string()), 0.87);
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fires_mid_sentence_and_deduplicates_within_cooldown() {
        let mut pw = PhraseWindow::new(1000);
        let first = pw.observe("open spotify", 100);
        assert_eq!(first.unwrap().intent, QuickIntent::OpenApp("spotify".into()));
        assert!(pw.observe("open spotify", 400).is_none());
        assert!(pw.observe("open spotify", 1500).is_some());
    }

    #[test]
    fn matches_scroll_undo_and_ghost() {
        assert_eq!(match_phrase("scroll down").unwrap().intent, QuickIntent::Scroll { dy: -420 });
        assert_eq!(match_phrase("undo that").unwrap().intent, QuickIntent::Undo);
        assert_eq!(match_phrase("do this in the background").unwrap().intent, QuickIntent::GhostMode);
    }
}
