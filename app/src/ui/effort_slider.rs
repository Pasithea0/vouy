use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement,
    ParentElement, SharedString, Styled, div, hsla, linear_color_stop, linear_gradient, prelude::*,
    px,
};

use crate::theme::Theme;
use crate::ui::icon;

/// All six Vouy effort levels wired directly to the Zig core engine's
/// reasoning wire value, step limits, planning/verification overlay, and
/// multi-agent orchestration behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffortLevel {
    Low,
    Medium,
    High,
    Extra,
    Max,
    Ultracode,
}

impl EffortLevel {
    pub const ALL: [EffortLevel; 6] = [
        EffortLevel::Low,
        EffortLevel::Medium,
        EffortLevel::High,
        EffortLevel::Extra,
        EffortLevel::Max,
        EffortLevel::Ultracode,
    ];

    pub const RECOMMENDED: EffortLevel = EffortLevel::Medium;

    pub fn index(self) -> usize {
        match self {
            Self::Low => 0,
            Self::Medium => 1,
            Self::High => 2,
            Self::Extra => 3,
            Self::Max => 4,
            Self::Ultracode => 5,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL[idx.min(Self::ALL.len() - 1)]
    }

    pub fn next(self) -> Self {
        Self::from_index(self.index().saturating_add(1))
    }

    pub fn prev(self) -> Self {
        Self::from_index(self.index().saturating_sub(1))
    }

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Extra => "extra",
            Self::Max => "max",
            Self::Ultracode => "ultracode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Extra => "Extra",
            Self::Max => "Max",
            Self::Ultracode => "Ultracode",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Med",
            Self::High => "High",
            Self::Extra => "Extra",
            Self::Max => "Max",
            Self::Ultracode => "Ultracode",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Low => "Fast, lightweight execution",
            Self::Medium => "Balanced intelligence and speed",
            Self::High => "Deeper reasoning and verification",
            Self::Extra => "Advanced planning and problem-solving",
            Self::Max => "Complex, long-running reasoning",
            Self::Ultracode => "Autonomous execution and multi-agent orchestration",
        }
    }

    pub fn is_recommended(self) -> bool {
        self == Self::RECOMMENDED
    }

    pub fn is_ultracode(self) -> bool {
        self == Self::Ultracode
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "minimal" | "low" | "instant" => Some(Self::Low),
            "medium" | "med" | "balanced" | "auto" | "default" => Some(Self::Medium),
            "high" => Some(Self::High),
            "extra" | "xhigh" | "extra_high" | "extra-high" => Some(Self::Extra),
            "max" => Some(Self::Max),
            "ultracode" | "ultra" | "swarm" => Some(Self::Ultracode),
            _ => None,
        }
    }

    /// Maps this Vouy effort level to the closest reasoning effort supported by
    /// the active model provider's advertised effort list, or returns `None` if
    /// the model has no native reasoning effort control (Vouy's backend step
    /// budget, verification, and orchestration still apply!).
    pub fn resolve_provider_effort<'a>(self, available: &'a [String]) -> Option<&'a str> {
        if available.is_empty() {
            return None;
        }
        let ladder: &[&str] = match self {
            Self::Low => &["low", "minimal", "none", "medium"],
            Self::Medium => &["medium", "auto", "low", "high"],
            Self::High => &["high", "medium", "xhigh", "max"],
            Self::Extra => &["xhigh", "extra", "high", "max", "medium"],
            Self::Max => &["max", "xhigh", "high", "medium"],
            Self::Ultracode => &["max", "xhigh", "high", "medium"],
        };
        for want in ladder {
            if let Some(found) = available.iter().find(|opt| opt.eq_ignore_ascii_case(want)) {
                return Some(found.as_str());
            }
        }
        available.first().map(String::as_str)
    }

    pub fn load() -> Self {
        crate::db::pref("effort_level")
            .and_then(|v| v.as_str().and_then(Self::parse))
            .unwrap_or(Self::RECOMMENDED)
    }

    pub fn save(self) {
        let _ = crate::db::set_pref("effort_level", serde_json::json!(self.wire_value()));
    }
}

