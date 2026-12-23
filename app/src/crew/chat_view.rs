//! The crew's group chat. A teammate types here only while its model run is
//! really going, and starts a conversation only about something that happened.

use std::collections::VecDeque;

use gpui::{Focusable, ScrollHandle};

use super::*;
use crate::crew::clock::{self, Local};
use crate::crew::talk::{self, Facts, Feel, Opener, Talk, YOU};
use crate::ui::text_input::{PickDown, PickEnter, PickUp};

const SHOWN: usize = 60;
/// Messages this close together from one person read as one turn.
const TURN_MS: u64 = 5 * 60_000;
/// A pause longer than this gets a time of its own.
const PAUSE_MS: u64 = 60 * 60_000;

/// One answer to give: by whom, and to what.
#[derive(Clone)]
struct Ask {
    bot: String,
    message: String,
    opener: Option<Opener>,
}

/// A model run that is going right now.
struct Answering {
    ask: Ask,
    cancel: Arc<AtomicBool>,
    /// The tool it is using, as the engine reported it.
    /// It stays until the next one, or the line would flicker.
    tool: Option<(String, String)>,
    started: Instant,
}

pub struct Chat {
    talk: Talk,
    shown: usize,
    reply_to: Option<String>,
    /// The message whose reactions are being picked.
    picking: Option<String>,
    run: Option<Answering>,
    queue: VecDeque<Ask>,
    /// Paragraphs of a finished answer that are still to appear.
    later: VecDeque<CrewMessage>,
    /// Things that happened and nobody has said yet.
    news: VecDeque<Opener>,
    failed: Option<(Ask, String)>,
    scroll: ScrollHandle,
    marked: Option<String>,
    /// Whether the newest message stays in view, and where the feed was at the last draw.
    stick: std::cell::Cell<(bool, gpui::Pixels, gpui::Pixels)>,
    /// The highlighted name while an @ is being typed.
    at: usize,
    focus: bool,
    pub(super) talks_first: bool,
    pub(super) own_words: bool,
    seen_ms: u64,
    /// The message that came last, and when, so it can move in.
    fresh: Option<(String, Instant)>,
    pub(super) task_scroll: ScrollHandle,
}

impl Chat {
    pub fn new(cx: &mut Context<VouyApp>) -> Self {
        // Looks for things worth saying. It never draws unless it finds one.
        cx.spawn(async move |this, cx| {
            let mut rounds = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_secs(30)).await;
                rounds += 1;
                let looked = this.update(cx, |app, cx| {
                    app.tell_news(cx);
                    if rounds % 20 == 1 {
                        app.look_for_news(cx);
                    }
                });
                if looked.is_err() {
                    return;
                }
            }
        })
        .detach();
        let settings = Settings::load();
        Self {
            talk: Talk::default(),
            shown: SHOWN,
            reply_to: None,
            picking: None,
            run: None,
            queue: VecDeque::new(),
            later: VecDeque::new(),
            news: VecDeque::new(),
            failed: None,
            scroll: ScrollHandle::new(),
            marked: None,
            stick: std::cell::Cell::new((true, px(0.), px(0.))),
            at: 0,
            focus: false,
            talks_first: settings.talks_first(),
            own_words: settings.own_words(),
            seen_ms: settings.seen_ms(),
            fresh: None,
            task_scroll: ScrollHandle::new(),
        }
    }

    /// Called before each draw. The feed moved while its length stayed the same
    /// only if the person scrolled, so anything else that changes the room
    /// around it leaves the newest message in view.
    fn follow(&self) {
        let (mut stick, was, long) = self.stick.get();
        let (now, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
        if max == long && now != was {
            stick = max + now < px(40.);
        }
        self.stick.set((stick, now, max));
        if stick {
            self.scroll.scroll_to_bottom();
        }
    }

    fn stick(&self, on: bool) {
        let (_, now, max) = self.stick.get();
        self.stick.set((on, now, max));
    }

    fn add(&mut self, m: CrewMessage) {
        if m.from_bot.is_none() {
            self.stick(true);
        }
        self.fresh = Some((m.id.clone(), Instant::now()));
        self.talk.push(m);
    }

    /// Who is writing now, or about to send the rest of an answer.
    pub(super) fn typing_bot(&self) -> Option<&str> {
        self.run.as_ref().map(|r| r.ask.bot.as_str()).or_else(|| self.later.front()?.from_bot.as_deref())
    }

    pub(super) fn stop_picking(&mut self) -> bool {
        self.picking.take().is_some()
    }
}

impl CrewState {
    /// Messages teammates started that the person hasn't looked at.
    pub fn unread(&self) -> usize {
        self.chat.talk.messages.iter().filter(|m| m.first && m.ts_ms > self.chat.seen_ms).count()
    }
}

/// What the names in the list are for while an @ is being typed at the end.
fn typed_name(text: &str) -> Option<&str> {
    let (before, name) = text.rsplit_once('@')?;
    (!before.ends_with(|c: char| c.is_alphanumeric()) && name.chars().count() < 24 && !name.contains(['\n', '.', ',', '!', '?'])).then_some(name)
}

impl VouyApp {
    pub(super) fn open_chat(&mut self, cx: &mut Context<Self>) {
        self.crew.page = Page::Chat;
        self.crew.chat.focus = true;
        self.crew.chat.stick(true);
        // Only a chat that is standing still is read again, so nothing on screen is lost.
        if self.crew.chat.run.is_none() && self.crew.chat.later.is_empty() {
            self.crew.chat.talk = crew::load_talk();
        }
        self.seen_chat();
        self.look_for_news(cx);
        self.aim(cx);
        cx.notify();
    }

    pub(super) fn focus_crew_input(&mut self) {
        self.crew.chat.focus = true;
    }

