use gpui::{Focusable, Anchor, AnimationExt, AnyElement, ClipboardItem, Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, anchored, deferred, div, prelude::*, px};

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::markdown;
use crate::session::{Item, PlanEntry, ToolCall, diff_lines};
use crate::theme::Theme;
use crate::ui::{chip, icon, icon_button, menu_item, menu_title, shimmer, spacer, spinner};
use crate::view_settings::Section;
use crate::{FocusComposer, GoBack, GoForward, NewThread, OpenFolder, OpenSettings, SearchThreads, ShowShortcuts, StopTask, ToggleRightPanel, ToggleSidebar};

const WIDTH: f32 = 720.;

#[derive(Default)]
pub(crate) struct GlyphCache {
    key: (usize, usize, usize, i32),
    rows: Vec<(SharedString, f32)>,
}

pub(crate) fn greeting_type(line: String, color: gpui::Hsla) -> gpui::StyledText {
    let mut runs = Vec::new();
    let mut push = |len:usize, face:&'static str| {
        if len == 0 { return; }
        runs.push(gpui::TextRun {
            len,
            font: gpui::Font {
                weight: match face {
                    "Lobster" | "Instrument Serif" => gpui::FontWeight::NORMAL,
                    "Syne" => gpui::FontWeight::EXTRA_BOLD,
                    _ => gpui::FontWeight::BOLD,
                },
                fallbacks: Some(crate::assets::emoji_fallbacks()),
                ..gpui::font(face)
            },
            color, background_color: None, underline: None, strikethrough: None,
        });
    };
    let mut offset = 0;
    if crate::i18n::code() == "en" {
        for word in line.split_whitespace() {
            let key = word.trim_end_matches([',','?']);
            let (split, first, last) = match key {
                "next" | "make" | "look" => (2, "Lobster", "Syne"),
                "build" | "design" | "ship" => (1, "Syne", "Lobster"),
                "explore" | "start" | "closer" => (2, "Syne", "Lobster"),
                "Back" | "mind" | "model" => (1, "Instrument Serif", "Lobster"),
                _ => continue,
            };
            let start = line.find(word).unwrap();
            push(start, "Geist");
            push(split, first);
            push(key.len()-split, last);
            offset = start + key.len();
            break;
        }
    }
    push(line.len()-offset, "Geist");
    gpui::StyledText::new(line).with_runs(runs)
}

fn idea_icon(label: &str) -> &'static str {
    let l = label.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
    if has(&["test", "check", "regression", "evidence"]) {
        "check-circle"
    } else if has(&["screen", "window", "layout", "polish", "accessib", "tap"]) {
        "s-appearance"
    } else if has(&["release", "deploy", "commit", "ios"]) {
        "branch"
    } else if has(&["readme", "explain", "map", "note"]) {
        "book"
    } else if has(&["error", "offline", "fix", "bug"]) {
        "alert"
    } else if has(&["delay", "expensive", "cost", "idle", "smooth"]) {
        "usage"
    } else {
        "search"
    }
}

fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

fn sky(x: f32, y: f32) -> (f32, f32) {
    let radius = (0.50 * x).hypot(1.20 - y);
    let arc = 1.20 - radius;
    let crown = smooth((0.42 - arc) / 0.52);
    let spread = smooth((x.abs() - 0.12) / 0.83);
    let intensity = 0.24 + 0.38 * crown + 0.44 * spread * smooth((0.54 - y) / 0.42);
    let edge = 1. - 0.32 * smooth((x.abs() - 0.65) / 0.35) * smooth(y / 0.48);
    let fade = smooth((0.81 - arc) / 0.60) * smooth((1. - y) / 0.19);
    (intensity, edge * fade)
}

const WAVE_STEPS: usize = 12;

fn wave(x: f32, y: f32, phase: f32) -> f32 {
    let angle = x * 4.5 - phase;
    (0.083 * angle.sin() + 0.022 * (2. * angle + y * 4.).sin()) * smooth((0.87 - y) / 0.32)
}

fn horizon(dark: bool, step: usize) -> std::sync::Arc<gpui::RenderImage> {
    static CACHE: [std::sync::OnceLock<std::sync::Arc<gpui::RenderImage>>; WAVE_STEPS * 2] =
        [const { std::sync::OnceLock::new() }; WAVE_STEPS * 2];
    CACHE[dark as usize + 2 * step]
        .get_or_init(|| {
            let palette = [
                [30., 63., 216.],
                [246., 248., 255.],
                [165., 216., 255.],
                [56., 189., 248.],
            ];
            let phase = std::f32::consts::TAU * step as f32 / WAVE_STEPS as f32;
            let pixels = image::RgbaImage::from_fn(560, 280, |i, j| {
                let x = i as f32 / 279.5 - 1.;
                let y = j as f32 / 279.;
                let (value, alpha) = sky(x, y + wave(x, y, phase));
                let alpha = alpha * if (i + j) % 2 == 0 { 1. } else { 0.82 };
                let tone = smooth((value - 0.30) / 0.70) * 3.;
                let k = (tone as usize).min(2);
                let grain = ((i * 137 + j * 379 + i * j * 53) % 97) as f32 / 97. - 0.5;
                let channel = |c: usize| {
                    (palette[k][c]
                        + (palette[k + 1][c] - palette[k][c]) * (tone - k as f32)
                        + grain * 9.) as u8
                };
                image::Rgba([
                    channel(2),
                    channel(1),
                    channel(0),
                    (alpha * if dark { 219. } else { 126. }) as u8,
                ])
            });
            std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(pixels)]))
        })
        .clone()
}

#[test]
fn wave_loop_is_continuous() {
    for x in [-1.,-0.4,0.,0.4,1.] {
        assert!((wave(x,0.3,0.) - wave(x,0.3,std::f32::consts::TAU)).abs()<0.00001);
        assert_eq!(wave(x,0.95,1.),0.);
    }
}

#[test]
fn horizon_edges() {
    for i in 0..=100 {
        let u = i as f32 / 100.;
        assert_eq!(sky(2. * u - 1., 1.).1, 0.);
        assert!(sky(2. * u - 1., 0.).1 > 0.95);
    }
    assert!(sky(0., 0.28).1 > 0.85);
    assert!(sky(0., 0.60).1 > 0.2);
    assert!(sky(0.8, 0.60).1 > sky(0., 0.60).1);
    assert!(sky(1., 0.28).1 > 0.7);
}

fn desktop_title(c: &ToolCall) -> Option<String> {
    if c.name != "computer_use" {
        return None;
    }
    let arg = |key: &str| c.input[key].as_str().unwrap_or("");
    let target = |verb: &str, value: &str| if value.is_empty() { tr(verb) } else { format!("{} · {value}", tr(verb)) };
    Some(match arg("action") {
        "inspect_state" => tr("Inspect desktop"),
        "read_ui" | "read_screen" => target("Read on-screen controls", arg("app")),
        "open_app" => target("Open app", arg("app")),
        "focus_window" => target("Focus window", if arg("app").is_empty() { arg("title") } else { arg("app") }),
        "key" => target("Press shortcut", arg("combo")),
        "browser" if arg("browser_action") == "history" => tr("Open Firefox history"),
        "browser" => target("Control browser", arg("browser_action").replace('_', " ").as_str()),
        "batch" => {
            let n = c.input["actions"].as_array().map_or(0, Vec::len);
            crate::tf!("Desktop workflow · {n} steps", n = n)
        }
        "screenshot" => tr("Capture screenshot"),
        "wait" => tr("Wait for desktop"),
        "" => tr("Desktop action"),
        action => target("Desktop", action.replace('_', " ").as_str()),
    })
}

fn truncate_ellipsis(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", head.trim_end())
    } else {
        head
    }
}

fn tool_icon(c: &ToolCall) -> &'static str {
    if c.name == "computer_use" {
        return "desktop-action";
    }
    if c.kind == "execute" {
        return "terminal";
    }
    if is_agent(c) {
        return "agent";
    }
    if c.running() && c.status != "failed" && !matches!(c.kind.as_str(), "read" | "search" | "edit" | "think") {
        return "task-run";
    }
    match c.kind.as_str() {
        "edit" => "file-edit",
        "read" => "read",
        "search" => "search",
        "fetch" => "globe",
        "delete" => "trash",
        "think" => "thought",
        "move" => "file",
        _ => "task-run",
    }
}

fn is_agent(c: &ToolCall) -> bool {
    let t = c.title.to_lowercase();
    c.name == "team_ask"
        || c.name == "crew_delegate"
        || c.input["request"]["agent"].is_string()
        || c.input["agent"].is_string()
        || t.contains("subagent")
        || t.starts_with("agent")
        || t.starts_with("task")
}

fn is_subagent_dispatched(c: &ToolCall) -> bool {
    is_agent(c)
        && c.status != "failed"
        && (c.output.contains("works on it now") || c.output.contains("Sent to "))
}

fn clean_agent_output(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if let Some(res) = val.get("result").and_then(|v| v.as_str()) {
            return res.to_string();
        }
        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
            return err.to_string();
        }
    }
    trimmed.to_string()
}

fn agent_name_and_model(c: &ToolCall) -> (Option<String>, Option<String>, Option<String>) {
    let name = c.input["agent"]
        .as_str()
        .or_else(|| c.input["request"]["agent"].as_str())
        .map(str::to_string);
    let model = c.input["model"]
        .as_str()
        .or_else(|| c.input["request"]["model"].as_str())
        .map(str::to_string);
    let prompt = c.input["message"]
        .as_str()
        .or_else(|| c.input["request"]["message"].as_str())
        .or_else(|| c.input["prompt"].as_str())
        .or_else(|| c.input["task"].as_str())
        .map(str::to_string);
    (name, model, prompt)
}

fn is_explore(c: &ToolCall) -> bool {
    matches!(c.kind.as_str(), "read" | "search")
}

fn verb(c: &ToolCall) -> String {
    if let Some(title) = desktop_title(c) {
        return title;
    }
    let live = (c.running() && c.status != "failed") || is_subagent_dispatched(c);
    if is_agent(c) {
        if c.name == "team_ask" {
            return tr(if live { "Consulting team" } else { "Team responded" });
        }
        return tr(if live { "Running agent" } else { "Agent finished" });
    }
    let v = match c.kind.as_str() {
        "execute" if c.status == "failed" => "Command failed",
        "execute" if c.subject().is_empty() => if live { "Running command" } else { "Command finished" },
        "execute" => if live { "Running" } else { "Ran" },
        "edit" => if live { "Editing" } else { "Edited" },
        "read" => if live { "Reading" } else { "Read" },
        "search" => if live { "Searching" } else { "Searched" },
        "fetch" => if live { "Fetching" } else { "Fetched" },
        "delete" => if live { "Deleting" } else { "Deleted" },
        "move" => if live { "Moving" } else { "Moved" },
        _ => {
            if !live {
                if c.title == "Running" {
                    return tr("Tool finished");
                }
                if let Some(rest) = c.title.strip_prefix("Running ") {
                    return format!("{} {rest}", tr("Ran"));
                }
            }
            return c.title.clone();
        }
    };
    tr(v)
}

fn base(path: &str) -> String {
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let p = path.trim_end_matches(seps);
    if p.contains(' ') || p.contains('*') {
        return p.to_string();
    }
    p.rsplit(seps).next().filter(|s| !s.is_empty()).unwrap_or(p).to_string()
}

fn fmt_secs(s: u64) -> String {
    if s >= 60 {
        let m = s / 60;
        let rem = s % 60;
        if rem == 0 { format!("{m}m") } else { format!("{m}m {rem}s") }
    } else {
        format!("{s}s")
    }
}

enum Block {
    One(usize),
    Explore(Vec<usize>),
    Runs(Vec<usize>),
}

fn is_empty_run(c: &ToolCall) -> bool {
    c.name != "computer_use" && !c.running() && c.status != "failed" && c.subject().trim().is_empty() && c.output.trim().is_empty() && c.diffs.is_empty()
}

fn is_groupable_run(c: &ToolCall) -> bool {
    !is_explore(c) && !is_agent(c) && matches!(c.kind.as_str(), "execute" | "other") && c.diffs.is_empty()
}

const ARG_COMMANDS: [&str; 1] = ["rename"];
const APP_COMMANDS: [(&str, &str, bool); 11] = [
    ("sites", "Describe the site; Vouy builds, previews, and publishes it", false),
    ("plan", "Plan the work, then work the plan", false),
    ("goal", "Keep working until the goal is met", false),
    ("forge", "Full SDLC, delivered on verified results", true),
    ("tide", "Create or run a scheduled Tide automation", false),
    ("attention", "Plan tasks or notes in My Attention", false),
    ("new", "Start a new task", false),
    ("settings", "Open settings", false),
    ("skills", "Manage skills", false),
    ("providers", "Connect a provider", false),
    ("shortcuts", "Keyboard shortcuts", false),
];

const SHOWN_TURNS: usize = 12;

pub(crate) fn above_latest(max: gpui::Pixels, offset: gpui::Pixels) -> bool {
    max > px(0.) && max + offset.min(px(0.)) > px(4.)
}

fn transcript_window(items: &[Item], keep: usize) -> (usize, usize) {
    let mut users = items.iter().enumerate().rev().filter(|(_, item)| matches!(item, Item::User { .. }));
    let start = users.nth(keep.saturating_sub(1)).map_or(0, |(i, _)| i);
    let hidden = users.count();
    (if hidden == 0 { 0 } else { start }, hidden)
}


impl VouyApp {
    fn toggle_open(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open_tools.remove(key) {
            self.open_tools.insert(key.to_string());
        }
        cx.notify();
    }

    fn rule(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::get(cx);
        div().ml(px(6.)).pl(px(16.)).border_l_1().border_color(t.selected)
    }

