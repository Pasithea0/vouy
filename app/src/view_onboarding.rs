use std::time::{Duration, Instant};

use gpui::{Animation, AnimationExt, AnyElement, Context, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba};

use crate::app::VouyApp;
use crate::config::{self, Provider};
use crate::i18n::{self, tr};
use crate::theme::Theme;
use crate::ui::{icon, spinner};

const LAST: usize = 6;
const WIDTH: f32 = 600.;
const INK: u32 = 0x0b1114;
const INK_SOFT: u32 = 0x3a4a53;

fn rise<E: Styled + IntoElement + 'static>(id: impl Into<SharedString>, el: E, delay: f32) -> impl IntoElement {
    let total = 340. + delay * 1000.;
    let start = delay * 1000. / total;
    el.with_animation(id.into(), Animation::new(Duration::from_millis(total as u64)), move |d, p| {
        let q = ((p - start) / (1. - start)).clamp(0., 1.);
        let e = 1. - (1. - q).powi(4);
        d.opacity(e).relative().top(px((1. - e) * 18.))
    })
}

fn band(h: f32, a: u32, b: u32) -> gpui::Div {
    div().w_full().h(relative(h)).bg(linear_gradient(180., linear_color_stop(rgba(a), 0.), linear_color_stop(rgba(b), 1.)))
}

fn sky_backdrop() -> AnyElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(rgba(0xf8f8f9cc))
        .child(gpui::img("backdrop/oil-0-light.png").absolute().top_0().left_0().w_full().h(relative(0.62)).object_fit(gpui::ObjectFit::Cover).opacity(0.72))
        .child(div().absolute().top_0().left_0().size_full().flex().flex_col().child(band(0.35, 0xf8f8f910, 0xf8f8f944)).child(band(0.35, 0xf8f8f944, 0xf8f8f9d8)).child(div().w_full().flex_1().bg(rgba(0xf8f8f9d8))))
        .into_any_element()
}

