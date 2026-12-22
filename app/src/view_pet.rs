//! The desktop pets on screen: their windows, their bubbles, and the page in
//! Settings. A pet never runs anything itself. It shows what the app's tasks
//! are doing and hands messages to the app's own composer path.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight, Global, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render, RenderImage,
    SharedString, Task, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div, img, point, prelude::*, px, size,
};

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::pet_window as native;
use crate::pet::{self, Ask, Den, Moment, Mood, News, Pet, Rect, Snap, Watch};
use crate::sprite::Clip;
use crate::theme::Theme;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::{button, icon, icon_button, menu_item, toggle};

/// Room a bubble may use before it is measured.
const ROOM: (f32, f32) = (460., 380.);
/// The widest a bubble gets before its text takes another line.
const WIDE: f32 = 440.;
/// Height of the message pill, as in the app's own composer.
const PILL: f32 = 46.;
const NEWS_FOR: Duration = Duration::from_secs(20);
const WORD_FOR: Duration = Duration::from_millis(2600);
/// A bubble that just appeared under the pointer cannot be answered by accident.
const SETTLE: Duration = Duration::from_millis(500);

struct Home(Entity<Host>);
impl Global for Home {}

fn host(cx: &App) -> Option<Entity<Host>> {
    cx.try_global::<Home>().map(|h| h.0.clone())
}

/// Runs once the current window and view are free again, so it may touch both.
fn later(cx: &mut App, f: impl FnOnce(&mut Host, &mut Context<Host>) + 'static) {
    cx.defer(move |cx| {
        if let Some(h) = host(cx) {
            h.update(cx, f);
        }
    });
}

/// Whether pets are on the desktop.
pub fn on() -> bool {
    Den::load().on
}

/// Starts the pets that belong to this main window. They leave with it.
pub fn attach(main: AnyWindowHandle, cx: &mut Context<VouyApp>) {
    detach(cx);
    let app = cx.entity();
    let h = cx.new(|cx| Host::new(app.downgrade(), main, cx));
    cx.observe(&h, |_, _, cx| cx.notify()).detach();
    cx.set_global(Home(h.clone()));
    let id = main.window_id();
    cx.on_window_closed(move |cx, closed| {
        if closed == id && host(cx).is_some_and(|h| h.read(cx).main.window_id() == id) {
            cx.defer(detach_app);
        }
    })
    .detach();
    later(cx, |h, cx| h.apply(cx));
}

fn detach(cx: &mut Context<VouyApp>) {
    detach_app(cx);
}

fn detach_app(cx: &mut App) {
    if let Some(h) = host(cx) {
        cx.remove_global::<Home>();
        h.update(cx, |h, cx| {
            for l in std::mem::take(&mut h.live) {
                l.close(cx);
            }
        });
    }
}

/// The menu bar entry: shows the pets, or puts them away.
pub fn flip(cx: &mut App) {
    later(cx, |h, cx| {
        let on = !h.den.on;
        h.den.switch(on);
        h.apply(cx);
    });
}

/// The person stopped this task, so its end is no news.
pub fn stopped(id: &str, cx: &mut App) {
    let id = id.to_string();
    later(cx, move |h, _| {
        if !h.live.is_empty() {
            h.stopped.insert(id);
        }
    });
}

/// The engine gave up on this turn. It says so as plain text, so the pet is told.
pub fn failed(id: &str, cx: &mut App) {
    let id = id.to_string();
    later(cx, move |h, _| {
        if !h.live.is_empty() {
            h.failed.insert(id);
        }
    });
}

#[derive(Clone, PartialEq)]
enum Talk {
    Step(String),
    Word(String),
    /// A word that needs a way into the app, such as a missing provider.
    Trouble(String),
    Ask { task: String, title: String, head: String, ask: Ask },
    News { task: String, ok: bool, head: String, title: String, body: String },
    Compose,
    Menu,
}

impl Talk {
    fn keys(&self) -> bool {
        matches!(self, Talk::Compose | Talk::Menu)
    }
}

struct Live {
    id: String,
    view: Entity<PetView>,
    bubble: Option<Entity<Bubble>>,
    task: Option<String>,
    /// The chat this pet last talked in.
    chat: Option<String>,
    open: Option<Talk>,
    word: Option<(Talk, Instant)>,
    news: Option<(News, Talk, Instant)>,
    sending: bool,
    touched: Instant,
    blurred: Option<Instant>,
}

impl Live {
    fn close(mut self, cx: &mut App) {
        self.hush(cx);
        shut(self.view.update(cx, |v, _| {
            v.closed = true;
            v.task = None;
            (v.window.take(), v.native.take())
        }), cx);
    }

    fn hush(&mut self, cx: &mut App) {
        if let Some(b) = self.bubble.take() {
            shut(b.update(cx, |b, _| {
                b.closed = true;
                (b.window.take(), b.native.take())
            }), cx);
        }
    }
}

fn shut((window, native): (Option<AnyWindowHandle>, Option<usize>), cx: &mut App) {
    if let Some(n) = native {
        native::forget(n);
    }
    if let Some(w) = window {
        cx.defer(move |cx| {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        });
    }
}

struct Edit {
    pet: Pet,
    fresh: bool,
}

pub struct Host {
    app: WeakEntity<VouyApp>,
    main: AnyWindowHandle,
    den: Den,
    live: Vec<Live>,
    watch: Watch,
    stopped: HashSet<String>,
    failed: HashSet<String>,
    /// Tasks sent from a pet: their answers show here even if the app is in front.
    asked: HashSet<String>,
    said: usize,
    at: Option<Instant>,
    soon: Option<Task<()>>,
    tick: Option<Task<()>>,
    screens: Vec<Rect>,
    edit: Option<Edit>,
    name: Entity<TextInput>,
    line: Entity<TextInput>,
}

impl Host {
    fn new(app: WeakEntity<VouyApp>, main: AnyWindowHandle, cx: &mut Context<Self>) -> Self {
        if let Some(app) = app.upgrade() {
            cx.observe(&app, |h: &mut Self, _, cx| h.nudge(cx)).detach();
        }
        cx.observe_global::<Theme>(|h, cx| {
            for l in &h.live {
                l.view.update(cx, |_, cx| cx.notify());
                if let Some(b) = &l.bubble {
                    b.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
        Self {
            app,
            main,
            den: Den::load(),
            live: vec![],
            watch: Watch::default(),
            stopped: HashSet::new(),
            failed: HashSet::new(),
            asked: HashSet::new(),
            said: 0,
            at: None,
            soon: None,
            tick: None,
            screens: vec![],
            edit: None,
            name: cx.new(|cx| TextInput::new("Name", cx).translated()),
            line: cx.new(|cx| TextInput::new("Something it likes to say", cx).translated()),
        }
    }

    /// The app redraws many times a second while it works. A few looks are enough.
    fn nudge(&mut self, cx: &mut Context<Self>) {
        if self.live.is_empty() || self.soon.is_some() {
            return;
        }
        let gap = Duration::from_millis(250).saturating_sub(self.at.map_or(Duration::MAX, |t| t.elapsed()));
        self.soon = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(gap).await;
            let _ = this.update(cx, |h, cx| {
                h.soon = None;
                h.sync(cx);
            });
        }));
    }

    /// Saves, then opens and closes windows until the desktop matches.
    fn apply(&mut self, cx: &mut Context<Self>) {
        self.den.save();
        self.screens = native::screens(cx);
        let out: Vec<Pet> = self.den.out().cloned().collect();
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.live).into_iter().partition(|l| {
            let was = l.view.read(cx);
            out.iter().any(|p| p.id == l.id && p.size == was.pet.size && p.look == was.pet.look && was.top == self.den.top)
        });
        self.live = keep;
        for l in gone {
            l.close(cx);
        }
        for (slot, p) in out.iter().enumerate() {
            if let Some(l) = self.live.iter().find(|l| l.id == p.id) {
                l.view.update(cx, |v, _| v.pet = p.clone());
                continue;
            }
            let view = open_pet(p.clone(), slot, self.den.top, &self.screens, cx);
            self.live.push(Live { id: p.id.clone(), view, bubble: None, task: None, chat: None, open: None, word: None, news: None, sending: false, touched: Instant::now(), blurred: None });
        }
        if let Some(app) = self.app.upgrade() {
            cx.defer(move |cx| app.update(cx, |app, cx| app.start_tray(cx)));
        }
        if self.live.is_empty() {
            (self.tick, self.soon) = (None, None);
            self.watch = Watch::default();
            self.stopped.clear();
            self.failed.clear();
        }
        self.sync(cx);
        cx.notify();
    }