    fn render_user(&self, idx: usize, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let (body, media) = crate::media_viewer::split_message(text);
        let (copy, edit) = (body.clone(), text.to_string());
        let group = SharedString::from(format!("u-{idx}"));
        div()
            .group(group.clone())
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.))
            .when(!media.is_empty(), |d| d.child(self.render_message_media(idx, &media, cx)))
            .when(!body.is_empty(), |d| d.child(div().max_w(px(520.)).px(px(14.)).py(px(8.)).rounded(px(20.)).bg(t.bubble).text_size(px(14.)).line_height(px(21.)).font_weight(gpui::FontWeight::NORMAL).text_color(t.text).child(markdown::render(&body, &t, 14.))))
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .pt(px(2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(icon_button(SharedString::from(format!("ue-{idx}")), "edit-msg", 14., cx, cx.listener(move |this, _, window, cx| this.edit_message(edit.clone(), window, cx))).size(px(24.)))
                    .child(icon_button(SharedString::from(format!("uc-{idx}")), "copy", 14., cx, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))).size(px(24.))),
            )
            .into_any_element()
    }

    fn render_agent(&self, idx: usize, text: &str, end: bool, retry: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let (text, followups) = split_followups(text);
        let text = text.as_str();
        let copy = text.to_string();
        let group = SharedString::from(format!("a-{idx}"));
        let show_followups = end && retry.is_some() && !followups.is_empty() && !self.session().is_some_and(|s| s.running);
        div()
            .group(group.clone())
            .flex()
            .flex_col()
            .id(group.clone())
            .child(markdown::render_reply(text, &t, 14., std::path::Path::new(&self.active_cwd())))
            .when(show_followups, |d| {
                d.child(div().pt(px(10.)).flex().flex_wrap().gap(px(6.)).children(followups.into_iter().enumerate().map(|(i, f)| {
                    let send = f.clone();
                    div()
                        .id(SharedString::from(format!("fu-{idx}-{i}")))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(9.))
                        .bg(t.hover)
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(t.soft)
                        .hover(|s| s.bg(t.selected).text_color(t.text))
                        .child(f)
                        .on_click(cx.listener(move |this, _, _, cx| this.send(send.clone(), cx)))
                })))
            })
            .when(end, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(2.))
                        .ml(px(-5.))
                        .pt(px(4.))
                        .invisible()
                        .group_hover(group, |s| s.visible())
                        .child(icon_button(SharedString::from(format!("ac-{idx}")), "copy", 14., cx, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))).size(px(24.)))
                        .children(retry.map(|r| icon_button(SharedString::from(format!("ar-{idx}")), "retry", 14., cx, cx.listener(move |this, _, _, cx| this.send(r.clone(), cx))).size(px(24.)))),
                )
            })
            .into_any_element()
    }

    fn render_thought(&self, session_id: &str, idx: usize, text: &str, done: bool, secs: u64, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let key = format!("th-{session_id}-{idx}");
        let open = self.open_tools.contains(&key);
        let k2 = key.clone();
        let group = SharedString::from(format!("thg-{idx}"));
        let body = text.trim();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(key))
                    .group(group.clone())
                    .min_w_0().overflow_hidden()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(6.))
                    .cursor_pointer()
                    .child(if done {
                        icon("thought", 14., t.faint).into_any_element()
                    } else {
                        icon("thought", 14., t.muted)
                            .with_animation(
                                SharedString::from(format!("thic-{idx}")),
                                gpui::Animation::new(std::time::Duration::from_millis(1400))
                                    .repeat()
                                    .with_easing(gpui::ease_in_out),
                                |el, p| el.opacity(0.45 + ((p * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 0.55),
                            )
                            .into_any_element()
                    })
                    .child(if done {
                        div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).group_hover(group.clone(), |s| s.text_color(t.soft)).child(if secs > 0 { crate::tf!("Thought for {n}", n = fmt_secs(secs)) } else { tr("Thought for a moment") }).into_any_element()
                    } else {
                        shimmer(SharedString::from(format!("shm-{idx}")), tr("Thinking"), 13., cx).into_any_element()
                    })
                    .child(div().flex_none().child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx))),
            )
            .when(open && !body.is_empty(), |d| {
                d.child(self.rule(cx).min_w_0().text_size(px(13.)).line_height(px(21.))
                    .text_color(t.soft).whitespace_normal().child(body.to_owned()))
            })
            .into_any_element()
    }

    fn render_explore(&self, calls: Vec<&ToolCall>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let key = format!("ex-{}", calls[0].id);
        let open = self.open_tools.contains(&key);
        let live = calls.iter().rev().find(|c| c.running() && c.status != "failed");
        let reads = calls.iter().filter(|c| c.kind == "read").count();
        let searches = calls.len() - reads;
        let summary = match (reads, searches) {
            (1, 0) => tr("Read 1 file"),
            (r, 0) => crate::tf!("Read {n} files", n = r),
            (0, 1) => tr("Searched 1 time"),
            (0, s) => crate::tf!("Searched {n} times", n = s),
            (r, s) => crate::tf!(
                "Explored {files} and {searches}",
                files = if r == 1 { tr("1 file") } else { crate::tf!("{n} files", n = r) },
                searches = if s == 1 { tr("1 search") } else { crate::tf!("{n} searches", n = s) }
            ),
        };
        let k2 = key.clone();
        let group = SharedString::from(format!("exg-{key}"));
        let header = div()
            .id(SharedString::from(key.clone()))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(if live.is_some() {
                icon("explore", 14., t.text)
                    .with_animation(
                        SharedString::from(format!("exic-{key}")),
                        gpui::Animation::new(std::time::Duration::from_millis(1050)).repeat().with_easing(gpui::ease_in_out),
                        |el, p| el.opacity(0.38 + ((p * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 0.62),
                    )
                    .into_any_element()
            } else {
                icon("explore", 14., t.faint).into_any_element()
            })
            .child(match live {
                Some(c) => div().flex().min_w_0().overflow_hidden().items_center().gap(px(5.))
                    .child(shimmer(SharedString::from(format!("exs-{key}")), verb(c), 13., cx))
                    .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.soft)
                        .child(base(&c.subject()).split_whitespace().take(14).collect::<Vec<_>>().join(" ").chars().take(80).collect::<String>()))
                    .into_any_element(),
                None => div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).group_hover(group.clone(), |s| s.text_color(t.soft)).child(summary).into_any_element(),
            })
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
        let mut list = self.rule(cx).flex().flex_col().gap(px(2.));
        for c in &calls {
            let failed = c.status == "failed";
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(22.))
                    .child(icon(tool_icon(c), 13., if failed { t.danger } else { t.faint }))
                    .child(div().flex_none().text_size(px(12.5)).text_color(if failed { t.danger } else { t.muted }).child(verb(c)))
                    .child(div().min_w_0().truncate().font_family("Geist Mono").text_size(px(12.)).text_color(t.soft).child(c.subject())),
            );
        }
        div().flex().flex_col().gap(px(4.)).child(header).when(open, |d| d.child(list)).into_any_element()
    }

    fn render_tool(&self, call: &ToolCall, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let open = self.open_tools.contains(&call.id);
        let id = call.id.clone();
        let subject = if call.name == "computer_use" { String::new() } else { call.subject() };
        let has_body = !call.output.trim().is_empty() || !call.diffs.is_empty();
        let lines: Vec<(char, String)> = call.diffs.iter().flat_map(diff_lines).collect();
        let adds = lines.iter().filter(|l| l.0 == '+').count();
        let dels = lines.len() - adds;
        let failed = call.status == "failed";
        let dispatched = is_subagent_dispatched(call);
        let live = (call.running() && !failed) || dispatched;
        let group = SharedString::from(format!("tool-{}", call.id));
        let (agent_name, agent_model, agent_prompt) = if is_agent(call) { agent_name_and_model(call) } else { (None, None, None) };
        let label = if let Some(aname) = &agent_name {
            aname.clone()
        } else if call.kind == "edit" && !subject.is_empty() {
            base(&subject)
        } else if subject.is_empty() {
            call.diffs.first().map(|d| base(&d.path)).unwrap_or_default()
        } else {
            subject.clone()
        };
        let has_body = has_body || agent_prompt.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(format!("tr-{}", call.id)))
                    .group(group.clone())
                    .min_w_0().overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(has_body, |d| d.cursor_pointer())
                    .child(if live {
                        icon(tool_icon(call), 14., t.text)
                            .with_animation(
                                SharedString::from(format!("tic-{}", call.id)),
                                gpui::Animation::new(std::time::Duration::from_millis(950)).repeat().with_easing(gpui::ease_in_out),
                                |el, p| el.opacity(0.38 + ((p * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 0.62),
                            )
                            .into_any_element()
                    } else {
                        icon(tool_icon(call), 14., if failed { t.danger } else { t.faint }).into_any_element()
                    })
                    .child(if live {
                        shimmer(SharedString::from(format!("tsh-{}", call.id)), verb(call), 13., cx).into_any_element()
                    } else {
                        div().flex_none().text_size(px(13.)).line_height(px(21.)).text_color(if failed { t.danger } else { t.muted }).child(verb(call)).into_any_element()
                    })
                    .when(!label.is_empty(), |d| {
                        let first_line = label.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                        let one_line = truncate_ellipsis(first_line, 68);
                        d.child(div().min_w_0().truncate().font_family("Geist Mono").text_size(px(12.)).text_color(t.soft).child(one_line))
                    })
                    .when_some(agent_model.clone(), |d, m| {
                        d.child(div().flex_none().px(px(6.)).py(px(1.)).rounded(px(6.)).bg(t.hover).text_size(px(11.)).text_color(t.muted).child(crate::brand::model_name(&m)))
                    })
                    .when(!live && !failed && call.kind != "edit" && call.diffs.is_empty(), |d| {
                        let line = call.output.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('{') && !l.starts_with('['));
                        match line {
                            Some(l) => {
                                let joined = l.split_whitespace().take(12).collect::<Vec<_>>().join(" ");
                                let short = truncate_ellipsis(&joined, 48);
                                d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.faint).child(short))
                            }
                            None => d,
                        }
                    })
                    .when(adds + dels > 0, |d| d.child(div().flex().gap(px(5.)).font_family("Geist").text_size(px(12.)).child(div().text_color(t.good).child(format!("+{adds}"))).child(div().text_color(t.danger).child(format!("-{dels}")))))
                    .when(has_body, |d| d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&id, cx))),
            )
            .when(open && has_body, |d| {
                if is_agent(call) {
                    let clean_out = clean_agent_output(&call.output);
                    let mut body = self.rule(cx).flex().flex_col().gap(px(8.)).py(px(4.));
                    if let Some(prompt) = agent_prompt.as_ref().filter(|p| !p.trim().is_empty()) {
                        body = body.child(
                            div()
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(10.))
                                .bg(t.hover)
                                .text_size(px(12.5))
                                .line_height(px(19.))
                                .text_color(t.text)
                                .whitespace_normal()
                                .child(prompt.clone()),
                        );
                    }
                    if !clean_out.is_empty() {
                        body = body.child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(19.))
                                .text_color(t.soft)
                                .whitespace_normal()
                                .child(clean_out),
                        );
                    }
                    d.child(body)
                } else if !lines.is_empty() {
                    let total = lines.len();
                    let mut body = self.rule(cx).flex().flex_col().font_family("Geist Mono").text_size(px(12.)).line_height(px(19.));
                    for (sign, l) in lines.into_iter().take(60) {
                        body = body.child(div().flex().gap(px(8.)).text_color(if sign == '+' { t.good } else { t.danger }).child(div().w(px(8.)).flex_none().child(sign.to_string())).child(div().min_w_0().truncate().child(l)));
                    }
                    if total > 60 {
                        body = body.child(div().text_color(t.faint).child(crate::tf!("{n} more lines", n = total - 60)));
                    }
                    d.child(body)
                } else {
                    let all: Vec<&str> = call.output.trim_end().lines().collect();
                    let n = all.len();
                    let mut text = all.into_iter().take(40).collect::<Vec<_>>().join("\n");
                    if n > 40 {
                        text.push_str(&format!("\n{}", crate::tf!("{n} more lines", n = n - 40)));
                    }
                    d.child(self.rule(cx).font_family("Geist Mono").text_size(px(12.)).line_height(px(19.)).text_color(t.muted).child(text))
                }
            })
            .into_any_element()
    }

    fn render_plan(&self, entries: &[PlanEntry], cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let done = entries.iter().filter(|e| e.status == "completed").count();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().flex().items_center().gap(px(6.)).child(icon("todo", 14., t.faint)).child(div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).child(format!("{}  {}", tr("To-dos"), crate::tf!("{done} of {total}", done = done, total = entries.len())))))
            .child(self.rule(cx).flex().flex_col().gap(px(3.)).children(entries.iter().map(|e| {
                let fin = e.status == "completed";
                let live = e.status == "in_progress";
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().size(px(14.)).flex().items_center().justify_center().child(
                        if fin {
                            div().size(px(6.)).rounded_full().bg(t.faint).into_any_element()
                        } else if live {
                            div().size(px(6.)).rounded_full().bg(t.text).into_any_element()
                        } else {
                            icon("circle", 12., t.faint).into_any_element()
                        }
                    ))
                    .child(div().text_size(px(13.5)).line_height(px(21.)).text_color(if fin { t.faint } else if live { t.text } else { t.soft }).when(fin, |d| d.line_through()).child(e.content.clone()))
            })))
            .into_any_element()
    }

    fn render_permission(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let p = self.session()?.permission.as_ref()?;
        if p.question {
            let mut rows = div().flex().flex_col().gap(px(2.));
            for (i, (id, name, _)) in p.options.iter().enumerate() {
                let id2 = id.clone();
                rows = rows.child(
                    div()
                        .id(SharedString::from(format!("q-{id}")))
                        .px(px(10.))
                        .py(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover))
                        .child(div().w(px(16.)).flex_none().text_size(px(12.)).text_color(t.faint).child(format!("{}", i + 1)))
                        .child(div().flex_1().text_size(px(13.5)).text_color(t.text).child(name.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| this.answer(Some(id2.clone()), cx))),
                );
            }
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(crate::markdown::render(&p.title, &t, 14.))
                    .child(rows)
                    .child(div().px(px(10.)).py(px(4.)).rounded(px(10.)).bg(t.field).child(self.answer_input.clone()))
                    .into_any_element(),
            );
        }
        let mut buttons = div().flex().gap(px(6.)).flex_wrap();
        for (i, (id, name, _)) in p.options.iter().enumerate() {
            let id2 = id.clone();
            buttons = buttons.child(crate::ui::button(SharedString::from(format!("perm-{id}")), name.clone(), i == 0, cx).on_click(cx.listener(move |this, _, _, cx| this.answer(Some(id2.clone()), cx))));
        }
        let what = match p.kind.as_str() {
            "execute" => tr("Allow Vouy to run this command?"),
            "edit" => tr("Allow Vouy to edit this file?"),
            "delete" => tr("Allow Vouy to delete this?"),
            "fetch" => tr("Allow Vouy to open this link?"),
            _ => tr("Allow Vouy to use this tool?"),
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().flex().items_center().gap(px(6.)).child(icon("shield", 14., t.text)).child(div().text_size(px(13.5)).text_color(t.text).child(what)))
                .child(self.rule(cx).font_family("Geist Mono").text_size(px(12.)).line_height(px(19.)).text_color(t.soft).child(if p.subject.is_empty() { p.title.clone() } else { p.subject.clone() }))
                .child(buttons)
                .into_any_element(),
        )
    }

    fn render_runs(&self, calls: Vec<&ToolCall>, cx: &mut Context<Self>) -> AnyElement {
        if calls.len() == 1 {
            return self.render_tool(calls[0], cx);
        }
        let t = *Theme::get(cx);
        let key = format!("rn-{}", calls[0].id);
        let open = self.open_tools.contains(&key);
        let live = calls.iter().rev().find(|c| c.running() && c.status != "failed");
        let n = calls.len();
        let desktop = calls.iter().all(|c| c.name == "computer_use");
        let summary = if desktop {
            crate::tf!("Desktop activity · {n} actions", n = n)
        } else if calls.iter().all(|c| c.kind == "execute" && c.name != "computer_use") {
            crate::tf!("Command activity · {n} commands", n = n)
        } else {
            crate::tf!("Tool activity · {n} actions", n = n)
        };
        let failed = calls.iter().any(|c| c.status == "failed");
        let k2 = key.clone();
        let group = SharedString::from(format!("rng-{key}"));
        let header = div()
            .id(SharedString::from(key.clone()))
            .group(group.clone())
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .child(if live.is_some() {
                icon(if desktop { "desktop-action" } else { "terminal" }, 14., t.text)
                    .with_animation(
                        SharedString::from(format!("rnic-{key}")),
                        gpui::Animation::new(std::time::Duration::from_millis(950)).repeat().with_easing(gpui::ease_in_out),
                        |el, p| el.opacity(0.38 + ((p * std::f32::consts::TAU).sin() * 0.5 + 0.5) * 0.62),
                    )
                    .into_any_element()
            } else {
                icon(if desktop { "desktop-action" } else { "terminal" }, 14., if failed { t.danger } else { t.faint }).into_any_element()
            })
            .child(match live {
                Some(c) => div().flex().min_w_0().overflow_hidden().items_center().gap(px(5.))
                    .child(shimmer(SharedString::from(format!("rns-{key}")), verb(c), 13., cx))
                    .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.soft)
                        .child(truncate_ellipsis(&c.subject().split_whitespace().take(14).collect::<Vec<_>>().join(" "), 68)))
                    .into_any_element(),
                None => div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).group_hover(group.clone(), |s| s.text_color(t.soft)).child(summary).into_any_element(),
            })
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
        div().flex().flex_col().gap(px(4.)).child(header).when(open, |d| {
            let list = self.rule(cx).flex().flex_col().gap(px(4.));
            d.child(list.children(calls.iter().map(|c| self.render_tool(c, cx))))
        }).into_any_element()
    }

    fn render_block(&self, s: &crate::session::Session, blocks: &[Block], bi: usize, running: bool, last_user: &mut Option<String>, cx: &mut Context<Self>) -> (&'static str, AnyElement) {
        let t = *Theme::get(cx);
        let b = &blocks[bi];
        let r = match b {
                Block::Explore(v) => ("tool", self.render_explore(v.iter().filter_map(|i| if let Item::Tool(c) = &s.items[*i] { Some(c) } else { None }).collect(), cx)),
                Block::Runs(v) => ("tool", self.render_runs(v.iter().filter_map(|i| if let Item::Tool(c) = &s.items[*i] { Some(c) } else { None }).collect(), cx)),
                Block::One(i) => {
                    let i = *i;
                    match &s.items[i] {
                        Item::User { text, .. } => {
                            *last_user = Some(text.clone());
                            ("user", self.find_mark(i, self.render_user(i, text, cx), cx))
                        }
                        Item::Agent { text, .. } => {
                            let next_user = blocks.get(bi + 1).is_none_or(|nb| matches!(nb, Block::One(j) if matches!(s.items[*j], Item::User { .. })));
                            let end = next_user && !(running && bi + 1 == blocks.len());
                            ("agent", self.find_mark(i, self.render_agent(i, text, end, last_user.clone().filter(|_| bi + 1 == blocks.len()), cx), cx))
                        }
                        Item::Thought { text, done, secs, .. } => ("tool", self.render_thought(&s.id, i, text, *done, *secs, cx)),
                        Item::Tool(c) => ("tool", self.render_tool(c, cx)),
                        Item::Plan(e) => ("plan", self.render_plan(e, cx)),
                        Item::Notice { severity, title, detail } => (
                            "tool",
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.5))
                                .text_color(t.faint)
                                .child(icon(if severity == "warning" || severity == "error" { "alert" } else { "info" }, 13., t.faint))
                                .child(div().truncate().child(match detail {
                                    Some(d) => format!("{title}  {d}"),
                                    None => title.clone(),
                                }))
                                .into_any_element(),
                        ),
                        Item::Error(e) => ("agent", div().flex().items_start().gap(px(8.)).text_size(px(13.)).line_height(px(20.)).text_color(t.danger).child(div().pt(px(2.)).child(icon("alert", 14., t.danger))).child(div().flex_1().child(tr(e))).into_any_element()),
                    }
                }
            };
        r
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let Some(s) = self.session() else { return div().flex_1().into_any_element() };
        let running = s.running;
        let keep = self.shown_turns.get(&s.id).copied().unwrap_or(SHOWN_TURNS);
        let (start, hidden) = transcript_window(&s.items, keep);
        let mut blocks: Vec<Block> = vec![];
        for (i, it) in s.items.iter().enumerate().skip(start) {
            if let Item::Tool(c) = it {
                if is_empty_run(c) {
                    continue;
                }
                if is_explore(c) {
                    if let Some(Block::Explore(v)) = blocks.last_mut() {
                        v.push(i);
                        continue;
                    }
                    blocks.push(Block::Explore(vec![i]));
                    continue;
                }
                if is_groupable_run(c) {
                    if let Some(Block::Runs(v)) = blocks.last_mut() {
                        v.push(i);
                        continue;
                    }
                    blocks.push(Block::Runs(vec![i]));
                    continue;
                }
            }
            blocks.push(Block::One(i));
        }
        let mut durations = std::collections::HashMap::new();
        // Turns by the block that follows them, for the undo row.
        let mut turn_ends: std::collections::HashMap<usize, usize> = Default::default();
        let mut groups: std::collections::HashMap<usize, (usize, usize, u64, usize)> = Default::default();
        {
            let mut seg_start: Option<usize> = None;
            let mut user_idx = 0usize;
            let mut next_ord = hidden;
            let mut ord = hidden;
            let mut saved_turns = None;
            let n = blocks.len();
            let mut bi = 0;
            while bi <= n {
                let is_user = bi < n && matches!(&blocks[bi], Block::One(j) if matches!(s.items[*j], Item::User { .. }));
                if bi == n || is_user {
                    if let Some(st) = seg_start {
                        let live = running && bi == n;
                        if !live { turn_ends.insert(bi, ord); }
                        let last_agent = (st..bi).rev().find(|k| matches!(&blocks[*k], Block::One(j) if matches!(s.items[*j], Item::Agent { .. })));
                        if !live && let Some(last) = last_agent {
                            let duration = s.turn_secs.get(&user_idx).copied().or_else(|| {
                                saved_turns.get_or_insert_with(|| crate::session::saved_turns(&s.id)).get(ord.to_string()).and_then(|v| v.as_u64())
                            });
                            if let Some(secs) = duration { durations.insert(last, secs.max(1)); }
                        }
                        let end = if live { None } else { last_agent.or(Some(bi)) };
                        if let Some(end) = end
                            && end > st
                            && (st..end).any(|k| !matches!(&blocks[k], Block::One(j) if matches!(s.items[*j], Item::Agent { .. } | Item::Error(_))))
                        {
                            let secs = s.turn_secs.get(&user_idx).copied().or_else(|| {
                                saved_turns.get_or_insert_with(|| crate::session::saved_turns(&s.id)).get(ord.to_string()).and_then(|v| v.as_u64())
                            }).unwrap_or_else(|| {
                                (st..end).filter_map(|k| if let Block::One(j) = &blocks[k] { if let Item::Thought { secs, .. } = &s.items[*j] { Some(*secs) } else { None } } else { None }).sum()
                            });
                            durations.remove(&end);
                            groups.insert(st, (st, end, secs, user_idx));
                        }
                    }
                    if bi < n {
                        if let Block::One(j) = &blocks[bi] {
                            user_idx = *j;
                            ord = next_ord;
                            next_ord += 1;
                        }
                        seg_start = Some(bi + 1);
                    }
                }
                bi += 1;
            }
        }
        let mut out: Vec<AnyElement> = vec![];
        let mut last_user: Option<String> = None;
        let mut prev_kind = "";
        let mut bi = 0;
        if hidden > 0 {
            let sid = s.id.clone();
            out.push(
                div()
                    .pb(px(14.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("show-earlier")
                            .h(px(28.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(14.))
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .text_color(t.muted)
                            .bg(t.hover)
                            .hover(|d| d.text_color(t.text).bg(t.selected))
                            .child(crate::tf!("Show {n} earlier messages", n = hidden.min(SHOWN_TURNS)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                *this.shown_turns.entry(sid.clone()).or_insert(SHOWN_TURNS) += SHOWN_TURNS;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        let block_anchor = |b: &Block| -> usize {
            match b {
                Block::One(i) => *i,
                Block::Explore(v) | Block::Runs(v) => v.first().copied().unwrap_or(0),
            }
        };
        while bi <= blocks.len() {
            if let Some(row) = turn_ends.remove(&bi).and_then(|ord| self.render_undo(&s.id, ord, cx)) {
                out.push(div().pt(px(6.)).child(row).into_any_element());
            }
            if bi == blocks.len() {
                break;
            }
            if let Some(&(st, end, secs, turn_user_idx)) = groups.get(&bi) {
                let key = format!("wk-{}-{turn_user_idx}", s.id);
                let open = self.open_tools.contains(&key);
                let k2 = key.clone();
                let label = if secs > 0 {
                    crate::tf!("Worked for {n}", n = fmt_secs(secs))
                } else {
                    tr("Worked")
                };
                let mut inner: Vec<AnyElement> = vec![];
                if open {
                    let mut pk = "";
                    for k in st..end {
                        let (kind, el) = self.render_block(s, &blocks, k, running, &mut last_user, cx);
                        let g = if pk.is_empty() { 0. } else if pk == "tool" && kind == "tool" { 6. } else { 12. };
                        inner.push(div().pt(px(g)).child(el).into_any_element());
                        pk = kind;
                    }
                }
                let hdr = div()
                    .id(SharedString::from(key))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(t.muted)
                    .hover(|d| d.text_color(t.soft))
                    .child(label)
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
                let el = div().flex().flex_col().child(hdr).when(open, |d| d.child(div().pt(px(8.)).child(self.rule(cx).flex().flex_col().children(inner)))).into_any_element();
                let gap = match prev_kind { "" => 0., "user" => 14., _ => 12. };
                out.push(div().pt(px(gap)).child(crate::ui::appear(SharedString::from(format!("ap-{}-g{turn_user_idx}", s.id)), div().child(el), 6.)).into_any_element());
                prev_kind = "tool";
                bi = end;
                continue;
            }
            if let Some(&secs) = durations.get(&bi) {
                let key = format!("wk-empty-{}-{bi}", s.id);
                let open = self.open_tools.contains(&key);
                let k2 = key.clone();
                let hdr = div()
                    .id(SharedString::from(key))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(t.muted)
                    .hover(|d| d.text_color(t.soft))
                    .child(crate::tf!("Worked for {n}", n = fmt_secs(secs)))
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
                out.push(
                    div()
                        .pt(px(12.))
                        .flex()
                        .flex_col()
                        .child(hdr)
                        .when(open, |d| {
                            d.child(
                                div()
                                    .pt(px(6.))
                                    .child(self.rule(cx).text_size(px(12.5)).text_color(t.faint).child(tr("No tool calls or thinking recorded for this reply"))),
                            )
                        })
                        .into_any_element(),
                );
            }
            let anchor_idx = block_anchor(&blocks[bi]);
            let (kind, el) = self.render_block(s, &blocks, bi, running, &mut last_user, cx);
            let gap = match (prev_kind, kind) {
                ("", _) => 0.,
                (_, "user") => 20.,
                ("user", _) => 14.,
                ("tool", "tool") => 3.,
                ("agent", "tool") | ("tool", "agent") => 8.,
                _ => 10.,
            };
            out.push(div().pt(px(gap)).child(crate::ui::appear(SharedString::from(format!("ap-{}-{anchor_idx}", s.id)), div().child(el), 6.)).into_any_element());
            prev_kind = kind;
            bi += 1;
        }
        let perm = self.render_permission(cx);
        let active_tool_hint: Option<(String, String)> = s.items.iter().rev().find_map(|it| {
            if let Item::Tool(c) = it && c.running() && c.status != "failed" {
                Some((c.kind.clone(), c.subject()))
            } else {
                None
            }
        });
        self.smooth_scroll.attach(
            div()
                .id("transcript")
                .flex_1()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .max_w(px(WIDTH))
                        .mx_auto()
                        .px(px(28.))
                        .pt(px(24.))
                        .pb(px(36.))
                        .flex()
                        .flex_col()
                        .children(out)
                        .when(!s.loaded, |d| d.child(crate::ui::working_indicator("load-task", tr("Opening task"), cx)))
                        .when(running && perm.is_none(), |d| {
                            let status = if let Some((k, subj)) = active_tool_hint.as_ref() {
                                crate::ui::creative_status("Vouy", Some((k.as_str(), subj.as_str())), None, s.items.len())
                            } else {
                                tr("Vouy is cooking...")
                            };
                            d.child(div().pt(px(8.)).ml(px(-7.)).flex().items_center().gap(px(5.)).child(crate::sprite::sprite("work-vouy", "vouy-work", 46.)).child(shimmer("work-live", status, 13., cx)))
                        })
                        .when_some(s.recovery.clone().filter(|_| running), |d, msg| d.child(crate::ui::appear("recovery", div().pt(px(8.)).flex().items_center().gap(px(8.)).child(icon("alert", 13., t.danger)).child(div().text_size(px(12.5)).text_color(t.danger).child(msg)).child(div().text_size(px(12.5)).text_color(t.faint).child(tr("Press stop to cancel"))), 4.)))
                        .children(perm.map(|p| div().pt(px(16.)).child(p))),
                ),
        )
        .into_any_element()
    }

    pub fn popover(&self, id: &str, items: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let list = div()
            .id(SharedString::from(format!("menu-{id}")))
            .min_w(px(240.))
            .max_w(px(340.))
            .max_h(px(340.))
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(px(16.))
            .bg(t.menu)
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(items);
        deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().pb(px(35.)).child(crate::ui::appear(SharedString::from(format!("pop-{id}")), list, 4.)))).priority(1).into_any_element()
    }

    fn context_usage(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.is_empty_thread() { return None; }
        let t = *Theme::get(cx);
        let model_id = self.config("model").map(|m| m.current.clone()).unwrap_or_default();
        let fallback_window = crate::multimodal::detect_capabilities(&model_id).context_window;
        let (used, size) = match self.session().and_then(|s| s.usage).filter(|(_, s)| *s > 0) {
            Some((u, s)) => (u, s),
            None => (0, fallback_window),
        };
        if size == 0 {
            return None;
        }
        let f = (used as f32 / size as f32).clamp(0.0, 1.0);
        let pct = ((f * 100.).round() as u64).min(100);
        let color = if f > 0.85 { t.danger } else if f > 0.6 { t.soft } else { t.muted };
        let window_label = crate::multimodal::format_context_window(size);
        Some(
            div()
                .id("ctx-usage")
                .group("ctx-usage")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.context_pinned = !this.context_pinned;
                    cx.notify();
                }))
                .relative()
                .h(px(28.))
                .px(px(7.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .rounded(px(9.))
                .hover(|s| s.bg(t.hover))
                .child(
                    div()
                        .absolute()
                        .bottom(px(34.))
                        .right_0()
                        .whitespace_nowrap()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(9.))
                        .bg(t.menu)
                        .text_size(px(11.5))
                        .text_color(t.soft)
                        .when(!self.context_pinned, |d| d.invisible())
                        .group_hover("ctx-usage", |s| s.visible())
                        .child(if used > 0 {
                            crate::tf!("{u} of {s} context used ({pct}%)", u = short_tokens(used), s = window_label.clone(), pct = pct)
                        } else {
                            crate::tf!("Context window: {s} tokens", s = window_label.clone())
                        }),
                )
                .child(crate::ui::ring::ring(f, 15., t.line_strong, color))
                .child(div().text_size(px(11.5)).text_color(color).child(window_label))
                .into_any_element(),
        )
    }

    pub(crate) fn model_selector(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);

        let mut model = self.config("model")?.clone();
        if self.crew.open && let Some(id) = self.crew.selected.as_ref()
            && let Some(name) = self.crew.bots.iter().find(|b| &b.id == id).and_then(|b| b.model.as_ref()) {
            model.current = name.clone();
        }
        let open = self.menu.as_deref() == Some("model");
        let (provider, current_id) = match model.current.split_once('/') {
            Some((p, m)) => (p.to_string(), m.to_string()),
            None => (String::new(), model.current.clone()),
        };
        let raw = model.options.iter().find(|o| o.value == model.current).map(|o| o.name.clone()).unwrap_or(current_id.clone());
        let name = crate::brand::model_name(&raw);
        let brand = crate::brand::provider_icon(&provider, &raw);
        let effort = self.config("thought_level").filter(|e| !self.crew.open && !self.glide.open && e.options.len()>1
            && model.options.iter().find(|c|c.value==model.current).and_then(|c|c.efforts.as_ref()).is_none_or(|levels|!levels.is_empty()));
        let menu = if open {
            let mut left: Vec<AnyElement> = vec![div().px(px(4.)).pt(px(2.)).pb(px(6.)).child(self.model_search.clone()).into_any_element()];
            let query = self.model_search.read(cx).text().trim().to_lowercase();
            let options = merged_models(&model.options, cx.global::<crate::model_catalog::Live>(), &model.current);
            let total = options.len();
            let options: Vec<crate::session::Choice> = options.into_iter().filter(|c| query.is_empty() || c.name.to_lowercase().contains(&query) || c.value.to_lowercase().contains(&query)).collect();
            if options.is_empty() {
                left.push(div().px(px(10.)).py(px(8.)).text_size(px(12.5)).text_color(t.faint).child(if total == 0 { tr("No models yet") } else { tr("No matching models") }).into_any_element());
            }
            let mut group: Option<Option<String>> = None;
            for c in &options {
                if group.as_ref() != Some(&c.group) {
                    group = Some(c.group.clone());
                    let label = c.group.clone().unwrap_or_else(|| model.name.clone());
                    left.push(menu_title(crate::brand::label(&label), cx));
                }
                let prov = c.value.split_once('/').map(|x| x.0.to_string()).unwrap_or_default();
                let selected = c.value == model.current;
                let v2 = c.value.clone();
                let ic = crate::brand::provider_icon(&prov, &c.name);
                left.push(
                    div()
                        .id(SharedString::from(format!("mm-{}", c.value)))
                        .h(px(28.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover))
                        .child(match ic {
                            Some(i) => icon(&crate::brand::icon_path(i), 14., if selected { t.text } else { t.muted }).into_any_element(),
                            None => div().size(px(14.)).into_any_element(),
                        })
                        .child(div().flex_1().truncate().text_size(px(13.)).text_color(if selected { t.text } else { t.soft }).child(crate::brand::model_name(&c.name)))
                        .when(selected, |d| d.child(icon("check", 12., t.accent)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pending_composer_focus = true;
                            this.set_model_effort(v2.clone(), None, cx);
                        }))
                        .into_any_element(),
                );
            }
            left.push(menu_item("mi-providers", tr("Connect more providers…"), false, cx).on_click(cx.listener(|this, _, _, cx| this.show_settings(Section::Providers, cx))).into_any_element());

            let slider = effort.map(|eff| {
                let choices: Vec<(String, String)> = eff
                    .options
                    .iter()
                    .map(|o| (o.value.clone(), o.name.clone()))
                    .collect();
                let key = eff.id.clone();
                let entity = cx.entity().clone();
                div()
                    .px(px(10.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .child(
                        crate::ui::effort_slider::EffortSlider::new(
                            "model-effort-slider",
                            choices,
                            eff.current.clone(),
                            t,
                        )
                        .recommended("medium")
                        .width(236.)
                        .on_select(move |val, _, cx| {
                            let k = key.clone();
                            entity.update(cx, |app, cx| app.set_config(k, val, cx));
                        }),
                    )
            });
            let below = self.crew.open || self.is_empty_thread() && !self.glide.open && !self.settings_open && !crate::theme::show_task_title();
            let panel = div()
                .w(px(256.))
                .flex()
                .flex_col()
                .rounded(px(16.))
                .bg(t.menu)
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.effort_dragging = false;
                    this.hover_model = None;
                    this.pending_composer_focus = true;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("model-col")
                        .max_h(px(if below {152.} else {296.}))
                        .overflow_y_scroll()
                        .p(px(5.))
                        .children(left),
                )
                .children(slider);
            Some(deferred(anchored().anchor(if below {Anchor::TopLeft} else {Anchor::BottomLeft}).snap_to_window_with_margin(px(8.)).child(div().when(below,|d|d.pt(px(10.))).when(!below,|d|d.pb(px(35.))).child(crate::ui::appear("pop-model", panel, if below {-4.} else {4.})))).priority(1).into_any_element())
        } else {
            None
        };
        Some(
            div()
                .relative()
                .child(
                    div()
                        .id("chip-model")
                        .h(px(26.))
                        .pl(px(8.))
                        .pr(px(7.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.))
                        .rounded_full()
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(if open { t.text } else { t.soft })
                        .when(open, |d| d.bg(t.hover))
                        .hover(|s| s.bg(t.hover).text_color(t.text))
                        .children(brand.map(|b| icon(&crate::brand::icon_path(b), 14., t.soft)))
                        .child(div().max_w(px(148.)).text_size(px(12.)).line_height(px(18.)).truncate().child(name))
                        .children(effort.map(|e|div().text_size(px(12.)).line_height(px(18.)).text_color(t.muted).child(e.current_name())))
                        .child(icon("chevron-down", 12., t.faint))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let opening = this.menu.as_deref() != Some("model");
                            this.menu = opening.then(|| "model".to_string());
                            this.hover_model = None;
                            if opening {
                                this.model_search.update(cx, |i, cx| i.clear(cx));
                                window.focus(&gpui::Focusable::focus_handle(this.model_search.read(cx), cx), cx);
                                this.refresh_catalog(cx);
                            } else {
                                this.pending_composer_focus = true;
                            }
                            cx.notify();
                        })),
                )
                .children(menu)
                .into_any_element(),
        )
    }

    pub(crate) fn config_chip(&self, cat: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opt = self.config(cat)?.clone();
        let open = self.menu.as_deref() == Some(cat);
        let menu = if open {
            let mut items: Vec<AnyElement> = vec![];
            let mut group: Option<Option<String>> = None;
            for c in &opt.options {
                if group.as_ref() != Some(&c.group) {
                    group = Some(c.group.clone());
                    if let Some(g) = c.group.clone().filter(|_| group.is_some() && items.len() > 0) {
                        items.push(menu_title(g, cx));
                    }
                }
                let (cid, val) = (opt.id.clone(), c.value.clone());
                items.push(menu_item(SharedString::from(format!("mi-{cat}-{}", c.value)), c.name.clone(), c.value == opt.current, cx).on_click(cx.listener(move |this, _, _, cx| this.set_config(cid.clone(), val.clone(), cx))).into_any_element());
            }
            if cat == "model" {
                items.push(menu_item("mi-providers", tr("Connect more providers…"), false, cx).on_click(cx.listener(|this, _, _, cx| this.show_settings(Section::Providers, cx))).into_any_element());
            }
            Some(self.popover(cat, items, cx))
        } else {
            None
        };
        Some(
            div()
                .relative()
                .child(chip(SharedString::from(format!("chip-{cat}")), opt.current_name(), open, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = if this.menu.as_deref() == Some(cat) { None } else { Some(cat.to_string()) };
                    cx.notify();
                })))
                .children(menu)
                .into_any_element(),
        )
    }

    fn project_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let open = self.menu.as_deref() == Some("project");
        let home_str = dirs::home_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        let at_home = !home_str.is_empty() && crate::threads::norm_path(&self.cwd) == crate::threads::norm_path(&home_str);
        let display_name = if at_home { tr("Dynamic") } else { self.project_name() };
        if !self.is_empty_thread() {
            return div().h(px(28.)).px(px(9.)).flex().items_center().text_size(px(12.5)).text_color(t.faint).child(display_name).into_any_element();
        }
        let menu = if open {
            let mut items: Vec<AnyElement> = vec![];
            if !home_str.is_empty() {
                let h = home_str.clone();
                items.push(menu_item("pm-dynamic", tr("Dynamic (anywhere)"), at_home, cx).on_click(cx.listener(move |this, _, _, cx| this.new_thread_in(h.clone(), cx))).into_any_element());
            }
            for p in &self.projects {
                let path = p.path.clone();
                items.push(menu_item(SharedString::from(format!("pm-{}", p.path)), p.name.clone(), p.path == self.cwd, cx).on_click(cx.listener(move |this, _, _, cx| this.new_thread_in(path.clone(), cx))).into_any_element());
            }
            items.push(menu_item("pm-open", tr("Open folder…"), false, cx).on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))).into_any_element());
            Some(self.popover("project", items, cx))
        } else {
            None
        };
        div()
            .relative()
            .child(chip("chip-project", display_name, open, cx).on_click(cx.listener(|this, _, _, cx| {
                this.menu = if this.menu.as_deref() == Some("project") { None } else { Some("project".into()) };
                cx.notify();
            })))
            .children(menu)
            .into_any_element()
    }

    fn run_command(&mut self, name: &str, engine: bool, window: &mut Window, cx: &mut Context<Self>) {
        if engine {
            if ARG_COMMANDS.contains(&name) {
                let text = format!("/{name} ");
                self.input.update(cx, |i, cx| i.set_text(text, cx));
                window.focus(&gpui::Focusable::focus_handle(self.input.read(cx), cx), cx);
            } else {
                self.send(format!("/{name}"), cx);
            }
            return;
        }
        self.input.update(cx, |i, cx| i.clear(cx));
        self.popup_index = 0;
        match name {
            "sites" | "plan" | "goal" | "forge" | "tide" | "attention" => {
                let tag = format!("/{name}");
                if !self.composer_tags.contains(&tag) {
                    self.composer_tags.push(tag);
                }
                window.focus(&gpui::Focusable::focus_handle(self.input.read(cx), cx), cx);
                cx.notify();
            }
            "new" => self.new_thread(cx),
            "settings" => self.show_settings(Section::General, cx),
            "skills" => self.show_settings(Section::Skills, cx),
            "providers" => self.show_settings(Section::Providers, cx),
            "shortcuts" => self.show_settings(Section::Shortcuts, cx),
            _ => {}
        }
    }

    fn pick_dollar(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().to_string();
        if let Some(idx) = text.rfind('$') {
            let trimmed = text[..idx].trim_end().to_string();
            let next = if trimmed.is_empty() { String::new() } else { format!("{trimmed} ") };
            self.input.update(cx, |i, cx| i.set_text(next, cx));
        }
        let tag = format!("${name}");
        if !self.composer_tags.contains(&tag) {
            self.composer_tags.push(tag);
        }
        self.popup_index = 0;
        window.focus(&gpui::Focusable::focus_handle(self.input.read(cx), cx), cx);
        cx.notify();
    }

    fn slash_entries(&self, q: &str) -> Vec<(String, String, bool, bool)> {
        let engine: Vec<(String, String)> = self.session().map(|s| s.commands.clone()).unwrap_or_default();
        let mut out: Vec<(String, String, bool, bool)> = vec![];
        for (n, d, beta) in APP_COMMANDS {
            if n.to_lowercase().contains(q) || d.to_lowercase().contains(q) {
                out.push((n.to_string(), tr(d), false, beta));
            }
        }
        for (n, d) in engine {
            if APP_COMMANDS.iter().any(|(a, _, _)| *a == n) {
                continue;
            }
            if n.to_lowercase().contains(q) || d.to_lowercase().contains(q) {
                out.push((n, d, true, false));
            }
        }
        out
    }

    fn mention_entries(&mut self, q: &str) -> Vec<(String, bool)> {
        let mut picks: Vec<(String, bool)> = crate::view_extensions::configured_server_names(self)
            .into_iter()
            .filter(|n| n.to_lowercase().contains(q))
            .map(|n| (n, true))
            .take(4)
            .collect();
        let list = self.mention_list();
        let mut scored: Vec<(usize, &String)> = list
            .iter()
            .filter_map(|f| {
                let lf = f.to_lowercase();
                let name = lf.trim_end_matches('/').rsplit('/').next().unwrap_or(&lf).to_string();
                if q.is_empty() {
                    Some((f.matches('/').count() * 10 + f.len(), f))
                } else if name.starts_with(q) {
                    Some((f.len(), f))
                } else if lf.contains(q) {
                    Some((1000 + f.len(), f))
                } else {
                    None
                }
            })
            .collect();
        scored.sort();
        picks.extend(scored.into_iter().take(10).map(|(_, f)| (f.clone(), false)));
        picks
    }

    fn dollar_entries(&self, q: &str) -> Vec<(String, String, &'static str)> {
        let mut out: Vec<(String, String, &'static str)> = vec![];
        let mut seen = std::collections::HashSet::new();
        let show_skills = self.popup_category == 0 || self.popup_category == 1;
        let show_mcp = self.popup_category == 0 || self.popup_category == 2;
        if show_skills {
            for s in crate::bundled_skills::catalog() {
                if seen.insert(s.slug.to_string())
                    && (q.is_empty()
                        || s.slug.to_lowercase().contains(q)
                        || s.description.to_lowercase().contains(q)
                        || s.category.to_lowercase().contains(q))
                {
                    out.push((s.slug.to_string(), s.description.to_string(), "Skill"));
                }
            }
            for s in crate::config::skills() {
                if seen.insert(s.name.clone())
                    && (q.is_empty()
                        || s.name.to_lowercase().contains(q)
                        || s.description.to_lowercase().contains(q))
                {
                    out.push((s.name, s.description, "Skill"));
                }
            }
        }
        if show_mcp {
            for m in crate::view_extensions::configured_server_names(self) {
                if seen.insert(m.clone()) && (q.is_empty() || m.to_lowercase().contains(q)) {
                    out.push((m, tr("Connected MCP server"), "MCP"));
                }
            }
        }
        out
    }

    fn popup_footer(&self, with_categories: bool, t: Theme) -> gpui::Div {
        let hint = if with_categories {
            "↑↓ Select   ←→ Categories   Enter / Tab Add   Esc Close"
        } else {
            "↑↓ Select   Enter / Tab Add   Esc Close"
        };
        div()
            .mt(px(4.))
            .pt(px(6.))
            .pb(px(2.))
            .px(px(10.))
            .flex()
            .items_center()
            .text_size(px(11.))
            .text_color(t.faint)
            .child(hint)
    }

    fn handle_composer_popup_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !matches!(key, "up" | "down" | "left" | "right" | "enter" | "tab" | "escape") {
            return false;
        }
        let text = self.input.read(cx).text().to_string();
        let mode = if let Some(q) = text.strip_prefix('/').filter(|q| !q.contains(' ')) {
            Some(('s', q.to_lowercase()))
        } else if let Some((before, q)) = text.rsplit_once('@')
            && (before.is_empty() || before.ends_with(' ') || before.ends_with('\n'))
            && !q.contains(' ')
        {
            Some(('m', q.to_lowercase()))
        } else if let Some((before, q)) = text.rsplit_once('$')
            && (before.is_empty() || before.ends_with(' ') || before.ends_with('\n'))
            && !q.contains(' ')
        {
            Some(('d', q.to_lowercase()))
        } else {
            None
        };
        let Some((kind, q)) = mode else {
            return false;
        };

        let count = match kind {
            's' => self.slash_entries(&q).len(),
            'm' => self.mention_entries(&q).len(),
            'd' => self.dollar_entries(&q).len(),
            _ => 0,
        };
        if count == 0 && !(kind == 'd' && matches!(key, "left" | "right" | "escape")) {
            return false;
        }

        match key {
            "escape" => {
                let trigger = match kind {
                    's' => '/',
                    'm' => '@',
                    _ => '$',
                };
                if let Some(idx) = text.rfind(trigger) {
                    let next = text[..idx].to_string();
                    self.input.update(cx, |i, cx| i.set_text(next, cx));
                }
                self.popup_index = 0;
                cx.notify();
                true
            }
            "up" if count > 0 => {
                self.popup_index = if self.popup_index == 0 { count - 1 } else { self.popup_index - 1 };
                cx.notify();
                true
            }
            "down" if count > 0 => {
                self.popup_index = (self.popup_index + 1) % count;
                cx.notify();
                true
            }
            "left" if kind == 'd' => {
                self.popup_category = if self.popup_category == 0 { 2 } else { self.popup_category - 1 };
                self.popup_index = 0;
                cx.notify();
                true
            }
            "right" if kind == 'd' => {
                self.popup_category = (self.popup_category + 1) % 3;
                self.popup_index = 0;
                cx.notify();
                true
            }
            "tab" | "enter" if count > 0 => {
                let idx = self.popup_index.min(count - 1);
                match kind {
                    's' => {
                        let list = self.slash_entries(&q);
                        if let Some((name, _, is_engine, _)) = list.get(idx) {
                            self.run_command(name, *is_engine, window, cx);
                        }
                    }
                    'm' => {
                        let list = self.mention_entries(&q);
                        if let Some((pick, _)) = list.get(idx) {
                            self.pick_mention(pick.clone(), window, cx);
                        }
                    }
                    'd' => {
                        let list = self.dollar_entries(&q);
                        if let Some((name, _, _)) = list.get(idx) {
                            self.pick_dollar(name.clone(), window, cx);
                        }
                    }
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }

    fn mention_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let text = self.input.read(cx).text().to_string();
        let at = text.rfind('@')?;
        if at > 0 && !text[..at].ends_with(' ') && !text[..at].ends_with('\n') {
            return None;
        }
        let q = text[at + 1..].to_lowercase();
        if q.contains(' ') {
            return None;
        }
        let picks = self.mention_entries(&q);
        if picks.is_empty() {
            return None;
        }
        let sel_idx = self.popup_index.min(picks.len() - 1);
        let rows = picks.into_iter().enumerate().map(|(i, (name, server))| {
            let pick = name.clone();
            let active = i == sel_idx;
            let (ic, label, dim) = if server {
                ("plug", name.clone(), String::new())
            } else {
                let trimmed = name.trim_end_matches('/');
                let (dir, base) = match trimmed.rsplit_once('/') {
                    Some((d, b)) => (format!("{d}/"), b.to_string()),
                    None => (String::new(), trimmed.to_string()),
                };
                (if name.ends_with('/') { "folder" } else { "file" }, base, dir)
            };
            div()
                .id(SharedString::from(format!("mention-{i}")))
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .when(active, |d| d.bg(t.selected))
                .hover(|s| s.bg(t.hover))
                .child(icon(ic, 13., if active { t.text } else { t.muted }))
                .child(div().flex_none().text_size(px(12.5)).text_color(t.text).child(label))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(t.faint).child(dim))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_mention(pick.clone(), window, cx)))
                .into_any_element()
        });
        Some(
            deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                "mention-in",
                div()
                    .id("mention")
                    .mb(px(8.))
                    .w(px(440.))
                    .p(px(5.))
                    .rounded(px(14.))
                    .bg(t.menu)
                    .occlude()
                    .child(div().id("mention-list").max_h(px(280.)).overflow_y_scroll().children(rows))
                    .child(self.popup_footer(false, t)),
                8.,
            )))
            .priority(1)
            .into_any_element(),
        )
    }

    fn dollar_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let text = self.input.read(cx).text().to_string();
        let pos = text.rfind('$')?;
        if pos > 0 && !text[..pos].ends_with(' ') && !text[..pos].ends_with('\n') {
            return None;
        }
        let q = text[pos + 1..].to_lowercase();
        if q.contains(' ') {
            return None;
        }
        let entries = self.dollar_entries(&q);
        let sel_idx = self.popup_index.min(entries.len().saturating_sub(1));
        let tabs = [("All", 0usize), ("Skills", 1), ("MCP", 2)];
        let header = div()
            .px(px(6.))
            .pt(px(2.))
            .pb(px(6.))
            .mb(px(2.))
            .flex()
            .items_center()
            .gap(px(4.))
            .children(tabs.into_iter().map(|(label, idx)| {
                let on = self.popup_category == idx;
                div()
                    .id(("dollar-cat", idx))
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .when(on, |d| d.bg(t.selected).text_color(t.text).font_weight(gpui::FontWeight::MEDIUM))
                    .when(!on, |d| d.text_color(t.muted).hover(|s| s.bg(t.hover).text_color(t.text)))
                    .child(tr(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.popup_category = idx;
                        this.popup_index = 0;
                        cx.notify();
                    }))
            }));

        let list_el: AnyElement = if entries.is_empty() {
            div()
                .px(px(12.))
                .py(px(14.))
                .text_size(px(12.5))
                .text_color(t.faint)
                .child(tr("No matching skills or MCP servers"))
                .into_any_element()
        } else {
            let rows = entries.into_iter().enumerate().map(|(i, (name, desc, kind))| {
                let active = i == sel_idx;
                let pick = name.clone();
                let ic = if kind == "MCP" { "plug" } else { "ext-skills" };
                div()
                    .id(SharedString::from(format!("dollar-{i}")))
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(t.selected))
                    .hover(|s| s.bg(t.hover))
                    .child(icon(ic, 13.5, if active { t.accent } else { t.muted }))
                    .child(div().flex_none().max_w(px(155.)).truncate().font_family("Geist").text_size(px(12.5)).text_color(t.text).child(format!("${name}")))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(t.muted).child(desc))
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(5.))
                            .bg(t.hover)
                            .text_size(px(10.5))
                            .text_color(t.faint)
                            .child(kind),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_dollar(pick.clone(), window, cx)))
                    .into_any_element()
            });
            div().id("dollar-list").max_h(px(260.)).overflow_y_scroll().children(rows).into_any_element()
        };

        Some(
            deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                "dollar-in",
                div()
                    .id("dollar")
                    .mb(px(8.))
                    .w(px(460.))
                    .p(px(5.))
                    .rounded(px(14.))
                    .bg(t.menu)
                    .occlude()
                    .child(header)
                    .child(list_el)
                    .child(self.popup_footer(true, t)),
                8.,
            )))
            .priority(1)
            .into_any_element(),
        )
    }

    fn slash_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let text = self.input.read(cx).text().to_string();
        let q = text.strip_prefix('/')?;
        if q.contains(' ') {
            return None;
        }
        let q = q.to_lowercase();
        let entries = self.slash_entries(&q);
        if entries.is_empty() {
            return None;
        }
        let sel_idx = self.popup_index.min(entries.len() - 1);
        let rows: Vec<AnyElement> = entries
            .into_iter()
            .enumerate()
            .map(|(i, (name, desc, is_engine, beta))| {
                let n = name.clone();
                let active = i == sel_idx;
                div()
                    .id(SharedString::from(format!("slash-{name}-{is_engine}")))
                    .h(px(34.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(t.selected))
                    .hover(|s| s.bg(t.hover))
                    .child(
                        div()
                            .w(px(116.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().truncate().font_family("Geist").text_size(px(12.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(format!("/{name}")))
                            .when(beta, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(5.))
                                        .bg(t.accent.opacity(0.14))
                                        .text_size(px(10.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(t.accent)
                                        .child("Beta"),
                                )
                            }),
                    )
                    .child(div().flex_1().truncate().text_size(px(12.5)).text_color(t.muted).child(desc))
                    .on_click(cx.listener(move |this, _, window, cx| this.run_command(&n, is_engine, window, cx)))
                    .into_any_element()
            })
            .collect();
        Some(
            deferred(
                anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                    "slash-in",
                    div()
                        .id("slash")
                        .mb(px(8.))
                        .w(px(460.))
                        .p(px(5.))
                        .rounded(px(14.))
                        .bg(t.menu)
                        .occlude()
                        .child(div().id("slash-list").max_h(px(280.)).overflow_y_scroll().children(rows))
                        .child(self.popup_footer(false, t)),
                    8.,
                )),
            )
            .priority(1)
            .into_any_element(),
        )
    }

    fn render_progress(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let s = self.session()?;
        if !s.running || s.plan.is_empty() || s.plan.iter().all(|e| e.status == "completed") {
            return None;
        }
        let done = s.plan.iter().filter(|e| e.status == "completed").count();
        let current = s.plan.iter().find(|e| e.status == "in_progress").or_else(|| s.plan.iter().find(|e| e.status != "completed")).map(|e| e.content.clone()).unwrap_or_default();
        let open = self.plan_open;
        let list = open.then(|| {
            div().flex().flex_col().gap(px(3.)).px(px(16.)).pb(px(8.)).children(s.plan.iter().map(|e| {
                let (mark, color) = match e.status.as_str() {
                    "completed" => ("check", t.faint),
                    "in_progress" => ("chevron-right", t.text),
                    _ => ("circle", t.muted),
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(color)
                    .child(icon(mark, 12., color))
                    .child(div().min_w_0().truncate().when(e.status == "completed", |d| d.line_through()).child(e.content.clone()))
            }))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .children(list)
                .child(
                    div()
                        .id("prog-bar")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(16.))
                        .pb(px(8.))
                        .cursor_pointer()
                        .child(spinner("prog-spin", 13., t.muted))
                        .child(div().flex_none().text_size(px(12.5)).text_color(t.faint).child(crate::tf!("{done} of {total}", done = done + 1, total = s.plan.len())))
                        .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(t.soft).child(current))
                        .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.plan_open = !this.plan_open;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    fn project_suggestions(&self) -> Vec<(String,String)> {
        let cwd=self.active_cwd();
        let project=self.projects.iter().find(|p|p.path==cwd);
        let name=project.map(|p|p.name.clone()).unwrap_or_else(||self.project_name());
        let mut ideas=Vec::new();
        let changes = self.git_changes.iter().filter(|_| self.git_cwd == cwd);
        let ios = changes.clone().any(|f| f.path.starts_with("ios/") || f.path.ends_with(".swift"));
        let mut files = changes.filter(|f| {
            let path=f.path.as_str();
            !f.status.contains('D') && !path.contains(['\n','\r','`']) &&
            !path.split('/').any(|part|part.starts_with('.') || matches!(part,"xcuserdata"|"node_modules"|"dist"|"target"|"vendor"|"Pods"|"build"|"DerivedData")) &&
            matches!(path.rsplit('.').next(),Some("swift"|"kt"|"tsx"|"ts"|"jsx"|"js"|"rs"|"zig"|"py"|"css"|"vue"|"dart"|"go"|"html"|"rb"|"java"|"svelte")) &&
            !path.contains(".generated.") && !path.contains(".min.") && !crate::memory::contains_secret(path)
        }).collect::<Vec<_>>();
        files.sort_by_key(|f|std::cmp::Reverse(f.adds+f.dels));
        for f in files.into_iter().take(2) {
            let file=f.path.rsplit('/').next().unwrap_or_default();
            let stem=file.split('.').next().unwrap_or_default();
            if stem.chars().count()>36 {continue;}
            let topic=stem.to_lowercase();
            let (title,check)=if topic.contains("login") || topic.contains("auth") {
                ("Try signing in with an expired session","Check what happens after a session expires mid-request. Verify that retrying does not loop or lose the current screen.")
            } else if topic.contains("cart") || topic.contains("checkout") {
                ("Try a double tap at checkout","Test rapid repeated taps and a slow response locally. Check for duplicate submissions without placing real orders.")
            } else if topic.contains("search") {
                ("Check what happens when you clear a search","Simulate a slow query followed by clearing the field. Check that stale results cannot reappear.")
            } else if topic.contains("test") {
                ("Run the changed tests in","Run only the affected tests. Explain any failure and give me the smallest reproducible case.")
            } else if file.ends_with(".css") || file.ends_with(".tsx") || topic.contains("view") || topic.contains("screen") {
                ("Try a narrow screen with","Check the updated UI with long labels and larger text. Show the first clipped or overlapping control and a minimal fix.")
            } else {
                ("Find a regression in","Read the diff and its closest caller. Check a boundary case affected by the change and report only reproducible problems.")
            };
            let label=if title.ends_with(" in") || title.ends_with(" with") {format!("{title} {file}")} else {title.to_string()};
            if !ideas.iter().any(|(l,_)|l==&label) {
                ideas.push((label,format!("Review the local changes in `{}`. {check}",f.path)));
            }
        }
        if self.git_cwd == cwd {
            for (label, prompt) in &self.project_hints {
                if !ideas.iter().any(|(l, _)| l == label) {
                    ideas.push((label.clone(), prompt.clone()));
                }
            }
        }
        if let Some(project)=project {
            let recent=project.threads.iter().filter(|th|!self.archived.contains(&th.id))
                .take(10).map(|th|th.title.to_lowercase()).collect::<Vec<_>>();
            let mobile=ios || recent.iter().any(|t| t.split(|c:char| !c.is_alphanumeric()).any(|w| matches!(w,"ios"|"iphone"|"xcode")));
            if mobile {
                for (label,task) in [
                    ("Try the first launch on a small iPhone","Use a local simulator to check the first screen with large text and the keyboard open. Report clipped actions and include a screenshot if available."),
                    ("See what happens when the app goes offline","Trace the first network request on iOS. Simulate a timeout in a local test and check that retry restores the screen without duplicate data."),
                    ("Check the iOS build before opening Xcode","Identify the shared scheme and run a local simulator build without signing. Explain the first actionable error with its file and line."),
                ] { ideas.push((label.to_string(),format!("In {name}, {task}"))); }
            }
            let themes=[
                (["token","cost","budget","usage"],"Measure the cost of a small task","Use a mock provider to count calls, input size and retries on a small edit. Show where we send redundant context."),
                (["animat","motion","shimmer","scroll"],"Check animation smoothness","Trace the busiest animation in this project. Look for a redraw that continues after the view closes and verify a fix."),
                (["queue","crew","agent","thread"],"Test a handoff between tasks","Trace what happens when a follow-up arrives during a run. Check for duplicate execution or messages lost on cancellation."),
                (["deploy","release","build","install"],"Rehearse a release locally","Use the existing packaging scripts to check versioning and required files. Stop before publishing or installing."),
                (["sidebar","composer","layout","settings"],"Check layout at small widths","Review the main navigation and input at the smallest supported size. Find a clipped control and verify a fix."),
                (["memory","lag","slow","performance"],"Check idle resource use","Identify recurring work after a task finishes and measure its impact before suggesting changes."),
            ];
            let mut matches=themes.into_iter().map(|(terms,label,task)|{
                let score=recent.iter().enumerate().filter(|(_,t)|terms.iter().any(|w|t.contains(w))).map(|(i,_)|10-i).sum::<usize>();
                (score,label,task)
            }).filter(|(score,_,_)|*score>0).collect::<Vec<_>>();
            matches.sort_by_key(|(score,_,_)|std::cmp::Reverse(*score));
            for (_,label,task) in matches.into_iter().take(2){
                ideas.push((label.to_string(),format!("In {name}: {task}")));
            }
        }
        let role=crate::db::pref("profile_role").filter(|_|crate::memory::enabled()).unwrap_or_default();
        let tasks=match role.as_str(){
            Some("designer")=>[("Polish the first screen","Review spacing, typography and keyboard focus in the first screen. Propose one specific improvement."),("Check small windows","Find where controls clip in a narrow window and fix the highest-impact issue.")],
            Some("researcher")=>[("Check the evidence","Compare the main claims in the docs to the implementation and cite the relevant files."),("Trace a result","Explain how an input becomes an output, with links to the relevant code.")],
            Some("founder")=>[("Improve the first run","Identify a barrier to completing the first task and suggest a concrete change."),("Prepare a release note","Summarize the latest user-visible changes from the commit history in plain language.")],
            _=>[("Find what delays the first screen","Trace startup from the entry point. Identify one avoidable file read or slow operation."),("Turn a recent bug fix into a regression test","Inspect a recently changed function and add one focused regression test for an uncovered edge case.")],
        };
        for (label,detail) in tasks {ideas.push((format!("{label} in {name}"),format!("In {name}: {detail}")));}
        ideas.push((format!("Try setting up {name} from the README"),"Compare the README setup steps to the build files. Flag stale commands with replacements.".into()));
        for (label,detail) in [
            ("Map a typical user journey","Follow the most common task from entry point to saved result. Note the files involved and one likely failure point."),
            ("Find expensive background work","Locate polling, uncached reads or repeated network requests. Quantify the most likely source of idle overhead."),
            ("Plan a safe release","List the shortest build and smoke checks for this project based on the existing scripts."),
            ("Improve error recovery","Trace the most common failing action and suggest a recovery message that tells the user what to do."),
            ("Explain the last three commits","Summarize the three most recent commits and identify which user flows they affected."),
            ("Find a quick accessibility fix","Check visible labels, keyboard focus and contrast on the main screen. Fix one issue and verify it."),
        ] {ideas.push((format!("{label} · {name}"),format!("In {name}: {detail}")));}
        let start=self.idea_offset%ideas.len();
        ideas.rotate_left(start);
        ideas.truncate(3);
        ideas
    }

    fn branch_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.git_branch.as_ref()?.clone();
        let t = *Theme::get(cx);
        let open = self.menu.as_deref() == Some("branch");
        let draft_name = self.branch_input.read(cx).text().trim().to_string();
        let can_create = !draft_name.is_empty();
        let status_msg = self.git_status_msg.clone();

        let menu = if open {
            let mut rows: Vec<AnyElement> = Vec::new();
            let mut listed = self.git_branches.clone();
            if !listed.iter().any(|b| b == &current) {
                listed.insert(0, current.clone());
            }
            for branch in listed {
                let is_cur = branch == current;
                let b_click = branch.clone();
                rows.push(
                    div()
                        .id(SharedString::from(format!("br-{branch}")))
                        .h(px(28.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover))
                        .child(icon("branch", 12., if is_cur { t.accent } else { t.muted }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(if is_cur { t.text } else { t.soft })
                                .child(branch),
                        )
                        .when(is_cur, |d| d.child(icon("check", 12., t.accent)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.checkout_branch(b_click.clone(), cx);
                        }))
                        .into_any_element(),
                );
            }
            let panel = div()
                .w(px(276.))
                .flex()
                .flex_col()
                .rounded(px(16.))
                .bg(t.menu)
                .occlude()
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.menu = None;
                        this.pending_composer_focus = true;
                        cx.notify();
                    }
                }))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.pending_composer_focus = true;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("branch-list")
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .p(px(5.))
                        .children(rows),
                )
                .child(div().h(px(1.)).bg(t.hover).mx(px(8.)))
                .child(
                    div()
                        .p(px(8.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(4.))
                                .text_size(px(11.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(t.faint)
                                .child(tr("New vouy/ branch")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .flex()
                                        .items_center()
                                        .rounded_full()
                                        .bg(t.field)
                                        .child(self.branch_input.clone()),
                                )
                                .child(
                                    div()
                                        .id("branch-create-btn")
                                        .h(px(28.))
                                        .px(px(11.))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .bg(if can_create { t.accent } else { t.selected })
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if can_create { t.on_accent } else { t.faint })
                                        .when(can_create, |d| d.cursor_pointer().hover(|s| s.opacity(0.88)))
                                        .child(tr("Create"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let raw = this.branch_input.read(cx).text().to_string();
                                            if !raw.trim().is_empty() {
                                                this.create_vouy_branch(raw, cx);
                                            }
                                        })),
                                ),
                        )
                        .when_some(status_msg.clone(), |d, msg| {
                            d.child(
                                div()
                                    .px(px(4.))
                                    .text_size(px(11.5))
                                    .text_color(t.danger)
                                    .child(msg),
                            )
                        }),
                );
            Some(
                deferred(
                    anchored()
                        .anchor(Anchor::BottomRight)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .pb(px(35.))
                                .child(crate::ui::appear("pop-branch", panel, 4.)),
                        ),
                )
                .priority(1)
                .into_any_element(),
            )
        } else {
            None
        };

        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .when(!open, |d| {
                    d.when_some(status_msg, |d, msg| {
                        d.child(
                            div()
                                .id("branch-status-err")
                                .max_w(px(220.))
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(t.danger)
                                .cursor_pointer()
                                .child(msg)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.git_status_msg = None;
                                    cx.notify();
                                })),
                        )
                    })
                })
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("chip-branch")
                                .h(px(26.))
                                .px(px(8.))
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(5.))
                                .rounded_full()
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(if open { t.text } else { t.muted })
                                .when(open, |d| d.bg(t.hover))
                                .hover(|s| s.bg(t.hover).text_color(t.text))
                                .child(icon("branch", 12.5, if open { t.text } else { t.muted }))
                                .child(div().max_w(px(160.)).truncate().child(current))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let opening = this.menu.as_deref() != Some("branch");
                                    this.menu = opening.then(|| "branch".to_string());
                                    if opening {
                                        this.git_status_msg = None;
                                        this.branch_input.update(cx, |i, cx| i.clear(cx));
                                        window.focus(&gpui::Focusable::focus_handle(this.branch_input.read(cx), cx), cx);
                                    } else {
                                        this.pending_composer_focus = true;
                                    }
                                    cx.notify();
                                })),
                        )
                        .children(menu),
                )
                .into_any_element(),
        )
    }

    fn render_composer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let empty = self.input.read(cx).is_empty();
        let has_attachments = !self.attachments.is_empty();
        let running = self.session().is_some_and(|s| s.running);
        let send_on = !empty || has_attachments || running;
        let has_tags = !self.composer_tags.is_empty();
        let compact = crate::config::compact_composer()
            && !has_attachments && !has_tags && self.input.read(cx).fits_compact_row();
        let slash = self.slash_menu(cx).or_else(|| self.mention_menu(cx)).or_else(|| self.dollar_menu(cx));
        let tag_pills: Vec<AnyElement> = self
            .composer_tags
            .iter()
            .enumerate()
            .map(|(i, tag)| {
                let tag_rm = tag.clone();
                let is_skill = tag.starts_with('$');
                div()
                    .id(("ctag", i))
                    .h(px(24.))
                    .pl(px(8.))
                    .pr(px(5.))
                    .rounded_full()
                    .bg(if is_skill { t.hover } else { t.accent.opacity(0.13) })
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .font_family("Geist Mono")
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(if is_skill { t.text } else { t.accent })
                    .child(tag.clone())
                    .child(
                        div()
                            .id(("rm-ctag", i))
                            .size(px(15.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(t.hover))
                            .child(icon("close", 9., if is_skill { t.muted } else { t.accent }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.composer_tags.retain(|x| x != &tag_rm);
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let progress = self.render_progress(cx);
        let is_img = |p: &str| {
            std::path::Path::new(p)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"))
        };
        let extra_att = self.attachments.len().saturating_sub(4);
        let mut files: Vec<AnyElement> = self
            .attachments
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, p)| {
                let path = p.clone();
                let media_kind = crate::media_viewer::kind_of(std::path::Path::new(p));
                if is_img(p) || media_kind.is_some() {
                    let video = media_kind == Some(crate::media_viewer::Kind::Video);
                    let file = std::path::PathBuf::from(p);
                    let shown = if video { Self::video_poster(&file, cx) } else { Some(file.clone()) };
                    let preview = vec![crate::media_viewer::Attachment { path: file.clone(), kind: media_kind.unwrap_or(crate::media_viewer::Kind::Image) }];
                    div()
                        .id(("att-img", i))
                        .group(SharedString::from(format!("att-g-{i}")))
                        .relative()
                        .size(px(44.))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .bg(if video { gpui::hsla(0., 0., 0.1, 1.) } else { t.hover })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.open_media(preview.clone(), 0, cx)))
                        .children(shown.map(|s| gpui::img(s).size_full().object_fit(gpui::ObjectFit::Cover)))
                        .when(video, |d| d.child(div().absolute().inset_0().flex().items_center().justify_center().child(icon("play", 14., gpui::white()))))
                        .child(
                            div()
                                .id(("rm-att", i))
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(gpui::hsla(0., 0., 0., 0.65))
                                .cursor_pointer()
                                .invisible()
                                .group_hover(SharedString::from(format!("att-g-{i}")), |s| s.visible())
                                .child(icon("close", 9., gpui::white()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.attachments.retain(|a| a != &path);
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(px(8.))
                        .bg(t.hover)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(12.))
                        .text_color(t.soft)
                        .child(icon("paperclip", 12., t.faint))
                        .child(base(p))
                        .child(icon_button(("rm-att", i), "close", 10., cx, cx.listener(move |this, _, _, cx| {
                            this.attachments.retain(|a| a != &path);
                            cx.notify();
                        })).size(px(16.)).rounded(px(5.)))
                        .into_any_element()
                }
            })
            .collect();
        if extra_att > 0 {
            files.push(
                div()
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(8.))
                    .bg(t.selected)
                    .flex()
                    .items_center()
                    .font_family("Geist Mono")
                    .text_size(px(12.))
                    .text_color(t.soft)
                    .child(format!("+{extra_att}"))
                    .into_any_element(),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(progress)
            .when_some(self.dictation.error.clone(), |d, message| d.child(
                div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(t.muted)
                    .when(message.starts_with("On-device speech recognition unavailable") && crate::i18n::code() != "en", |row| {
                        row.child(crate::ui::button("dictate-english", "English".to_string(), false, cx)
                            .on_click(cx.listener(|app, _, window, cx| { window.focus(&app.input.focus_handle(cx), cx); app.toggle_dictation("en", cx) })))
                    })
                    .child(message)
                    .child(icon_button("dismiss-dictation", "close", 12., cx, cx.listener(|app, _, _, cx| {
                        app.dictation.error = None;
                        cx.notify();
                    })))))
            .children(self.session().and_then(|s| s.queue.front().map(|(text, _)| {
                div().flex().items_center().gap(px(8.)).px(px(10.)).text_size(px(12.)).text_color(t.muted)
                    .child(icon("clock", 12., t.muted))
                    .child(div().flex_1().truncate().child(text.clone()))
                    .child(pending_count(s.queue.len()))
                    .child(icon_button("clear-queue", "close", 14., cx, cx.listener(|this, _, _, cx| {
                        if let Some(s) = this.active.as_ref().and_then(|id| this.sessions.get_mut(id)) { s.queue.pop_front(); }
                        cx.notify();
                    })))
            })))
            .when(self.dictation.active, |d| {
                let levels = self.dictation.levels.clone();
                d.child(div().id("voice-composer").track_focus(&self.input.focus_handle(cx))
                    .on_key_down(cx.listener(|app, event: &gpui::KeyDownEvent, _, cx| {
                        let key = event.keystroke.key.as_str();
                        if matches!(key, "enter" | "escape") {
                            cx.stop_propagation();
                            if key == "escape" { app.finish_dictation(true, cx); } else { app.accept_dictation(cx); }
                        }
                    }))
                    .w_full().h(px(46.)).px(px(9.)).rounded_full().bg(t.composer)
                    .flex().items_center().gap(px(8.))
                    .child(icon_button("discard-voice", "close", 16., cx, cx.listener(|app, _, _, cx| app.finish_dictation(true, cx))).rounded_full())
                    .child(div().flex_1().min_w_0().h(px(26.)).child(gpui::canvas(|_,_,_| (), move |bounds, _, window, _| {
                        let width = f32::from(bounds.size.width);
                        let count = ((width / 4.).floor() as usize).clamp(1, levels.len());
                        let pitch = width / count as f32;
                        for (idx,level) in levels[levels.len()-count..].iter().enumerate() {
                            let h = px(3. + *level as f32);
                            let x = bounds.left() + px((idx as f32 + 0.5) * pitch - 1.);
                            let y = bounds.center().y - h * 0.5;
                            window.paint_quad(gpui::fill(gpui::Bounds::new(gpui::point(x,y),gpui::size(px(2.),h)),t.soft).corner_radii(px(1.)));
                        }
                    }).size_full()))
                    .child(div().id("accept-voice").size(px(30.)).rounded_full().flex().items_center().justify_center()
                        .cursor_pointer().bg(t.accent).child(icon("send", 16., t.on_accent))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.accept_dictation(cx);
                            window.focus(&app.input.focus_handle(cx), cx);
                        }))))
            })
            .when(!self.dictation.active, |d| d.child(
                div()
                    .id("composer")
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.input.focus_handle(cx), cx);
                    }))
                    .key_context("Picker")
                    .on_action(cx.listener(|this, _: &crate::ui::text_input::PickUp, window, cx| if !this.handle_composer_popup_key("up", window, cx) { cx.propagate() }))
                    .on_action(cx.listener(|this, _: &crate::ui::text_input::PickDown, window, cx| if !this.handle_composer_popup_key("down", window, cx) { cx.propagate() }))
                    .on_action(cx.listener(|this, _: &crate::ui::text_input::PickLeft, window, cx| if !this.handle_composer_popup_key("left", window, cx) { cx.propagate() }))
                    .on_action(cx.listener(|this, _: &crate::ui::text_input::PickRight, window, cx| if !this.handle_composer_popup_key("right", window, cx) { cx.propagate() }))
                    .on_action(cx.listener(|this, _: &crate::ui::text_input::PickEnter, window, cx| if !this.handle_composer_popup_key("enter", window, cx) { cx.propagate() }))
                    .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                        if this.handle_composer_popup_key(&ev.keystroke.key, window, cx) || this.focus_undo(ev, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .pl(px(15.))
                    .pr(px(10.))
                    .pt(px(if compact { 8. } else { 12. }))
                    .pb(px(if compact { 8. } else { 7. }))
                    .rounded(px(24.))
                    .bg(t.composer)
                    .children(slash)
                    .when(!tag_pills.is_empty(), |d| d.child(div().flex().items_center().flex_wrap().gap(px(6.)).children(tag_pills)))
                    .when(!files.is_empty(), |d| d.child(div().flex().items_center().flex_wrap().gap(px(8.)).children(files)))
                    .when(!compact, |d| d.child(div().w_full().min_w_0().pr(px(6.)).min_h(px(22.)).child(self.input.clone())))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .ml(px(-8.))
                            .child(icon_button("attach", "plus", 17., cx, cx.listener(|this, _, _, cx| this.pick_files(cx))))
                            .when(compact, |d| d.child(div().flex_1().min_w_0().child(self.input.clone())))
                            .when(!compact, |d| d.children(self.config_chip("mode", cx)).child(spacer()))
                            .children(self.model_selector(cx).or_else(|| {
                                (self.needs_provider || !crate::config::has_connected_provider()).then(|| {
                                    div()
                                        .id("connect-provider-pill")
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(9.))
                                        .bg(t.hover)
                                        .hover(|s| s.bg(t.selected))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .text_size(px(12.5))
                                        .text_color(t.text)
                                        .child(icon("plug", 13., t.accent))
                                        .child(tr("Connect a provider"))
                                        .on_click(cx.listener(|this, _, _, cx| this.show_settings(Section::Providers, cx)))
                                        .into_any_element()
                                })
                            }))
                            .children(self.context_usage(cx))
                            .when(cfg!(any(windows, target_os = "linux")) || crate::preview::supported(), |d| {
                                d.child(icon_button("dictate", "mic", 17., cx, cx.listener(|app, _, window, cx| {
                                    window.focus(&app.input.focus_handle(cx), cx);
                                    app.toggle_dictation(crate::i18n::code(), cx);
                                })).rounded_full())
                            })
                            .child(
                                div()
                                    .id("send")
                                    .ml(px(6.))
                                    .size(px(30.))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(if send_on { t.accent } else { t.selected })
                                    .when(send_on, |d| d.cursor_pointer().hover(|s| s.opacity(0.88)))
                                    .child(if running && empty && !has_attachments {
                                        div().size(px(11.)).rounded(px(3.)).bg(t.on_accent).into_any_element()
                                    } else {
                                        icon("send", 16., if send_on { t.on_accent } else { t.faint }).into_any_element()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let text = this.input.read(cx).text().to_string();
                                        if text.trim().is_empty() && this.attachments.is_empty() {
                                            if this.session().is_some_and(|s| s.running) {
                                                this.cancel(cx);
                                            }
                                        } else {
                                            this.send(text, cx);
                                        }
                                    })),
                            ),
                    ),
            ))
            .when(self.is_empty_thread(), |d| {
                let open_inst = self.menu.as_deref() == Some("instance");
                let active_inst = crate::remote_server::active_instance();
                let in_worktree = active_inst.is_none() && self.worktree.on(&self.cwd);
                let inst_label = active_inst.as_ref().map(|i| i.name.clone()).unwrap_or_else(|| tr(if in_worktree { "New worktree" } else { "Local" }));
                let inst_menu = if open_inst {
                    let mut items: Vec<AnyElement> = vec![
                        menu_item("inst-local", tr("Local"), active_inst.is_none() && !in_worktree, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = crate::remote_server::set_active_instance(None);
                                this.worktree.picked = false;
                                this.menu = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                        self.worktree_menu_item(cx),
                    ];
                    for inst in crate::remote_server::instances() {
                        let id = inst.id.clone();
                        let on = active_inst.as_ref().is_some_and(|a| a.id == inst.id);
                        items.push(
                            menu_item(SharedString::from(format!("inst-{}", inst.id)), inst.name.clone(), on, cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = crate::remote_server::set_active_instance(Some(&id));
                                    this.worktree.picked = false;
                                    this.menu = None;
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    items.push(
                        menu_item("inst-manage", tr("Remote server & tunnels…"), false, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.menu = None;
                                this.show_settings(Section::General, cx);
                            }))
                            .into_any_element(),
                    );
                    Some(self.popover("instance", items, cx))
                } else {
                    None
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(self.project_chip(cx))
                                .child(
                                    div()
                                        .relative()
                                        .child(chip("chip-instance", inst_label, open_inst, cx).on_click(cx.listener(|this, _, _, cx| {
                                            this.menu = if this.menu.as_deref() == Some("instance") { None } else { Some("instance".into()) };
                                            cx.notify();
                                        })))
                                        .children(inst_menu),
                                ),
                        )
                        .children(self.worktree_hint(cx))
                        .child(spacer())
                        .children(self.branch_chip(cx)),
                )
            })
    }

    pub(crate) fn render_dither_backdrop(&mut self, width:f32, height:f32, radii:(gpui::Pixels,gpui::Pixels), cx: &Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let dark = t.canvas.l < 0.5;
        let origin=self.sky_origin.clone();
        let cols=((width+128.)/8.4).ceil().clamp(1.,360.) as usize;
        let h=height*0.90+64.;
        let rows=(h/18.).ceil().clamp(1.,70.) as usize;
        let mut solid = t.canvas;
        solid.a = 1.0;
        let mut clear = t.canvas;
        clear.a = 0.0;
        let elapsed = if self.pixel_active { self.wave_clock.elapsed().as_secs_f64() } else { 0. };
        let interactive = self.sky_hover.is_some_and(|p|p.2.elapsed().as_secs_f32()<0.7)
            || self.sky_wave.is_some_and(|p|p.2.elapsed().as_secs_f32()<1.2);
        let tick = (elapsed * if interactive { 20. } else { 3. }) as usize;
        let cycle = ((elapsed % 9.) as f32 / 9.).rem_euclid(1.);
        let idle_tick = (elapsed * 3.) as i32;
        let phase = (idle_tick % 27) as f32 * std::f32::consts::TAU / 27.;
        let position = cycle * WAVE_STEPS as f32;
        let step = position.floor() as usize % WAVE_STEPS;
        let swell = position.fract();
        let outgoing = (1. - swell) / (1. - swell * if dark {0.64} else {0.39});
        if self.pixel_active {
            static WARM: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
            WARM[dark as usize].call_once(|| {
                cx.background_executor().spawn(async move {
                    for offset in 2..WAVE_STEPS {
                        horizon(dark, (step + offset) % WAVE_STEPS);
                    }
                }).detach();
            });
        }
        let glyphs=b" =+xX0S8#@";
        let key=(cols,rows,tick,idle_tick * 2 + interactive as i32);
        if self.glyph_cache.key != key {
        self.glyph_cache.key=key;
        self.glyph_cache.rows=(0..(rows*64).div_ceil(100)).map(|row|{
            let v=(row as f32+0.5)/rows as f32;
            let (_,opacity)=sky(0.,v);
            let opacity=opacity * (0.25+0.75*smooth((v-0.065)/0.11));
            let line=(0..cols).map(|col|{
                let u=(col as f32+0.5)/cols as f32;
                let (value,fade)=sky(2.*u-1.,v + wave(2.*u-1.,v,phase));
                let hash=|seed:usize| {
                    let z=((row*997+col*3719) as u32).wrapping_add((seed as u32).wrapping_mul(773)).wrapping_mul(2654435761);
                    let z=(z^(z>>16)).wrapping_mul(0x7feb352d);
                    ((z^(z>>16))%1000) as f32/1000.
                };
                if v*h-32. < 20. {return ' ';}
                if hash(0)>0.78*fade.sqrt()*smooth((0.53+0.10*(2.*u-1.).powi(2)-v)/0.23){return ' ';}
                let distance=|(a,b,_):(f32,f32,std::time::Instant)| ((u*(width+128.)-64.-a).hypot(v*h-32.-b))/h;
                let hover=self.sky_hover.is_some_and(|p|distance(p)<0.1*(1.-p.2.elapsed().as_secs_f32()/0.7));
                let wave=self.sky_wave.is_some_and(|p|{let age=p.2.elapsed().as_secs_f32();age<1.2 && (distance(p)-age*0.75).abs()<0.075});
                let index=if self.pixel_active && (hover||wave) {1+(hash(tick)*9.) as usize}
                    else {((value*10.+hash(2)*2.4+hash(3)*0.65-1.).round() as usize).min(9)};
                glyphs[index] as char
            }).collect::<String>();
            (SharedString::from(line),opacity)
        }).collect();
        }
        let lines=self.glyph_cache.rows.iter().enumerate().map(|(row,(line,opacity))|
            div().absolute().top(gpui::relative(row as f32/rows as f32)).left_0()
                .opacity(*opacity*if dark {0.39}else{0.24}).child(line.clone()));
        let scene=div().id("pixel-landscape").absolute().top_0().left_0().right_0()
            .h(gpui::relative(0.90)).overflow_hidden()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|app,e: &gpui::MouseDownEvent,_,_| {
                let pos=e.position-app.sky_origin.get();
                app.sky_wave=Some((pos.x.into(),pos.y.into(),std::time::Instant::now()));
            }))
            .on_mouse_move(cx.listener(|app,e: &gpui::MouseMoveEvent,_,_| {
                let pos=e.position-app.sky_origin.get();
                app.sky_hover=Some((pos.x.into(),pos.y.into(),std::time::Instant::now()));
            }))
            .child(gpui::img(horizon(dark,step)).opacity(outgoing).absolute().inset_0().size_full().rounded_tl(radii.0).rounded_tr(radii.1).object_fit(gpui::ObjectFit::Fill))
            .child(gpui::img(horizon(dark,(step+1)%WAVE_STEPS)).absolute().inset_0().size_full().rounded_tl(radii.0).rounded_tr(radii.1).object_fit(gpui::ObjectFit::Fill).opacity(swell))
            .child(div().absolute().left(px(-64.)).right(px(-64.)).top(px(-32.)).bottom(px(-32.))
                .child(div().absolute().inset_0().font_family("Geist Mono").text_size(px(14.)).line_height(px(18.))
                    .whitespace_nowrap().text_color(gpui::rgb(if dark {0xd6f4ff}else{0x14389c})).children(lines)))
            .child(div().absolute().inset_0().child(gpui::canvas(move |bounds,_,_|origin.set(bounds.origin),|_,_,_,_|{}).size_full()))
            .child(div().absolute().top_0().left_0().right_0().h(px(92.)).rounded_tl(radii.0).rounded_tr(radii.1).bg(gpui::linear_gradient(180.,
                gpui::linear_color_stop(solid.opacity(if dark {0.48} else {0.24}),0.),gpui::linear_color_stop(clear,1.))))
            .child(div().absolute().bottom_0().left_0().right_0().h(gpui::relative(0.29)).bg(gpui::linear_gradient(0., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))));
        if cx.reduce_motion() || crate::config::reduced_motion_enabled() {
            scene.into_any_element()
        } else {
            let veil = div().rounded_tl(radii.0).rounded_tr(radii.1).absolute().inset_0()
                .with_animation(("sky-in",self.backdrop_idx),gpui::Animation::new(std::time::Duration::from_millis(950)),
                    move |d,p| {
                        let edge = 1. - 1.4 * smooth(p);
                        d.opacity(1.-smooth((p-0.62)/0.38)).bg(gpui::linear_gradient(180.,
                            gpui::linear_color_stop(solid,edge.max(0.)),
                            gpui::linear_color_stop(clear,(edge+0.4).clamp(0.01,1.))))
                    });
            scene.child(veil).into_any_element()
        }
    }

    fn render_welcome(&mut self, available: f32, height:f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let short=height<620.;
        div()
            .id("welcome-scroll")
            .overflow_y_scroll()
            .min_h_0()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .px(px(28.))
            .when(!short && !self.projects.is_empty(), |d| d.pt(px(66.)))
            .when(self.projects.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(460.)).my_auto().flex_none()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.))
                        .when(!short, |d| d.child(crate::sprite::sprite("home-vouy", "vouy-wave", 250.).once_then("vouy-idle")))
                        .child(div().text_center().text_size(px(44.)).line_height(px(56.)).child(greeting_type(tr("What shall we make?"), t.text)))
                        .child(
                            div().pt(px(18.)).w_full().flex().gap(px(10.)).children([
                                ("np-open", "folder-open", "Open project", "Work on code you have"),
                                ("np-new", "folder-add", "New project", "Start from an empty folder"),
                            ].map(|(id, glyph, title, sub)| {
                                div()
                                    .id(id)
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(16.))
                                    .flex()
                                    .flex_col()
                                    .rounded(px(20.))
                                    .bg(t.composer)
                                    .shadow_lg()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.menu))
                                    .child(icon(glyph, 24., t.text))
                                    .child(div().pt(px(14.)).truncate().text_size(px(14.5)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(t.text).child(tr(title)))
                                    .child(div().pt(px(2.)).truncate().text_size(px(12.5)).text_color(t.muted).child(tr(sub)))
                                    .on_click(cx.listener(move |this, _, _, cx| if id == "np-open" { this.pick_folder(cx) } else { this.create_project(cx) }))
                            })),
                        ),
                )
            })
            .when(!self.projects.is_empty(), |d| d.child({
                let title = tr("What shall we work on?");
                let show_title=crate::theme::show_task_title();
                let role=crate::db::pref("profile_role").filter(|_|crate::memory::enabled()).unwrap_or_default();
                let role_line=match role.as_str() {
                    Some("designer")=>"What should we design today?",
                    Some("founder")=>"What should we ship today?",
                    Some("researcher")=>"What should we explore today?",
                    _=>"What should we build today?",
                };
                let personal = if self.backdrop_idx % 4 == 0 && crate::theme::use_account_name() && crate::memory::enabled() {
                    std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok()
                        .filter(|n| (2..=16).contains(&n.chars().count()) && n.chars().all(char::is_alphabetic)
                            && !matches!(n.as_str(),"root"|"admin"|"user"|"test"))
                        .map(|n| { let mut c=n.chars(); format!("What’s next, {}{}?",c.next().unwrap().to_uppercase(),c.as_str()) })
                } else { None };
                let line=if crate::i18n::code()=="en" {
                    personal.unwrap_or_else(|| {
                        let project=self.projects.iter().find(|p|p.path==self.cwd).map(|p|p.name.clone()).unwrap_or_default();
                        let named=crate::memory::enabled() && !project.is_empty() && project.chars().count()<=22
                            && !matches!(project.to_lowercase().as_str(),"project"|"untitled"|"dynamic") && !project.contains(['/', '\\', '\n']) && !crate::memory::contains_secret(&project)
                            && dirs::home_dir().is_none_or(|home|home!=std::path::Path::new(&self.cwd));
                        match self.backdrop_idx % 10 {
                            0 | 5 => role_line.into(),
                            1 | 6 if named => format!("What’s next for {project}?"),
                            1 | 6 => "Where should we start?".into(),
                            2 | 7 => "What needs a closer look?".into(),
                            3 | 8 if named => format!("Back to {project}?"),
                            3 | 8 => "What’s on your mind?".into(),
                            _ => "What can we make better?".into(),
                        }
                    })
                } else { title.clone() };
                let suggestions = self.project_suggestions();
                let hero_color = if t.canvas.l < 0.5 { gpui::white() } else { gpui::black() };
                let size = if short || available < 500. { 29. } else if line.chars().count() > 29 { 33. } else { 38. };
                let hero = div().flex_1().min_w_0().pb(px(if short {0.} else {10.})).when(short, |d| d.text_center()).text_size(px(size)).line_height(px(size + 12.))
                    .child(greeting_type(line.clone(), hero_color));
                div()
                    .w_full()
                    .max_w(px(WIDTH - 56.)).my_auto()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(if short {7.} else {13.}))
                    // Vouy sits on the edge of the message box, beside the question.
                    .child(div().flex().items_end().px(px(if short {0.} else {12.})).gap(px(12.))
                        .when(show_title, |d| d.child(hero))
                        .when(!show_title, |d| d.child(spacer()))
                        .when(!short, |d| d.child(crate::sprite::sprite("home-vouy", "vouy-wave", 150.).once_then("vouy-idle").mb(px(-38.)))))
                    .child(self.render_composer(cx))
                    .when(!suggestions.is_empty(), |d| {
                        d.child(div().flex().flex_col().gap(px(2.)).px(px(4.))
                            .child(div().flex().items_center().justify_between().px(px(12.)).text_size(px(12.)).text_color(t.faint)
                                .child(spacer())
                                .child(div().id("more-ideas").cursor_pointer().hover(|s|s.text_color(t.text)).py(px(4.)).child(tr("More ideas"))
                                    .on_click(cx.listener(move |app,_,_,cx|{app.idea_offset=app.idea_offset.wrapping_add(3);cx.notify();}))))
                            .children(suggestions.into_iter().enumerate().map(|(i, (s,text))| {
                            div()
                                .id(("greet-sugg", i))
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(10.))
                                .cursor_pointer()
                                .text_size(px(13.5))
                                .text_color(t.muted)
                                .hover(|st| st.bg(t.hover).text_color(t.text))
                                .flex().items_center().gap(px(12.))
                                .child(icon(idea_icon(&s),16.,t.soft))
                                .child(div().flex_1().min_w_0().truncate().child(s))
                                .child(icon("suggest-up",14.,t.faint))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let text = text.clone();
                                    this.input.update(cx, |i, cx| i.set_text(text, cx));
                                    window.focus(&gpui::Focusable::focus_handle(this.input.read(cx),cx),cx);
                                    cx.notify();
                                }))
                        })))
                    })
            }))
    }
}