fn glow_backdrop(t: &Theme) -> AnyElement {
    let dark = t.canvas.l < 0.5;
    let base: Hsla = if dark { rgba(0x0a0a0ab8).into() } else { rgba(0xffffffc4).into() };
    let img_path = if dark { "backdrop/oil-0-dark.png" } else { "backdrop/oil-0-light.png" };
    let fade_top = if dark { 0x0a0a0a24 } else { 0xffffff24 };
    let fade_bot = if dark { 0x0a0a0ae0 } else { 0xffffffe0 };
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(base)
        .child(gpui::img(img_path).absolute().top_0().left_0().w_full().h(relative(0.58)).object_fit(gpui::ObjectFit::Cover).opacity(0.65))
        .child(div().absolute().top_0().left_0().size_full().flex().flex_col().child(band(0.58, fade_top, fade_bot)).child(div().w_full().flex_1().bg(rgba(fade_bot))))
        .into_any_element()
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
        self.reload_providers();
        cx.notify();
    }

    fn big_button(&self, id: &'static str, label: String, bg: Hsla, fg: Hsla) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .h(px(44.))
            .px(px(28.))
            .min_w(px(180.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .bg(bg)
            .hover(|s| s.opacity(0.88))
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .text_color(fg)
            .child(label)
    }

    #[allow(clippy::too_many_arguments)]
    fn option_row(&self, id: SharedString, lead: Option<AnyElement>, label: String, sub: Option<String>, on: bool, busy: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::get(cx);
        div()
            .id(id)
            .h(px(if sub.is_some() { 54. } else { 42. }))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(11.))
            .rounded(px(14.))
            .cursor_pointer()
            .bg(if on { t.text } else { t.composer })
            .when(!on, |d| d.hover(|s| s.bg(t.field)))
            .children(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(if on { t.canvas } else { t.text }).child(label))
                    .children(sub.map(|s| div().truncate().text_size(px(12.)).text_color(if on { t.canvas.opacity(0.62) } else { t.muted }).child(s))),
            )
            .when(busy, |d| d.child(spinner("ob-busy", 14., t.muted)))
    }

    fn top_bar(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let n = (LAST - 1) as f32;
        let from = step.saturating_sub(1) as f32 / n;
        let to = step as f32 / n;
        div()
            .w(px(WIDTH))
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                div()
                    .id("ob-back")
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(t.hover)
                    .hover(|s| s.bg(t.selected))
                    .child(icon("arrow-left", 15., t.text))
                    .on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step.saturating_sub(1), cx))),
            )
            .child(
                div().flex_1().h(px(5.)).rounded_full().bg(t.selected).child(
                    div().h_full().rounded_full().bg(t.text).with_animation(
                        SharedString::from(format!("ob-prog-{step}")),
                        Animation::new(Duration::from_millis(520)).with_easing(gpui::ease_out_quint()),
                        move |d, p| d.w(relative((from + (to - from) * p).min(1.))),
                    ),
                ),
            )
            .child(
                div()
                    .id("ob-skip")
                    .cursor_pointer()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.muted)
                    .hover(|s| s.text_color(t.text))
                    .child(tr("Skip"))
                    .on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step + 1, cx))),
            )
            .into_any_element()
    }

    fn question(&self, step: usize, title: String, hint: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(rise(format!("ob-q-{step}"), div().text_size(px(30.)).font_weight(FontWeight::BOLD).text_color(t.text).child(title), 0.))
            .children(hint.map(|h| rise(format!("ob-h-{step}"), div().text_size(px(14.5)).line_height(px(22.)).text_color(t.muted).child(h), 0.06)))
            .into_any_element()
    }

    fn theme_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = Theme::pref();
        let mut grid = div().w(px(WIDTH)).flex().gap(px(10.));
        for (i, (key, label, sub)) in [("dark", "Dark", "High contrast, easy on the eyes"), ("light", "Light", "Bright and clean"), ("system", "System", "Follow your system theme")].into_iter().enumerate() {
            let on = current == key;
            let (bg, fg): (u32, u32) = match key {
                "dark" => (0x000000, 0xececec),
                "light" => (0xffffff, 0x111111),
                _ => (0x7f7f7f, 0xffffff),
            };
            let t = *Theme::get(cx);
            let preview = div()
                .h(px(96.))
                .rounded(px(12.))
                .overflow_hidden()
                .flex()
                .bg(rgb(bg))
                .when(key == "system", |d| d.bg(linear_gradient(90., linear_color_stop(rgb(0x000000), 0.5), linear_color_stop(rgb(0xffffff), 0.5))))
                .child(div().w(px(46.)).h_full().bg(rgb(bg).opacity(0.0)).when(key != "system", |d| d.bg(if key == "dark" { rgba(0x111111ff) } else { rgba(0xf1f1f1ff) })))
                .child(
                    div()
                        .flex_1()
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .child(div().w(px(80.)).h(px(7.)).rounded_full().bg(rgb(fg).opacity(0.85)))
                        .child(div().w(px(56.)).h(px(7.)).rounded_full().bg(rgb(fg).opacity(0.35)))
                        .child(div().mt_auto().h(px(20.)).rounded(px(7.)).bg(rgb(fg).opacity(0.12))),
                );
            let card = div()
                .id(SharedString::from(format!("ob-th-{key}")))
                .flex_1()
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .rounded(px(18.))
                .cursor_pointer()
                .bg(if on { t.text } else { t.composer })
                .when(!on, |d| d.hover(|s| s.bg(t.field)))
                .child(preview)
                .child(
                    div()
                        .px(px(6.))
                        .pb(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(if on { t.canvas } else { t.text }).child(tr(label)))
                        .child(div().text_size(px(12.)).text_color(if on { t.canvas.opacity(0.62) } else { t.muted }).child(tr(sub))),
                )
                .on_click(cx.listener(move |_, _, _, cx| Theme::apply(key, cx)));
            grid = grid.child(div().flex_1().child(rise(format!("ob-thr-{key}"), div().child(card), 0.1 + i as f32 * 0.05)));
        }
        grid.into_any_element()
    }

    fn step_rows(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        match step {
            1 => self.theme_rows(cx),
            2 => {
                let active = config::language().unwrap_or_else(|| i18n::engine_lang().unwrap_or_else(|| "en".into()));
                let mut grid = div().w(px(WIDTH)).flex().flex_wrap().gap(px(8.));
                for (i, (code, name)) in i18n::LANGS.iter().enumerate() {
                    let code: &'static str = code;
                    let row = self.option_row(SharedString::from(format!("ob-l-{code}")), None, name.to_string(), None, active == code, false, cx).on_click(cx.listener(move |this, _, _, cx| this.set_language(Some(code), cx)));
                    grid = grid.child(div().w(px((WIDTH - 17.) / 3.)).child(rise(format!("ob-lr-{code}"), div().child(row), 0.1 + i as f32 * 0.012)));
                }
                grid.into_any_element()
            }
            3 => {
                let featured = ["codex", "anthropic", "gemini", "openrouter", "grok", "deepseek", "copilot", "kimi-code", "ollama-local", "apple"];
                let providers: Vec<Provider> = self
                    .prefs
                    .providers
                    .iter()
                    .filter(|p| p.builtin || featured.contains(&p.name.as_str()))
                    .take(8)
                    .cloned()
                    .collect();
                let mut grid = div().w(px(WIDTH)).flex().flex_wrap().gap(px(8.));
                for (i, p) in providers.into_iter().enumerate() {
                    let busy = self.prefs.signing_in.as_deref() == Some(p.name.as_str());
                    let on = p.connected;
                    let lead = Some(
                        crate::brand::provider_icon(&p.name, &p.model.clone().unwrap_or_default())
                            .map(|b| icon(&crate::brand::icon_path(b), 18., if on { t.canvas } else { t.text }).into_any_element())
                            .unwrap_or_else(|| div().size(px(18.)).into_any_element()),
                    );
                    let sub = Some(if on {
                        tr("Connected")
                    } else if p.name == "apple" {
                        tr("On-device")
                    } else if p.builtin {
                        tr("Sign in")
                    } else {
                        tr("Configure in Settings")
                    });
                    let p2 = p.clone();
                    let row = self.option_row(SharedString::from(format!("ob-p-{}", p.name)), lead, p.label.clone(), sub, on, busy, cx).on_click(cx.listener(move |this, _, _, cx| {
                        if !p2.connected {
                            if p2.builtin || p2.name == "openrouter" || p2.name == "copilot" || p2.name == "kimi-code" {
                                this.sign_in(&p2, cx);
                            } else {
                                this.finish_onboarding(cx);
                                this.show_settings(crate::view_settings::Section::Providers, cx);
                            }
                        }
                    }));
                    grid = grid.child(div().w(px((WIDTH - 9.) / 2.)).child(rise(format!("ob-pr-{}", p.name), div().child(row), 0.1 + i as f32 * 0.03)));
                }
                grid.into_any_element()
            }
            4 => {
                let role = crate::db::pref("profile_role").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                let roles = [
                    ("developer", "Software developer", "Codebases, debugging, builds and CLI"),
                    ("designer", "Product designer", "UI craft, interactive Folios and web apps"),
                    ("founder", "Founder or indie maker", "Autonomous Crew agents shipping end to end"),
                    ("researcher", "Student or researcher", "Deep analysis, docs, charts and memory"),
                ];
                let mut grid = div().w(px(WIDTH)).flex().flex_wrap().gap(px(8.));
                for (i, (key, title, sub)) in roles.into_iter().enumerate() {
                    let on = role == key;
                    let row = self
                        .option_row(SharedString::from(format!("ob-role-{key}")), None, tr(title), Some(tr(sub)), on, false, cx)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let _ = crate::db::set_pref("profile_role", serde_json::json!(key));
                            let _ = crate::memory::upsert_role(title);
                            cx.notify();
                        }));
                    grid = grid.child(div().w(px((WIDTH - 9.) / 2.)).child(rise(format!("ob-rl-{key}"), div().child(row), 0.1 + i as f32 * 0.04)));
                }
                grid.into_any_element()
            }
            _ => {
                let on = config::notifications();
                div()
                    .w(px(WIDTH))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(rise("ob-n1", div().child(self.option_row("ob-n-on".into(), Some(icon("bell", 18., if on { t.canvas } else { t.text }).into_any_element()), tr("Notify me"), Some(tr("A quiet ping when a task is done")), on, false, cx).on_click(cx.listener(|_, _, _, cx| {
                        let _ = config::set_notifications(true);
                        cx.notify();
                    }))), 0.1))
                    .child(rise("ob-n2", div().child(self.option_row("ob-n-off".into(), Some(div().size(px(18.)).into_any_element()), tr("Not now"), Some(tr("Change it any time in Settings")), !on, false, cx).on_click(cx.listener(|_, _, _, cx| {
                        let _ = config::set_notifications(false);
                        cx.notify();
                    }))), 0.14))
                    .into_any_element()
            }
        }
    }

    fn sky_page(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let done = step == LAST;
        let (title, sub) = if done {
            (tr("You're all set"), tr("Autonomous coding, 6-level Effort & Ultracode, Crew AI, Folios, Memory, and native CLI are ready."))
        } else {
            (tr("Welcome to Vouy"), tr("Autonomous AI engineering, Crew multi-agent workflows, interactive Folios, computer use, and native CLI."))
        };
        let caps_pills = div()
            .pt(px(8.))
            .max_w(px(540.))
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(6.))
            .children(["Autonomous Coding", "Effort & Ultracode", "Crew AI & Glide", "Interactive Folios", "Persistent Memory", "Native CLI"].into_iter().map(|cap| {
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(rgba(0xffffffa8))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK))
                    .child(tr(cap))
            }));
        div()
            .relative()
            .size_full()
            .child(sky_backdrop())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .when(!done, |d| d.child(rise("ob-mark", div().pb(px(16.)).child(crate::ui::wordmark(52., rgb(INK).into())), 0.)))
                    .child(rise(format!("ob-t-{step}"), div().text_size(px(44.)).font_weight(FontWeight::BOLD).text_color(rgb(INK)).child(title), 0.08))
                    .child(rise(format!("ob-s-{step}"), div().max_w(px(560.)).text_center().text_size(px(16.)).text_color(rgb(INK_SOFT)).child(sub), 0.16))
                    .child(rise(format!("ob-caps-{step}"), caps_pills, 0.2))
                    .child(rise(
                        format!("ob-b-{step}"),
                        div().pt(px(24.)).child(if done {
                            self.big_button("ob-done", tr("Start building"), rgb(0x111214).into(), rgb(0xffffff).into()).on_click(cx.listener(|this, _, _, cx| this.finish_onboarding(cx)))
                        } else {
                            self.big_button("ob-start", tr("Get started"), rgb(0x111214).into(), rgb(0xffffff).into()).on_click(cx.listener(|this, _, _, cx| this.onboarding_step(1, cx)))
                        }),
                        0.24,
                    ))
                    .when(!done, |d| {
                        d.child(rise(
                            "ob-later-r",
                            div()
                                .id("ob-later")
                                .pt(px(8.))
                                .cursor_pointer()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(INK_SOFT))
                                .hover(|s| s.text_color(rgb(INK)))
                                .child(tr("Set up later"))
                                .on_click(cx.listener(|this, _, _, cx| this.finish_onboarding(cx))),
                            0.3,
                        ))
                    }),
            )
            .into_any_element()
    }

    fn glow_page(&self, step: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let (title, hint) = match step {
            1 => (tr("Which theme do you want?"), Some(tr("You can switch any time in Settings."))),
            2 => (tr("Which language do you want?"), None),
            3 => (tr("Which providers do you use?"), Some(tr("Connect accounts to use their models here. Add API keys any time in Settings."))),
            4 => (tr("What do you build most?"), Some(tr("Saved only on this computer so Vouy can tailor its help."))),
            _ => (tr("Get notified when a task finishes?"), Some(tr("Vouy can tell you when it is done while you work in other apps."))),
        };
        div()
            .relative()
            .size_full()
            .child(glow_backdrop(&t))
            .child(
                div()
                    .id("ob-scroll")
                    .absolute()
                    .top(px(56.))
                    .left_0()
                    .right_0()
                    .bottom(px(108.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(24.))
                    .pb(px(16.))
                    .child(self.top_bar(step, cx))
                    .child(self.question(step, title, hint, cx))
                    .child(self.step_rows(step, cx)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(44.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(self.big_button("ob-next", tr("Continue"), t.text, t.canvas).w(px(WIDTH)).on_click(cx.listener(move |this, _, _, cx| this.onboarding_step(step + 1, cx)))),
            )
            .into_any_element()
    }

    pub fn render_onboarding(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let step = self.onboarding.unwrap_or(0).min(LAST);
        let page = if step == 0 || step == LAST { self.sky_page(step, cx) } else { self.glow_page(step, cx) };
        div()
            .relative()
            .size_full()
            .when(cfg!(target_os = "linux"), |d| d.rounded(px(14.)).overflow_hidden())
            .font_family("Geist")
            .child(page)
            .child(div().absolute().top_0().left_0().right_0().h(px(44.)).map(crate::ui::window_drag))
    }
}