    fn at(&mut self, id: &str) -> Option<&mut Live> {
        self.live.iter_mut().find(|l| l.id == id)
    }

    /// Brings every pet in line with the tasks as they are now.
    fn sync(&mut self, cx: &mut Context<Self>) {
        self.at = Some(Instant::now());
        let Some(app) = self.app.upgrade().filter(|_| !self.live.is_empty()) else { return };
        let front = cx.active_window().is_some_and(|w| w.window_id() == self.main.window_id());
        let (snaps, seen) = {
            let app = app.read(cx);
            let snaps: Vec<Snap> = app.sessions.values().filter(|s| !s.items.is_empty() || s.permission.is_some()).map(Snap::of).collect();
            let seen = match app.place() {
                crate::app::Place::Thread(id) if front => Some(id),
                _ => None,
            };
            (snaps, seen)
        };
        let stopped = &mut self.stopped;
        let news = self.watch.look(&snaps, |id| stopped.remove(id));
        for mut n in news {
            n.ok &= !self.failed.remove(&n.id);
            let Some(i) = self.live.iter().position(|l| l.task.as_ref() == Some(&n.id)).or((!self.live.is_empty()).then_some(0)) else { continue };
            let asked = self.asked.remove(&n.id);
            self.live[i].touched = Instant::now();
            if seen.as_ref() == Some(&n.id) && !asked {
                self.live[i].view.update(cx, |v, cx| v.cheer(n.ok, cx));
                continue;
            }
            self.said += 1;
            let talk = {
                let s = &app.read(cx).sessions[&n.id];
                let pet = &self.live[i].view.read(cx).pet;
                Talk::News {
                    task: n.id.clone(),
                    ok: n.ok,
                    head: pet::say(pet, if n.ok { Moment::Done } else { Moment::Failed }, self.said),
                    title: s.title.clone().unwrap_or_else(|| tr("Task")),
                    body: if n.ok { pet::answer(&s.items) } else { pet::plain_error(&pet::answer(&s.items)) },
                }
            };
            self.live[i].chat = Some(n.id.clone());
            self.live[i].news = Some((n, talk, Instant::now() + NEWS_FOR));
        }
        let held: Vec<_> = self.live.iter().map(|l| l.task.clone()).collect();
        let now = Instant::now();
        for (i, task) in pet::assign(&held, &snaps).into_iter().enumerate() {
            let l = &mut self.live[i];
            l.task = task;
            let snap = snaps.iter().find(|s| Some(&s.id) == l.task.as_ref());
            if snap.is_some() {
                l.touched = now;
                l.sending = false;
            }
            // Opening the chat is as good as reading the bubble.
            if l.news.as_ref().is_some_and(|(n, _, until)| now >= *until || seen.as_ref() == Some(&n.id) && now + NEWS_FOR > *until + Duration::from_secs(4)) {
                l.news = None;
            }
            if l.word.as_ref().is_some_and(|(_, until)| now >= *until) {
                l.word = None;
            }
            let quiet = if l.open.is_some() { Duration::ZERO } else { l.touched.elapsed() };
            let mood = if l.sending { Mood::Working } else { pet::mood(snap, l.news.as_ref().map(|n| &n.0), quiet) };
            l.view.update(cx, |v, cx| v.feel(mood, cx));
            let ask = snap.and_then(|s| Some((s, s.ask.clone()?))).filter(|(s, _)| seen.as_ref() != Some(&s.id));
            let talk = if let Some(open) = &l.open {
                Some(open.clone())
            } else if let Some((s, ask)) = ask {
                let title = app.read(cx).sessions.get(&s.id).and_then(|s| s.title.clone()).unwrap_or_else(|| tr("Task"));
                let head = pet::say(&l.view.read(cx).pet, if ask.question { Moment::Question } else { Moment::Ask }, 0);
                Some(Talk::Ask { task: s.id.clone(), title, head, ask })
            } else if let Some((_, talk, _)) = &l.news {
                Some(talk.clone())
            } else if let Some((talk, _)) = &l.word {
                Some(talk.clone())
            } else if l.sending {
                Some(Talk::Step(tr("Getting ready")))
            } else {
                snap.filter(|s| s.running && s.ask.is_none() && self.den.steps).map(|s| Talk::Step(s.step.clone()))
            };
            self.talk(i, talk, cx);
        }
        self.wait(cx);
    }