impl Render for VouyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        if self.dictation.active && (self.settings_open || self.attention_open || self.crew.open || self.tides.open || self.glide.open || self.onboarding.is_some()) {
            self.finish_dictation(false, cx);
        }
        self.pixel_active = window.is_window_active() && !cx.reduce_motion() && !crate::config::reduced_motion_enabled()
            && (self.onboarding.is_some()
                || (!self.settings_open && !self.attention_open && !self.tides.open && !self.crew.open && !self.glide.open
                    && self.menu.is_none() && self.media_viewer.is_none() && crate::theme::dither_backdrop() && crate::theme::idle_pixel()
                    // In a chat the sky moves only while Vouy works, so an idle chat costs nothing.
                    && (self.is_empty_thread() || self.session().is_some_and(|s| s.running))));
        if !self.pixel_active {
            self.sky_tick = None;
        } else if self.sky_tick.is_none() {
            let touched = self.sky_hover.is_some_and(|p| p.2.elapsed().as_secs_f32() < 0.7) || self.sky_wave.is_some_and(|p| p.2.elapsed().as_secs_f32() < 1.2);
            let gap = std::time::Duration::from_millis(if touched { 50 } else { 90 });
            self.sky_tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(gap).await;
                let _ = this.update(cx, |app, cx| {
                    app.sky_tick = None;
                    cx.notify();
                });
            }));
        }
        let preview_visible = self.onboarding.is_none()
            && !self.settings_open
            && !self.attention_open
            && self.right_panel
            && self.right_tab == crate::app::RightTab::Browser
            && !self.preview_loaded.is_empty()
            && self.menu.is_none()
            && !self.tides.open
            && !self.crew.open
            && !self.glide.open
            && self.media_viewer.is_none()
            && !self.extras.covers();
        if !preview_visible {
            self.sync_preview(window, None, false);
        }
        if self.onboarding.is_some() {
            return self.render_onboarding(window, cx).into_any_element();
        }
        let secondary_input_active = self.searching
            || self.extras.focused(window, cx)
            || self.memory_ui.focused(window, cx)
            || (self.right_panel && self.studio.focused(window, cx))
            || self.renaming.is_some()
            || (self.session().is_some_and(|s| s.permission.is_some())
                && self.answer_input.focus_handle(cx).is_focused(window))
            || (self.right_panel
                && (self.file_search.focus_handle(cx).is_focused(window)
                    || self.preview_url.focus_handle(cx).is_focused(window)
                    || self.folio_edit_input.focus_handle(cx).is_focused(window)));
        // A page that hides the composer also hides what had the keyboard, and
        // with it every shortcut.
        let page = self.settings_open || self.attention_open || self.tides.open || self.crew.open || self.glide.open;
        if page && !self.extras.covers() && (self.input.focus_handle(cx).is_focused(window) || self.extras.had_focus(window, cx)) {
            window.focus(&self.root_focus, cx);
        } else if !page && self.root_focus.is_focused(window) {
            self.pending_composer_focus = true;
        }
        if self.pending_composer_focus
            && !self.settings_open
            && !self.attention_open
            && !self.tides.open
            && !self.crew.open
            && !self.glide.open
            && self.menu.is_none()
            && !secondary_input_active
        {
            self.pending_composer_focus = false;
            window.focus(&self.input.focus_handle(cx), cx);
        }
        let width = self.sidebar_width();
        let right_width = self.right_panel_width();
        if self.sidebar_anim.is_some() || self.right_anim.is_some() {
            window.request_animation_frame();
        }
        let empty = self.is_empty_thread();
        let err = self.engine_error.clone();
        let main: AnyElement = if self.settings_open {
            self.render_settings(cx)
        } else if self.attention_open {
            self.attention.clone().into_any_element()
        } else if self.tides.open {
            self.render_tides(cx)
        } else if self.crew.open {
            self.render_crew(f32::from(window.viewport_size().width) - width.unwrap_or_default() - right_width.unwrap_or_default(), f32::from(window.viewport_size().height) - 52., window, cx)
        } else if self.glide.open {
            self.render_glide(cx)
        } else if empty {
            let welcome = self.render_welcome(f32::from(window.viewport_size().width) - width.unwrap_or_default() - right_width.unwrap_or_default() - 64., window.viewport_size().height.into(),cx).into_any_element();
            if cx.reduce_motion() || crate::config::reduced_motion_enabled() {
                welcome.into_any_element()
            } else {
                div().flex().flex_col().flex_1().min_h_0().child(welcome)
                    .with_animation(("welcome-in", self.backdrop_idx as usize),gpui::Animation::new(std::time::Duration::from_millis(290)).with_easing(gpui::ease_out_quint()),
                        |d,p|d.opacity(0.4+0.6*p).relative().top(px(8.*(1.-p)))).into_any_element()
            }
        } else {
            let mut clear = t.canvas;
            clear.a = 0.;
            let fade = |angle| gpui::linear_gradient(angle, gpui::linear_color_stop(t.canvas, 0.), gpui::linear_color_stop(clear, 1.));
            div().relative().flex_1().min_h_0().flex().flex_col()
                .child(self.render_transcript(cx))
                .when(!crate::theme::dither_backdrop(), |d| d.child(div().absolute().top_0().left_0().right_0().h(px(22.)).bg(fade(180.))))
                .child(div().absolute().bottom_0().left_0().right_0().h(px(32.)).bg(fade(0.)))
                .when(above_latest(self.scroll.max_offset().y, self.scroll.offset().y), |d| {
                    d.child(div().absolute().bottom(px(2.)).left_0().right_0().flex().justify_center()
                        .child(div().id("jump-to-latest").group("jump-to-latest").size(px(32.))
                            .flex().items_center().justify_center().cursor_pointer().block_mouse_except_scroll()
                            .child(icon("arrow-down", 19., t.soft).group_hover("jump-to-latest", |s| s.text_color(t.text)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.scroll.set_offset(-this.scroll.max_offset());
                                this.scroll.scroll_to_bottom();
                                cx.notify();
                            }))))
                })
                .into_any_element()
        };
        let hide_crew_sb = self.crew.open && self.crew.bots.is_empty();
        let sidebar = width.filter(|_| !hide_crew_sb).map(|w| div().w(px(w)).h_full().flex_none().overflow_hidden().child(self.render_sidebar(window, cx)));
        let right_sidebar = right_width.filter(|_| !self.settings_open).map(|w| {
            div()
                .relative()
                .w(px(w))
                .h_full()
                .flex_none()
                .overflow_hidden()
                .child(self.render_right_sidebar(window, cx))
                .child(
                    div()
                        .id("right-resize")
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(5.))
                        .h_full()
                        .cursor_col_resize()
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                            this.right_resizing = true;
                            cx.notify();
                        })),
                )
        });
        let media_viewer = self.render_media_viewer(window, cx);
        let win_w = f32::from(window.viewport_size().width);
        let rounded = crate::theme::rounded_canvas();
        let see_through = crate::theme::blur();
        let linux = cfg!(target_os = "linux");
        let round_window = (linux || cfg!(windows)) && !window.is_maximized() && !window.is_fullscreen();
        let outer = if round_window { px(14.) } else { px(0.) };
        let framed = rounded || see_through || round_window;
        let radius = if !rounded && !see_through { px(0.) } else if linux || cfg!(windows) { px(24.) } else { px(18.) };
        let native = cfg!(windows) || (cfg!(target_os = "macos") && !window.is_fullscreen());
        let left = if (linux || native) && sidebar.is_none() { outer } else { radius };
        let right = if (linux || native) && right_sidebar.is_none() { outer } else { radius };
        if linux {
            window.set_client_corner_radii(gpui::Corners::all(outer));
        }
        div()
            .track_focus(&self.root_focus)
            .size_full()
            .flex()
            .when(round_window, |d| d.rounded(outer).overflow_hidden())
            .when(!see_through, |d|d.bg(t.sidebar))
            .when(see_through, |d| d.bg(gpui::linear_gradient(180.,
                gpui::linear_color_stop(t.sidebar.opacity(0.92),0.),
                gpui::linear_color_stop(t.sidebar,1.))))
            .text_color(t.text)
            .font(gpui::Font {
                fallbacks: Some(crate::assets::emoji_fallbacks()),
                ..gpui::font("Geist")
            })
            .when(self.right_resizing, |d| {
                let max_right = (win_w - 260.).clamp(760., 1600.);
                d.on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                    this.right_width = (win_w - f32::from(e.position.x)).clamp(300., max_right);
                    cx.notify();
                }))
                .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.right_resizing = false;
                    cx.notify();
                }))
                .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.right_resizing = false;
                    cx.notify();
                }))
            })
            .map(|d| self.extras_actions(d, cx))
            .on_action(cx.listener(|this, _: &NewThread, _, cx| this.new_thread(cx)))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &GoForward, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.show_settings(this.prefs.section, cx)))
            .on_action(cx.listener(|this, _: &SearchThreads, window, cx| this.start_search(window, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, _, cx| this.pick_folder(cx)))
            .on_action(cx.listener(|this, _: &StopTask, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &FocusComposer, window, cx| {
                this.settings_open = false;
                window.focus(&gpui::Focusable::focus_handle(this.input.read(cx), cx), cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowShortcuts, _, cx| {
                this.shortcuts_open = !this.shortcuts_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleRightPanel, _, cx| this.toggle_right_panel(cx)))
            .children(sidebar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .when(!framed, |d| d.h_full())
                    .when(framed, |d| d.rounded_l(left).rounded_r(right).overflow_hidden())
                    .flex()
                    .flex_col()
                    .bg(t.canvas)
                    .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(t.hover))
                    .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                        for path in paths.paths() {
                            if !path.is_file() { continue; }
                            let p = path.display().to_string();
                            let files = if this.crew.open { &mut this.crew.attachments } else { &mut this.attachments };
                            if !files.contains(&p) { files.push(p); }
                        }
                        this.pending_composer_focus = true;
                        window.refresh();
                        cx.notify();
                    }))
                    .when_some(crate::theme::bg_image(), |d, path| {
                        let mut veil = t.canvas;
                        veil.a = 0.78;
                        d.child(gpui::img(path).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover).when(framed, |img| img.rounded_l(left).rounded_r(right)))
                            .child(div().absolute().top_0().left_0().size_full().bg(veil).when(framed, |d| d.rounded_l(left).rounded_r(right)))
                    })
                    .when(!self.settings_open && !self.attention_open && !self.tides.open && !self.glide.open && crate::theme::dither_backdrop(), |d| {
                        let sky = self.render_dither_backdrop(win_w - width.unwrap_or_default() - right_width.unwrap_or_default(), window.viewport_size().height.into(), (left,right), cx);
                        if empty && !self.crew.open {
                            return d.child(sky);
                        }
                        // Quieter behind a conversation, and gone where the text is densest.
                        let veil = gpui::linear_gradient(180., gpui::linear_color_stop(t.canvas.opacity(if self.crew.open { 0.30 } else { 0.52 }), 0.), gpui::linear_color_stop(t.canvas.opacity(0.97), 0.62));
                        d.child(sky).child(div().absolute().top_0().left_0().size_full().bg(veil).when(framed, |d| d.rounded_l(left).rounded_r(right)))
                    })
                    .child(self.render_topbar(cx))
                    .children(self.render_find(cx))
                    .child(main)
                    .when(!empty && !self.settings_open && !self.attention_open && !self.tides.open && !self.crew.open && !self.glide.open, |d| {
                        d.child(
                            div()
                                .w_full()
                                .pt(px(10.))
                                .pb(px(14.))
                                .child(div().w_full().max_w(px(WIDTH)).mx_auto().px(px(28.)).child(self.render_composer(cx))),
                        )
                    })
                    .children(err.map(|e| {
                        if self.err_timer.as_deref() != Some(e.as_str()) {
                            self.err_timer = Some(e.clone());
                            let shown = e.clone();
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(std::time::Duration::from_secs(8)).await;
                                let _ = this.update(cx, |app, cx| {
                                    if app.engine_error.as_deref() == Some(shown.as_str()) {
                                        app.engine_error = None;
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }
                        div().absolute().top(px(56.)).left_0().right_0().flex().justify_center().child(crate::ui::appear(
                            SharedString::from(format!("err-{e}")),
                            div()
                                .id("engine-error")
                                .max_w(px(520.))
                                .px(px(14.))
                                .py(px(9.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .rounded(px(12.))
                                .bg(t.menu)
                                .cursor_pointer()
                                .text_size(px(12.5))
                                .text_color(t.soft)
                                .child(icon("alert", 13., t.danger))
                                .child(div().flex_1().min_w_0().child(tr(&e)))
                                .child(icon("close", 11., t.faint))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.engine_error = None;
                                    cx.notify();
                                })),
                            -6.,
                        ))
                    })),
            )
            .children(right_sidebar)
            .children(self.shortcuts_open.then(|| self.render_shortcuts(cx)))
            .when(!cfg!(target_os = "macos") && self.media_viewer.is_none(), |d| d.child(div().absolute().top(px(13.)).right(px(12.)).child(self.window_controls(window, cx))))
            .children(self.render_extras(cx))
            .children(media_viewer)
            .into_any_element()
    }
}