/// Supports both controlled (`controlled: Some(level)`) and uncontrolled
/// (`controlled: None`, mutating `internal`) slider state semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffortSliderState {
    controlled: Option<EffortLevel>,
    internal: EffortLevel,
}

impl Default for EffortSliderState {
    fn default() -> Self {
        Self::uncontrolled(EffortLevel::RECOMMENDED)
    }
}

impl EffortSliderState {
    pub fn controlled(level: EffortLevel) -> Self {
        Self { controlled: Some(level), internal: level }
    }

    pub fn uncontrolled(default_level: EffortLevel) -> Self {
        Self { controlled: None, internal: default_level }
    }

    pub fn value(&self) -> EffortLevel {
        self.controlled.unwrap_or(self.internal)
    }

    pub fn is_controlled(&self) -> bool {
        self.controlled.is_some()
    }

    /// Updates internal state when uncontrolled and returns the requested next
    /// value so controlled callers can pass it to their change handler.
    pub fn select(&mut self, next: EffortLevel) -> EffortLevel {
        if self.controlled.is_none() {
            self.internal = next;
        }
        next
    }

    pub fn step_key(&mut self, key: &str) -> Option<EffortLevel> {
        let cur = self.value();
        let next = match key {
            "left" | "down" => cur.prev(),
            "right" | "up" => cur.next(),
            "home" => EffortLevel::Low,
            "end" => EffortLevel::Ultracode,
            "1" => EffortLevel::Low,
            "2" => EffortLevel::Medium,
            "3" => EffortLevel::High,
            "4" => EffortLevel::Extra,
            "5" => EffortLevel::Max,
            "6" => EffortLevel::Ultracode,
            _ => return None,
        };
        if next == cur {
            return None;
        }
        Some(self.select(next))
    }
}

pub fn reduced_motion_enabled() -> bool {
    crate::db::pref("reduced_motion").and_then(|v| v.as_bool()).unwrap_or(false)
}

fn ultracode_gradient(phase: f32, dark: bool) -> gpui::Background {
    let shift = (phase * 0.18) % 1.0;
    let l = if dark { 0.54 } else { 0.46 };
    let c1 = hsla((0.74 + shift) % 1.0, 0.82, l, 0.92);
    let c2 = hsla((0.57 + shift) % 1.0, 0.88, l, 0.92);
    linear_gradient(120., linear_color_stop(c1, 0.), linear_color_stop(c2, 1.))
}

fn level_tint(level: EffortLevel, t: &Theme) -> Hsla {
    let dark = t.is_dark();
    match level {
        EffortLevel::Low => t.muted,
        EffortLevel::Medium => t.accent,
        EffortLevel::High => t.accent,
        EffortLevel::Extra => hsla(0.62, 0.72, if dark { 0.62 } else { 0.48 }, 1.0),
        EffortLevel::Max => hsla(0.76, 0.72, if dark { 0.66 } else { 0.48 }, 1.0),
        EffortLevel::Ultracode => hsla(0.84, 0.82, if dark { 0.68 } else { 0.46 }, 1.0),
    }
}

