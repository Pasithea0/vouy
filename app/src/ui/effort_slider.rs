use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Bounds, FontWeight, Hsla, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderOnce, SharedString, Size,
    Styled, Window, div, ease_out_quint, fill, prelude::*, px,
};

use crate::theme::Theme;

pub const STANDARD_EFFORT_LEVELS: [(&str, &str); 6] = [
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "Extra"),
    ("max", "Max"),
    ("ultracode", "Ultracode"),
];

pub fn standard_choices() -> Vec<(String, String)> {
    STANDARD_EFFORT_LEVELS
        .iter()
        .map(|(v, l)| ((*v).to_string(), (*l).to_string()))
        .collect()
}

fn display_label(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "xhigh" | "extra_high" | "extra high" => "Extra".into(),
        "ultracode" | "ultra" => "Ultracode".into(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

type SelectCallback = Rc<dyn Fn(String, &mut Window, &mut App) + 'static>;

struct SliderState {
    dragging: bool,
    /// Continuous fractional position while dragging (0.0 ..= (count-1) as f32)
    drag_pos: Option<f32>,
    preview_idx: Option<usize>,
    /// Previous committed index for spring glide & label roll
    from_pos: f32,
    to_pos: f32,
    glide_start: Option<Instant>,
    /// Label roll animation metadata
    roll_gen: u64,
    roll_dir: f32,
    /// Arrival burst on hitting the top stop
    burst_start: Option<Instant>,
    /// Continuous pulse clock for top-level ambient shimmer
    trail_start: Option<Instant>,
}

impl Default for SliderState {
    fn default() -> Self {
        Self {
            dragging: false,
            drag_pos: None,
            preview_idx: None,
            from_pos: 0.0,
            to_pos: 0.0,
            glide_start: None,
            roll_gen: 0,
            roll_dir: 1.0,
            burst_start: None,
            trail_start: None,
        }
    }
}

#[derive(IntoElement)]
pub struct EffortSlider {
    id: SharedString,
    choices: Vec<(String, String)>,
    current: String,
    recommended: Option<String>,
    width: f32,
    theme: Theme,
    on_select: Option<SelectCallback>,
}

impl EffortSlider {
    pub fn new(
        id: impl Into<SharedString>,
        choices: Vec<(String, String)>,
        current: impl Into<String>,
        theme: Theme,
    ) -> Self {
        let choices = if choices.is_empty() {
            standard_choices()
        } else {
            choices
        };
        Self {
            id: id.into(),
            choices,
            current: current.into(),
            recommended: None,
            width: 248.,
            theme,
            on_select: None,
        }
    }

    #[allow(dead_code)]
    pub fn recommended(mut self, value: impl Into<String>) -> Self {
        self.recommended = Some(value.into());
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width = width_px.max(160.);
        self
    }

    pub fn on_select(mut self, cb: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(cb));
        self
    }
}

const THUMB_W: f32 = 16.0;
const TRACK_H: f32 = 22.0;
const TRACK_PAD: f32 = THUMB_W * 0.5;
const GLIDE_SECS: f32 = 0.28;
const BURST_SECS: f32 = 0.72;

fn is_top_stop(idx: usize, count: usize) -> bool {
    count > 1 && idx + 1 == count
}

fn pos_for_x(x: Pixels, bounds: Bounds<Pixels>, count: usize, pad: f32) -> f32 {
    if count <= 1 {
        return 0.0;
    }
    let w = f32::from(bounds.size.width);
    if w <= pad * 2. {
        return 0.0;
    }
    let rel = (f32::from(x - bounds.origin.x) - pad) / (w - pad * 2.);
    rel.clamp(0.0, 1.0) * (count - 1) as f32
}

#[cfg(test)]
fn index_for_x(x: Pixels, bounds: Bounds<Pixels>, count: usize, pad: f32) -> usize {
    pos_for_x(x, bounds, count, pad).round() as usize
}

fn stop_x(pos: f32, count: usize, track_w: f32, pad: f32) -> f32 {
    if count <= 1 {
        return track_w * 0.5;
    }
    let span = (track_w - pad * 2.).max(0.);
    pad + span * (pos / (count - 1) as f32)
}

/// Under-damped spring interpolation (quick snap with subtle overshoot, matches the React ref).
fn spring_interp(from: f32, to: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t >= 1.0 {
        return to;
    }
    let eased = 1.0 - (-7.5 * t).exp() * (9.5 * t).cos();
    from + (to - from) * eased
}

fn hash_f32(seed: u32) -> f32 {
    let x = ((seed as f32) * 12.9898).sin() * 43758.5453;
    x - x.floor()
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl RenderOnce for EffortSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            choices,
            current,
            recommended,
            width,
            theme,
            on_select,
        } = self;

        let count = choices.len();
        let current_idx = choices
            .iter()
            .position(|(v, _)| v.eq_ignore_ascii_case(&current))
            .unwrap_or(0);
        let rec_idx = recommended
            .as_deref()
            .and_then(|r| choices.iter().position(|(v, _)| v.eq_ignore_ascii_case(r)));

        let state = window.use_keyed_state(
            SharedString::from(format!("effort-slider-{id}")),
            cx,
            |_, _| SliderState {
                from_pos: current_idx as f32,
                to_pos: current_idx as f32,
                trail_start: if is_top_stop(current_idx, count) {
                    Some(Instant::now())
                } else {
                    None
                },
                ..Default::default()
            },
        );

        let now = Instant::now();
        let (active_idx, dragging, thumb_pos, roll_gen, roll_dir, burst_age, trail_age, animating) = {
            let st = state.read(cx);
            let idx = st
                .preview_idx
                .unwrap_or(current_idx)
                .min(count.saturating_sub(1));
            let pos = if let Some(dp) = st.drag_pos {
                dp.clamp(0.0, (count - 1) as f32)
            } else if let Some(gs) = st.glide_start {
                let t = now.saturating_duration_since(gs).as_secs_f32() / GLIDE_SECS;
                if t < 1.0 {
                    spring_interp(st.from_pos, st.to_pos, t)
                } else {
                    idx as f32
                }
            } else {
                idx as f32
            };
            let gliding = st
                .glide_start
                .is_some_and(|gs| now.saturating_duration_since(gs).as_secs_f32() < GLIDE_SECS);
            let burst_age = st
                .burst_start
                .map(|bs| now.saturating_duration_since(bs).as_secs_f32())
                .filter(|&a| a < BURST_SECS);
            let top = is_top_stop(idx, count);
            let trail_age = if top {
                Some(
                    st.trail_start
                        .map(|ts| now.saturating_duration_since(ts).as_secs_f32())
                        .unwrap_or(1.0),
                )
            } else {
                None
            };
            (
                idx,
                st.dragging,
                pos,
                st.roll_gen,
                st.roll_dir,
                burst_age,
                trail_age,
                gliding || burst_age.is_some() || top,
            )
        };

        if animating {
            window.request_animation_frame();
        }

        let (active_val, raw_label) = &choices[active_idx];
        let active_label = display_label(if raw_label.is_empty() {
            active_val
        } else {
            raw_label
        });
        let ultra = is_top_stop(active_idx, count);

        let violet: Hsla = gpui::rgb(if theme.is_dark() { 0x8654fb } else { 0x6219f3 }).into();
        let glint: Hsla = gpui::rgb(if theme.is_dark() { 0xffffff } else { 0xc9bdff }).into();
        let track_bg = if theme.is_dark() {
            gpui::hsla(0., 0., 1., 0.08)
        } else {
            gpui::hsla(0., 0., 0., 0.075)
        };
        let tick_normal = if theme.is_dark() {
            gpui::hsla(0., 0., 1., 0.24)
        } else {
            gpui::hsla(0., 0., 0., 0.22)
        };
        let tick_rec = if theme.is_dark() {
            gpui::hsla(0., 0., 1., 0.44)
        } else {
            gpui::hsla(0., 0., 0., 0.42)
        };
        let knob_bg: Hsla = gpui::rgb(0xffffff).into();

        let track_w = width;
        let thumb_cx = stop_x(thumb_pos, count, track_w, TRACK_PAD);

        let bounds_cell = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measure_cell = bounds_cell.clone();

        let state_down = state.clone();
        let bounds_down = bounds_cell.clone();

        let state_move = state.clone();
        let bounds_move = bounds_cell.clone();

        let choices_up = choices.clone();
        let state_up = state.clone();
        let cb_up = on_select.clone();

        let choices_up_out = choices.clone();
        let state_up_out = state.clone();
        let cb_up_out = on_select.clone();

        let ticks: Vec<AnyElement> = (0..count)
            .map(|i| {
                let x = stop_x(i as f32, count, track_w, TRACK_PAD);
                let is_rec = rec_idx == Some(i);
                let h = if is_rec { 10.0 } else { 6.0 };
                let top = (TRACK_H - h) * 0.5;
                let color = if is_rec { tick_rec } else { tick_normal };
                div()
                    .absolute()
                    .left(px(x - 1.0))
                    .top(px(top))
                    .w(px(2.0))
                    .h(px(h))
                    .rounded(px(1.0))
                    .bg(if ultra { color.opacity(0.45) } else { color })
                    .into_any_element()
            })
            .collect();

        // Compact rectangular white knob matching the reference (16x22, rounded-md)
        // Subtle pop scale on arrival burst
        let pop_scale = burst_age
            .map(|a| {
                let k = (a / 0.35).clamp(0.0, 1.0);
                1.0 + 0.14 * (k * std::f32::consts::PI).sin() * (1.0 - k)
            })
            .unwrap_or(1.0);
        let base_w = if dragging { THUMB_W - 1.5 } else { THUMB_W };
        let base_h = if dragging { TRACK_H - 1.5 } else { TRACK_H };
        let knob_w = base_w * pop_scale;
        let knob_h = (base_h * (1.0 + (pop_scale - 1.0) * 0.5)).min(TRACK_H);
        let knob_left = (thumb_cx - knob_w * 0.5).clamp(0., (track_w - knob_w).max(0.));
        let knob_top = (TRACK_H - knob_h) * 0.5;

        // Single GPU-accelerated canvas for the reference pixel-lattice trail, travelling light pulse & arrival sparks
        let paint_violet = violet;
        let paint_glint = glint;
        let paint_thumb_cx = thumb_cx;
        let paint_trail_age = trail_age;
        let paint_burst_age = burst_age;

        let fx_canvas = gpui::canvas(
            move |bounds, _, _| {
                measure_cell.set(bounds);
                bounds
            },
            move |bounds, _, window, _| {
                let Some(t_age) = paint_trail_age else {
                    return;
                };
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                let growth = (t_age / 0.45).clamp(0.0, 1.0);
                let growth_eased = 1.0 - (1.0 - growth).powi(3);
                let start = paint_thumb_cx - THUMB_W * 0.5;
                let trail_len = w * 0.78;
                if start <= 2.0 {
                    return;
                }

                // Soft violet bloom behind trail
                let bloom_steps = 8usize;
                for s in 0..bloom_steps {
                    let frac = s as f32 / bloom_steps as f32;
                    let seg_w = (trail_len * growth_eased) / bloom_steps as f32;
                    let x0 = (start - (s as f32 + 1.0) * seg_w).max(0.0);
                    let a = 0.22 * (1.0 - frac).powi(2) * smoothstep(0.0, 0.35, growth_eased);
                    if a > 0.005 {
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: bounds.origin.x + px(x0),
                                    y: bounds.origin.y,
                                },
                                size: Size {
                                    width: px(seg_w + 1.0),
                                    height: px(h),
                                },
                            },
                            paint_violet.opacity(a),
                        ));
                    }
                }

                // Reference 1.5px square pixel lattice with travelling light pulses
                let pitch = 3.5_f32;
                let dot_sz = 1.5_f32;
                let cols = ((w - 4.0) / pitch).floor() as i32;
                let rows = ((h - 4.0) / pitch).floor() as i32;
                let left0 = (w - (cols - 1) as f32 * pitch) * 0.5;
                let top0 = (h - (rows - 1) as f32 * pitch) * 0.5;

                let p1 = (t_age * 0.48) % 1.3;
                let p2 = (t_age * 0.48 + 0.62) % 1.3;
                let pulse_strength = smoothstep(0.45, 1.0, growth_eased);
                let burst_glow = paint_burst_age
                    .map(|ba| (-ba / 0.25).exp())
                    .unwrap_or(0.0);

                for col in 0..cols {
                    let dx = left0 + col as f32 * pitch;
                    let n = (start - dx) / trail_len;
                    if !(0.0..=1.0).contains(&n) {
                        continue;
                    }
                    let d1 = n - p1;
                    let d2 = n - p2;
                    let pulse = ((-d1 * d1 / (2.0 * 0.048 * 0.048)).exp()
                        + (-d2 * d2 / (2.0 * 0.048 * 0.048)).exp())
                    .min(1.0)
                        * pulse_strength
                        * (1.0 - n * 0.35);

                    for row in 0..rows {
                        let seed = (col as u32) * 31 + (row as u32) * 7 + 1;
                        let density_rnd = hash_f32(seed);
                        let density =
                            0.88 - 0.78 * n.powf(0.85) + pulse * 0.28 + burst_glow * 0.65;
                        if density_rnd > density {
                            continue;
                        }
                        let jitter = hash_f32(seed + 11);
                        let threshold = n * 0.82 + jitter * 0.18;
                        let appear = ((growth_eased - threshold) / 0.08).clamp(0.0, 1.0);
                        if appear <= 0.01 {
                            continue;
                        }
                        let phase = hash_f32(seed + 37) * std::f32::consts::TAU;
                        let speed = 2.0 + hash_f32(seed + 71) * 4.5;
                        let twinkle = 0.66 + 0.34 * (t_age * speed + phase).sin();
                        let alpha = ((0.92 - 0.65 * n) * twinkle + pulse * 0.55 + burst_glow * 0.5)
                            * appear
                            * (1.0 - smoothstep(0.8, 1.0, n) * 0.6);
                        let alpha = alpha.clamp(0.0, 1.0);
                        if alpha < 0.03 {
                            continue;
                        }
                        let dy = top0 + row as f32 * pitch;
                        let color = if pulse > 0.35 || burst_glow > 0.35 {
                            paint_glint.opacity(alpha)
                        } else {
                            paint_violet.opacity(alpha)
                        };
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: bounds.origin.x + px(dx - dot_sz * 0.5),
                                    y: bounds.origin.y + px(dy - dot_sz * 0.5),
                                },
                                size: Size {
                                    width: px(dot_sz),
                                    height: px(dot_sz),
                                },
                            },
                            color,
                        ));
                    }
                }

                // Arrival shock streak shooting left on landing
                if let Some(ba) = paint_burst_age {
                    if ba < 0.38 {
                        let k = ba / 0.38;
                        let reach = (1.0 - (1.0 - (k * 1.4).min(1.0)).powi(3)) * w * 0.88;
                        let thickness = 2.5 + 6.5 * (1.0 - k);
                        let a = 0.5 * (1.0 - k);
                        let sx = (paint_thumb_cx - reach).max(0.0);
                        let sw = (paint_thumb_cx - sx).max(0.0);
                        window.paint_quad(fill(
                            Bounds {
                                origin: Point {
                                    x: bounds.origin.x + px(sx),
                                    y: bounds.origin.y + px((h - thickness) * 0.5),
                                },
                                size: Size {
                                    width: px(sw),
                                    height: px(thickness),
                                },
                            },
                            paint_glint.opacity(a),
                        ));
                    }
                }
            },
        )
        .size_full();

        let track = div()
            .id(SharedString::from(format!("effort-track-{id}")))
            .relative()
            .w(px(track_w))
            .h(px(TRACK_H))
            .rounded(px(8.))
            .bg(track_bg)
            .overflow_hidden()
            .cursor_pointer()
            .child(div().absolute().inset_0().child(fx_canvas))
            .children(ticks)
            // White rounded-rect slider handle (16x22, rounded-md)
            .child(
                div()
                    .absolute()
                    .left(px(knob_left))
                    .top(px(knob_top))
                    .w(px(knob_w))
                    .h(px(knob_h))
                    .rounded(px(6.))
                    .bg(knob_bg)
                    .when(ultra, |d| {
                        d.border_1().border_color(violet.opacity(0.6))
                    }),
            )
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                let b = bounds_down.get();
                let pos = pos_for_x(ev.position.x, b, count, TRACK_PAD);
                let idx = pos.round() as usize;
                state_down.update(cx, |s, cx| {
                    let prev = s.preview_idx.unwrap_or(current_idx);
                    if idx != prev {
                        s.roll_gen = s.roll_gen.wrapping_add(1);
                        s.roll_dir = if idx > prev { 1.0 } else { -1.0 };
                    }
                    s.dragging = true;
                    s.drag_pos = Some(pos);
                    s.preview_idx = Some(idx);
                    if is_top_stop(idx, count) && !is_top_stop(prev, count) {
                        s.burst_start = Some(Instant::now());
                        s.trail_start = Some(Instant::now());
                    }
                    cx.notify();
                });
                cx.stop_propagation();
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, _, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                if !state_move.read(cx).dragging {
                    return;
                }
                let b = bounds_move.get();
                let pos = pos_for_x(ev.position.x, b, count, TRACK_PAD);
                let idx = pos.round() as usize;
                state_move.update(cx, |s, cx| {
                    let prev = s.preview_idx.unwrap_or(current_idx);
                    s.drag_pos = Some(pos);
                    if idx != prev {
                        s.preview_idx = Some(idx);
                        s.roll_gen = s.roll_gen.wrapping_add(1);
                        s.roll_dir = if idx > prev { 1.0 } else { -1.0 };
                        if is_top_stop(idx, count) && !is_top_stop(prev, count) {
                            s.burst_start = Some(Instant::now());
                            s.trail_start = Some(Instant::now());
                        } else if !is_top_stop(idx, count) {
                            s.trail_start = None;
                        }
                    }
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_: &MouseUpEvent, win, cx| {
                let (committed, start_pos) = {
                    let s = state_up.read(cx);
                    (s.preview_idx, s.drag_pos)
                };
                state_up.update(cx, |s, cx| {
                    let target = committed.unwrap_or(current_idx);
                    s.dragging = false;
                    s.drag_pos = None;
                    s.from_pos = start_pos.unwrap_or(target as f32);
                    s.to_pos = target as f32;
                    s.glide_start = Some(Instant::now());
                    s.preview_idx = None;
                    if is_top_stop(target, count) {
                        if s.trail_start.is_none() {
                            s.trail_start = Some(Instant::now());
                        }
                    } else {
                        s.trail_start = None;
                    }
                    cx.notify();
                });
                if let (Some(idx), Some(cb)) = (committed, &cb_up) {
                    if let Some((val, _)) = choices_up.get(idx) {
                        cb(val.clone(), win, cx);
                    }
                }
                cx.stop_propagation();
            })
            .on_mouse_up_out(MouseButton::Left, move |_: &MouseUpEvent, win, cx| {
                let (was_dragging, committed, start_pos) = {
                    let s = state_up_out.read(cx);
                    (s.dragging, s.preview_idx, s.drag_pos)
                };
                if was_dragging {
                    state_up_out.update(cx, |s, cx| {
                        let target = committed.unwrap_or(current_idx);
                        s.dragging = false;
                        s.drag_pos = None;
                        s.from_pos = start_pos.unwrap_or(target as f32);
                        s.to_pos = target as f32;
                        s.glide_start = Some(Instant::now());
                        s.preview_idx = None;
                        cx.notify();
                    });
                    if let (Some(idx), Some(cb)) = (committed, &cb_up_out) {
                        if let Some((val, _)) = choices_up_out.get(idx) {
                            cb(val.clone(), win, cx);
                        }
                    }
                }
            });

        // Rolling level label (slides up when Smarter, down when Faster)
        let label_el = div()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if ultra { violet } else { theme.text })
            .child(active_label)
            .with_animation(
                SharedString::from(format!("effort-roll-{id}-{roll_gen}")),
                Animation::new(Duration::from_millis(165)).with_easing(ease_out_quint()),
                move |el, d| {
                    let y = (1.0 - d) * 7.0 * roll_dir;
                    el.mt(px(y)).opacity(0.25 + d * 0.75)
                },
            );

        div()
            .w(px(width))
            .flex()
            .flex_col()
            .gap(px(5.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.muted)
                            .child("Effort"),
                    )
                    .child(label_el),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(theme.muted)
                    .child("Faster")
                    .child("Smarter"),
            )
            .child(track)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Point, Size};

    #[test]
    fn maps_track_positions_cleanly() {
        let bounds = Bounds {
            origin: Point { x: px(10.), y: px(0.) },
            size: Size { width: px(200.), height: px(22.) },
        };
        assert_eq!(index_for_x(px(10.), bounds, 6, 8.), 0);
        assert_eq!(index_for_x(px(210.), bounds, 6, 8.), 5);
        assert_eq!(index_for_x(px(110.), bounds, 6, 8.), 3);
    }
}