    /// Sleeps until something is due: a bubble closing, a nap, or a look at the screens.
    fn wait(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut due = now + Duration::from_secs(60);
        for l in &self.live {
            for t in [l.news.as_ref().map(|n| n.2), l.word.as_ref().map(|w| w.1), Some(l.touched + pet::NAP_AFTER)].into_iter().flatten().filter(|t| *t > now) {
                due = due.min(t);
            }
        }
        let gap = due - now + Duration::from_millis(20);
        self.tick = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(gap).await;
            let _ = this.update(cx, |h, cx| {
                let screens = native::screens(cx);
                if screens != h.screens {
                    h.screens = screens;
                    for i in 0..h.live.len() {
                        h.settle(i, cx);
                    }
                }
                h.sync(cx);
            });
        }));
    }

    fn talk(&mut self, i: usize, talk: Option<Talk>, cx: &mut Context<Self>) {
        let l = &mut self.live[i];
        let Some(talk) = talk else { return l.hush(cx) };
        if l.view.read(cx).held && !native::MOVES {
            return l.hush(cx);
        }
        if let Some(b) = &l.bubble {
            let was = b.read(cx).talk.clone();
            if was == talk {
                return;
            }
            // Only a window opened for typing takes the keyboard.
            if !was.keys() && !talk.keys() {
                b.update(cx, |b, cx| {
                    if std::mem::discriminant(&b.talk) != std::mem::discriminant(&talk) || matches!(talk, Talk::Ask { .. }) {
                        b.since = Instant::now();
                    }
                    b.talk = talk;
                    cx.notify();
                });
                return;
            }
            l.hush(cx);
        }
        let (view, id) = (l.view.clone(), l.id.clone());
        let pet = view.read(cx).pet.clone();
        let chat = l.chat.clone().or_else(|| l.task.clone());
        l.bubble = Some(open_bubble(id, pet, view, talk, chat, self.app.clone(), self.den.top, &self.screens, cx));
    }

    fn say(&mut self, id: &str, talk: Talk, cx: &mut Context<Self>) {
        let long = matches!(talk, Talk::Trouble(_));
        if let Some(l) = self.at(id) {
            l.word = Some((talk, Instant::now() + if long { WORD_FOR * 4 } else { WORD_FOR }));
        }
        self.sync(cx);
    }

    fn open(&mut self, id: &str, talk: Option<Talk>, cx: &mut Context<Self>) {
        if let Some(l) = self.at(id) {
            l.touched = Instant::now();
            l.open = talk;
        }
        self.sync(cx);
    }

    /// A click. Opens the message field, or closes what is open.
    fn poke(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(l) = self.at(id) else { return };
        // On Windows the click has just taken the keyboard away and closed it.
        if l.blurred.take().is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
            return;
        }
        l.news = None;
        l.word = None;
        let next = l.open.is_none().then_some(Talk::Compose);
        self.open(id, next, cx);
    }

    fn pat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.said += 1;
        let n = self.said;
        let Some(l) = self.at(id) else { return };
        let asleep = l.touched.elapsed() >= pet::NAP_AFTER;
        l.touched = Instant::now();
        if l.open.is_some() || l.news.is_some() || l.task.is_some() {
            return;
        }
        let words = pet::say(&l.view.read(cx).pet, if asleep { Moment::Wake } else { Moment::Pat }, n);
        self.say(id, Talk::Word(words), cx);
    }

    fn grab(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(l) = self.at(id) else { return };
        l.touched = Instant::now();
        l.view.update(cx, |v, cx| v.hold(true, cx));
        if !native::MOVES {
            l.hush(cx);
        }
        let id = id.to_string();
        // The system moves the window and swallows the release, so wait for it to rest.
        cx.spawn(async move |this, cx| {
            let mut last = None;
            let mut still = 0;
            while still < if native::MOVES { 1 } else { 4 } {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let Ok(Some(at)) = this.update(cx, |h, cx| h.at(&id).map(|l| l.view.clone()).map(|v| v.read(cx).rect())) else { return };
                still = if last == Some(at) && !native::pressed() { still + 1 } else { 0 };
                last = Some(at);
            }
            let _ = this.update(cx, |h, cx| {
                let Some(i) = h.live.iter().position(|l| l.id == id) else { return };
                h.live[i].view.update(cx, |v, cx| v.hold(false, cx));
                let r = h.live[i].view.read(cx).rect();
                h.screens = native::screens(cx);
                if let Some(p) = h.den.get(&id) {
                    p.spot = Some((r.x + r.w / 2., r.y + r.h));
                }
                h.den.save();
                h.settle(i, cx);
                h.sync(cx);
            });
        })
        .detach();
    }

    /// Pulls a pet back onto a screen if it is partly off it, or its screen is gone.
    fn settle(&mut self, i: usize, cx: &mut Context<Self>) {
        let v = self.live[i].view.read(cx);
        let (r, native) = (v.rect(), v.native);
        let to = pet::settle(Some((r.x + r.w / 2., r.y + r.h)), (r.w, r.h), i, &self.screens);
        if to != r && let Some(n) = native {
            native::place(n, to, cx);
        }
        self.follow(i, cx);
    }

    /// Keeps a bubble next to its pet.
    fn follow(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(b) = self.live[i].bubble.clone() else { return };
        let pet = self.live[i].view.read(cx).rect();
        let screen = pet::screen_of(pet, &self.screens);
        b.update(cx, |b, cx| {
            let Some(want) = b.want else { return };
            if !native::MOVES {
                return;
            }
            let (r, above, tail) = pet::place_bubble(pet, want, screen);
            if (above, tail) != (b.above, b.tail) {
                (b.above, b.tail) = (above, tail);
                cx.notify();
            }
            if b.rect != Some(r) && let Some(n) = b.native {
                b.rect = Some(r);
                native::place(n, r, cx);
            }
        });
    }

    fn submit(&mut self, id: &str, text: String, files: Vec<String>, chat: Option<String>, cx: &mut Context<Self>) {
        let Some(l) = self.at(id) else { return };
        (l.open, l.word, l.news) = (None, None, None);
        l.sending = true;
        l.touched = Instant::now();
        self.sync(cx);
        let (app, id) = (self.app.clone(), id.to_string());
        cx.spawn(async move |this, cx| {
            let mut out = Sent::No(tr("Vouy took too long to get ready. Try again."));
            for turn in 0..300 {
                let Ok(r) = app.update(cx, |app, cx| app.pet_send(&text, &files, chat.as_deref(), turn, cx)) else { return };
                if r != Sent::Wait {
                    out = r;
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(150)).await;
            }
            let _ = this.update(cx, |h, cx| {
                let Some(l) = h.at(&id) else { return };
                l.sending = false;
                match out {
                    Sent::Task(task, queued) => {
                        l.task = Some(task.clone());
                        l.chat = Some(task.clone());
                        h.asked.insert(task);
                        if queued {
                            h.say(&id, Talk::Word(tr("Got it. I will do that next.")), cx);
                        }
                    }
                    Sent::No(why) => return h.say(&id, Talk::Trouble(why), cx),
                    Sent::Handled | Sent::Wait => {}
                }
                h.sync(cx);
            });
        })
        .detach();
    }

    fn answer(&mut self, id: &str, task: &str, key: &(u64, String), option: String, cx: &mut Context<Self>) {
        let (task, key) = (task.to_string(), key.clone());
        let _ = self.app.update(cx, |app, cx| {
            // Only the exact request that was on screen.
            if app.sessions.get(&task).and_then(|s| s.permission.as_ref()).is_some_and(|p| Ask::of(p).key == key) {
                let kept = app.active.replace(task);
                app.answer(Some(option), cx);
                app.active = kept;
            }
        });
        if let Some(l) = self.at(id) {
            l.touched = Instant::now();
        }
        self.sync(cx);
    }

    /// Brings the main window forward, at this chat if there is one.
    fn show_app(&mut self, id: &str, chat: Option<String>, cx: &mut Context<Self>) {
        if let Some(l) = self.at(id) {
            (l.open, l.word, l.news) = (None, None, None);
        }
        if let Some(chat) = chat {
            let _ = self.app.update(cx, |app, cx| {
                if let Some(t) = app.projects.iter().flat_map(|p| p.threads.iter()).find(|t| t.id == chat).cloned() {
                    app.ext.open = false;
                    app.open(&t, cx);
                }
            });
        }
        cx.activate(true);
        let main = self.main;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, w, _| w.activate_window());
        });
        self.sync(cx);
    }

    fn open_settings(&mut self, id: &str, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            app.show_settings(crate::view_settings::Section::Pet, cx);
            cx.notify();
        });
        self.show_app(id, None, cx);
    }

    // The page in Settings.

    fn start_edit(&mut self, pet: Pet, fresh: bool, cx: &mut Context<Self>) {
        self.name.update(cx, |i, cx| i.set_text(pet.name.clone(), cx));
        self.line.update(cx, |i, cx| i.set_text(pet.line.clone(), cx));
        self.edit = Some(Edit { pet, fresh });
        cx.notify();
    }

    fn end_edit(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(mut e) = self.edit.take() else { return };
        if keep {
            let name = pet::tidy(self.name.read(cx).text(), pet::NAME_LEN);
            e.pet.name = if name.is_empty() { tr("Pet") } else { name };
            e.pet.line = pet::tidy(self.line.read(cx).text(), pet::LINE_LEN);
            if let Some(p) = self.den.get(&e.pet.id) {
                // It may have been moved or put away meanwhile.
                (e.pet.out, e.pet.spot) = (p.out, p.spot);
                *p = e.pet.clone();
            } else if self.den.pets.len() < pet::MAX_PETS {
                let id = e.pet.id.clone();
                self.den.pets.push(e.pet.clone());
                if self.den.on {
                    self.den.show(&id, true);
                }
            }
        }
        self.apply(cx);
    }

    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        self.edit = None;
        self.den.remove(id);
        self.apply(cx);
    }

}

#[derive(PartialEq)]
enum Sent {
    /// Not ready yet; ask again.
    Wait,
    Task(String, bool),
    /// A command such as /model that starts no task.
    Handled,
    No(String),
}

