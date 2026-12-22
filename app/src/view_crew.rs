//! Crew: a group chat, and a stage where the characters pass a baton along one
//! track. Everything said here about a relay comes from `crew::relay`; the view
//! adds no progress of its own.

#[path = "crew/chat_view.rs"]
mod chat_view;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui::{AnyElement, AppContext, Context, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, Subscription, Window, anchored, deferred, div, prelude::*, px};
use serde_json::json;

use crate::app::VouyApp;
use crate::crew::relay::{self, GOAL_CAP, Kind, Leg, LegEvent, LegState, Mate, Pass, Relay, Settings, State};
use crate::crew::{self, BotProfile, CrewMessage, RunEvent};
use crate::i18n::tr;
use crate::markdown;
use crate::sprite::sprite;
use crate::theme::Theme;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::{button, field, icon, icon_button, menu_item};

const PASS_MS: u64 = 260;

/// A relay in progress, with only what the engine has reported.
struct LiveRun {
    relay: Relay,
    cancel: Arc<AtomicBool>,
    tools: Vec<(String, String, String, Option<bool>)>,
    waiting: bool,
    started: Instant,
}

struct Past {
    id: String,
    goal: String,
    created_ms: u64,
    state: SharedString,
}

impl Past {
    fn of(r: &Relay) -> Self {
        let state = match r.state {
            State::Running => tr("Running"),
            State::Done => tr("Done"),
            State::Stopped(_) => tr("Stopped"),
        };
        Self { id: r.id.clone(), goal: r.goal.lines().next().unwrap_or("").chars().take(120).collect(), created_ms: r.created_ms, state: state.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Chat,
    Relay,
}

pub struct CrewState {
    pub open: bool,
    page: Page,
    chat: chat_view::Chat,
    /// The small panel for one teammate's name, model and instructions.
    pub inspector_open: bool,
    /// Everyone who can run a leg, in stage order.
    pub bots: Vec<BotProfile>,
    /// What each of them looks like, by id.
    looks: std::collections::HashMap<String, String>,
    /// Whose panel is open. The model menu edits this teammate.
    pub selected: Option<String>,
    pub attachments: Vec<String>,
    input: Entity<TextInput>,
    edit_name: Entity<TextInput>,
    edit_role: Entity<TextInput>,
    edit_extra: Entity<TextInput>,
    lineup: Vec<String>,
    project: Option<String>,
    run: Option<LiveRun>,
    /// A past relay being looked at.
    view: Option<Relay>,
    past: Vec<Past>,
    unfolded: HashSet<usize>,
    show_all_tools: bool,
    confirm_remove: bool,
    problem: Option<String>,
    remembered: HashSet<usize>,
    /// Where the baton was, and when it left.
    baton: (usize, usize, Option<Instant>),
}

impl CrewState {
    pub fn new(cx: &mut Context<VouyApp>) -> (Self, Vec<Subscription>) {
        let input = cx.new(|cx| TextInput::new("Message your mate...", cx).translated().multiline());
        let edit_name = cx.new(|cx| TextInput::new("Name", cx).translated());
        let edit_role = cx.new(|cx| TextInput::new("Role (e.g. Frontend, Research, QA)", cx).translated());
        let edit_extra = cx.new(|cx| TextInput::new("Always use pnpm. Keep functions short.", cx).translated().multiline());
        let mut subs = vec![cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            match ev {
                InputEvent::Submit(_) => this.send_crew_message(cx),
                InputEvent::PastedImage(path) => this.crew.attachments.push(path.to_string_lossy().into_owned()),
                InputEvent::Changed => this.draft_changed(cx),
            }
            cx.notify();
        })];
        for e in [&edit_name, &edit_role, &edit_extra] {
            subs.push(cx.subscribe(e, |_, _, _: &InputEvent, cx| cx.notify()));
        }
        let chat = chat_view::Chat::new(cx);
        let state = Self {
            open: false,
            page: Page::Chat,
            chat,
            inspector_open: false,
            bots: vec![],
            looks: Default::default(),
            selected: None,
            attachments: vec![],
            input,
            edit_name,
            edit_role,
            edit_extra,
            lineup: vec![],
            project: None,
            run: None,
            view: None,
            past: vec![],
            unfolded: HashSet::new(),
            show_all_tools: false,
            confirm_remove: false,
            problem: None,
            remembered: HashSet::new(),
            baton: (0, 0, None),
        };
        (state, subs)
    }

    fn shown(&self) -> Option<&Relay> {
        self.view.as_ref().or(self.run.as_ref().map(|r| &r.relay))
    }

    /// The run on screen, if the relay on screen is the one running.
    fn live(&self) -> Option<&LiveRun> {
        self.run.as_ref().filter(|_| self.view.is_none())
    }

    fn refresh_cast(&mut self) {
        let mut bots = crew::cast();
        bots.sort_by_key(|b| Mate::of(b).kind);
        let saved = Settings::load();
        self.looks = bots.iter().map(|b| (b.id.clone(), saved.look(&b.id, Mate::of(b).kind))).collect();
        self.bots = bots;
    }

    fn look(&self, bot: &BotProfile) -> String {
        self.looks.get(&bot.id).cloned().unwrap_or_else(|| Mate::of(bot).kind.key().to_string())
    }

    /// Where on the track the baton is for this relay. The last place is Vouy's.
    fn spot(&self, relay: Option<&Relay>) -> usize {
        let Some(r) = relay else { return self.bots.iter().position(|b| self.lineup.contains(&b.id)).unwrap_or(0) };
        if r.state == State::Done {
            return self.bots.len();
        }
        r.runner().and_then(|m| self.bots.iter().position(|b| b.id == m.id)).unwrap_or(0)
    }

    /// Sends the baton to where it belongs now. `moving` is false when a
    /// different relay came on screen, since nothing was passed then.
    fn move_baton(&mut self, moving: bool) {
        let to = self.spot(self.shown());
        if to != self.baton.1 {
            self.baton = (self.baton.1, to, moving.then(Instant::now));
        }
    }
}

pub(crate) fn crew_pets_enabled() -> bool {
    crate::db::pref("crew_pets").and_then(|v| v.as_bool()).unwrap_or(true)
}

fn accent(kind: Kind) -> Hsla {
    gpui::rgb(kind.color()).into()
}

fn duration(ms: u64) -> String {
    let s = ms / 1000;
    if s < 60 { format!("{s}s") } else { format!("{}m {:02}s", s / 60, s % 60) }
}

fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1000.),
        _ => format!("{:.1}M", n as f64 / 1_000_000.),
    }
}

fn tool_line(name: &str, target: &str, cwd: &str) -> String {
    let target = target.strip_prefix(cwd).map(|t| t.trim_start_matches('/')).unwrap_or(target);
    let x = relay::clip(&target.split_whitespace().collect::<Vec<_>>().join(" "), 90);
    match name {
        "read_file" | "file_outline" | "read_tool_result" => crate::tf!("Reading {x}", x = x),
        "grep_files" | "regex_search" | "find_symbol" | "glob_files" => crate::tf!("Searching for {x}", x = x),
        "edit_file" | "write_file" => crate::tf!("Editing {x}", x = x),
        "shell" => crate::tf!("Running {x}", x = x),
        "diff_files" => crate::tf!("Comparing {x}", x = x),
        "web_fetch" | "web_search" => crate::tf!("Looking up {x}", x = x),
        _ => format!("{} {x}", name.replace('_', " ")).trim().to_string(),
    }
}

fn doing(mate: &Mate, relay: &Relay) -> String {
    let name = mate.name.clone();
    if relay.step.is_some_and(|s| s.pass == Pass::Fix) {
        let from = relay.handoff.as_ref().map(|h| h.from.clone()).unwrap_or_default();
        return crate::tf!("{name} is fixing what {from} found", name = name, from = from);
    }
    match mate.kind {
        Kind::Scout => crate::tf!("{name} is finding the code", name = name),
        Kind::Maker => crate::tf!("{name} is making the change", name = name),
        Kind::Critic => crate::tf!("{name} is reviewing the diff", name = name),
        Kind::Tester => crate::tf!("{name} is running the check", name = name),
        Kind::Writer => crate::tf!("{name} is updating the docs", name = name),
        Kind::Keeper => crate::tf!("{name} is checking the scope", name = name),
    }
}

fn state_word(s: LegState) -> String {
    match s {
        LegState::Passed => tr("Passed"),
        LegState::NoVerdict => tr("No verdict"),
        LegState::Blocked => tr("Found a problem"),
        LegState::Failed => tr("Failed"),
        LegState::Stopped => tr("Stopped"),
    }
}

/// The baton, wherever it shows up: on the track, and beside each leg.
fn baton(w: f32, h: f32, color: Hsla) -> gpui::Div {
    div().flex_none().w(px(w)).h(px(h)).rounded_full().bg(color)
}

