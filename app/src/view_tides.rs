use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, PathPromptOptions, SharedString, Styled, Subscription, div, prelude::*, px};

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::theme::Theme;
use crate::tides::{self, Tide};
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::{appear, button, field, toggle};

const UNITS: [(&str, &str); 3] = [("m", "minutes"), ("h", "hours"), ("d", "days")];

const STARTERS: [(&str, &str, bool, &str); 5] = [
    ("Morning email brief", "Summarize my email every morning and flag anything urgent", true, "08:00"),
    ("Daily repo changelog", "Summarize commits and changes in this project over the last 24 hours", true, "09:00"),
    ("Hourly bug scan", "Look for new bugs, failing tests, or regressions in this repo", false, "1"),
    ("PR & issue triage", "Review open pull requests and issues and list top priorities", true, "10:00"),
    ("Dependency audit", "Check outdated packages and security advisories once a day", true, "18:00"),
];

const ACCESS: [&str; 3] = ["read", "edit", "full"];

pub struct Tides {
    pub open: bool,
    pub tab: usize,
    pub list: Vec<Tide>,
    pub form: bool,
    pub what: Entity<TextInput>,
    pub amount: Entity<TextInput>,
    pub time: Entity<TextInput>,
    pub daily: bool,
    pub unit: usize,
    pub access: usize,
    pub folder: String,
    pub error: Option<String>,
    pub confirm: Option<String>,
    pub busy: bool,
}

impl Tides {
    pub fn new(cx: &mut Context<VouyApp>) -> (Self, Vec<Subscription>) {
        let what = cx.new(|cx| TextInput::new("Summarize my email and flag anything urgent", cx).translated());
        let amount = cx.new(|cx| TextInput::new("1", cx));
        let time = cx.new(|cx| TextInput::new("08:00", cx));
        let subs = [&what, &amount, &time].iter().map(|e| cx.subscribe(*e, |_, _, _: &InputEvent, cx| cx.notify())).collect();
        (Self { open: false, tab: 0, list: vec![], form: false, what, amount, time, daily: true, unit: 1, access: 0, folder: String::new(), error: None, confirm: None, busy: false }, subs)
    }
}

fn link(id: impl Into<gpui::ElementId>, label: String, color: gpui::Hsla, hover: gpui::Hsla) -> gpui::Stateful<gpui::Div> {
    div().id(id).flex_none().px(px(6.)).py(px(3.)).rounded(px(7.)).cursor_pointer().text_size(px(12.5)).text_color(color).hover(move |s| s.text_color(hover)).child(label)
}

