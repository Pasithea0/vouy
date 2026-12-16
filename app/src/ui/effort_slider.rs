use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, Bounds, Context, EventEmitter, FontWeight, Hsla, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, Rgba, Styled,
    Window, canvas, div, fill, hsla, point, prelude::*, px, size,
};

use crate::theme::Theme;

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

/// Exact `--lumesec` violet token from the supplied design tokens.
/// Light: `#6219f3` · Dark: `#8654fb`
pub fn lumesec_accent(dark: bool) -> Hsla {
    if dark {
        rgb_u8(134, 84, 251, 1.0)
    } else {
        rgb_u8(98, 25, 243, 1.0)
    }
}

fn lumesec_rgb(dark: bool) -> [f32; 3] {
    if dark {
        [134.0, 84.0, 251.0]
    } else {
        [98.0, 25.0, 243.0]
    }
}

fn lumesec_glint_rgb(dark: bool) -> [f32; 3] {
    if dark {
        [255.0, 255.0, 255.0]
    } else {
        [201.0, 189.0, 255.0]
    }
}

fn rgb_u8(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Hsla::from(Rgba {
        r: (r as f32) / 255.0,
        g: (g as f32) / 255.0,
        b: (b as f32) / 255.0,
        a: a.clamp(0.0, 1.0),
    })
}

fn rgb_f32(rgb: [f32; 3], a: f32) -> Hsla {
    Hsla::from(Rgba {
        r: (rgb[0] / 255.0).clamp(0.0, 1.0),
        g: (rgb[1] / 255.0).clamp(0.0, 1.0),
        b: (rgb[2] / 255.0).clamp(0.0, 1.0),
        a: a.clamp(0.0, 1.0),
    })
}