impl VouyApp {
    fn render_shortcuts(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mac = cfg!(target_os = "macos");
        let m = if mac { "⌘" } else { "Ctrl+" };
        let rows: Vec<(String, &str)> = vec![
            (format!("{m}N"), "New task"),
            (format!("{m}K"), "Search tasks"),
            (format!("{m}L"), "Focus message box"),
            (format!("{m}."), "Stop task"),
            (format!("{m}B"), "Toggle sidebar"),
            (format!("{m}J"), "Toggle side panel"),
            (format!("{m}O"), "Open folder"),
            (format!("{m},"), "Settings"),
            (format!("{m}/"), "Keyboard shortcuts"),
            ("/".into(), "Commands"),
            ("@".into(), "Mention a file or connector"),
        ];
        div()
            .id("shortcuts-scrim")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.35))
            .on_click(cx.listener(|this, _, _, cx| {
                this.shortcuts_open = false;
                cx.notify();
            }))
            .child(crate::ui::appear(
                "shortcuts",
                div()
                    .id("shortcuts")
                    .w(px(360.))
                    .p(px(20.))
                    .rounded(px(18.))
                    .bg(t.menu)
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(div().pb(px(4.)).text_size(px(15.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr("Keyboard shortcuts")))
                    .children(rows.into_iter().map(|(k, label)| {
                        div()
                            .flex()
                            .items_center()
                            .child(div().flex_1().text_size(px(13.)).text_color(t.soft).child(tr(label)))
                            .child(div().font_family("Geist").text_size(px(12.5)).text_color(t.muted).child(k))
                    })),
                8.,
            ))
            .into_any_element()
    }
}

