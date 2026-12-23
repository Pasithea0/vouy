//! Teammates' faces: the real render, cut to the head and rounded, so a small
//! face shows eyes and a hat instead of a tiny whole body.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use gpui::{App, Hsla, IntoElement, RenderImage, RenderOnce, SharedString, Task, Window, div, prelude::*, px};
use image::{Rgba, RgbaImage};

use crate::sprite::Clip;

/// The square of a frame that holds the head: left, top and side.
type Cut = (u32, u32, u32);

/// Finds the head from where the figure stands in the frame: the feet and the
/// hands stay out, a tall hat stays in as far as it fits.
fn head_cut(img: &RgbaImage) -> Option<Cut> {
    let (w, h) = img.dimensions();
    let solid = |p: &Rgba<u8>| p.0[3] > 40;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if solid(p) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let wide = (x1 - x0) as f32;
    let bottom = y1 as f32 - wide * 0.1;
    let side = (bottom - y0 as f32 + wide * 0.04).clamp(wide * 0.7, wide * 0.84);
    let side = side.min(w as f32).min(h as f32);
    let left = ((x0 + x1) as f32 / 2. - side / 2.).clamp(0., w as f32 - side);
    let top = (bottom - side).clamp(0., h as f32 - side);
    Some((left as u32, top as u32, side as u32))
}

fn plain(frame: &RenderImage) -> Option<RgbaImage> {
    let size = frame.size(0);
    RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, frame.as_bytes(0)?.to_vec())
}

/// Cuts, shrinks and rounds one frame. Colors are weighed by how solid they are,
/// or see-through pixels would darken the edge.
fn cut_out(img: &RgbaImage, (x, y, side): Cut, to: u32) -> Arc<RenderImage> {
    let mut part = image::imageops::crop_imm(img, x, y, side, side).to_image();
    for p in part.pixels_mut() {
        let a = u32::from(p.0[3]);
        for c in &mut p.0[..3] {
            *c = (u32::from(*c) * a / 255) as u8;
        }
    }
    let mut out = image::imageops::resize(&part, to, to, image::imageops::FilterType::Triangle);
    let r = to as f32 / 2.;
    for (x, y, p) in out.enumerate_pixels_mut() {
        let a = u32::from(p.0[3]).max(1);
        for c in &mut p.0[..3] {
            *c = (u32::from(*c) * 255 / a).min(255) as u8;
        }
        let far = ((x as f32 + 0.5 - r).powi(2) + (y as f32 + 0.5 - r).powi(2)).sqrt();
        p.0[3] = (f32::from(p.0[3]) * (r - far + 0.5).clamp(0., 1.)) as u8;
    }
    Arc::new(RenderImage::new([image::Frame::new(out)]))
}

#[derive(Clone)]
struct Still {
    face: Arc<RenderImage>,
    tint: u32,
}

/// The color most of a face has, bright pixels first. Eyes and glasses are grey
/// and hardly count.
fn main_color(img: &RgbaImage) -> u32 {
    let (mut sum, mut weight) = ([0f32; 3], 0f32);
    for p in img.pixels().step_by(7).filter(|p| p.0[3] > 200) {
        // Frames are stored blue first.
        let c = [f32::from(p.0[2]), f32::from(p.0[1]), f32::from(p.0[0])];
        let (hi, lo) = (c.iter().cloned().fold(0., f32::max), c.iter().cloned().fold(255., f32::min));
        let w = 0.02 + (hi - lo) / 255.;
        weight += w;
        for i in 0..3 {
            sum[i] += c[i] * w;
        }
    }
    let c = sum.map(|s| (s / weight.max(0.001)) as u32);
    (c[0] << 16) | (c[1] << 8) | c[2]
}

fn still(look: &str, side: u32) -> Option<Still> {
    static KEPT: OnceLock<Mutex<HashMap<(String, u32), Option<Still>>>> = OnceLock::new();
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    kept.entry((look.to_string(), side))
        .or_insert_with(|| {
            let img = plain(&*Clip::load(&small(look, "idle"))?.decode(0)?)?;
            Some(Still { face: cut_out(&img, head_cut(&img)?, side), tint: main_color(&img) })
        })
        .clone()
}

/// The lighter pack of a motion, when there is one.
fn small(look: &str, motion: &str) -> String {
    let name = format!("{look}-{motion}");
    let light = format!("{name}-small");
    if Clip::exists(&light) { light } else { name }
}

/// The color that goes with a look, readable as text on the theme's page.
pub fn ink(look: &str, dark: bool) -> Hsla {
    let mut c: Hsla = gpui::rgb(still(look, 64).map(|s| s.tint).unwrap_or(0x3B82F6)).into();
    c.s = if c.s < 0.12 { c.s } else { c.s.clamp(0.45, 0.8) };
    c.l = if dark { 0.7 } else { 0.38 };
    c
}

