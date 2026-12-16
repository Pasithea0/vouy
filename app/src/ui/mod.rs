pub mod effort_slider;
pub mod ring;
pub mod text_input;

use std::time::Duration;

use gpui::{Animation, AnimationExt, AnyElement, App, ClickEvent, ElementId, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, StyledText, Svg, TextRun, Transformation, Window, div, font, percentage, prelude::*, px, svg};

use crate::theme::Theme;
use text_input::TextInput;

pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

pub fn wordmark(height: f32, color: Hsla) -> Svg {
    svg().path("icons/wordmark.svg").w(px(height * 394. / 104.)).h(px(height)).flex_none().text_color(color)
}

pub fn spinner(id: impl Into<ElementId>, size: f32, color: Hsla) -> impl IntoElement {
    icon("loading", size, color).with_animation(id, Animation::new(Duration::from_millis(900)).repeat(), |s, d| s.with_transformation(Transformation::rotate(percentage(d))))
}

pub fn shimmer(id: impl Into<ElementId>, text: impl Into<SharedString>, size: f32, cx: &App) -> impl IntoElement {
    let t = *Theme::get(cx);
    let text: SharedString = text.into();
    let (base, hi) = (t.muted, t.text);
    let chars: Vec<char> = text.chars().collect();
    let shared = text.clone();
    let make = move |d: f32| {
        let n = chars.len().max(1) as f32;
        let band = (n * 0.34).max(3.2);
        let sweep = d;
        let pos = -band * 1.2 + sweep * (n + band * 2.4);
        let runs = chars
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let x = (i as f32 + 0.5 - pos) / band;
                let k = (-x * x * 1.7).exp();
                TextRun {
                    len: c.len_utf8(),
                    font: gpui::Font { weight: gpui::FontWeight::NORMAL, ..font("Geist") },
                    color: Hsla {
                        h: base.h + (hi.h - base.h) * k,
                        s: base.s + (hi.s - base.s) * k,
                        l: base.l + (hi.l - base.l) * k,
                        a: 1.,
                    },
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }
            })
            .collect::<Vec<_>>();
        StyledText::new(shared.clone()).with_runs(runs)
    };
    let first = make(0.);
    div()
        .h(px(size + 8.))
        .flex()
        .items_center()
        .flex_none()
        .text_size(px(size))
        .line_height(px(size + 8.))
        .child(first.with_animation(id, Animation::new(Duration::from_millis(1150)).repeat().with_easing(gpui::linear), move |_, d| make(d)))
}

pub fn working_indicator(id: impl Into<SharedString>, text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    let t = *Theme::get(cx);
    let id_s: SharedString = id.into();
    let ink = t.accent;
    let grid = div().size(px(13.)).flex().flex_col().justify_between().children((0..4usize).map(|r| {
        let id_row = id_s.clone();
        div().flex().justify_between().children((0..4usize).map(move |c| {
            let dot_id = SharedString::from(format!("{id_row}-d{r}-{c}"));
            let diag = (r + c) as f32 * 0.16;
            div()
                .size(px(2.2))
                .rounded_full()
                .bg(ink)
                .with_animation(dot_id, Animation::new(Duration::from_millis(1150)).repeat().with_easing(gpui::linear), move |d, p| {
                    let w = (((p - diag) * std::f32::consts::TAU).sin() * 0.5 + 0.5).powf(1.6);
                    d.opacity(0.16 + w * 0.84)
                })
        }))
    }));
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(grid)
        .child(shimmer(SharedString::from(format!("{id_s}-txt")), text, 13., cx))
}

pub fn icon_button(id: impl Into<ElementId>, name: &str, size: f32, cx: &App, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    let id: ElementId = id.into();
    let group = SharedString::from(format!("ib-{id}"));
    div()
        .id(id)
        .group(group.clone())
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .child(icon(name, size, t.soft).group_hover(group, |s| s.text_color(t.text)))
        .on_click(on_click)
}

pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    div()
        .id(id)
        .h(px(28.))
        .pl(px(9.))
        .pr(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(12.5))
        .text_color(if open { t.text } else { t.muted })
        .when(open, |d| d.bg(t.hover))
        .hover(|s| s.bg(t.hover).text_color(t.text))
        .child(label.into())
        .child(icon("chevron-down", 11., t.faint))
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    div()
        .id(id)
        .h(px(32.))
        .px(px(14.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .when(primary, |d| d.bg(t.accent).text_color(t.on_accent).hover(|s| s.opacity(0.88)))
        .when(!primary, |d| d.bg(t.hover).text_color(t.text).hover(|s| s.bg(t.selected)))
        .child(label.into())
}

pub fn field(input: &Entity<TextInput>, cx: &App) -> gpui::Div {
    let t = *Theme::get(cx);
    div().h(px(36.)).px(px(14.)).flex().items_center().rounded(px(14.)).bg(t.field).child(input.clone())
}

pub fn toggle(id: impl Into<ElementId>, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    div()
        .id(id)
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex()
        .flex_none()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .cursor_pointer()
        .bg(if on { t.accent } else { t.line_strong })
        .hover(|s| s.opacity(0.9))
        .child(div().size(px(16.)).rounded_full().bg(if on { t.on_accent } else { t.soft }))
}

pub fn menu_item(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    div()
        .id(id)
        .h(px(30.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .text_size(px(13.))
        .text_color(if selected { t.text } else { t.soft })
        .when(selected, |d| d.bg(t.selected).font_weight(FontWeight::MEDIUM))
        .child(div().flex_1().truncate().child(label.into()))
}

pub fn menu_title(label: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = *Theme::get(cx);
    div().px(px(10.)).pt(px(6.)).pb(px(4.)).text_size(px(11.5)).text_color(t.faint).child(label.into()).into_any_element()
}

pub fn spacer() -> impl IntoElement {
    div().flex_1()
}

pub fn appear<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, el: E, rise: f32) -> impl IntoElement {
    el.with_animation(id, Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_out_quint()), move |d, p| d.opacity(p).relative().top(px((1. - p) * rise)))
}

static DRAG_ARMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn window_drag(d: gpui::Div) -> gpui::Div {
    use gpui::{InteractiveElement, MouseButton, MouseMoveEvent};
    use std::sync::atomic::Ordering;
    if cfg!(target_os = "macos") {
        return d.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move());
    }
    d.on_mouse_down(MouseButton::Left, |_, _, _| DRAG_ARMED.store(true, Ordering::Relaxed))
        .on_mouse_up(MouseButton::Left, |_, _, _| DRAG_ARMED.store(false, Ordering::Relaxed))
        .on_mouse_move(|e: &MouseMoveEvent, window, _| {
            if e.pressed_button == Some(MouseButton::Left) && DRAG_ARMED.swap(false, Ordering::Relaxed) {
                window.start_window_move();
            }
        })
}
