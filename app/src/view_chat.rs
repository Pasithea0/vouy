use gpui::{Anchor, AnimationExt, AnyElement, ClipboardItem, Context, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Window, anchored, deferred, div, prelude::*, px};

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::markdown;
use crate::session::{Item, PlanEntry, ToolCall, diff_lines};
use crate::theme::Theme;
use crate::ui::{chip, icon, icon_button, menu_item, menu_title, shimmer, spacer, spinner};
use crate::view_settings::Section;
use crate::{FocusComposer, GoBack, GoForward, NewThread, OpenFolder, OpenSettings, SearchThreads, ShowShortcuts, StopTask, ToggleRightPanel, ToggleSidebar};

const WIDTH: f32 = 720.;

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
    c.input["request"]["agent"].is_string() || c.input["agent"].is_string() || t.contains("subagent") || t.starts_with("agent") || t.starts_with("task")
}

fn is_explore(c: &ToolCall) -> bool {
    matches!(c.kind.as_str(), "read" | "search")
}

fn verb(c: &ToolCall) -> String {
    if let Some(title) = desktop_title(c) {
        return title;
    }
    let live = c.running() && c.status != "failed";
    if is_agent(c) {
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
    let p = path.trim_end_matches('/');
    if p.contains(' ') || p.contains('*') {
        return p.to_string();
    }
    p.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(p).to_string()
}

fn fmt_secs(s: u64) -> String {
    if s >= 60 { format!("{}m {}s", s / 60, s % 60) } else { format!("{s}s") }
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
const APP_COMMANDS: [(&str, &str); 5] = [("new", "Start a new task"), ("settings", "Open settings"), ("skills", "Manage skills"), ("providers", "Connect a provider"), ("shortcuts", "Keyboard shortcuts")];

const SHOWN_TURNS: usize = 12;

fn thought_preview(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let line = line.trim().trim_matches(['#', '*', '_', '`', '>', ' ']);
        if line.is_empty() {
            return None;
        }
        let mut chars = line.chars();
        let mut preview: String = chars.by_ref().take(96).collect();
        if chars.next().is_some() {
            preview.push('…');
        }
        Some(preview)
    })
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
        let (copy, edit) = (text.to_string(), text.to_string());
        let group = SharedString::from(format!("u-{idx}"));
        div()
            .group(group.clone())
            .flex()
            .flex_col()
            .items_end()
            .child(div().max_w(px(520.)).px(px(14.)).py(px(8.)).rounded(px(20.)).bg(t.bubble).text_size(px(14.)).line_height(px(21.)).font_weight(gpui::FontWeight::NORMAL).text_color(t.text).child(markdown::render(text, &t, 14.)))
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
            .child(markdown::render_reply(text, &t, 14., std::path::Path::new(&self.cwd)))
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

    fn render_thought(&self, idx: usize, text: &str, done: bool, secs: u64, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let key = format!("th-{idx}");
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
                        div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).group_hover(group.clone(), |s| s.text_color(t.soft)).child(if secs > 0 { crate::tf!("Thought for {n}s", n = secs) } else { tr("Thought for a moment") }).into_any_element()
                    } else {
                        shimmer(SharedString::from(format!("shm-{idx}")), tr("Thinking"), 13., cx).into_any_element()
                    })
                    .when(!open, |d| {
                        d.children(thought_preview(body).map(|preview| {
                            div().min_w_0().truncate().text_size(px(13.)).text_color(t.soft).child(format!("· {preview}"))
                        }))
                    })
                    .child(div().flex_none().child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx))),
            )
            .when(open && !body.is_empty(), |d| {
                d.child(crate::ui::appear(
                    SharedString::from(format!("thb-{idx}")),
                    self.rule(cx).min_w_0().child(markdown::render(body, &t, 13.)),
                    4.,
                ))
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
            .child(icon("explore", 14., t.faint))
            .child(match live {
                Some(c) => shimmer(SharedString::from(format!("exs-{key}")), format!("{} {}", verb(c), base(&c.subject())), 13., cx).into_any_element(),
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
        let live = call.running() && !failed;
        let group = SharedString::from(format!("tool-{}", call.id));
        let label = if call.kind == "edit" && !subject.is_empty() { base(&subject) } else if subject.is_empty() { call.diffs.first().map(|d| base(&d.path)).unwrap_or_default() } else { subject.clone() };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(format!("tr-{}", call.id)))
                    .group(group.clone())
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
                        let one_line: String = label
                            .lines()
                            .map(str::trim)
                            .find(|l| !l.is_empty())
                            .unwrap_or("")
                            .chars()
                            .take(72)
                            .collect();
                        d.child(div().min_w_0().truncate().font_family("Geist Mono").text_size(px(12.)).text_color(t.soft).child(one_line))
                    })
                    .when(!live && !failed && call.kind != "edit" && call.diffs.is_empty(), |d| {
                        let line = call.output.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('{') && !l.starts_with('['));
                        match line {
                            Some(l) => {
                                let short: String = l.chars().take(64).collect();
                                d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.faint).child(short))
                            }
                            None => d,
                        }
                    })
                    .when(adds + dels > 0, |d| d.child(div().flex().gap(px(5.)).font_family("Geist Mono").text_size(px(12.)).child(div().text_color(t.good).child(format!("+{adds}"))).child(div().text_color(t.danger).child(format!("-{dels}")))))
                    .when(has_body, |d| d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint).invisible().group_hover(group, |s| s.visible())))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&id, cx))),
            )
            .when(open && has_body, |d| {
                if !lines.is_empty() {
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
            .child(icon(if desktop { "desktop-action" } else { "terminal" }, 14., if live.is_some() { t.text } else if failed { t.danger } else { t.faint }))
            .child(match live {
                Some(c) => shimmer(SharedString::from(format!("rns-{key}")), format!("{} {}", verb(c), c.subject()), 13., cx).into_any_element(),
                None => div().text_size(px(13.)).line_height(px(21.)).text_color(t.muted).group_hover(group.clone(), |s| s.text_color(t.soft)).child(summary).into_any_element(),
            })
            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
        let mut list = self.rule(cx).flex().flex_col().gap(px(4.));
        for c in &calls {
            list = list.child(self.render_tool(c, cx));
        }
        div().flex().flex_col().gap(px(4.)).child(header).when(open, |d| d.child(list)).into_any_element()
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
                            ("user", self.render_user(i, text, cx))
                        }
                        Item::Agent { text, .. } => {
                            let next_user = blocks.get(bi + 1).is_none_or(|nb| matches!(nb, Block::One(j) if matches!(s.items[*j], Item::User { .. })));
                            let end = next_user && !(running && bi + 1 == blocks.len());
                            ("agent", self.render_agent(i, text, end, last_user.clone().filter(|_| bi + 1 == blocks.len()), cx))
                        }
                        Item::Thought { text, done, secs, .. } => ("tool", self.render_thought(i, text, *done, *secs, cx)),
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
        let mut groups: std::collections::HashMap<usize, (usize, usize, u64, usize, bool)> = Default::default();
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
                        let last_agent = (st..bi).rev().find(|k| matches!(&blocks[*k], Block::One(j) if matches!(s.items[*j], Item::Agent { .. })));
                        let end = if live {
                            // During a long live run, cleanly fold completed earlier
                            // steps once there are >3 work blocks so the transcript
                            // never floods or jumbles, while keeping the active
                            // step(s) crisp and visible right below.
                            let keep_tail = 2usize;
                            let fold_end = bi.saturating_sub(keep_tail);
                            if fold_end > st + 1
                                && (st..fold_end).all(|k| match &blocks[k] {
                                    Block::One(j) => !matches!(&s.items[*j], Item::Thought { done: false, .. })
                                        && !matches!(&s.items[*j], Item::Tool(c) if c.running()),
                                    Block::Explore(v) | Block::Runs(v) => v.iter().all(|j| !matches!(&s.items[*j], Item::Tool(c) if c.running())),
                                })
                            {
                                Some(fold_end)
                            } else {
                                None
                            }
                        } else {
                            last_agent.or(Some(bi))
                        };
                        if let Some(end) = end
                            && end > st
                            && (st..end).any(|k| !matches!(&blocks[k], Block::One(j) if matches!(s.items[*j], Item::Agent { .. } | Item::Error(_))))
                        {
                            let secs = s.turn_secs.get(&user_idx).copied().or_else(|| {
                                saved_turns.get_or_insert_with(|| crate::session::saved_turns(&s.id)).get(ord.to_string()).and_then(|v| v.as_u64())
                            }).unwrap_or_else(|| {
                                (st..end).filter_map(|k| if let Block::One(j) = &blocks[k] { if let Item::Thought { secs, .. } = &s.items[*j] { Some(*secs) } else { None } } else { None }).sum()
                            });
                            groups.insert(st, (st, end, secs, user_idx, live));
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
        while bi < blocks.len() {
            if let Some(&(st, end, secs, turn_user_idx, is_live_fold)) = groups.get(&bi) {
                let key = format!("wk-{}-{turn_user_idx}", s.id);
                let open = self.open_tools.contains(&key);
                let k2 = key.clone();
                let step_count = end.saturating_sub(st);
                let live_group = running && (end + 1 == blocks.len() || is_live_fold);
                let label = if is_live_fold {
                    crate::tf!("Completed {n} earlier steps", n = step_count)
                } else if secs > 0 && !live_group {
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
                    .when(live_group && !is_live_fold, |d| {
                        let status = crate::ui::creative_status("Vouy", None, None, step_count);
                        d.child(crate::ui::working_indicator("work-grp", status, cx))
                    })
                    .when(!live_group || is_live_fold, |d| d.child(label))
                    .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(&k2, cx)));
                let el = div().flex().flex_col().child(hdr).when(open, |d| d.child(div().pt(px(8.)).child(self.rule(cx).flex().flex_col().children(inner)))).into_any_element();
                let gap = match prev_kind { "" => 0., "user" => 14., _ => 12. };
                out.push(div().pt(px(gap)).child(crate::ui::appear(SharedString::from(format!("ap-{}-g{turn_user_idx}", s.id)), div().child(el), 6.)).into_any_element());
                prev_kind = "tool";
                bi = end;
                continue;
            }
            let anchor_idx = block_anchor(&blocks[bi]);
            let (kind, el) = self.render_block(s, &blocks, bi, running, &mut last_user, cx);
            let gap = match (prev_kind, kind) {
                ("", _) => 0.,
                (_, "user") => 20.,
                ("user", _) => 14.,
                ("tool", "tool") => 6.,
                ("agent", "tool") | ("tool", "agent") => 12.,
                _ => 10.,
            };
            out.push(div().pt(px(gap)).child(crate::ui::appear(SharedString::from(format!("ap-{}-{anchor_idx}", s.id)), div().child(el), 6.)).into_any_element());
            prev_kind = kind;
            bi += 1;
        }
        let thinking = s.items.iter().any(|i| matches!(i, Item::Thought { done: false, .. }));
        let last_live = thinking || matches!(s.items.last(), Some(Item::Agent { .. }) | Some(Item::Thought { done: false, .. })) || s.items.last().is_some_and(|i| matches!(i, Item::Tool(c) if c.running()));
        let perm = self.render_permission(cx);
        let live_grouped = running && groups.values().any(|&(_, e, _, _, is_fold)| !is_fold && e + 1 == blocks.len());
        let active_tool_hint: Option<(String, String)> = s.items.iter().rev().find_map(|it| {
            if let Item::Tool(c) = it && c.running() && c.status != "failed" {
                Some((c.kind.clone(), c.subject()))
            } else {
                None
            }
        });
        div()
            .id("transcript")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .w_full()
                    .max_w(px(WIDTH))
                    .mx_auto()
                    .px(px(28.))
                    .pt(px(12.))
                    .pb(px(32.))
                    .flex()
                    .flex_col()
                    .children(out)
                    .when(!s.loaded, |d| d.child(crate::ui::working_indicator("load-task", tr("Opening task"), cx)))
                    .when(running && !last_live && !live_grouped && perm.is_none(), |d| {
                        let step_n = s.items.len();
                        let status = crate::ui::creative_status(
                            "Vouy",
                            active_tool_hint.as_ref().map(|(k, subj)| (k.as_str(), subj.as_str())),
                            None,
                            step_n,
                        );
                        d.child(div().pt(px(12.)).child(crate::ui::working_indicator("work-live", status, cx)))
                    })
                    .when_some(s.recovery.clone().filter(|_| running), |d, msg| d.child(crate::ui::appear("recovery", div().pt(px(8.)).flex().items_center().gap(px(8.)).child(icon("alert", 13., t.danger)).child(div().text_size(px(12.5)).text_color(t.danger).child(msg)).child(div().text_size(px(12.5)).text_color(t.faint).child(tr("Press stop to cancel"))), 4.)))
                    .children(perm.map(|p| div().pt(px(16.)).child(p))),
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
            .rounded(px(14.))
            .bg(t.menu)
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(items);
        deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().mb(px(34.)).child(crate::ui::appear(SharedString::from(format!("pop-{id}")), list, 4.)))).priority(1).into_any_element()
    }

    fn context_ring(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        let summary = if used > 0 {
            format!("{} / {}", short_tokens(used), window_label)
        } else {
            window_label.clone()
        };
        Some(
            div()
                .id("ctx-ring")
                .group("ctx-ring")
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
                        .shadow_lg()
                        .text_size(px(11.5))
                        .text_color(t.soft)
                        .invisible()
                        .group_hover("ctx-ring", |s| s.visible())
                        .child(if used > 0 {
                            crate::tf!("{u} of {s} context used ({pct}%)", u = short_tokens(used), s = window_label.clone(), pct = pct)
                        } else {
                            crate::tf!("Context window: {s} tokens", s = window_label.clone())
                        }),
                )
                .child(crate::ui::ring::ring(f, 14., t.line_strong, color))
                .child(div().text_size(px(11.5)).font_family("Geist Mono").text_color(color).child(summary))
                .into_any_element(),
        )
    }

    pub(crate) fn model_selector(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let dark = t.is_dark();
        let model = self.config("model")?.clone();
        let open = self.menu.as_deref() == Some("model");
        let (provider, current_id) = match model.current.split_once('/') {
            Some((p, m)) => (p.to_string(), m.to_string()),
            None => (String::new(), model.current.clone()),
        };
        let raw = model.options.iter().find(|o| o.value == model.current).map(|o| o.name.clone()).unwrap_or(current_id.clone());
        let name = crate::brand::model_name(&raw);
        let effort_opt = self.config("thought_level");
        let current_choice = model.options.iter().find(|o| o.value == model.current);
        let supported_efforts: Vec<(String, String)> = current_choice
            .and_then(|c| model_efforts(c, &model.current, effort_opt))
            .unwrap_or_else(|| {
                effort_opt
                    .map(|e| {
                        e.options
                            .iter()
                            .filter(|o| o.value != "auto" && !o.name.eq_ignore_ascii_case("default"))
                            .map(|o| (o.value.clone(), o.name.clone()))
                            .collect()
                    })
                    .unwrap_or_default()
            });
        let supports_effort = !supported_efforts.is_empty();
        let effort_level = self.effort_level;
        let effort_label = effort_level.label();
        let brand = crate::brand::provider_icon(&provider, &raw);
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
                        .h(px(32.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(t.selected))
                        .hover(|s| s.bg(t.hover))
                        .child(match ic {
                            Some(i) => icon(&crate::brand::icon_path(i), 14., if selected { t.text } else { t.muted }).into_any_element(),
                            None => div().size(px(14.)).into_any_element(),
                        })
                        .child(div().flex_1().truncate().text_size(px(13.)).text_color(if selected { t.text } else { t.soft }).child(crate::brand::model_name(&c.name)))
                        .when(selected, |d| d.child(icon("check", 12., t.accent)))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_model_effort(v2.clone(), None, cx)))
                        .into_any_element(),
                );
            }
            left.push(menu_item("mi-providers", tr("Connect more providers…"), false, cx).on_click(cx.listener(|this, _, _, cx| this.show_settings(Section::Providers, cx))).into_any_element());

            let panel = div()
                .w(px(292.))
                .flex()
                .flex_col()
                .rounded(px(14.))
                .bg(t.menu)
                .border_1()
                .border_color(t.line_strong)
                .shadow_lg()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.hover_model = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("model-col")
                        .max_h(px(296.))
                        .overflow_y_scroll()
                        .p(px(5.))
                        .children(left),
                )
                .when(supports_effort, |d| {
                    d.child(div().h(px(1.)).mx(px(8.)).bg(t.line_strong))
                        .child(div().px(px(2.)).py(px(2.)).child(self.effort_slider.clone()))
                });
            Some(deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().mb(px(34.)).child(crate::ui::appear("pop-model", panel, 4.)))).priority(1).into_any_element())
        } else {
            None
        };
        Some(
            div()
                .relative()
                .child(
                    div()
                        .id("chip-model")
                        .h(px(28.))
                        .pl(px(8.))
                        .pr(px(7.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(if open { t.text } else { t.soft })
                        .when(open, |d| d.bg(t.hover))
                        .hover(|s| s.bg(t.hover).text_color(t.text))
                        .children(brand.map(|b| icon(&crate::brand::icon_path(b), 13., t.muted)))
                        .child(name)
                        .when(supports_effort, |d| {
                            d.child(
                                div()
                                    .when(effort_level.is_ultracode(), |d| {
                                        d.font_weight(FontWeight::SEMIBOLD)
                                            .text_color(crate::ui::effort_slider::lumesec_accent(dark))
                                    })
                                    .when(!effort_level.is_ultracode(), |d| d.text_color(t.faint))
                                    .child(effort_label),
                            )
                        })
                        .child(icon("chevron-down", 11., t.faint))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let opening = this.menu.as_deref() != Some("model");
                            this.menu = opening.then(|| "model".to_string());
                            this.hover_model = None;
                            if opening {
                                this.model_search.update(cx, |i, cx| i.clear(cx));
                                window.focus(&gpui::Focusable::focus_handle(this.model_search.read(cx), cx), cx);
                                this.refresh_catalog(cx);
                            }
                            cx.notify();
                        })),
                )
                .children(menu)
                .into_any_element(),
        )
    }

    fn config_chip(&self, cat: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        let display_name = if !home_str.is_empty() && self.cwd == home_str { tr("Dynamic") } else { self.project_name() };
        if !self.is_empty_thread() {
            return div().h(px(28.)).px(px(9.)).flex().items_center().text_size(px(12.5)).text_color(t.faint).child(display_name).into_any_element();
        }
        let menu = if open {
            let mut items: Vec<AnyElement> = vec![];
            if !home_str.is_empty() {
                let h = home_str.clone();
                items.push(menu_item("pm-dynamic", tr("Dynamic (anywhere)"), self.cwd == home_str, cx).on_click(cx.listener(move |this, _, _, cx| this.new_thread_in(h.clone(), cx))).into_any_element());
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
        match name {
            "new" => self.new_thread(cx),
            "settings" => self.show_settings(Section::General, cx),
            "skills" => self.show_settings(Section::Skills, cx),
            "providers" => self.show_settings(Section::Providers, cx),
            "shortcuts" => self.show_settings(Section::Shortcuts, cx),
            _ => {}
        }
    }

    fn mention_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let text = self.input.read(cx).text().to_string();
        let at = text.rfind('@')?;
        if at > 0 && !text[..at].ends_with(' ') {
            return None;
        }
        let q = text[at + 1..].to_lowercase();
        if q.contains(' ') {
            return None;
        }
        let mut picks: Vec<(String, bool)> = crate::view_extensions::configured_server_names(self).into_iter().filter(|n| n.to_lowercase().contains(&q)).map(|n| (n, true)).take(4).collect();
        let list = self.mention_list();
        let mut scored: Vec<(usize, &String)> = list
            .iter()
            .filter_map(|f| {
                let lf = f.to_lowercase();
                let name = lf.trim_end_matches('/').rsplit('/').next().unwrap_or(&lf).to_string();
                if q.is_empty() {
                    Some((f.matches('/').count() * 10 + f.len(), f))
                } else if name.starts_with(&q) {
                    Some((f.len(), f))
                } else if lf.contains(&q) {
                    Some((1000 + f.len(), f))
                } else {
                    None
                }
            })
            .collect();
        scored.sort();
        picks.extend(scored.into_iter().take(10).map(|(_, f)| (f.clone(), false)));
        if picks.is_empty() {
            return None;
        }
        let rows = picks.into_iter().enumerate().map(|(i, (name, server))| {
            let pick = name.clone();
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
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .child(icon(ic, 13., t.muted))
                .child(div().flex_none().text_size(px(12.5)).text_color(t.text).child(label))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(t.faint).child(dim))
                .on_click(cx.listener(move |this, _, window, cx| this.pick_mention(pick.clone(), window, cx)))
                .into_any_element()
        });
        Some(
            deferred(anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                "mention-in",
                div().id("mention").mb(px(8.)).w(px(420.)).max_h(px(340.)).overflow_y_scroll().p(px(5.)).rounded(px(14.)).bg(t.menu).shadow_lg().occlude().children(rows),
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
        let engine: Vec<(String, String)> = self.session().map(|s| s.commands.clone()).unwrap_or_default();
        let mut rows: Vec<AnyElement> = vec![];
        let add = |name: String, desc: String, is_engine: bool, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>| {
            if !name.to_lowercase().contains(&q) {
                return;
            }
            let n = name.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("slash-{name}-{is_engine}")))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .child(div().w(px(110.)).flex_none().truncate().font_family("Geist Mono").text_size(px(12.5)).text_color(t.text).child(format!("/{name}")))
                    .child(div().flex_1().truncate().text_size(px(12.5)).text_color(t.muted).child(desc))
                    .on_click(cx.listener(move |this, _, window, cx| this.run_command(&n, is_engine, window, cx)))
                    .into_any_element(),
            );
        };
        for (n, d) in engine {
            if APP_COMMANDS.iter().any(|(a, _)| *a == n) {
                continue;
            }
            add(n, d, true, &mut rows, cx);
        }
        for (n, d) in APP_COMMANDS {
            add(n.into(), tr(d), false, &mut rows, cx);
        }
        if rows.is_empty() {
            return None;
        }
        let mut items: Vec<AnyElement> = vec![];
        items.extend(rows);
        Some(
            deferred(
                anchored().anchor(Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                    "slash-in",
                    div()
                        .id("slash")
                        .mb(px(8.))
                        .w(px(420.))
                        .max_h(px(340.))
                        .overflow_y_scroll()
                        .p(px(5.))
                        .rounded(px(14.))
                        .bg(t.menu)
                        .shadow_lg()
                        .occlude()
                        .children(items),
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

    fn render_composer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let empty = self.input.read(cx).is_empty();
        let has_attachments = !self.attachments.is_empty();
        let running = self.session().is_some_and(|s| s.running);
        let send_on = !empty || has_attachments || running;
        let slash = self.slash_menu(cx).or_else(|| self.mention_menu(cx));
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
                if is_img(p) {
                    div()
                        .id(("att-img", i))
                        .group(SharedString::from(format!("att-g-{i}")))
                        .relative()
                        .size(px(44.))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .bg(t.hover)
                        .child(gpui::img(std::path::PathBuf::from(p)).size_full().object_fit(gpui::ObjectFit::Cover))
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
            .child(
                div()
                    .id("composer")
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .pl(px(16.))
                    .pr(px(10.))
                    .pt(px(16.))
                    .pb(px(8.))
                    .rounded(px(22.))
                    .bg(t.composer)
                    .children(slash)
                    .when(!files.is_empty(), |d| d.child(div().flex().items_center().flex_wrap().gap(px(8.)).children(files)))
                    .child(div().pr(px(6.)).min_h(px(22.)).child(self.input.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .ml(px(-8.))
                            .child(icon_button("attach", "plus", 17., cx, cx.listener(|this, _, _, cx| this.pick_files(cx))))
                            .children(self.config_chip("mode", cx))
                            .child(spacer())
                            .children(self.model_selector(cx).or_else(|| {
                                (!crate::config::has_connected_provider()).then(|| {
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
                            .children(self.context_ring(cx))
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
            )
            .when(self.is_empty_thread(), |d| {
                let open_inst = self.menu.as_deref() == Some("instance");
                let active_inst = crate::remote_server::active_instance();
                let inst_label = active_inst.as_ref().map(|i| i.name.clone()).unwrap_or_else(|| tr("Local"));
                let inst_menu = if open_inst {
                    let mut items: Vec<AnyElement> = vec![
                        menu_item("inst-local", tr("Local"), active_inst.is_none(), cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let _ = crate::remote_server::set_active_instance(None);
                                this.menu = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                    ];
                    for inst in crate::remote_server::instances() {
                        let id = inst.id.clone();
                        let on = active_inst.as_ref().is_some_and(|a| a.id == inst.id);
                        items.push(
                            menu_item(SharedString::from(format!("inst-{}", inst.id)), inst.name.clone(), on, cx)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = crate::remote_server::set_active_instance(Some(&id));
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
                        .child(self.project_chip(cx))
                        .child(
                            div()
                                .relative()
                                .child(chip("chip-instance", inst_label, open_inst, cx).on_click(cx.listener(|this, _, _, cx| {
                                    this.menu = if this.menu.as_deref() == Some("instance") { None } else { Some("instance".into()) };
                                    cx.notify();
                                })))
                                .children(inst_menu),
                        )
                        .child(spacer()),
                )
            })
    }

    fn render_dither_backdrop(&self, cx: &Context<Self>) -> AnyElement {
        use gpui::AnimationExt as _;
        let t = *Theme::get(cx);
        let dark = t.canvas.l < 0.5;
        let idx = self.backdrop_idx % 10;
        let path = SharedString::from(format!("backdrop/oil-{idx}-{}.png", if dark { "dark" } else { "light" }));
        let mut solid = t.canvas;
        solid.a = 1.0;
        let mut clear = t.canvas;
        clear.a = 0.0;
        let wave_on = crate::theme::backdrop_shimmer();
        let wave_hi = if dark { gpui::hsla(0., 0., 1., 0.14) } else { gpui::hsla(0., 0., 1., 0.55) };
        let wave_mid = if dark { gpui::hsla(0., 0., 0., 0.35) } else { gpui::hsla(0., 0., 0., 0.08) };
        let wave = wave_on.then(|| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(gpui::relative(0.48))
                .bg(gpui::linear_gradient(
                    118.,
                    gpui::linear_color_stop(clear, 0.0),
                    gpui::linear_color_stop(wave_hi, 0.5),
                ))
                .child(div().size_full().bg(gpui::linear_gradient(
                    118.,
                    gpui::linear_color_stop(wave_mid, 0.55),
                    gpui::linear_color_stop(clear, 1.0),
                )))
                .with_animation(
                    SharedString::from(format!("dither-wave-{idx}")),
                    gpui::Animation::new(std::time::Duration::from_millis(4600)).repeat().with_easing(gpui::linear),
                    |d, p| d.left(gpui::relative(-0.52 + p * 1.56)),
                )
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(gpui::relative(0.56))
            .overflow_hidden()
            .child(gpui::img(path).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover))
            .children(wave)
            .child(div().absolute().top_0().left_0().right_0().h(px(70.)).bg(gpui::linear_gradient(180., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))))
            .child(div().absolute().bottom_0().left_0().right_0().h(px(230.)).bg(gpui::linear_gradient(0., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))))
            .child(div().absolute().bottom_0().left_0().right_0().h(px(120.)).bg(gpui::linear_gradient(0., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))))
            .child(div().absolute().top_0().bottom_0().left_0().w(px(160.)).bg(gpui::linear_gradient(90., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))))
            .child(div().absolute().top_0().bottom_0().right_0().w(px(160.)).bg(gpui::linear_gradient(270., gpui::linear_color_stop(solid, 0.), gpui::linear_color_stop(clear, 1.))))
            .into_any_element()
    }

    fn render_welcome(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(28.))
            .pb(px(90.))
            .when(crate::theme::dither_backdrop(), |d| d.child(self.render_dither_backdrop(cx)))
            .when(self.projects.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(460.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div().h(px(84.)).flex().items_end().pb(px(10.)).child(
                                gpui::svg()
                                    .path("icons/mascot.svg")
                                    .w(px(84.))
                                    .h(px(70.))
                                    .text_color(t.text),
                            ),
                        )
                        .child(div().text_size(px(28.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr("Start with a project")))
                        .child(div().text_center().text_size(px(14.)).text_color(t.muted).child(tr("Vouy works inside a folder. Make a new one or open one you have.")))
                        .child(
                            div()
                                .pt(px(14.))
                                .flex()
                                .gap(px(8.))
                                .child(crate::ui::button("np-open", tr("Open project"), false, cx).on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))))
                                .child(crate::ui::button("np-new", tr("New project"), true, cx).on_click(cx.listener(|this, _, _, cx| this.create_project(cx)))),
                        ),
                )
            })
            .when(!self.projects.is_empty(), |d| d.child({
                self.ensure_greeting(cx);
                let greeting = self.greeting.as_ref().filter(|(c, _)| c == &self.cwd).map(|(_, g)| g.clone());
                const FALLBACKS: [&str; 6] = [
                    "Let's build something",
                    "What are we shipping?",
                    "Ready to create",
                    "Start something new",
                    "Make it real",
                    "Design, code, ship",
                ];
                let title = greeting
                    .as_ref()
                    .map(|g| g.pick(self.backdrop_idx).to_string())
                    .unwrap_or_else(|| tr(FALLBACKS[self.backdrop_idx % FALLBACKS.len()]));
                let suggestions = greeting.map(|g| g.suggestions).unwrap_or_default();
                let hero_color = if t.canvas.l < 0.5 { gpui::white() } else { gpui::black() };
                let hero = div().text_center().font_family("Syne").text_size(px(34.)).line_height(px(40.)).font_weight(gpui::FontWeight::EXTRA_BOLD).text_color(hero_color).child(title);
                div()
                    .w_full()
                    .max_w(px(WIDTH - 56.))
                    .flex()
                    .flex_col()
                    .gap(px(22.))
                    .child(hero)
                    .child(self.render_composer(cx))
                    .when(!suggestions.is_empty(), |d| {
                        d.child(div().flex().flex_col().gap(px(2.)).px(px(4.)).children(suggestions.into_iter().enumerate().map(|(i, s)| {
                            let text = s.clone();
                            div()
                                .id(("greet-sugg", i))
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(10.))
                                .cursor_pointer()
                                .text_size(px(13.5))
                                .text_color(t.muted)
                                .hover(|st| st.bg(t.hover).text_color(t.text))
                                .child(s)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let text = text.clone();
                                    this.input.update(cx, |i, cx| i.set_text(text, cx));
                                    let _ = window;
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
        let preview_visible = self.onboarding.is_none()
            && !self.settings_open
            && self.right_panel
            && self.right_tab == crate::app::RightTab::Browser
            && !self.preview_loaded.is_empty()
            && self.menu.is_none()
            && !self.tides.open
            && !self.crew.open
            && !self.glide.open;
        if !preview_visible {
            self.sync_preview(window, None, false);
        }
        if self.onboarding.is_some() {
            return self.render_onboarding(cx).into_any_element();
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
        } else if self.tides.open {
            self.render_tides(cx)
        } else if self.crew.open {
            self.render_crew(cx)
        } else if self.glide.open {
            self.render_glide(cx)
        } else if empty {
            self.render_welcome(cx).into_any_element()
        } else {
            self.render_transcript(cx)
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
        let win_w = f32::from(window.viewport_size().width);
        let rounded = crate::theme::rounded_canvas();
        let see_through = crate::theme::blur();
        let framed = rounded || see_through;
        let canvas_radius = px(20.);
        let round_window = cfg!(target_os = "linux") && !window.is_maximized() && !window.is_fullscreen();
        if cfg!(target_os = "linux") {
            window.set_client_corner_radii(gpui::Corners::all(if round_window { px(14.) } else { px(0.) }));
        }
        div()
            .size_full()
            .flex()
            .when(round_window, |d| d.rounded(px(14.)).overflow_hidden())
            .bg(t.sidebar)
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
                    .when(framed, |d| d.my(px(5.)).mr(px(5.)).ml(px(3.)).rounded(canvas_radius).overflow_hidden())
                    .flex()
                    .flex_col()
                    .bg(t.canvas)
                    .when_some(crate::theme::bg_image(), |d, path| {
                        let mut veil = t.canvas;
                        veil.a = 0.78;
                        d.child(gpui::img(path).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover).when(framed, |img| img.rounded(canvas_radius)))
                            .child(div().absolute().top_0().left_0().size_full().bg(veil).when(framed, |d| d.rounded(canvas_radius)))
                    })
                    .child(self.render_topbar(cx))
                    .child(main)
                    .when(!empty && !self.settings_open && !self.tides.open && !self.crew.open && !self.glide.open, |d| {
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
                                .shadow_lg()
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
            .when(!cfg!(target_os = "macos"), |d| d.child(div().absolute().top(px(13.)).right(px(12.)).child(self.window_controls(window, cx))))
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
                    .shadow_lg()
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
                            .child(div().font_family("Geist Mono").text_size(px(12.5)).text_color(t.muted).child(k))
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

fn model_efforts(c: &crate::session::Choice, current: &str, effort: Option<&crate::session::ConfigOption>) -> Option<Vec<(String, String)>> {
    if let Some(list) = &c.efforts {
        return Some(list.clone());
    }
    if c.value == current {
        return effort.map(|e| e.options.iter().filter(|o| o.value != "auto").map(|o| (o.value.clone(), o.name.clone())).collect());
    }
    None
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

fn merged_models(options: &[crate::session::Choice], live: &crate::model_catalog::Live, current: &str) -> Vec<crate::session::Choice> {
    let prov_of = |v: &str| v.split_once('/').map(|x| x.0.to_string()).unwrap_or_default();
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
            out.extend(ids.into_iter().map(|id| crate::session::Choice { value: format!("{prov}/{id}"), name: id, group: group.clone(), efforts: None }));
            continue;
        }
        out.push(c.clone());
    }
    let mut extra: Vec<(&String, &Vec<String>)> = live.models.iter().filter(|(p, _)| !seen_prov.contains(p) && !options.iter().any(|c| prov_of(&c.value) == **p)).collect();
    extra.sort_by(|a, b| a.0.cmp(b.0));
    for (prov, ids) in extra {
        out.extend(ids.iter().map(|id| crate::session::Choice { value: format!("{prov}/{id}"), name: id.clone(), group: Some(prov.clone()), efforts: None }));
    }
    out
}

#[cfg(test)]
mod activity_tests {
    #[test]
    fn previews_latest_thought_on_one_short_line() {
        assert_eq!(super::thought_preview("Older thought\n\n**Newest thought**\n"), Some("Newest thought".into()));
        assert_eq!(super::thought_preview("***\n"), None);
        let long = super::thought_preview(&"あ".repeat(100)).unwrap();
        assert_eq!(long.chars().count(), 97);
        assert!(long.ends_with('…'));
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