impl VouyApp {
    pub fn open_crew(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.tides.open = false;
        self.ext.open = false;
        self.glide.open = false;
        self.menu = None;
        self.crew.open = true;
        self.crew.inspector_open = false;
        self.crew.problem = None;
        self.crew.refresh_cast();
        let settings = Settings::load();
        self.crew.lineup = settings.lineup(&self.crew.bots);
        if self.crew.project.is_none() {
            // With no project open the app sits in the home folder, which is no place for a relay.
            let home = dirs::home_dir().unwrap_or_default();
            let here = Some(self.active_cwd()).filter(|p| !p.is_empty() && std::path::Path::new(p) != home && std::path::Path::new(p).is_dir());
            self.crew.project = here.or_else(|| settings.project());
        }
        self.crew.move_baton(false);
        self.open_chat(cx);
        cx.spawn(async move |this, cx| {
            let past = cx.background_executor().spawn(async { relay::load_all_in(&relay::relays_dir()).iter().take(200).map(Past::of).collect::<Vec<_>>() }).await;
            let _ = this.update(cx, |app, cx| {
                app.crew.past = past;
                // Read from disk, a relay that is running looks stopped.
                if let Some(run) = &app.crew.run {
                    let entry = Past::of(&run.relay);
                    app.crew.past.retain(|p| p.id != entry.id);
                    app.crew.past.insert(0, entry);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn new_relay(&mut self, cx: &mut Context<Self>) {
        self.crew.page = Page::Relay;
        self.crew.view = None;
        self.crew.problem = None;
        self.crew.unfolded.clear();
        self.crew.remembered.clear();
        self.crew.move_baton(false);
        self.focus_crew_input();
        self.aim(cx);
        cx.notify();
    }

    fn open_relay(&mut self, id: String, cx: &mut Context<Self>) {
        self.new_relay(cx);
        if self.crew.run.as_ref().is_some_and(|r| r.relay.id == id) {
            return;
        }
        let path = relay::relays_dir().join(format!("{id}.json"));
        self.crew.view = std::fs::read_to_string(path).ok().and_then(|t| Relay::from_value(&serde_json::from_str(&t).ok()?));
        if self.crew.view.is_none() {
            self.crew.problem = Some(tr("This relay can't be opened. Its file is missing or damaged."));
        }
        self.crew.move_baton(false);
    }

    fn toggle_runner(&mut self, id: &str, cx: &mut Context<Self>) {
        let c = &mut self.crew;
        if let Some(r) = c.shown() {
            // With a relay on screen, a character opens its own work.
            if c.live().is_some_and(|l| l.relay.runner().is_some_and(|m| m.id == id)) {
                c.show_all_tools = !c.show_all_tools;
            } else if let Some(leg) = r.legs.iter().rposition(|l| r.mates[l.mate].id == id)
                && !c.unfolded.remove(&leg)
            {
                c.unfolded.insert(leg);
            }
            return cx.notify();
        }
        match c.lineup.iter().position(|l| l == id) {
            // Somebody has to run.
            Some(_) if c.lineup.len() == 1 => {}
            Some(at) => {
                c.lineup.remove(at);
            }
            None => c.lineup.push(id.to_string()),
        }
        let ids = c.lineup.clone();
        c.problem = Settings::edit(|s| s.set_lineup(&ids)).err();
        c.move_baton(true);
        self.aim(cx);
        cx.notify();
    }

    /// Enter and the round button: a message in the chat, a goal on the relay page.
    fn send_crew_message(&mut self, cx: &mut Context<Self>) {
        let empty = self.crew.input.read(cx).text().trim().is_empty() && self.crew.attachments.is_empty();
        match self.crew.page {
            Page::Chat if empty => self.stop_answers(cx),
            Page::Chat => self.say(cx),
            Page::Relay if empty && self.crew.live().is_some() => self.cancel_crew(cx),
            Page::Relay => self.start_relay(cx),
        }
    }

    /// Points the model menu at whoever the input goes to. An open menu or
    /// panel keeps the teammate it was opened for.
    fn aim(&mut self, cx: &mut Context<Self>) {
        if self.crew.inspector_open || self.menu.as_deref() == Some("model") {
            return;
        }
        self.crew.selected = match self.crew.page {
            Page::Chat => self.answers_draft(cx),
            Page::Relay => self.crew.bots.iter().find(|b| self.crew.lineup.contains(&b.id)).map(|b| b.id.clone()),
        };
    }

    fn start_relay(&mut self, cx: &mut Context<Self>) {
        let goal = self.crew.input.read(cx).text().trim().to_string();
        if goal.is_empty() {
            return;
        }
        if self.crew.run.is_some() {
            self.crew.problem = Some(tr("Another relay is running"));
            return cx.notify();
        }
        let attached = std::mem::take(&mut self.crew.attachments);
        if self.begin_relay(goal, attached.clone(), None, cx) {
            self.crew.input.update(cx, |i, cx| i.clear(cx));
            self.new_relay(cx);
        } else {
            self.crew.attachments = attached;
        }
    }

    /// Starts a relay without leaving the page. False when it can't, and
    /// `problem` says why.
    fn begin_relay(&mut self, goal: String, attached: Vec<String>, about: Option<String>, cx: &mut Context<Self>) -> bool {
        let over = goal.chars().count().saturating_sub(GOAL_CAP);
        if over > 0 {
            self.crew.problem = Some(crate::tf!("The goal is {n} characters too long. Put the details in a file and attach it.", n = over));
            cx.notify();
            return false;
        }
        let Some(cwd) = self.crew.project.clone().filter(|p| std::path::Path::new(p).is_dir()) else {
            self.crew.problem = Some(tr("Choose the project folder first."));
            cx.notify();
            return false;
        };
        self.close_mate_panel(cx);
        let Some(relay) = Relay::new(goal, cwd, attached, relay::runners(&self.crew.bots, &self.crew.lineup)) else { return false };
        self.crew.view = None;
        self.crew.unfolded.clear();
        self.crew.remembered.clear();
        self.chat_relay_started(&relay, about);
        self.run_leg(relay, cx);
        true
    }

    fn retry_leg(&mut self, cx: &mut Context<Self>) {
        if self.crew.run.is_some() {
            return;
        }
        if let Some(mut relay) = self.crew.view.take() {
            if relay.retry() {
                self.run_leg(relay, cx);
            } else {
                self.crew.view = Some(relay);
            }
        }
    }

    pub fn cancel_crew(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = &self.crew.run {
            run.cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    fn remember_relay(&mut self, relay: &Relay) {
        if let Err(e) = relay::save_in(&relay::relays_dir(), relay) {
            self.crew.problem = Some(crate::tf!("This relay could not be saved: {error}", error = e));
        }
        let entry = Past::of(relay);
        match self.crew.past.iter_mut().find(|p| p.id == relay.id) {
            Some(p) => *p = entry,
            None => self.crew.past.insert(0, entry),
        }
    }

    /// Runs the relay's current leg, then the next one, until it ends.
    fn run_leg(&mut self, relay: Relay, cx: &mut Context<Self>) {
        self.remember_relay(&relay);
        let cancel = Arc::new(AtomicBool::new(false));
        let model = self.config("model").map(|m| m.current.clone()).filter(|m| !m.is_empty());
        self.crew.run = Some(LiveRun { relay: relay.clone(), cancel: cancel.clone(), tools: vec![], waiting: false, started: Instant::now() });
        self.crew.show_all_tools = false;
        self.crew.move_baton(true);
        cx.notify();

        // Keeps the clock honest between engine events.
        let clock = cancel.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let going = this.update(cx, |app, cx| {
                    let going = app.crew.run.as_ref().is_some_and(|r| Arc::ptr_eq(&r.cancel, &clock));
                    if going && app.crew.open {
                        cx.notify();
                    }
                    going
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Result<LegEvent, Option<Leg>>>();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let events = tx.clone();
            let leg = relay::run_leg(&relay, model, flag, move |e| {
                let _ = events.unbounded_send(Ok(e));
            });
            let _ = tx.unbounded_send(Err(leg));
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(message) = rx.next().await {
                let _ = this.update(cx, |app, cx| {
                    let Some(run) = app.crew.run.as_mut().filter(|r| Arc::ptr_eq(&r.cancel, &cancel)) else { return };
                    match message {
                        Ok(LegEvent::Waiting) => run.waiting = true,
                        Ok(LegEvent::Started) => run.waiting = false,
                        Ok(LegEvent::Run(RunEvent::ToolStart { id, name, target })) => run.tools.push((id, name, target, None)),
                        Ok(LegEvent::Run(RunEvent::ToolDone { id, ok })) => {
                            if let Some(t) = run.tools.iter_mut().rev().find(|t| t.0 == id && t.3.is_none()) {
                                t.3 = Some(ok);
                            }
                        }
                        Err(leg) => app.leg_done(leg, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn leg_done(&mut self, leg: Option<Leg>, cx: &mut Context<Self>) {
        let Some(LiveRun { mut relay, cancel, .. }) = self.crew.run.take() else { return };
        let mate = relay.step.map(|s| s.mate).unwrap_or(0);
        let kind = relay.mates[mate].kind;
        let lost = || Leg::from_run(mate, kind, Pass::Forward, crew::Run { error: Some(tr("This leg ended unexpectedly.")), ..Default::default() }, vec![], 0);
        let mut leg = leg.unwrap_or_else(lost);
        // Stop was pressed as the leg ended, so nobody else starts.
        if cancel.load(Ordering::Relaxed) {
            leg.state = LegState::Stopped;
        }
        relay.finish(leg);
        self.chat_leg_done(&relay);
        if relay.running() {
            return self.run_leg(relay, cx);
        }
        self.remember_relay(&relay);
        if relay.state == State::Done {
            crate::config::play_done_sound();
        }
        self.chat_relay_ended(&relay, cx);
        if self.crew.view.is_none() {
            self.crew.view = Some(relay);
            self.crew.move_baton(true);
        }
    }

    fn open_mate_panel(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_mate_panel(cx);
        let Some(bot) = self.crew.bots.iter().find(|b| b.id == id).cloned() else { return };
        self.crew.edit_name.update(cx, |i, cx| i.set_text(bot.name, cx));
        self.crew.edit_role.update(cx, |i, cx| i.set_text(bot.role, cx));
        self.crew.edit_extra.update(cx, |i, cx| i.set_text(bot.personality, cx));
        self.crew.selected = Some(bot.id);
        self.crew.inspector_open = true;
        self.crew.confirm_remove = false;
        cx.notify();
    }

    /// Closing the panel keeps what was typed.
    fn close_mate_panel(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.crew.inspector_open) {
            return;
        }
        let text = |e: &Entity<TextInput>| e.read(cx).text().trim().to_string();
        let (name, role, extra) = (text(&self.crew.edit_name), text(&self.crew.edit_role), text(&self.crew.edit_extra));
        let Some(bot) = self.crew.selected.take().and_then(|id| self.crew.bots.iter().find(|b| b.id == id).cloned()) else { return };
        let name = if name.is_empty() { bot.name.clone() } else { relay::clip(&name, 40) };
        if (&name, &role, &extra) != (&bot.name, &bot.role, &bot.personality) {
            let saved = match Kind::from_id(&bot.id) {
                Some(kind) => Settings::edit(|s| {
                    s.set(&bot.id, "name", if name == kind.name() { "" } else { &name });
                    s.set(&bot.id, "extra", &extra);
                }),
                None => crew::patch_bot(&bot.id, json!({"name": name, "role": role, "personality": extra})).map(|_| ()),
            };
            self.crew.problem = saved.err();
            self.crew.refresh_cast();
        }
        self.aim(cx);
        cx.notify();
    }

    /// The model menu. On the relay page it is for everyone who runs, anywhere
    /// else for the one teammate it was opened for.
    pub fn set_crew_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        let ids: Vec<String> = if self.crew.page == Page::Relay && !self.crew.inspector_open { self.crew.lineup.clone() } else { self.crew.selected.iter().cloned().collect() };
        self.crew.problem = None;
        for id in ids {
            if let Err(e) = crew::set_model(&id, model.as_deref()) {
                self.crew.problem = Some(e);
                break;
            }
            if let Some(bot) = self.crew.bots.iter_mut().find(|b| b.id == id) {
                bot.model = model.clone();
            }
        }
        cx.notify();
    }

    fn dress_mate(&mut self, look: String, cx: &mut Context<Self>) {
        if let Some(id) = self.crew.selected.clone() {
            self.crew.problem = Settings::edit(|s| s.set(&id, "look", &look)).err();
            self.crew.looks.insert(id, look);
        }
        cx.notify();
    }

    fn set_mate_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if let Some(id) = self.crew.selected.clone() {
            self.crew.problem = crew::patch_bot(&id, json!({"avatar_idx": kind as usize})).err();
            self.crew.refresh_cast();
            self.crew.move_baton(false);
        }
        cx.notify();
    }

    fn add_mate(&mut self, cx: &mut Context<Self>) {
        self.close_mate_panel(cx);
        let mut bot = Settings::load().character(Kind::Maker);
        bot.id = format!("mate-{}", crew::now_ms());
        bot.name = tr("New teammate");
        bot.role = tr("Teammate");
        bot.personality = String::new();
        bot.model = None;
        bot.pinned = false;
        self.crew.problem = crew::add_bot(&bot).err();
        self.crew.refresh_cast();
        self.crew.move_baton(false);
        self.open_mate_panel(&bot.id, cx);
    }

    fn remove_mate(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.crew.confirm_remove, true) {
            return cx.notify();
        }
        self.crew.inspector_open = false;
        if let Some(id) = self.crew.selected.take() {
            self.crew.problem = crew::delete_bot(&id).err();
            self.crew.refresh_cast();
            self.crew.lineup = Settings::load().lineup(&self.crew.bots);
            self.crew.move_baton(false);
        }
        cx.notify();
    }

    fn choose_crew_folder(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Open").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first().map(|p| p.to_string_lossy().into_owned())
            {
                let _ = this.update(cx, |app, cx| app.set_crew_project(path, cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn set_crew_project(&mut self, path: String, cx: &mut Context<Self>) {
        self.menu = None;
        self.crew.problem = Settings::edit(|s| s.set_project(&path)).err();
        self.crew.project = Some(path);
        cx.notify();
    }

    pub fn render_crew_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = crate::theme::sidebar_palette(cx);
        let c = &self.crew;
        let chat = c.page == Page::Chat;
        let shown = c.shown().map(|r| r.id.clone()).filter(|_| !chat);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(8.))
            .child(self.nav_row("crew-chat", "chat", tr("Crew chat"), None, chat, cx).on_click(cx.listener(|this, _, _, cx| {
                this.close_mate_panel(cx);
                this.open_chat(cx);
            })))
            .child(self.nav_row("crew-new", "compose", tr("New relay"), None, !chat && shown.is_none(), cx).on_click(cx.listener(|this, _, _, cx| this.new_relay(cx))))
            .child(self.nav_row("crew-add", "plus", tr("New teammate"), None, false, cx).on_click(cx.listener(|this, _, _, cx| {
                this.new_relay(cx);
                this.add_mate(cx);
            })))
            .when(!c.past.is_empty(), |d| d.child(div().px(px(8.)).pt(px(18.)).pb(px(6.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.faint).child(tr("Relays"))))
            .child(div().id("crew-past").flex_1().min_h_0().overflow_y_scroll().pb(px(16.)).children(c.past.iter().enumerate().map(|(i, p)| {
                let id = p.id.clone();
                let on = shown.as_deref() == Some(p.id.as_str());
                div()
                    .id(("crew-past", i))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.selected))
                    .when(!on, |d| d.hover(|s| s.bg(t.hover)))
                    .child(div().truncate().text_size(px(13.)).text_color(if on { t.text } else { t.soft }).child(p.goal.clone()))
                    .child(div().text_size(px(11.5)).text_color(t.muted).child(format!("{}  {}", p.state, crate::threads::ago(p.created_ms))))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_relay(id.clone(), cx)))
            })))
            .into_any_element()
    }

    /// Everyone on one track, with the baton under whoever holds it.
    fn render_stage(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let relay = c.shown();
        let places = c.bots.len() + 1;
        let col = ((w - 24.) / places as f32).clamp(66., 156.);
        let full = (col * 1.16).min(148.).min((h * 0.27).max(76.));
        let ground = full * 0.9 + 14.;
        let track = ground + 9.;
        let roomy = col >= 104.;
        let x = |i: usize| col * (i as f32 + 0.5);

        let still = crate::config::reduced_motion_enabled() || cx.reduce_motion();
        let (from, to, left_at) = c.baton;
        let p = left_at.filter(|_| !still).map(|at| (at.elapsed().as_secs_f32() * 1000. / PASS_MS as f32).min(1.)).unwrap_or(1.);
        if p < 1. {
            window.request_animation_frame();
        }
        let ease = 1. - (1. - p).powi(3);
        // 1 for whoever is stepping up, falling to 0 for whoever steps back.
        let forward = |i: usize| if i == to { ease } else if i == from { 1. - ease } else { 0. };

        let busy = c.live().is_some();
        let runs = |id: &str| match relay {
            Some(r) => r.mates.iter().any(|m| m.id == id),
            None => c.lineup.iter().any(|l| l == id),
        };
        let pets = crew_pets_enabled();
        let mut stage = div().relative().flex_none().w(px(col * places as f32)).h(px(track + if roomy { 54. } else { 38. }));

        // The track runs from the first runner to Vouy, and colours in behind the baton.
        let mut stops: Vec<usize> = c.bots.iter().enumerate().filter(|(_, b)| runs(&b.id)).map(|(i, _)| i).collect();
        stops.push(places - 1);
        let whole = x(places - 1) - x(stops[0]);
        stage = stage.child(div().absolute().left(px(x(stops[0]))).top(px(track)).w(px(whole)).h(px(4.)).rounded_full().bg(t.selected));
        for pair in stops.windows(2) {
            let (a, b) = (x(pair[0]), x(pair[1]));
            let kind = c.bots.get(pair[0]).map(|m| Mate::of(m).kind);
            if let (Some(kind), true) = (kind, relay.is_some() && pair[0] < to) {
                let part = if pair[0] >= from && to > from { (((x(from) + (x(to) - x(from)) * ease) - a) / (b - a)).clamp(0., 1.) } else { 1. };
                stage = stage.child(div().absolute().left(px(a)).top(px(track)).w(px((b - a) * part)).h(px(4.)).bg(accent(kind)));
            }
        }

        for (i, bot) in c.bots.iter().enumerate() {
            let mate = Mate::of(bot);
            let on = runs(&bot.id);
            let working = busy && i == to;
            let step = if relay.is_some() { forward(i) } else { 0. };
            let size = full * (0.9 + 0.1 * step);
            let leg = relay.and_then(|r| r.legs.iter().rev().find(|l| r.mates[l.mate].id == bot.id));
            let (click, name_click) = (bot.id.clone(), bot.id.clone());
            let group = SharedString::from(format!("mate-{}", bot.id));
            let clip = format!("{}-{}", c.look(bot), if working { "work" } else { "idle" });
            let figure = if pets {
                sprite(format!("crew-{}", bot.id), clip, size).into_any_element()
            } else {
                let letter: String = bot.name.chars().take(1).flat_map(char::to_uppercase).collect();
                div().size(px(size)).flex().items_center().justify_center().text_size(px(size * 0.5)).font_weight(FontWeight::BOLD).text_color(accent(mate.kind)).child(letter).into_any_element()
            };
            stage = stage
                .child(
                    div()
                        .id(SharedString::from(format!("run-{}", bot.id)))
                        .absolute()
                        .left(px(x(i) - size / 2.))
                        .top(px(ground - size * 0.88 + 7. * step))
                        .cursor_pointer()
                        .opacity(if on { 1. } else { 0.3 })
                        .when(!on && relay.is_none(), |d| d.hover(|s| s.opacity(0.65)))
                        .child(figure)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_runner(&click, cx))),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x(i) - col / 2.))
                        .top(px(track + 13.))
                        .w(px(col))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("name-{}", bot.id)))
                                .group(group.clone())
                                .max_w_full()
                                .px(px(7.))
                                .h(px(22.))
                                .flex()
                                .items_center()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if on { t.text } else { t.muted })
                                .child(div().truncate().child(bot.name.clone()))
                                .on_click(cx.listener(move |this, _, _, cx| this.open_mate_panel(&name_click, cx))),
                        )
                        .when(roomy, |d| {
                            let line = match leg {
                                Some(l) if !working => state_word(l.state),
                                _ if working => tr("Running"),
                                _ => tr(if Kind::from_id(&bot.id).is_some() { mate.kind.job() } else { &bot.role }),
                            };
                            d.child(div().max_w_full().px(px(4.)).truncate().text_size(px(11.5)).text_color(t.muted).child(line))
                        }),
                );
        }

        let done = relay.is_some_and(|r| r.state == State::Done);
        if pets {
            let size = full * if done { 1. } else { 0.9 };
            let vouy = if done { sprite("crew-vouy", "vouy-happy", size) } else { sprite("crew-vouy", "vouy-idle", size) };
            stage = stage.child(div().absolute().left(px(x(places - 1) - size / 2.)).top(px(ground - size * 0.88)).child(vouy));
        }
        stage = stage.child(div().absolute().left(px(x(places - 1) - col / 2.)).top(px(track + 13.)).w(px(col)).h(px(22.)).flex().items_center().justify_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Vouy"));
        stage = stage.child(div().absolute().left(px(x(places - 1) - col / 2.)).top(px(track + 35.)).w(px(col)).text_center().text_size(px(12.)).text_color(t.muted).child(div().truncate().child(tr("Brings you the result"))));

        let holder = c.bots.get(if p < 0.5 { from } else { to }).map(|b| accent(Mate::of(b).kind)).unwrap_or(t.text);
        let at = x(from) + (x(to) - x(from)) * ease;
        let hop = (std::f32::consts::PI * p).sin() * 16.;
        let (bw, bh) = (30., 10.);
        stage = stage.child(baton(bw, bh, holder).absolute().left(px(at - bw / 2.)).top(px(track + 2. - bh / 2. - hop)));

        div().id("crew-stage").w_full().flex_none().overflow_x_scroll().flex().child(div().mx_auto().child(stage)).into_any_element()
    }

    /// One line that says what is going on, and the newest real event under it.
    fn render_headline(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let relay = c.shown();
        let (title, sub) = match relay {
            None => (tr("Give the crew one goal"), tr("Each teammate runs one leg, then passes the baton.")),
            Some(r) => match &r.state {
                State::Running => {
                    let live = c.live();
                    let sub = match live {
                        Some(l) if l.cancel.load(Ordering::Relaxed) => tr("Stopping"),
                        Some(l) if l.waiting => tr("Waiting for another run to finish in this folder"),
                        Some(l) => l.tools.last().map(|(_, n, target, _)| tool_line(n, target, &r.cwd)).unwrap_or_else(|| tr("Reading the baton")),
                        None => String::new(),
                    };
                    (r.runner().map(|m| doing(m, r)).unwrap_or_default(), sub)
                }
                State::Done => {
                    let files = r.changed().len();
                    let unsure = r.legs.iter().rev().find(|l| l.state == LegState::NoVerdict).map(|l| format!("{}: {}", r.mates[l.mate].name, l.problem));
                    let changed = match files {
                        0 => tr("No files changed."),
                        1 => tr("1 file changed."),
                        n => crate::tf!("{n} files changed.", n = n),
                    };
                    (crate::tf!("Finished in {time}", time = duration(r.ms())), unsure.map(|u| format!("{changed} {u}")).unwrap_or(changed))
                }
                State::Stopped(why) => (r.runner().map(|m| crate::tf!("Stopped at {name}", name = m.name.clone())).unwrap_or_else(|| tr("Stopped")), why.clone()),
            },
        };
        let size = if compact { 24. } else { 34. };
        let key = SharedString::from(format!("crew-head-{title}"));
        let head = div()
            .w_full()
            .max_w(px(760.))
            .mx_auto()
            .px(px(24.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(if compact { 3. } else { 8. }))
            .child(div().max_w_full().truncate().text_size(px(size)).line_height(px(size * 1.2)).font_weight(FontWeight::BOLD).text_color(t.text).child(title))
            .child(div().w_full().min_h(px(20.)).max_h(px(60.)).overflow_hidden().text_center().text_size(px(14.)).line_height(px(20.)).text_color(t.muted).child(relay::clip(&sub, 260)));
        if crate::config::reduced_motion_enabled() || cx.reduce_motion() { head.into_any_element() } else { crate::ui::appear(key, head, 10.).into_any_element() }
    }

    fn render_project_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let open = self.menu.as_deref() == Some("crew-project");
        let current = self.crew.project.clone();
        let label = current.as_deref().map(crate::threads::display_name).unwrap_or_else(|| tr("Choose folder"));
        let menu = open.then(|| {
            let rows = self.projects.iter().filter(|p| !p.path.is_empty()).take(12).enumerate().map(|(i, p)| {
                let path = p.path.clone();
                menu_item(("crew-pr", i), p.name.clone(), current.as_deref() == Some(p.path.as_str()), cx).on_click(cx.listener(move |this, _, _, cx| this.set_crew_project(path.clone(), cx)))
            });
            let rows: Vec<_> = rows.collect();
            let list = div()
                .w(px(230.))
                .p(px(5.))
                .rounded(px(16.))
                .bg(t.menu)
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .children(rows)
                .child(menu_item("crew-pr-other", tr("Choose folder"), false, cx).on_click(cx.listener(|this, _, _, cx| this.choose_crew_folder(cx))));
            deferred(anchored().anchor(gpui::Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(div().py(px(6.)).child(list.border_1().border_color(t.line_strong)))).priority(1)
        });
        div()
            .flex_none()
            .child(
                div()
                    .id("crew-project")
                    .h(px(28.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .text_size(px(12.5))
                    .text_color(t.soft)
                    .child(div().max_w(px(130.)).truncate().child(label))
                    .child(icon("chevron-down", 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = (!open).then(|| "crew-project".to_string());
                        cx.notify();
                    })),
            )
            .child(div().flex().justify_end().children(menu))
            .into_any_element()
    }

    /// What a relay on screen offers: its folder, stopping it, or going on.
    fn render_relay_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let row = div().w_full().max_w(px(720.)).mx_auto().px(px(28.)).flex_none().flex().items_center().justify_center().gap(px(8.)).text_size(px(13.)).text_color(t.muted);
        if let Some(live) = c.live() {
            row.child(div().min_w_0().truncate().text_color(t.soft).child(live.relay.goal.lines().next().unwrap_or("").to_string()))
                .child(div().flex_none().child(duration(live.relay.ms() + live.started.elapsed().as_millis() as u64)))
                .child(button("crew-stop", tr("Stop"), false, cx).on_click(cx.listener(|this, _, _, cx| this.cancel_crew(cx))))
        } else if c.run.is_some() {
            row.child(tr("Another relay is running")).child(button("crew-back", tr("Show it"), false, cx).on_click(cx.listener(|this, _, _, cx| this.new_relay(cx))))
        } else {
            let again = c.view.as_ref().is_some_and(|r| matches!(r.state, State::Stopped(_)) && r.step.is_some());
            row.when(again, |d| d.child(button("crew-again", tr("Run this leg again"), true, cx).on_click(cx.listener(|this, _, _, cx| this.retry_leg(cx))))).child(self.render_project_chip(cx))
        }
        .into_any_element()
    }

    /// The input at the bottom of both Crew pages. `above` sits on top of it.
    fn crew_input(&self, above: Vec<AnyElement>, busy: bool, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        self.take_crew_focus(window, cx);
        let t = *Theme::get(cx);
        let mut solid = t.canvas;
        solid.a = 1.0;
        let mut clear = t.canvas;
        clear.a = 0.0;
        let fade = gpui::linear_gradient(180., gpui::linear_color_stop(clear, 0.), gpui::linear_color_stop(solid, 0.65));
        // An open panel shows the same menu for its teammate.
        let model_pick = if self.crew.inspector_open { None } else { self.model_selector(cx) };
        let text = self.crew.input.read(cx);
        let expanded = text.text().contains('\n');
        let stop = busy && text.is_empty() && self.crew.attachments.is_empty();
        // It lies over the end of the list above, which fades out behind it.
        div().relative().flex_none().w_full().mt(px(-28.)).pt(px(28.)).pb(px(16.)).bg(fade).child(
            div()
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .px(px(28.))
                .children(self.crew.problem.clone().map(|p| div().pb(px(8.)).px(px(8.)).text_size(px(13.)).line_height(px(18.)).text_color(t.danger).child(p)))
                .children(above)
                .when(!self.crew.attachments.is_empty(), |d| {
                    d.child(div().flex().items_center().child(div().flex_1().truncate().text_size(px(12.)).child(self.crew.attachments.join(", "))).child(icon_button("crew-clear-files", "close", 13., cx, cx.listener(|this, _, _, cx| {
                        this.crew.attachments.clear();
                        cx.notify();
                    }))))
                })
                .child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(24.))
                        .when(expanded, |d| d.py(px(14.)).items_end())
                        .bg(t.composer)
                        .flex()
                        .when(!expanded, |d| d.items_center())
                        .gap(px(8.))
                        .child(icon_button("cr-attach", "plus", 16., cx, cx.listener(|this, _, _, cx| this.pick_files(cx))).size(px(28.)).rounded_full())
                        .child(div().flex_1().min_w_0().child(self.crew.input.clone()))
                        .children(model_pick)
                        .child(
                            div()
                                .id("cr-send")
                                .size(px(30.))
                                .rounded_full()
                                .bg(t.accent)
                                .hover(|s| s.opacity(0.88))
                                .cursor_pointer()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .child(if stop { div().size(px(11.)).rounded(px(3.)).bg(t.on_accent).into_any_element() } else { icon("send", 15., t.on_accent).into_any_element() })
                                .on_click(cx.listener(|this, _, _, cx| this.send_crew_message(cx))),
                        ),
                ),
        )
    }

    fn render_live(&self, live: &LiveRun, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let mate = live.relay.runner()?;
        let all = self.crew.show_all_tools;
        let skip = if all { 0 } else { live.tools.len().saturating_sub(4) };
        let handed = live.relay.handoff.as_ref().map(|h| {
            let said = if h.pass == Pass::Fix { &h.problem } else { &h.note };
            (h.from.clone(), said.clone())
        });
        Some(
            self.leg_shell(mate, duration(live.started.elapsed().as_millis() as u64), &t)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(handed.map(|(from, note)| {
                            div().pb(px(4.)).text_size(px(14.)).line_height(px(21.)).text_color(t.text).child(format!("{} {note}", crate::tf!("{from}:", from = from)))
                        }))
                        .children(live.tools.iter().skip(skip).map(|(_, name, target, ok)| {
                            let color = match ok {
                                None => t.text,
                                Some(true) => t.muted,
                                Some(false) => t.danger,
                            };
                            div().truncate().text_size(px(13.)).line_height(px(19.)).text_color(color).child(tool_line(name, target, &live.relay.cwd))
                        }))
                        .when(live.tools.len() > 4, |d| {
                            d.child(self.fold_button("crew-tools", if all { tr("Show less") } else { crate::tf!("Show all {n} steps", n = live.tools.len()) }, cx).on_click(cx.listener(|this, _, _, cx| {
                                this.crew.show_all_tools = !this.crew.show_all_tools;
                                cx.notify();
                            })))
                        }),
                )
                .into_any_element(),
        )
    }

    fn fold_button(&self, id: impl Into<gpui::ElementId>, label: String, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::get(cx);
        div().id(id).flex_none().py(px(3.)).cursor_pointer().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.muted).hover(|s| s.text_color(t.text)).child(label)
    }

    /// A leg's row: who and how long on the left, what happened on the right.
    fn leg_shell(&self, mate: &Mate, meta: String, t: &Theme) -> gpui::Div {
        div().w_full().flex().items_start().gap(px(18.)).child(
            div()
                .w(px(118.))
                .flex_none()
                .child(
                    div().flex().items_center().gap(px(8.)).child(baton(18., 6., accent(mate.kind))).child(div().min_w_0().truncate().text_size(px(14.)).line_height(px(21.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(mate.name.clone())),
                )
                .child(div().pl(px(26.)).text_size(px(12.)).line_height(px(17.)).text_color(t.muted).child(meta)),
        )
    }

    fn render_leg(&self, relay: &Relay, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let leg = &relay.legs[i];
        let mate = &relay.mates[leg.mate];
        let open = self.crew.unfolded.contains(&i);
        let bad = matches!(leg.state, LegState::Blocked | LegState::Failed);
        let tokens = leg.tokens_in + leg.tokens_out;
        let meta = if tokens > 0 { format!("{}\n{}", duration(leg.ms), crate::tf!("{n} tokens", n = count(tokens))) } else { duration(leg.ms) };
        let word = match leg.pass {
            Pass::Fix if leg.state == LegState::Passed => tr("Fixed"),
            _ => state_word(leg.state),
        };
        let can_keep = mate.kind == Kind::Keeper && leg.state == LegState::Passed && !leg.note.is_empty() && crate::memory::enabled();
        let more = !leg.result.is_empty() || !leg.tools.is_empty();
        self.leg_shell(mate, meta, &t)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(13.)).line_height(px(21.)).font_weight(FontWeight::MEDIUM).text_color(if bad { t.danger } else { t.muted }).child(word))
                    .when(!leg.problem.is_empty(), |d| d.child(div().text_size(px(14.)).line_height(px(21.)).text_color(t.text).child(leg.problem.clone())))
                    .when(!leg.note.is_empty() && leg.note != leg.problem, |d| d.child(div().text_size(px(14.)).line_height(px(21.)).text_color(if bad { t.soft } else { t.text }).child(leg.note.clone())))
                    .when(mate.kind.can_write() && !leg.files.is_empty(), |d| {
                        d.child(
                            div().pt(px(2.)).flex().flex_col().children(leg.files.iter().take(if open { 200 } else { 4 }).map(|f| div().truncate().font_family("Geist Mono").text_size(px(12.5)).line_height(px(19.)).text_color(t.soft).child(f.clone()))).when(!open && leg.files.len() > 4, |d| {
                                d.child(div().text_size(px(12.5)).text_color(t.muted).child(crate::tf!("and {n} more", n = leg.files.len() - 4)))
                            }),
                        )
                    })
                    .when(open, |d| {
                        d.children((!leg.result.is_empty()).then(|| div().pt(px(8.)).text_size(px(14.)).line_height(px(21.)).text_color(t.text).child(markdown::render(&leg.result, &t, 14.))))
                            .child(div().pt(px(6.)).flex().flex_col().children(leg.tools.iter().map(|(n, target, ok)| div().truncate().text_size(px(12.5)).line_height(px(19.)).text_color(if *ok { t.muted } else { t.danger }).child(tool_line(n, target, &relay.cwd)))))
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(14.))
                            .when(more, |d| {
                                d.child(self.fold_button(("crew-leg", i), if open { tr("Show less") } else { tr("Show full result") }, cx).on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.crew.unfolded.remove(&i) {
                                        this.crew.unfolded.insert(i);
                                    }
                                    cx.notify();
                                })))
                            })
                            .when(can_keep, |d| {
                                let (note, cwd) = (leg.note.clone(), relay.cwd.clone());
                                if self.crew.remembered.contains(&i) {
                                    return d.child(div().py(px(3.)).text_size(px(12.5)).text_color(t.muted).child(tr("Saved to memory")));
                                }
                                d.child(self.fold_button(("crew-keep", i), tr("Save to project memory"), cx).on_click(cx.listener(move |this, _, _, cx| {
                                    match crate::memory::add("project", &cwd, "note", &note, "") {
                                        Ok(_) => {
                                            this.crew.remembered.insert(i);
                                        }
                                        Err(e) => this.crew.problem = Some(e),
                                    }
                                    cx.notify();
                                })))
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_mate_panel(&self, bot: &BotProfile, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mate = Mate::of(bot);
        let own = Kind::from_id(&bot.id).is_none();
        let label = |s: &str| div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.muted).child(tr(s));
        let block = |s: &str| div().flex().flex_col().gap(px(6.)).child(label(s));
        div()
            .id("crew-panel")
            .absolute()
            .top(px(0.))
            .right(px(14.))
            .w(px(300.))
            .max_h(gpui::relative(0.97))
            .overflow_y_scroll()
            .occlude()
            .p(px(16.))
            .rounded(px(20.))
            .bg(t.composer)
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::BOLD).text_color(t.text).child(bot.name.clone()))
                    .child(icon_button("crew-panel-close", "close", 14., cx, cx.listener(|this, _, _, cx| this.close_mate_panel(cx)))),
            )
            .child(block("Name").child(field(&self.crew.edit_name, cx).bg(t.hover)))
            .when(own, |d| {
                d.child(block("Role").child(field(&self.crew.edit_role, cx).bg(t.hover))).child(block("Runs as").child(div().flex().flex_wrap().gap(px(4.)).children(Kind::ALL.iter().enumerate().map(|(i, kind)| {
                    let (kind, on) = (*kind, mate.kind == *kind);
                    div()
                        .id(("crew-kind", i))
                        .h(px(28.))
                        .px(px(11.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .when(on, |d| d.bg(t.accent).text_color(t.on_accent))
                        .when(!on, |d| d.text_color(t.soft).hover(|s| s.bg(t.hover)))
                        .child(tr(kind.name()))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_mate_kind(kind, cx)))
                }))))
            })
            .when(crew_pets_enabled(), |d| {
                let look = self.crew.look(&bot);
                let app = cx.entity().downgrade();
                let change = std::rc::Rc::new(move |look: String, _: &mut Window, cx: &mut gpui::App| {
                    let _ = app.update(cx, |app, cx| app.dress_mate(look, cx));
                });
                d.child(crate::wardrobe::picker("crew-look", &look, change, cx))
            })
            .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(t.muted).child(if mate.kind.can_write() { tr("May change files in the project.") } else { tr("Reads only. The engine blocks edits and commands.") }))
            .child(
                block("Model").child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(self.model_selector(cx).unwrap_or_else(|| div().text_size(px(13.)).text_color(t.soft).child(tr("The default model")).into_any_element()))
                        .when(bot.model.is_some(), |d| d.child(self.fold_button("crew-model-reset", tr("Use default"), cx).on_click(cx.listener(|this, _, _, cx| this.set_crew_model(None, cx))))),
                ),
            )
            .child(block("Extra instructions").child(div().id("crew-extra").min_h(px(64.)).max_h(px(120.)).overflow_y_scroll().px(px(14.)).py(px(9.)).rounded(px(14.)).bg(t.hover).text_size(px(13.)).child(self.crew.edit_extra.clone())))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(if own {
                        let sure = self.crew.confirm_remove;
                        div().id("crew-remove").cursor_pointer().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.danger).child(if sure { tr("Remove for good?") } else { tr("Remove") }).on_click(cx.listener(|this, _, _, cx| this.remove_mate(cx))).into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(button("crew-panel-done", tr("Done"), true, cx).on_click(cx.listener(|this, _, _, cx| this.close_mate_panel(cx)))),
            )
            .into_any_element()
    }

    /// `w` and `h` are the room the main area has.
    pub fn render_crew(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        if c.page == Page::Chat {
            return self.render_chat(w, h, window, cx);
        }
        let relay = c.shown();
        let compact = h < 640. || relay.is_some() || w < 700.;
        let legs: Vec<AnyElement> = match relay {
            Some(r) => c.live().and_then(|l| self.render_live(l, cx)).into_iter().chain((0..r.legs.len()).rev().map(|i| self.render_leg(r, i, cx))).collect(),
            None => vec![],
        };
        let top = div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(self.render_headline(compact, cx))
            .child(div().pt(px(if compact { 6. } else { 34. })).child(self.render_stage(w, h, window, cx)))
            .child(div().pt(px(if compact { 14. } else { 34. })).child(self.render_relay_controls(cx)));
        let panel = c.selected.as_ref().filter(|_| c.inspector_open).and_then(|id| c.bots.iter().find(|b| b.id == *id));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .map(|d| if relay.is_none() { d.child(div().flex_1().min_h_0().flex().flex_col().justify_center().pb(px(28.)).child(top)) } else { d.child(top) })
            .when_some(relay, |d, r| {
                let (input, output) = r.tokens();
                d.child(
                    div().id("crew-legs").flex_1().min_h_0().mt(px(14.)).overflow_y_scroll().child(
                        div()
                            .w_full()
                            .max_w(px(720.))
                            .mx_auto()
                            .px(px(28.))
                            .pt(px(8.))
                            .pb(px(46.))
                            .flex()
                            .flex_col()
                            .gap(px(24.))
                            .children(legs)
                            .when(!r.running(), |d| {
                                d.child(div().text_size(px(13.)).line_height(px(20.)).text_color(t.muted).child(r.goal.clone()).when(input + output > 0, |d| {
                                    d.child(div().child(crate::tf!("{input} tokens in, {output} out", input = count(input), output = count(output))))
                                }))
                            }),
                    ),
                )
            })
            .child(self.crew_input(vec![], c.live().is_some(), window, cx))
            .children(panel.map(|bot| self.render_mate_panel(bot, cx)))
            .into_any_element()
    }
}
