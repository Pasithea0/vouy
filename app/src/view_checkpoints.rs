//! "Undo turn": when checkpoints are taken, and the row under each reply.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::app::VouyApp;
use crate::checkpoints::{self as cp, Mode, Outcome, Record, Start, Why};
use crate::i18n::tr;
use crate::session::{Item, Session};
use crate::theme::Theme;
use crate::ui::icon;

/// Longest a message waits for its checkpoint. After that the turn runs without one.
const WAIT: Duration = Duration::from_millis(1500);

enum Slot {
    Waiting,
    Ready(Result<Start, Why>),
    /// The prompt was sent first, so a snapshot taken now could already contain edits.
    Late,
}

struct Open {
    ord: usize,
    prompt: String,
    cwd: PathBuf,
    slot: Arc<Mutex<Slot>>,
    overlapped: bool,
    sent: bool,
}

enum Row {
    Busy,
    Ask { changed: Vec<String>, shared: Vec<String> },
    Note(String),
}

#[derive(Default)]
pub struct Undo {
    open: HashMap<String, Open>,
    records: HashMap<String, BTreeMap<usize, Record>>,
    rows: HashMap<(String, usize), Row>,
    warmed: HashSet<PathBuf>,
    stopped: HashSet<String>,
    /// Record id and undone files in the note sent with the running turn.
    noted: HashMap<String, Vec<(String, Vec<String>)>>,
}