fn mix_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn hash(seed: f32) -> f32 {
    let s = (seed * 127.1 + 311.7).sin() * 43758.5453;
    s - s.floor()
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

const LAST: f32 = 5.0;
const LAST_IDX: usize = 5;
const RECOMMENDED_IDX: usize = 1;
const THUMB_WIDTH: f32 = 16.0;
const TRACK_HEIGHT: f32 = 22.0;
const TRACK_PAD: f32 = THUMB_WIDTH / 2.0;
const DOT_PITCH: f32 = 3.5;
const DOT_SIZE: f32 = 1.5;
const TRAIL_LENGTH: f32 = 0.75;
const GROW_SECONDS: f32 = 0.6;
const RETRACT_SECONDS: f32 = 0.35;

#[derive(Clone, Debug)]
struct TrailSpark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: f32,
    life: f32,
    size: f32,
    mix: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct EffortSliderEvent(pub EffortLevel);

/// Native GPUI 6-level effort slider faithfully porting the supplied
/// `effort-slider.tsx` physics, pixel-dot Ultracode trail, travelling pulses,
/// arrival rings/shock/sparks, spring thumb, and rolling level label.
pub struct EffortSliderView {
    committed: EffortLevel,
    position: f32,
    velocity: f32,
    target: f32,
    live_index: Option<usize>,
    dragging: bool,
    grab_glide: bool,
    ultra: f32,
    ultra_live: bool,
    growing: bool,
    lit: bool,
    note_open: bool,
    burst_start: Option<Instant>,
    roll_start: Option<Instant>,
    roll_dir: i8,
    prev_label: &'static str,
    last_shown_idx: usize,
    sparks: Vec<TrailSpark>,
    rng_state: u32,
    start_time: Instant,
    last_frame: Instant,
    track_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl EventEmitter<EffortSliderEvent> for EffortSliderView {}

impl EffortSliderView {
    pub fn new(initial: EffortLevel) -> Self {
        let idx = initial.index();
        let at_ultra = idx == LAST_IDX;
        let now = Instant::now();
        Self {
            committed: initial,
            position: idx as f32,
            velocity: 0.0,
            target: idx as f32,
            live_index: None,
            dragging: false,
            grab_glide: false,
            ultra: if at_ultra { 1.0 } else { 0.0 },
            ultra_live: at_ultra,
            growing: at_ultra,
            lit: at_ultra,
            note_open: false,
            burst_start: None,
            roll_start: None,
            roll_dir: 1,
            prev_label: initial.label(),
            last_shown_idx: idx,
            sparks: Vec::new(),
            rng_state: 0x5A17_C0DE,
            start_time: now,
            last_frame: now,
            track_bounds: Rc::new(RefCell::new(None)),
        }
    }

    /// Syncs an external effort change (e.g. from Settings or session load)
    /// without re-emitting an event.
    pub fn set_value(&mut self, level: EffortLevel, cx: &mut Context<Self>) {
        if self.dragging || self.committed == level {
            return;
        }
        let next_idx = level.index();
        self.record_label_change(next_idx);
        self.committed = level;
        self.target = next_idx as f32;
        if reduced_motion_enabled() {
            self.position = next_idx as f32;
            self.velocity = 0.0;
        }
        self.last_frame = Instant::now();
        cx.notify();
    }

    fn next_rand(&mut self) -> f32 {
        // Fast xorshift32 PRNG in [0, 1)
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x as f32) / (u32::MAX as f32)
    }

    fn record_label_change(&mut self, next_idx: usize) {
        if next_idx != self.last_shown_idx {
            self.roll_dir = if next_idx > self.last_shown_idx { 1 } else { -1 };
            self.prev_label = EffortLevel::from_index(self.last_shown_idx).label();
            self.last_shown_idx = next_idx;
            self.roll_start = Some(Instant::now());
        }
    }

    fn track_width(&self) -> f32 {
        self.track_bounds
            .borrow()
            .map(|b| f32::from(b.size.width).max(120.0))
            .unwrap_or(224.0)
    }

    fn x_for(&self, pos: f32, width: f32) -> f32 {
        TRACK_PAD + (pos.clamp(0.0, LAST) / LAST) * (width - 2.0 * TRACK_PAD)
    }

    fn position_for_mouse_x(&self, mouse_x: Pixels) -> f32 {
        let Some(bounds) = *self.track_bounds.borrow() else {
            return self.position.clamp(0.0, LAST);
        };
        let left = f32::from(bounds.left());
        let width = f32::from(bounds.size.width).max(40.0);
        let rel = (f32::from(mouse_x) - left - TRACK_PAD) / (width - 2.0 * TRACK_PAD);
        rel.clamp(0.0, 1.0) * LAST
    }

    fn fire_arrival(&mut self, now: Instant, thumb_x: f32) {
        self.ultra_live = true;
        if reduced_motion_enabled() {
            return;
        }
        self.burst_start = Some(now);
        self.sparks.clear();
        let cy = TRACK_HEIGHT / 2.0;
        for i in 0..110 {
            let along_trail = i < 78;
            let angle = if along_trail {
                std::f32::consts::PI + (self.next_rand() - 0.5) * 1.3
            } else {
                self.next_rand() * std::f32::consts::TAU
            };
            let speed = if along_trail {
                160.0 + self.next_rand() * 520.0
            } else {
                70.0 + self.next_rand() * 230.0
            };
            let ox = (self.next_rand() - 0.5) * 6.0;
            let oy = (self.next_rand() - 0.5) * 14.0;
            let life = 0.45 + self.next_rand() * 0.75;
            let sz = if self.next_rand() < 0.25 { 2.5 } else { 1.5 };
            let mix = self.next_rand();
            self.sparks.push(TrailSpark {
                x: thumb_x + ox,
                y: cy + oy,
                vx: angle.cos() * speed,
                vy: angle.sin() * speed * if along_trail { 0.75 } else { 1.0 },
                age: 0.0,
                life,
                size: sz,
                mix,
            });
        }
    }

    fn drag_to(&mut self, mouse_x: Pixels, first: bool, cx: &mut Context<Self>) {
        let pos = self.position_for_mouse_x(mouse_x);
        if first && !reduced_motion_enabled() {
            self.target = pos;
            self.grab_glide = true;
        } else {
            self.grab_glide = false;
            self.position = pos;
            self.velocity = 0.0;
        }
        let nearest = (pos.round() as usize).min(LAST_IDX);
        if self.live_index != Some(nearest) {
            self.live_index = Some(nearest);
            self.record_label_change(nearest);
        }
        self.last_frame = Instant::now();
        cx.notify();
    }

    fn on_track_mouse_down(&mut self, e: &MouseDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        self.dragging = true;
        self.live_index = Some(self.committed.index());
        self.drag_to(e.position.x, true, cx);
    }

    fn on_track_mouse_move(&mut self, e: &MouseMoveEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && e.pressed_button == Some(MouseButton::Left) {
            self.drag_to(e.position.x, false, cx);
        } else if self.dragging && e.pressed_button.is_none() {
            self.finish_drag(cx);
        }
    }

    fn on_track_mouse_up(&mut self, _: &MouseUpEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            self.finish_drag(cx);
        }
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        let glide = self.grab_glide;
        self.dragging = false;
        self.grab_glide = false;
        let idx = ((if glide { self.target } else { self.position }).round() as i32)
            .clamp(0, LAST_IDX as i32) as usize;
        let next = EffortLevel::from_index(idx);
        self.target = idx as f32;
        self.live_index = None;
        self.record_label_change(idx);
        if next != self.committed {
            self.committed = next;
            cx.emit(EffortSliderEvent(next));
        }
        self.last_frame = Instant::now();
        cx.notify();
    }

    fn step_physics(&mut self, now: Instant, width: f32, reduced: bool) -> bool {
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        if !self.dragging || self.grab_glide {
            if reduced {
                self.position = self.target;
                self.velocity = 0.0;
            } else {
                // Under-damped spring: crisp snap with subtle natural overshoot
                let stiffness = 340.0;
                let damping = 22.0;
                let accel = (self.target - self.position) * stiffness - self.velocity * damping;
                self.velocity += accel * dt;
                self.position = (self.position + self.velocity * dt).clamp(-0.15, LAST + 0.15);
            }
        }

        let ultra_on = if self.dragging {
            (self.position.clamp(0.0, LAST).round() as usize) == LAST_IDX
        } else {
            self.committed == EffortLevel::Ultracode
        };
        let thumb_x = self.x_for(self.position, width);
        if !ultra_on {
            self.ultra_live = false;
        } else if !self.ultra_live && self.position >= LAST - 0.12 {
            self.fire_arrival(now, thumb_x);
        }

        let goal = if ultra_on && self.ultra_live { 1.0 } else { 0.0 };
        if reduced {
            self.ultra = goal;
        } else if self.ultra < goal {
            self.ultra = (self.ultra + dt / GROW_SECONDS).min(goal);
        } else if self.ultra > goal {
            self.ultra = (self.ultra - dt / RETRACT_SECONDS).max(goal);
        }
        self.growing = ultra_on;
        self.lit = goal >= 1.0;

        // Advance arrival sparks with exponential air drag
        if !self.sparks.is_empty() {
            let drag = (-dt * 3.4).exp();
            self.sparks.retain_mut(|s| {
                s.age += dt;
                if s.age >= s.life {
                    return false;
                }
                s.vx *= drag;
                s.vy *= drag;
                s.x += s.vx * dt;
                s.y += s.vy * dt;
                true
            });
        }

        let burst_age = self.burst_start.map(|b| now.duration_since(b).as_secs_f32());
        let bursting = !self.sparks.is_empty() || burst_age.is_some_and(|s| s < 1.35);
        let rolling = self.roll_start.is_some_and(|r| now.duration_since(r).as_secs_f32() < 0.24);
        let settled = !self.dragging
            && (self.position - self.target).abs() < 0.0005
            && self.velocity.abs() < 0.001
            && (self.ultra - goal).abs() < 0.0005;
        let ambient = !reduced && self.ultra > 0.0;
        !settled || ambient || bursting || rolling
    }
}

