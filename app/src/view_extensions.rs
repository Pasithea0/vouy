use std::path::PathBuf;
use std::process::Stdio;

use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, SharedString, Styled, Subscription, div, prelude::*, px, relative};
use serde_json::Value;

use crate::app::VouyApp;
use crate::config;
use crate::engine;
use crate::i18n::tr;
use crate::theme::Theme;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::{button, field, icon};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Connectors,
    Servers,
    Skills,
    Agents,
    Plugins,
}

const TABS: [(Tab, &str); 5] = [(Tab::Connectors, "Connectors"), (Tab::Servers, "MCP servers"), (Tab::Skills, "Skills"), (Tab::Agents, "Subagents and rules"), (Tab::Plugins, "Hooks")];

pub struct Server {
    pub name: String,
    pub source: String,
    pub transport: String,
    pub status: String,
}

pub struct Ext {
    market: [Vec<String>; 2],
    pages: [usize; 2],
    loading: [bool; 2],
    scroll: gpui::ScrollHandle,
    pub open: bool,
    pub tab: Tab,
    pub search: Entity<TextInput>,
    pub name: Entity<TextInput>,
    pub target: Entity<TextInput>,
    pub agent_name: Entity<TextInput>,
    pub repo: Entity<TextInput>,
    pub servers: Vec<Server>,
    pub skills: Vec<config::Skill>,
    pub busy: Option<String>,
    pub status: Option<(bool, String)>,
    pub hooks: Option<Result<crate::hooks::HookList, String>>,
}

impl Ext {
    pub fn new(cx: &mut Context<VouyApp>) -> (Self, Vec<Subscription>) {
        let search = cx.new(|cx| TextInput::new("Search marketplace, servers, and skills...", cx).translated());
        let name = cx.new(|cx| TextInput::new("Name", cx).translated());
        let target = cx.new(|cx| TextInput::new("URL or command", cx).translated());
        let agent_name = cx.new(|cx| TextInput::new("Agent name", cx).translated());
        let repo = cx.new(|cx| TextInput::new("Git address of a skill, like github.com/user/skill", cx).translated());
        let subs = [&search, &name, &target, &agent_name, &repo].iter().map(|e| cx.subscribe(*e, |_, _, _: &InputEvent, cx| cx.notify())).collect();
        (Self { market: Default::default(), pages: [0; 2], loading: [false; 2], scroll: gpui::ScrollHandle::new(), open: false, tab: Tab::Connectors, search, name, target, agent_name, repo, servers: vec![], skills: vec![], busy: None, status: None, hooks: None }, subs)
    }
}

struct Conn {
    name: &'static str,
    icon: &'static str,
    cat: &'static str,
    url: &'static str,
}

const fn c(name: &'static str, icon: &'static str, cat: &'static str, url: &'static str) -> Conn {
    Conn { name, icon, cat, url }
}

const CATS: [&str; 8] = ["Developer", "Design", "Communication", "Business and operations", "Data", "Productivity", "Travel", "Life"];

const CONNECTORS: [Conn; 40] = [
    c("GitHub", "github", "Developer", "https://api.githubcopilot.com/mcp/"),
    c("GitLab", "gitlab", "Developer", ""),
    c("Linear", "linear", "Developer", "https://mcp.linear.app/mcp"),
    c("Atlassian", "atlassian", "Developer", "https://mcp.atlassian.com/v2/mcp"),
    c("Jira", "jira", "Developer", ""),
    c("Sentry", "sentry", "Developer", "https://mcp.sentry.dev/mcp"),
    c("Cloudflare", "cloudflare", "Developer", "https://bindings.mcp.cloudflare.com/mcp"),
    c("Lovable", "lovable", "Developer", ""),
    c("NVIDIA", "nvidia", "Developer", ""),
    c("21st.dev", "21st", "Developer", ""),
    c("Figma", "figma", "Design", "https://mcp.figma.com/mcp"),
    c("Canva", "canva", "Design", "https://mcp.canva.com/mcp"),
    c("Webflow", "webflow", "Design", "https://mcp.webflow.com/mcp"),
    c("Adobe", "adobe", "Design", ""),
    c("Slack", "slack", "Communication", "https://mcp.slack.com/mcp"),
    c("Gmail", "gmail", "Communication", ""),
    c("Discord", "discord", "Communication", ""),
    c("Telegram", "telegram", "Communication", ""),
    c("WhatsApp", "whatsapp", "Communication", ""),
    c("Intercom", "intercom", "Communication", "https://mcp.intercom.com/mcp"),
    c("Stripe", "stripe", "Business and operations", "https://mcp.stripe.com"),
    c("HubSpot", "hubspot", "Business and operations", "https://mcp.hubspot.com/anthropic"),
    c("Asana", "asana", "Business and operations", "https://mcp.asana.com/v2/mcp"),
    c("Zapier", "zapier", "Business and operations", ""),
    c("Shopify", "shopify", "Business and operations", ""),
    c("Paperclip", "paperclip", "Business and operations", ""),
    c("Supabase", "supabase", "Data", "https://mcp.supabase.com/mcp"),
    c("Datadog", "datadog", "Data", "https://mcp.datadoghq.com/v1/mcp"),
    c("Airtable", "airtable", "Data", ""),
    c("Notion", "notion", "Productivity", "https://mcp.notion.com/mcp"),
    c("Google Drive", "googledrive", "Productivity", ""),
    c("Google Calendar", "googlecalendar", "Productivity", ""),
    c("Dropbox", "dropbox", "Productivity", ""),
    c("Box", "box", "Productivity", ""),
    c("Trello", "trello", "Productivity", ""),
    c("Zoom", "zoom", "Productivity", ""),
    c("Airbnb", "airbnb", "Travel", ""),
    c("Uber", "uber", "Travel", ""),
    c("Booking", "booking", "Travel", ""),
    c("Google Maps", "googlemaps", "Travel", ""),
];