impl VouyApp {
    /// Sends through the composer's own path without touching what is typed or
    /// open in the main window.
    fn pet_send(&mut self, text: &str, files: &[String], chat: Option<&str>, turn: usize, cx: &mut Context<Self>) -> Sent {
        if turn == 0 && (self.needs_provider || !crate::config::has_connected_provider() && self.config("model").is_none()) {
            return Sent::No(tr("Connect a provider in Settings first."));
        }
        let known = |app: &Self, id: &str| app.projects.iter().flat_map(|p| p.threads.iter()).find(|t| t.id == id).cloned();
        let id = match chat {
            Some(id) => {
                let ready = self.sessions.get(id).is_some_and(|s| s.running || s.loaded && self.owners.contains_key(&s.engine.key));
                if !ready {
                    let Some(t) = known(self, id) else { return Sent::No(tr("This chat is no longer there. Start a new task.")) };
                    if turn == 0 {
                        self.open(&t, cx);
                    }
                    return Sent::Wait;
                }
                id.to_string()
            }
            None => {
                let draft = self.sessions.values().find(|s| s.draft && s.items.is_empty() && s.cwd == self.cwd && self.owners.contains_key(&s.engine.key)).map(|s| (s.id.clone(), s.engine.clone()));
                match draft {
                    Some((_, e)) if e.memory_stale() => {
                        self.reset_draft(cx);
                        return Sent::Wait;
                    }
                    Some((id, _)) => id,
                    None => {
                        if turn % 100 == 0 {
                            self.start_draft(cx);
                        }
                        return Sent::Wait;
                    }
                }
            }
        };
        let (body, with) = (text.to_string(), files.to_vec());
        let again = id.clone();
        if chat.is_some() && self.after_new_memory(&id, cx, move |app, cx| {
            app.send_as(&again, body, with, vec![], true, cx);
        }) {
            return Sent::Task(id, false);
        }
        let home = self.active.as_ref() == Some(&id) && chat.is_none();
        let queued = self.sessions.get(&id).is_some_and(|s| s.running);
        let (error, making) = (self.engine_error.take(), self.worktree.creating);
        let sent = self.send_as(&id, text.to_string(), files.to_vec(), vec![], true, cx);
        if sent && home {
            // The main window was on the empty page. Keep it there, on the next draft.
            self.active = None;
        }
        let why = std::mem::replace(&mut self.engine_error, error);
        cx.notify();
        if sent || self.worktree.creating > making {
            Sent::Task(id, queued)
        } else {
            why.map_or(Sent::Handled, Sent::No)
        }
    }
}

// The pet itself.

/// How a character is drawn, in parts of its square picture.
const TOP: f32 = 36. / 288.;
const FEET: f32 = 246. / 288.;
const TALL: f32 = 216. / 288.;

#[derive(Clone, Copy, PartialEq)]
enum Bounce {
    Hop,
    Squash,
}

struct PetView {
    pet: Pet,
    top: bool,
    mood: Mood,
    held: bool,
    frame: Option<Arc<RenderImage>>,
    /// Decoded frames of the clip that loops while working.
    reel: Vec<Arc<RenderImage>>,
    bounce: Option<(Bounce, Instant)>,
    zz: bool,
    shown: bool,
    task: Option<Task<()>>,
    press: Option<Point<Pixels>>,
    stroke: (f32, f32, Instant),
    petted: Instant,
    window: Option<AnyWindowHandle>,
    native: Option<usize>,
    last: Rect,
    closed: bool,
}

fn quiet_motion(cx: &App) -> bool {
    cx.reduce_motion() || crate::config::reduced_motion_enabled()
}

fn window_size(p: &Pet) -> (f32, f32) {
    let s = p.size.points();
    (s, (s * TALL).round())
}

fn options(r: Rect, focus: bool, top: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))))),
        titlebar: None,
        focus,
        show: true,
        kind: if top || !cfg!(target_os = "linux") { WindowKind::PopUp } else { WindowKind::Normal },
        is_movable: true,
        is_resizable: false,
        is_minimizable: false,
        inactive_frame_interval: Some(Duration::from_millis(16)),
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: if cfg!(target_os = "linux") { Some(gpui::WindowDecorations::Client) } else { None },
        app_id: Some("uy.vo.app.pet".into()),
        ..Default::default()
    }
}

fn open_pet(pet: Pet, slot: usize, top: bool, screens: &[Rect], cx: &mut Context<Host>) -> Entity<PetView> {
    let (w, h) = window_size(&pet);
    let r = pet::settle(pet.spot, (w, h), slot, screens);
    let s = w;
    let long_ago = Instant::now();
    let view = cx.new(|cx| {
        cx.on_release(|v: &mut PetView, cx| v.empty(cx)).detach();
        PetView {
            pet,
            top,
            mood: Mood::Idle,
            held: false,
            frame: None,
            reel: vec![],
            bounce: None,
            zz: false,
            shown: true,
            task: None,
            press: None,
            stroke: (0., 0., long_ago),
            petted: long_ago,
            window: None,
            native: None,
            last: r,
            closed: false,
        }
    });
    let v = view.clone();
    cx.open_window(options(r, false, top), move |window, cx| {
        v.update(cx, |v, cx| {
            if v.closed {
                window.remove_window();
                return;
            }
            v.window = Some(window.window_handle());
            v.native = native::id(window);
            if let Some(n) = v.native {
                native::setup(n, top, false, Rect::new(s * 0.08, s * (0.2 - TOP), s * 0.84, s * 0.68), cx);
                native::place(n, r, cx);
            }
            cx.observe_window_bounds(window, |v: &mut PetView, window, cx| {
                let b = window.bounds();
                v.last = Rect::new(b.origin.x.into(), b.origin.y.into(), b.size.width.into(), b.size.height.into());
                let id = v.pet.id.clone();
                later(cx, move |h, cx| {
                    if let Some(i) = h.live.iter().position(|l| l.id == id) {
                        h.follow(i, cx);
                    }
                });
            })
            .detach();
            cx.observe_window_visibility(window, |v: &mut PetView, seen, _, cx| {
                v.shown = seen.is_visible();
                v.play(cx);
            })
            .detach();
            v.play(cx);
        });
        v
    })
    .detach_and_log_err(cx);
    view
}

async fn show(v: &WeakEntity<PetView>, cx: &mut gpui::AsyncApp, clip: &Arc<Clip>, i: usize) -> bool {
    let c = clip.clone();
    let img = cx.background_executor().spawn(async move { c.decode(i) }).await;
    v.update(cx, |v, cx| v.put(img, cx)).is_ok()
}

async fn run(v: &WeakEntity<PetView>, cx: &mut gpui::AsyncApp, clip: &Arc<Clip>, from: usize, fps: u16) -> bool {
    let gap = Duration::from_micros(1_000_000 / clip.fps().min(fps).max(1) as u64);
    for i in from..clip.count() {
        let wait = cx.background_executor().timer(gap);
        if !show(v, cx, clip, i).await {
            return false;
        }
        wait.await;
    }
    true
}

impl PetView {
    fn rect(&self) -> Rect {
        self.native.and_then(native::frame).unwrap_or(self.last)
    }