#[derive(Default)]
struct Moving {
    name: SharedString,
    frame: Option<Arc<RenderImage>>,
    task: Option<Task<()>>,
}

/// A round face. Without a motion it is one still picture and draws nothing again.
#[derive(IntoElement)]
pub struct Face {
    look: String,
    size: f32,
    motion: Option<(SharedString, &'static str)>,
}

pub fn face(look: impl Into<String>, size: f32) -> Face {
    Face { look: look.into(), size, motion: None }
}

impl Face {
    /// Plays `motion` ("idle", "work" or "happy") in a loop. `key` names this
    /// face on the page.
    pub fn moving(mut self, key: impl Into<SharedString>, motion: &'static str) -> Self {
        self.motion = Some((key.into(), motion));
        self
    }
}

impl RenderOnce for Face {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pixels = ((self.size * window.scale_factor()).round() as u32).clamp(16, 512);
        let still = still(&self.look, pixels);
        let dark = crate::theme::Theme::get(cx).is_dark();
        let back = ink(&self.look, dark).opacity(if dark { 0.24 } else { 0.2 });
        let calm = crate::config::reduced_motion_enabled() || cx.reduce_motion();
        let live = self.motion.filter(|_| !calm).and_then(|(key, motion)| {
            let state = window.use_keyed_state(key, cx, |_, cx| {
                cx.on_release(|s: &mut Moving, cx| {
                    if let Some(f) = s.frame.take() {
                        cx.drop_image(f, None);
                    }
                })
                .detach();
                Moving::default()
            });
            let name = SharedString::from(format!("{}@{pixels}", small(&self.look, motion)));
            if state.read(cx).name != name {
                let clip = small(&self.look, motion);
                state.update(cx, |s, cx| {
                    s.name = name;
                    s.task = Some(cx.spawn_in(window, async move |weak, cx| {
                        let got = cx.background_executor().spawn(async move {
                            let clip = Clip::load(&clip)?;
                            let cut = head_cut(&plain(&*clip.decode(0)?)?)?;
                            Some((clip, cut))
                        });
                        let Some((clip, cut)) = got.await else { return };
                        let gap = Duration::from_micros(1_000_000 / u64::from(clip.fps()));
                        let mut i = 0;
                        loop {
                            let wait = cx.background_executor().timer(gap);
                            let c = clip.clone();
                            let next = cx.background_executor().spawn(async move { Some(cut_out(&plain(&*c.decode(i)?)?, cut, pixels)) }).await;
                            let active = cx.update(|window, cx| {
                                weak.update(cx, |s, cx| {
                                    if let Some(next) = next && let Some(old) = s.frame.replace(next) {
                                        cx.drop_image(old, Some(window));
                                    }
                                    cx.notify();
                                })
                                .is_ok()
                                .then(|| window.is_window_active())
                            });
                            let Ok(Some(mut active)) = active else { return };
                            wait.await;
                            // Holds the pose while another app is in front.
                            while !active {
                                cx.background_executor().timer(Duration::from_millis(400)).await;
                                if weak.upgrade().is_none() {
                                    return;
                                }
                                let Ok(now) = cx.update(|w, _| w.is_window_active()) else { return };
                                active = now;
                            }
                            i = (i + 1) % clip.count();
                        }
                    }));
                });
            }
            state.read(cx).frame.clone()
        });
        div().size(px(self.size)).flex_none().rounded_full().bg(back).children(live.or(still.map(|s| s.face)).map(|f| gpui::img(f).size_full()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_head_is_cut_without_feet_and_never_past_the_frame() {
        let mut img = RgbaImage::new(100, 100);
        for (x, y, p) in img.enumerate_pixels_mut() {
            if (10..90).contains(&x) && (25..85).contains(&y) {
                p.0 = [10, 20, 200, 255];
            }
        }
        let (x, y, side) = head_cut(&img).unwrap();
        assert!(y + side < 80 && y <= 25 && x + side <= 100 && x > 10, "{x} {y} {side}");
        assert_eq!(main_color(&img) >> 16, 200);
        // A hat up to the top edge.
        for x in 45..55 {
            for y in 0..30 {
                img.put_pixel(x, y, Rgba([1, 1, 1, 255]));
            }
        }
        let (x, y, side) = head_cut(&img).unwrap();
        assert!(x + side <= 100 && y + side <= 100);
        assert!(head_cut(&RgbaImage::new(9, 9)).is_none());
    }

    #[test]
    fn every_ready_look_has_a_face() {
        for (look, _) in crate::wardrobe::CAST {
            assert!(still(look, 64).is_some(), "{look}");
        }
    }
}