fn short_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.)
    } else {
        n.to_string()
    }
}

fn split_followups(text: &str) -> (String, Vec<String>) {
    let tag = crate::engine::FOLLOWUP_TAG;
    if let Some(pos) = text.rfind(tag) {
        let body = text[..pos].trim_end().to_string();
        let rest = &text[pos + tag.len()..];
        let inner = rest.split("]]").next().unwrap_or(rest);
        let items = inner.split('|').map(|s| s.trim().trim_matches('"').to_string()).filter(|s| !s.is_empty() && s.len() < 80 && !s.eq_ignore_ascii_case("none")).take(3).collect();
        return (body, items);
    }
    let last_line_start = text.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let last = text[last_line_start..].trim_start();
    if !last.is_empty() && tag.starts_with(last) {
        return (text[..last_line_start].trim_end().to_string(), vec![]);
    }
    (text.to_string(), vec![])
}

#[cfg(test)]
mod followup_tests {
    use super::split_followups;

    #[test]
    fn splits_and_hides() {
        let (b, f) = split_followups("Done.\n\n[[followups: Run the tests | Deploy it | Add dark mode]]");
        assert_eq!(b, "Done.");
        assert_eq!(f, vec!["Run the tests", "Deploy it", "Add dark mode"]);
        let (b, f) = split_followups("Working\n[[follo");
        assert_eq!(b, "Working");
        assert!(f.is_empty());
        let (b, _) = split_followups("plain text");
        assert_eq!(b, "plain text");
    }
}