/// Compact composer chip showing the active effort level + 6-bar intensity meter
/// with Ultracode animated spectrum styling when active.
pub fn effort_chip(
    id: impl Into<ElementId>,
    level: EffortLevel,
    open: bool,
    reduced_motion: bool,
    cx: &App,
) -> gpui::Stateful<Div> {
    let t = *Theme::get(cx);
    let dark = t.is_dark();
    let active_idx = level.index();
    let tint = level_tint(level, &t);

    let bars = div()
        .flex()
        .items_end()
        .gap(px(1.5))
        .h(px(11.))
        .children(EffortLevel::ALL.iter().enumerate().map(|(i, _)| {
            let filled = i <= active_idx;
            let h = 4.0 + (i as f32) * 1.3;
            let bar_color = if !filled {
                t.line_strong
            } else if level.is_ultracode() {
                hsla(0.56 + (i as f32) * 0.055, 0.85, if dark { 0.68 } else { 0.48 }, 1.0)
            } else {
                tint
            };
            div().w(px(2.2)).h(px(h)).rounded(px(1.)).bg(bar_color)
        }));

    let label_el: AnyElement = if level.is_ultracode() && !reduced_motion {
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if dark { hsla(0.82, 0.85, 0.82, 1.0) } else { hsla(0.76, 0.78, 0.36, 1.0) })
            .child(level.label())
            .with_animation(
                "ultracode-chip-pulse",
                Animation::new(Duration::from_millis(1800)).repeat().with_easing(gpui::ease_in_out),
                |el, p| {
                    let glow = 0.78 + 0.22 * (p * std::f32::consts::TAU).sin().abs();
                    el.opacity(glow)
                },
            )
            .into_any_element()
    } else {
        div()
            .font_weight(if level.is_ultracode() { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .text_color(if open || level.is_ultracode() { t.text } else { t.soft })
            .child(level.short_label())
            .into_any_element()
    };

    let mut chip = div()
        .id(id)
        .h(px(28.))
        .pl(px(8.))
        .pr(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(12.5))
        .when(open, |d| d.bg(t.hover))
        .when(level.is_ultracode() && !open, |d| {
            d.bg(hsla(0.76, 0.75, if dark { 0.24 } else { 0.92 }, if dark { 0.55 } else { 0.85 }))
                .border_1()
                .border_color(hsla(0.78, 0.8, if dark { 0.62 } else { 0.52 }, 0.45))
        })
        .hover(|s| s.bg(t.hover))
        .child(bars)
        .child(label_el)
        .child(icon("chevron-down", 10.5, t.faint));

    if level.is_ultracode() && open {
        chip = chip.border_1().border_color(hsla(0.78, 0.8, 0.6, 0.6));
    }
    chip
}

/// Full interactive 6-level native Effort Slider panel (used both in the
/// composer popover and inline inside Settings -> Reasoning & Effort).
pub fn effort_slider_panel<F>(
    id_prefix: &'static str,
    level: EffortLevel,
    provider_mapped: Option<String>,
    reduced_motion: bool,
    cx: &App,
    on_select: F,
) -> Div
where
    F: Fn(EffortLevel, &mut gpui::Window, &mut App) + Clone + 'static,
{
    let t = *Theme::get(cx);
    let dark = t.is_dark();
    let active_idx = level.index();
    let pct = (active_idx as f32) / ((EffortLevel::ALL.len() - 1) as f32);
    let tint = level_tint(level, &t);

    let fill_bar: AnyElement = if level.is_ultracode() && !reduced_motion {
        div()
            .h_full()
            .w(gpui::relative(pct.max(0.06)))
            .rounded_full()
            .bg(ultracode_gradient(0.0, dark))
            .with_animation(
                SharedString::from(format!("{id_prefix}-ultra-bar")),
                Animation::new(Duration::from_millis(2200)).repeat().with_easing(gpui::linear),
                move |d, p| d.bg(ultracode_gradient(p, dark)),
            )
            .into_any_element()
    } else {
        div()
            .h_full()
            .w(gpui::relative(pct.max(0.04)))
            .rounded_full()
            .bg(if level.is_ultracode() { ultracode_gradient(0.0, dark) } else { tint.into() })
            .into_any_element()
    };

    let track = div()
        .relative()
        .w_full()
        .h(px(6.))
        .rounded_full()
        .bg(t.line_strong)
        .overflow_hidden()
        .child(fill_bar);

    let stops = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(3.))
        .children(EffortLevel::ALL.iter().map(|&opt| {
            let selected = opt == level;
            let cb = on_select.clone();
            let stop_id = SharedString::from(format!("{id_prefix}-stop-{}", opt.wire_value()));
            let is_ultra = opt.is_ultracode();
            let is_rec = opt.is_recommended();

            div()
                .id(stop_id)
                .flex_1()
                .h(px(30.))
                .px(px(4.))
                .rounded(px(8.))
                .cursor_pointer()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .text_size(px(11.5))
                .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .when(selected && !is_ultra, |d| d.bg(t.selected).text_color(t.text))
                .when(selected && is_ultra, |d| {
                    d.bg(ultracode_gradient(0.0, dark)).text_color(hsla(0., 0., 1., 1.))
                })
                .when(!selected, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover).text_color(t.text)))
                .child(opt.short_label())
                .when(is_rec && !selected, |d| {
                    d.child(div().w(px(12.)).h(px(2.)).rounded_full().bg(t.accent).opacity(0.65))
                })
                .on_click(move |_, window, cx| cb(opt, window, cx))
        }));

    let header_right: AnyElement = if level.is_recommended() {
        div()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(6.))
            .bg(t.hover)
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.accent)
            .child("Recommended")
            .into_any_element()
    } else if level.is_ultracode() {
        div()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(6.))
            .bg(ultracode_gradient(0.0, dark))
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(0., 0., 1., 1.))
            .child("Autonomous")
            .into_any_element()
    } else {
        div()
            .text_size(px(11.))
            .text_color(t.faint)
            .child(format!("{}/6", active_idx + 1))
            .into_any_element()
    };

    let mut panel = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon("sliders", 13., if level.is_ultracode() { tint } else { t.muted }))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text)
                                .child(format!("Effort · {}", level.label())),
                        ),
                )
                .child(header_right),
        )
        .child(track)
        .child(stops)
        .child(
            div()
                .text_size(px(12.))
                .text_color(t.muted)
                .child(level.description()),
        );

    if let Some(mapped) = provider_mapped {
        panel = panel.child(
            div()
                .text_size(px(11.))
                .text_color(t.faint)
                .child(mapped),
        );
    }

    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_all_six_levels() {
        assert_eq!(EffortLevel::ALL.len(), 6);
        assert_eq!(EffortLevel::RECOMMENDED, EffortLevel::Medium);
        for (idx, level) in EffortLevel::ALL.iter().enumerate() {
            assert_eq!(level.index(), idx);
            assert_eq!(EffortLevel::from_index(idx), *level);
            assert_eq!(EffortLevel::parse(level.wire_value()), Some(*level));
        }
        assert_eq!(EffortLevel::parse("xhigh"), Some(EffortLevel::Extra));
        assert_eq!(EffortLevel::parse("ultra"), Some(EffortLevel::Ultracode));
        assert_eq!(EffortLevel::Low.prev(), EffortLevel::Low);
        assert_eq!(EffortLevel::Ultracode.next(), EffortLevel::Ultracode);
    }

    #[test]
    fn controlled_and_uncontrolled_slider_states_behave_correctly() {
        let mut unc = EffortSliderState::uncontrolled(EffortLevel::Medium);
        assert!(!unc.is_controlled());
        assert_eq!(unc.value(), EffortLevel::Medium);
        assert_eq!(unc.step_key("right"), Some(EffortLevel::High));
        assert_eq!(unc.value(), EffortLevel::High);
        assert_eq!(unc.step_key("6"), Some(EffortLevel::Ultracode));
        assert_eq!(unc.value(), EffortLevel::Ultracode);
        assert_eq!(unc.step_key("home"), Some(EffortLevel::Low));
        assert_eq!(unc.value(), EffortLevel::Low);

        let mut ctl = EffortSliderState::controlled(EffortLevel::High);
        assert!(ctl.is_controlled());
        assert_eq!(ctl.step_key("right"), Some(EffortLevel::Extra));
        // Controlled state must NOT mutate internally until owner passes new value.
        assert_eq!(ctl.value(), EffortLevel::High);
    }

    #[test]
    fn resolves_provider_effort_capabilities_gracefully() {
        let openai = vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()];
        assert_eq!(EffortLevel::Extra.resolve_provider_effort(&openai), Some("xhigh"));
        assert_eq!(EffortLevel::Max.resolve_provider_effort(&openai), Some("xhigh"));
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&openai), Some("xhigh"));

        let claude = vec!["low".into(), "medium".into(), "high".into(), "max".into()];
        assert_eq!(EffortLevel::Max.resolve_provider_effort(&claude), Some("max"));
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&claude), Some("max"));
        assert_eq!(EffortLevel::Extra.resolve_provider_effort(&claude), Some("high"));

        let none: Vec<String> = vec![];
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&none), None);
    }
}
