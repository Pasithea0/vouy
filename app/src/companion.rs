use crate::pip::{self, Mood};
use gpui::{App, Context, MouseButton, MouseMoveEvent, RenderImage, Window, div, prelude::*, px};
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(IntoElement)]
pub struct Companion(pub &'static str, pub f32, pub usize);

fn alpha_style(enabled: Option<bool>, style: Option<u64>) -> Option<usize> {
    if enabled == Some(false) { return None; }
    Some(style.filter(|n| *n < pip::NAMES.len() as u64).unwrap_or(0) as usize)
}

pub fn selected() -> Option<usize> {
    let enabled = crate::db::pref("companion_alpha").and_then(|v| v.as_bool());
    let style = (enabled != Some(false)).then(|| crate::db::pref("companion_style").and_then(|v| v.as_u64())).flatten();
    alpha_style(enabled, style)
}

#[test]
fn alpha_respects_explicit_opt_out() {
    for style in [None, Some(0), Some(3), Some(u64::MAX)] {
        assert_eq!(alpha_style(None, style), alpha_style(Some(true), style));
        assert_eq!(alpha_style(Some(false), style), None);
    }
    assert_eq!(alpha_style(Some(true), Some(3)), Some(3));
    assert_eq!(alpha_style(Some(true), Some(u64::MAX)), Some(0));
}

struct Player {
    start: Instant,
    last: Instant,
    style: usize,
    size: f32,
    frame: Option<Arc<RenderImage>>,
    center: Rc<Cell<gpui::Point<gpui::Pixels>>>,
    gaze: (f32, f32),
    turn: f32,
    drag: Option<(f32, f32)>,
    taps: usize,
    reaction: Option<(Instant, Mood)>,
    pending: bool,
    still_key: Option<(usize, bool, bool)>,
}
impl RenderOnce for Companion {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window.use_keyed_state((self.0, self.2 * 256 + self.1 as usize), cx, |_, cx| {
            cx.on_release(|p: &mut Player, cx| {
                if let Some(frame) = p.frame.take() {
                    cx.drop_image(frame, None);
                }
            })
            .detach();
            Player {
                start: Instant::now(),
                last: Instant::now(),
                style: self.2,
                size: self.1,
                frame: None,
                center: Default::default(),
                gaze: (0., 0.),
                turn: 0.,
                drag: None,
                taps: 0,
                reaction: None,
                pending: false,
                still_key: None,
            }
        })
    }
}
impl Player {
    fn pose(&self, t: f32) -> (Mood, f32) {
        use Mood::*;
        let blend = |age: f32, duration: f32, ramp: f32| {
            let x = (age.min(duration - age) / ramp).clamp(0., 1.);
            x * x * (3. - 2. * x)
        };
        let mut idle = t;
        if let Some((when, m)) = self.reaction {
            let age = when.elapsed().as_secs_f32();
            let (length, ramp) = match m {
                Nap => (24., 2.1),
                Type => (10., 1.),
                Sneeze => (1.45, 0.),
                _ => (3.5, 0.55),
            };
            if age < length {
                return (
                    m,
                    if m == Sneeze {
                        age / length
                    } else {
                        blend(age, length, ramp)
                    },
                );
            }
            idle = age - length;
        }
        let phase = idle % 180.;
        match phase {
            42.0..=47.0 => (Wave, blend(phase - 42., 5., 1.3)),
            92.0..=93.45 => (Sneeze, (phase - 92.) / 1.45),
            138.0..=170.0 => (Nap, blend(phase - 138., 32., 2.3)),
            _ => (Watch, 1.),
        }
    }
    fn release(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some((origin, angle)) = self.drag.take() else {
            return;
        };
        if (origin - x).abs() < 4. && (angle - self.turn).abs() < 0.05 {
            self.taps += 1;
            let head = y < f32::from(self.center.get().y) + self.size * 0.07;
            let moods = if head {
                [Mood::Wave, Mood::Cheer, Mood::Pout, Mood::Think]
            } else {
                [Mood::Sneeze, Mood::Nap, Mood::Type, Mood::Fly]
            };
            self.reaction = Some((Instant::now(), moods[(self.taps - 1) % 4]));
        }
        cx.notify();
    }
}
impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let still = cx.reduce_motion() || crate::config::reduced_motion_enabled();
        let now = Instant::now();
        let pointer = window.mouse_position();
        let center = self.center.get();
        let dt = (now - self.last).as_secs_f32();
        let elapsed = self.start.elapsed().as_secs_f32() + 0.55;
        let (mut mood, mut mix) = self.pose(elapsed);
        if still {
            mood = self.reaction.map_or(Mood::Watch, |(_, m)| m);
            mix = 1.;
        }
        let interval = if self.drag.is_some() {
            16
        } else if mood == Mood::Watch {
            65
        } else {
            24
        };
        let glasses = crate::db::pref("companion_glasses")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let dark = crate::theme::Theme::get(cx).is_dark();
        let still_key = still.then_some((self.taps, dark, glasses));
        if self.frame.is_none()
            || self.still_key != still_key
            || self.drag.is_some()
            || !still && active && dt * 1000. >= interval as f32 - 1.
        {
            self.last = now;
            self.still_key = still_key;
            let k = if still || self.drag.is_some() {
                0.
            } else {
                1. - (-dt * 9.).exp()
            };
            self.gaze.0 +=
                (((f32::from(pointer.x - center.x) / 300.).clamp(-1., 1.)) - self.gaze.0) * k;
            self.gaze.1 +=
                (((f32::from(center.y - pointer.y) / 300.).clamp(-1., 1.)) - self.gaze.1) * k;
            let n = (self.size * 1.6).min(304.) as usize;
            let mut pixels = pip::render(
                n,
                if still { 1.3 } else { elapsed },
                self.turn,
                self.gaze,
                mood,
                self.style,
                mix,
                dark,
                glasses,
            );
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            let rgba = image::RgbaImage::from_raw(n as u32, n as u32, pixels).unwrap();
            let frame = Arc::new(RenderImage::new([image::Frame::new(rgba)]));
            if let Some(old) = self.frame.replace(frame) {
                cx.drop_image(old, Some(window));
            }
        }
        if !still && !self.pending {
            self.pending = true;
            let delay = if active { interval } else { 500 };
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let _ = this.update(cx, |p, cx| {
                    p.pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        let measured = self.center.clone();
        div()
            .id("pip-stage")
            .relative()
            .size(px(self.size))
            .flex_none()
            .cursor_pointer()
            .child(gpui::img(self.frame.as_ref().unwrap().clone()).size_full())
            .when(mood == Mood::Nap && mix > 0.1, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(5.))
                        .top(px(5.))
                        .opacity(mix)
                        .text_color(crate::theme::Theme::get(cx).muted)
                        .text_size(px(13.))
                        .child("z Z"),
                )
            })
            .child(
                div().absolute().inset_0().child(
                    gpui::canvas(
                        move |bounds, _, _| measured.set(bounds.center()),
                        |_, _, _, _| {},
                    )
                    .size_full(),
                ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &gpui::MouseDownEvent, _, cx| {
                    p.drag = Some((e.position.x.into(), p.turn));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|p, e: &MouseMoveEvent, _, cx| {
                if let Some((start, angle)) = p.drag {
                    if e.pressed_button == Some(MouseButton::Left) {
                        p.turn = angle + (f32::from(e.position.x) - start) * 5. / p.size;
                        cx.notify();
                    } else {
                        p.drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|p, e: &gpui::MouseUpEvent, _, cx| {
                    p.release(e.position.x.into(), e.position.y.into(), cx)
                }),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(|p, _, _, _| p.drag = None))
    }
}

pub fn greeting(text: String, t: crate::theme::Theme) -> gpui::AnyElement {
    div()
        .relative().w(px(248.)).h(px(64.))
        .child(div().absolute().bottom_0().left_0().size(px(10.)).rounded_full().bg(t.composer))
        .child(div().absolute().bottom(px(11.)).left(px(12.)).size(px(14.)).rounded_full().bg(t.composer))
        .child(
            div()
                .absolute().top_0().left(px(26.)).max_w(px(222.))
                .px(px(16.))
                .py(px(11.))
                .rounded(px(22.))
                .bg(t.composer)
                .text_color(t.text)
                .text_size(px(14.))
                .child(text),
        )
        .into_any_element()
}