fn inferred_efforts_for_model(id: &str) -> Option<Vec<(String, String)>> {
    let low = id.to_ascii_lowercase();
    let reasoning = [
        "deepseek-reasoner",
        "deepseek-r1",
        "deepseek-chat",
        "claude-3-7",
        "claude-3.7",
        "claude-sonnet-4",
        "claude-opus-4",
        "claude-4",
        "claude-",
        "o1",
        "o3",
        "o4",
        "gpt-5",
        "gemini-2.5",
        "gemini-3",
        "grok-3",
        "qwq",
        "kimi",
    ]
    .iter()
    .any(|needle| low.contains(needle));
    if reasoning {
        Some(crate::ui::effort_slider::standard_choices())
    } else {
        None
    }
}

fn merged_models(options: &[crate::session::Choice], live: &crate::model_catalog::Live, current: &str) -> Vec<crate::session::Choice> {
    let prov_of = |v: &str| v.split_once('/').map(|x| x.0.to_string()).unwrap_or_default();
    let effort_lookup = |full_value: &str, id: &str| -> Option<Vec<(String, String)>> {
        options
            .iter()
            .find(|o| o.value == full_value)
            .and_then(|o| o.efforts.clone())
            .or_else(|| inferred_efforts_for_model(id))
    };
    let mut out: Vec<crate::session::Choice> = vec![];
    let mut seen_prov: Vec<String> = vec![];
    for c in options {
        let prov = prov_of(&c.value);
        if live.offline.contains(&prov) && c.value != current {
            continue;
        }
        if let Some(ids) = live.models.get(&prov) {
            if seen_prov.contains(&prov) {
                continue;
            }
            seen_prov.push(prov.clone());
            let group = c.group.clone();
            let mut ids = ids.clone();
            let cur_id = current.strip_prefix(&format!("{prov}/")).map(str::to_string);
            if let Some(cur) = cur_id.filter(|c| !ids.contains(c)) {
                ids.insert(0, cur);
            }
            out.extend(ids.into_iter().map(|id| {
                let value = format!("{prov}/{id}");
                let efforts = effort_lookup(&value, &id);
                crate::session::Choice { value, name: id, group: group.clone(), efforts }
            }));
            continue;
        }
        out.push(c.clone());
    }
    let mut extra: Vec<(&String, &Vec<String>)> = live.models.iter().filter(|(p, _)| !seen_prov.contains(p) && !options.iter().any(|c| prov_of(&c.value) == **p)).collect();
    extra.sort_by(|a, b| a.0.cmp(b.0));
    for (prov, ids) in extra {
        out.extend(ids.iter().map(|id| {
            let value = format!("{prov}/{id}");
            let efforts = effort_lookup(&value, id);
            crate::session::Choice { value, name: id.clone(), group: Some(prov.clone()), efforts }
        }));
    }
    out
}

