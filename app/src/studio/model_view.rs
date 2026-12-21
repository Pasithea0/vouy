//! The 3D page: turn, zoom and slide a model. The picture is drawn on
//! another thread and only when something changed.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{AnyElement, Bounds, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, PinchEvent, Pixels, Point, RenderImage, ScrollEvent, Window, canvas, div, prelude::*, px};

use super::file::{self, Loaded, Loader, Page, Shell, State, Writer};
use super::mesh::{self, Camera, Mesh};
use super::ui::{self, Ask, tip, tool, word};
use crate::i18n::tr;
use crate::theme::Theme;

const MAX_SIDE: f32 = 1_400.;

pub struct ModelView {
    shell: Shell,
    focus: FocusHandle,
    mesh: Option<Arc<Mesh>>,
    cam: Camera,
    frame: Option<Arc<RenderImage>>,
    /// What the shown picture was drawn from, and what is wanted now.
    drawn: Option<(Camera, u32, u32, bool)>,
    /// The view last drawn, at any quality.
    rough: Option<(Camera, u32, u32)>,
    wanted: Option<(Camera, u32, u32, bool)>,
    stop: Arc<AtomicBool>,
    busy: bool,
    drag: Option<(Point<Pixels>, bool)>,
    area: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<Ask> for ModelView {}

impl Focusable for ModelView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for ModelView {
    type Value = Mesh;
    fn shell(&mut self) -> &mut Shell {
        &mut self.shell
    }
    fn loader(&self) -> Loader<Mesh> {
        let path = self.shell.path.clone();
        Box::new(move || Ok(Loaded { value: mesh::load(&path)?, stamp: None, read_only: Some(String::new()) }))
    }
    fn adopt(&mut self, m: Mesh, cx: &mut Context<Self>) {
        self.mesh = Some(Arc::new(m));
        self.drawn = None;
        self.wanted = None;
        cx.emit(Ask::Touched(self.shell.path.clone()));
    }
    fn writer(&self) -> Option<Writer> {
        None
    }
}

impl ModelView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let z_up = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("stl"));
        let mut this = Self {
            shell: Shell::new(path),
            focus: cx.focus_handle(),
            mesh: None,
            cam: Camera::new(z_up),
            frame: None,
            drawn: None,
            rough: None,
            wanted: None,
            stop: Arc::default(),
            busy: false,
            drag: None,
            area: Rc::default(),
        };
        file::open(&mut this, cx);
        this
    }

    pub fn finish(&mut self, _: &mut Context<Self>) {}

    pub fn typing(&self, window: &Window, _: &gpui::App) -> bool {
        self.focus.is_focused(window)
    }

    /// Starts a new picture if the last one no longer fits.
    fn request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mesh.clone() else { return };
        let b = self.area.get().size;
        let (w, h) = (f32::from(b.width), f32::from(b.height));
        if w < 8. || h < 8. {
            return;
        }
        // A new view is drawn roughly first, so it answers at once, and then
        // again in full once nothing moves.
        let view = (self.cam, w as u32, h as u32);
        let moving = self.drag.is_some() || self.rough != Some(view);
        let sharp = window.scale_factor().min(2.) * if moving { 0.5 } else { 1. };
        let k = sharp.min(MAX_SIDE / w.max(h));
        let want = (self.cam, (w * k) as u32, (h * k) as u32, !moving);
        if self.drawn == Some(want) || self.wanted == Some(want) {
            return;
        }
        self.wanted = Some(want);
        if self.busy {
            // The running picture is out of date. A rough one is let finish so
            // a long drag still shows movement.
            if self.drawn.is_none_or(|_| !moving) {
                self.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        self.busy = true;
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let (cam, w, h, fine) = want;
        cx.spawn_in(window, async move |this, cx| {
            let pixels = cx
                .background_executor()
                .spawn(async move {
                    let (w, h) = (w as usize, h as usize);
                    if fine { mesh::draw(&m, cam, w * 2, h * 2, &stop).map(|b| mesh::halve(&b, w, h)) } else { mesh::draw(&m, cam, w, h, &stop) }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if let Some(img) = pixels.and_then(|p| image::RgbaImage::from_raw(w, h, p)) {
                    this.drawn = Some(want);
                    this.rough = Some(view);
                    if let Some(old) = this.frame.replace(Arc::new(RenderImage::new([image::Frame::new(img)]))) {
                        cx.drop_image(old, Some(window));
                    }
                }
                this.wanted = None;
                this.request(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn zoom(&mut self, by: f32, cx: &mut Context<Self>) {
        self.cam.zoom = (self.cam.zoom * by).clamp(0.2, 12.);
        cx.notify();
    }

    fn turn_to(&mut self, yaw: f32, pitch: f32, cx: &mut Context<Self>) {
        self.cam = Camera { yaw, pitch, ..Camera::new(self.cam.z_up) };
        cx.notify();
    }

    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((last, slide)) = self.drag else { return };
        cx.notify();
        if e.pressed_button.is_none() {
            self.drag = None;
            return;
        }
        let d = e.position - last;
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        self.drag = Some((e.position, slide));
        let b = self.area.get().size;
        let side = f32::from(b.width).min(f32::from(b.height)).max(1.);
        if slide {
            // The model is about one side across at zoom 1.
            let k = 1. / (side * 0.47 * self.cam.zoom * 0.943);
            self.cam.pan.0 += dx * k;
            self.cam.pan.1 += dy * k;
        } else {
            self.cam.yaw -= dx * 3.6 / side;
            self.cam.pitch = (self.cam.pitch + dy * 3.6 / side).clamp(-1.5707, 1.5707);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if m.platform || m.control {
            return;
        }
        match e.keystroke.key.as_str() {
            "left" => self.cam.yaw -= 0.15,
            "right" => self.cam.yaw += 0.15,
            "up" => self.cam.pitch = (self.cam.pitch + 0.15).min(1.5707),
            "down" => self.cam.pitch = (self.cam.pitch - 0.15).max(-1.5707),
            "=" | "+" => self.zoom(1.2, cx),
            "-" => self.zoom(1. / 1.2, cx),
            "0" => self.cam = Camera::new(self.cam.z_up),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl gpui::Render for ModelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        self.request(window, cx);
        let entity = cx.entity();
        let tools: Vec<AnyElement> = if self.shell.state == State::Ready {
            let half = std::f32::consts::FRAC_PI_2;
            let narrow = self.area.get().size.width < px(380.);
            let mut all = vec![
                word("m3-front", tr("Front"), false, cx).on_click(cx.listener(|this, _, _, cx| this.turn_to(0., 0., cx))).into_any_element(),
                word("m3-side", tr("Side"), false, cx).on_click(cx.listener(move |this, _, _, cx| this.turn_to(half, 0., cx))).into_any_element(),
                word("m3-top", tr("Top"), false, cx).on_click(cx.listener(move |this, _, _, cx| this.turn_to(0., half, cx))).into_any_element(),
                word("m3-up", tr("Z up"), self.cam.z_up, cx)
                    .tooltip(tip(tr("Turn a model that lies on its side")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cam.z_up = !this.cam.z_up;
                        cx.notify();
                    }))
                    .into_any_element(),
                tool("m3-home", "retry", false, cx).tooltip(tip(tr("Reset the view"))).on_click(cx.listener(|this, _, _, cx| {
                    this.cam = Camera::new(this.cam.z_up);
                    cx.notify();
                })).into_any_element(),
            ];
            if narrow {
                // Dragging gives the same views where names don't fit.
                all.drain(..3);
            }
            all
        } else {
            vec![]
        };
        let facts = self.mesh.as_ref().map(|m| {
            let s = m.size();
            let n = |v: f32| super::formula::show((v as f64 * 100.).round() / 100.);
            let mut line = crate::tf!("{n} triangles, {x} by {y} by {z}", n = m.triangles.len(), x = n(s.x), y = n(s.y), z = n(s.z));
            if let Some(note) = &m.note {
                line.push_str(". ");
                line.push_str(note);
            }
            line
        });
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("model")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .cursor(if self.drag.is_some() { gpui::CursorStyle::ClosedHand } else { gpui::CursorStyle::OpenHand })
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.drag = Some((e.position, e.modifiers.shift));
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _, _| this.drag = Some((e.position, true))))
                    .on_mouse_move(cx.listener(Self::moved))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        this.drag = None;
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Right, cx.listener(|this, _, _, cx| {
                        this.drag = None;
                        cx.notify();
                    }))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        this.zoom((f32::from(e.delta.pixel_delta(px(24.)).y) * 0.002).exp(), cx);
                        cx.stop_propagation();
                    }))
                    .on_pinch(cx.listener(|this, e: &PinchEvent, _, cx| this.zoom(1. + e.delta, cx)))
                    .children(self.frame.clone().map(|f| gpui::img(f).absolute().inset_0().size_full()))
                    .child(
                        div().absolute().inset_0().child(
                            canvas(
                                move |b, window, cx| {
                                    entity.update(cx, |v, cx| {
                                        if v.area.replace(b).size != b.size {
                                            v.request(window, cx);
                                        }
                                    })
                                },
                                |_, _, _, _| {},
                            )
                            .size_full(),
                        ),
                    ),
            )
            .children(facts.map(|s| div().flex_none().h(px(26.)).px(px(14.)).flex().items_center().text_size(px(11.5)).text_color(t.muted).child(div().truncate().child(s))))
            .into_any_element();
        ui::frame(self, tools, body, cx)
    }
}