    fn put(&mut self, img: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let Some(img) = img else { return };
        if self.frame.as_ref().is_some_and(|f| Arc::ptr_eq(f, &img)) {
            return;
        }
        if let Some(old) = self.frame.replace(img)
            && !self.reel.iter().any(|r| Arc::ptr_eq(r, &old))
        {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn empty(&mut self, cx: &mut App) {
        for f in self.reel.drain(..).chain(self.frame.take()) {
            cx.drop_image(f, None);
        }
    }

    fn feel(&mut self, mood: Mood, cx: &mut Context<Self>) {
        if self.mood != mood {
            let woke = self.mood == Mood::Asleep;
            self.mood = mood;
            if woke || mood == Mood::Asking {
                self.jump(Bounce::Hop, cx);
            }
            self.play(cx);
        }
    }

    /// The task ended while its chat was open: a reaction without a bubble.
    fn cheer(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.jump(if ok { Bounce::Hop } else { Bounce::Squash }, cx);
    }

    fn hold(&mut self, held: bool, cx: &mut Context<Self>) {
        self.held = held;
        if !held {
            self.jump(Bounce::Squash, cx);
        }
        self.play(cx);
    }

    fn jump(&mut self, b: Bounce, cx: &mut Context<Self>) {
        if !quiet_motion(cx) {
            self.bounce = Some((b, Instant::now()));
        }
        cx.notify();
    }

    /// Restarts the motion for the current mood. Nothing runs while the window is covered.
    fn play(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        if !self.shown || self.closed {
            return;
        }
        let (mood, held, still) = (self.mood, self.held, quiet_motion(cx));
        let look = self.pet.look.clone();
        for f in std::mem::take(&mut self.reel) {
            if !self.frame.as_ref().is_some_and(|c| Arc::ptr_eq(c, &f)) {
                cx.drop_image(f, None);
            }
        }
        self.zz = false;
        cx.notify();
        self.task = Some(cx.spawn(async move |v, cx| {
            let vouy = look == "vouy";
            let work = cx.background_executor().clone();
            let load = |what: &'static str| {
                let look = look.clone();
                work.spawn(async move {
                    let name = format!("{look}-{what}");
                    let small = format!("{name}-small");
                    Clip::load(if Clip::exists(&small) { &small } else { &name })
                })
            };
            let Some(idle) = load("idle").await else { return };
            // The frame with the eyes closed.
            let shut = idle.count() * 5 / 6;
            if held {
                if let Some(c) = load("happy").await {
                    show(&v, cx, &c, c.count() / 4).await;
                }
                return;
            }
            let first = if matches!(mood, Mood::Asleep | Mood::Sad) { shut } else { 0 };
            if !show(&v, cx, &idle, first).await || still && mood != Mood::Working {
                let _ = v.update(cx, |v, cx| {
                    v.zz = mood == Mood::Asleep;
                    cx.notify();
                });
                return;
            }
            match mood {
                Mood::Sad => return,
                Mood::Asleep => loop {
                    cx.background_executor().timer(Duration::from_millis(1800)).await;
                    if v.update(cx, |v, cx| {
                        v.zz = !v.zz;
                        cx.notify();
                    }).is_err() {
                        return;
                    }
                },
                Mood::Working => {
                    let clip = load("work").await.unwrap_or(idle);
                    if still {
                        show(&v, cx, &clip, 0).await;
                        return;
                    }
                    // Decoded once, then the same few frames go round.
                    let c = clip.clone();
                    let reel: Vec<_> = cx.background_executor().spawn(async move { (0..c.count()).filter_map(|i| c.decode(i)).collect() }).await;
                    if v.update(cx, |v, _| v.reel = reel.clone()).is_err() || reel.len() < 2 {
                        return;
                    }
                    let gap = Duration::from_micros(1_000_000 / clip.fps().clamp(1, 12) as u64);
                    let mut i = 0;
                    loop {
                        let img = reel[i % reel.len()].clone();
                        if v.update(cx, |v, cx| v.put(Some(img), cx)).is_err() {
                            return;
                        }
                        cx.background_executor().timer(gap).await;
                        i += 1;
                    }
                }
                Mood::Happy | Mood::Asking => {
                    let clip = load(if mood == Mood::Happy || !vouy { "happy" } else { "wave" }).await;
                    let hop = clip.is_none();
                    for turn in 0.. {
                        // Cheers twice, and waves again now and then while it waits.
                        if turn > 0 {
                            let rest = if mood == Mood::Happy { 250 } else { 8000 };
                            cx.background_executor().timer(Duration::from_millis(rest)).await;
                        }
                        if turn > 1 && mood == Mood::Happy {
                            break;
                        }
                        if v.update(cx, |v, cx| if hop { v.jump(Bounce::Hop, cx) }).is_err() || !run(&v, cx, clip.as_ref().unwrap_or(&idle), 0, 24).await {
                            return;
                        }
                    }
                }
                Mood::Idle => {}
            }
            // Idle: a held pose and a blink every few seconds. The blink sits at the
            // end of the clip, which runs back into the held pose.
            loop {
                if !show(&v, cx, &idle, 0).await {
                    return;
                }
                if idle.count() < 2 {
                    return;
                }
                let mut b = [0u8; 1];
                let _ = getrandom::fill(&mut b);
                cx.background_executor().timer(Duration::from_millis(5000 + b[0] as u64 * 16)).await;
                if !run(&v, cx, &idle, shut.saturating_sub(3), 12).await {
                    return;
                }
            }
        }));
    }

    /// Stroking back and forth over the pet, without a button down.
    fn stroked(&mut self, x: f32, cx: &mut Context<Self>) {
        let (last, sum, since) = self.stroke;
        if since.elapsed() > Duration::from_millis(1400) {
            self.stroke = (x, 0., Instant::now());
            return;
        }
        let sum = sum + (x - last).abs();
        self.stroke = (x, sum, since);
        if sum > self.pet.size.points() * 2.2 && self.petted.elapsed() > Duration::from_secs(3) {
            self.petted = Instant::now();
            self.stroke.1 = 0.;
            self.jump(Bounce::Squash, cx);
            let id = self.pet.id.clone();
            later(cx, move |h, cx| h.pat(&id, cx));
        }
    }
}

impl Render for PetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let s = self.pet.size.points();
        let (mut wide, mut tall, mut up) = if self.held { (0.95, 1.05, 0.) } else if self.mood == Mood::Asleep || self.mood == Mood::Sad { (1.03, 0.94, 0.) } else { (1., 1., 0.) };
        if let Some((b, at)) = self.bounce {
            let p = at.elapsed().as_secs_f32() / 0.28;
            if p >= 1. {
                self.bounce = None;
            } else {
                let wave = (p * std::f32::consts::PI).sin();
                match b {
                    Bounce::Hop => {
                        up = wave * s * 0.07;
                        tall *= 1. + 0.04 * wave;
                    }
                    Bounce::Squash => {
                        let w = wave * (1. - p * 0.5);
                        wide *= 1. + 0.09 * w;
                        tall *= 1. - 0.1 * w;
                    }
                }
                window.request_animation_frame();
            }
        }
        let (w, h) = (s * wide, s * tall);
        let id = self.pet.id.clone();
        let menu = id.clone();
        let files = id.clone();
        div()
            .id("pet")
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor_pointer()
            .children(self.frame.clone().map(|f| img(f).absolute().w(px(w)).h(px(h)).left(px((s - w) / 2.)).top(px(s * (FEET - TOP) - h * FEET - up)).object_fit(gpui::ObjectFit::Fill)))
            .when(self.mood == Mood::Asleep, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(1.))
                        .left(px(s * 0.62))
                        .px(px(6.))
                        .py(px(1.))
                        .rounded_full()
                        .bg(t.menu)
                        .font_family("Geist")
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(10.))
                        .text_color(t.text)
                        .child(if self.zz { "zz" } else { "z" }),
                )
            })
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, _, _| v.press = Some(e.position)))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, window, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    if let Some(p) = v.press
                        && f32::from(p.x - e.position.x).hypot(f32::from(p.y - e.position.y)) > 4.
                    {
                        v.press = None;
                        let id = v.pet.id.clone();
                        native::drag(window);
                        later(cx, move |h, cx| h.grab(&id, cx));
                    }
                } else if e.pressed_button.is_none() {
                    v.stroked(e.position.x.into(), cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |v, _, _, cx| {
                if v.press.take().is_some() {
                    v.jump(Bounce::Squash, cx);
                    let id = id.clone();
                    later(cx, move |h, cx| h.poke(&id, cx));
                }
            }))
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                let id = menu.clone();
                later(cx, move |h, cx| h.open(&id, Some(Talk::Menu), cx));
            })
            .on_hover(cx.listener(|v, over: &bool, _, cx| {
                if *over && !v.held && v.press.is_none() && matches!(v.mood, Mood::Idle | Mood::Asleep) {
                    v.jump(Bounce::Hop, cx);
                }
            }))
            .on_drop(cx.listener(move |v, paths: &ExternalPaths, _, cx| {
                v.jump(Bounce::Squash, cx);
                let paths: Vec<String> = paths.paths().iter().filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string()).collect();
                let id = files.clone();
                later(cx, move |h, cx| {
                    h.open(&id, Some(Talk::Compose), cx);
                    if let Some(b) = h.at(&id).and_then(|l| l.bubble.clone()) {
                        b.update(cx, |b, cx| b.attach(paths, cx));
                    }
                });
            }))
    }
}

// The bubble.

struct Bubble {
    pet: String,
    name: String,
    talk: Talk,
    app: WeakEntity<VouyApp>,
    input: Entity<TextInput>,
    focus: FocusHandle,
    files: Vec<String>,
    /// The chat to go on with; none starts a new task.
    chat: Option<String>,
    /// The file dialog is open, which takes the keyboard for a while.
    choosing: bool,
    hint: String,
    glass: Option<(f32, bool)>,
    picking: bool,
    since: Instant,
    above: bool,
    tail: f32,
    want: Option<(f32, f32)>,
    rect: Option<Rect>,
    size: Rc<Cell<(f32, f32)>>,
    window: Option<AnyWindowHandle>,
    native: Option<usize>,
    closed: bool,
}