const SPOTIFY: Conn = c("Spotify", "spotify", "Life", "");

fn slug(name: &str) -> String {
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase()
}

fn run_cli(args: Vec<String>) -> Result<String, String> {
    let out = engine::command().args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if out.status.success() {
        return Ok(text);
    }
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    let line = err.lines().chain(text.lines()).filter(|l| !l.trim().is_empty()).last().unwrap_or("Could not complete that").to_string();
    Err(line)
}

fn list_servers() -> Vec<Server> {
    let Ok(text) = run_cli(vec!["mcp".into(), "list".into(), "--json".into()]) else { return vec![] };
    let v: Value = serde_json::from_str(text.trim()).unwrap_or(Value::Null);
    v["servers"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| Server {
                    name: s["name"].as_str().unwrap_or("").to_string(),
                    source: s["source"].as_str().unwrap_or("").to_string(),
                    transport: s["transport"].as_str().unwrap_or("").to_string(),
                    status: s["status"].as_str().unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn agents_dir() -> PathBuf {
    config::dir().join("agents")
}

fn agent_list() -> Vec<(String, String, PathBuf)> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(agents_dir()) else { return out };
    for e in rd.flatten() {
        let path = e.path();
        let Ok(text) = std::fs::read_to_string(path.join("profile.json")) else { continue };
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        out.push((e.file_name().to_string_lossy().to_string(), v["description"].as_str().unwrap_or("").to_string(), path));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn open_path(p: &std::path::Path) {
    config::reveal(p);
}

impl VouyApp {
    pub fn show_extensions(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.settings_open = true;
        self.ext.open = true;
        self.ext.tab = tab;
        self.ext.status = None;
        if !self.sidebar {
            self.toggle_sidebar(cx);
        }
        self.menu = None;
        self.ext_refresh(cx);
        match tab {
            Tab::Servers if self.ext.pages[0] == 0 && !self.ext.loading[0] => self.load_market(0, cx),
            Tab::Skills if self.ext.pages[1] == 0 && !self.ext.loading[1] => self.load_market(1, cx),
            _ => {}
        }
        cx.notify();
    }

    fn hooks_refresh(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::hooks::list(&cwd) }).await;
            let _ = this.update(cx, |app, cx| {
                app.ext.hooks = Some(res);
                cx.notify();
            });
        })
        .detach();
    }

    fn hooks_do(&mut self, job: impl FnOnce(&str) -> Result<(), String> + Send + 'static, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { job(&cwd) }).await;
            let _ = this.update(cx, |app, cx| {
                app.ext.status = res.err().map(|e| (false, e));
                app.hooks_refresh(cx);
            });
        })
        .detach();
    }

    fn ext_refresh(&mut self, cx: &mut Context<Self>) {
        self.ext.skills = config::skills();
        if self.ext.tab == Tab::Plugins {
            self.hooks_refresh(cx);
        }
        cx.spawn(async move |this, cx| {
            let list = cx.background_executor().spawn(async { list_servers() }).await;
            let _ = this.update(cx, |app, cx| {
                app.ext.servers = list;
                cx.notify();
            });
        })
        .detach();
    }

    fn ext_run(&mut self, busy: String, args: Vec<String>, ok: &'static str, cx: &mut Context<Self>) {
        if self.ext.busy.is_some() {
            return;
        }
        self.ext.busy = Some(busy);
        self.ext.status = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { run_cli(args) }).await;
            let _ = this.update(cx, |app, cx| {
                app.ext.busy = None;
                app.ext.status = Some(match res {
                    Ok(_) => (true, tr(ok)),
                    Err(e) => (false, e),
                });
                app.last_config.clear();
                app.ext_refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn ext_text_button(&self, id: impl Into<gpui::ElementId>, label: String, strong: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = *Theme::get(cx);
        div().id(id).flex_none().px(px(6.)).py(px(3.)).rounded(px(7.)).cursor_pointer().text_size(px(12.5)).text_color(if strong { t.text } else { t.muted }).hover(|s| s.bg(t.hover).text_color(t.text)).child(label)
    }

    fn ext_title(&self, label: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div().pt(px(22.)).pb(px(6.)).text_size(px(12.)).text_color(t.faint).child(tr(label)).into_any_element()
    }

    fn ext_row(&self, lead: AnyElement, title: String, sub: Option<String>, action: AnyElement, wide: bool, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::get(cx);
        div()
            .min_h(px(40.))
            .py(px(4.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(!wide, |d| d.w(relative(0.5)))
            .when(wide, |d| d.w_full())
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().text_size(px(13.5)).text_color(t.text).truncate().child(title))
                    .children(sub.map(|s| div().text_size(px(12.)).text_color(t.muted).truncate().child(s))),
            )
            .child(action)
    }

    fn page_connectors(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let q = self.ext.search.read(cx).text().trim().to_lowercase();
        let mut out = vec![
            div()
                .h(px(36.))
                .mb(px(6.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.field)
                .child(icon("search", 14., t.faint))
                .child(div().flex_1().min_w_0().text_size(px(13.)).child(self.ext.search.clone()))
                .into_any_element(),
        ];
        if q.is_empty() || "telegram".contains(&q) {
            out.push(self.ext_row(icon("brands/telegram",18.,t.soft).into_any_element(),"Telegram".into(),Some("Private bot · run vouy telegram".into()),self.ext_text_button("telegram-docs",tr("Set up"),true,cx).on_click(|_,_,cx|cx.open_url("https://vo.uy/docs/telegram")).into_any_element(),false,cx).into_any_element());
        }
        let mut shown = 0;
        let all: Vec<&Conn> = CONNECTORS.iter().chain(std::iter::once(&SPOTIFY)).collect();
        for cat in CATS {
            let items: Vec<&&Conn> = all.iter().filter(|c| !c.url.is_empty() && c.cat == cat && (q.is_empty() || c.name.to_lowercase().contains(&q))).collect();
            if items.is_empty() {
                continue;
            }
            out.push(self.ext_title(cat, cx));
            let mut grid = div().flex().flex_wrap();
            for c in items {
                shown += 1;
                let lead: AnyElement = if c.icon.is_empty() { div().size(px(20.)).flex_none().into_any_element() } else { icon(&format!("brands/{}", c.icon), 20., t.soft).into_any_element() };
                let sl = slug(c.name);
                let connected = self.ext.servers.iter().any(|s| s.name == sl);
                let busy = self.ext.busy.as_deref() == Some(c.name);
                let action: AnyElement = if connected {
                    div().text_size(px(12.5)).text_color(t.muted).child(tr("Connected")).into_any_element()
                } else if busy {
                    div().text_size(px(12.5)).text_color(t.muted).child(tr("Connecting")).into_any_element()
                } else {
                    let (name, url) = (c.name, c.url);
                    self.ext_text_button(SharedString::from(format!("conn-{sl}")), tr("Connect"), true, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ext_run(name.to_string(), vec!["mcp".into(), "add".into(), "--global".into(), slug(name), url.into()], "Server added", cx);
                        }))
                        .into_any_element()
                };
                grid = grid.child(self.ext_row(lead, c.name.to_string(), None, action, false, cx));
            }
            out.push(grid.into_any_element());
        }
        if shown == 0 && !"telegram".contains(&q) {
            out.push(div().pt(px(16.)).text_size(px(13.)).text_color(t.muted).child(tr("Nothing matches")).into_any_element());
        }
        out
    }

    fn ext_search_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .h(px(36.))
            .mb(px(14.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(t.field)
            .child(icon("search", 14., t.faint))
            .child(div().flex_1().min_w_0().text_size(px(13.)).child(self.ext.search.clone()))
            .into_any_element()
    }

    fn ext_badge(&self, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .size(px(32.))
            .flex_none()
            .rounded(px(10.))
            .bg(t.selected)
            .flex()
            .items_center()
            .justify_center()
            .child(icon(name, 15., t.soft))
            .into_any_element()
    }

    fn load_market(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self.ext.loading[idx] {
            return;
        }
        self.ext.loading[idx] = true;
        let section = if idx == 0 { "mcp" } else { "skills" };
        let page = self.ext.pages[idx] + 1;
        let task = cx.background_executor().spawn(async move {
            let url = format!("https://lobehub.com/{section}?page={page}");
            let result = engine::silent_cmd("curl").args(["-q", "-fsS", "--max-time", "12", "--max-filesize", "6000000", &url]).output().ok().filter(|r| r.status.success())?;
            let html = String::from_utf8(result.stdout).ok()?;
            let prefix = format!("href=\"/{section}/");
            let mut ids = Vec::new();
            for id in html.split(&prefix).skip(1).filter_map(|part| part.split_once('"').map(|p| p.0)) {
                if id.len() > 2 && id.len() < 140 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !ids.iter().any(|s| s == id) {
                    ids.push(id.to_string());
                }
            }
            Some(ids)
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |a, cx| {
                a.ext.loading[idx] = false;
                let before = a.ext.market[idx].len();
                for id in results.unwrap_or_default() {
                    if !a.ext.market[idx].contains(&id) {
                        a.ext.market[idx].push(id);
                    }
                }
                if a.ext.market[idx].len() > before {
                    a.ext.pages[idx] = page;
                    a.ext.status = None;
                } else if a.ext.pages[idx] == 0 {
                    a.ext.status = Some((false, tr("Could not load marketplace items. Try again.")));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn market_card(&self, id: gpui::ElementId, ic: &str, title: String, preview: String, badge: Option<&str>, action: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        div()
            .id(id)
            .w(relative(0.5))
            .p(px(5.))
            .child(
                div()
                    .h_full()
                    .min_h(px(108.))
                    .p(px(14.))
                    .rounded(px(16.))
                    .bg(t.hover)
                    .hover(|s| s.bg(t.selected))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .child(self.ext_badge(ic, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(div().min_w_0().truncate().text_size(px(13.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).child(title))
                                            .children(badge.map(|b| {
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded_full()
                                                    .bg(t.field)
                                                    .text_size(px(10.5))
                                                    .text_color(t.muted)
                                                    .child(tr(b))
                                            })),
                                    )
                                    .child(div().text_size(px(12.)).line_height(px(16.5)).text_color(t.muted).child(preview)),
                            ),
                    )
                    .child(div().flex().items_center().justify_end().child(action)),
            )
            .into_any_element()
    }

    fn market_cards_grid(&self, idx: usize, extra_cards: Vec<AnyElement>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let section = if idx == 0 { "mcp" } else { "skills" };
        let ic = if idx == 0 { "ext-server" } else { "ext-skills" };
        let q = self.ext.search.read(cx).text().trim().to_lowercase();
        let q_slug = q.replace(' ', "-");
        let mut out = vec![self.ext_title("Marketplace", cx)];
        let mut cards = extra_cards;
        for (i, id) in self.ext.market[idx].iter().enumerate().filter(|(_, id)| q.is_empty() || id.to_lowercase().contains(&q_slug) || id.replace('-', " ").to_lowercase().contains(&q)).take(120) {
            let url = format!("https://lobehub.com/{section}/{id}");
            let (title, preview) = format_market_id(id, idx == 0);
            let action = self.ext_text_button(("mkt-open", i), tr("Preview ↗"), true, cx).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element();
            cards.push(self.market_card(SharedString::from(format!("mkt-c-{idx}-{i}")).into(), ic, title, preview, None, action, cx));
        }
        if cards.is_empty() && !self.ext.loading[idx] {
            out.push(div().py(px(12.)).text_size(px(13.)).text_color(t.muted).child(tr(if q.is_empty() { "No items loaded yet" } else { "Nothing matches" })).into_any_element());
        } else {
            out.push(div().mx(px(-5.)).flex().flex_wrap().children(cards).into_any_element());
        }
        let footer_label = if self.ext.loading[idx] {
            "Loading..."
        } else if self.ext.pages[idx] == 0 {
            "Load marketplace"
        } else {
            "Load more"
        };
        out.push(
            div()
                .pt(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .when(self.ext.loading[idx], |d| d.child(crate::ui::spinner(SharedString::from(format!("mkt-spin-{idx}")), 13., t.muted)))
                .child(
                    button(SharedString::from(format!("mkt-more-{idx}")), tr(footer_label), false, cx).on_click(cx.listener(move |this, _, _, cx| {
                        this.load_market(idx, cx);
                    })),
                )
                .into_any_element(),
        );
        out
    }

    fn page_servers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let mut out = vec![self.ext_search_bar(cx), self.ext_title("Configured servers", cx)];
        if self.ext.servers.is_empty() {
            out.push(
                div()
                    .p(px(14.))
                    .rounded(px(14.))
                    .bg(t.hover)
                    .text_size(px(13.))
                    .text_color(t.muted)
                    .child(tr("No MCP servers configured yet"))
                    .into_any_element(),
            );
        } else {
            let mut list = div().flex().flex_col().gap(px(6.));
            for (i, s) in self.ext.servers.iter().enumerate() {
                let (name, flag) = (s.name.clone(), if s.source == "project" { "--project" } else { "--global" });
                let busy = self.ext.busy.as_deref() == Some(s.name.as_str());
                let status_lower = s.status.to_ascii_lowercase();
                let healthy = status_lower.contains("connect") || status_lower.contains("ready") || status_lower.contains("ok") || status_lower.contains("running");
                let dot_color = if healthy { t.good } else if status_lower.contains("err") || status_lower.contains("fail") { t.danger } else { t.faint };
                let scope = if s.source == "project" { tr("Project") } else { tr("Global") };
                let action = if busy {
                    div().text_size(px(12.5)).text_color(t.muted).child(tr("Connecting")).into_any_element()
                } else {
                    self.ext_text_button(("srv-rm", i), tr("Remove"), false, cx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ext_run(name.clone(), vec!["mcp".into(), "remove".into(), flag.into(), name.clone()], "Server removed", cx);
                        }))
                        .into_any_element()
                };
                list = list.child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(14.))
                        .bg(t.hover)
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(self.ext_badge("ext-server", cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(div().text_size(px(13.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).truncate().child(s.name.clone()))
                                        .child(div().px(px(7.)).py(px(1.)).rounded_full().bg(t.field).text_size(px(11.)).text_color(t.muted).child(s.transport.clone())),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().size(px(6.)).rounded_full().bg(dot_color))
                                        .child(div().text_size(px(12.)).text_color(t.muted).truncate().child(format!("{} · {scope}", if s.status.is_empty() { tr("Ready") } else { s.status.clone() }))),
                                ),
                        )
                        .child(action),
                );
            }
            out.push(list.into_any_element());
        }
        out.push(
            div()
                .pt(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(150.)).child(field(&self.ext.name, cx)))
                .child(div().flex_1().child(field(&self.ext.target, cx)))
                .child(button("srv-add", tr("Add"), true, cx).on_click(cx.listener(|this, _, _, cx| {
                    let name = this.ext.name.read(cx).text().trim().to_string();
                    let target = this.ext.target.read(cx).text().trim().to_string();
                    if name.is_empty() || target.is_empty() {
                        return;
                    }
                    let mut args: Vec<String> = vec!["mcp".into(), "add".into(), "--global".into(), name.clone()];
                    if target.starts_with("http://") || target.starts_with("https://") {
                        args.push(target);
                    } else {
                        args.push("--".into());
                        args.extend(target.split_whitespace().map(str::to_string));
                    }
                    this.ext.name.update(cx, |i, cx| i.clear(cx));
                    this.ext.target.update(cx, |i, cx| i.clear(cx));
                    this.ext_run(name, args, "Server added", cx);
                })))
                .into_any_element(),
        );
        out.extend(self.market_cards_grid(0, vec![], cx));
        out
    }

    fn ext_skills(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let q = self.ext.search.read(cx).text().trim().to_lowercase();
        let mut out = vec![self.ext_search_bar(cx), self.ext_title("Installed skills", cx)];
        if self.ext.skills.is_empty() {
            out.push(
                div()
                    .p(px(14.))
                    .rounded(px(14.))
                    .bg(t.hover)
                    .text_size(px(13.))
                    .text_color(t.muted)
                    .child(tr("No skills installed yet"))
                    .into_any_element(),
            );
        } else {
            let mut list = div().flex().flex_col().gap(px(6.));
            for (i, sk) in self.ext.skills.iter().enumerate() {
                let mut desc = sk.description.clone();
                if desc.chars().count() > 110 {
                    desc = desc.chars().take(110).collect::<String>() + "…";
                }
                let (p1, p2) = (sk.path.clone(), sk.path.clone());
                let action = div()
                    .flex()
                    .gap(px(4.))
                    .child(self.ext_text_button(("sk-open", i), tr("Open"), false, cx).on_click(move |_, _, _| open_path(&p1.join("SKILL.md"))))
                    .child(self.ext_text_button(("sk-rm", i), tr("Remove"), false, cx).on_click(cx.listener(move |this, _, _, cx| {
                        this.ext.status = Some(match config::remove_skill(&p2) {
                            Ok(()) => (true, tr("Skill moved to ~/.vouy/trash")),
                            Err(e) => (false, tr(&e)),
                        });
                        this.ext_refresh(cx);
                        cx.notify();
                    })));
                list = list.child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(14.))
                        .bg(t.hover)
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(self.ext_badge("ext-skills", cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_size(px(13.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).truncate().child(sk.name.clone()))
                                .child(div().text_size(px(12.)).text_color(t.muted).truncate().child(desc)),
                        )
                        .child(action),
                );
            }
            out.push(list.into_any_element());
        }
        let mut starter_cards = vec![];
        for (i, (name, detail)) in [
            ("release-review", "Compare the current diff to the changelog, flag migration risks and missing tests."),
            ("trace-a-bug", "Find a minimal reproduction, add a regression test, and apply the smallest fix."),
            ("brief-me", "Summarize supplied documents with decisions, owners, and open questions."),
            ("accessibility-review", "Check keyboard flow, focus order, accessible names, and contrast."),
            ("cost-audit", "Trace model requests and retries to find duplicate context and token waste."),
            ("handover", "Summarize changed files, tests, known risks, and remaining work cleanly."),
        ]
        .into_iter()
        .enumerate()
        {
            if self.ext.skills.iter().any(|sk| sk.path.ends_with(name)) {
                continue;
            }
            if !q.is_empty() && !name.to_lowercase().contains(&q) && !detail.to_lowercase().contains(&q) {
                continue;
            }
            let title = title_case_slug(name);
            let action = self.ext_text_button(("starter", i), tr("Install"), true, cx).on_click(cx.listener(move |this, _, _, cx| {
                let dir = config::skills_dir().join(name);
                let result = std::fs::create_dir_all(config::skills_dir())
                    .and_then(|_| std::fs::create_dir(&dir))
                    .and_then(|_| std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {detail}\n---\n\n{detail}\n")));
                this.ext.status = Some(match result {
                    Ok(()) => (true, tr("Skill installed")),
                    Err(e) => (false, e.to_string()),
                });
                this.ext_refresh(cx);
                cx.notify();
            })).into_any_element();
            starter_cards.push(self.market_card(SharedString::from(format!("starter-c-{i}")).into(), "ext-skills", title, detail.to_string(), Some("Starter"), action, cx));
        }
        out.extend(self.market_cards_grid(1, starter_cards, cx));
        let importing = self.ext.busy.as_deref() == Some("skill-import");
        out.push(
            div()
                .pt(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(field(&self.ext.repo, cx)))
                .child(button("import-skill", tr(if importing { "Importing" } else { "Import" }), true, cx).on_click(cx.listener(|this, _, _, cx| {
                    let url = this.ext.repo.read(cx).text().trim().to_string();
                    if url.is_empty() || this.ext.busy.is_some() {
                        return;
                    }
                    this.ext.busy = Some("skill-import".into());
                    cx.notify();
                    let task = cx.background_executor().spawn(async move { import_skill(&url) });
                    cx.spawn(async move |this, cx| {
                        let res = task.await;
                        let _ = this.update(cx, |app, cx| {
                            app.ext.busy = None;
                            app.ext.status = Some(match res {
                                Ok(name) => {
                                    app.ext.repo.update(cx, |r, cx| r.clear(cx));
                                    (true, crate::tf!("Skill {name} added", name = name))
                                }
                                Err(e) => (false, e),
                            });
                            app.ext_refresh(cx);
                            cx.notify();
                        });
                    })
                    .detach();
                })))
                .into_any_element(),
        );
        out.push(
            div()
                .pt(px(10.))
                .flex()
                .gap(px(8.))
                .child(button("add-skill", tr("Add skill folder"), false, cx).on_click(cx.listener(|_, _, _, cx| {
                    let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(tr("Add skill").into()) });
                    cx.spawn(async move |this, cx| {
                        if let Ok(Ok(Some(paths))) = rx.await
                            && let Some(p) = paths.first().cloned()
                        {
                            let _ = this.update(cx, |app, cx| {
                                app.ext.status = Some(match config::add_skill(&p) {
                                    Ok(_) => (true, tr("Skill added")),
                                    Err(e) => (false, tr(&e)),
                                });
                                app.ext_refresh(cx);
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                })))
                .child(button("open-skills", tr("Open skills folder"), false, cx).on_click(|_, _, _| {
                    let _ = std::fs::create_dir_all(config::skills_dir());
                    config::reveal(&config::skills_dir());
                }))
                .into_any_element(),
        );
        out
    }

    fn rule_row(&self, id: &'static str, label: &str, path: PathBuf, cx: &mut Context<Self>) -> AnyElement {
        let exists = path.is_file();
        let shown = path.display().to_string().replacen(&dirs::home_dir().unwrap_or_default().display().to_string(), "~", 1);
        let p = path.clone();
        let action = self
            .ext_text_button(id, tr(if exists { "Open" } else { "Create" }), true, cx)
            .on_click(move |_, _, _| {
                if !p.is_file() {
                    if let Some(parent) = p.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let starter = if p.extension().is_some_and(|e| e == "json") { "{\n  \"hooks\": {}\n}\n" } else { "# Rules\n\n- \n" };
                    let _ = std::fs::write(&p, starter);
                }
                open_path(&p);
            })
            .into_any_element();
        self.ext_row(div().into_any_element(), tr(label), Some(shown), action, true, cx).into_any_element()
    }

    fn page_agents(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let mut out = vec![self.ext_title("Subagents", cx)];
        let agents = agent_list();
        if agents.is_empty() {
            out.push(div().py(px(10.)).text_size(px(13.)).text_color(t.muted).child(tr("No subagents yet")).into_any_element());
        }
        for (i, (name, desc, path)) in agents.into_iter().enumerate() {
            let p = path.clone();
            let action = self.ext_text_button(("ag-open", i), tr("Open"), false, cx).on_click(move |_, _, _| open_path(&p.join("profile.json"))).into_any_element();
            out.push(self.ext_row(div().into_any_element(), name, Some(desc), action, true, cx).into_any_element());
        }
        out.push(
            div()
                .pt(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(240.)).child(field(&self.ext.agent_name, cx)))
                .child(button("ag-new", tr("New subagent"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                    let name = slug(this.ext.agent_name.read(cx).text());
                    if name.is_empty() {
                        return;
                    }
                    let dir = agents_dir().join(&name);
                    this.ext.status = Some(if dir.exists() {
                        (false, tr("Name already in use"))
                    } else {
                        let ok = std::fs::create_dir_all(&dir).is_ok()
                            && std::fs::write(dir.join("profile.json"), "{\n  \"description\": \"Describe what this agent is for\"\n}\n").is_ok()
                            && std::fs::write(dir.join("prompt.md"), "You are a focused assistant.\n").is_ok();
                        if ok {
                            this.ext.agent_name.update(cx, |i, cx| i.clear(cx));
                            open_path(&dir.join("prompt.md"));
                            (true, tr("Subagent created"))
                        } else {
                            (false, tr("Could not complete that"))
                        }
                    });
                    cx.notify();
                })))
                .into_any_element(),
        );
        out.push(self.ext_title("Rules", cx));
        out.push(self.rule_row("rule-global", "Global rules", config::dir().join("AGENTS.md"), cx));
        out.push(self.rule_row("rule-project", "Project rules", PathBuf::from(&self.cwd).join("AGENTS.md"), cx));
        out
    }

    fn page_plugins(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let note = |s: String| div().py(px(10.)).text_size(px(13.)).text_color(t.muted).child(s).into_any_element();
        let mut out = vec![];
        let list = match &self.ext.hooks {
            None => return vec![div().py(px(16.)).child(crate::ui::spinner("hooks-spin", 14., t.muted)).into_any_element()],
            Some(Err(e)) => return vec![note(e.clone())],
            Some(Ok(l)) => l.clone(),
        };
        out.push(div().pb(px(6.)).text_size(px(13.)).text_color(t.muted).child(tr("Hooks run your own commands when the agent reaches a step, like before a tool runs. The vouy CLI uses the same hooks.")).into_any_element());
        if !list.enabled {
            let action = self.ext_text_button("hooks-on", tr("Turn on"), true, cx).on_click(cx.listener(|this, _, _, cx| this.hooks_do(crate::hooks::turn_on, cx))).into_any_element();
            out.push(self.ext_row(div().into_any_element(), tr("Hooks are off"), Some(tr("No hook runs until you turn them on.")), action, true, cx).into_any_element());
        }
        if list.hooks.iter().any(|h| h.status == "waiting" || h.status == "changed") {
            let action = self.ext_text_button("hooks-trust", tr("Trust"), true, cx).on_click(cx.listener(|this, _, _, cx| this.hooks_do(crate::hooks::trust, cx))).into_any_element();
            out.push(self.ext_row(div().into_any_element(), tr("Some hooks wait for your trust"), Some(tr("Trust them only if you know what their commands do.")), action, true, cx).into_any_element());
        }
        out.push(self.ext_title("Hooks", cx));
        if list.hooks.is_empty() {
            out.push(note(tr("No hooks yet")));
        }
        for (i, h) in list.hooks.iter().enumerate() {
            let on = h.status != "disabled";
            let id = h.id.clone();
            let state = match h.status.as_str() {
                "trusted" => tr("Runs"),
                "waiting" => tr("Waits for trust"),
                "changed" => tr("Changed, trust it again"),
                _ => tr("Off"),
            };
            let title = if h.matcher.is_empty() { h.event.clone() } else { format!("{} · {}", h.event, h.matcher) };
            let action = div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().text_size(px(12.)).text_color(t.faint).child(state))
                .child(crate::ui::toggle(("hook", i), on, cx).on_click(cx.listener(move |this, _, _, cx| {
                    let id = id.clone();
                    this.hooks_do(move |cwd| crate::hooks::set_enabled(cwd, &id, !on), cx);
                })))
                .into_any_element();
            out.push(self.ext_row(div().into_any_element(), title, Some(h.command.clone()), action, true, cx).into_any_element());
        }
        for p in list.problems {
            out.push(div().py(px(4.)).text_size(px(12.5)).text_color(t.danger).child(p).into_any_element());
        }
        out.push(self.ext_title("Hook files", cx));
        out.push(self.rule_row("hooks-global", "Your hooks", config::dir().join("hooks.json"), cx));
        out.push(self.rule_row("hooks-project", "This project's hooks", PathBuf::from(&self.cwd).join(".vouy/hooks.json"), cx));
        out
    }

    pub fn render_extensions(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let tab = self.ext.tab;
        let body = match tab {
            Tab::Connectors => self.page_connectors(cx),
            Tab::Servers => self.page_servers(cx),
            Tab::Skills => self.ext_skills(cx),
            Tab::Agents => self.page_agents(cx),
            Tab::Plugins => self.page_plugins(cx),
        };
        let heading = match tab {
            Tab::Connectors => "Connectors",
            Tab::Servers => "MCP servers",
            Tab::Skills => "Skills",
            Tab::Agents => "Subagents and rules",
            Tab::Plugins => "Plugins",
        };
        let status = self.ext.status.clone();
        let content = crate::ui::appear(SharedString::from(format!("ext-{tab:?}")), div().flex().flex_col().children(body), 6.);
        div()
            .id("extensions")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.ext.scroll)
            .on_scroll_wheel(cx.listener(move |this, _, _, cx| {
                let idx = match this.ext.tab {
                    Tab::Servers => Some(0),
                    Tab::Skills => Some(1),
                    _ => None,
                };
                if let Some(i) = idx && !this.ext.loading[i] && this.ext.pages[i] > 0 {
                    let max_y = this.ext.scroll.max_offset().y;
                    let cur_y = -this.ext.scroll.offset().y;
                    if max_y > px(0.) && cur_y >= max_y - px(240.) {
                        this.load_market(i, cx);
                    }
                }
            }))
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .px(px(32.))
                    .pt(px(24.))
                    .pb(px(48.))
                    .flex()
                    .flex_col()
                    .child(div().pb(px(16.)).text_size(px(24.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(t.text).child(tr(heading)))
                    .children(status.map(|(ok, msg)| div().pb(px(10.)).text_size(px(12.5)).text_color(if ok { t.soft } else { t.danger }).child(msg)))
                    .child(content),
            )
            .into_any_element()
    }
}

fn import_skill(input: &str) -> Result<String, String> {
    let mut url = input.trim().trim_end_matches('/').to_string();
    if !url.contains("://") && !url.starts_with("git@") {
        url = format!("https://{url}");
    }
    if !(url.starts_with("https://") || url.starts_with("git@")) {
        return Err(tr("Use an https or git address"));
    }
    let name: String = url.rsplit('/').next().unwrap_or("skill").trim_end_matches(".git").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if name.is_empty() {
        return Err(tr("Use an https or git address"));
    }
    let dir = config::skills_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(&name);
    if dest.exists() {
        return Err(crate::tf!("A skill named {name} is already installed", name = name));
    }
    let out = crate::engine::silent_cmd("git").args(["clone", "--depth", "1", "--quiet", &url]).arg(&dest).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = std::fs::remove_dir_all(&dest);
        let err = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or_default().to_string();
        return Err(if err.is_empty() { tr("Could not download the skill") } else { err });
    }
    let _ = std::fs::remove_dir_all(dest.join(".git"));
    if !dest.join("SKILL.md").is_file() {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(tr("That repository has no SKILL.md at its top level"));
    }
    Ok(name)
}

fn title_case_slug(s: &str) -> String {
    s.split(['-', '_', '.'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(first) => first.to_uppercase().collect::<String>() + ch.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_market_id(id: &str, is_mcp: bool) -> (String, String) {
    let raw = id.trim_matches('/');
    let (owner, slug) = match raw.split_once('-') {
        Some((a, b)) if !a.is_empty() && !b.is_empty() && a.len() <= 18 => (Some(a), b),
        _ => (None, raw),
    };
    let title = title_case_slug(raw);
    let preview = match (owner, is_mcp) {
        (Some(o), true) => format!("MCP server · {}", o),
        (None, true) => format!("MCP server · {}", slug),
        (Some(o), false) => format!("Skill playbook · {}", o),
        (None, false) => format!("Skill playbook · {}", slug),
    };
    (title, preview)
}

pub fn configured_server_names(app: &VouyApp) -> Vec<String> {
    app.ext.servers.iter().map(|s| s.name.clone()).collect()
}
