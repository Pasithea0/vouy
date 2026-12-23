use std::time::{Duration, Instant};

use gpui::{Animation, AnimationExt, AnyElement, AppContext, Context, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*, px};
use serde_json::Value;

use crate::app::VouyApp;
use crate::config;
use crate::engine;
use crate::i18n::{self, tr};
use crate::sprite::sprite;
use crate::theme::Theme;
use crate::ui::text_input::TextInput;
use crate::ui::{button, field, icon, mark, spinner, toggle};

const CONNECT: usize = 1;
const LOOK: usize = 2;
const PROFILE: usize = 3;
const LAST: usize = 4;
/// Where characters stand, as a share of the window's height, and where their
/// feet and their hair are inside a frame.
const GROUND: f32 = 0.83;
const FEET: f32 = 0.85;
const ROLES: [(&str, &str, &str); 4] = [
    ("developer", "Software developer", "Code, bugs, builds"),
    ("designer", "Product designer", "Screens and motion"),
    ("founder", "Founder or indie maker", "Idea to launch"),
    ("researcher", "Student or researcher", "Sources and answers"),
];

/// How the form signs in. The backend takes one of these three; nothing here guesses a fourth.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WayIn {
    Token,
    Password,
    Key,
}

/// One Hermes the backend found, as `discover` describes it.
#[derive(Clone)]
pub struct Candidate {
    pub url: String,
    pub label: String,
    pub version: Option<String>,
    /// `hermes`, `murmur` or `unknown`.
    pub kind: String,
    /// `ticket`, `password`, `token`, `key` or `none`.
    pub auth: String,
    /// A phrase such as "needs the dashboard password".
    pub needs: String,
}

/// One Hermes the backend has saved.
#[derive(Clone)]
pub struct Saved {
    pub name: String,
    pub url: String,
    pub auth: String,
    pub current: bool,
}

/// What the server page is showing.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Asking the backend who is on this network.
    Searching,
    /// The ones it found, or the sentence that says it found none.
    Found,
    /// An address and a way in.
    Form,
    /// Something failed: Retry and Manage servers.
    Failed,
    /// A server answers.
    Ready,
}

/// What `servers add` does once it has saved the server.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// Switch to it and ask `status` again: what Save and use, and a candidate's Use, do.
    Use,
    /// Leave the backend's own `--verify` verdict under the form.
    Test,
}

/// The first-run server page, and the same page reached from Settings later.
pub struct ServerPage {
    pub face: Face,
    /// The page the form was opened from, so Cancel goes back to it.
    pub back: Face,
    pub candidates: Vec<Candidate>,
    pub servers: Vec<Saved>,
    pub current: Option<String>,
    /// The backend's own words for the last failure.
    pub error: Option<String>,
    /// What Test or Save said, kept verbatim.
    pub note: Option<(bool, String)>,
    /// What is running, so its row can show a spinner: `search`, `status`, `list`, `test`,
    /// `save:<name>`, `use:<name>`, `remove:<name>`.
    pub busy: Option<String>,
    /// The address `status` answered on, and the saved name behind it.
    pub place: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub url: Entity<TextInput>,
    pub user: Entity<TextInput>,
    /// The token, password or key, whichever way in is chosen.
    pub secret: Entity<TextInput>,
    pub way: WayIn,
    /// `status` has answered once, so the page knows where it belongs.
    pub asked: bool,
    /// `discover` has run, so entering the step again does not scan a second time.
    pub searched: bool,
    /// The saved servers are shown under the page.
    pub managing: bool,
    /// Bumped whenever the page starts a new question. An answer for a page that has moved on
    /// is dropped instead of painted over what the person is looking at.
    pub seq: u64,
}

impl ServerPage {
    pub fn new(cx: &mut Context<VouyApp>) -> Self {
        let url = cx.new(|cx| TextInput::new("http://umbrel.local:9120", cx));
        let user = cx.new(|cx| TextInput::new("Dashboard user", cx).translated());
        let secret = cx.new(|cx| TextInput::new("Paste the token from the dashboard", cx).translated().masked());
        Self {
            face: Face::Searching,
            back: Face::Found,
            candidates: Vec::new(),
            servers: Vec::new(),
            current: None,
            error: None,
            note: None,
            busy: None,
            place: None,
            name: None,
            version: None,
            url,
            user,
            secret,
            way: WayIn::Token,
            asked: false,
            searched: false,
            managing: false,
            seq: 0,
        }
    }
}

fn rise<E: Styled + IntoElement + 'static>(id: impl Into<SharedString>, el: E, delay: f32) -> impl IntoElement {
    let delay = delay.min(0.18);
    let total = 260. + delay * 1000.;
    let start = delay * 1000. / total;
    el.with_animation(id.into(), Animation::new(Duration::from_millis(total as u64)), move |d, p| {
        let q = ((p - start) / (1. - start)).clamp(0., 1.);
        let e = 1. - (1. - q).powi(4);
        if config::reduced_motion_enabled() { d } else { d.opacity(e).relative().top(px((1. - e) * 8.)) }
    })
}

/// The document a verb answered, without an envelope an older backend may wrap it in.
fn payload(doc: &Value) -> &Value {
    doc.get("data").filter(|d| d.is_object()).unwrap_or(doc)
}

fn text_of(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string).filter(|s| !s.trim().is_empty())
}

/// The backend's own sentence for a refusal. Nothing here rewrites it.
fn complaint(doc: &Value) -> Option<String> {
    text_of(&payload(doc)["error"]).or_else(|| text_of(&doc["error"]))
}

/// Whether the document says a server answered. The contract puts `connected` at the top; a
/// build that only answers `ok` after it dialled and listed capabilities counts as well.
fn answered(doc: &Value) -> bool {
    let page = payload(doc);
    if let Some(flag) = page["connected"].as_bool() {
        return flag;
    }
    doc["ok"].as_bool() == Some(true) && complaint(doc).is_none() && (page["url"].is_string() || page["address"].is_string() || page["socket"].is_string())
}

fn candidates_of(doc: &Value) -> Vec<Candidate> {
    let list = payload(doc)["candidates"].as_array().cloned().unwrap_or_default();
    list.iter()
        .filter_map(|c| -> Option<Candidate> {
            let url = text_of(&c["url"])?;
            Some(Candidate {
                label: text_of(&c["label"]).unwrap_or_else(|| url.clone()),
                version: text_of(&c["version"]),
                kind: text_of(&c["kind"]).unwrap_or_else(|| "unknown".into()),
                auth: text_of(&c["auth"]).unwrap_or_else(|| "none".into()),
                needs: text_of(&c["needs"]).unwrap_or_default(),
                url,
            })
        })
        .collect()
}

