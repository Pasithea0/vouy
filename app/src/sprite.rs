//! Plays the rendered 3D characters. A clip is one packed file of WebP frames,
//! and only the frame on screen is ever decoded, so a loop costs one image of
//! memory instead of all of them.
//!
//! Pack layout: "VSPR", u16 fps, u16 count, count * u32 lengths, then frames.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, IntoElement, RenderImage, RenderOnce, SharedString, Task, Window, div, prelude::*, px};

pub struct Clip {
    data: Cow<'static, [u8]>,
    fps: u16,
    frames: Vec<(usize, usize)>,
}

impl Clip {
    fn parse(data: Cow<'static, [u8]>) -> Option<Self> {
        let head = data.get(..8)?;
        if &head[..4] != b"VSPR" {
            return None;
        }
        let fps = u16::from_le_bytes([head[4], head[5]]);
        let count = u16::from_le_bytes([head[6], head[7]]) as usize;
        let mut at = 8 + count * 4;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let len = u32::from_le_bytes(data.get(8 + i * 4..12 + i * 4)?.try_into().ok()?) as usize;
            let end = at.checked_add(len)?;
            if end > data.len() {
                return None;
            }
            frames.push((at, end));
            at = end;
        }
        (fps > 0 && !frames.is_empty()).then_some(Self { data, fps, frames })
    }

    fn exists(name: &str) -> bool {
        crate::assets::Assets::get(&format!("character/{name}.pack")).is_some()
    }

    fn load(name: &str) -> Option<Arc<Self>> {
        Self::parse(crate::assets::Assets::get(&format!("character/{name}.pack"))?.data).map(Arc::new)
    }

    fn decode(&self, i: usize) -> Option<Arc<RenderImage>> {
        let (a, b) = *self.frames.get(i)?;
        let mut img = image::load_from_memory_with_format(&self.data[a..b], image::ImageFormat::WebP).ok()?.into_rgba8();
        for p in img.pixels_mut() {
            p.0.swap(0, 2);
        }
        Some(Arc::new(RenderImage::new([image::Frame::new(img)])))
    }
}

#[derive(Default)]
struct Playing {
    clip: SharedString,
    frame: Option<Arc<RenderImage>>,
    task: Option<Task<()>>,
}

#[derive(IntoElement)]
pub struct Sprite {
    key: SharedString,
    clip: SharedString,
    then: Option<SharedString>,
    size: f32,
    still: bool,
    style: gpui::StyleRefinement,
}

impl Styled for Sprite {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        &mut self.style
    }
}

/// `key` identifies the character on screen. Changing `clip` under the same
/// key switches the motion without a blank frame.
pub fn sprite(key: impl Into<SharedString>, clip: impl Into<SharedString>, size: f32) -> Sprite {
    Sprite { key: key.into(), clip: clip.into(), then: None, size, still: false, style: Default::default() }
}

impl Sprite {
    /// Show only the first frame.
    pub fn still(mut self) -> Self {
        self.still = true;
        self
    }

    /// Play the clip once, then loop `next`.
    pub fn once_then(mut self, next: impl Into<SharedString>) -> Self {
        self.then = Some(next.into());
        self
    }
}

impl RenderOnce for Sprite {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Small sizes use a lighter pack: a quarter of the pixels to decode.
        let small = |clip: SharedString| {
            let name = SharedString::from(format!("{clip}-small"));
            if self.size <= 170. && Clip::exists(&name) { name } else { clip }
        };
        let (wanted, then) = (small(self.clip.clone()), self.then.clone().map(small));
        let state = window.use_keyed_state(self.key.clone(), cx, |_, cx| {
            cx.on_release(|s: &mut Playing, cx| {
                if let Some(f) = s.frame.take() {
                    cx.drop_image(f, None);
                }
            })
            .detach();
            Playing::default()
        });
        if state.read(cx).clip != wanted {
            let (name, hold) = (wanted.clone(), self.still);
            state.update(cx, |s, cx| {
                s.clip = wanted;
                s.task = Some(cx.spawn_in(window, async move |weak, cx| {
                    let still = hold || crate::config::reduced_motion_enabled();
                    let mut name = name;
                    let mut then = then;
                    loop {
                        let n = name.clone();
                        let Some(clip) = cx.background_executor().spawn(async move { Clip::load(&n) }).await else { return };
                        let gap = Duration::from_micros(1_000_000 / clip.fps as u64);
                        'play: loop {
                            for i in 0..clip.frames.len() {
                                let c = clip.clone();
                                let wait = cx.background_executor().timer(gap);
                                let next = cx.background_executor().spawn(async move { c.decode(i) }).await;
                                let shown = cx.update(|window, cx| {
                                    weak.update(cx, |s, cx| {
                                        if let Some(next) = next && let Some(old) = s.frame.replace(next) {
                                            cx.drop_image(old, Some(window));
                                        }
                                        cx.notify();
                                    })
                                    .is_ok()
                                    .then(|| window.is_window_active())
                                });
                                let Ok(Some(active)) = shown else { return };
                                if still {
                                    return;
                                }
                                wait.await;
                                if !active {
                                    // Hold the pose while another app is in front.
                                    loop {
                                        cx.background_executor().timer(Duration::from_millis(400)).await;
                                        match cx.update(|w, _| w.is_window_active()) {
                                            Ok(true) => break,
                                            Ok(false) if weak.upgrade().is_some() => {}
                                            _ => return,
                                        }
                                    }
                                }
                            }
                            if then.is_some() {
                                break 'play;
                            }
                        }
                        if let Some(next) = then.take() {
                            name = next;
                        }
                    }
                }));
            });
        }
        let mut el = div().flex_none().size(px(self.size)).children(state.read(cx).frame.clone().map(|f| gpui::img(f).size_full()));
        gpui::Refineable::refine(el.style(), &self.style);
        el
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_packed_clip_decodes() {
        let names: Vec<String> = crate::assets::Assets::iter().filter(|p| p.starts_with("character/")).map(|p| p.to_string()).collect();
        assert!(!names.is_empty());
        for n in names {
            let clip = Clip::load(n.trim_start_matches("character/").trim_end_matches(".pack")).unwrap_or_else(|| panic!("{n} is not a valid pack"));
            assert!(clip.decode(0).is_some() && clip.decode(clip.frames.len() - 1).is_some(), "{n} has a broken frame");
        }
    }

    #[test]
    fn rejects_damaged_packs() {
        assert!(Clip::parse(Cow::Borrowed(b"nope")).is_none());
        assert!(Clip::parse(Cow::Borrowed(b"VSPR\x18\0\x01\0\xff\0\0\0")).is_none());
        assert!(Clip::parse(Cow::Borrowed(b"VSPR\0\0\0\0")).is_none());
    }
}