/// Folders that cannot be saved, so every message does not wait to find out again.
fn verdict(cwd: &Path, new: Option<Why>) -> Option<Why> {
    static SEEN: Mutex<BTreeMap<PathBuf, (Why, Instant)>> = Mutex::new(BTreeMap::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(why) = new.filter(|w| *w != Why::Failed) {
        seen.insert(cwd.to_path_buf(), (why, Instant::now()));
    }
    seen.get(cwd).filter(|(_, at)| at.elapsed() < Duration::from_secs(600)).map(|(why, _)| *why)
}

fn user_count(items: &[Item]) -> usize {
    items.iter().filter(|i| matches!(i, Item::User { .. })).count()
}

fn squeeze(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn prompt_key(prompt: &serde_json::Value) -> String {
    let text = prompt.as_array().into_iter().flatten().filter(|p| p["type"] == "text").filter_map(|p| p["text"].as_str()).next_back().unwrap_or_default();
    squeeze(text).chars().take(80).collect()
}

/// Puts the note in front of the prompt. Engine commands such as `/compact` only work alone.
fn with_note(prompt: &serde_json::Value, note: &str) -> Option<serde_json::Value> {
    let mut parts = prompt.as_array()?.clone();
    let command = parts.iter().filter_map(|p| p["text"].as_str()).map(str::trim).find(|t| !t.is_empty()).and_then(|t| t.strip_prefix('/')).is_some_and(|t| !t.split_whitespace().next().unwrap_or_default().contains('/'));
    if command {
        return None;
    }
    parts.insert(0, serde_json::json!({"type": "text", "text": note}));
    Some(parts.into())
}

/// Places saved records on the turns they belong to. A reloaded task can number its messages
/// differently, and undoing the wrong turn is worse than not offering it.
fn align(records: BTreeMap<usize, Record>, users: &[String]) -> BTreeMap<usize, Record> {
    let users: Vec<String> = users.iter().map(|u| squeeze(u)).collect();
    let mut out = BTreeMap::new();
    for (ord, r) in records {
        let fits = |u: &String| u.contains(&r.prompt);
        if users.get(ord).is_some_and(fits) {
            out.insert(ord, r);
        } else if r.prompt.chars().count() >= 8 {
            let mut hits = users.iter().enumerate().filter(|(_, u)| fits(u)).map(|(i, _)| i);
            if let (Some(i), None) = (hits.next(), hits.next()) {
                out.entry(i).or_insert(r);
            }
        }
    }
    out
}

fn edit_paths(items: &[Item]) -> Vec<String> {
    let mut out = vec![];
    for it in items {
        let Item::Tool(c) = it else { continue };
        if c.status == "failed" || !(matches!(c.kind.as_str(), "edit" | "delete" | "move") || !c.diffs.is_empty()) {
            continue;
        }
        out.extend(c.diffs.iter().map(|d| d.path.clone()).chain(c.locations.iter().cloned()).chain([c.subject()]).filter(|p| !p.is_empty() && !p.contains('\n')));
    }
    out.sort();
    out.dedup();
    out
}

fn why_text(why: Why) -> String {
    tr(match why {
        Why::NoGit => "Undo needs Git, which is not installed.",
        Why::Home => "Undo is not available in this folder. Open a project folder to use it.",
        Why::TooLarge => "This folder has too many files to save for Undo.",
        Why::Slow => "Undo was still preparing when this turn started.",
        Why::Failed => "Files could not be saved for Undo.",
    })
}

impl Undo {
    /// Remembers a stop pressed before the prompt was sent.
    pub(crate) fn cancel(&mut self, sid: &str) {
        if self.open.get(sid).is_some_and(|o| !o.sent) {
            self.stopped.insert(sid.to_string());
        }
    }
}

impl VouyApp {
    /// Prepares a project once, so the first message does not wait for it.
    pub(crate) fn checkpoint_warm(&mut self, cwd: &str) {
        let Some(cwd) = cp::canonical(Path::new(cwd)) else { return };
        if self.undo.warmed.insert(cwd.clone()) {
            cp::queue(&cwd.clone(), move || {
                verdict(&cwd, cp::warm(&cp::base(), &cwd).err());
            });
        }
    }

    /// Saves the folder before a turn. The future ends when the prompt may be sent.
    pub(crate) fn checkpoint_begin(&mut self, sid: &str, prompt: &serde_json::Value, cx: &mut Context<Self>) -> impl Future<Output = ()> + use<> {
        let timer = cx.background_executor().timer(WAIT);
        let (tx, rx) = oneshot::channel::<()>();
        let mut slot = Arc::new(Mutex::new(Slot::Waiting));
        if let Some(s) = self.sessions.get(sid)
            && let Some(cwd) = cp::canonical(Path::new(&s.cwd))
        {
            let ord = user_count(&s.items).saturating_sub(1);
            self.undo.stopped.remove(sid);
            if let Some(open) = self.undo.open.get(sid).filter(|o| o.ord == ord) {
                // The same turn again on another model. Its first checkpoint still counts.
                slot = open.slot.clone();
                drop(tx);
            } else {
                let mut overlapped = false;
                let sessions = &self.sessions;
                self.undo.open.retain(|id, _| sessions.get(id).is_some_and(|s| s.running));
                for other in self.undo.open.values_mut().filter(|o| cp::overlaps(&o.cwd, &cwd)) {
                    other.overlapped = true;
                    overlapped = true;
                }
                self.undo.warmed.insert(cwd.clone());
                self.undo.open.insert(sid.to_string(), Open { ord, prompt: prompt_key(prompt), cwd: cwd.clone(), slot: slot.clone(), overlapped, sent: false });
                let slot = slot.clone();
                cp::queue(&cwd.clone(), move || {
                    // Runs to the end even when it is late, so the next turn finds the folder prepared.
                    let start = match verdict(&cwd, None) {
                        Some(why) => Err(why),
                        None => cp::begin(&cp::base(), &cwd, Instant::now() + Duration::from_secs(30)),
                    };
                    verdict(&cwd, start.as_ref().err().copied());
                    let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
                    match *slot {
                        Slot::Waiting => *slot = Slot::Ready(start),
                        _ => drop(start.map(cp::discard)),
                    }
                    let _ = tx.send(());
                });
            }
        }
        async move {
            futures::future::select(rx, Box::pin(timer)).await;
            let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*slot, Slot::Waiting) {
                *slot = Slot::Late;
            }
        }
    }

    pub(crate) fn checkpoint_stopped(&mut self, sid: &str) -> bool {
        if let Some(open) = self.undo.open.get_mut(sid) {
            open.sent = true;
        }
        self.undo.stopped.remove(sid)
    }

    /// The prompt as the model gets it: with a note when files were undone or redone since it last heard.
    pub(crate) fn checkpoint_prompt(&mut self, sid: &str, prompt: &serde_json::Value) -> serde_json::Value {
        self.undo.noted.remove(sid);
        let (Some(records), Some(s)) = (self.undo.records.get(sid), self.sessions.get(sid)) else { return prompt.clone() };
        let cwd = cp::canonical(Path::new(&s.cwd)).unwrap_or_else(|| PathBuf::from(&s.cwd));
        let Some(noted) = cp::note(records.values(), &cwd).and_then(|note| with_note(prompt, &note)) else { return prompt.clone() };
        let told = records.values().filter(|r| r.undone_paths() != r.told).map(|r| (r.id.clone(), r.undone_paths())).collect();
        self.undo.noted.insert(sid.to_string(), told);
        noted
    }

    /// The note counts as delivered once the model answered. A request that failed before that sends it again.
    pub(crate) fn checkpoint_heard(&mut self, sid: &str, ok: bool) {
        let Some(told) = self.undo.noted.remove(sid) else { return };
        let answered = || self.sessions.get(sid).is_some_and(|s| s.items.iter().skip(s.turn_user).any(|i| matches!(i, Item::Agent { .. } | Item::Tool(_) | Item::Thought { .. })));
        if !ok && !answered() {
            return;
        }
        for r in self.undo.records.get_mut(sid).into_iter().flat_map(|r| r.values_mut()) {
            if let Some((_, paths)) = told.iter().find(|(id, _)| *id == r.id) {
                r.told.clone_from(paths);
            }
        }
        let sid = sid.to_string();
        std::thread::spawn(move || cp::save_told(&cp::base(), &sid, &told));
    }

    /// Records what a finished turn changed. Safe to call twice.
    pub(crate) fn checkpoint_end(&mut self, sid: &str, cx: &mut Context<Self>) {
        self.undo.stopped.remove(sid);
        let Some(open) = self.undo.open.remove(sid) else { return };
        let edits = self.sessions.get(sid).map(|s| edit_paths(s.items.get(s.turn_user..).unwrap_or_default())).unwrap_or_default();
        let turn = cp::Turn { sid: sid.to_string(), ord: open.ord, prompt: open.prompt.clone(), edits, overlapped: open.overlapped };
        let (tx, rx) = oneshot::channel();
        let cwd = open.cwd.clone();
        cp::queue(&open.cwd, move || {
            let start = match std::mem::replace(&mut *open.slot.lock().unwrap_or_else(|e| e.into_inner()), Slot::Late) {
                Slot::Ready(start) => start,
                _ => Err(Why::Slow),
            };
            let record = cp::finish(&cp::base(), &cwd, start, &turn, Instant::now() + Duration::from_secs(20));
            let tidy = record.clone();
            let _ = tx.send(record);
            if let Some(r) = tidy {
                cp::tidy(&r);
            }
        });
        let sid = sid.to_string();
        cx.spawn(async move |this, cx| {
            let Ok(Some(record)) = rx.await else { return };
            let _ = this.update(cx, |app, cx| {
                app.undo.records.entry(sid).or_default().insert(record.ord, record);
                cx.notify();
            });
        })
        .detach();
    }

    /// Brings back the rows of a task that was just loaded.
    pub(crate) fn checkpoint_load(&mut self, sid: &str, cx: &mut Context<Self>) {
        let sid = sid.to_string();
        cx.spawn(async move |this, cx| {
            let id = sid.clone();
            let saved = cx.background_executor().spawn(async move { cp::load(&cp::base(), &id) }).await;
            if saved.is_empty() {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                let Some(s) = app.sessions.get(&sid) else { return };
                let users: Vec<String> = s.items.iter().filter_map(|i| if let Item::User { text, .. } = i { Some(text.clone()) } else { None }).collect();
                let mut rows = align(saved, &users);
                rows.append(&mut app.undo.records.remove(&sid).unwrap_or_default());
                app.undo.records.insert(sid, rows);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn checkpoint_forget(&mut self, sid: &str) {
        self.undo.open.remove(sid);
        self.undo.records.remove(sid);
        self.undo.rows.retain(|(id, _), _| id != sid);
        let id = sid.to_string();
        std::thread::spawn(move || cp::forget(&cp::base(), &id));
    }

    fn checkpoint_flip(&mut self, sid: String, ord: usize, mode: Mode, cx: &mut Context<Self>) {
        let key = (sid.clone(), ord);
        if matches!(self.undo.rows.get(&key), Some(Row::Busy)) {
            return;
        }
        let Some(record) = self.undo.records.get(&sid).and_then(|r| r.get(&ord)).cloned() else { return };
        let here = |s: &Session| cp::canonical(Path::new(&s.cwd)).is_some_and(|c| cp::overlaps(&c, &record.root));
        if self.sessions.values().any(|s| s.running && here(s)) {
            self.undo.rows.insert(key, Row::Note(tr("A task is running in this folder. Try again when it finishes.")));
            cx.notify();
            return;
        }
        self.undo.rows.insert(key.clone(), Row::Busy);
        let lane = self.sessions.get(&sid).and_then(|s| cp::canonical(Path::new(&s.cwd))).unwrap_or_else(|| record.root.clone());
        let (tx, rx) = oneshot::channel();
        let id = sid.clone();
        cp::queue(&lane, move || {
            let _ = tx.send(cp::flip(&cp::base(), &id, &record, mode));
        });
        cx.spawn(async move |this, cx| {
            let out = rx.await.unwrap_or(Outcome::Failed(Why::Failed));
            let _ = this.update(cx, |app, cx| {
                app.undo.rows.remove(&key);
                match out {
                    Outcome::Ask { changed, shared } => {
                        app.undo.rows.insert(key, Row::Ask { changed, shared });
                    }
                    Outcome::Done { record, kept, failed } => {
                        let mut note = vec![];
                        if kept == 1 {
                            note.push(tr("1 file kept."));
                        } else if kept > 1 {
                            note.push(crate::tf!("{n} files kept.", n = kept));
                        }
                        if !failed.is_empty() {
                            note.push(crate::tf!("Could not change: {files}", files = short_list(&failed)));
                        }
                        app.undo.records.entry(sid).or_default().insert(ord, *record);
                        if !note.is_empty() {
                            app.undo.rows.insert(key, Row::Note(note.join(" ")));
                        }
                        app.dir_cache.clear();
                        app.refresh_git(cx);
                    }
                    Outcome::Expired => {
                        app.undo.rows.insert(key, Row::Note(tr("The saved files for this turn have expired.")));
                    }
                    Outcome::Failed(_) => {
                        app.undo.rows.insert(key, Row::Note(tr("Nothing was changed. The project folder could not be opened.")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn undo_action(&self, id: String, label: String, cx: &mut Context<Self>, act: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .id(SharedString::from(id))
            .h(px(24.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(8.))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.soft)
            .hover(|s| s.bg(t.hover).text_color(t.text))
            .tab_index(0)
            .focus_visible(|s| s.border_color(t.accent).text_color(t.text))
            .child(label)
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                this.pending_composer_focus |= !matches!(ev, gpui::ClickEvent::Keyboard(_));
                act(this, cx)
            }))
            .into_any_element()
    }

    /// The quiet row under the last reply of a turn that changed files.
    pub(crate) fn render_undo(&self, sid: &str, ord: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.undo.records.get(sid)?.get(&ord)?;
        let t = *Theme::get(cx);
        let key = (sid.to_string(), ord);
        let tag = format!("{sid}-{ord}");
        let row = self.undo.rows.get(&key);
        let undone = r.undone.is_some();
        let n = r.changes.len();
        let line = || div().text_size(px(12.5)).line_height(px(18.)).text_color(t.muted);
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(px(12.5))
            .text_color(t.muted)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| match ev.keystroke.key.as_str() {
                "tab" if ev.keystroke.modifiers.shift => window.focus_prev(cx),
                "tab" => window.focus_next(cx),
                "escape" => {
                    this.pending_composer_focus = true;
                    cx.notify();
                }
                _ => {}
            }));
        if n > 0 {
            let open_key = format!("cp-{tag}");
            let open = self.open_tools.contains(&open_key);
            let label = match (undone, n) {
                (true, _) => tr("Undone"),
                (_, 1) => tr("1 file changed"),
                _ => crate::tf!("{n} files changed", n = n),
            };
            let toggle = open_key.clone();
            let head = div()
                .id(SharedString::from(open_key))
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .hover(|s| s.text_color(t.soft))
                .tab_index(0)
                .focus_visible(|s| s.border_color(t.accent).text_color(t.text))
                .child(label)
                .child(icon(if open { "chevron-down" } else { "chevron-right" }, 11., t.faint))
                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
                    this.pending_composer_focus |= !matches!(ev, gpui::ClickEvent::Keyboard(_));
                    if !this.open_tools.remove(&toggle) {
                        this.open_tools.insert(toggle.clone());
                    }
                    cx.notify();
                }));
            let action = match row {
                Some(Row::Busy) => Some(line().px(px(8.)).child(tr(if undone { "Restoring" } else { "Undoing" })).into_any_element()),
                Some(Row::Ask { .. }) => None,
                _ => {
                    let id = sid.to_string();
                    Some(self.undo_action(format!("cpu-{tag}"), tr(if undone { "Redo" } else { "Undo turn" }), cx, move |this, cx| this.checkpoint_flip(id.clone(), ord, Mode::Ask, cx)))
                }
            };
            col = col.child(div().flex().items_center().gap(px(4.)).child(head).children(action));
            if open {
                const SHOWN: usize = 50;
                col = col.child(
                    div()
                        .ml(px(6.))
                        .pl(px(16.))
                        .border_l_1()
                        .border_color(t.selected)
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .children(r.changes.iter().take(SHOWN).map(|s| {
                            let what = match (&s.from, &s.to) {
                                (None, _) => "Added",
                                (_, None) => "Deleted",
                                _ => "Edited",
                            };
                            div().flex().gap(px(8.)).child(div().flex_none().text_color(t.faint).child(tr(what))).child(div().min_w_0().truncate().text_color(t.soft).child(s.path.clone()))
                        }))
                        .when(n > SHOWN, |d| d.child(line().child(crate::tf!("and {n} more", n = n - SHOWN))))
                        .child(line().pt(px(4.)).child(tr("Undo covers files in this project. It leaves out ignored files such as .env and node_modules, large files, and Git commits."))),
                );
            }
        }
        if r.skipped > 0 && !undone {
            col = col.child(line().child(if r.skipped == 1 { tr("1 large file also changed and cannot be undone.") } else { crate::tf!("{n} large files also changed and cannot be undone.", n = r.skipped) }));
        }
        if let Some(why) = r.why {
            col = col.child(line().child(why_text(why)));
        }
        match row {
            Some(Row::Note(text)) => col = col.child(line().text_color(t.soft).child(text.clone())),
            Some(Row::Ask { changed, shared }) => {
                let total = r.undone.as_ref().map_or(n, Vec::len);
                let act = |mode: Mode| {
                    let id = sid.to_string();
                    move |this: &mut Self, cx: &mut Context<Self>| {
                        this.undo.rows.remove(&(id.clone(), ord));
                        this.checkpoint_flip(id.clone(), ord, mode, cx)
                    }
                };
                let (rest, all) = if undone { ("Redo the other files", "Replace them and redo all") } else { ("Undo the other files", "Replace them and undo all") };
                let all = if changed.is_empty() { "Undo all files" } else { all };
                let mut buttons = vec![];
                if changed.len() + shared.len() < total {
                    buttons.push(self.undo_action(format!("cpk-{tag}"), tr(rest), cx, act(Mode::KeepThem)));
                }
                buttons.push(self.undo_action(format!("cpr-{tag}"), tr(all), cx, act(Mode::Replace)));
                let id = key.clone();
                buttons.push(self.undo_action(format!("cpc-{tag}"), tr("Cancel"), cx, move |this, cx| {
                    this.undo.rows.remove(&id);
                    cx.notify();
                }));
                let part = |title: &str, files: &[String]| {
                    (!files.is_empty()).then(|| div().flex().flex_col().gap(px(2.)).child(line().text_color(t.text).child(tr(title))).child(line().text_color(t.soft).child(short_list(files))))
                };
                col = col
                    .children(part("These files changed after this step. Nothing has been replaced yet.", changed))
                    .children(part("Another task was working here at the same time and may have changed these files.", shared))
                    .child(div().ml(px(-9.)).flex().flex_wrap().gap(px(2.)).children(buttons));
            }
            _ => {}
        }
        Some(col.into_any_element())
    }

    /// Tab from the composer goes to the latest undo row, if there is one.
    pub(crate) fn focus_undo(&self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = ev.keystroke.modifiers;
        let shown = self.active.as_ref().and_then(|id| self.undo.records.get(id)).is_some_and(|r| r.values().any(|r| !r.changes.is_empty()));
        if ev.keystroke.key != "tab" || m.control || m.alt || m.platform || !shown {
            return false;
        }
        window.focus_prev(cx);
        true
    }
}

fn short_list(files: &[String]) -> String {
    const SHOWN: usize = 8;
    let mut text = files.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if files.len() > SHOWN {
        text = format!("{text}, {}", crate::tf!("and {n} more", n = files.len() - SHOWN));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_follow_their_message() {
        let rec = |ord: usize, prompt: &str| (ord, Record { ord, prompt: squeeze(prompt), ..Default::default() });
        let users = ["fix the login page".to_string(), "/plan add tests please".into(), "continue".into(), "continue".into()];
        let saved = BTreeMap::from([rec(1, "add tests please"), rec(5, "fix the login page"), rec(6, "continue"), rec(7, "never sent here")]);
        let got = align(saved, &users);
        assert_eq!(got.iter().map(|(i, r)| (*i, r.ord)).collect::<Vec<_>>(), [(0, 5), (1, 1)]);
    }

    #[test]
    fn the_typed_text_identifies_a_turn() {
        let prompt = serde_json::json!([{"type": "text", "text": "Mode: /plan"}, {"type": "text", "text": "do  it\nnow"}, {"type": "image", "data": ""}]);
        assert_eq!(prompt_key(&prompt), "doitnow");
        // The note does not change which turn it is, and is not shown.
        let r = Record { undone: Some(vec![cp::Step { path: "a.txt".into(), from: None, to: None }]), ..Default::default() };
        let note = cp::note([&r], Path::new("/x")).unwrap();
        let sent = with_note(&prompt, &note).unwrap();
        assert_eq!((prompt_key(&sent), sent.as_array().unwrap().len()), ("doitnow".to_string(), 4));
        assert_eq!(cp::without_note(&format!("{note}\ndo it")), "do it");
        assert_eq!(crate::threads::visible_prompt(&format!("{note}\ndo it")), "do it");
        assert_eq!(cp::without_note("<system-reminder>\nother"), "<system-reminder>\nother");
        assert_eq!(with_note(&serde_json::json!([{"type": "text", "text": "/compact"}]), &note), None);
        assert!(with_note(&serde_json::json!([{"type": "text", "text": "/Users/me/a.txt is wrong"}]), &note).is_some());
    }
}
