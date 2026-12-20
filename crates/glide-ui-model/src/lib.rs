//! Framework-agnostic ViewModels & live-reloaded typed `theme.toml` / `layout.toml`
//! overrides layered over Vouy's existing `app/src/theme.rs` (11 presets + 5 material finishes).
//!
//! Zero GPUI types so upgrading to `gpui-fast` or `zgx` later requires zero core rewrites.

use std::collections::HashMap;
use std::path::Path;

use glide_core::SpaceId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MaterialFinish {
    LiquidGlass,
    #[default]
    FrostedGlass,
    Acrylic,
    Black,
    Normal,
}

impl MaterialFinish {
    pub fn label(self) -> &'static str {
        match self {
            Self::LiquidGlass => "Liquid Glass",
            Self::FrostedGlass => "Frosted Glass",
            Self::Acrylic => "Acrylic",
            Self::Black => "Pitch Black",
            Self::Normal => "Normal",
        }
    }

    pub const ALL: [MaterialFinish; 5] = [
        Self::LiquidGlass,
        Self::FrostedGlass,
        Self::Acrylic,
        Self::Black,
        Self::Normal,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PillAnchor {
    #[default]
    BottomCenter,
    TopCenter,
    FloatingOrb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OpenUiMode {
    #[default]
    Auto,
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeOverride {
    /// One of Vouy's 11 presets (`dark`, `black`, `midnight`, `moss`, `ember`, `plum`, `light`, `linen`, `sky`, `sage`, `rose`)
    pub preset: Option<String>,
    pub material: MaterialFinish,
    /// `0.0..=1.0`
    pub blur_level: f32,
    /// `0.0..=1.0`
    pub opacity: f32,
    pub accent_hex: Option<String>,
    pub annotation_color_hex: String,
    pub annotation_stroke_px: f32,
}

impl Default for ThemeOverride {
    fn default() -> Self {
        Self {
            preset: None,
            material: MaterialFinish::FrostedGlass,
            blur_level: 0.72,
            opacity: 0.92,
            accent_hex: None,
            annotation_color_hex: "#3b82f6".into(),
            annotation_stroke_px: 2.5,
        }
    }
}

impl ThemeOverride {
    pub fn validate(&mut self) -> Result<(), String> {
        self.blur_level = self.blur_level.clamp(0.0, 1.0);
        self.opacity = self.opacity.clamp(0.15, 1.0);
        self.annotation_stroke_px = self.annotation_stroke_px.clamp(1.0, 8.0);
        if let Some(hex) = &self.accent_hex {
            parse_hex_color(hex).ok_or_else(|| format!("Invalid accent_hex: {hex}"))?;
        }
        parse_hex_color(&self.annotation_color_hex)
            .ok_or_else(|| format!("Invalid annotation_color_hex: {}", self.annotation_color_hex))?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutOverride {
    pub pill_width: f32,
    pub pill_height: f32,
    pub corner_radius: f32,
    pub font_scale: f32,
    pub anchor: PillAnchor,
    pub waveform_style: String,
    pub show_elapsed_timer: bool,
    pub per_app_overrides: HashMap<String, PillAnchor>,
}

impl Default for LayoutOverride {
    fn default() -> Self {
        Self {
            pill_width: 620.0,
            pill_height: 48.0,
            corner_radius: 999.0,
            font_scale: 1.0,
            anchor: PillAnchor::BottomCenter,
            waveform_style: "bars".into(),
            show_elapsed_timer: true,
            per_app_overrides: HashMap::new(),
        }
    }
}

impl LayoutOverride {
    pub fn validate(&mut self) -> Result<(), String> {
        self.pill_width = self.pill_width.clamp(280.0, 1100.0);
        self.pill_height = self.pill_height.clamp(36.0, 88.0);
        self.corner_radius = self.corner_radius.clamp(6.0, 999.0);
        self.font_scale = self.font_scale.clamp(0.8, 1.4);
        Ok(())
    }

    pub fn effective_anchor(&self, active_app: &str) -> PillAnchor {
        let lower = active_app.to_ascii_lowercase();
        for (app, anchor) in &self.per_app_overrides {
            if lower.contains(&app.to_ascii_lowercase()) {
                return *anchor;
            }
        }
        self.anchor
    }
}

/// Manages live `/ui` edits with schema validation, TOML persistence, and 1-click Undo / Reset.
#[derive(Default)]
pub struct UiConfigStore {
    pub theme: ThemeOverride,
    pub layout: LayoutOverride,
    undo_stack: Vec<(ThemeOverride, LayoutOverride)>,
}

impl UiConfigStore {
    pub fn load_from_dir(dir: &Path) -> Self {
        let mut store = Self::default();
        if let Ok(raw) = std::fs::read_to_string(dir.join("theme.toml"))
            && let Ok(mut t) = toml::from_str::<ThemeOverride>(&raw)
            && t.validate().is_ok()
        {
            store.theme = t;
        }
        if let Ok(raw) = std::fs::read_to_string(dir.join("layout.toml"))
            && let Ok(mut l) = toml::from_str::<LayoutOverride>(&raw)
            && l.validate().is_ok()
        {
            store.layout = l;
        }
        store
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let t = toml::to_string_pretty(&self.theme).map_err(|e| e.to_string())?;
        let l = toml::to_string_pretty(&self.layout).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("theme.toml"), t).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("layout.toml"), l).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Apply natural-language `/ui <change>` commands deterministically.
    pub fn apply_natural_edit(&mut self, request: &str) -> Result<String, String> {
        let lower = request.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return Err("Describe a UI change, e.g. 'pitch black frosted glass top center'".into());
        }
        let mut next_theme = self.theme.clone();
        let mut next_layout = self.layout.clone();
        let mut applied = Vec::new();

        if lower.contains("reset") {
            self.snapshot_undo();
            self.theme = ThemeOverride::default();
            self.layout = LayoutOverride::default();
            return Ok("Reset Glide theme and layout to defaults.".into());
        }
        if lower.contains("liquid glass") {
            next_theme.material = MaterialFinish::LiquidGlass;
            applied.push("Liquid Glass");
        } else if lower.contains("frosted") {
            next_theme.material = MaterialFinish::FrostedGlass;
            applied.push("Frosted Glass");
        } else if lower.contains("acrylic") {
            next_theme.material = MaterialFinish::Acrylic;
            applied.push("Acrylic");
        } else if lower.contains("pitch") || lower.contains("oled") || lower.contains("black") {
            next_theme.material = MaterialFinish::Black;
            next_theme.preset = Some("black".into());
            applied.push("Pitch Black");
        } else if lower.contains("normal") || lower.contains("solid") {
            next_theme.material = MaterialFinish::Normal;
            applied.push("Normal");
        }
        if lower.contains("top center") || lower.contains("pin top") || lower.contains("top") {
            next_layout.anchor = PillAnchor::TopCenter;
            applied.push("top center anchor");
        } else if lower.contains("bottom") {
            next_layout.anchor = PillAnchor::BottomCenter;
            applied.push("bottom center anchor");
        } else if lower.contains("orb") {
            next_layout.anchor = PillAnchor::FloatingOrb;
            applied.push("floating orb");
        }
        if lower.contains("slim") || lower.contains("compact") {
            next_layout.pill_height = 40.0;
            applied.push("slimmer height");
        }
        if lower.contains("hide") && lower.contains("timer") {
            next_layout.show_elapsed_timer = false;
            applied.push("timer hidden");
        } else if lower.contains("show") && lower.contains("timer") {
            next_layout.show_elapsed_timer = true;
            applied.push("timer shown");
        }
        if lower.contains("gold") {
            next_theme.annotation_color_hex = "#eab308".into();
            applied.push("gold annotations");
        } else if lower.contains("blue") {
            next_theme.annotation_color_hex = "#3b82f6".into();
            applied.push("blue annotations");
        }

        if applied.is_empty() {
            return Err("Could not map that UI edit. Try material (frosted, acrylic, black, liquid glass, normal), anchor (top, bottom, orb), slim, hide timer, or reset.".into());
        }
        next_theme.validate()?;
        next_layout.validate()?;
        self.snapshot_undo();
        self.theme = next_theme;
        self.layout = next_layout;
        Ok(format!("Updated UI: {}", applied.join(", ")))
    }

    pub fn undo(&mut self) -> bool {
        if let Some((t, l)) = self.undo_stack.pop() {
            self.theme = t;
            self.layout = l;
            true
        } else {
            false
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn reset(&mut self) {
        self.snapshot_undo();
        self.theme = ThemeOverride::default();
        self.layout = LayoutOverride::default();
    }

    fn snapshot_undo(&mut self) {
        self.undo_stack.push((self.theme.clone(), self.layout.clone()));
        if self.undo_stack.len() > 24 {
            self.undo_stack.remove(0);
        }
    }
}

pub fn parse_hex_color(raw: &str) -> Option<u32> {
    let h = raw.trim().trim_start_matches('#');
    let expanded = if h.len() == 3 {
        h.chars().flat_map(|c| [c, c]).collect::<String>()
    } else {
        h.to_string()
    };
    (expanded.len() == 6).then(|| u32::from_str_radix(&expanded, 16).ok()).flatten()
}

// ---------- Framework-agnostic ViewModels ----------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceBadgeState {
    pub space: SpaceId,
    pub label: String,
    pub dot_hex: u32,
}

impl SpaceBadgeState {
    pub fn from_space(space: SpaceId) -> Self {
        Self {
            label: space.label(),
            dot_hex: space.dot_hex(),
            space,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BusyPromptState {
    pub visible: bool,
    pub takeover_count: usize,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutocompleteItem {
    pub token: String,
    pub description: String,
    pub category: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutocompletePopoverState {
    pub trigger: Option<char>,
    pub query: String,
    pub items: Vec<AutocompleteItem>,
    pub selected: usize,
}

#[derive(Clone, Debug, Default)]
pub struct GlidePillState {
    pub space_badge: SpaceBadgeState,
    pub busy_prompt: BusyPromptState,
    pub popover: AutocompletePopoverState,
    pub openui_mode: OpenUiMode,
    pub swarm_drawer_open: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_ui_edit_validates_and_undoes() {
        let mut store = UiConfigStore::default();
        let msg = store
            .apply_natural_edit("Make it slimmer, pitch black frosted glass, top center, hide timer, gold")
            .unwrap();
        assert!(msg.contains("Updated UI"));
        assert_eq!(store.layout.anchor, PillAnchor::TopCenter);
        assert_eq!(store.layout.pill_height, 40.0);
        assert!(!store.layout.show_elapsed_timer);
        assert_eq!(store.theme.annotation_color_hex, "#eab308");
        assert!(store.undo());
        assert_eq!(store.layout.anchor, PillAnchor::BottomCenter);
        assert!(store.layout.show_elapsed_timer);
    }

    #[test]
    fn per_app_anchor_override_matches_case_insensitively() {
        let mut layout = LayoutOverride::default();
        layout.per_app_overrides.insert("vscode".into(), PillAnchor::FloatingOrb);
        assert_eq!(layout.effective_anchor("VSCode - main.rs"), PillAnchor::FloatingOrb);
        assert_eq!(layout.effective_anchor("Firefox"), PillAnchor::BottomCenter);
    }
}
