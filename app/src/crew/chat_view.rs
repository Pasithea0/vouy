//! The crew's group chat. A teammate types here only while its model run is
//! really going, and starts a conversation only about something that happened.

use std::collections::VecDeque;

use gpui::{Focusable, ScrollHandle};

use super::*;
use crate::crew::talk::{self, Facts, Feel, Opener, Talk, YOU};
use crate::ui::text_input::{PickDown, PickEnter, PickUp};
use crate::ui::toggle;

const SHOWN: usize = 60;
/// Messages this close together from one person read as one turn.
const TURN_MS: u64 = 5 * 60_000;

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
    talks_first: bool,
    own_words: bool,
    seen_ms: u64,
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
        self.talk.push(m);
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
                        Ok(RunEvent::ToolDone { .. }) => run.tool = None,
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
                cx.background_executor().timer(Duration::from_millis(70)).await;
                let going = this.update(cx, |app, cx| {
                    let going = app.crew.chat.run.as_ref().is_some_and(|r| Arc::ptr_eq(&r.cancel, &cancel));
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
        if let Some(feel) = reply.feel {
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
            if i == 0 {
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
                let wait = this.update(cx, |app, _| app.crew.chat.later.front().map(|m| (300 + m.text.chars().count() as u64 * 6).min(1100)));
                let Ok(Some(wait)) = wait else { return };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
                let more = this.update(cx, |app, cx| {
                    if let Some(m) = app.crew.chat.later.pop_front() {
                        app.crew.chat.add(m);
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

    /// Turns words from the chat into a relay. Only a click gets here.
    fn start_task(&mut self, goal: String, about: String, cx: &mut Context<Self>) {
        self.crew.problem = None;
        let goal = goal.trim().to_string();
        if goal.is_empty() {
            return;
        }
        if self.crew.run.is_some() {
            self.crew.problem = Some(tr("Another relay is running"));
            return cx.notify();
        }
        let files = self.crew.chat.talk.find(&about).map(|m| m.files.clone()).unwrap_or_default();
        self.begin_relay(goal, files, Some(about), cx);
        cx.notify();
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
        let Some(opener) = self.crew.chat.news.pop_front() else { return };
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
                    app.crew.lineup = Settings::load().lineup(&app.crew.bots);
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

    fn set_talk_flag(&mut self, key: &'static str, on: bool, cx: &mut Context<Self>) {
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

    fn face(&self, bot: Option<&BotProfile>, key: String, size: f32, working: bool, cx: &Context<Self>) -> AnyElement {
        let Some(bot) = bot else { return div().size(px(size)).flex_none().into_any_element() };
        let look = self.crew.look(bot);
        if !crew_pets_enabled() {
            let t = Theme::get(cx);
            let letter: String = bot.name.chars().take(1).flat_map(char::to_uppercase).collect();
            return div().size(px(size)).flex_none().flex().items_center().justify_center().text_size(px(size * 0.5)).font_weight(FontWeight::BOLD).text_color(t.text).child(letter).into_any_element();
        }
        // Only someone who is working moves, so an idle chat draws nothing.
        if working {
            return sprite(key, format!("{look}-work"), size).into_any_element();
        }
        let face = crate::sprite::portrait(&format!("{look}-idle"), (size * 2.) as u32);
        div().size(px(size)).flex_none().children(face.map(|f| gpui::img(f).size_full())).into_any_element()
    }

    fn talk_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let open = self.menu.as_deref() == Some("crew-first");
        let chat = &self.crew.chat;
        let row = |title: String, note: String, switch: AnyElement| {
            div().flex().items_start().gap(px(14.)).child(div().flex_1().min_w_0().child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(title)).child(div().pt(px(2.)).text_size(px(12.5)).line_height(px(17.)).text_color(t.muted).child(note))).child(switch)
        };
        let (first, own) = (chat.talks_first, chat.own_words);
        let menu = open.then(|| {
            let list = div()
                .w(px(300.))
                .p(px(16.))
                .rounded(px(20.))
                .bg(t.menu)
                .border_1()
                .border_color(t.line_strong)
                .occlude()
                .flex()
                .flex_col()
                .gap(px(16.))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
                .child(row(
                    tr("Teammates can write first"),
                    tr("About a relay that ended or edits left uncommitted. Three a day at most, and no model is used."),
                    toggle("crew-first-on", first, cx).on_click(cx.listener(move |this, _, _, cx| this.set_talk_flag("talks_first", !first, cx))).into_any_element(),
                ))
                .child(row(
                    tr("In their own words"),
                    tr("The model writes those messages. Each one costs a small call."),
                    toggle("crew-first-own", own && first, cx).when(!first, |d| d.opacity(0.4)).on_click(cx.listener(move |this, _, _, cx| if first { this.set_talk_flag("own_words", !own, cx) })).into_any_element(),
                ));
            deferred(anchored().anchor(gpui::Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(div().pt(px(6.)).child(list))).priority(1)
        });
        div()
            .flex_none()
            .child(
                div()
                    .id("crew-first")
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .cursor_pointer()
                    .when(open, |d| d.bg(t.hover))
                    .hover(|s| s.bg(t.hover))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.soft)
                    .child(if first { tr("Writes first: on") } else { tr("Writes first: off") })
                    .child(icon("chevron-down", 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = (!open).then(|| "crew-first".to_string());
                        cx.notify();
                    })),
            )
            .child(div().flex().justify_end().children(menu))
            .into_any_element()
    }

    /// Everyone in the chat. A click calls them by name.
    fn chat_header(&self, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let size = if h < 560. { 38. } else { 46. };
        let typing = c.chat.run.as_ref().map(|r| r.ask.bot.as_str());
        let racing = c.run.as_ref().and_then(|r| r.relay.runner()).map(|m| m.id.as_str());
        let people = c.bots.iter().enumerate().map(|(i, b)| {
            let name = b.name.clone();
            let aimed = !c.inspector_open && c.selected.as_deref() == Some(b.id.as_str());
            let busy = typing == Some(b.id.as_str()) || racing == Some(b.id.as_str());
            div()
                .id(("crew-person", i))
                .w(px(62.))
                .flex_none()
                .pt(px(2.))
                .pb(px(4.))
                .flex()
                .flex_col()
                .items_center()
                .rounded(px(14.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .child(self.face(Some(b), format!("crew-top-{}", b.id), size, busy, cx))
                .child(div().max_w_full().px(px(4.)).truncate().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(if busy || aimed { t.text } else { t.muted }).child(b.name.clone()))
                .on_click(cx.listener(move |this, _, _, cx| this.call_name(&name, cx)))
        });
        let people: Vec<_> = people.collect();
        div()
            .flex_none()
            .w_full()
            .max_w(px(720.))
            .mx_auto()
            .px(px(24.))
            .pb(px(6.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().id("crew-people").flex_1().min_w_0().overflow_x_scroll().flex().children(people))
            .child(div().flex_none().flex().flex_col().items_end().child(self.render_project_chip(cx)).child(self.talk_menu(cx)))
            .into_any_element()
    }

    /// The relay that is running, while the chat goes on.
    fn chat_relay_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let live = self.crew.run.as_ref()?;
        let mate = live.relay.runner()?;
        let line = if live.cancel.load(Ordering::Relaxed) { tr("Stopping") } else { doing(mate, &live.relay) };
        Some(
            div()
                .flex_none()
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .px(px(28.))
                .pb(px(8.))
                .child(
                    div()
                        .pl(px(16.))
                        .pr(px(6.))
                        .py(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(18.))
                        .bg(t.composer)
                        .child(div().flex_1().min_w_0().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(line))
                        .child(div().flex_none().text_size(px(12.5)).text_color(t.muted).child(duration(live.relay.ms() + live.started.elapsed().as_millis() as u64)))
                        .child(button("crew-bar-open", tr("Open relay"), false, cx).on_click(cx.listener(|this, _, _, cx| this.new_relay(cx))))
                        .child(button("crew-bar-stop", tr("Stop"), false, cx).on_click(cx.listener(|this, _, _, cx| this.cancel_crew(cx)))),
                )
                .into_any_element(),
        )
    }

    fn quote(&self, id: SharedString, quoted: &CrewMessage, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::get(cx);
        let jump = quoted.id.clone();
        div()
            .id(id)
            .max_w_full()
            .pl(px(9.))
            .border_l_2()
            .border_color(t.line_strong)
            .cursor_pointer()
            .hover(|s| s.border_color(t.text))
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(t.muted)
            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(self.speaker_name(quoted)))
            .child(div().truncate().child(relay::clip(&talk::shown_text(quoted).replace(['`', '*'], "").split_whitespace().collect::<Vec<_>>().join(" "), 120)))
            .on_click(cx.listener(move |this, _, _, cx| this.jump_to(&jump, cx)))
    }

    fn speaker_name(&self, m: &CrewMessage) -> String {
        match &m.from_bot {
            Some(id) => self.crew.bots.iter().find(|b| b.id == *id).map(|b| b.name.clone()).unwrap_or_else(|| id.trim_start_matches("crew:").to_string()),
            None if talk::from_vouy(m) => "Vouy".into(),
            None => tr("You"),
        }
    }

    /// One message with its quote, its reactions and what can be done with it.
    fn render_message(&self, i: usize, opens: bool, room: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let m = &c.chat.talk.messages[i];
        let mine = m.from_bot.is_none() && !talk::from_vouy(m);
        let group = SharedString::from(format!("say-{i}"));
        let picking = c.chat.picking.as_deref() == Some(m.id.as_str());
        let bot = m.from_bot.as_ref().and_then(|id| c.bots.iter().find(|b| b.id == *id));
        let marked = c.chat.marked.as_deref() == Some(m.id.as_str());
        let text = talk::shown_text(m);
        let word = |id: &'static str, label: String| div().id((id, i)).flex_none().px(px(7.)).h(px(24.)).flex().items_center().rounded_full().cursor_pointer().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.muted).hover(|s| s.bg(t.hover).text_color(t.text)).child(label);

        let quoted = m.reply_to.as_deref().and_then(|id| c.chat.talk.find(id)).map(|q| div().max_w_full().overflow_hidden().pb(px(4.)).child(self.quote(format!("quote-{i}").into(), q, cx)));
        let bubble = (!text.trim().is_empty()).then(|| {
            div()
                .max_w_full()
                .overflow_hidden()
                .px(px(14.))
                .py(px(8.))
                .rounded(px(20.))
                .map(|d| if mine { d.bg(t.accent).text_color(t.on_accent) } else { d.bg(t.bubble).text_color(t.text) })
                .when(marked, |d| d.border_2().px(px(12.)).py(px(6.)).border_color(if mine { t.muted } else { t.text }))
                .text_size(px(14.))
                .line_height(px(21.))
                .child(if mine { div().child(text.to_string()).into_any_element() } else { markdown::render(text, &t, 14.) })
        });
        let files = (!m.files.is_empty()).then(|| {
            div().pt(px(4.)).flex().flex_wrap().gap(px(5.)).when(mine, |d| d.justify_end()).children(m.files.iter().map(|f| {
                let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone());
                div().max_w(px(200.)).truncate().px(px(10.)).py(px(3.)).rounded_full().bg(t.composer).text_size(px(12.)).text_color(t.soft).child(name)
            }))
        });

        let mut feelings: Vec<(Feel, Vec<String>, bool)> = vec![];
        for (who, feel) in &m.reactions {
            let name = if who == YOU { tr("You") } else { c.bots.iter().find(|b| b.id == *who).map(|b| b.name.clone()).unwrap_or_default() };
            match feelings.iter_mut().find(|f| f.0 == *feel) {
                Some(f) => {
                    f.1.push(name);
                    f.2 |= who == YOU;
                }
                None => feelings.push((*feel, vec![name], who == YOU)),
            }
        }
        let reactions = (!feelings.is_empty()).then(|| {
            div().pt(px(4.)).flex().flex_wrap().gap(px(5.)).when(mine, |d| d.justify_end()).children(feelings.into_iter().map(|(feel, names, own)| {
                let id = m.id.clone();
                div()
                    .id(SharedString::from(format!("felt-{i}-{}", feel.key())))
                    .h(px(24.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(if own { t.selected } else { t.hover })
                    .hover(|s| s.bg(t.selected))
                    .child(div().text_size(px(13.)).child(feel.emoji()))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.soft).child(names.join(", ")))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_reaction(&id, feel, cx)))
            }))
        });
        // An offer is gone once somebody acted on it.
        let taken = c.chat.talk.messages[i + 1..].iter().any(|x| x.about.is_some() && x.reply_to.as_deref() == Some(m.id.as_str()));
        let offer = m.task.clone().filter(|_| !taken).map(|goal| {
            let (id, words) = (m.id.clone(), goal.clone());
            div().pt(px(6.)).pl(px(14.)).max_w_full().flex().flex_col().items_start().gap(px(6.)).child(div().max_w_full().text_size(px(13.)).line_height(px(19.)).text_color(t.soft).child(words)).child(
                button(("crew-offer", i), tr("Start this as a task"), true, cx).on_click(cx.listener(move |this, _, _, cx| this.start_task(goal.clone(), id.clone(), cx))),
            )
        });
        let relay = m.about.as_ref().filter(|a| mine && a.starts_with("relay-")).cloned().map(|id| {
            let state = match &c.run {
                Some(r) if r.relay.id == id => tr("Running"),
                _ => c.past.iter().find(|p| p.id == id).map(|p| p.state.to_string()).unwrap_or_default(),
            };
            div().pt(px(4.)).flex().items_center().gap(px(2.)).when(!state.is_empty(), |d| d.child(div().pr(px(4.)).text_size(px(12.)).text_color(t.muted).child(crate::tf!("Task: {state}", state = state)))).child(word("crew-open-relay", tr("Open relay")).on_click(cx.listener(move |this, _, _, cx| this.open_relay(id.clone(), cx))))
        });

        let actions = if picking {
            div().flex_none().p(px(3.)).flex().rounded_full().bg(t.menu).occlude().children(Feel::ALL.into_iter().map(|feel| {
                let id = m.id.clone();
                div()
                    .id(SharedString::from(format!("feel-{i}-{}", feel.key())))
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .text_size(px(16.))
                    .hover(|s| s.bg(t.selected))
                    .child(feel.emoji())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_reaction(&id, feel, cx)))
            }))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.crew.chat.picking = None;
                cx.notify();
            }))
        } else {
            let (pick, reply, start) = (m.id.clone(), m.id.clone(), (m.id.clone(), text.to_string()));
            div()
                .flex_none()
                .flex()
                .flex_wrap()
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .child(word("crew-react", tr("React")).on_click(cx.listener(move |this, _, _, cx| {
                    this.crew.chat.picking = Some(pick.clone());
                    cx.notify();
                })))
                .child(word("crew-reply", tr("Reply")).on_click(cx.listener(move |this, _, _, cx| this.reply_to(reply.clone(), cx))))
                .when(mine && m.about.is_none() && !text.trim().is_empty(), |d| d.child(word("crew-start", tr("Start as a task")).on_click(cx.listener(move |this, _, _, cx| this.start_task(start.1.clone(), start.0.clone(), cx)))))
        };

        let name = (!mine && opens).then(|| {
            div().pl(px(14.)).pb(px(3.)).flex().items_baseline().gap(px(7.)).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.speaker_name(m))).child(div().text_size(px(11.5)).text_color(t.muted).child(crate::threads::ago(m.ts_ms)))
        });
        let column = div()
            .max_w(px((room * 0.66).min(500.)))
            .min_w_0()
            .flex()
            .flex_col()
            .map(|d| if mine { d.items_end() } else { d.items_start() })
            .children(name)
            .children(quoted)
            .children(bubble)
            .children(files)
            .children(relay)
            .children(offer)
            .children(reactions);
        let row = div().w_full().max_w(px(720.)).mx_auto().px(px(28.)).pt(px(if opens { 14. } else if i > 0 && !c.chat.talk.messages[i - 1].reactions.is_empty() { 9. } else { 3. })).group(group).flex().gap(px(8.));
        if mine {
            row.justify_end().items_center().child(actions).child(column).into_any_element()
        } else {
            let face = if opens { self.face(bot, String::new(), 40., false, cx) } else { div().w(px(40.)).flex_none().into_any_element() };
            row.child(face).child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).child(column).child(actions)).into_any_element()
        }
    }

    fn render_typing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let run = self.crew.chat.run.as_ref()?;
        let bot = self.crew.bots.iter().find(|b| b.id == run.ask.bot)?;
        let cwd = self.crew.project.clone().unwrap_or_default();
        let line = run.tool.as_ref().map(|(n, target)| tool_line(n, target, &cwd)).unwrap_or_else(|| tr("Typing"));
        let still = crate::config::reduced_motion_enabled() || cx.reduce_motion();
        let beat = run.started.elapsed().as_secs_f32();
        let bars = (0..3).map(|i| {
            let up = if still { 0. } else { ((beat * 5.2 - i as f32 * 0.8).sin()).max(0.) };
            div().w(px(7.)).h(px(7.)).rounded_full().bg(t.muted).relative().top(px(-4. * up)).opacity(0.55 + 0.45 * up)
        });
        Some(
            div()
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .px(px(28.))
                .pt(px(14.))
                .flex()
                .gap(px(8.))
                .child(self.face(Some(bot), "crew-typing".into(), 40., true, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().pl(px(14.)).pb(px(3.)).flex().items_baseline().gap(px(7.)).child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(bot.name.clone())).child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.muted).child(line)))
                        .child(div().flex().child(div().h(px(37.)).px(px(16.)).flex().items_center().gap(px(5.)).rounded(px(20.)).bg(t.bubble).children(bars))),
                )
                .into_any_element(),
        )
    }

    fn render_failed(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let (ask, why) = self.crew.chat.failed.clone()?;
        let name = self.crew.bots.iter().find(|b| b.id == ask.bot).map(|b| b.name.clone()).unwrap_or_default();
        Some(
            div()
                .w_full()
                .max_w(px(720.))
                .mx_auto()
                .pl(px(88.))
                .pr(px(28.))
                .pt(px(12.))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(div().text_size(px(13.)).line_height(px(19.)).text_color(t.danger).child(crate::tf!("{name} could not answer. {reason}", name = name, reason = relay::clip(&why, 300))))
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
        let mut above: Vec<AnyElement> = vec![];
        if picking {
            let rows = names.into_iter().enumerate().map(|(i, name)| {
                let pick = name.clone();
                let role = c.bots.iter().find(|b| b.name == name).map(|b| b.role.clone()).unwrap_or_default();
                div()
                    .id(("crew-name", i))
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(11.))
                    .cursor_pointer()
                    .map(|d| if i == at { d.bg(t.selected) } else { d.hover(|s| s.bg(t.hover)) })
                    .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(name))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(t.muted).child(role))
                    .on_click(cx.listener(move |this, _, _, cx| this.call_name(&pick, cx)))
            });
            let list = div().w(px(260.)).p(px(5.)).rounded(px(16.)).bg(t.menu).border_1().border_color(t.line_strong).occlude().children(rows.collect::<Vec<_>>());
            above.push(div().h(px(0.)).child(deferred(anchored().anchor(gpui::Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(div().pb(px(6.)).child(list))).priority(1)).into_any_element());
        }
        if let Some(q) = c.chat.reply_to.as_deref().and_then(|id| c.chat.talk.find(id)) {
            let quote = div().flex_1().min_w_0().child(self.quote("crew-quote".into(), q, cx));
            let close = icon_button("crew-quote-close", "close", 12., cx, cx.listener(|this, _, _, cx| {
                this.crew.chat.reply_to = None;
                this.aim(cx);
                cx.notify();
            }));
            above.push(div().pb(px(8.)).px(px(8.)).flex().items_center().gap(px(8.)).child(quote).child(close).into_any_element());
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
                if ev.keystroke.key == "escape" && this.crew.chat.reply_to.take().is_some() {
                    this.aim(cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn chat_empty(&self, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let small = h < 560. || w < 620.;
        let size = if small { 64. } else { ((w - 60.) / 6.).clamp(76., 118.) };
        let crowd: Vec<AnyElement> = self.crew.bots.iter().take(6).map(|b| self.face(Some(b), String::new(), size, false, cx)).collect();
        let starts = [tr("What changed lately?"), tr("What should I do next?"), tr("Where does this app start?")];
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(24.))
            .gap(px(8.))
            .child(div().flex().justify_center().children(crowd))
            .child(div().pt(px(if small { 4. } else { 12. })).text_center().text_size(px(if small { 24. } else { 32. })).line_height(px(if small { 30. } else { 38. })).font_weight(FontWeight::BOLD).text_color(t.text).child(tr("Say hello to your crew")))
            .child(div().max_w(px(440.)).text_center().text_size(px(14.)).line_height(px(20.)).text_color(t.muted).child(tr("Ask anything, or type @ to call one teammate. Nothing in your project changes until you start a task.")))
            .child(div().pt(px(if small { 6. } else { 14. })).flex().flex_wrap().justify_center().gap(px(6.)).children(starts.into_iter().enumerate().map(|(i, words)| {
                let text = words.clone();
                button(("crew-hint", i), words, false, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.crew.input.update(cx, |i, cx| i.set_text(text.clone(), cx));
                    this.crew.chat.focus = true;
                    cx.notify();
                }))
            })))
            .into_any_element()
    }

    pub(super) fn render_chat(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let chat = &self.crew.chat;
        chat.follow();
        let total = chat.talk.messages.len();
        let body = if total == 0 && chat.run.is_none() {
            self.chat_empty(w, h, cx)
        } else {
            let first = total.saturating_sub(chat.shown);
            let room = w.min(720.) - 102.;
            let older = if first > 0 {
                div().w_full().flex().justify_center().py(px(8.)).child(self.fold_button("crew-chat-older", tr("Show more"), cx).on_click(cx.listener(|this, _, _, cx| {
                    this.crew.chat.shown += SHOWN;
                    cx.notify();
                })))
            } else {
                div()
            };
            let rows: Vec<AnyElement> = (first..total)
                .map(|i| {
                    let m = &chat.talk.messages[i];
                    let opens = i == first || {
                        let before = &chat.talk.messages[i - 1];
                        before.from_bot != m.from_bot || talk::from_vouy(before) != talk::from_vouy(m) || m.ts_ms.saturating_sub(before.ts_ms) > TURN_MS
                    };
                    self.render_message(i, opens, room, cx)
                })
                .collect();
            div().id("crew-feed").flex_1().min_h_0().overflow_y_scroll().track_scroll(&chat.scroll).child(older).children(rows).children(self.render_typing(cx)).children(self.render_failed(cx)).child(div().h(px(38.))).into_any_element()
        };
        let panel = self.crew.selected.as_ref().filter(|_| self.crew.inspector_open).and_then(|id| self.crew.bots.iter().find(|b| b.id == *id));
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(total > 0 || chat.run.is_some(), |d| d.child(self.chat_header(h, cx)))
            .when(total == 0 && chat.run.is_none(), |d| d.child(div().flex_none().px(px(20.)).flex().justify_end().items_start().gap(px(4.)).child(self.render_project_chip(cx)).child(self.talk_menu(cx))))
            .children(self.chat_relay_bar(cx))
            .child(body)
            .child(self.chat_composer(window, cx))
            .children(panel.map(|bot| self.render_mate_panel(bot, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::typed_name;

    #[test]
    fn a_name_is_offered_only_while_it_is_typed() {
        assert_eq!(typed_name("@"), Some(""));
        assert_eq!(typed_name("hey @Ma"), Some("Ma"));
        assert_eq!(typed_name("@Maker can you look, please"), None);
        assert_eq!(typed_name("me@crew"), None);
        assert_eq!(typed_name("no name"), None);
    }
}