#[allow(clippy::too_many_arguments)]
fn open_bubble(id: String, pet: Pet, view: Entity<PetView>, talk: Talk, chat: Option<String>, app: WeakEntity<VouyApp>, top: bool, screens: &[Rect], cx: &mut Context<Host>) -> Entity<Bubble> {
    let at = view.read(cx).rect();
    let (r, above, tail) = pet::place_bubble(at, ROOM, pet::screen_of(at, screens));
    let keys = talk.keys();
    // A chat that was deleted cannot go on.
    let chat = chat.filter(|c| app.upgrade().is_some_and(|a| a.read(cx).projects.iter().any(|p| p.threads.iter().any(|t| &t.id == c))));
    let title = chat.as_ref().and_then(|c| app.upgrade()?.read(cx).projects.iter().flat_map(|p| p.threads.iter()).find(|t| &t.id == c).map(|t| pet::short(&pet::tidy(&t.title, 200), 32)));
    let ask = match title {
        Some(title) => crate::tf!("Reply to {title}", title = title),
        None => crate::tf!("Ask {name} anything", name = pet.name),
    };
    let bubble = cx.new(|cx| {
        let input = cx.new(|cx| TextInput::new(ask.clone(), cx).multiline());
        cx.subscribe(&input, |b: &mut Bubble, _, e: &InputEvent, cx| match e {
            InputEvent::Submit(_) => b.send(cx),
            InputEvent::PastedImage(p) => b.attach(vec![p.to_string_lossy().to_string()], cx),
            InputEvent::Changed => cx.notify(),
        })
        .detach();
        Bubble {
            pet: id,
            name: pet.name.clone(),
            talk,
            app,
            input,
            focus: cx.focus_handle(),
            files: vec![],
            chat,
            choosing: false,
            hint: ask.clone(),
            glass: None,
            picking: false,
            since: Instant::now(),
            above,
            tail,
            want: None,
            rect: None,
            size: Default::default(),
            window: None,
            native: None,
            closed: false,
        }
    });
    let b = bubble.clone();
    cx.open_window(options(r, keys, top), move |window, cx| {
        b.update(cx, |b, cx| {
            if b.closed {
                window.remove_window();
                return;
            }
            b.window = Some(window.window_handle());
            b.native = native::id(window);
            if let Some(n) = b.native {
                native::setup(n, top, keys, Rect::default(), cx);
            }
            if keys {
                let focus = if b.talk == Talk::Menu { b.focus.clone() } else { b.input.focus_handle(cx) };
                window.focus(&focus, cx);
                let mut was = false;
                cx.observe_window_activation(window, move |b: &mut Bubble, window, cx| {
                    if window.is_window_active() {
                        was = true;
                    } else if b.since.elapsed() < SETTLE {
                        // The bubble it replaced has just closed and taken the keyboard along.
                        window.activate_window();
                    } else if was && !b.choosing && (b.talk == Talk::Menu || b.input.read(cx).is_empty() && b.files.is_empty()) {
                        b.dismiss(true, cx);
                    }
                })
                .detach();
            }
        });
        b
    })
    .detach_and_log_err(cx);
    bubble
}

