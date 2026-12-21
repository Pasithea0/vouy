//! The document page (Markdown) and the design page (SVG and HTML): the
//! source on one side, how it looks on the other.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, Context, DevicePixels, Entity, EventEmitter, FocusHandle, Focusable, ListAlignment, ListState, RenderImage, Task, Window, canvas, div, list, prelude::*, px, size};

use super::editor::{self, Edited, Editor};
use super::file::{self, Loaded, Loader, Page, Shape, Shell, State, Writer};
use super::ui::{self, Ask, tip, tool, word};
use crate::i18n::tr;
use crate::syntax::Lang;
use crate::theme::Theme;

const MAX_BYTES: u64 = 2 << 20;
/// Below this width the source and the result take turns.
const SPLIT: f32 = 640.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Markdown,
    Svg,
    Html,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Result,
    Source,
    Both,
}

pub struct TextView {
    shell: Shell,
    focus: FocusHandle,
    kind: Kind,
    mode: Mode,
    editor: Entity<Editor>,
    text: Arc<str>,
    shape: Shape,
    /// The file as it was, kept only when it has endings to put back.
    original: Arc<str>,
    fresh: bool,
    width: f32,
    /// Top level blocks of the Markdown, each drawn only when in view.
    blocks: Vec<Arc<str>>,
    list: ListState,
    picture: Option<Arc<RenderImage>>,
    broken: Option<String>,
    drawn: Option<(u64, u32, u32)>,
    rev: u64,
    redraw: Option<Task<()>>,
    _sub: gpui::Subscription,
}

impl EventEmitter<Ask> for TextView {}

impl Focusable for TextView {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        if self.mode == Mode::Result { self.focus.clone() } else { self.editor.focus_handle(cx) }
    }
}

impl Page for TextView {
    type Value = (String, Shape, Arc<str>);
    fn shell(&mut self) -> &mut Shell {
        &mut self.shell
    }
    fn loader(&self) -> Loader<Self::Value> {
        let path = self.shell.path.clone();
        Box::new(move || {
            let (mut bytes, whole) = file::read_limited(&path, MAX_BYTES)?;
            let stamp = whole.then(|| file::stamp_of(&bytes)).flatten();
            let mut read_only = None;
            if !whole {
                bytes.truncate(bytes.iter().rposition(|b| *b == b'\n').unwrap_or(0));
                read_only = Some(tr("This file is large, so only the first part is shown and it can't be edited here"));
            }
            let (text, shape) = file::decode(bytes)?;
            let original: Arc<str> = if text.contains('\r') { text.as_str().into() } else { "".into() };
            Ok(Loaded { value: (text.replace("\r\n", "\n"), shape, original), stamp, read_only })
        })
    }
    fn adopt(&mut self, (text, shape, original): Self::Value, cx: &mut Context<Self>) {
        self.shape = shape;
        self.original = original;
        let locked = self.shell.read_only.is_some();
        if std::mem::take(&mut self.fresh) && text.trim().is_empty() {
            self.mode = Mode::Source;
        }
        self.text = text.as_str().into();
        self.editor.update(cx, |e, cx| {
            e.read_only = locked;
            e.load(text, cx);
        });
        self.refresh(false, cx);
        cx.emit(Ask::Touched(self.shell.path.clone()));
    }
    fn writer(&self) -> Option<Writer> {
        let (text, shape, original) = (self.text.clone(), self.shape, self.original.clone());
        Some(Box::new(move || file::encode(&editor::restore_endings(&original, &text, shape.crlf), shape)))
    }
}