fn servers_of(doc: &Value) -> (Vec<Saved>, Option<String>) {
    let page = payload(doc);
    let list = page["servers"].as_array().cloned().unwrap_or_default();
    let servers = list
        .iter()
        .filter_map(|s| -> Option<Saved> {
            Some(Saved {
                name: text_of(&s["name"])?,
                url: text_of(&s["url"]).unwrap_or_default(),
                auth: text_of(&s["auth"]).unwrap_or_default(),
                current: s["current"].as_bool().unwrap_or(false),
            })
        })
        .collect();
    (servers, text_of(&page["current"]))
}

/// The name a saved server gets: its host, as it would be typed. `http://umbrel.local:9120/`
/// becomes `umbrel.local:9120`.
fn server_name(url: &str) -> String {
    let url = url.trim();
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    rest.split('/').next().unwrap_or(rest).to_string()
}

/// A field with the word that says what goes in it.
fn form_row(label: &str, input: &Entity<TextInput>, on: Hsla, cx: &mut Context<VouyApp>) -> gpui::Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(div().w(px(74.)).flex_none().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.68)).child(tr(label)))
        .child(field(input, cx).flex_1().min_w_0())
}

/// A line of the backend's own words, in the colour a failure gets.
fn tell(msg: &str, bad: bool, t: &Theme, on: Hsla) -> gpui::Div {
    div()
        .w_full()
        .px(px(14.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded(px(16.))
        .bg(on.opacity(0.10))
        .text_size(px(13.5))
        .line_height(px(19.))
        .text_color(if bad { t.danger } else { on.opacity(0.9) })
        .child(icon(if bad { "alert" } else { "info" }, 16., if bad { t.danger } else { on.opacity(0.7) }))
        .child(div().flex_1().min_w_0().child(tr(msg)))
}

/// Rough width of a headline in letters. Chinese, Japanese and Korean ones are twice as wide.
fn width(s: &str) -> f32 {
    s.chars().map(|c| if c as u32 > 0x2e80 { 1.8 } else { 1. }).sum()
}

/// Splits a headline where its two lines come out most even.
fn two_lines(s: &str) -> Vec<String> {
    let cut = s.match_indices(' ').map(|(i, _)| i).min_by_key(|i| width(&s[..*i]).max(width(&s[i + 1..])) as u32);
    match cut {
        Some(i) => vec![s[..i].to_string(), s[i + 1..].to_string()],
        None => vec![s.to_string()],
    }
}

/// Fades a full-window layer in without moving what is placed inside it.
fn layer(id: String, inner: gpui::Div, delay: f32) -> gpui::Div {
    div().absolute().inset_0().child(rise(id, div().size_full().child(inner), delay))
}

/// Text that sits straight on the landscape.
fn ink(t: &Theme) -> Hsla {
    if t.is_dark() { gpui::white() } else { t.text }
}

/// A character standing on the ground, centred on `x`.
fn standing(key: impl Into<SharedString>, clip: impl Into<SharedString>, x: f32, ground: f32, size: f32, still: bool) -> gpui::Div {
    let s = sprite(key, clip, size);
    div().absolute().left(px(x - size / 2.)).top(px(ground - size * FEET)).child(if still { s.still() } else { s })
}

fn wide_button(id: &'static str, glyph: &str, label: String, primary: bool, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    let t = *Theme::get(cx);
    let ink = if primary { t.on_accent } else { t.text };
    button(id, label, primary, cx).h(px(42.)).px(px(20.)).gap(px(9.)).text_size(px(14.5)).child(icon(glyph, 16., ink))
}

/// The crew member that stands for each kind of work.
fn role_look(role: &str) -> &'static str {
    match role {
        "developer" => "maker",
        "designer" => "writer",
        "founder" => "keeper",
        "researcher" => "critic",
        _ => "",
    }
}

fn saved_role() -> String {
    crate::db::pref("profile_role").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

impl VouyApp {
    fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        let _ = config::set_onboarded();
        self.onboarding = None;
        self.reset_draft(cx);
        cx.notify();
    }

    fn onboarding_step(&mut self, step: usize, cx: &mut Context<Self>) {
        self.onboarding = Some(step.min(LAST));
        self.onboarding_at = Instant::now();
        self.prefs.key_for = None;
        self.prefs.status = None;
        self.reload_providers();
        if step == CONNECT {
            self.server_enter(cx);
        }
        cx.notify();
    }

    fn progress(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        div()
            .flex()
            .items_center()
            .children([CONNECT, LOOK, PROFILE].map(|n| {
                div()
                    .id(("ob-rail", n))
                    .px(px(3.))
                    .py(px(12.))
                    .cursor_pointer()
                    .child(div().w(px(if n == step { 44. } else { 22. })).h(px(5.)).rounded_full().bg(on.opacity(if n <= step { 1. } else { 0.28 })))
                    .on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(n, cx)))
            }))
            .into_any_element()
    }

    /// A question is about to be asked: every answer that is not for this page is dropped.
    fn server_tick(&mut self) -> u64 {
        self.server.seq = self.server.seq.wrapping_add(1);
        self.server.seq
    }

    /// Runs on the first frame: does a Hermes answer, and if not, who is missing? The window
    /// must not open onto a session that cannot start without saying so.
    pub fn server_start(&mut self, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        cx.spawn(async move |this, cx| {
            let status = cx.background_executor().spawn(async { engine::ask(&["status"]) }).await;
            let live = matches!(&status, Ok(doc) if answered(doc));
            // Nothing answering is either "nobody here yet" or "the saved server stopped
            // answering". The saved list is the difference between search and failure.
            let servers = if live { None } else { Some(cx.background_executor().spawn(async { engine::ask(&["servers"]) }).await) };
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.asked = true;
                let was_failed = app.server.face == Face::Failed;
                let ready = app.server_land(status, servers);
                if ready {
                    // Someone already set up who only lost the server goes straight back to the
                    // window the moment it answers. A first run still walks the rest of the wizard.
                    if crate::config::onboarded() && app.onboarding.is_some() {
                        app.finish_onboarding(cx);
                        return;
                    }
                    if was_failed {
                        app.reset_draft(cx);
                    }
                } else {
                    // The server page is the only page that can lead anywhere, so it is what the
                    // wizard opens on. Nothing falls back to an engine that is no longer there.
                    if app.server.face == Face::Searching {
                        app.server_search(cx);
                    }
                    app.onboarding = Some(CONNECT);
                    app.onboarding_at = Instant::now();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts the page where `status` and the saved list say it belongs. Answers whether a server
    /// did; the callers decide what that means for the session.
    fn server_land(&mut self, status: Result<Value, String>, servers: Option<Result<Value, String>>) -> bool {
        if let Some(Ok(doc)) = &servers {
            let (list, current) = servers_of(doc);
            self.server.servers = list;
            self.server.current = current.clone();
            self.server.name = current;
        }
        let saved = self.server.current.is_some();
        match status {
            Ok(doc) if answered(&doc) => {
                let page = payload(&doc);
                self.server.face = Face::Ready;
                self.server.error = None;
                self.server.version = text_of(&page["version"]);
                self.server.place = text_of(&page["url"]).or_else(|| text_of(&page["address"])).or_else(|| self.server.name.clone());
                true
            }
            other => {
                let message = match other {
                    Ok(doc) => complaint(&doc).unwrap_or_else(|| tr("No Hermes answered on this network.")),
                    Err(e) => e,
                };
                self.server.error = Some(message);
                // A saved server that stopped answering is a failure the person can act on.
                // With nothing saved there is simply nobody here yet, and the page searches.
                self.server.face = if saved { Face::Failed } else { Face::Searching };
                false
            }
        }
    }

    /// Asks `status` again about the same server. Retry runs this, and every save that worked
    /// ends with it: the page only says connected when the backend says so.
    fn server_status(&mut self, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.busy = Some("status".into());
        self.server.note = None;
        cx.spawn(async move |this, cx| {
            let status = cx.background_executor().spawn(async { engine::ask(&["status"]) }).await;
            let servers = cx.background_executor().spawn(async { engine::ask(&["servers"]) }).await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.asked = true;
                app.server.busy = None;
                let was_failed = app.server.face == Face::Failed;
                let ready = app.server_land(status, Some(servers));
                if ready {
                    if crate::config::onboarded() && app.onboarding.is_some() {
                        app.finish_onboarding(cx);
                        return;
                    }
                    // A server answers where none did: the session that could not start gets
                    // another go, without asking the person to reopen the task.
                    if was_failed {
                        app.reset_draft(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn server_search(&mut self, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.face = Face::Searching;
        self.server.busy = Some("search".into());
        self.server.error = None;
        cx.spawn(async move |this, cx| {
            let doc = cx.background_executor().spawn(async { engine::ask(&["discover"]) }).await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.busy = None;
                app.server.searched = true;
                match doc {
                    Ok(doc) => {
                        app.server.candidates = candidates_of(&doc);
                        app.server.error = complaint(&doc);
                    }
                    Err(e) => {
                        app.server.candidates.clear();
                        app.server.error = Some(e);
                    }
                }
                app.server.face = Face::Found;
                cx.notify();
            });
        })
        .detach();
    }

    /// The saved list on its own, after a removal changed it.
    fn server_servers(&mut self, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.busy = Some("list".into());
        cx.spawn(async move |this, cx| {
            let doc = cx.background_executor().spawn(async { engine::ask(&["servers"]) }).await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.busy = None;
                match doc {
                    Ok(doc) => {
                        let (list, current) = servers_of(&doc);
                        app.server.servers = list;
                        app.server.current = current.clone();
                        app.server.name = current;
                        app.server.note = complaint(&doc).map(|e| (false, e));
                    }
                    Err(e) => app.server.note = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn server_use(&mut self, name: String, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.busy = Some(format!("use:{name}"));
        self.server.note = None;
        cx.spawn(async move |this, cx| {
            let doc = cx
                .background_executor()
                .spawn(async move {
                    let args = ["servers", "use", "--name", name.as_str()];
                    engine::ask(&args)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.busy = None;
                match doc {
                    Ok(doc) if complaint(&doc).is_none() => app.server_status(cx),
                    Ok(doc) => app.server.note = Some((false, complaint(&doc).unwrap_or_else(|| tr("The backend did not switch servers.")))),
                    Err(e) => app.server.note = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn server_remove(&mut self, name: String, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.busy = Some(format!("remove:{name}"));
        self.server.note = None;
        cx.spawn(async move |this, cx| {
            let doc = cx
                .background_executor()
                .spawn(async move {
                    let args = ["servers", "remove", "--name", name.as_str()];
                    engine::ask(&args)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.busy = None;
                match doc {
                    Ok(doc) if complaint(&doc).is_none() => app.server_servers(cx),
                    Ok(doc) => app.server.note = Some((false, complaint(&doc).unwrap_or_else(|| tr("The backend did not remove it.")))),
                    Err(e) => app.server.note = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves, and then either switches to it or leaves the backend's verdict alone.
    fn server_add(&mut self, args: Vec<String>, name: String, then: Then, cx: &mut Context<Self>) {
        let seq = self.server_tick();
        self.server.busy = Some(match then {
            Then::Use => format!("save:{name}"),
            Then::Test => "test".to_string(),
        });
        self.server.note = None;
        cx.spawn(async move |this, cx| {
            let (added, used) = cx
                .background_executor()
                .spawn(async move {
                    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    let added = engine::ask(&refs);
                    // A test stops at the backend's own verdict; a save goes on to switch to it.
                    let used = match (&added, then) {
                        (Ok(doc), Then::Use) if complaint(doc).is_none() => {
                            let args = ["servers", "use", "--name", name.as_str()];
                            Some(engine::ask(&args))
                        }
                        _ => None,
                    };
                    (added, used)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.server.seq != seq {
                    return;
                }
                app.server.busy = None;
                app.server_added(added, used, then, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn server_added(&mut self, added: Result<Value, String>, used: Option<Result<Value, String>>, then: Then, cx: &mut Context<Self>) {
        let added = match added {
            Ok(doc) => doc,
            Err(e) => {
                self.server.note = Some((false, e));
                return;
            }
        };
        if let Some(e) = complaint(&added) {
            self.server.note = Some((false, e));
            return;
        }
        match then {
            Then::Test => {
                let page = payload(&added);
                let verified = page["verified"].as_bool().unwrap_or(false);
                let place = text_of(&page["url"]).unwrap_or_else(|| tr("That server"));
                let line = if verified {
                    crate::tf!("Saved {place} and it answered.", place = place)
                } else {
                    tr("Saved, but the backend did not confirm that it answers.")
                };
                self.server.note = Some((verified, line));
            }
            Then::Use => {
                if let Some(reply) = used {
                    match reply {
                        Err(e) => {
                            self.server.note = Some((false, e));
                            return;
                        }
                        Ok(doc) => {
                            if let Some(e) = complaint(&doc) {
                                self.server.note = Some((false, e));
                                return;
                            }
                        }
                    }
                }
                self.server_status(cx);
            }
        }
    }

    /// The `servers add` line for what the form holds, or the field it is still missing.
    fn server_form_args(&self, name: &str, url: &str, verify: bool, cx: &Context<Self>) -> Result<Vec<String>, String> {
        let secret = self.server.secret.read(cx).text().trim().to_string();
        let user = self.server.user.read(cx).text().trim().to_string();
        let mut args = vec!["servers".to_string(), "add".to_string(), "--name".to_string(), name.to_string(), "--url".to_string(), url.to_string()];
        match self.server.way {
            WayIn::Token => {
                if secret.is_empty() {
                    return Err(tr("Paste the token from the Hermes dashboard."));
                }
                args.push("--token".to_string());
                args.push(secret);
            }
            WayIn::Password => {
                if user.is_empty() || secret.is_empty() {
                    return Err(tr("Enter the dashboard user and its password."));
                }
                args.push("--user".to_string());
                args.push(user);
                args.push("--password".to_string());
                args.push(secret);
            }
            WayIn::Key => {
                if secret.is_empty() {
                    return Err(tr("Paste the key this Hermes expects."));
                }
                args.push("--key".to_string());
                args.push(secret);
            }
        }
        if verify {
            args.push("--verify".to_string());
        }
        Ok(args)
    }

    fn server_save(&mut self, cx: &mut Context<Self>) {
        let url = self.server.url.read(cx).text().trim().to_string();
        if url.is_empty() {
            self.server.note = Some((false, tr("Enter the address, such as http://umbrel.local:9120.")));
            cx.notify();
            return;
        }
        let name = server_name(&url);
        match self.server_form_args(&name, &url, false, cx) {
            Ok(args) => self.server_add(args, name, Then::Use, cx),
            Err(e) => {
                self.server.note = Some((false, e));
                cx.notify();
            }
        }
    }

    fn server_test(&mut self, cx: &mut Context<Self>) {
        let url = self.server.url.read(cx).text().trim().to_string();
        if url.is_empty() {
            self.server.note = Some((false, tr("Enter the address, such as http://umbrel.local:9120.")));
            cx.notify();
            return;
        }
        let name = server_name(&url);
        match self.server_form_args(&name, &url, true, cx) {
            Ok(args) => self.server_add(args, name, Then::Test, cx),
            Err(e) => {
                self.server.note = Some((false, e));
                cx.notify();
            }
        }
    }

    /// Opens the form, pre-filled when a candidate needs a credential we must not guess.
    fn server_form(&mut self, url: Option<String>, cx: &mut Context<Self>) {
        self.server_tick();
        if self.server.face != Face::Form {
            self.server.back = self.server.face;
        }
        self.server.face = Face::Form;
        self.server.note = None;
        if let Some(url) = url {
            self.server.url.update(cx, |i, cx| i.set_text(url, cx));
        }
        cx.notify();
    }

    fn server_form_cancel(&mut self, cx: &mut Context<Self>) {
        self.server_tick();
        self.server.note = None;
        self.server.face = self.server.back;
        cx.notify();
    }

    /// A candidate is only used directly when its way in needs nothing secret. Anything else
    /// opens the form with its address, already set to the way in the backend reported.
    fn server_candidate_use(&mut self, c: Candidate, cx: &mut Context<Self>) {
        if c.auth != "none" && c.auth != "ticket" {
            self.server_form(Some(c.url.clone()), cx);
            self.server.way = match c.auth.as_str() {
                "password" => WayIn::Password,
                "key" => WayIn::Key,
                _ => WayIn::Token,
            };
            // The backend's own phrase for what this one wants, in its own words.
            if !c.needs.is_empty() {
                self.server.note = Some((true, c.needs.clone()));
            }
            cx.notify();
            return;
        }
        // A ticket is the local way in: `servers add` with no credential at all, which is how a
        // bare address is treated on the command line.
        let name = server_name(&c.url);
        let args = vec!["servers".to_string(), "add".to_string(), "--name".to_string(), name.clone(), "--url".to_string(), c.url];
        self.server_add(args, name, Then::Use, cx);
    }

    fn server_way(&mut self, way: WayIn, cx: &mut Context<Self>) {
        if self.server.way != way {
            self.server.way = way;
            self.server.note = None;
            // A credential typed for one way in is not carried into another.
            self.server.secret.update(cx, |i, cx| i.clear(cx));
        }
        cx.notify();
    }

    fn server_manage(&mut self, cx: &mut Context<Self>) {
        self.server.managing = true;
        self.server.note = None;
        self.server_servers(cx);
    }

    /// Entering the CONNECT step: find out, or show what already failed.
    fn server_enter(&mut self, cx: &mut Context<Self>) {
        if !self.server.asked {
            self.server_status(cx);
        } else if !matches!(self.server.face, Face::Ready | Face::Failed | Face::Form) && !self.server.searched && self.server.busy.is_none() {
            self.server_search(cx);
        }
        cx.notify();
    }

    /// The same page, opened from Settings, where there is no wizard to hold it.
    pub(crate) fn server_settings(&mut self, cx: &mut Context<Self>) {
        self.prefs.server_open = true;
        if !self.server.asked {
            self.server.face = Face::Searching;
        }
        self.server.managing = true;
        self.server.note = None;
        self.server_status(cx);
        cx.notify();
    }

    fn server_settings_close(&mut self, cx: &mut Context<Self>) {
        self.prefs.server_open = false;
        self.server_tick();
        cx.notify();
    }

    /// The one line Settings shows about the server.
    pub fn server_line(&self) -> String {
        match self.server.face {
            Face::Ready => match (&self.server.version, self.server.place.clone().or_else(|| self.server.name.clone())) {
                (Some(v), Some(place)) => crate::tf!("Connected to Hermes {version} at {place}", version = v, place = place),
                (None, Some(place)) => crate::tf!("Connected to Hermes at {place}", place = place),
                _ => tr("Connected"),
            },
            Face::Failed => self.server.error.clone().unwrap_or_else(|| tr("The saved server did not answer.")),
            Face::Searching if self.server.busy.as_deref() == Some("status") => tr("Checking…"),
            _ => tr("Not connected."),
        }
    }

    fn server_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        div().w_full().flex().flex_col().gap(px(12.)).child(self.server_body(on, cx)).into_any_element()
    }

    /// The saved servers, with the one in use marked. `Use` and `Remove` are the backend's own
    /// verbs, so the list can never disagree with what the next session will do.
    fn server_list(&self, on: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = div().w_full().flex().flex_col().gap(px(4.));
        for s in self.server.servers.iter() {
            let name = s.name.clone();
            let key = format!("use:{name}");
            let busy = self.server.busy.as_deref() == Some(key.as_str());
            let current = s.current || self.server.current.as_deref() == Some(s.name.as_str());
            let use_name = name.clone();
            let remove_name = name.clone();
            let action: AnyElement = if current {
                div().flex_none().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.7)).child(tr("In use")).into_any_element()
            } else if busy {
                spinner(SharedString::from(format!("ob-srv-row-{name}")), 16., on).into_any_element()
            } else {
                button(SharedString::from(format!("ob-srv-use-{name}")), tr("Use"), false, cx)
                    .h(px(28.))
                    .on_click(cx.listener(move |this, _, _, cx| this.server_use(use_name.clone(), cx)))
                    .into_any_element()
            };
            rows = rows.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(14.))
                    .py(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(16.))
                    .bg(on.opacity(if current { 0.16 } else { 0.07 }))
                    .child(icon("server", 16., on.opacity(0.8)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(on).child(name.clone()))
                            .child(div().truncate().text_size(px(12.)).text_color(on.opacity(0.7)).child(format!("{} · {}", s.url, s.auth))),
                    )
                    .child(action)
                    .child(button(SharedString::from(format!("ob-srv-rm-{name}")), tr("Remove"), false, cx).h(px(28.)).on_click(cx.listener(move |this, _, _, cx| this.server_remove(remove_name.clone(), cx)))),
            );
        }
        if self.server.servers.is_empty() {
            rows = rows.child(div().px(px(2.)).text_size(px(14.)).text_color(on.opacity(0.8)).child(tr("No servers saved yet.")));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(button("ob-srv-add", tr("Add server"), false, cx).h(px(32.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_form(None, cx)))),
            )
            .into_any_element()
    }

    /// The page itself. `on` is the ink of whatever it sits on: the landscape in the wizard, the
    /// settings column later.
    fn server_body(&self, on: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mut body = div().w_full().flex().flex_col().gap(px(10.));
        match self.server.face {
            Face::Searching => {
                body = body.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(18.))
                        .bg(on.opacity(0.10))
                        .child(spinner("ob-srv-find", 18., on))
                        .child(div().flex_1().min_w_0().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(on).child(tr("Looking for Hermes on this network…"))),
                );
            }
            Face::Found => {
                let mut rows = div().w_full().flex().flex_col().gap(px(4.));
                for c in self.server.candidates.iter() {
                    let name = server_name(&c.url);
                    let key = format!("use:{name}");
                    let busy = self.server.busy.as_deref() == Some(key.as_str());
                    let pick = c.clone();
                    let line = if c.needs.is_empty() { c.url.clone() } else { format!("{} · {}", c.url, c.needs) };
                    rows = rows.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(14.))
                            .py(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .rounded(px(18.))
                            .bg(on.opacity(0.10))
                            .child(icon(if c.kind == "murmur" { "network" } else { "server" }, 18., on.opacity(0.82)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(on).child(c.label.clone()))
                                    .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.72)).child(line)),
                            )
                            .child(if busy {
                                spinner(SharedString::from(format!("ob-srv-busy-{name}")), 18., on).into_any_element()
                            } else {
                                button(SharedString::from(format!("ob-srv-pick-{name}")), tr("Use"), true, cx)
                                    .h(px(32.))
                                    .px(px(14.))
                                    .on_click(cx.listener(move |this, _, _, cx| this.server_candidate_use(pick.clone(), cx)))
                                    .into_any_element()
                            }),
                    );
                }
                if self.server.candidates.is_empty() {
                    body = body.child(
                        div()
                            .px(px(2.))
                            .text_size(px(14.5))
                            .line_height(px(22.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(on.opacity(0.86))
                            .child(tr("No Hermes answered on this network.")),
                    );
                } else {
                    body = body.child(rows);
                }
                if let Some(e) = self.server.error.clone() {
                    body = body.child(tell(&e, true, &t, on));
                }
                body = body.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(button("ob-srv-form", tr("Configure a server"), false, cx).h(px(36.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_form(None, cx))))
                        .child(button("ob-srv-again", tr("Search again"), false, cx).h(px(36.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_search(cx)))),
                );
            }
            Face::Form => {
                let mut ways = div().flex().flex_wrap().gap(px(4.));
                for (way, label) in [(WayIn::Token, "Token"), (WayIn::Password, "User and password"), (WayIn::Key, "Key")] {
                    let picked = self.server.way == way;
                    ways = ways.child(
                        div()
                            .id(SharedString::from(format!("ob-srv-way-{label}")))
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .cursor_pointer()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(on)
                            .bg(on.opacity(if picked { 0.22 } else { 0.08 }))
                            .hover(|s| s.bg(on.opacity(0.18)))
                            .child(tr(label))
                            .on_click(cx.listener(move |this, _, _, cx| this.server_way(way, cx))),
                    );
                }
                let mut fields = div().w_full().flex().flex_col().gap(px(8.)).child(form_row("Address", &self.server.url, on, cx));
                if self.server.way == WayIn::Password {
                    fields = fields.child(form_row("User", &self.server.user, on, cx));
                }
                let secret_label = match self.server.way {
                    WayIn::Token => "Token",
                    WayIn::Password => "Password",
                    WayIn::Key => "Key",
                };
                fields = fields.child(form_row(secret_label, &self.server.secret, on, cx));
                body = body.child(
                    div()
                        .w_full()
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(20.))
                        .bg(on.opacity(0.10))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(on).child(tr("Sign in the way this Hermes allows.")))
                        .child(ways)
                        .child(fields)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(button("ob-srv-test", tr("Test"), false, cx).h(px(36.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_test(cx))))
                                .child(button("ob-srv-save", tr("Save and use"), true, cx).h(px(36.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_save(cx))))
                                .child(div().flex_1())
                                .child(button("ob-srv-cancel", tr("Cancel"), false, cx).h(px(36.)).px(px(14.)).on_click(cx.listener(|this, _, _, cx| this.server_form_cancel(cx)))),
                        ),
                );
                if let Some((ok, msg)) = self.server.note.clone() {
                    body = body.child(tell(&msg, !ok, &t, on));
                }
            }
            Face::Failed => {
                let message = self.server.error.clone().unwrap_or_else(|| tr("No Hermes answered on this network."));
                body = body.child(
                    div()
                        .w_full()
                        .p(px(14.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(20.))
                        .bg(on.opacity(0.10))
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(9.))
                                .child(icon("alert", 18., t.danger))
                                .child(div().flex_1().min_w_0().text_size(px(14.)).line_height(px(21.)).font_weight(FontWeight::MEDIUM).text_color(t.danger).child(tr(&message))),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(wide_button("ob-srv-retry", "retry", tr("Retry"), true, cx).on_click(cx.listener(|this, _, _, cx| this.server_status(cx))))
                                .child(button("ob-srv-manage", tr("Manage servers"), false, cx).h(px(42.)).px(px(20.)).text_size(px(14.5)).on_click(cx.listener(|this, _, _, cx| this.server_manage(cx)))),
                        ),
                );
                if let Some((ok, msg)) = self.server.note.clone() {
                    body = body.child(tell(&msg, !ok, &t, on));
                }
            }
            Face::Ready => {
                let place = self.server.place.clone().or_else(|| self.server.name.clone()).unwrap_or_default();
                let line = match &self.server.version {
                    Some(v) => crate::tf!("Connected to Hermes {version} at {place}", version = v, place = place),
                    None => crate::tf!("Connected to Hermes at {place}", place = place),
                };
                body = body.child(
                    div()
                        .w_full()
                        .px(px(14.))
                        .py(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(px(18.))
                        .bg(on.opacity(0.10))
                        .child(icon("check-circle", 18., on.opacity(0.85)))
                        .child(div().flex_1().min_w_0().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(on).child(line)),
                );
            }
        }
        if self.server.managing && self.server.face != Face::Form {
            body = body.child(self.server_list(on, cx));
        }
        body.into_any_element()
    }

    /// The same page, inside Settings, with a way back to the section it was opened from.
    pub(crate) fn render_server_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .id("settings-server")
            .flex_1()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .mx_auto()
                    .px(px(32.))
                    .pt(px(40.))
                    .pb(px(48.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(px(18.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(button("ob-srv-back", tr("Back"), false, cx).h(px(30.)).px(px(10.)).on_click(cx.listener(|this, _, _, cx| this.server_settings_close(cx)))),
                    )
                    .child(self.heading("Hermes server", "Where Vouy finds Hermes, and how it signs in.", cx))
                    .child(self.server_body(t.text, cx)),
            )
            .into_any_element()
    }

    /// Picking a theme repaints the whole window.
    fn look_step(&self, columns: u16, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let on = ink(&t);
        let current = Theme::pref();
        // A tiny copy of the app: sidebar, two lines of text and the composer.
        let view = |bg: u32, text: u32, accent: u32| {
            let line = |w: f32, a: f32| div().w(gpui::relative(w)).h(px(5.)).rounded_full().bg(Hsla::from(gpui::rgb(text)).opacity(a));
            div()
                .flex_1()
                .h_full()
                .bg(gpui::rgb(bg))
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(line(0.55, 0.9))
                .child(line(0.36, 0.45))
                .child(div().flex_1())
                .child(div().w_full().h(px(16.)).pr(px(4.)).flex().items_center().justify_end().rounded_full().bg(Hsla::from(gpui::rgb(text)).opacity(0.10)).child(div().size(px(9.)).rounded_full().bg(gpui::rgb(accent))))
        };
        let card = |key: &'static str, label: String, view: gpui::Div| {
            let picked = current == key;
            div()
                .id(SharedString::from(format!("ob-th-{key}")))
                .min_w_0()
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(20.))
                .cursor_pointer()
                .when(picked, |d| d.bg(on.opacity(0.22)))
                .when(!picked, |d| d.hover(|s| s.bg(on.opacity(0.12))))
                .child(view.rounded(px(16.)).h(px(74.)).flex_none().w_full())
                .child(div().pb(px(4.)).text_center().truncate().text_size(px(13.)).font_weight(if picked { FontWeight::BOLD } else { FontWeight::MEDIUM }).text_color(on.opacity(if picked { 1. } else { 0.82 })).child(label))
                .on_click(cx.listener(move |_, _, _, cx| Theme::apply(key, cx)))
        };
        let mut themes = div().w_full().grid().grid_cols(columns).gap(px(4.));
        for p in crate::theme::PRESETS.iter() {
            themes = themes.child(card(p.key, tr(p.label), view(p.bg, p.text, p.accent)));
        }
        let pair = div().flex().gap(px(3.)).child(view(0xffffff, 0x111111, 0x111111).rounded_l(px(16.))).child(view(0x111111, 0xf2f2f2, 0xf2f2f2).rounded_r(px(16.)));
        themes = themes.child(card("system", tr("System"), pair));

        let active = config::language().unwrap_or_else(|| i18n::code().into());
        let name = i18n::LANGS.iter().find(|(c, _)| *c == active).map_or("English", |(_, n)| *n);
        let open = self.setup_langs;
        let chip = |id: String, label: String, picked: bool| {
            div()
                .id(SharedString::from(id))
                .h(px(34.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .cursor_pointer()
                .bg(on.opacity(if picked { 0.24 } else { 0.10 }))
                .hover(|s| s.bg(on.opacity(0.20)))
                .text_size(px(13.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(on)
                .child(label)
        };
        let mut langs = div().w_full().flex().flex_wrap().gap(px(6.)).child(
            chip("ob-lang".into(), format!("{}: {name}", tr("Language")), false)
                .child(icon(if open { "chevron-left" } else { "chevron-right" }, 12., on))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.setup_langs = !this.setup_langs;
                    cx.notify();
                })),
        );
        if open {
            for (code, label) in i18n::LANGS.iter() {
                let code: &'static str = code;
                langs = langs.child(chip(format!("ob-l-{code}"), label.to_string(), active == code).on_click(cx.listener(move |this, _, _, cx| {
                    this.setup_langs = false;
                    this.set_language(Some(code), cx);
                })));
            }
        }
        div().w_full().flex().flex_col().gap(px(14.)).child(div().mx(px(-6.)).child(themes)).child(langs).into_any_element()
    }

    /// The four characters stand in a row. Click one to be it.
    fn role_row(&self, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        let role = saved_role();
        let col = (w * 0.94 / 4.).min(330.);
        let left = (w - col * 4.) / 2.;
        let ground = h * 0.735;
        let mut row = div().absolute().inset_0();
        for (i, (key, title, sub)) in ROLES.into_iter().enumerate() {
            let picked = role == key;
            let size = (col * 1.12).min(h * 0.50) * if picked { 1.12 } else { 0.94 };
            let look = role_look(key);
            row = row.child(
                div()
                    .id(SharedString::from(format!("ob-role-{key}")))
                    .absolute()
                    .left(px(left + col * i as f32))
                    .top(px(ground - size * 0.66))
                    .w(px(col))
                    .h(px(size * 0.66 + 74.))
                    .cursor_pointer()
                    .child(standing(format!("ob-face-{key}"), format!("{look}-{}", if picked { "work" } else { "idle" }), col / 2., size * 0.66, size, !picked))
                    .child(
                        div().absolute().bottom_0().left_0().right_0().flex().justify_center().child(
                            div()
                                .max_w_full()
                                .px(px(16.))
                                .py(px(8.))
                                .flex()
                                .flex_col()
                                .items_center()
                                .rounded(px(20.))
                                .when(picked, |d| d.bg(on))
                                .child(div().max_w_full().truncate().text_size(px(14.5)).font_weight(FontWeight::SEMIBOLD).text_color(if picked { Theme::get(cx).canvas.alpha(1.) } else { on }).child(tr(title)))
                                .child(div().max_w_full().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(if picked { Theme::get(cx).canvas.alpha(0.78) } else { on.opacity(0.76) }).child(tr(sub))),
                        ),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = crate::db::set_pref("profile_role", serde_json::json!(key));
                        let _ = crate::memory::upsert_role(title);
                        cx.notify();
                    })),
            );
        }
        row.into_any_element()
    }

    fn notify_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        let notify = config::notifications();
        div()
            .id("ob-notify")
            .flex()
            .items_center()
            .gap(px(12.))
            .cursor_pointer()
            .child(toggle("ob-notify-t", notify, cx))
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(on).child(tr("A quiet ping when a task is done")))
            .on_click(cx.listener(move |_, _, _, cx| {
                let _ = config::set_notifications(!notify);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A small copy of the app in the picked theme, with Vouy looking over it.
    fn preview_card(&self, mw: f32, mh: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let bar = |w: f32, c: Hsla| div().w(px(w)).h(px(7.)).rounded_full().bg(c);
        let nav = |g: &str, w: f32| div().h(px(24.)).flex().items_center().gap(px(8.)).child(icon(g, 14., t.soft)).child(bar(w, t.line_strong));
        div()
            .w(px(mw))
            .h(px(mh))
            .flex()
            .rounded(px(20.))
            .overflow_hidden()
            .bg(t.canvas.alpha(1.))
            .child(
                div()
                    .w(px(mw * 0.30))
                    .h_full()
                    .flex_none()
                    .rounded_l(px(20.))
                    .bg(t.sidebar.alpha(1.))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().pb(px(10.)).child(mark(30., t.text)))
                    .child(nav("compose", mw * 0.10))
                    .child(nav("search", mw * 0.08))
                    .child(nav("tides", mw * 0.09))
                    .child(nav("crew", mw * 0.07)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(div().flex().justify_end().child(div().px(px(12.)).py(px(8.)).rounded(px(14.)).bg(t.bubble).text_size(px(12.)).text_color(t.text).child(tr("Make the button feel alive"))))
                    .child(div().pt(px(4.)).flex().items_center().gap(px(8.)).child(icon("file-edit", 14., t.muted)).child(bar(mw * 0.22, t.line_strong)))
                    .child(div().flex().items_center().gap(px(8.)).child(icon("terminal", 14., t.muted)).child(bar(mw * 0.30, t.line_strong)))
                    .child(bar(mw * 0.52, t.selected))
                    .child(div().flex_1())
                    .child(
                        div()
                            .h(px(44.))
                            .pl(px(14.))
                            .pr(px(8.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .rounded(px(16.))
                            .bg(t.composer)
                            .child(bar(70., t.line_strong))
                            .child(div().size(px(28.)).flex().items_center().justify_center().rounded_full().bg(t.accent).child(icon("arrow-up", 14., t.on_accent))),
                    ),
            )
            .into_any_element()
    }

    fn setup_page(&mut self, step: usize, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        let (title, hint) = match step {
            CONNECT => (tr("Where does Hermes live?"), tr("The agent, its models and your sign-in all live in Hermes. Vouy talks to the one you run.")),
            LOOK => (tr("Make it look right"), tr("Click a theme to try it on.")),
            _ => (tr("What do you make?"), tr("Saved only on this computer.")),
        };
        let connected = self.server.face == Face::Ready;
        let skip = step == CONNECT && !connected;
        let next = if skip { tr("Skip for now") } else { tr("Continue") };
        let staged = w >= 1000.;
        let edge = (w * 0.055).clamp(32., 90.);
        let form = if staged { w * 0.56 - edge } else { w - edge * 2. };
        let content = match step {
            CONNECT => Some(self.server_step(cx)),
            LOOK => Some(self.look_step(4, cx)),
            _ => None,
        };
        let size = (w * 0.046).clamp(36., 62.);
        let ground = h * GROUND;
        let (sx, sw) = (w * 0.79, w * 0.38);
        let stage = match step {
            CONNECT if staged => {
                let s = (sw * 1.12).min(h * 0.68);
                Some(standing("ob-buddy", if connected { "vouy-happy" } else { "vouy-idle" }, sx, ground, s, false).into_any_element())
            }
            LOOK if staged => {
                let (mw, mh) = (sw * 0.92, (h * 0.40).min(sw * 0.72));
                let s = mh * 0.86;
                Some(
                    div()
                        .absolute()
                        .inset_0()
                        .child(standing("ob-buddy", "vouy-idle", sx, ground - mh + s * 0.14, s, false))
                        .child(div().absolute().left(px(sx - mw / 2.)).top(px(ground - mh)).child(self.preview_card(mw, mh, cx)))
                        .into_any_element(),
                )
            }
            PROFILE => Some(self.role_row(w, h, cx)),
            _ => None,
        };
        let backdrop = self.render_dither_backdrop(w, h, (px(0.), px(0.)), cx);
        let page = Theme::get(cx).canvas.alpha(1.);
        div()
            .relative()
            .size_full()
            .bg(page)
            .child(backdrop)
            // Calms the letters where the text sits.
            .child(div().absolute().left_0().top_0().bottom_0().w(px(if staged { w * 0.72 } else { w })).bg(gpui::linear_gradient(90., gpui::linear_color_stop(page.opacity(0.74), if staged { 0.45 } else { 0.8 }), gpui::linear_color_stop(page.opacity(if staged { 0. } else { 0.6 }), 1.))))
            .children(stage.map(|s| layer(format!("ob-st-{step}"), div().absolute().inset_0().child(s), 0.05)))
            .child(
                div()
                    .absolute()
                    .top(px(60.))
                    .left(px(edge))
                    .w(px(form))
                    .when(step != PROFILE, |d| d.bottom(px(84.)))
                    .flex()
                    .flex_col()
                    .child(rise(
                        format!("ob-q-{step}"),
                        div()
                            .flex_none()
                            .pb(px(20.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().text_size(px(size)).line_height(px(size * 1.16)).child(crate::view_chat::greeting_type(title, on)))
                            .child(div().text_size(px(16.)).line_height(px(23.)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.84)).child(hint))
                            .when(step == PROFILE, |d| d.child(div().pt(px(14.)).child(self.notify_row(cx)))),
                        0.,
                    ))
                    .children(content.map(|c| {
                        div().id(("ob-scroll", step)).flex_1().min_h_0().overflow_y_scroll().mx(px(-16.)).px(px(16.)).child(rise(format!("ob-c-{step}"), div().child(c), 0.04))
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(px(edge))
                    .right(px(edge))
                    .bottom(px(24.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(wide_button("ob-back", "arrow-left", String::new(), false, cx).px(px(13.)).gap(px(0.)).on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step - 1, cx))))
                    .child(self.progress(step, cx))
                    .child(wide_button("ob-next", "arrow-right", next, !skip, cx).on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step + 1, cx)))),
            )
            .into_any_element()
    }

    /// The first and last page: a poster with the headline behind the characters.
    fn cover_page(&mut self, step: usize, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let on = ink(Theme::get(cx));
        let done = step == LAST;
        let (title, sub) = if done {
            (tr("Ready to build"), tr("Open a folder and tell Vouy what you want."))
        } else {
            (tr("Let’s make something good"), tr("Vouy plans, builds and checks the work with you."))
        };
        let primary = if done {
            wide_button("ob-open", "folder-open", tr("Open folder"), true, cx).on_click(cx.listener(|this, _, _, cx| {
                this.finish_onboarding(cx);
                this.pick_folder(cx);
            }))
        } else {
            wide_button("ob-start", "arrow-right", tr("Set up Vouy"), true, cx).on_click(cx.listener(|this, _, _, cx| this.onboarding_step(CONNECT, cx)))
        };
        let other = button("ob-cover-later", if done { tr("Start building") } else { tr("Set up later") }, false, cx).h(px(42.)).px(px(20.)).text_size(px(14.5)).on_click(cx.listener(|this, _, _, cx| this.finish_onboarding(cx)));

        // The headline fills the width, on one line at the end and two at the start.
        let rows = if done { vec![title] } else { two_lines(&title) };
        let letters = rows.iter().map(|r| width(r)).fold(8., f32::max);
        let size = (w * 0.88 / (letters * 0.56)).min(w * 0.118).min(h * 0.2).max(36.);
        let edge = (w * 0.055).clamp(32., 90.);
        let ground = h * GROUND;
        let mut cast = div().absolute().inset_0();
        if done {
            // The whole crew came along.
            let s = (w * 0.24).min(h * 0.40);
            for (i, who) in ["scout", "writer", "tester", "maker", "critic", "keeper"].into_iter().enumerate() {
                let x = [0.10, 0.90, 0.215, 0.785, 0.33, 0.67][i];
                cast = cast.child(standing(format!("ob-end-{who}"), format!("{who}-idle"), w * x, ground - h * [0.03, 0.03, 0.015, 0.015, 0., 0.][i], s * [0.88, 0.88, 0.94, 0.94, 1., 1.][i], true));
            }
            cast = cast.child(standing("ob-vouy", "vouy-happy", w / 2., ground + h * 0.03, (h * 0.56).min(w * 0.36), false));
        } else {
            let s = (h * 0.70).min(w * 0.50);
            cast = cast.child(div().absolute().left(px((w - s) / 2.)).top(px(h * 0.90 - s * FEET)).child(sprite("ob-vouy", "vouy-wave", s).once_then("vouy-idle")));
        }
        let backdrop = self.render_dither_backdrop(w, h, (px(0.), px(0.)), cx);
        let page = Theme::get(cx).canvas.alpha(1.);
        div()
            .relative()
            .size_full()
            .bg(page)
            .child(backdrop)
            .child(layer(
                format!("ob-t-{step}"),
                div()
                    .absolute()
                    .top(px(h * if done { 0.13 } else { 0.095 }))
                    .left(px(edge))
                    .right(px(edge))
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(rows.into_iter().map(|r| div().text_center().text_size(px(size)).line_height(px(size * 0.98)).child(crate::view_chat::greeting_type(r, on))))
                    .when(done, |d| d.child(div().pt(px(12.)).text_center().text_size(px(18.)).line_height(px(26.)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.88)).child(sub.clone()))),
                0.,
            ))
            .child(layer(format!("ob-v-{step}"), cast, 0.04))
            .child(layer(
                format!("ob-b-{step}"),
                div()
                    .absolute()
                    .left(px(edge))
                    .right(px(edge))
                    .bottom(px(if done { 26. } else { h * 0.06 }))
                    .flex()
                    .items_end()
                    .map(|d| if done { d.justify_center() } else { d.justify_between() })
                    .when(!done, |d| {
                        d.child(
                            div()
                                .w(px(w * 0.21))
                                .flex()
                                .flex_col()
                                .gap(px(9.))
                                .child(div().text_size(px(17.)).line_height(px(25.)).font_weight(FontWeight::SEMIBOLD).text_color(on).child(sub))
                                .when(h > 640. && w > 1000., |d| {
                                    d.child(div().pt(px(6.)).flex().flex_col().gap(px(9.)).children([("plug", "60 model providers"), ("retry", "Undo any turn"), ("tides", "Works on a schedule")].map(|(g, l)| {
                                        div().flex().items_center().gap(px(10.)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(on.opacity(0.88)).child(icon(g, 18., on)).child(tr(l))
                                    })))
                                }),
                        )
                    })
                    .child(div().flex().gap(px(10.)).map(|d| if done { d } else { d.flex_col().items_end() }).child(primary).child(other)),
                0.08,
            ))
            .into_any_element()
    }

    pub fn render_onboarding(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.onboarding.unwrap_or(0).min(LAST);
        let (w, h) = (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height));
        let page = if step == 0 || step == LAST { self.cover_page(step, w, h, cx) } else { self.setup_page(step, w, h, cx) };
        div()
            .relative()
            .size_full()
            .when(cfg!(target_os = "linux"), |d| d.rounded(px(14.)).overflow_hidden())
            .font_family("Geist")
            .child(page)
            .child(div().absolute().top_0().left_0().right_0().h(px(44.)).map(crate::ui::window_drag))
            .when(!cfg!(target_os = "macos"), |d| d.child(div().absolute().top(px(13.)).right(px(12.)).child(self.window_controls(window, cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::{answered, candidates_of, complaint, payload, server_name, servers_of, two_lines};
    use serde_json::json;

    #[test]
    fn headline_splits_evenly() {
        assert_eq!(two_lines("Let’s make something good"), ["Let’s make", "something good"]);
        assert_eq!(two_lines("一起做点好东西"), ["一起做点好东西"]);
    }

    #[test]
    fn a_connected_status_is_read_with_or_without_the_envelope() {
        let flat = json!({"connected": true, "url": "http://umbrel.local:9120", "version": "1.0.8", "error": null});
        assert!(answered(&flat));
        assert_eq!(super::text_of(&payload(&flat)["url"]).as_deref(), Some("http://umbrel.local:9120"));
        // The shape the backend ships today: `ok` only after it dialled, with the same fields
        // one level down.
        let wrapped = json!({"ok": true, "data": {"address": "http://umbrel.local:9120", "version": "1.0.8", "socket": "ready"}});
        assert!(answered(&wrapped));
        // `connected: false` with an error is the normal "nothing to connect to" answer.
        let none = json!({"connected": false, "url": null, "error": "nothing answered"});
        assert!(!answered(&none));
        assert_eq!(complaint(&none).as_deref(), Some("nothing answered"));
        let failed = json!({"ok": false, "error": "connect ETIMEDOUT"});
        assert!(!answered(&failed));
        assert_eq!(complaint(&failed).as_deref(), Some("connect ETIMEDOUT"));
    }

    #[test]
    fn candidates_are_read_with_their_needs() {
        let doc = json!({"candidates": [
            {"url": "http://umbrel.local:9120", "label": "Hermes 1.0.8", "kind": "hermes", "version": "1.0.8", "auth": "ticket", "needs": "open, on this machine"},
            {"url": "http://127.0.0.1:7777", "label": "Murmur", "kind": "murmur", "version": null, "auth": "password", "needs": "needs the dashboard password"},
            {"label": "no address at all"}
        ]});
        let found = candidates_of(&doc);
        assert_eq!(found.len(), 2, "an entry with no url is not something to click");
        assert_eq!(found[0].needs, "open, on this machine");
        assert_eq!(found[1].kind, "murmur");
        assert_eq!(found[1].version, None);
    }

    #[test]
    fn servers_keep_the_one_in_use() {
        let doc = json!({"servers": [
            {"name": "umbrel.local:9120", "url": "http://umbrel.local:9120", "auth": "ticket", "current": true},
            {"name": "studio", "url": "http://10.0.0.4:9120", "auth": "token", "current": false}
        ], "current": "umbrel.local:9120"});
        let (list, current) = servers_of(&doc);
        assert_eq!(list.len(), 2);
        assert!(list[0].current);
        assert_eq!(current.as_deref(), Some("umbrel.local:9120"));
    }

    #[test]
    fn a_server_is_named_after_its_host() {
        assert_eq!(server_name("http://umbrel.local:9120"), "umbrel.local:9120");
        assert_eq!(server_name("  https://umbrel.local:9120/dashboard/  "), "umbrel.local:9120");
        assert_eq!(server_name("10.0.0.4:9120"), "10.0.0.4:9120");
    }
}