impl Bubble {
    fn attach(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        for p in paths {
            if !self.files.contains(&p) && self.files.len() < 10 {
                self.files.push(p);
            }
        }
        cx.notify();
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        self.choosing = true;
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some(tr("Attach").into()) });
        cx.spawn(async move |this, cx| {
            let paths = rx.await.ok().and_then(Result::ok).flatten().unwrap_or_default();
            let _ = this.update(cx, |b, cx| {
                b.choosing = false;
                b.attach(paths.iter().map(|p| p.to_string_lossy().to_string()).collect(), cx);
                if let Some(w) = b.window {
                    cx.defer(move |cx| {
                        let _ = w.update(cx, |_, w, _| w.activate_window());
                    });
                }
            });
        })
        .detach();
    }

    /// Wide enough for the longest line, until the pill is as wide as it gets.
    fn pill_width(&self, window: &Window, cx: &App) -> f32 {
        let text = Some(self.input.read(cx).text()).filter(|t| !t.is_empty()).unwrap_or(&self.hint).to_string();
        let font = gpui::Font { fallbacks: Some(crate::assets::emoji_fallbacks()), ..gpui::font("Geist") };
        let longest = text
            .lines()
            .map(|l| {
                let run = gpui::TextRun { len: l.len(), font: font.clone(), color: gpui::black(), background_color: None, underline: None, strikethrough: None };
                f32::from(window.text_system().shape_line(l.to_string().into(), px(14.), &[run], None).width)
            })
            .fold(0., f32::max);
        (longest.ceil() + 96.).clamp(300., WIDE)
    }

    fn dismiss(&mut self, blurred: bool, cx: &mut Context<Self>) {
        let id = self.pet.clone();
        later(cx, move |h, cx| {
            if let Some(l) = h.at(&id) {
                (l.word, l.news) = (None, None);
                l.blurred = blurred.then(Instant::now);
            }
            h.open(&id, None, cx);
        });
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() && self.files.is_empty() {
            return;
        }
        let (id, files, chat) = (self.pet.clone(), std::mem::take(&mut self.files), self.chat.clone());
        later(cx, move |h, cx| h.submit(&id, text, files, chat, cx));
    }

    fn act(&self, id: &'static str, label: String, primary: bool, cx: &mut Context<Self>, f: impl Fn(&mut Host, &str, &mut Context<Host>) + 'static) -> AnyElement {
        let (pet, f) = (self.pet.clone(), Rc::new(f));
        button(id, label, primary, cx)
            .on_click(move |_, _, cx| {
                let (pet, f) = (pet.clone(), f.clone());
                later(cx, move |h, cx| f(h, &pet, cx));
            })
            .into_any_element()
    }

    fn head(&self, text: &str, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::get(cx);
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(text.to_string()))
            .child(icon_button("pet-close", "close", 12., cx, cx.listener(|b, _, _, cx| b.dismiss(false, cx))).size(px(22.)).mr(px(-4.)))
    }

    fn body(&self, wide: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        match &self.talk {
            Talk::Step(s) | Talk::Word(s) => div().max_w(px(WIDE)).px(px(14.)).py(px(8.)).text_size(px(12.5)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(s.clone()).into_any_element(),
            Talk::Trouble(s) => div()
                .max_w(px(WIDE))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(self.head(s, cx))
                .child(div().flex().child(self.act("pet-app", tr("Open Vouy"), true, cx, |h, id, cx| h.show_app(id, None, cx))))
                .into_any_element(),
            Talk::News { task, ok, head, title, body } => {
                let (task, reply) = (task.clone(), task.clone());
                div()
                    .min_w(px(240.))
                    .max_w(px(WIDE))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(self.head(head, cx))
                    .when(!body.starts_with(title.as_str()), |d| d.child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.soft).child(title.clone())))
                    .when(!body.is_empty(), |d| d.child(div().text_size(px(13.)).line_height(px(19.)).text_color(if *ok { t.text } else { t.danger }).child(body.clone())))
                    .child(
                        div()
                            .pt(px(6.))
                            .flex()
                            .gap(px(6.))
                            .child(self.act("pet-open", tr("Open chat"), true, cx, move |h, id, cx| h.show_app(id, Some(task.clone()), cx)))
                            .child(self.act("pet-reply", tr("Reply"), false, cx, move |h, id, cx| {
                                if let Some(l) = h.at(id) {
                                    l.chat = Some(reply.clone());
                                    l.news = None;
                                }
                                h.open(id, Some(Talk::Compose), cx);
                            })),
                    )
                    .into_any_element()
            }
            Talk::Ask { task, title, head, ask } => {
                let mut row = div().pt(px(6.)).flex().flex_wrap().gap(px(6.));
                for (i, (option, name)) in ask.options.iter().enumerate() {
                    let (task, key, option, pet) = (task.clone(), ask.key.clone(), option.clone(), self.pet.clone());
                    row = row.child(button(SharedString::from(format!("pet-yes-{i}")), name.clone(), i == 0 && !ask.question, cx).on_click(cx.listener(move |b, _, _, cx| {
                        if b.since.elapsed() < SETTLE {
                            return;
                        }
                        let (task, key, option, pet) = (task.clone(), key.clone(), option.clone(), pet.clone());
                        later(cx, move |h, cx| h.answer(&pet, &task, &key, option, cx));
                    })));
                }
                let open = task.clone();
                let whole = !ask.options.is_empty();
                row = row.child(self.act("pet-review", if ask.question { tr("Answer in chat") } else { tr("Review in chat") }, !whole, cx, move |h, id, cx| h.show_app(id, Some(open.clone()), cx)));
                let what = if whole { ask.what.clone() } else { pet::short(&pet::tidy(&ask.what, 400), 140) };
                div()
                    .min_w(px(240.))
                    .max_w(px(WIDE))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(head.clone()))
                    .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.soft).child(title.clone()))
                    .child(if ask.question {
                        div().text_size(px(13.)).line_height(px(19.)).text_color(t.text).child(what)
                    } else {
                        div().font_family("Geist Mono").text_size(px(12.)).line_height(px(18.)).text_color(t.text).child(what)
                    })
                    .child(row)
                    .into_any_element()
            }
            Talk::Compose => {
                let ready = !self.input.read(cx).is_empty() || !self.files.is_empty();
                div()
                    .w(px(wide))
                    .min_h(px(PILL))
                    .px(px(8.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(4.))
                    .children((!self.files.is_empty()).then(|| {
                        div().px(px(8.)).flex().flex_wrap().gap_x(px(12.)).children(self.files.iter().enumerate().map(|(i, f)| {
                            let name = std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                            div()
                                .id(SharedString::from(format!("pet-file-{i}")))
                                .cursor_pointer()
                                .text_size(px(12.5))
                                .line_height(px(20.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.soft)
                                .hover(|s| s.text_color(t.danger).line_through())
                                .child(pet::short(&name, 30))
                                .on_click(cx.listener(move |b, _, _, cx| {
                                    if i < b.files.len() {
                                        b.files.remove(i);
                                    }
                                    cx.notify();
                                }))
                        }))
                    }))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(4.))
                            .child(icon_button("pet-attach", "plus", 17., cx, cx.listener(|b, _, _, cx| b.pick_files(cx))).size(px(30.)).rounded_full())
                            .child(div().flex_1().min_w_0().max_h(px(160.)).overflow_hidden().py(px(4.)).text_size(px(14.)).line_height(px(22.)).text_color(t.text).child(self.input.clone()))
                            .child(
                                div()
                                    .id("pet-send")
                                    .size(px(30.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .bg(if ready { t.accent } else { t.hover })
                                    .when(ready, |d| d.cursor_pointer())
                                    .child(icon("send", 16., if ready { t.on_accent } else { t.muted }))
                                    .on_click(cx.listener(|b, _, _, cx| b.send(cx))),
                            ),
                    )
                    .into_any_element()
            }
            Talk::Menu => {
                let others: Vec<(String, String)> = host(cx).map(|h| h.read(cx).den.pets.iter().filter(|p| !p.out).map(|p| (p.id.clone(), p.name.clone())).collect()).unwrap_or_default();
                let mut list = div().w(px(180.)).p(px(5.)).flex().flex_col();
                let row = |id: SharedString, label: String, f: Rc<dyn Fn(&mut Host, &str, &mut Context<Host>)>, cx: &App| {
                    let pet = self.pet.clone();
                    menu_item(id, label, false, cx).on_click(move |_, _, cx| {
                        let (pet, f) = (pet.clone(), f.clone());
                        later(cx, move |h, cx| f(h, &pet, cx));
                    })
                };
                if self.picking {
                    for (id, name) in others {
                        list = list.child(row(SharedString::from(format!("pet-swap-{id}")), name, Rc::new(move |h, from, cx| {
                            h.den.swap(from, &id);
                            h.apply(cx);
                        }), cx));
                    }
                    list = list.child(row("pet-more".into(), tr("Make a new pet"), Rc::new(|h, id, cx| {
                        h.start_edit(Pet::new("scout"), true, cx);
                        h.open_settings(id, cx);
                    }), cx));
                } else {
                    list = list
                        .child(row("pet-m-open".into(), tr("Open Vouy"), Rc::new(|h, id, cx| h.show_app(id, None, cx)), cx))
                        .child(row("pet-m-new".into(), tr("New task"), Rc::new(|h, id, cx| {
                            if let Some(l) = h.at(id) {
                                l.chat = None;
                            }
                            h.open(id, Some(Talk::Compose), cx);
                        }), cx))
                        .child(menu_item("pet-m-change", tr("Change pet"), false, cx).child(icon("chevron-right", 11., t.muted)).on_click(cx.listener(|b, _, _, cx| {
                            b.picking = true;
                            cx.notify();
                        })))
                        .child(row("pet-m-set".into(), tr("Pet settings"), Rc::new(|h, id, cx| h.open_settings(id, cx)), cx))
                        .child(row("pet-m-hide".into(), crate::tf!("Hide {name}", name = self.name), Rc::new(|h, id, cx| {
                            h.den.show(id, false);
                            h.apply(cx);
                        }), cx));
                }
                list.into_any_element()
            }
        }
    }
}

impl Render for Bubble {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let view = window.viewport_size();
        let ready = self.want.is_some();
        let (_, tall) = self.size.get();
        let round = if tall > 0. { (tall / 2.).min(PILL / 2.) } else { PILL / 2. };
        if self.glass != Some((round, t.is_dark())) && let Some(n) = self.native {
            self.glass = Some((round, t.is_dark()));
            native::glass(n, round, t.is_dark());
        }
        let wide = self.pill_width(window, cx);
        // One shape. Over the system's glass a thin coat of the menu colour keeps the
        // words readable on any wallpaper; without glass it is the plain colour.
        let card = div().rounded(px(round)).overflow_hidden().map(|d| if native::GLASS { d.bg(gpui::Hsla::from(t.menu).opacity(if t.is_dark() { 0.55 } else { 0.78 })) } else { d.bg(t.menu).border_1().border_color(t.line_strong) }).child(self.body(wide, cx));
        let above = self.above;
        let (w, _) = self.size.get();
        let left = (self.tail - w / 2.).clamp(0., (f32::from(view.width) - w).max(0.));
        let (size, this) = (self.size.clone(), cx.weak_entity());
        let measure = canvas(
            move |b, _, cx| {
                let now = (f32::from(b.size.width).ceil(), f32::from(b.size.height).ceil());
                if size.replace(now) != now {
                    let this = this.clone();
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |b, cx| {
                            b.want = Some(now);
                            let id = b.pet.clone();
                            cx.notify();
                            later(cx, move |h, cx| {
                                if let Some(i) = h.live.iter().position(|l| l.id == id) {
                                    h.follow(i, cx);
                                }
                            });
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        if ready && !native::MOVES {
            // The window keeps its room; only the bubble itself takes clicks.
            let (w, h) = self.size.get();
            let y = if above { f32::from(view.height) - h } else { 0. };
            window.set_input_region(Some(&[Bounds::new(point(px(left), px(y)), gpui::size(px(w), px(h)))]));
        }
        let stack = div().relative().flex_none().child(measure).child(card);
        let stack: AnyElement = if ready && !quiet_motion(cx) {
            crate::ui::appear("pet-bubble", stack, 0.).into_any_element()
        } else {
            stack.when(!ready, |d| d.opacity(0.)).into_any_element()
        };
        div()
            .id("bubble")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .text_color(t.text)
            .font(gpui::Font { fallbacks: Some(crate::assets::emoji_fallbacks()), ..gpui::font("Geist") })
            .on_key_down(cx.listener(|b, e: &gpui::KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    b.dismiss(false, cx);
                }
            }))
            .on_drop(cx.listener(|b, paths: &ExternalPaths, _, cx| {
                if b.talk == Talk::Compose {
                    let paths = paths.paths().iter().filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string()).collect();
                    b.attach(paths, cx);
                }
            }))
            // A fixed width, so the text wraps the same in a window of any size.
            .child(div().absolute().left(px(left)).when(above, |d| d.bottom_0()).when(!above, |d| d.top_0()).w(px(ROOM.0)).flex().items_start().child(stack))
    }
}