impl VouyApp {
    pub fn show_tides(&mut self, cx: &mut Context<Self>) {
        self.new_thread(cx);
        self.tides.open = true;
        self.tides.confirm = None;
        if !self.sidebar {
            self.toggle_sidebar(cx);
        }
        self.tides_refresh(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                let Ok(open) = this.update(cx, |app, _| app.tides.open) else { break };
                if !open {
                    break;
                }
                let _ = this.update(cx, |app, cx| app.tides_refresh(cx));
            }
        })
        .detach();
        cx.notify();
    }

    pub fn tides_refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async { tides::list() }).await;
            let _ = this.update(cx, |app, cx| {
                app.tides.list = list;
                app.refresh_threads();
                cx.notify();
            });
        })
        .detach();
    }

    fn tide_task(&mut self, cx: &mut Context<Self>, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { job() }).await;
            let _ = this.update(cx, |app, cx| {
                app.tides.busy = false;
                match res {
                    Ok(()) => {
                        app.tides.error = None;
                        app.tides.form = false;
                    }
                    Err(e) => app.tides.error = Some(e),
                }
                app.tides_refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_tide_form(&mut self, what: &str, daily: bool, when: &str, cx: &mut Context<Self>) {
        self.tides.form = true;
        self.tides.error = None;
        self.tides.daily = daily;
        self.tides.folder = self.cwd.clone();
        self.tides.what.update(cx, |i, cx| i.set_text(what, cx));
        if daily {
            self.tides.time.update(cx, |i, cx| i.set_text(when, cx));
        } else {
            self.tides.amount.update(cx, |i, cx| i.set_text(when, cx));
            self.tides.unit = 1;
        }
        cx.notify();
    }

    fn pick_tide_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Open").into()) });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.first()
            {
                let path = path.to_string_lossy().to_string();
                let _ = this.update(cx, |app, cx| {
                    app.tides.folder = path;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn submit_tide(&mut self, cx: &mut Context<Self>) {
        let what = self.tides.what.read(cx).text().trim().to_string();
        if what.is_empty() {
            self.tides.error = Some(tr("Say what the Tide should do"));
            cx.notify();
            return;
        }
        let schedule = if self.tides.daily {
            let time = self.tides.time.read(cx).text().trim().to_string();
            let valid = time.split_once(':').is_some_and(|(h, m)| h.parse::<u8>().is_ok_and(|h| h < 24) && m.len() == 2 && m.parse::<u8>().is_ok_and(|m| m < 60));
            if !valid {
                self.tides.error = Some(tr("Use a time like 08:00"));
                cx.notify();
                return;
            }
            time
        } else {
            let Ok(n) = self.tides.amount.read(cx).text().trim().parse::<u32>() else {
                self.tides.error = Some(tr("Enter a number"));
                cx.notify();
                return;
            };
            if n == 0 {
                self.tides.error = Some(tr("Enter a number"));
                cx.notify();
                return;
            }
            format!("{n}{}", UNITS[self.tides.unit].0)
        };
        let name: String = what.chars().take(50).collect();
        let folder = if self.tides.folder.is_empty() { self.cwd.clone() } else { self.tides.folder.clone() };
        let model = self.config("model").map(|c| c.current.clone());
        let access = self.tides.access;
        self.tides.busy = true;
        self.tides.error = None;
        let first = self.tides.list.is_empty();
        self.tide_task(cx, move || {
            tides::create(&name, &what, &folder, model.as_deref(), ACCESS[access], &schedule)?;
            if first {
                tides::ensure_runner();
            }
            Ok(())
        });
        self.tides.what.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    fn open_last_run(&mut self, session: &str, cx: &mut Context<Self>) {
        let found = self.projects.iter().flat_map(|p| p.threads.iter()).find(|t| t.id == session).cloned();
        if let Some(t) = found {
            self.open(&t, cx);
        }
    }

    fn render_tide_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let s = &self.tides;
        let label = |text: &str| div().pt(px(4.)).text_size(px(12.)).text_color(t.faint).child(tr(text));
        let choice = |id: &'static str, text: String, on: bool| link(id, text, if on { t.text } else { t.muted }, t.text).when(on, |d| d.bg(t.selected));
        let mut when = div().flex().items_center().gap(px(4.));
        when = when
            .child(choice("tide-every", tr("Every"), !s.daily).on_click(cx.listener(|this, _, _, cx| {
                this.tides.daily = false;
                cx.notify();
            })))
            .child(choice("tide-daily", tr("Daily at"), s.daily).on_click(cx.listener(|this, _, _, cx| {
                this.tides.daily = true;
                cx.notify();
            })))
            .child(div().w(px(8.)));
        if s.daily {
            when = when.child(div().w(px(96.)).child(field(&s.time, cx)));
        } else {
            when = when.child(div().w(px(72.)).child(field(&s.amount, cx)));
            for (i, (_, word)) in UNITS.iter().enumerate() {
                let on = s.unit == i;
                when = when.child(choice(["tide-u-m", "tide-u-h", "tide-u-d"][i], tr(word), on).on_click(cx.listener(move |this, _, _, cx| {
                    this.tides.unit = i;
                    cx.notify();
                })));
            }
        }
        let mut access_row = div().flex().items_center().gap(px(4.));
        for (i, level) in ACCESS.iter().enumerate() {
            access_row = access_row.child(choice(["tide-a-read", "tide-a-edit", "tide-a-full"][i], tides::access_label(level), s.access == i).on_click(cx.listener(move |this, _, _, cx| {
                this.tides.access = i;
                cx.notify();
            })));
        }
        if s.access == 2 {
            access_row = access_row.child(div().pl(px(6.)).text_size(px(12.)).text_color(t.faint).child(tr("Runs commands without asking")));
        }
        let folder_name = std::path::Path::new(&s.folder).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.folder.clone());
        let busy = s.busy;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(16.))
            .mb(px(8.))
            .rounded(px(14.))
            .bg(t.composer)
            .child(label("What should it do?"))
            .child(field(&s.what, cx))
            .child(label("Folder"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().min_w_0().truncate().text_size(px(13.)).text_color(t.soft).child(folder_name))
                    .child(link("tide-folder", tr("Change"), t.muted, t.text).on_click(cx.listener(|this, _, _, cx| this.pick_tide_folder(cx)))),
            )
            .child(label("When"))
            .child(when)
            .child(label("Allowed to"))
            .child(access_row)
            .children(s.error.clone().map(|e| div().text_size(px(12.5)).text_color(t.danger).child(e)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pt(px(6.))
                    .child(button("tide-create", tr("Create Tide"), true, cx).when(busy, |d| d.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| {
                        if !this.tides.busy {
                            this.submit_tide(cx);
                        }
                    })))
                    .child(button("tide-cancel", tr("Cancel"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                        this.tides.form = false;
                        this.tides.error = None;
                        cx.notify();
                    }))),
            )
            .into_any_element()
    }

    fn render_tide_row(&self, tide: &Tide, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let id = tide.id.clone();
        let confirm = self.tides.confirm.as_deref() == Some(tide.id.as_str());
        let meta = [Some(tides::describe(&tide.schedule)), Some(tides::next_text(tide)).filter(|s| !s.is_empty())].into_iter().flatten().collect::<Vec<_>>().join("  ");
        let last = tides::last_text(tide);
        let session = tide.last_session.clone().filter(|s| self.projects.iter().any(|p| p.threads.iter().any(|th| &th.id == s)));
        let folder = std::path::Path::new(&tide.workspace).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (run_id, pause_id, del_id, open_id) = (id.clone(), id.clone(), id.clone(), id.clone());
        let paused = tide.paused;
        let running = tide.running();
        let sid = session.clone();
        div()
            .id(SharedString::from(format!("tide-{id}")))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().truncate().text_size(px(13.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(if paused { t.muted } else { t.text }).child(tide.name.clone()))
                    .child(div().truncate().text_size(px(12.)).text_color(t.muted).child(meta))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .text_color(t.faint)
                            .child(div().truncate().child(folder))
                            .child(link(SharedString::from(format!("tide-acc-{id}")), tides::access_label(&tide.access), t.faint, t.text).px(px(0.)).py(px(0.)).on_click({
                                let (tid, next) = (id.clone(), match tide.access.as_str() { "read" => "edit", "edit" => "full", _ => "read" });
                                cx.listener(move |this, _, _, cx| {
                                    let (tid, next) = (tid.clone(), next);
                                    this.tide_task(cx, move || tides::set_access(&tid, next));
                                })
                            }))
                            .children(last.map(|l| div().flex_none().child(l)))
                            .children(sid.map(|s| {
                                link(SharedString::from(format!("tide-open-{open_id}")), tr("Open last run"), t.soft, t.text).px(px(0.)).py(px(0.)).on_click(cx.listener(move |this, _, _, cx| this.open_last_run(&s, cx)))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .when(!running, |d| {
                        d.child(link(SharedString::from(format!("tide-run-{run_id}")), tr("Run now"), t.muted, t.text).on_click(cx.listener(move |this, _, _, cx| {
                            let id = run_id.clone();
                            if let Some(x) = this.tides.list.iter_mut().find(|x| x.id == id) {
                                x.last_status = Some("running".into());
                            }
                            this.tide_task(cx, move || tides::run_now(&id));
                            cx.notify();
                        })))
                    })
                    .child(link(SharedString::from(format!("tide-pause-{pause_id}")), tr(if paused { "Resume" } else { "Pause" }), t.muted, t.text).on_click(cx.listener(move |this, _, _, cx| {
                        let id = pause_id.clone();
                        this.tide_task(cx, move || tides::set_paused(&id, !paused));
                    })))
                    .child(
                        link(SharedString::from(format!("tide-del-{del_id}")), tr(if confirm { "Delete?" } else { "Delete" }), if confirm { t.danger } else { t.muted }, if confirm { t.danger } else { t.text }).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let id = del_id.clone();
                                if this.tides.confirm.as_deref() == Some(id.as_str()) {
                                    this.tides.confirm = None;
                                    this.tide_task(cx, move || tides::remove(&id));
                                } else {
                                    this.tides.confirm = Some(id.clone());
                                    cx.spawn(async move |this, cx| {
                                        cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                                        let _ = this.update(cx, |app, cx| {
                                            if app.tides.confirm.as_deref() == Some(id.as_str()) {
                                                app.tides.confirm = None;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .detach();
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn render_starters(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mut col = div().flex().flex_col().gap(px(8.));
        for (i, (title, prompt, daily, when)) in STARTERS.iter().enumerate() {
            let sched = if *daily { format!("Daily at {when}") } else { format!("Every {when}h") };
            col = col.child(
                div()
                    .id(SharedString::from(format!("tide-starter-{i}")))
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(12.))
                    .bg(t.hover)
                    .hover(|s| s.bg(t.selected))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(13.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr(title)))
                            .child(div().truncate().text_size(px(12.)).text_color(t.muted).child(tr(prompt))),
                    )
                    .child(div().flex_none().text_size(px(12.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.muted).child(sched))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tides.tab = 0;
                        this.open_tide_form(&tr(prompt), *daily, when, cx);
                    })),
            );
        }
        col.into_any_element()
    }

    pub fn render_tides(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let s = &self.tides;
        let awake = crate::db::pref("keep_awake").and_then(|v| v.as_bool()).unwrap_or(true);
        let banner = div()
            .px(px(16.))
            .py(px(12.))
            .mb(px(20.))
            .rounded(px(12.))
            .bg(t.accent.opacity(0.09))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.accent).child(tr("Keep this device awake")))
                    .child(div().text_size(px(12.)).text_color(t.muted).child(tr("Prevent system sleep while Vouy is running so schedules and active tasks are not interrupted."))),
            )
            .child(toggle("tide-awake", awake, cx).on_click(cx.listener(move |this, _, _, cx| {
                let _ = crate::db::set_pref("keep_awake", serde_json::json!(!awake));
                this.sync_keep_awake();
                cx.notify();
            })));
        let tabs = div()
            .flex()
            .items_center()
            .gap(px(18.))
            .pb(px(18.))
            .children(["Tides", "Templates", "Run history"].into_iter().enumerate().map(|(i, label)| {
                let active = s.tab == i;
                div()
                    .id(("tide-tab", i))
                    .cursor_pointer()
                    .text_size(px(14.))
                    .font_weight(if active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL })
                    .text_color(if active { t.text } else { t.muted })
                    .hover(|st| st.text_color(t.text))
                    .child(tr(label))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tides.tab = i;
                        cx.notify();
                    }))
            }));
        let mut body = div().flex().flex_col();
        if s.form {
            body = body.child(self.render_tide_form(cx));
        }
        match s.tab {
            1 => {
                body = body.child(self.render_starters(cx));
            }
            2 => {
                let ran: Vec<&Tide> = s.list.iter().filter(|x| tides::last_text(x).is_some()).collect();
                if ran.is_empty() {
                    body = body.child(
                        div()
                            .py(px(56.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(crate::ui::icon("clock", 26., t.faint))
                            .child(div().text_size(px(14.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr("No runs yet")))
                            .child(div().text_size(px(12.5)).text_color(t.muted).child(tr("Completed Tide runs will appear here."))),
                    );
                } else {
                    for tide in ran {
                        body = body.child(self.render_tide_row(tide, cx));
                    }
                }
            }
            _ => {
                if s.list.is_empty() && !s.form {
                    body = body.child(
                        div()
                            .py(px(56.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .child(crate::ui::icon("tides", 28., t.muted))
                            .child(div().text_size(px(15.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr("No Tides yet")))
                            .child(div().text_size(px(13.)).text_color(t.muted).child(tr("Use New Tide in the header or pick a template to start.")))
                            .child(
                                div()
                                    .pt(px(8.))
                                    .child(button("tide-browse-tpl", tr("Browse templates"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                                        this.tides.tab = 1;
                                        cx.notify();
                                    }))),
                            ),
                    );
                } else {
                    for tide in &s.list {
                        body = body.child(self.render_tide_row(tide, cx));
                    }
                }
            }
        }
        if tides::background_supported() {
            let on = tides::background_enabled();
            body = body.child(
                div()
                    .id("tide-background")
                    .mt(px(28.))
                    .px(px(16.))
                    .py(px(12.))
                    .rounded(px(12.))
                    .bg(t.hover)
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(tr("Run Tides when Vouy is closed")))
                            .child(div().text_size(px(12.)).text_color(t.muted).child(tr("A Mac that was asleep runs missed Tides when it wakes"))),
                    )
                    .child(toggle("tide-background-toggle", on, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = tides::set_background(!on) {
                            this.tides.error = Some(e);
                        }
                        cx.notify();
                    })),
            );
        }
        div()
            .id("tides")
            .flex_1()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(820.))
                    .mx_auto()
                    .px(px(36.))
                    .pt(px(28.))
                    .pb(px(56.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .pb(px(6.))
                            .child(div().flex_1().text_size(px(24.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(t.text).child(tr("Tides")))
                            .when(!s.form, |d| {
                                d.child(button("tide-new", tr("+ New Tide"), true, cx).on_click(cx.listener(|this, _, _, cx| {
                                    let folder = this.cwd.clone();
                                    this.tides.tab = 0;
                                    this.open_tide_form("", true, "08:00", cx);
                                    this.tides.folder = folder;
                                })))
                            }),
                    )
                    .child(div().pb(px(18.)).text_size(px(13.5)).text_color(t.muted).child(tr("Start agent work automatically on a schedule and review every run in one place.")))
                    .child(banner)
                    .child(tabs)
                    .child(appear("tides-body", body, 6.)),
            )
            .into_any_element()
    }
}
