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
    let dark = t.is_dark();
    let text: SharedString = text.into();
    let base = Hsla { a: 0.68, ..t.muted };
    let hi = if dark {
        Hsla { l: (t.text.l + 0.1).min(1.0), a: 1.0, ..t.text }
    } else {
        Hsla { l: (t.text.l - 0.08).max(0.0), a: 1.0, ..t.text }
    };
    let tint = Hsla {
        h: t.accent.h,
        s: (t.accent.s * 0.85).clamp(0.0, 0.9),
        l: if dark { 0.78 } else { 0.48 },
        a: 1.0,
    };
    let chars: Vec<char> = text.chars().collect();
    let shared = text.clone();
    let make = move |d: f32| {
        let n = chars.len().max(1) as f32;
        let band = (n * 0.44).max(4.6);
        let active = (d / 0.84).min(1.0);
        let eased = active * active * (3.0 - 2.0 * active);
        let pos = -band * 1.4 + eased * (n + band * 2.8);
        let fade = if d > 0.84 { 0.0 } else { 1.0 };
        let runs = chars
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let x = (i as f32 + 0.5 - pos) / band;
                let k = (-x * x * 1.25).exp() * fade;
                let crest = (k * k).clamp(0.0, 1.0) * 0.32;
                let lr = base.l + (hi.l - base.l) * k;
                let color = Hsla {
                    h: if crest > 0.02 { tint.h } else { base.h + (hi.h - base.h) * k },
                    s: base.s + (tint.s - base.s) * crest,
                    l: lr + (tint.l - lr) * crest,
                    a: base.a + (hi.a - base.a) * k,
                };
                TextRun {
                    len: c.len_utf8(),
                    font: gpui::Font {
                        weight: if k > 0.45 { gpui::FontWeight::MEDIUM } else { gpui::FontWeight::NORMAL },
                        fallbacks: Some(crate::assets::emoji_fallbacks()),
                        ..font("Geist")
                    },
                    color,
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
        .child(first.with_animation(id, Animation::new(Duration::from_millis(1650)).repeat().with_easing(gpui::linear), move |_, d| make(d)))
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
        .when(cfg!(windows), |d| d.occlude())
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
        .h(px(26.))
        .pl(px(7.))
        .pr(px(7.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded_full()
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
        .h(px(30.))
        .px(px(12.))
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
        .h(px(28.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .text_size(px(13.))
        .text_color(if selected { t.text } else { t.soft })
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .when(selected, |d| d.child(icon("check", 12., t.text)))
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

pub fn titlebar_space(d: gpui::Div) -> gpui::Div {
    #[cfg(windows)]
    {
        use gpui::{InteractiveElement, MouseButton};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        #[link(name = "user32")]
        unsafe extern "system" {
            fn ReleaseCapture() -> i32;
            fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
        }
        const WM_SYSCOMMAND: u32 = 0x0112;
        const SC_MOVE_CAPTION: usize = 0xf012;
        return d.window_control_area(gpui::WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |event, window, cx| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else if let Ok(handle) = HasWindowHandle::window_handle(window)
                    && let RawWindowHandle::Win32(hwnd) = handle.as_raw()
                {
                    unsafe {
                        ReleaseCapture();
                        PostMessageW(hwnd.hwnd.get(), WM_SYSCOMMAND, SC_MOVE_CAPTION, 0);
                    }
                }
                cx.stop_propagation();
            });
    }
    #[cfg(not(windows))]
    d
}

pub fn window_drag(d: gpui::Div) -> gpui::Div {
    use gpui::{InteractiveElement, MouseButton, MouseMoveEvent};
    use std::sync::atomic::Ordering;
    if cfg!(windows) {
        return d.window_control_area(gpui::WindowControlArea::Drag);
    }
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

pub fn extract_status_updates(raw: &str) -> (Option<String>, String) {
    let mut latest: Option<String> = None;
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(pos) = rest.find("[[status:") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 9..];
        if let Some(end) = after.find("]]") {
            let title = after[..end].trim();
            if !title.is_empty() {
                latest = Some(title.chars().take(64).collect());
            }
            rest = after[end + 2..].trim_start_matches(['\r', '\n']);
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    (latest, out.trim().to_string())
}

pub fn creative_status(
    actor: &str,
    live_tool: Option<(&str, &str)>,
    custom_status: Option<&str>,
    step_count: usize,
) -> String {
    let who = if actor.trim().is_empty() { "Vouy" } else { actor.trim() };
    if let Some(custom) = custom_status.map(str::trim).filter(|s| !s.is_empty()) {
        let low = custom.to_ascii_lowercase();
        let generic = matches!(low.as_str(), "working" | "working..." | "thinking" | "thinking..." | "idle");
        if !generic {
            return if custom.ends_with("...") {
                custom.to_string()
            } else {
                format!("{custom}...")
            };
        }
    }
    if let Some((tool_name, detail)) = live_tool {
        let lower = tool_name.to_ascii_lowercase();
        let clean_detail: String = detail
            .split_whitespace()
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .chars()
            .take(28)
            .collect();
        let phrase = if lower.contains("glob") || lower.contains("grep") || lower.contains("search") || lower.contains("find") {
            format!("{who} is searching the project...")
        } else if lower.contains("read") || lower.contains("view") || lower.contains("inspect") {
            if !clean_detail.is_empty() && clean_detail.contains('.') {
                format!("{who} is reading {clean_detail}...")
            } else {
                format!("{who} is reading the code...")
            }
        } else if lower.contains("write") || lower.contains("edit") || lower.contains("patch") {
            if !clean_detail.is_empty() && clean_detail.contains('.') {
                format!("{who} is editing {clean_detail}...")
            } else {
                format!("{who} is writing code...")
            }
        } else if lower.contains("shell") || lower.contains("bash") || lower.contains("exec") || lower.contains("cmd") || lower.contains("term") {
            match step_count % 3 {
                0 => format!("{who} is cooking — running checks..."),
                1 => format!("{who} is running a command..."),
                _ => format!("{who} is grinding through commands..."),
            }
        } else if lower.contains("web") || lower.contains("fetch") || lower.contains("browse") {
            format!("{who} is looking that up...")
        } else if lower.contains("crew") || lower.contains("delegate") || lower.contains("agent") {
            format!("{who} is teaming up with the crew...")
        } else if lower.contains("media") || lower.contains("image") || lower.contains("doc") {
            format!("{who} is crafting the output...")
        } else if lower.contains("toolbox") {
            format!("{who} is picking the right tools...")
        } else {
            format!("{who} is cooking...")
        };
        return phrase;
    }

    let tick = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 5)
        .unwrap_or(0) as usize)
        .wrapping_add(step_count);
    let phrases = [
        "is cooking...",
        "is grinding...",
        "is locking in...",
        "is wiring things up...",
        "is crafting...",
        "is putting it together...",
        "is digging in...",
        "is polishing the details...",
    ];
    format!("{who} {}", phrases[tick % phrases.len()])
}

pub fn summarize_tools_line(tools: &[(String, String, bool)]) -> Option<String> {
    let (mut searches, mut reads, mut edits, mut commands, mut other) = (0usize, 0usize, 0usize, 0usize, 0usize);
    for (name, _, done) in tools {
        if !*done {
            continue;
        }
        let l = name.to_ascii_lowercase();
        if l.contains("glob") || l.contains("grep") || l.contains("search") || l.contains("find") {
            searches += 1;
        } else if l.contains("read") || l.contains("view") || l.contains("inspect") {
            reads += 1;
        } else if l.contains("write") || l.contains("edit") || l.contains("patch") {
            edits += 1;
        } else if l.contains("shell") || l.contains("bash") || l.contains("exec") || l.contains("cmd") || l.contains("term") {
            commands += 1;
        } else if !l.contains("toolbox") {
            other += 1;
        }
    }
    let mut parts: Vec<String> = Vec::new();
    if searches > 0 {
        parts.push(if searches == 1 { "Searched files".into() } else { format!("Searched {searches} times") });
    }
    if reads > 0 {
        parts.push(if reads == 1 { "Read 1 file".into() } else { format!("Read {reads} files") });
    }
    if edits > 0 {
        parts.push(if edits == 1 { "Updated 1 file".into() } else { format!("Updated {edits} files") });
    }
    if commands > 0 {
        parts.push(if commands == 1 { "Ran 1 command".into() } else { format!("Ran {commands} commands") });
    }
    if other > 0 {
        parts.push(if other == 1 { "1 step done".into() } else { format!("{other} steps done") });
    }
    if parts.is_empty() { None } else { Some(parts.join(" · ")) }
}