// The page in Settings.

/// A change to the pets from the page, made once the page is done drawing.
fn change(f: impl Fn(&mut Host, &mut Context<Host>) + 'static) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
    let f = Rc::new(f);
    move |_, _, cx| {
        let f = f.clone();
        later(cx, move |h, cx| f(h, cx));
    }
}

fn portrait(key: String, look: &str, points: f32) -> AnyElement {
    crate::sprite::sprite(key, format!("{look}-idle"), points).still().into_any_element()
}

/// One of a few choices, side by side. The chosen one is filled.
fn pick(id: String, label: String, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    div()
        .id(SharedString::from(id))
        .h(px(28.))
        .px(px(11.))
        .flex()
        .items_center()
        .rounded(px(9.))
        .cursor_pointer()
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on { t.text } else { t.muted })
        .when(on, |d| d.bg(t.selected))
        .hover(|s| s.text_color(t.text))
        .child(label)
}

impl VouyApp {
    pub(crate) fn page_pet(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = vec![self.heading("Pet", "A small friend on your desktop. It shows what Vouy is doing, and you can click it to ask for something.", cx)];
        let Some(home) = host(cx) else { return out };
        let h = home.read(cx);
        let den = h.den.clone();
        let edit = h.edit.as_ref().map(|e| (e.pet.clone(), e.fresh, h.name.clone(), h.line.clone()));
        let mut rows = vec![
            self.row(tr("Show pets on the desktop"), None, toggle("pet-on", den.on, cx).on_click(change(|h, cx| {
                let on = !h.den.on;
                h.den.switch(on);
                h.apply(cx);
            })).into_any_element(), cx).into_any_element(),
            self.row(tr("Stay on top"), Some(tr("Keep pets above other windows")), toggle("pet-top", den.top, cx).on_click(change(|h, cx| {
                h.den.top = !h.den.top;
                h.apply(cx);
            })).into_any_element(), cx).into_any_element(),
            self.row(tr("Show each step"), Some(tr("A short line while Vouy works, such as the file it is editing")), toggle("pet-steps", den.steps, cx).on_click(change(|h, cx| {
                h.den.steps = !h.den.steps;
                h.apply(cx);
            })).into_any_element(), cx).into_any_element(),
        ];
        if let Some(l) = native::limits() {
            let t = *Theme::get(cx);
            rows.push(div().pb(px(12.)).text_size(px(12.5)).line_height(px(18.)).text_color(t.muted).child(l).into_any_element());
        }
        out.push(self.group("On your desktop", rows, cx));
        out.push(match edit {
            Some((pet, fresh, name, line)) => self.pet_form(pet, fresh, name, line, cx),
            None => self.pet_list(&den, cx),
        });
        out
    }

    fn pet_list(&self, den: &Den, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let full = den.on && den.pets.iter().filter(|p| p.out).count() >= pet::MAX_OUT;
        let mut rows: Vec<AnyElement> = den
            .pets
            .iter()
            .map(|p| {
                let shown = den.on && p.out;
                let (id, edit) = (p.id.clone(), p.clone());
                let about = if p.line.is_empty() { format!("{}, {}", p.size.label(), p.tone.label()) } else { p.line.clone() };
                div()
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(portrait(format!("pet-face-{}", p.id), &p.look, 52.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(p.name.clone()))
                            .child(div().truncate().text_size(px(12.5)).text_color(t.muted).child(about)),
                    )
                    .child(button(SharedString::from(format!("pet-edit-{id}")), tr("Edit"), false, cx).on_click(change(move |h, cx| h.start_edit(edit.clone(), false, cx))))
                    .child(toggle(SharedString::from(format!("pet-out-{id}")), shown, cx).when(full && !shown, |d| d.opacity(0.4)).on_click(change(move |h, cx| {
                        let now = h.den.on && h.den.get(&id).is_some_and(|p| p.out);
                        if !h.den.on {
                            // Turning on one pet should not bring back the others.
                            for p in &mut h.den.pets {
                                p.out = false;
                            }
                        }
                        h.den.show(&id, !now);
                        h.apply(cx);
                    })))
                    .into_any_element()
            })
            .collect();
        let more = den.pets.len() < pet::MAX_PETS;
        rows.push(
            div()
                .min_h(px(50.))
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex_1().text_size(px(12.5)).text_color(t.muted).child(if !more {
                    crate::tf!("You can have up to {n} pets", n = pet::MAX_PETS)
                } else if full {
                    crate::tf!("{n} pets fit on the desktop. Hide one to show another.", n = pet::MAX_OUT)
                } else {
                    tr("Pick a character and dress it up")
                }))
                .when(more, |d| {
                    let next = pet::LOOKS.iter().map(|(k, _)| *k).find(|k| !den.pets.iter().any(|p| p.look == *k)).unwrap_or("vouy");
                    d.child(button("pet-new", tr("New pet"), den.pets.is_empty(), cx).on_click(change(move |h, cx| h.start_edit(Pet::new(next), true, cx))))
                })
                .into_any_element(),
        );
        self.group("Your pets", rows, cx)
    }

    fn pet_form(&self, p: Pet, fresh: bool, name: Entity<TextInput>, line: Entity<TextInput>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let set = |f: Rc<dyn Fn(&mut Pet)>| {
            change(move |h, cx| {
                if let Some(e) = &mut h.edit {
                    f(&mut e.pet);
                }
                cx.notify();
            })
        };
        let looks = crate::wardrobe::picker(
            "pet-look",
            &p.look,
            Rc::new(|look: String, _: &mut Window, cx: &mut App| {
                later(cx, move |h, cx| {
                    if let Some(e) = &mut h.edit {
                        // The name follows the character until it is changed.
                        let label = crate::wardrobe::name;
                        if label(&e.pet.look).is_some_and(|l| l == h.name.read(cx).text()) && let Some(l) = label(&look) {
                            h.name.update(cx, |i, cx| i.set_text(l, cx));
                        }
                        e.pet.look = look;
                    }
                    cx.notify();
                });
            }),
            cx,
        );
        let sizes = div().flex().gap(px(2.)).children(pet::Size::ALL.map(|s| pick(format!("pet-size-{}", s.key()), s.label(), p.size == s, cx).on_click(set(Rc::new(move |p| p.size = s)))));
        let tones = div().flex().gap(px(2.)).children(pet::Tone::ALL.map(|s| pick(format!("pet-tone-{}", s.key()), s.label(), p.tone == s, cx).on_click(set(Rc::new(move |p| p.tone = s)))));
        let wide = |i: &Entity<TextInput>, cx: &App| div().w(px(280.)).rounded(px(15.)).border_1().border_color(t.line_strong).child(crate::ui::field(i, cx)).into_any_element();
        let mut rows = vec![div().py(px(12.)).child(looks).into_any_element()];
        rows.push(self.row(tr("Name"), None, wide(&name, cx), cx).into_any_element());
        rows.push(self.row(tr("Size"), None, sizes.into_any_element(), cx).into_any_element());
        rows.push(self.row(tr("Manner"), Some(tr("How it talks in its bubble")), tones.into_any_element(), cx).into_any_element());
        rows.push(self.row(tr("Favorite line"), Some(tr("It says this when you pet it")), wide(&line, cx), cx).into_any_element());
        let id = p.id.clone();
        rows.push(
            div()
                .py(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .when(!fresh, |d| d.child(button("pet-remove", tr("Remove pet"), false, cx).text_color(t.danger).on_click(change(move |h, cx| h.remove(&id, cx)))))
                .child(div().flex_1())
                .child(button("pet-cancel", tr("Cancel"), false, cx).on_click(change(|h, cx| h.end_edit(false, cx))))
                .child(button("pet-save", tr("Save"), true, cx).on_click(change(|h, cx| h.end_edit(true, cx))))
                .into_any_element(),
        );
        self.group(if fresh { "New pet" } else { "Edit pet" }, rows, cx)
    }
}