    pub(super) fn take_crew_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.crew.chat.focus {
            let handle = self.crew.input.focus_handle(cx);
            // Taken after this frame, once the field is on screen.
            cx.on_next_frame(window, move |this, window, cx| {
                if std::mem::take(&mut this.crew.chat.focus) {
                    window.focus(&handle, cx);
                }
            });
        }
    }

    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        self.crew.chat.at = 0;
        self.aim(cx);
    }

    /// Whoever would answer what is in the input now.
    pub(super) fn answers_draft(&self, cx: &Context<Self>) -> Option<String> {
        let c = &self.crew;
        let quoted = c.chat.reply_to.as_deref().and_then(|id| c.chat.talk.find(id));
        talk::who_answers(c.input.read(cx).text(), &c.bots, &c.lineup, quoted, &c.chat.talk, crew::now_ms()).into_iter().next()
    }

    fn seen_chat(&mut self) {
        if self.crew.unread() > 0 {
            self.crew.chat.seen_ms = crew::now_ms();
            let now = self.crew.chat.seen_ms;
            let _ = Settings::edit(|s| s.set_seen(now));
        }
    }

    /// Puts a message in the log and on screen.
    fn post(&mut self, m: CrewMessage) {
        if let Err(e) = crew::append_message("", m.clone()) {
            self.crew.problem = Some(crate::tf!("This message could not be saved: {error}", error = e));
        }
        self.crew.chat.add(m);
        if self.crew.open && self.crew.page == Page::Chat {
            self.seen_chat();
        }
    }

    fn show_the_rest(&mut self) {
        while let Some(m) = self.crew.chat.later.pop_front() {
            self.crew.chat.add(m);
        }
    }

    pub(super) fn say(&mut self, cx: &mut Context<Self>) {
        let text = self.crew.input.read(cx).text().trim().to_string();
        if text.is_empty() && self.crew.attachments.is_empty() {
            return;
        }
        let over = text.chars().count().saturating_sub(talk::MESSAGE_CAP);
        if over > 0 {
            self.crew.problem = Some(crate::tf!("This message is {n} characters too long. Put the details in a file and attach it.", n = over));
            return cx.notify();
        }
        self.crew.problem = None;
        self.show_the_rest();
        self.crew.input.update(cx, |i, cx| i.clear(cx));
        let mut m = crew::new_message(None, None, text);
        m.files = std::mem::take(&mut self.crew.attachments);
        m.reply_to = self.crew.chat.reply_to.take();
        let c = &self.crew;
        let quoted = m.reply_to.as_deref().and_then(|id| c.chat.talk.find(id));
        let who = talk::who_answers(&m.text, &c.bots, &c.lineup, quoted, &c.chat.talk, m.ts_ms);
        if let [one] = &who[..] {
            m.forwarded_to = Some(one.clone());
        }
        let id = m.id.clone();
        self.post(m);
        let chat = &mut self.crew.chat;
        chat.failed = None;
        chat.picking = None;
        chat.news.clear();
        // Whoever is typing and gets another message starts over with both.
        if chat.run.as_ref().is_some_and(|r| r.ask.opener.is_some() || who.contains(&r.ask.bot)) {
            self.hush();
        }
        let chat = &mut self.crew.chat;
        chat.queue.retain(|a| !who.contains(&a.bot));
        chat.queue.extend(who.into_iter().map(|bot| Ask { bot, message: id.clone(), opener: None }));
        self.next_answer(cx);
        cx.notify();
    }

    /// Ends the run that is going. Its engine stops on its own thread.
    fn hush(&mut self) {
        if let Some(run) = self.crew.chat.run.take() {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn stop_answers(&mut self, cx: &mut Context<Self>) {
        self.crew.chat.queue.clear();
        self.hush();
        self.show_the_rest();
        cx.notify();
    }

    fn next_answer(&mut self, cx: &mut Context<Self>) {
        self.aim(cx);
        if self.crew.chat.run.is_some() || !self.crew.chat.later.is_empty() {
            return;
        }
        let Some(ask) = self.crew.chat.queue.pop_front() else { return };
        let Some(bot) = self.crew.bots.iter().find(|b| b.id == ask.bot).cloned() else { return self.next_answer(cx) };
        let message = self.crew.chat.talk.find(&ask.message).cloned();
        if message.is_none() && ask.opener.is_none() {
            return self.next_answer(cx);
        }
        let model = bot.model.clone().or_else(|| self.config("model").map(|m| m.current.clone())).filter(|m| !m.is_empty());
        let project = self.crew.project.clone().filter(|p| std::path::Path::new(p).is_dir());
        let live = self.crew.run.as_ref().map(|r| r.relay.clone());
        let (talk, cast, opener) = (self.crew.chat.talk.clone(), self.crew.bots.clone(), ask.opener.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        self.crew.chat.run = Some(Answering { ask, cancel: cancel.clone(), tool: None, started: Instant::now() });
        self.crew.chat.failed = None;
        self.type_along(cancel.clone(), cx);

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Result<RunEvent, crew::Run>>();
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let last = || relay::load_all_in(&relay::relays_dir()).into_iter().find(|r| Some(&r.cwd) == project.as_ref() && live.as_ref().is_none_or(|l| l.id != r.id));
            let facts = Facts {
                running: live.as_ref().map(talk::relay_facts),
                relay: last().map(|r| talk::relay_facts(&r)),
                work: project.as_ref().and_then(|p| relay::uncommitted(std::path::Path::new(p))).and_then(|w| talk::work_facts(&w)),
                project: project.clone(),
            };
            let prompt = match (&opener, &message) {
                (Some(o), _) => o.prompt(&facts, &talk, &cast),
                (None, Some(m)) => talk::prompt(&facts, &talk, &cast, m),
                (None, None) => return,
            };
            let images = message.map(|m| m.files).unwrap_or_default();
            let cwd = match project {
                Some(p) => std::path::PathBuf::from(p),
                None => crew::empty_desk(),
            };
            let cmd = crew::build_chat_command(model.as_deref(), &cwd, &talk::system(&bot, &cast), &prompt, &images);
            let events = tx.clone();
            let run = crew::run_engine(cmd, true, flag, move |e| {
                let _ = events.unbounded_send(Ok(e));
            });
            let _ = tx.unbounded_send(Err(run));
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(message) = rx.next().await {
                let _ = this.update(cx, |app, cx| {
                    let Some(run) = app.crew.chat.run.as_mut().filter(|r| Arc::ptr_eq(&r.cancel, &cancel)) else { return };
                    match message {
                        Ok(RunEvent::ToolStart { name, target, .. }) => run.tool = Some((name, target)),
                        Ok(RunEvent::ToolDone { .. }) => {}
                        Err(done) => app.answered(done, cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Moves the typing dots, and only while this run is going and on screen.
    fn type_along(&self, cancel: Arc<AtomicBool>, cx: &mut Context<Self>) {
        if crate::config::reduced_motion_enabled() || cx.reduce_motion() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(80)).await;
                let going = this.update(cx, |app, cx| {
                    let chat = &app.crew.chat;
                    let going = chat.run.as_ref().map_or(!chat.later.is_empty(), |r| Arc::ptr_eq(&r.cancel, &cancel));
                    if going && app.crew.open && app.crew.page == Page::Chat {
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
    }

    fn answered(&mut self, done: crew::Run, cx: &mut Context<Self>) {
        let Some(Answering { ask, .. }) = self.crew.chat.run.take() else { return };
        let name = self.crew.bots.iter().find(|b| b.id == ask.bot).map(|b| b.name.clone()).unwrap_or_default();
        let reply = talk::parse_reply(&done.text, &name);
        if let Some(opener) = ask.opener {
            // The plain sentence is always true, so it stands in for a failed or odd one.
            let text = if done.error.is_none() && !reply.parts.is_empty() { reply.parts.join("\n\n") } else { opener.text.clone() };
            self.post_first(Opener { text, ..opener });
            return self.next_answer(cx);
        }
        let empty = reply.parts.is_empty() && reply.feel.is_none() && reply.task.is_none();
        if let Some(why) = done.error.or_else(|| empty.then(|| tr("The answer was empty."))) {
            self.crew.chat.failed = Some((ask, why));
            return self.next_answer(cx);
        }
        // The model likes to react more than people do.
        let feel = reply.feel.filter(|_| reply.parts.is_empty() || !self.crew.chat.talk.reacted_enough());
        let felt = feel.is_some();
        if let Some(feel) = feel {
            self.react(&ask.message, &ask.bot, Some(feel));
        }
        let mut parts = reply.parts;
        if parts.is_empty() && reply.task.is_some() {
            parts.push(tr("I can start on this:"));
        }
        // A quote helps only when something else was said in between.
        let between = self.crew.chat.talk.messages.last().is_some_and(|m| m.id != ask.message);
        let count = parts.len();
        for (i, text) in parts.into_iter().enumerate() {
            let mut m = crew::new_message(Some(ask.bot.clone()), None, text);
            m.reply_to = (i == 0 && between).then(|| ask.message.clone());
            m.task = reply.task.clone().filter(|_| i + 1 == count);
            // After a reaction the words still have to be typed.
            if i == 0 && !felt {
                self.post(m);
            } else {
                if let Err(e) = crew::append_message("", m.clone()) {
                    self.crew.problem = Some(crate::tf!("This message could not be saved: {error}", error = e));
                }
                self.crew.chat.later.push_back(m);
            }
        }
        if self.crew.chat.later.is_empty() {
            return self.next_answer(cx);
        }
        cx.spawn(async move |this, cx| {
            loop {
                let wait = this.update(cx, |app, _| app.crew.chat.later.front().map(|m| talk::typing_ms(&m.text, &m.id)));
                let Ok(Some(wait)) = wait else { return };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                let more = this.update(cx, |app, cx| {
                    if let Some(m) = app.crew.chat.later.pop_front() {
                        // Files keep the time it was written, the chat the time it was sent.
                        app.crew.chat.add(m);
                        if app.crew.open && app.crew.page == Page::Chat {
                            app.seen_chat();
                        }
                    }
                    app.next_answer(cx);
                    cx.notify();
                    !app.crew.chat.later.is_empty()
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn react(&mut self, id: &str, by: &str, with: Option<Feel>) {
        if let Err(e) = crew::append_reaction(id, by, with) {
            self.crew.problem = Some(crate::tf!("This reaction could not be saved: {error}", error = e));
        }
        self.crew.chat.talk.react(id, by, with, crew::now_ms());
    }

    /// The same reaction again takes it back.
    fn toggle_reaction(&mut self, id: &str, feel: Feel, cx: &mut Context<Self>) {
        let has = self.crew.chat.talk.find(id).is_some_and(|m| m.reactions.contains(&(YOU.to_string(), feel)));
        self.react(id, YOU, (!has).then_some(feel));
        self.crew.chat.picking = None;
        cx.notify();
    }

    fn reply_to(&mut self, id: String, cx: &mut Context<Self>) {
        self.crew.chat.reply_to = Some(id);
        self.crew.chat.picking = None;
        self.crew.chat.focus = true;
        self.aim(cx);
        cx.notify();
    }

    fn jump_to(&mut self, id: &str, cx: &mut Context<Self>) {
        let chat = &mut self.crew.chat;
        let Some(at) = chat.talk.messages.iter().rposition(|m| m.id == id) else { return };
        let total = chat.talk.messages.len();
        chat.shown = chat.shown.max(total - at + 2);
        let first = total.saturating_sub(chat.shown);
        chat.stick(false);
        // The first row in the feed is the button for older messages.
        chat.scroll.scroll_to_top_of_item(at - first + 1);
        chat.marked = Some(id.to_string());
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1400)).await;
            let _ = this.update(cx, |app, cx| {
                if app.crew.chat.marked.as_ref() == Some(&id) {
                    app.crew.chat.marked = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Drops what somebody who left was about to say.
    pub(super) fn forget_asks(&mut self, bot: &str, cx: &mut Context<Self>) {
        let chat = &mut self.crew.chat;
        chat.queue.retain(|a| a.bot != bot);
        chat.news.retain(|o| o.bot != bot);
        chat.failed = chat.failed.take().filter(|f| f.0.bot != bot);
        if chat.run.as_ref().is_some_and(|r| r.ask.bot == bot) {
            self.hush();
            self.next_answer(cx);
        }
    }

    fn call_name(&mut self, name: &str, cx: &mut Context<Self>) {
        self.crew.input.update(cx, |i, cx| {
            let text = i.text().to_string();
            let kept = match typed_name(&text) {
                Some(half) => text[..text.len() - half.len() - 1].to_string(),
                None if text.is_empty() || text.ends_with(char::is_whitespace) => text,
                None => format!("{text} "),
            };
            i.set_text(format!("{kept}@{name} "), cx);
        });
        self.crew.chat.focus = true;
        cx.notify();
    }

    fn name_choices(&self, cx: &Context<Self>) -> Vec<String> {
        let Some(typed) = typed_name(self.crew.input.read(cx).text()).map(str::to_lowercase) else { return vec![] };
        let everyone = tr("everyone");
        let names = self.crew.bots.iter().map(|b| b.name.clone()).chain([everyone]);
        names.filter(|n| n.to_lowercase().starts_with(&typed) && n.to_lowercase() != typed).take(8).collect()
    }

    /// Opens the form for a team task with words from the chat in it.
    fn offer_task(&mut self, goal: String, about: String, cx: &mut Context<Self>) {
        let files = self.crew.chat.talk.find(&about).map(|m| m.files.clone()).unwrap_or_default();
        self.crew.chat.picking = None;
        self.menu = None;
        self.new_draft(goal, files, Some(about), cx);
    }

    /// The person's goal shows up in the chat, wherever the relay was started.
    pub(super) fn chat_relay_started(&mut self, relay: &Relay, about: Option<String>) {
        let mut m = crew::new_message(None, None, relay.goal.clone());
        m.about = Some(relay.id.clone());
        m.reply_to = about;
        m.files = relay.attached.clone();
        self.post(m);
    }

    pub(super) fn chat_leg_done(&mut self, relay: &Relay) {
        if let Some((bot, text)) = talk::leg_message(relay) {
            let mut m = crew::new_message(Some(bot), None, text);
            m.about = Some(relay.id.clone());
            self.post(m);
        }
    }

    pub(super) fn chat_relay_ended(&mut self, relay: &Relay, cx: &mut Context<Self>) {
        self.crew.chat.news.extend(talk::relay_opener(relay));
        self.tell_news(cx);
    }

    /// Says the oldest piece of news, if the rules allow it right now.
    fn tell_news(&mut self, cx: &mut Context<Self>) {
        let chat = &self.crew.chat;
        if chat.news.is_empty() || chat.run.is_some() || !chat.later.is_empty() || !chat.queue.is_empty() {
            return;
        }
        if !chat.talks_first || !crate::config::crew_beta_enabled() {
            return self.crew.chat.news.clear();
        }
        let typing = !self.crew.input.read(cx).is_empty() || !self.input.read(cx).is_empty();
        if typing || self.crew.run.is_some() {
            return;
        }
        let Some(mut opener) = self.crew.chat.news.pop_front() else { return };
        // Whoever would say it may have left the crew.
        if !self.crew.bots.iter().any(|b| b.id == opener.bot) {
            let Some(other) = self.crew.bots.first() else { return };
            opener.bot = other.id.clone();
        }
        // What can't be said now is dropped, or it would come out stale.
        if !self.crew.chat.talk.may_talk_first(crew::now_ms(), false) || self.crew.chat.talk.told_about(&opener.about) {
            return;
        }
        if self.crew.chat.own_words {
            self.crew.chat.queue.push_back(Ask { bot: opener.bot.clone(), message: String::new(), opener: Some(opener) });
            return self.next_answer(cx);
        }
        self.post_first(opener);
        cx.notify();
    }

    fn post_first(&mut self, o: Opener) {
        let mut m = crew::new_message(Some(o.bot), None, o.text);
        m.first = true;
        m.about = Some(o.about);
        self.post(m);
    }

    /// Checks the project folder and the last relay for something worth saying.
    fn look_for_news(&mut self, cx: &mut Context<Self>) {
        if !self.crew.chat.talks_first || !self.crew.chat.news.is_empty() || !crate::config::crew_beta_enabled() {
            return;
        }
        let project = self.crew.project.clone().or_else(|| Settings::load().project());
        let live = self.crew.run.as_ref().map(|r| r.relay.id.clone());
        let fresh = self.crew.bots.is_empty();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let talk = fresh.then(crew::load_talk);
                    let cut = relay::load_all_in(&relay::relays_dir()).first().filter(|r| live.as_ref() != Some(&r.id)).and_then(talk::cut_off_opener);
                    let work = project.and_then(|p| talk::work_opener(&relay::uncommitted(std::path::Path::new(&p))?, &crate::threads::display_name(&p), &p, crew::now_ms()));
                    (talk, [cut, work])
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                // Crew was never opened, so its people and its chat aren't loaded yet.
                if let Some(talk) = found.0
                    && app.crew.bots.is_empty()
                {
                    app.crew.refresh_cast();
                    app.crew.chat.talk = talk;
                }
                let chat = &mut app.crew.chat;
                let new: Vec<Opener> = found.1.into_iter().flatten().filter(|o| !chat.talk.told_about(&o.about)).collect();
                if chat.news.is_empty() {
                    chat.news.extend(new);
                }
                app.tell_news(cx);
            });
        })
        .detach();
    }

    pub(super) fn set_talk_flag(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
        self.crew.problem = Settings::edit(|s| s.set_flag(key, on)).err();
        match key {
            "talks_first" => self.crew.chat.talks_first = on,
            _ => self.crew.chat.own_words = on,
        }
        if !on && self.crew.chat.run.as_ref().is_some_and(|r| r.ask.opener.is_some()) {
            self.hush();
        }
        cx.notify();
    }

    /// The team task that is running, while the chat goes on.
    fn running_task(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let live = self.crew.run.as_ref()?;
        let mate = live.relay.runner()?;
        let line = if live.cancel.load(Ordering::Relaxed) { tr("Stopping") } else { doing(mate, &live.relay) };
        let id = live.relay.id.clone();
        Some(
            div()
                .mb(px(8.))
                .pl(px(8.))
                .pr(px(6.))
                .py(px(6.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(18.))
                .bg(t.composer)
                .child(self.head_doing(&mate.id, 28., Some(("crew-running-face".into(), "work")), cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_size(px(13.)).line_height(px(17.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(live.relay.heading()))
                        .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(t.muted).child(line)),
                )
                .child(div().flex_none().text_size(px(12.)).text_color(t.muted).child(duration(live.relay.ms() + live.started.elapsed().as_millis() as u64)))
                .child(button("crew-bar-open", tr("Open"), false, cx).on_click(cx.listener(move |this, _, _, cx| this.open_relay(id.clone(), cx))))
                .child(icon_button("crew-bar-stop", "stop", 15., cx, cx.listener(|this, _, _, cx| this.cancel_crew(cx))).tooltip(crate::studio::ui::tip(tr("Stop"))))
                .into_any_element(),
        )
    }

    fn one_line(m: &CrewMessage) -> String {
        relay::clip(&talk::shown_text(m).replace(['`', '*'], "").split_whitespace().collect::<Vec<_>>().join(" "), 120)
    }

    /// The words a message answers, small and quiet above it.
    fn quote(&self, i: usize, quoted: &CrewMessage, mine: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let jump = quoted.id.clone();
        div()
            .id(("quote", i))
            .max_w(px(360.))
            .min_w_0()
            .mb(px(-9.))
            .pb(px(13.))
            .pt(px(6.))
            .px(px(12.))
            .rounded(px(16.))
            .bg(t.hover)
            .cursor_pointer()
            .hover(|s| s.bg(t.selected))
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(t.muted)
            .when(mine, |d| d.mr(px(6.)))
            .when(!mine, |d| d.ml(px(6.)))
            .child(div().flex().items_center().gap(px(5.)).child(icon("crew-reply", 11., t.muted)).child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(t.soft).child(self.speaker_name(quoted))))
            .child(div().truncate().child(Self::one_line(quoted)))
            .on_click(cx.listener(move |this, _, _, cx| this.jump_to(&jump, cx)))
            .into_any_element()
    }

    fn speaker_name(&self, m: &CrewMessage) -> String {
        match &m.from_bot {
            Some(id) => self.crew.name_of(id),
            None if talk::from_vouy(m) => "Vouy".into(),
            None => tr("You"),
        }
    }

    /// Who felt what, on the corner of the bubble.
    fn feelings(&self, i: usize, m: &CrewMessage, mine: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let mut feels: Vec<Feel> = vec![];
        for (_, f) in &m.reactions {
            if !feels.contains(f) {
                feels.push(*f);
            }
        }
        if feels.is_empty() {
            return None;
        }
        let names: Vec<String> = m.reactions.iter().map(|(who, f)| format!("{} {}", f.emoji(), if who == YOU { tr("You") } else { self.crew.name_of(who) })).collect();
        let own = m.reactions.iter().any(|(who, _)| who == YOU);
        let id = m.id.clone();
        let pill = div()
            .id(("felt", i))
            .h(px(22.))
            .min_w(px(22.))
            .px(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .rounded_full()
            .bg(if own { t.canvas.blend(gpui::Hsla::from(gpui::rgb(BLUE)).opacity(0.28)) } else { t.menu })
            .cursor_pointer()
            .text_size(px(12.))
            .children(feels.into_iter().map(|f| div().child(f.emoji())))
            .when(m.reactions.len() > 1, |d| d.child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(t.soft).child(m.reactions.len().to_string())))
            .tooltip(crate::studio::ui::tip(names.join("   ")))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.crew.chat.picking = Some(id.clone());
                cx.notify();
            }));
        // The rim in the page's color lifts it off the bubble.
        let badge = div().absolute().top(px(-14.)).p(px(2.)).rounded_full().bg(t.canvas).child(pill);
        Some(if mine { badge.left(px(-12.)) } else { badge.right(px(-12.)) }.into_any_element())
    }

    /// The emoji to pick from, above the bubble.
    fn feel_picker(&self, i: usize, m: &CrewMessage, mine: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mine_now = m.reactions.iter().find(|(who, _)| who == YOU).map(|(_, f)| *f);
        let row = Feel::ALL.into_iter().map(|feel| {
            let id = m.id.clone();
            div()
                .id(SharedString::from(format!("feel-{i}-{}", feel.key())))
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(px(20.))
                .when(mine_now == Some(feel), |d| d.bg(t.selected))
                .hover(|s| s.bg(t.hover).text_size(px(23.)))
                .child(feel.emoji())
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_reaction(&id, feel, cx)))
        });
        let pill = div().p(px(4.)).flex().rounded_full().bg(t.menu).occlude().children(row).on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.crew.chat.picking = None;
            cx.notify();
        }));
        // The rim keeps it apart from the bubbles it lies over.
        let pill = crate::ui::appear(SharedString::from(format!("feel-in-{}", m.id)), div().p(px(3.)).rounded_full().bg(t.canvas).child(pill), 5.);
        div()
            .h(px(0.))
            .map(|d| if mine { d.flex().justify_end() } else { d })
            .child(deferred(anchored().anchor(gpui::Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().pb(px(6.)).child(pill))).priority(1))
            .into_any_element()
    }

    /// Round buttons beside the bubble. They show while the pointer is on the row.
    fn message_actions(&self, i: usize, m: &CrewMessage, mine: bool, group: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let key = format!("crew-more-{}", m.id);
        let menu_open = self.menu.as_deref() == Some(key.as_str());
        let held = menu_open || self.crew.chat.picking.as_deref() == Some(m.id.as_str());
        let (pick, reply) = (m.id.clone(), m.id.clone());
        let words = talk::shown_text(m).to_string();
        let menu = menu_open.then(|| {
            let (copy, goal, about) = (words.clone(), words.clone(), m.id.clone());
            let row = |id: &'static str, picture: &'static str, label: String| menu_item(id, "", false, cx).child(div().absolute().left(px(9.)).flex().items_center().gap(px(9.)).child(icon(picture, 14., t.muted)).child(label)).relative();
            let list = div()
                .w(px(190.))
                .p(px(5.))
                .rounded(px(16.))
                .bg(t.menu)
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .child(row("crew-copy", "copy", tr("Copy")).on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
                    this.menu = None;
                    cx.notify();
                })))
                .child(row("crew-make-task", "todo", tr("Make it a team task")).on_click(cx.listener(move |this, _, _, cx| this.offer_task(goal.clone(), about.clone(), cx))));
            deferred(anchored().anchor(gpui::Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(div().pt(px(4.)).child(list))).priority(1)
        });
        let round = |b: gpui::Stateful<gpui::Div>| b.rounded_full();
        let mut buttons = vec![
            round(icon_button(("crew-react", i), "crew-react", 17., cx, cx.listener(move |this, _, _, cx| {
                this.crew.chat.picking = Some(pick.clone());
                cx.notify();
            })))
            .into_any_element(),
            round(icon_button(("crew-reply", i), "crew-reply", 17., cx, cx.listener(move |this, _, _, cx| this.reply_to(reply.clone(), cx)))).into_any_element(),
            div()
                .child(round(icon_button(("crew-more", i), "more", 17., cx, cx.listener(move |this, _, _, cx| {
                    this.menu = (!menu_open).then(|| key.clone());
                    cx.notify();
                }))))
                .child(div().map(|d| if mine { d.flex().justify_end() } else { d }).children(menu))
                .into_any_element(),
        ];
        if mine {
            buttons.reverse();
        }
        div().flex_none().flex().items_center().when(!held, |d| d.invisible().group_hover(group.clone(), |s| s.visible())).children(buttons).into_any_element()
    }

    /// The person's team task, as a card that opens it.
    fn task_card(&self, i: usize, m: &CrewMessage, id: String, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let past = c.past.iter().find(|p| p.id == id);
        let live = c.run.as_ref().filter(|r| r.relay.id == id);
        let title = live.map(|l| l.relay.heading()).or_else(|| past.map(|p| p.title.clone())).unwrap_or_else(|| Self::one_line(m));
        let state = if live.is_some() { Some(State::Running) } else { past.map(|p| p.state.clone()) };
        let (picture, word, ink) = state.map(|s| state_look(&s, &t)).unwrap_or(("todo", tr("Team task"), t.muted));
        let line = live.and_then(|l| Some(doing(l.relay.runner()?, &l.relay))).unwrap_or(word);
        let who: Vec<String> = past.map(|p| p.who.iter().take(4).cloned().collect()).unwrap_or_default();
        div()
            .id(("crew-task", i))
            .w(px(360.))
            .max_w_full()
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(18.))
            .bg(t.composer)
            .cursor_pointer()
            .hover(|s| s.bg(t.menu))
            .child(div().size(px(38.)).flex_none().flex().items_center().justify_center().rounded(px(12.)).bg(ink.opacity(0.14)).child(icon(picture, 19., ink)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(title))
                    .child(div().truncate().text_size(px(12.5)).line_height(px(17.)).text_color(t.muted).child(line)),
            )
            .child(self.heads(&who, 24., t.composer, cx))
            .on_click(cx.listener(move |this, _, _, cx| this.open_relay(id.clone(), cx)))
            .into_any_element()
    }

    /// One message with its quote, its reactions and what can be done with it.
    /// `opens` and `ends` say whether it is the first or last of a group.
    fn render_message(&self, i: usize, opens: bool, ends: bool, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let m = &c.chat.talk.messages[i];
        let vouy = talk::from_vouy(m);
        let mine = m.from_bot.is_none() && !vouy;
        let group = SharedString::from(format!("say-{i}"));
        let row = div().w_full().max_w(px(720.)).mx_auto().px(px(28.)).pt(px(if opens { 14. } else { 2. })).group(group.clone()).flex().items_end().gap(px(9.));
        if let Some(id) = m.about.as_ref().filter(|a| m.from_bot.is_none() && a.starts_with("relay-")) {
            return row.justify_end().child(self.task_card(i, m, id.clone(), cx)).into_any_element();
        }
        let marked = c.chat.marked.as_deref() == Some(m.id.as_str());
        let picking = c.chat.picking.as_deref() == Some(m.id.as_str());
        let text = talk::shown_text(m);
        let look = m.from_bot.as_deref().map(|id| c.look_of(id)).unwrap_or_else(|| "vouy".into());
        let ink = faces::ink(&look, t.is_dark());
        let wide = (room * 0.74).min(480.);

        let reactions = self.feelings(i, m, mine, cx);
        let large = only_emoji(text);
        let body = (!text.trim().is_empty()).then(|| {
            let (big, small) = (px(18.), px(6.));
            div()
                .max_w_full()
                .overflow_hidden()
                .map(|d| {
                    if large {
                        return d.py(px(2.)).text_size(px(36.)).line_height(px(44.)).child(text.trim().to_string());
                    }
                    let d = d.px(px(14.)).py(px(8.)).rounded(big).text_size(px(14.)).line_height(px(21.));
                    // Bubbles of one group share a straighter side, like one block.
                    if mine {
                        let fill: gpui::Hsla = if t.accent.s < 0.15 { gpui::rgb(BLUE).into() } else { t.accent };
                        let over = if t.accent.s < 0.15 { gpui::white() } else { t.on_accent };
                        d.bg(fill).text_color(over).when(!opens, |d| d.rounded_tr(small)).when(!ends, |d| d.rounded_br(small)).child(text.to_string())
                    } else {
                        d.bg(t.bubble.blend(ink.opacity(if t.is_dark() { 0.09 } else { 0.07 }))).text_color(t.text).when(!opens, |d| d.rounded_tl(small)).when(!ends, |d| d.rounded_bl(small)).child(markdown::render(text, &t, 14.))
                    }
                })
                .when(marked, |d| d.opacity(0.6))
        });
        let actions = self.message_actions(i, m, mine, &group, cx);
        let has_quote = m.reply_to.as_deref().and_then(|id| c.chat.talk.find(id));
        let quoted = has_quote.map(|q| self.quote(i, q, mine, cx));
        let files = (!m.files.is_empty()).then(|| div().pt(px(4.)).flex().flex_wrap().gap(px(5.)).when(mine, |d| d.justify_end()).children(m.files.iter().map(|f| self.file_pill(f, cx)).collect::<Vec<_>>()));
        let picker = picking.then(|| self.feel_picker(i, m, mine, cx));
        let bubble = div().relative().min_w_0().max_w(px(wide)).children(body).children(reactions);
        let line = div().max_w_full().flex().items_center().gap(px(8.)).when(!m.reactions.is_empty(), |d| d.pt(px(12.)));
        let line = if mine { line.child(actions).child(bubble) } else { line.child(bubble).child(actions) };

        // An offer is gone once somebody acted on it.
        let taken = c.chat.talk.messages[i + 1..].iter().any(|x| x.about.is_some() && x.reply_to.as_deref() == Some(m.id.as_str()));
        let offer = m.task.clone().filter(|_| !taken).map(|goal| {
            let (id, words) = (m.id.clone(), goal.clone());
            div()
                .mt(px(6.))
                .w(px(wide.min(400.)))
                .p(px(12.))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .rounded(px(18.))
                .bg(t.composer)
                .child(div().w_full().flex().gap(px(9.)).child(icon("todo", 16., ink).mt(px(2.))).child(div().flex_1().min_w_0().text_size(px(13.5)).line_height(px(20.)).text_color(t.text).child(words)))
                .child(button(("crew-offer", i), tr("Make it a team task"), true, cx).on_click(cx.listener(move |this, _, _, cx| this.offer_task(goal.clone(), id.clone(), cx))))
        });
        let name = (!mine && opens).then(|| {
            let time = clock::local(m.ts_ms).map(|l| l.time).unwrap_or_default();
            div().pl(px(14.)).pb(px(4.)).flex().items_baseline().gap(px(7.)).child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(ink).child(self.speaker_name(m))).child(div().text_size(px(11.5)).text_color(t.muted).child(time))
        });
        let column = div().flex_1().min_w_0().flex().flex_col().map(|d| if mine { d.items_end() } else { d.items_start() }).children(name).children(quoted).children(picker).child(line).children(files).children(offer);
        let seen = (mine && i + 1 == c.chat.talk.messages.len()).then(|| self.seen_line(m, cx)).flatten();
        let column = column.children(seen);
        if mine {
            return row.child(column).into_any_element();
        }
        let face = match (&m.from_bot, ends) {
            (_, false) => div().w(px(32.)).flex_none().into_any_element(),
            (Some(id), _) => self.head(id, 32., cx),
            (None, _) => face("vouy", 32.).into_any_element(),
        };
        row.child(face).child(column).into_any_element()
    }

    /// Under the newest message: who has it in front of them right now. Nobody
    /// reads before their run starts, so it says nothing until then.
    fn seen_line(&self, m: &CrewMessage, cx: &Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let chat = &self.crew.chat;
        let reads = chat.run.as_ref().filter(|r| r.ask.message == m.id).map(|r| r.ask.bot.clone());
        let felt = m.reactions.iter().map(|r| r.0.clone()).find(|who| who != YOU);
        let word = if reads.is_some() || felt.is_some() {
            tr("Seen")
        } else if chat.queue.iter().any(|a| a.message == m.id) {
            tr("Delivered")
        } else {
            return None;
        };
        Some(div().pt(px(4.)).pr(px(4.)).text_size(px(11.5)).text_color(t.muted).child(word).into_any_element())
    }

    /// Moving dots with the face of whoever is writing, and what they are looking
    /// at when they work for it.
    fn render_typing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let chat = &self.crew.chat;
        let id = chat.typing_bot()?.to_string();
        let ink = faces::ink(&self.crew.look_of(&id), t.is_dark());
        let cwd = self.crew.project.clone().unwrap_or_default();
        let since = chat.run.as_ref().map(|r| r.started.elapsed()).unwrap_or_default();
        let still = crate::config::reduced_motion_enabled() || cx.reduce_motion();
        let beat = (crew::now_ms() % 1_000_000) as f32 / 1000.;
        let dots = (0..3).map(|i| {
            let up = if still { 0. } else { (beat * 5.2 - i as f32 * 0.8).sin().max(0.) };
            div().size(px(7.)).rounded_full().bg(ink).relative().top(px(-3.5 * up)).opacity(0.45 + 0.55 * up)
        });
        let work = chat.run.as_ref().and_then(|r| r.tool.as_ref()).map(|(name, target)| {
            let (picture, verb, object) = tool_words(name, target, &cwd);
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(12.5))
                .text_color(t.muted)
                .child(icon(picture, 14., ink))
                .child(div().flex_none().child(verb))
                .child(div().min_w_0().truncate().text_color(t.soft).child(object))
                .child(div().flex_none().child(duration(since.as_millis() as u64)))
        });
        let column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().flex_none().h(px(36.)).px(px(15.)).flex().items_center().gap(px(5.)).rounded(px(18.)).bg(t.bubble.blend(ink.opacity(0.08))).children(dots))
            .children(work);
        Some(div().w_full().max_w(px(720.)).mx_auto().px(px(28.)).pt(px(12.)).flex().items_end().gap(px(9.)).child(self.head_doing(&id, 32., Some(("crew-typing".into(), "work")), cx)).child(column).into_any_element())
    }

    fn render_failed(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let (ask, why) = self.crew.chat.failed.clone()?;
        let name = self.crew.name_of(&ask.bot);
        Some(
            div()
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .px(px(28.))
                .pt(px(14.))
                .flex()
                .items_center()
                .gap(px(9.))
                .child(self.head(&ask.bot, 32., cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_size(px(13.)).line_height(px(19.)).text_color(t.danger).child(crate::tf!("{name} could not answer.", name = name)))
                        .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(t.muted).child(relay::clip(&why, 300))),
                )
                .child(button("crew-ask-again", tr("Try again"), false, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.crew.chat.failed = None;
                    this.crew.chat.queue.push_front(ask.clone());
                    this.next_answer(cx);
                    cx.notify();
                })))
                .into_any_element(),
        )
    }

    /// The input, with the quoted message and the names being offered above it.
    fn chat_composer(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let busy = c.chat.run.is_some() || !c.chat.later.is_empty();
        let names = self.name_choices(cx);
        let picking = !names.is_empty();
        let at = c.chat.at.min(names.len().saturating_sub(1));
        let chosen = names.get(at).cloned();
        let count = names.len();
        let mut above: Vec<AnyElement> = self.running_task(cx).into_iter().collect();
        if picking {
            let rows: Vec<_> = names
                .into_iter()
                .enumerate()
                .map(|(i, name)| {
                    let pick = name.clone();
                    let bot = c.bots.iter().find(|b| b.name == name);
                    let role = bot.map(|b| if Kind::from_id(&b.id).is_some() { tr(&b.role) } else { b.role.clone() }).unwrap_or_default();
                    let picture = match bot {
                        Some(b) => self.head(&b.id, 24., cx),
                        None => div().size(px(24.)).flex_none().flex().items_center().justify_center().child(icon("crew", 16., t.muted)).into_any_element(),
                    };
                    div()
                        .id(("crew-name", i))
                        .h(px(36.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .rounded(px(11.))
                        .cursor_pointer()
                        .map(|d| if i == at { d.bg(t.selected) } else { d.hover(|s| s.bg(t.hover)) })
                        .child(picture)
                        .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(name))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(t.muted).child(role))
                        .on_click(cx.listener(move |this, _, _, cx| this.call_name(&pick, cx)))
                })
                .collect();
            let list = div().w(px(290.)).p(px(5.)).rounded(px(16.)).bg(t.menu).occlude().children(rows);
            above.push(div().h(px(0.)).child(deferred(anchored().anchor(gpui::Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().pb(px(6.)).child(list))).priority(1)).into_any_element());
        }
        if let Some(q) = c.chat.reply_to.as_deref().and_then(|id| c.chat.talk.find(id)) {
            let close = icon_button("crew-quote-close", "close", 12., cx, cx.listener(|this, _, _, cx| {
                this.crew.chat.reply_to = None;
                this.aim(cx);
                cx.notify();
            }));
            above.push(
                div()
                    .pb(px(8.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(icon("crew-reply", 15., t.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(t.text).child(crate::tf!("Replying to {name}", name = self.speaker_name(q))))
                            .child(div().truncate().text_color(t.muted).child(Self::one_line(q))),
                    )
                    .child(close)
                    .into_any_element(),
            );
        }
        self.crew_input(above, busy, window, cx)
            .when(picking, |d| {
                d.key_context("Picker")
                    .on_action(cx.listener(move |this, _: &PickEnter, _, cx| if let Some(name) = &chosen { this.call_name(name, cx) }))
                    .on_action(cx.listener(move |this, _: &PickDown, _, cx| {
                        this.crew.chat.at = (at + 1) % count;
                        cx.notify();
                    }))
                    .on_action(cx.listener(move |this, _: &PickUp, _, cx| {
                        this.crew.chat.at = (at + count - 1) % count;
                        cx.notify();
                    }))
            })
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && !this.close_top(cx) && this.crew.chat.reply_to.take().is_some() {
                    this.aim(cx);
                    cx.notify();
                }
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }

    fn chat_empty(&self, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let small = h < 600. || w < 560.;
        let n = c.bots.len().clamp(1, 6);
        let size = ((w - 80.) / (n as f32 * 0.8)).clamp(48., if small { 72. } else { 112. });
        // A loose row, the middle ones a little higher, like people in a photo.
        let crowd: Vec<AnyElement> = c
            .bots
            .iter()
            .take(6)
            .enumerate()
            .map(|(i, b)| {
                let off = (i as f32 - (n as f32 - 1.) / 2.).abs();
                div()
                    .when(i > 0, |d| d.ml(px(-size * 0.16)))
                    .mt(px(off * size * 0.09))
                    .p(px(3.))
                    .rounded_full()
                    .bg(t.canvas)
                    .child(self.head_doing(&b.id, size, Some((SharedString::from(format!("crew-hello-{}", b.id)), if i % 3 == 1 { "happy" } else { "idle" })), cx))
                    .into_any_element()
            })
            .collect();
        let asks = [(Kind::Keeper, "What changed lately?"), (Kind::Scout, "Where does this app start?"), (Kind::Critic, "What is the biggest risk in this code?")];
        let line = |id: gpui::ElementId, picture: AnyElement, words: String| {
            div()
                .id(id)
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(11.))
                .rounded(px(16.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .child(picture)
                .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(t.soft).child(words))
                .child(icon("chevron-right", 11., t.faint))
        };
        let rows: Vec<AnyElement> = asks
            .into_iter()
            .enumerate()
            .filter_map(|(i, (kind, words))| {
                let bot = c.bots.iter().find(|b| b.id == kind.id())?;
                let (name, words) = (bot.name.clone(), tr(words));
                let text = format!("@{name} {words}");
                Some(
                    line(("crew-hint", i).into(), self.head(&bot.id, 30., cx), words)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.crew.input.update(cx, |i, cx| i.set_text(text.clone(), cx));
                            this.crew.chat.focus = true;
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            })
            .collect();
        let task = line("crew-hint-task".into(), crate::view_tides::tile("todo", BLUE, 30.).rounded_full().into_any_element(), tr("Give them a team task")).on_click(cx.listener(|this, _, _, cx| this.new_draft(String::new(), vec![], None, cx)));
        div()
            .id("crew-empty")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .px(px(24.))
                    .py(px(16.))
                    .child(div().flex().items_start().justify_center().children(crowd))
                    .child(div().pt(px(if small { 14. } else { 22. })).text_center().text_size(px(if small { 22. } else { 28. })).line_height(px(if small { 28. } else { 35. })).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(tr("Say hello to your crew")))
                    .child(div().pt(px(6.)).max_w(px(430.)).text_center().text_size(px(14.)).line_height(px(21.)).text_color(t.muted).child(tr("Ask anything, or type @ to call one teammate. They only change files in a team task.")))
                    .child(div().pt(px(if small { 14. } else { 24. })).w(px(400.)).max_w_full().flex().flex_col().children(rows).child(task)),
            )
            .into_any_element()
    }

    pub(super) fn render_chat(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let chat = &self.crew.chat;
        chat.follow();
        let total = chat.talk.messages.len();
        let body = if total == 0 && chat.typing_bot().is_none() {
            self.chat_empty(w, h, cx)
        } else {
            let first = total.saturating_sub(chat.shown);
            let room = w.min(720.) - 97.;
            let older = if first > 0 {
                div().w_full().flex().justify_center().py(px(8.)).child(self.fold_button("crew-chat-older", tr("Show more"), cx).on_click(cx.listener(|this, _, _, cx| {
                    this.crew.chat.shown += SHOWN;
                    cx.notify();
                })))
            } else {
                div()
            };
            let now = clock::local(crew::now_ms()).unwrap_or_default();
            let calm = crate::config::reduced_motion_enabled() || cx.reduce_motion();
            let all = &chat.talk.messages;
            let rows: Vec<AnyElement> = (first..total)
                .map(|i| {
                    let m = &all[i];
                    let mark = if i == first { clock::local(m.ts_ms).map(|l| time_mark(&l, &now)) } else { gap_mark(&all[i - 1], m, &now) };
                    let opens = i == first || !joins(&all[i - 1], m);
                    let ends = i + 1 == total || !joins(m, &all[i + 1]);
                    let row = self.render_message(i, opens, ends, room, cx);
                    let mark = mark.map(|text| div().w_full().pt(px(22.)).pb(px(4.)).text_center().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(t.muted).child(text));
                    let whole = div().w_full().flex_none().children(mark).child(row);
                    // Only what was just said moves in.
                    if !calm && i + 1 == total && chat.fresh.as_ref().is_some_and(|(id, at)| *id == m.id && at.elapsed().as_millis() < 400) {
                        return crate::ui::appear(SharedString::from(format!("said-{}", m.id)), whole, 10.).into_any_element();
                    }
                    whole.into_any_element()
                })
                .collect();
            let list = div().id("crew-feed").flex_1().min_h_0().overflow_y_scroll().track_scroll(&chat.scroll).child(older).children(rows).children(self.render_typing(cx)).children(self.render_failed(cx)).child(div().h(px(54.)));
            let (max, now_at) = (chat.scroll.max_offset().y, chat.scroll.offset().y);
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list)
                .children(self.fades(now_at, true, cx))
                .when(max > px(0.) && max + now_at > px(60.), |d| {
                    d.child(
                        div().absolute().bottom(px(8.)).left_0().right_0().flex().justify_center().child(
                            div().id("crew-latest").group("crew-latest").size(px(32.)).flex().items_center().justify_center().cursor_pointer().block_mouse_except_scroll().child(icon("arrow-down", 19., t.soft).group_hover("crew-latest", |s| s.text_color(t.text))).on_click(cx.listener(|this, _, _, cx| {
                                this.crew.chat.stick(true);
                                cx.notify();
                            })),
                        ),
                    )
                })
                .into_any_element()
        };
        div().flex_1().min_h_0().flex().flex_col().child(body).child(self.chat_composer(window, cx)).into_any_element()
    }
}

