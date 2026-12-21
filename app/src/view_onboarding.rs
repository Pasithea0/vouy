use std::time::{Duration, Instant};

use gpui::{Animation, AnimationExt, AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*, px, rgb, Focusable};

use crate::app::VouyApp;
use crate::config::{self, Provider};
use crate::i18n::{self, tr};
use crate::sprite::sprite;
use crate::theme::Theme;
use crate::ui::{button, field, icon, mark, spinner, toggle};

const CONNECT: usize = 1;
const LOOK: usize = 2;
const PROFILE: usize = 3;
const LAST: usize = 4;
const SETUP: [(usize, &str, &str); 3] = [(CONNECT, "plug", "Connect"), (LOOK, "s-appearance", "Appearance"), (PROFILE, "user", "You")];

enum How {
    Cli(&'static str),
    Account(Box<Provider>),
    Key(&'static str),
    Local(&'static str),
}

struct Choice {
    name: String,
    label: String,
    model: String,
    connected: bool,
    how: How,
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

/// A provider's logo on its own brand colour.
pub(crate) fn logo_tile(name: &str, model: &str, size: f32, t: &Theme) -> gpui::Div {
    let glyph = crate::brand::provider_icon(name, model);
    let (bg, ink) = match glyph.and_then(crate::brand::color) {
        Some(c) => (rgb(c).into(), gpui::white()),
        None => (t.text, t.canvas),
    };
    let path = glyph.map(crate::brand::icon_path).unwrap_or_else(|| "cube".into());
    div().size(px(size)).flex().flex_none().items_center().justify_center().rounded(px(size * 0.29)).bg(bg).child(icon(&path, size * 0.54, ink))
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
            self.refresh_cli_status(cx);
        }
        cx.notify();
    }

    fn stepper(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mut row = div().flex().items_center().gap(px(4.));
        for (n, glyph, label) in SETUP {
            let on = n == step;
            let done = n < step;
            row = row.child(
                div()
                    .id(("ob-rail", n))
                    .h(px(34.))
                    .px(px(if on { 13. } else { 10. }))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded_full()
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.accent))
                    .when(!on, |d| d.hover(|s| s.bg(t.hover)))
                    .child(icon(if done { "check" } else { glyph }, 16., if on { t.on_accent } else { t.muted }))
                    .when(on, |d| d.child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.on_accent).child(tr(label))))
                    .on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(n, cx))),
            );
        }
        row.into_any_element()
    }

    fn connect_choices(&self) -> Vec<Choice> {
        let known = |name: &str| self.prefs.providers.iter().find(|p| p.name == name).cloned();
        let mut out = vec![];
        for (binary, name, label) in [("claude", crate::cli_bridge::CLAUDE_PROVIDER, "Claude Code"), ("agy", crate::cli_bridge::AGY_PROVIDER, "Antigravity")] {
            let connected = known(name).is_some();
            if connected || self.prefs.cli_status.get(binary).is_some_and(|s| s.0) {
                out.push(Choice { name: name.into(), label: label.into(), model: String::new(), connected, how: How::Cli(binary) });
            }
        }
        for name in ["codex", "grok", "copilot", "openrouter", "anthropic", "gemini", "deepseek", "mistral", "groq", "cohere", "ollama-local", "lmstudio"] {
            let preset = config::PRESETS.iter().position(|p| p.name == name);
            let label = preset.map(|i| config::PRESETS[i].label.split(" (").next().unwrap_or_default().to_string());
            let model = preset.map(|i| config::PRESETS[i].model.to_string()).unwrap_or_default();
            let found = known(name);
            let connected = found.as_ref().is_some_and(|p| p.connected);
            let how = match (&found, preset) {
                (Some(p), _) if p.builtin || p.oauth => How::Account(Box::new(p.clone())),
                (_, Some(i)) if crate::oauth::supports(name) => How::Account(Box::new(config::oauth_placeholder(i))),
                (_, Some(i)) if config::PRESETS[i].key => How::Key(config::PRESETS[i].name),
                (_, Some(i)) => How::Local(config::PRESETS[i].name),
                _ => continue,
            };
            let label = label.or_else(|| found.map(|p| p.label)).unwrap_or_else(|| name.into());
            out.push(Choice { name: name.into(), label, model, connected, how });
        }
        out
    }

    fn connect_choice(&mut self, how: &How, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.status = None;
        self.prefs.key_for = None;
        match how {
            How::Cli(binary) => self.connect_cli_provider(binary, cx),
            How::Account(p) => self.sign_in(p, cx),
            How::Key(name) | How::Local(name) => {
                let exists = self.prefs.providers.iter().any(|p| p.name == *name);
                if !exists && let Err(e) = config::add_preset(name) {
                    self.prefs.status = Some((false, e));
                    cx.notify();
                    return;
                }
                if matches!(how, How::Key(_)) {
                    self.prefs.key_for = Some(name.to_string());
                    self.prefs.key.update(cx, |i, cx| i.clear(cx));
                    window.focus(&self.prefs.key.focus_handle(cx), cx);
                }
                self.reload_providers();
                cx.notify();
            }
        }
    }

    fn connect_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mut grid = div().w_full().grid().grid_cols(2).gap(px(8.));
        let mut editor = None;
        for c in self.connect_choices() {
            let busy = self.prefs.signing_in.as_deref() == Some(c.name.as_str());
            let editing = !c.connected && self.prefs.key_for.as_deref() == Some(c.name.as_str());
            let connected = c.connected;
            let action = match (&c.how, connected) {
                (_, true) => tr("Connected"),
                (How::Cli(_), _) => tr("Use this computer's sign-in"),
                (How::Account(_), _) => tr("Sign in"),
                (How::Key(_), _) => tr("Paste an API key"),
                (How::Local(_), _) => tr("Runs on this computer"),
            };
            if editing {
                editor = Some(c.label.clone());
            }
            let how = c.how;
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("ob-p-{}", c.name)))
                    .min_w_0()
                    .h(px(68.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(18.))
                    .bg(if connected || editing { t.selected } else { t.hover })
                    .when(!connected && !busy && !editing, |d| {
                        d.cursor_pointer().hover(|s| s.bg(t.selected)).on_click(cx.listener(move |this, _, window, cx| this.connect_choice(&how, window, cx)))
                    })
                    .child(logo_tile(&c.name, &c.model, 42., &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(c.label))
                            .child(div().truncate().text_size(px(12.)).text_color(t.muted).child(action)),
                    )
                    .when(busy, |d| d.child(spinner("ob-busy", 15., t.soft)))
                    .when(connected, |d| d.child(icon("check-circle", 18., t.text))),
            );
        }
        let note = self.prefs.status.clone().or_else(|| self.engine_error.clone().map(|e| (false, e)));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(note.map(|(ok, msg)| div().flex().items_center().gap(px(8.)).text_size(px(13.)).line_height(px(19.)).text_color(if ok { t.muted } else { t.danger }).child(icon(if ok { "info" } else { "alert" }, 15., if ok { t.muted } else { t.danger })).child(div().flex_1().min_w_0().child(tr(&msg)))))
            .children(editor.map(|label| {
                div()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .rounded(px(18.))
                    .bg(t.selected)
                    .child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(icon("key", 15., t.soft)).child(crate::tf!("API key for {name}", name = label)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(field(&self.prefs.key, cx).flex_1().min_w_0())
                            .child(button("ob-key-save", tr("Save"), true, cx).h(px(36.)).on_click(cx.listener(|this, _, _, cx| this.save_key(cx))))
                            .child(button("ob-key-cancel", tr("Cancel"), false, cx).h(px(36.)).on_click(cx.listener(|this, _, _, cx| {
                                this.prefs.key_for = None;
                                this.prefs.key.update(cx, |i, cx| i.clear(cx));
                                cx.notify();
                            }))),
                    )
            }))
            .child(grid)
            .into_any_element()
    }

    fn look_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let current = Theme::pref();
        let system = current == "system";
        let mut themes = div().w_full().flex().flex_wrap().gap(px(8.));
        for p in crate::theme::PRESETS.iter() {
            themes = themes.child(self.theme_tile(p.key, tr(p.label), (p.dark, p.bg, p.text, p.accent), current == p.key, cx).flex_grow(1.));
        }
        themes = themes.child(
            div()
                .id("ob-th-system")
                .w(px(128.))
                .flex_grow(1.)
                .min_h(px(84.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(16.))
                .cursor_pointer()
                .bg(if system { t.selected } else { t.hover })
                .hover(|s| s.bg(t.selected))
                .child(icon(if system { "check" } else { "laptop" }, 20., t.soft))
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.soft).child(tr("System")))
                .on_click(cx.listener(|_, _, _, cx| Theme::apply("system", cx))),
        );
        let active = config::language().unwrap_or_else(|| i18n::code().into());
        let mut langs = div().w_full().flex().flex_wrap().gap(px(6.));
        for (code, name) in i18n::LANGS.iter() {
            let code: &'static str = code;
            let on = active == code;
            langs = langs.child(
                div()
                    .id(SharedString::from(format!("ob-l-{code}")))
                    .h(px(30.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(if on { t.accent } else { t.hover })
                    .text_color(if on { t.on_accent } else { t.soft })
                    .when(!on, |d| d.hover(|s| s.bg(t.selected)))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(name.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| this.set_language(Some(code), cx))),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(themes)
            .child(div().pt(px(12.)).flex().items_center().gap(px(8.)).text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(icon("globe", 16., t.soft)).child(tr("Language")))
            .child(langs)
            .into_any_element()
    }

    fn profile_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let role = saved_role();
        let mut grid = div().w_full().grid().grid_cols(2).gap(px(8.));
        for (key, glyph, title, sub) in [
            ("developer", "code", "Software developer", "Code, bugs, builds"),
            ("designer", "s-appearance", "Product designer", "Screens and motion"),
            ("founder", "task-run", "Founder or indie maker", "Idea to launch"),
            ("researcher", "book", "Student or researcher", "Sources and answers"),
        ] {
            let on = role == key;
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("ob-role-{key}")))
                    .min_w_0()
                    .px(px(14.))
                    .pt(px(8.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .rounded(px(20.))
                    .cursor_pointer()
                    .bg(if on { t.selected } else { t.hover })
                    .hover(|s| s.bg(t.selected))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(sprite(format!("ob-face-{key}"), format!("{}-idle", role_look(key)), 138.).still().ml(px(-16.)).mt(px(-12.)).mb(px(-10.)))
                            .child(div().pt(px(8.)).child(icon(if on { "check-circle" } else { glyph }, 18., if on { t.text } else { t.muted }))),
                    )
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(tr(title)))
                    .child(div().truncate().pt(px(2.)).text_size(px(12.5)).text_color(t.muted).child(tr(sub)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = crate::db::set_pref("profile_role", serde_json::json!(key));
                        let _ = crate::memory::upsert_role(title);
                        cx.notify();
                    })),
            );
        }
        let notify = config::notifications();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(grid)
            .child(
                div()
                    .id("ob-notify")
                    .h(px(62.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(18.))
                    .bg(t.hover)
                    .cursor_pointer()
                    .hover(|s| s.bg(t.selected))
                    .child(icon("bell", 19., t.soft))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(tr("Notify me")))
                            .child(div().truncate().text_size(px(12.5)).text_color(t.muted).child(tr("A quiet ping when a task is done"))),
                    )
                    .child(toggle("ob-notify-t", notify, cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = config::set_notifications(!notify);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// The scene beside the form. It reacts to what is being set up.
    fn setup_stage(&self, step: usize, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let clock = if self.pixel_active { self.wave_clock.elapsed().as_secs_f32() } else { 0. };
        let stage = div().relative().w(px(w)).h_full().flex_none();
        match step {
            CONNECT => {
                let mut choices = self.connect_choices();
                let connected = choices.iter().any(|c| c.connected);
                choices.sort_by_key(|c| !c.connected);
                choices.truncate(9);
                let size = (w * 0.86).min(h * 0.56);
                let (cx0, cy0) = (w / 2., h * 0.58);
                let n = choices.len().max(2) as f32;
                let (rx, ry) = ((w * 0.42).min(size * 0.72), (h * 0.40).min(size * 0.74));
                let body = if connected { sprite("ob-buddy", "vouy-happy", size).once_then("vouy-idle") } else { sprite("ob-buddy", "vouy-idle", size) };
                stage
                    .child(div().absolute().left(px(cx0 - size / 2.)).top(px(cy0 - size / 2.)).child(body))
                    .children(choices.into_iter().enumerate().map(|(i, c)| {
                        let a = std::f32::consts::PI * (1.06 + 0.88 * i as f32 / (n - 1.));
                        let bob = (clock * 1.3 + i as f32 * 1.7).sin() * 5.;
                        let s = if c.connected { 62. } else { 52. };
                        div()
                            .absolute()
                            .left(px(cx0 + a.cos() * rx - s / 2.))
                            .top(px(cy0 + a.sin() * ry + bob - s / 2.))
                            .child(logo_tile(&c.name, &c.model, s, &t).shadow_lg())
                    }))
                    .into_any_element()
            }
            LOOK => {
                let (mw, mh) = ((w * 0.84).min(520.), (h * 0.52).min(380.));
                let buddy = mh * 0.62;
                let bar = |w: f32, c: gpui::Hsla| div().w(px(w)).h(px(7.)).rounded_full().bg(c);
                let nav = |g: &str, w: f32| div().h(px(24.)).flex().items_center().gap(px(8.)).child(icon(g, 14., t.soft)).child(bar(w, t.line_strong));
                stage
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .relative()
                            .mt(px(buddy * 0.42))
                            .w(px(mw))
                            .h(px(mh))
                            .child(div().absolute().top(px(-buddy * 0.76)).right(px(18.)).child(sprite("ob-buddy", "vouy-idle", buddy)))
                            .child(
                                div()
                                    .relative()
                                    .size_full()
                                    .flex()
                                    .rounded(px(20.))
                                    .bg(t.canvas)
                                    .border_1()
                                    .border_color(t.line_strong)
                                    .shadow_xl()
                                    .child(
                                        div()
                                            .w(px(mw * 0.30))
                                            .h_full()
                                            .flex_none()
                                            .rounded_l(px(20.))
                                            .bg(t.sidebar)
                                            .p(px(14.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .child(div().pb(px(10.)).child(mark(30., t.text)))
                                            .child(nav("compose", 48.))
                                            .child(nav("search", 38.))
                                            .child(nav("tides", 44.))
                                            .child(nav("crew", 34.)),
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
                                            .child(bar(mw * 0.44, t.selected))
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
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            _ => {
                let role = saved_role();
                let look = role_look(&role);
                let clip = if look.is_empty() { "vouy-idle".to_string() } else { format!("{look}-work") };
                let size = (w * 0.74).min(h * 0.48);
                let asks: [(&str, &str); 3] = match role.as_str() {
                    "designer" => [("sliders", "Tighten the spacing on this page"), ("play", "Add a soft hover to the cards"), ("phone", "Check it on a small screen")],
                    "founder" => [("home", "Build a landing page for my idea"), ("usage", "Add sign-ups and a dashboard"), ("globe", "Get it ready to launch")],
                    "researcher" => [("book", "Summarize these papers"), ("list", "Compare the three methods"), ("usage", "Chart the results")],
                    _ => [("alert", "Find why this test fails"), ("code", "Clean up the auth module"), ("branch", "Review my branch")],
                };
                stage
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(sprite("ob-role", clip, size))
                    .child(div().flex().flex_col().gap(px(8.)).items_center().children(asks.into_iter().enumerate().map(|(i, (g, text))| {
                        div()
                            .ml(px([-36., 34., -10.][i]))
                            .h(px(42.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(21.))
                            .bg(t.menu)
                            .shadow_lg()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(icon(g, 16., t.soft))
                            .child(tr(text))
                    })))
                    .into_any_element()
            }
        }
    }

    fn setup_page(&mut self, step: usize, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let (title, hint) = match step {
            CONNECT => (tr("Pick your model"), tr("Use an account you already have. You can add more later.")),
            LOOK => (tr("Make it look right"), tr("Click a theme to try it on.")),
            _ => (tr("What do you make?"), tr("Saved only on this computer.")),
        };
        let content = match step {
            CONNECT => self.connect_step(cx),
            LOOK => self.look_step(cx),
            _ => self.profile_step(cx),
        };
        let skip = step == CONNECT && !self.prefs.providers.iter().any(|p| p.connected);
        let next = if skip { tr("Skip for now") } else { tr("Continue") };
        let staged = w >= 1000.;
        let sheet = if staged { (w * 0.5).clamp(540., 640.) } else { w - 20. };
        let backdrop = self.render_dither_backdrop(w, h, (px(0.), px(0.)), cx);
        div()
            .relative()
            .size_full()
            .bg(t.canvas)
            .child(backdrop)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(
                        div()
                            .w(px(sheet))
                            .flex_none()
                            .my(px(10.))
                            .ml(px(10.))
                            .flex()
                            .flex_col()
                            .rounded(px(24.))
                            .bg(if t.is_dark() { t.composer } else { t.canvas })
                            .shadow_xl()
                            .child(div().flex_none().pt(px(38.)).px(px(28.)).flex().items_center().justify_between().child(mark(46., t.text)).child(self.stepper(step, cx)))
                            .child(
                                div()
                                    .id(("ob-scroll", step))
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .px(px(28.))
                                    .pt(px(26.))
                                    .pb(px(12.))
                                    .child(rise(
                                        format!("ob-q-{step}"),
                                        div()
                                            .pb(px(18.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(5.))
                                            .child(div().text_size(px(34.)).line_height(px(42.)).child(crate::view_chat::greeting_type(title, t.text)))
                                            .child(div().text_size(px(14.5)).line_height(px(21.)).text_color(t.muted).child(hint)),
                                        0.,
                                    ))
                                    .child(rise(format!("ob-c-{step}"), div().child(content), 0.04)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(28.))
                                    .pt(px(12.))
                                    .pb(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(wide_button("ob-back", "arrow-left", String::new(), false, cx).px(px(13.)).gap(px(0.)).on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step - 1, cx))))
                                    .child(wide_button("ob-next", "arrow-right", next, !skip, cx).on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step + 1, cx)))),
                            ),
                    )
                    .when(staged, |d| d.child(self.setup_stage(step, w - sheet - 10., h, cx))),
            )
            .into_any_element()
    }

    fn cover_page(&mut self, step: usize, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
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
        let ink = if t.is_dark() { gpui::white() } else { t.text };
        let buddy = (h * 0.74).min(w * 0.47).clamp(260., 640.);
        let size = (w * 0.058).clamp(42., 80.);
        let backdrop = self.render_dither_backdrop(w, h, (px(0.), px(0.)), cx);
        div()
            .relative()
            .size_full()
            .bg(t.canvas)
            .child(backdrop)
            .child(
                div()
                    .relative()
                    .size_full()
                    .pl(px(w * 0.065))
                    .pr(px(w * 0.025))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(rise(format!("ob-m-{step}"), div().pb(px(26.)).child(mark(74., ink)), 0.))
                            .child(rise(format!("ob-t-{step}"), div().max_w(px(size * 7.6)).text_size(px(size)).line_height(px(size * 1.12)).child(crate::view_chat::greeting_type(title, ink)), 0.03))
                            .child(rise(format!("ob-s-{step}"), div().pt(px(16.)).max_w(px(420.)).text_size(px(17.)).line_height(px(26.)).text_color(ink.opacity(0.86)).child(sub), 0.06))
                            .child(rise(format!("ob-b-{step}"), div().pt(px(30.)).flex().flex_wrap().gap(px(10.)).child(primary).child(other), 0.1))
                            .when(!done && h > 600., |d| {
                                d.child(rise(
                                    "ob-f",
                                    div().pt(px(44.)).flex().flex_wrap().gap_x(px(26.)).gap_y(px(12.)).children([("plug", "60 model providers"), ("retry", "Undo any turn"), ("tides", "Works on a schedule")].map(|(g, l)| {
                                        div().flex().items_center().gap(px(9.)).text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(ink.opacity(0.86)).child(icon(g, 18., ink)).child(tr(l))
                                    })),
                                    0.14,
                                ))
                            }),
                    )
                    .child(div().flex_none().pt(px(h * 0.10)).child(sprite("ob-vouy", if done { "vouy-happy" } else { "vouy-wave" }, buddy).once_then("vouy-idle"))),
            )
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
    }
}