/// Splits Markdown where a block ends, so a long document can be drawn a
/// piece at a time.
fn split(src: &str) -> Vec<Range<usize>> {
    use pulldown_cmark::{Event, Options, Parser};
    let mut out: Vec<Range<usize>> = vec![];
    let mut depth = 0usize;
    for (ev, span) in Parser::new_ext(src, Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH | Options::ENABLE_GFM | Options::ENABLE_DEFINITION_LIST | Options::ENABLE_TASKLISTS).into_offset_iter() {
        match ev {
            Event::Start(_) => {
                if depth == 0 {
                    out.push(span);
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(span),
            _ => {}
        }
    }
    out
}

/// The blocks as text. Link definitions sit anywhere in a file, so a block
/// that may use them carries them along.
fn blocks(src: &str) -> Vec<Arc<str>> {
    let defs: String = src.lines().filter(|l| l.trim_start().starts_with('[') && l.contains("]:")).take(400).map(|l| format!("{l}\n")).collect();
    split(src)
        .into_iter()
        .map(|r| {
            let b = &src[r];
            if !defs.is_empty() && b.contains('[') { format!("{b}\n\n{defs}").into() } else { b.into() }
        })
        .collect()
}

impl TextView {
    pub fn new(path: PathBuf, kind: Kind, cx: &mut Context<Self>) -> Self {
        let lang = if kind == Kind::Markdown { Lang::Md } else { Lang::Html };
        let editor = cx.new(|cx| Editor::new(lang, cx));
        let sub = cx.subscribe(&editor, |this, e, _: &Edited, cx| {
            this.text = e.read(cx).buffer.text().into();
            this.refresh(true, cx);
            file::edited(this, cx);
        });
        let mut this = Self {
            shell: Shell::new(path),
            focus: cx.focus_handle(),
            kind,
            mode: if kind == Kind::Html { Mode::Source } else { Mode::Result },
            editor,
            text: "".into(),
            shape: Shape::default(),
            original: "".into(),
            fresh: true,
            width: 0.,
            blocks: vec![],
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            picture: None,
            broken: None,
            drawn: None,
            rev: 0,
            redraw: None,
            _sub: sub,
        };
        file::open(&mut this, cx);
        this
    }

    pub fn finish(&mut self, _: &mut Context<Self>) {}

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.is_focused(window) || self.editor.focus_handle(cx).is_focused(window)
    }

    /// Brings the result up to date, a moment after typing pauses.
    fn refresh(&mut self, wait: bool, cx: &mut Context<Self>) {
        self.rev += 1;
        if self.kind != Kind::Markdown {
            // The picture is drawn on render, once its size is known.
            cx.notify();
            return;
        }
        let text = self.text.clone();
        self.redraw = Some(cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(Duration::from_millis(120)).await;
            }
            let next = cx.background_executor().spawn(async move { blocks(&text) }).await;
            let _ = this.update(cx, |this, cx| {
                // Only the blocks that differ are measured again, so the page
                // stays where it was.
                let head = this.blocks.iter().zip(&next).take_while(|(a, b)| a == b).count();
                let tail = this.blocks[head..].iter().rev().zip(next[head..].iter().rev()).take_while(|(a, b)| a == b).count();
                this.list.splice(head..this.blocks.len() - tail, next.len() - tail - head);
                this.blocks = next;
                cx.notify();
            });
        }));
    }

    /// Draws the SVG at the size it is shown, away from the UI thread.
    fn draw_svg(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) {
        let k = window.scale_factor().min(2.);
        let want = (self.rev, (w * k) as u32, (h * k) as u32);
        if self.drawn == Some(want) || want.1 < 8 || want.2 < 8 || self.shell.state != State::Ready {
            return;
        }
        let first = self.drawn.is_none();
        self.drawn = Some(want);
        let (text, render) = (self.text.clone(), cx.svg_renderer());
        self.redraw = Some(cx.spawn_in(window, async move |this, cx| {
            if !first {
                cx.background_executor().timer(Duration::from_millis(120)).await;
            }
            let done = cx
                .background_executor()
                .spawn(async move {
                    let svg = render.parse_svg(text.as_bytes()).map_err(|e| e.to_string())?;
                    // A small first pass only reads the picture's proportions.
                    let probe = render.render_parsed(&svg, gpui::SvgSize::Size(size(DevicePixels(64), DevicePixels(64)))).map_err(|e| e.to_string())?;
                    let s = probe.size(0);
                    let ratio = s.height.0.max(1) as f32 / s.width.0.max(1) as f32;
                    let wide = (want.1 as f32).min(want.2 as f32 / ratio).clamp(1., 3_000.);
                    render.render_parsed(&svg, gpui::SvgSize::Size(size(DevicePixels(wide as i32), DevicePixels((wide * ratio) as i32)))).map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match done {
                    Ok(img) => {
                        this.broken = None;
                        if let Some(old) = this.picture.replace(img) {
                            cx.drop_image(old, Some(window));
                        }
                    }
                    // The last good picture stays while the source is half typed.
                    Err(e) => this.broken = Some(e),
                }
                cx.notify();
            });
        }));
    }

    fn mode(&self) -> Mode {
        match self.mode {
            _ if self.kind == Kind::Html => Mode::Source,
            Mode::Both if self.width < SPLIT => Mode::Source,
            m => m,
        }
    }

    fn result(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        match self.kind {
            Kind::Html => div().into_any_element(),
            Kind::Svg => {
                let entity = cx.entity();
                let broken = self.broken.clone();
                div()
                    .relative()
                    .size_full()
                    .child(div().absolute().inset(px(20.)).child(canvas(move |b, window, cx| entity.update(cx, |v, cx| v.draw_svg(b.size.width.into(), b.size.height.into(), window, cx)), |_, _, _, _| {}).size_full()))
                    .children(self.picture.clone().map(|p| div().absolute().inset(px(20.)).child(gpui::img(p).size_full().object_fit(gpui::ObjectFit::Contain))))
                    .children(broken.map(|e| div().absolute().bottom(px(8.)).left(px(14.)).right(px(14.)).text_size(px(12.)).text_color(t.danger).child(crate::tf!("This SVG has a mistake: {error}", error = e))))
                    .into_any_element()
            }
            Kind::Markdown if self.blocks.is_empty() => div().size_full().flex().items_center().justify_center().text_size(px(12.5)).text_color(t.muted).child(tr("Nothing in here yet")).into_any_element(),
            Kind::Markdown => {
                let entity = cx.entity();
                let root = self.shell.path.parent().map(PathBuf::from).unwrap_or_default();
                let last = self.blocks.len() - 1;
                list(self.list.clone(), move |i, _, cx| {
                    let t = *Theme::get(cx);
                    let Some(b) = entity.read(cx).blocks.get(i).cloned() else { return div().into_any_element() };
                    div()
                        .id(("doc-b", i))
                        .w_full()
                        .px(px(22.))
                        .pt(px(if i == 0 { 10. } else { 5. }))
                        .pb(px(if i == last { 40. } else { 5. }))
                        .child(crate::markdown::render_reply(&b, &t, 14., &root))
                        .into_any_element()
                })
                .size_full()
                .into_any_element()
            }
        }
    }

    fn tools(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.shell.state != State::Ready {
            return vec![];
        }
        if self.kind == Kind::Html {
            let path = self.shell.path.clone();
            let label = if crate::preview::supported() { tr("Preview") } else { tr("Open in browser") };
            return vec![word("tx-web", label, false, cx).tooltip(tip(tr("The preview follows every save"))).on_click(cx.listener(move |_, _, _, cx| cx.emit(Ask::Preview(path.clone())))).into_any_element()];
        }
        let now = self.mode();
        let pick = |id: &'static str, label: String, mode: Mode, cx: &mut Context<Self>| {
            word(id, label, now == mode, cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.mode = mode;
                    let f = this.focus_handle(cx);
                    window.focus(&f, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let mut out = vec![pick("tx-read", tr(if self.kind == Kind::Svg { "Picture" } else { "Read" }), Mode::Result, cx), pick("tx-write", tr(if self.kind == Kind::Svg { "Source" } else { "Write" }), Mode::Source, cx)];
        if self.width >= SPLIT {
            out.push(pick("tx-both", tr("Both"), Mode::Both, cx));
        }
        if now != Mode::Result && self.shell.editable() {
            out.push(
                tool("tx-undo", "st-undo", false, cx)
                    .tooltip(tip(tr("Undo")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editor.update(cx, |e, cx| {
                            if e.buffer.step(false) {
                                cx.emit(Edited);
                                cx.notify();
                            }
                        });
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

impl gpui::Render for TextView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let tools = self.tools(cx);
        let mode = self.mode();
        let entity = cx.entity();
        let source = (mode != Mode::Result).then(|| self.editor.clone());
        let result = (mode != Mode::Source).then(|| self.result(cx));
        let both = mode == Mode::Both;
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "s" && e.keystroke.modifiers.secondary(cx) && !e.keystroke.modifiers.shift {
                    file::save(this, false, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div().absolute().inset_0().child(
                    canvas(
                        move |b, _, cx| {
                            let w = f32::from(b.size.width);
                            entity.update(cx, |v, cx| {
                                if (v.width >= SPLIT) != (w >= SPLIT) {
                                    cx.notify();
                                }
                                v.width = w;
                            })
                        },
                        |_, _, _, _| {},
                    )
                    .size_full(),
                ),
            )
            .children(source.map(|e| div().flex_1().min_w_0().h_full().child(e)))
            .children(result.map(|r| div().flex_1().min_w_0().h_full().when(both, |d| d.bg(t.code_bg)).child(r)))
            .into_any_element();
        ui::frame(self, tools, body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_the_document_and_keep_link_definitions() {
        let src = "# Hi\n\nSee [a][x].\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```\n# not a heading\n```\n\n---\n\n<b>raw</b>\n\n[x]: https://vo.uy\n";
        let b = blocks(src);
        assert!(b[0].starts_with("# Hi") && b[1].contains("[x]: https://vo.uy"));
        assert!(b.iter().any(|b| b.contains("- one\n- two")) && b.iter().any(|b| b.contains("| 1 | 2 |")));
        assert!(b.iter().any(|b| b.contains("```\n# not a heading\n```")));
        assert_eq!(b.len(), 7);
        assert!(blocks("").is_empty());
    }
}