impl Render for EffortSliderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let dark = t.is_dark();
        let reduced = reduced_motion_enabled();
        let now = Instant::now();
        let width = self.track_width();
        let keep_animating = self.step_physics(now, width, reduced);
        if keep_animating {
            window.request_animation_frame();
        }

        let elapsed = now.duration_since(self.start_time).as_secs_f32();
        let shown_idx = self.live_index.unwrap_or_else(|| self.committed.index());
        let shown_level = EffortLevel::from_index(shown_idx);
        let is_ultra = shown_level.is_ultracode();

        let accent_rgb = lumesec_rgb(dark);
        let glint_rgb = lumesec_glint_rgb(dark);

        let track_bg = if dark {
            hsla(0.0, 0.0, 0.16, 1.0)
        } else {
            hsla(0.0, 0.0, 0.945, 1.0)
        };
        let dot_rgb = if dark {
            [86.0, 86.0, 96.0]
        } else {
            [170.0, 170.0, 180.0]
        };

        // Shimmering Ultracode text color & rolling vertical slide
        let roll_t = self
            .roll_start
            .map(|r| (now.duration_since(r).as_secs_f32() / 0.19).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        let roll_eased = ease_out_cubic(roll_t);
        let burst_age = self.burst_start.map(|b| now.duration_since(b).as_secs_f32());

        let label_el: AnyElement = if is_ultra {
            let shimmer = if reduced {
                0.0
            } else {
                let phase = (elapsed % 2.6) / 2.6;
                let wave = if phase < 0.7 {
                    let k = phase / 0.7;
                    (k * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                wave * 0.42
            };
            let pop_boost = burst_age
                .filter(|&s| !reduced && s < 0.56)
                .map(|s| {
                    let k = s / 0.56;
                    (k * std::f32::consts::PI).sin() * 0.45
                })
                .unwrap_or(0.0);
            let col = rgb_f32(mix_rgb(accent_rgb, glint_rgb, (shimmer + pop_boost).min(0.85)), 1.0);
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(col)
                .child(shown_level.label())
                .into_any_element()
        } else if !reduced && roll_t < 1.0 {
            let dir = self.roll_dir as f32;
            let in_y = dir * (1.0 - roll_eased) * 7.0;
            let out_y = -dir * roll_eased * 7.0;
            div()
                .relative()
                .h(px(18.))
                .min_w(px(64.))
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(out_y))
                        .opacity((1.0 - roll_eased).clamp(0.0, 1.0))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(self.prev_label),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(in_y))
                        .opacity(roll_eased)
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text)
                        .child(shown_level.label()),
                )
                .into_any_element()
        } else {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(shown_level.label())
                .into_any_element()
        };

        // Snapshot animation state for the 60fps canvas closure
        let ultra = self.ultra;
        let growing = self.growing;
        let lit = self.lit;
        let pos_clamped = self.position.clamp(0.0, LAST);
        let sparks_snapshot = self.sparks.clone();
        let bounds_cell = self.track_bounds.clone();
        let fg_tick = t.text;

        let track_canvas = canvas(
            move |bounds, _, _| {
                *bounds_cell.borrow_mut() = Some(bounds);
                bounds
            },
            move |bounds: Bounds<Pixels>, _, window, _| {
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                let origin_x = f32::from(bounds.left());
                let origin_y = f32::from(bounds.top());
                let thumb_x = TRACK_PAD + (pos_clamped / LAST) * (w - 2.0 * TRACK_PAD);

                // 1. Ultracode pixel lattice trail + violet bloom
                if ultra > 0.001 {
                    let growth = if growing { ease_out_cubic(ultra) } else { ultra };
                    let start = thumb_x - THUMB_WIDTH / 2.0;
                    let length = w * TRAIL_LENGTH;
                    let bloom_max_a = 0.26 * smoothstep(0.0, 0.35, growth);

                    // Soft horizontal violet bloom behind the trail
                    let strips = 24usize;
                    let trail_left = (start - length).max(0.0);
                    let trail_span = (start - trail_left).max(0.0);
                    if trail_span > 0.5 && bloom_max_a > 0.004 {
                        let sw = trail_span / (strips as f32);
                        for s in 0..strips {
                            let frac = 1.0 - (s as f32 + 0.5) / (strips as f32); // 1 near thumb -> 0 at far left
                            let a = bloom_max_a * frac * frac;
                            if a < 0.003 {
                                continue;
                            }
                            let sx = origin_x + start - (s as f32 + 1.0) * sw;
                            window.paint_quad(fill(
                                Bounds::new(point(px(sx), px(origin_y)), size(px(sw + 0.6), px(h))),
                                rgb_f32(accent_rgb, a),
                            ));
                        }
                    }

                    // Travelling right-to-left light pulses
                    let p0 = (elapsed * 0.48) % 1.3;
                    let p1 = (elapsed * 0.48 + 0.62) % 1.3;
                    let pulse_strength = if reduced { 0.0 } else { smoothstep(0.55, 1.0, growth) };
                    let flash_window = if growing && !reduced {
                        1.0 - smoothstep(0.9, 1.0, growth)
                    } else {
                        0.0
                    };
                    let burst_glow = burst_age
                        .filter(|&s| !reduced && s < 1.5)
                        .map(|s| (-s / 0.28).exp())
                        .unwrap_or(0.0);

                    let cols = ((w - 4.0) / DOT_PITCH).floor().max(0.0) as usize;
                    let rows = ((h - 4.0) / DOT_PITCH).floor().max(0.0) as usize;
                    let left_pad = (w - ((cols.saturating_sub(1)) as f32) * DOT_PITCH) / 2.0;
                    let top_pad = (h - ((rows.saturating_sub(1)) as f32) * DOT_PITCH) / 2.0;

                    for col in 0..cols {
                        let dx = left_pad + (col as f32) * DOT_PITCH;
                        let n = (start - dx) / length;
                        if !(0.0..=1.0).contains(&n) {
                            continue;
                        }
                        let mut pulse = 0.0;
                        if pulse_strength > 0.0 {
                            let d0 = n - p0;
                            let d1 = n - p1;
                            pulse = ((-d0 * d0 / (2.0 * 0.045 * 0.045)).exp()
                                + (-d1 * d1 / (2.0 * 0.045 * 0.045)).exp())
                            .min(1.0)
                                * pulse_strength
                                * (1.0 - n * 0.35);
                        }
                        let density_limit =
                            0.9 - 0.8 * n.powf(0.85) + pulse * 0.25 + burst_glow * 0.75;

                        for row in 0..rows {
                            let seed = (col * 31 + row * 7 + 1) as f32;
                            let d_density = hash(seed);
                            if d_density > density_limit {
                                continue;
                            }
                            let d_jitter = hash(seed + 1.13);
                            let threshold = n * 0.82 + d_jitter * 0.18;
                            let appear = ((growth - threshold) / 0.07).clamp(0.0, 1.0);
                            if appear <= 0.0 {
                                continue;
                            }

                            let mut alpha = 0.95 - 0.68 * n;
                            let tint = (1.0 - smoothstep(0.2, 1.0, n) * 0.85).clamp(0.0, 1.0);
                            let mut white = 0.0;

                            if flash_window > 0.0 {
                                let flash = (-(growth - threshold) / 0.05).exp() * flash_window;
                                alpha += flash * 0.5;
                                white += flash * 0.7;
                            }
                            if !reduced {
                                let phase = hash(seed + 0.37) * std::f32::consts::TAU;
                                let speed = 2.0 + hash(seed + 0.71) * 5.0;
                                alpha *= 0.66 + 0.34 * (elapsed * speed + phase).sin();
                            }
                            alpha += pulse * 0.6 + burst_glow * 0.7;
                            white = (white + pulse * 0.55 + burst_glow * 0.55).clamp(0.0, 1.0);
                            alpha = (alpha * appear * (1.0 - smoothstep(0.82, 1.0, n) * 0.6))
                                .clamp(0.0, 1.0);
                            if alpha < 0.02 {
                                continue;
                            }

                            let base_c = mix_rgb(dot_rgb, accent_rgb, tint);
                            let final_c = mix_rgb(base_c, glint_rgb, white);
                            let dy = top_pad + (row as f32) * DOT_PITCH;
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(
                                        px(origin_x + dx - DOT_SIZE / 2.0),
                                        px(origin_y + dy - DOT_SIZE / 2.0),
                                    ),
                                    size(px(DOT_SIZE), px(DOT_SIZE)),
                                ),
                                rgb_f32(final_c, alpha),
                            ));
                        }
                    }
                }

                // 2. Six stop tick marks (Recommended = Medium is taller & stronger)
                let tick_dim = if lit { 0.45 } else { 1.0 };
                for i in 0..=LAST_IDX {
                    let tx = TRACK_PAD + ((i as f32) / LAST) * (w - 2.0 * TRACK_PAD);
                    let is_rec = i == RECOMMENDED_IDX;
                    let th = if is_rec { 10.0 } else { 6.0 };
                    let ty = (h - th) / 2.0;
                    let ta = (if is_rec { 0.48 } else { 0.24 }) * tick_dim;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(origin_x + tx - 1.0), px(origin_y + ty)),
                            size(px(2.0), px(th)),
                        ),
                        Hsla { a: ta, ..fg_tick },
                    ));
                }

                // 3. Arrival shock streak beam firing left along the track (420ms)
                if let Some(since) = burst_age.filter(|&s| !reduced && s < 0.42) {
                    let k = since / 0.42;
                    let reach = ease_out_cubic((k * 1.6).min(1.0)) * w * 0.9;
                    let max_a = 0.55 * (1.0 - k);
                    let thickness = 3.0 + 8.0 * (1.0 - k);
                    let segs = 18usize;
                    let sw = reach / (segs as f32);
                    for s in 0..segs {
                        let frac = 1.0 - (s as f32 + 0.5) / (segs as f32);
                        let c = if frac > 0.75 {
                            mix_rgb(accent_rgb, glint_rgb, (frac - 0.75) * 4.0)
                        } else {
                            accent_rgb
                        };
                        let a = max_a * frac;
                        let sx = origin_x + thumb_x - (s as f32 + 1.0) * sw;
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(sx), px(origin_y + h / 2.0 - thickness / 2.0)),
                                size(px(sw + 0.6), px(thickness)),
                            ),
                            rgb_f32(c, a),
                        ));
                    }
                }

                // 4. Arrival pixel sparks flying outward (can extend beyond the track!)
                for sp in &sparks_snapshot {
                    let life = (1.0 - sp.age / sp.life).clamp(0.0, 1.0);
                    let hot = (1.0 - sp.age / 0.12).max(0.0);
                    let col = mix_rgb(accent_rgb, glint_rgb, (sp.mix * 0.6 + hot).min(1.0));
                    let a = life.powf(1.3);
                    let sx = (origin_x + sp.x * 2.0).round() / 2.0;
                    let sy = (origin_y + sp.y * 2.0).round() / 2.0;
                    window.paint_quad(fill(
                        Bounds::new(point(px(sx), px(sy)), size(px(sp.size), px(sp.size))),
                        rgb_f32(col, a),
                    ));
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full();

        // Compute thumb geometry + Ultracode arrival pop & breathing glow
        let thumb_left = (pos_clamped / LAST) * (width - THUMB_WIDTH);
        let breath = if lit && !reduced {
            0.5 + 0.5 * ((elapsed / 2.6) * std::f32::consts::TAU).sin()
        } else {
            0.0
        };
        let pop_scale = burst_age
            .filter(|&s| !reduced && s < 0.55)
            .map(|s| {
                let k = s / 0.55;
                if k < 0.4 {
                    0.9 + (k / 0.4) * 0.28
                } else {
                    1.18 - ((k - 0.4) / 0.6) * 0.18
                }
            })
            .unwrap_or(if self.dragging { 0.93 } else { 1.0 });
        let thumb_w = THUMB_WIDTH * pop_scale;
        let thumb_h = TRACK_HEIGHT * pop_scale.min(1.12);
        let thumb_ox = thumb_left - (thumb_w - THUMB_WIDTH) / 2.0;
        let thumb_oy = -(thumb_h - TRACK_HEIGHT) / 2.0;

        // 3 expanding arrival rings + radial flash around the thumb
        let mut burst_overlays: Vec<AnyElement> = Vec::new();
        if let Some(since) = burst_age.filter(|&s| !reduced && s < 1.25) {
            if since < 0.55 {
                let k = ease_out_cubic(since / 0.55);
                let r = 12.0 + k * 42.0;
                let a = (1.0 - k) * 0.55;
                burst_overlays.push(
                    div()
                        .absolute()
                        .left(px(thumb_left + THUMB_WIDTH / 2.0 - r / 2.0))
                        .top(px(TRACK_HEIGHT / 2.0 - r / 2.0))
                        .w(px(r))
                        .h(px(r))
                        .rounded_full()
                        .bg(rgb_f32(glint_rgb, a))
                        .into_any_element(),
                );
            }
            for &(dur, delay) in &[(0.75f32, 0.0f32), (0.90, 0.08), (1.05, 0.18)] {
                if since >= delay && since < delay + dur {
                    let k = ease_out_cubic((since - delay) / dur);
                    let rw = THUMB_WIDTH * (1.0 + k * 2.8);
                    let rh = TRACK_HEIGHT * (1.0 + k * 1.6);
                    let a = (1.0 - k) * 0.78;
                    burst_overlays.push(
                        div()
                            .absolute()
                            .left(px(thumb_left + THUMB_WIDTH / 2.0 - rw / 2.0))
                            .top(px(TRACK_HEIGHT / 2.0 - rh / 2.0))
                            .w(px(rw))
                            .h(px(rh))
                            .rounded(px(7.0 + k * 8.0))
                            .border_2()
                            .border_color(rgb_f32(accent_rgb, a))
                            .into_any_element(),
                    );
                }
            }
        }

        // Layered soft violet halo behind the thumb when Ultracode is lit
        let halo_overlays: Vec<AnyElement> = if lit {
            let spread1 = 10.0 + breath * 8.0;
            let spread2 = 20.0 + breath * 12.0;
            vec![
                div()
                    .absolute()
                    .left(px(thumb_left - spread2 / 2.0))
                    .top(px(-spread2 / 2.0))
                    .w(px(THUMB_WIDTH + spread2))
                    .h(px(TRACK_HEIGHT + spread2))
                    .rounded(px(14.))
                    .bg(rgb_f32(accent_rgb, 0.14 + breath * 0.08))
                    .into_any_element(),
                div()
                    .absolute()
                    .left(px(thumb_left - spread1 / 2.0))
                    .top(px(-spread1 / 2.0))
                    .w(px(THUMB_WIDTH + spread1))
                    .h(px(TRACK_HEIGHT + spread1))
                    .rounded(px(10.))
                    .bg(rgb_f32(accent_rgb, 0.24 + breath * 0.14))
                    .into_any_element(),
            ]
        } else {
            Vec::new()
        };

        let thumb = div()
            .absolute()
            .left(px(thumb_ox))
            .top(px(thumb_oy))
            .w(px(thumb_w))
            .h(px(thumb_h))
            .rounded(px(6.))
            .bg(rgb_u8(255, 255, 255, 1.0))
            .border_1()
            .border_color(if lit {
                rgb_f32(accent_rgb, 0.65 + breath * 0.25)
            } else {
                hsla(0.0, 0.0, 0.0, if dark { 0.35 } else { 0.16 })
            })
            .shadow_sm();

        // Recommended caption aligned directly beneath stop 1 ("Medium")
        let rec_center = TRACK_PAD + ((RECOMMENDED_IDX as f32) / LAST) * (width - 2.0 * TRACK_PAD);
        let rec_left = (rec_center - 38.0).clamp(0.0, (width - 78.0).max(0.0));

        // Clean `?` help button matching the reference SVG circle-question mark
        let note_open = self.note_open;
        let help_btn = div()
            .id("effort-help-btn")
            .ml_auto()
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(note_open, |d| d.bg(t.hover))
            .hover(|s| s.bg(t.hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.note_open = !this.note_open;
                cx.notify();
            }))
            .child(
                div()
                    .size(px(15.))
                    .rounded_full()
                    .border_1()
                    .border_color(if note_open { t.text } else { t.muted })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if note_open { t.text } else { t.muted })
                    .child("?"),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(10.))
            .pt(px(10.))
            .pb(px(8.))
            .child(
                div()
                    .min_h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().text_size(px(13.)).text_color(t.muted).child("Effort"))
                    .child(label_el)
                    .child(help_btn),
            )
            .when(note_open, |d| {
                d.child(
                    div()
                        .mt(px(-3.))
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(t.muted)
                        .child("Higher effort thinks longer before answering. Ultracode also lets the agent plan multi-agent workflows on its own."),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child("Faster")
                    .child("Smarter"),
            )
            .child(
                div()
                    .id("effort-track")
                    .relative()
                    .w_full()
                    .h(px(TRACK_HEIGHT))
                    .rounded(px(8.))
                    .bg(track_bg)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_track_mouse_down))
                    .on_mouse_move(cx.listener(Self::on_track_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_track_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_track_mouse_up))
                    .child(track_canvas)
                    .children(burst_overlays)
                    .children(halo_overlays)
                    .child(thumb),
            )
            .child(
                div().relative().h(px(15.)).w_full().child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(rec_left))
                        .text_size(px(11.5))
                        .text_color(t.muted)
                        .child("Recommended"),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_levels_roundtrip_and_order() {
        assert_eq!(EffortLevel::ALL.len(), 6);
        assert_eq!(EffortLevel::RECOMMENDED, EffortLevel::Medium);
        for (idx, level) in EffortLevel::ALL.iter().enumerate() {
            assert_eq!(level.index(), idx);
            assert_eq!(EffortLevel::from_index(idx), *level);
            assert_eq!(EffortLevel::parse(level.wire_value()), Some(*level));
        }
        assert_eq!(EffortLevel::parse("xhigh"), Some(EffortLevel::Extra));
        assert_eq!(EffortLevel::parse("ultra"), Some(EffortLevel::Ultracode));
        assert_eq!(EffortLevel::parse("balanced"), Some(EffortLevel::Medium));
    }

    #[test]
    fn provider_effort_mapping_accounts_for_provider_capabilities() {
        let openai: Vec<String> = vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()];
        assert_eq!(EffortLevel::Low.resolve_provider_effort(&openai), Some("low"));
        assert_eq!(EffortLevel::Medium.resolve_provider_effort(&openai), Some("medium"));
        assert_eq!(EffortLevel::High.resolve_provider_effort(&openai), Some("high"));
        assert_eq!(EffortLevel::Extra.resolve_provider_effort(&openai), Some("xhigh"));
        assert_eq!(EffortLevel::Max.resolve_provider_effort(&openai), Some("xhigh"));
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&openai), Some("xhigh"));

        let claude: Vec<String> = vec!["low".into(), "medium".into(), "high".into(), "max".into()];
        assert_eq!(EffortLevel::Extra.resolve_provider_effort(&claude), Some("high"));
        assert_eq!(EffortLevel::Max.resolve_provider_effort(&claude), Some("max"));
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&claude), Some("max"));

        let none: Vec<String> = vec![];
        assert_eq!(EffortLevel::Ultracode.resolve_provider_effort(&none), None);
    }

    #[test]
    fn controlled_and_uncontrolled_slider_state_behave_correctly() {
        let mut uncontrolled = EffortSliderState::uncontrolled(EffortLevel::Medium);
        assert!(!uncontrolled.is_controlled());
        assert_eq!(uncontrolled.value(), EffortLevel::Medium);
        assert_eq!(uncontrolled.step_key("right"), Some(EffortLevel::High));
        assert_eq!(uncontrolled.value(), EffortLevel::High);
        assert_eq!(uncontrolled.step_key("end"), Some(EffortLevel::Ultracode));
        assert_eq!(uncontrolled.value(), EffortLevel::Ultracode);
        assert_eq!(uncontrolled.step_key("right"), None);
        assert_eq!(uncontrolled.step_key("home"), Some(EffortLevel::Low));
        assert_eq!(uncontrolled.value(), EffortLevel::Low);

        let mut controlled = EffortSliderState::controlled(EffortLevel::High);
        assert!(controlled.is_controlled());
        assert_eq!(controlled.value(), EffortLevel::High);
        assert_eq!(controlled.step_key("right"), Some(EffortLevel::Extra));
        assert_eq!(controlled.value(), EffortLevel::High);
    }
}
