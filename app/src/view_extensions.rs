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
    market: [Vec<String>;2],
    pages: [usize;2],
    loading: [bool;2],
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
        let search = cx.new(|cx| TextInput::new("Search loaded extensions", cx).translated());
        let name = cx.new(|cx| TextInput::new("Name", cx).translated());
        let target = cx.new(|cx| TextInput::new("URL or command", cx).translated());
        let agent_name = cx.new(|cx| TextInput::new("Agent name", cx).translated());
        let repo = cx.new(|cx| TextInput::new("Git address of a skill, like github.com/user/skill", cx).translated());
        let subs = [&search, &name, &target, &agent_name, &repo].iter().map(|e| cx.subscribe(*e, |_, _, _: &InputEvent, cx| cx.notify())).collect();
        (Self { market: Default::default(), pages: [0;2], loading:[false;2], open: false, tab: Tab::Connectors, search, name, target, agent_name, repo, servers: vec![], skills: vec![], busy: None, status: None, hooks: None }, subs)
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

    fn marketplace(&self, idx:usize, cx:&mut Context<Self>)->Vec<AnyElement>{
        let t=*Theme::get(cx);
        let section=if idx==0 {"mcp"}else{"skills"};
        let q=self.ext.search.read(cx).text().trim().to_lowercase();
        let mut out=vec![self.ext_title("LobeHub marketplace",cx)];
        let label=if self.ext.loading[idx] {"Loading…"}else if self.ext.pages[idx]==0 {"Browse"}else{"Load more"};
        out.push(div().flex().items_center().gap(px(10.)).child(div().flex_1().child(field(&self.ext.search,cx)))
            .child(button("browse-lobe",tr(label),false,cx).on_click(cx.listener(move |this,_,_,cx|{
                if this.ext.loading[idx]{return}
                this.ext.loading[idx]=true;
                let page=this.ext.pages[idx]+1;
                let task=cx.background_executor().spawn(async move {
                    let url=format!("https://lobehub.com/{section}?page={page}");
                    let result=engine::silent_cmd("curl").args(["-q","-fsS","--max-time","12","--max-filesize","6000000",&url]).output().ok().filter(|r|r.status.success())?;
                    let html=String::from_utf8(result.stdout).ok()?;
                    let prefix=format!("href=\"/{section}/");
                    let mut ids=Vec::new();
                    for id in html.split(&prefix).skip(1).filter_map(|part|part.split_once('"').map(|p|p.0)){
                        if id.len()>2 && id.len()<140 && id.bytes().all(|b|b.is_ascii_alphanumeric()||b"-_.".contains(&b)) && !ids.iter().any(|s|s==id) {ids.push(id.to_string())}
                    }
                    Some(ids)
                });
                cx.spawn(async move |this,cx|{
                    let results=task.await;
                    let _=this.update(cx,|a,cx|{
                        a.ext.loading[idx]=false;
                        let before=a.ext.market[idx].len();
                        for id in results.unwrap_or_default(){
                            if !a.ext.market[idx].contains(&id){a.ext.market[idx].push(id)}
                        }
                        if a.ext.market[idx].len()==before {a.ext.status=Some((false,tr("No new results. Check LobeHub or retry.")))}
                        else {a.ext.pages[idx]=page;a.ext.status=None;}
                        cx.notify();
                    });
                }).detach();
                cx.notify();
            }))).into_any_element());
        for (i,id) in self.ext.market[idx].iter().enumerate().filter(|(_,id)|id.contains(&q.replace(' ',"-"))).take(80){
            let url=format!("https://lobehub.com/{section}/{id}");
            let action=self.ext_text_button(("lobe",i),tr("Review ↗"),false,cx).on_click(move |_,_,cx|cx.open_url(&url)).into_any_element();
            out.push(self.ext_row(icon("plus",14.,t.muted).into_any_element(),id.replace('-', " "),None,action,false,cx).into_any_element());
        }
        out.push(self.ext_title(if idx==0 {"Configured servers"}else{"Installed skills"},cx));
        out
    }

    fn page_servers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let mut out = vec![];
        out.extend(self.marketplace(0,cx));
        if self.ext.servers.is_empty() {
            out.push(div().py(px(10.)).text_size(px(13.)).text_color(t.muted).child(tr("No MCP servers yet")).into_any_element());
        }
        for (i, s) in self.ext.servers.iter().enumerate() {
            let (name, flag) = (s.name.clone(), if s.source == "project" { "--project" } else { "--global" });
            let busy = self.ext.busy.as_deref() == Some(s.name.as_str());
            let action = if busy {
                div().text_size(px(12.5)).text_color(t.muted).child(tr("Connecting")).into_any_element()
            } else {
                self.ext_text_button(("srv-rm", i), tr("Remove"), false, cx)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ext_run(name.clone(), vec!["mcp".into(), "remove".into(), flag.into(), name.clone()], "Server removed", cx);
                    }))
                    .into_any_element()
            };
            out.push(self.ext_row(div().into_any_element(), s.name.clone(), Some(format!("{} · {}", s.transport, s.status)), action, true, cx).into_any_element());
        }
        out.push(div().h(px(16.)).into_any_element());
        out.push(
            div()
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
        out
    }

    fn ext_skills(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let mut out = vec![];
        out.push(self.ext_title("Vouy starter skills",cx));
        for (i,(name,detail)) in [
            ("release-review","Compare the current diff to the changelog. Identify migrations, compatibility risks and missing tests. Report findings by file and line without publishing."),
            ("trace-a-bug","Find a minimal reproduction, trace inputs through the failing path and add a focused regression test. Verify the test fails before applying the smallest fix."),
            ("brief-me","Read the supplied documents. Summarize decisions, owners and open questions. Cite the source for each claim and flag contradictions."),
            ("accessibility-review","Check keyboard navigation, focus order, accessible names, contrast and reduced motion. Separate verified failures from untested cases."),
            ("cost-audit","Trace model requests and retries. Separate cached tokens, fresh input and output. Estimate costs only from known rates and identify duplicate context."),
            ("handover","Summarize changed files, tests, known risks and remaining work. Exclude credentials and private paths. Do not modify files."),
        ].into_iter().enumerate() {
            if self.ext.skills.iter().any(|sk|sk.path.ends_with(name)){continue}
            let action=self.ext_text_button(("starter",i),tr("Install"),true,cx).on_click(cx.listener(move |this,_,_,cx|{
                let dir=config::skills_dir().join(name);
                let result=std::fs::create_dir_all(config::skills_dir()).and_then(|_|std::fs::create_dir(&dir))
                    .and_then(|_|std::fs::write(dir.join("SKILL.md"),format!("---\nname: {name}\ndescription: {detail}\n---\n\n{detail}\n")));
                this.ext.status=Some(match result{Ok(())=>(true,tr("Skill installed")),Err(e)=>(false,e.to_string())});
                this.ext_refresh(cx);
                cx.notify();
            })).into_any_element();
            out.push(self.ext_row(icon("plus",15.,t.soft).into_any_element(),name.into(),Some(detail.into()),action,true,cx).into_any_element());
        }
        out.extend(self.marketplace(1,cx));
        if self.ext.skills.is_empty() {
            out.push(div().py(px(10.)).text_size(px(13.)).text_color(t.muted).child(tr("No skills installed yet")).into_any_element());
        }
        for (i, sk) in self.ext.skills.iter().enumerate() {
            let mut desc = sk.description.clone();
            if desc.chars().count() > 110 {
                desc = desc.chars().take(110).collect::<String>() + "…";
            }
            let (p1, p2) = (sk.path.clone(), sk.path.clone());
            let action = div()
                .flex()
                .child(self.ext_text_button(("sk-open", i), tr("Open"), false, cx).on_click(move |_, _, _| open_path(&p1.join("SKILL.md"))))
                .child(self.ext_text_button(("sk-rm", i), tr("Remove"), false, cx).on_click(cx.listener(move |this, _, _, cx| {
                    this.ext.status = Some(match config::remove_skill(&p2) {
                        Ok(()) => (true, tr("Skill moved to ~/.vouy/trash")),
                        Err(e) => (false, tr(&e)),
                    });
                    this.ext_refresh(cx);
                    cx.notify();
                })))
                .into_any_element();
            out.push(self.ext_row(div().into_any_element(), sk.name.clone(), Some(desc), action, true, cx).into_any_element());
        }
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

pub fn configured_server_names(app: &VouyApp) -> Vec<String> {
    app.ext.servers.iter().map(|s| s.name.clone()).collect()
}