/// Whether two messages in a row read as one group.
fn joins(a: &CrewMessage, b: &CrewMessage) -> bool {
    let task = |m: &CrewMessage| m.from_bot.is_none() && m.about.is_some();
    a.from_bot == b.from_bot && talk::from_vouy(a) == talk::from_vouy(b) && !task(a) && !task(b) && b.ts_ms.saturating_sub(a.ts_ms) <= TURN_MS && clock::local(a.ts_ms).map(|l| l.day) == clock::local(b.ts_ms).map(|l| l.day)
}

fn time_mark(then: &Local, now: &Local) -> String {
    format!("{} {}", clock::day_name(then, now), then.time)
}

/// The day and time between two messages, for a new day or after a long pause.
fn gap_mark(before: &CrewMessage, m: &CrewMessage, now: &Local) -> Option<String> {
    let (a, b) = (clock::local(before.ts_ms)?, clock::local(m.ts_ms)?);
    (a.day != b.day || m.ts_ms.saturating_sub(before.ts_ms) > PAUSE_MS).then(|| time_mark(&b, now))
}

/// A message of one to four emoji and nothing else.
fn only_emoji(text: &str) -> bool {
    let joiner = |c: char| matches!(c, '\u{FE0F}' | '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}');
    let picture = |c: char| matches!(c, '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}');
    let text = text.trim();
    let n = text.chars().filter(|c| !joiner(*c)).count();
    (1..=4).contains(&n) && text.chars().all(|c| joiner(c) || picture(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_offered_only_while_it_is_typed() {
        assert_eq!(typed_name("@"), Some(""));
        assert_eq!(typed_name("hey @Ma"), Some("Ma"));
        assert_eq!(typed_name("@Maker can you look, please"), None);
        assert_eq!(typed_name("me@crew"), None);
        assert_eq!(typed_name("no name"), None);
    }

    #[test]
    fn only_close_messages_from_one_person_join() {
        let say = |from: Option<&str>, ts_ms| CrewMessage { from_bot: from.map(str::to_string), text: "x".into(), ts_ms, ..Default::default() };
        let t = 1_700_000_000_000;
        assert!(joins(&say(Some("a"), t), &say(Some("a"), t + 1000)));
        assert!(!joins(&say(Some("a"), t), &say(Some("b"), t + 1000)));
        assert!(!joins(&say(Some("a"), t), &say(None, t + 1000)));
        assert!(!joins(&say(None, t), &say(None, t + TURN_MS + 1)));
        let task = CrewMessage { about: Some("relay-1".into()), ..say(None, t + 1) };
        assert!(!joins(&say(None, t), &task) && !joins(&task, &say(None, t + 2)));
    }

    #[test]
    fn only_a_few_emoji_alone_are_shown_large() {
        assert!(only_emoji("🎉") && only_emoji(" 👍👍 ") && only_emoji("❤️"));
        assert!(!only_emoji("") && !only_emoji("ok 👍") && !only_emoji("42") && !only_emoji("…") && !only_emoji("你好"));
        assert!(!only_emoji("👍👍👍👍👍👍"));
    }
}