#[cfg(test)]
mod activity_tests {
    #[test]
    fn follow_only_at_the_bottom_of_a_scrollable_chat() {
        use gpui::px;
        assert!(!super::above_latest(px(0.), px(15.)));
        assert!(!super::above_latest(px(100.), px(-100.)));
        assert!(!super::above_latest(px(100.), px(-105.)));
        assert!(super::above_latest(px(100.), px(-65.)));
        assert!(super::above_latest(px(100.), px(0.)));
    }

    #[test]
    fn limits_transcript_work_to_recent_turns() {
        let user = || super::Item::User { text: String::new(), mid: None };
        let items = vec![user(), super::Item::Error(String::new()), user(), user()];
        assert_eq!(super::transcript_window(&items, 2), (2, 1));
        assert_eq!(super::transcript_window(&items, 3), (0, 0));
        assert_eq!(super::transcript_window(&items, 12), (0, 0));
    }

    #[test]
    fn desktop_shortcut_has_a_specific_title_and_icon() {
        let call = super::ToolCall {
            id: "1".into(), name: "computer_use".into(), title: "Running".into(), kind: "other".into(),
            status: "completed".into(), input: serde_json::json!({"action": "key", "combo": "ctrl+h"}),
            output: String::new(), diffs: vec![], locations: vec![],
        };
        assert_eq!(super::verb(&call), "Press shortcut · ctrl+h");
        assert_eq!(super::tool_icon(&call), "desktop-action");
        assert!(!super::is_empty_run(&call));
    }
}

pub(crate) fn pending_count(count: usize) -> String {
    if count > 1 { format!("+{}", count - 1) } else { String::new() }
}
