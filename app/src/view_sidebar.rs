use gpui::{Context, Focusable, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*, px};

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::theme::Theme;
use crate::threads;
use crate::ui::{icon, icon_button, spinner};
use crate::view_settings::Section;

struct FadingRow(gpui::Stateful<gpui::Div>);


impl gpui::Element for FadingRow {
    type RequestLayoutState = <gpui::Stateful<gpui::Div> as gpui::Element>::RequestLayoutState;
    type PrepaintState = <gpui::Stateful<gpui::Div> as gpui::Element>::PrepaintState;

    fn id(&self) -> Option<gpui::ElementId> {
        gpui::Element::id(&self.0)
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.0.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        self.0.prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        let distance = f32::from(window.content_mask().bounds.bottom() - bounds.center().y);
        let t = (distance / 44.).clamp(0., 1.);
        self.0.style().opacity = Some(t * t * (3. - 2. * t));
        self.0
            .paint(id, inspector, bounds, layout, state, window, cx);
    }
}

struct ThreadTitleTooltip(String);

impl gpui::Render for ThreadTitleTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::theme::sidebar_palette(cx);
        div().max_w(px(360.)).px(px(10.)).py(px(6.)).rounded(px(7.)).bg(t.menu)
            .text_size(px(13.)).text_color(t.text).child(self.0.clone())
    }
}

/// The filled version of an icon, for the page that is open. Icons are outlines otherwise.
fn active_icon(name: &str) -> String {
    let filled = format!("{name}-active");
    if crate::assets::Assets::get(&format!("icons/{filled}.svg")).is_some() { filled } else { name.to_string() }
}

impl VouyApp {
    pub(crate) fn nav_row(&self, id: &'static str, ic: &'static str, label: String, key: Option<&'static str>, active: bool, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let t = crate::theme::sidebar_palette(cx);
        let group = SharedString::from(format!("nav-{id}"));
        div()
            .id(id)
            .group(group.clone())
            .h(px(30.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(9.))
            .cursor_pointer()
            .when(active, |d| d.bg(t.selected))
            .when(!active, |d| d.hover(|s| s.bg(t.hover)))
            .child(icon(&if active { active_icon(ic) } else { ic.to_string() }, if ic == "settings" { 21. } else { 18. }, if active { t.text } else { t.soft }).group_hover(group.clone(), |s| s.text_color(t.text)))
            .child(div().flex_1().text_size(px(13.)).text_color(if active { t.text } else { t.soft }).child(label))
            .children(key.map(|k| div().text_size(px(11.5)).text_color(t.faint).invisible().group_hover(group, |s| s.visible()).child(k)))
    }

    fn render_threads(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let t = crate::theme::sidebar_palette(cx);
        let query = if self.searching { self.search.read(cx).text().to_lowercase() } else { String::new() };
        let mut list = div().flex().flex_col().px(px(8.)).pb(px(16.));
        for p in &self.projects {
            let content = if query.len() >= 3 && self.content_hits.0 == query.trim() { Some(&self.content_hits.1) } else { None };
            let mut matches: Vec<&threads::Thread> = p
                .threads
                .iter()
                .filter(|th| if query.is_empty() {
                    self.show_archived == self.archived.contains(&th.id)
                } else {
                    th.title.to_lowercase().contains(&query)
                        || content.is_some_and(|c| c.contains(&th.id))
                        || th.children.iter().any(|ch| {
                            ch.title.to_lowercase().contains(&query)
                                || ch.agent_name.as_deref().is_some_and(|n| n.to_lowercase().contains(&query))
                                || content.is_some_and(|c| c.contains(&ch.id))
                        })
                })
                .collect();
            if !self.show_archived {
                matches.sort_by_key(|th| !self.pinned_threads.contains(&th.id));
            }
            if !query.is_empty() && matches.is_empty() {
                continue;
            }
            let norm = threads::norm_path(&p.path);
            let open = !query.is_empty() || !self.collapsed.contains(&norm);
            let group = SharedString::from(format!("proj-{}", p.path));
            let context_path = p.path.clone();
            let (path, path2) = (p.path.clone(), p.path.clone());
            list = list.child(FadingRow(
                div()
                    .id(SharedString::from(format!("p-{}", p.path)))
                    .group(group.clone())
                    .h(px(30.))
                    .px(px(8.))
                    .mt(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .child({
                        let (ic, color) = crate::config::project_style(&p.path);
                        let c = if color == 0 { t.muted } else { gpui::rgb(color).into() };
                        let name = ic.unwrap_or_else(|| if open { "folder-open".into() } else { "folder".into() });
                        icon(&name, 18., c)
                    })
                    .child(div().flex_1().truncate().text_size(px(13.)).text_color(t.soft).child(p.name.clone()))
                    .child({
                        let path3 = p.path.clone();
                        let style_open = self.menu.as_deref() == Some(format!("style:{}", p.path).as_str());
                        div()
                            .relative()
                            .child(
                                icon_button(SharedString::from(format!("ps-{}", p.path)), "more", 15.5, cx, cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let key = format!("style:{path3}");
                                    this.menu_pos = None;
                                    this.menu = if this.menu.as_deref() == Some(key.as_str()) { None } else { Some(key) };
                                    cx.notify();
                                }))
                                .size(px(22.))
                                .rounded(px(7.))
                                .when(!style_open, |d| d.invisible().group_hover(group.clone(), |s| s.visible())),
                            )
                            .children(style_open.then(|| self.project_style_menu(&p.path, window, cx)))
                    })
                    .child(
                        icon_button(SharedString::from(format!("pn-{}", p.path)), "plus", 15.5, cx, cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.new_thread_in(path2.clone(), cx);
                        }))
                        .size(px(22.))
                        .rounded(px(7.))
                        .invisible()
                        .group_hover(group, |s| s.visible()),
                    )
                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(format!("style:{context_path}"));
                        this.menu_pos = Some(e.position);
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let key = threads::norm_path(&path);
                        if !this.collapsed.remove(&key) {
                            this.collapsed.insert(key);
                        }
                        this.persist_collapsed_projects();
                        cx.notify();
                    })),
            ));
            if !open {
                continue;
            }
            let limit = if !query.is_empty() || self.expanded.contains(&p.path) { usize::MAX } else { 5 };
            for th in matches.iter().take(limit) {
                let sel = !self.settings_open && !self.attention_open && !self.tides.open && !self.crew.open && !self.glide.open && self.active.as_deref() == Some(th.id.as_str());
                let running = self.sessions.get(&th.id).is_some_and(|s| s.running);
                let thread = (*th).clone();
                let title = th.title.clone();
                let hover_id = th.id.clone();
                let context_id = th.id.clone();
                let is_archived = self.archived.contains(&th.id);
                let is_pinned = !is_archived && self.pinned_threads.contains(&th.id);
                let ctx_open = self.menu.as_deref() == Some(format!("thread:{}", th.id).as_str());
                let confirm = self.menu.as_deref() == Some(format!("del:{}", th.id).as_str());
                let show_actions = confirm || self.hover_thread.as_deref() == Some(th.id.as_str());
                let has_children = !th.children.is_empty();
                let subthreads_open = !query.is_empty() || !self.collapsed_subthreads.contains(&th.id);
                let child_count = th.children.len();
                list = list.child(FadingRow(
                    div()
                        .id(SharedString::from(format!("t-{}", th.id)))
                        .h(px(30.))
                        .pl(px(33.))
                        .pr(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .when(sel, |d| d.bg(t.selected))
                        .when(!sel, |d| d.hover(|s| s.bg(t.hover)))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && this.hover_thread.as_ref() != Some(&hover_id) {
                                this.hover_thread = Some(hover_id.clone());
                                cx.notify();
                            } else if !*hovered && this.hover_thread.as_ref() == Some(&hover_id) {
                                this.hover_thread = None;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.menu = Some(format!("thread:{context_id}"));
                            this.menu_pos = Some(e.position);
                            cx.notify();
                        }))
                        .tooltip(move |_, cx| cx.new(|_| ThreadTitleTooltip(title.clone())).into())
                        .when(is_pinned, |d| d.child(icon("pin", 11.5, if sel { t.soft } else { t.faint })))
                        .children(crate::worktrees::at(&th.workspace).map(|w| icon("branch", 12., if w.merged { t.good } else if sel { t.soft } else { t.faint }).flex_none()))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(if sel { t.text } else { t.muted }).child(th.title.clone()))
                        .children(ctx_open.then(|| self.thread_context_menu(&th.id, is_archived, is_pinned, window, cx)))
                        .when(has_children, |d| {
                            let toggle_id = th.id.clone();
                            d.child(
                                div()
                                    .id(SharedString::from(format!("ts-{}", th.id)))
                                    .h(px(20.))
                                    .px(px(4.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .font_family("Geist")
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(t.faint)
                                    .hover(|s| s.bg(t.hover).text_color(t.text))
                                    .child(if subthreads_open { format!("⌄ {child_count}") } else { format!("› {child_count}") })
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if !this.collapsed_subthreads.remove(&toggle_id) {
                                            this.collapsed_subthreads.insert(toggle_id.clone());
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(show_actions, |d| d
                            .when(!is_archived, |d| d.child({
                                let id = th.id.clone();
                                div()
                                    .id(SharedString::from(format!("tf-{}", th.id)))
                                    .h(px(20.))
                                    .px(px(4.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover))
                                    .child(icon("fork", 14.5, t.faint))
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.fork_thread(id.clone(), cx);
                                    }))
                            }))
                            .child({
                                let id = th.id.clone();
                                div()
                                    .id(SharedString::from(format!("ta-{}", th.id)))
                                    .h(px(20.))
                                    .px(px(4.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover))
                                    .child(icon("archive", 14.5, t.faint))
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_archive(id.clone(), cx);
                                    }))
                            })
                            .child({
                                let id = th.id.clone();
                                div()
                                    .id(SharedString::from(format!("td-{}", th.id)))
                                    .h(px(22.))
                                    .px(px(if confirm { 7. } else { 5. }))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .when(confirm, |d| d.bg(t.danger.opacity(0.14)).hover(|s| s.bg(t.danger.opacity(0.22))))
                                    .when(!confirm, |d| d.hover(|s| s.bg(t.danger.opacity(0.12))))
                                    .when(!confirm, |d| d.child(icon("trash", 14.5, t.soft)))
                                    .when(confirm, |d| d.child(div().text_size(px(11.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.danger).child(tr("Delete?"))))
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let key = format!("del:{id}");
                                        if this.menu.as_deref() == Some(key.as_str()) {
                                            this.delete_thread(id.clone(), cx);
                                        } else {
                                            this.menu = Some(key);
                                            cx.notify();
                                        }
                                    }))
                            })
                        )
                        .child(if running {
                            spinner(SharedString::from(format!("sp-{}", th.id)), 13., t.muted).into_any_element()
                        } else if self.unseen.contains(&th.id) {
                            div().size(px(7.)).mr(px(4.)).rounded_full().bg(t.text).into_any_element()
                        } else {
                            div().text_size(px(11.5)).text_color(t.faint).child(threads::ago(th.updated)).into_any_element()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.open(&thread, cx))),
                ));
                if has_children && subthreads_open {
                    for ch in &th.children {
                        let child_sel = !self.settings_open
                            && !self.attention_open
                            && !self.tides.open
                            && !self.crew.open
                            && !self.glide.open
                            && self.active.as_deref() == Some(ch.id.as_str());
                        let child_running = self.sessions.get(&ch.id).is_some_and(|s| s.running);
                        let child_thread = ch.clone();
                        let child_label = match ch.agent_name.as_deref().filter(|n| !n.is_empty()) {
                            Some(agent) if !ch.title.is_empty() && !ch.title.eq_ignore_ascii_case(agent) => {
                                format!("{agent} · {}", ch.title)
                            }
                            Some(agent) => agent.to_string(),
                            None => ch.title.clone(),
                        };
                        let child_tip = child_label.clone();
                        list = list.child(FadingRow(
                            div()
                                .id(SharedString::from(format!("st-{}", ch.id)))
                                .h(px(26.))
                                .pl(px(36.))
                                .pr(px(10.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .when(child_sel, |d| d.bg(t.selected))
                                .when(!child_sel, |d| d.hover(|s| s.bg(t.hover)))
                                .tooltip(move |_, cx| cx.new(|_| ThreadTitleTooltip(child_tip.clone())).into())
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.5))
                                        .text_color(if child_sel { t.soft } else { t.faint })
                                        .child("↳"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(if child_sel { t.text } else { t.muted })
                                        .child(child_label),
                                )
                                .when(child_running, |d| {
                                    d.child(spinner(SharedString::from(format!("sp-{}", ch.id)), 11.5, t.muted))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| this.open(&child_thread, cx))),
                        ));
                    }
                }
            }
            if matches.len() > limit {
                let path = p.path.clone();
                list = list.child(FadingRow(
                    div()
                        .id(SharedString::from(format!("more-{}", p.path)))
                        .h(px(28.))
                        .pl(px(33.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(t.faint)
                        .hover(|s| s.text_color(t.soft))
                        .child(tr("Show more"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.expanded.insert(path.clone());
                            cx.notify();
                        })),
                ));
            }
        }
        if query.is_empty() && (!self.archived.is_empty() || self.show_archived) {
            let n = self.archived.len();
            let showing = self.show_archived;
            list = list.child(FadingRow(
                div()
                    .id("show-archived")
                    .mt(px(10.))
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(t.faint)
                    .hover(|s| s.bg(t.hover).text_color(t.soft))
                    .child(icon("archive", 14.5, t.faint))
                    .child(if showing { tr("Back to tasks") } else { crate::tf!("Archived ({n})", n = n) })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_archived = !this.show_archived;
                        cx.notify();
                    })),
            ));
        }
        list
    }

    fn render_settings_nav(&self, cx: &mut Context<Self>) -> gpui::Div {
        use crate::view_extensions::Tab;
        let t = crate::theme::sidebar_palette(cx);
        let section = self.prefs.section;
        let ext = self.ext.open;
        let tab = self.ext.tab;
        let q = self.prefs.search.read(cx).text().trim().to_ascii_lowercase();
        let matches = |label: &str| q.is_empty() || label.to_ascii_lowercase().contains(&q) || tr(label).to_ascii_lowercase().contains(&q);
        let title = |label: &str| div().pt(px(14.)).pb(px(4.)).px(px(10.)).text_size(px(11.5)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.faint).child(tr(label));
        let on = |s: Section| !ext && section == s;
        let mut nav = div().flex().flex_col().gap(px(2.)).px(px(8.)).pt(px(4.));
        nav = nav.child(
            div()
                .id("s-back-app")
                .h(px(32.))
                .px(px(10.))
                .mb(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(9.))
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(t.soft)
                .hover(|s| s.bg(t.hover).text_color(t.text))
                .child(icon("arrow-left", 14., t.muted))
                .child(tr("Back to app"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_open = false;
                    this.ext.open = false;
                    cx.notify();
                })),
        );
        nav = nav.child(
            div()
                .h(px(34.))
                .mx(px(2.))
                .mb(px(10.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded_full()
                .bg(t.field)
                .child(icon("search", 13., t.faint))
                .child(div().flex_1().min_w_0().child(self.prefs.search.clone())),
        );
        let prefs_items = [
            (Section::General, "s-general", "s-general", "General"),
            (Section::Appearance, "s-appearance", "s-appearance", "Appearance"),
            (Section::Memory, "s-memory", "mem-leaf", "Memory"),
            (Section::Extras, "s-extras", "puzzle", "Extras"),
            (Section::Pet, "s-pet", "pet", "Pet"),
            (Section::Import, "s-import", "import-stack", "Import"),
            (Section::Shortcuts, "s-shortcuts", "s-shortcuts", "Shortcuts"),
        ];
        if prefs_items.iter().any(|(_, _, _, l)| matches(l)) {
            nav = nav.child(title("Preferences"));
            for (sec, id, ic, label) in prefs_items {
                if matches(label) {
                    nav = nav.child(self.nav_row(id, ic, tr(label), None, on(sec), cx).on_click(cx.listener(move |this, _, _, cx| this.show_settings(sec, cx))));
                }
            }
        }
        let intel_items = [
            (Section::Providers, "s-providers", "s-providers", "Providers", None),
            (Section::Runtime, "s-runtime", "run-node", "Agent & Runtime", Some("Beta")),
            (Section::Usage, "s-usage", "s-usage", "Usage", None),
        ];
        if intel_items.iter().any(|(_, _, _, l, _)| matches(l)) {
            nav = nav.child(title("Intelligence"));
            for (sec, id, ic, label, badge) in intel_items {
                if matches(label) {
                    let row = self.nav_row(id, ic, tr(label), badge, on(sec), cx).on_click(cx.listener(move |this, _, _, cx| this.show_settings(sec, cx)));
                    nav = nav.child(row);
                }
            }
        }
        let ext_items = [
            (Tab::Connectors, "s-ext-c", "ext-join", "Connectors"),
            (Tab::Servers, "s-ext-m", "ext-server", "MCP servers"),
            (Tab::Skills, "s-ext-s", "ext-skills", "Skills"),
            (Tab::Agents, "s-ext-a", "ext-agents", "Subagents and rules"),
            (Tab::Plugins, "s-ext-p", "ext-addons", "Plugins"),
        ];
        if ext_items.iter().any(|(_, _, _, l)| matches(l)) {
            nav = nav.child(title("Extensions"));
            for (tb, id, ic, label) in ext_items {
                if matches(label) {
                    nav = nav.child(self.nav_row(id, ic, tr(label), None, ext && tab == tb, cx).on_click(cx.listener(move |this, _, _, cx| this.show_extensions(tb, cx))));
                }
            }
        }
        if matches("About") {
            nav = nav.child(div().h(px(8.))).child(self.nav_row("s-about", "s-about", tr("About"), None, on(Section::About), cx).on_click(cx.listener(|this, _, _, cx| this.show_settings(Section::About, cx))));
        }
        nav
    }

    pub fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::theme::sidebar_palette(cx);
        let body = if self.settings_open {
            div().flex_1().child(self.render_settings_nav(cx)).into_any_element()
        } else if self.crew.open {
            div().flex_1().min_h_0().flex().flex_col().child(self.render_crew_sidebar(cx)).into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(8.))
                        .child(self.nav_row("new", "compose", tr("New task"), None, false, cx).on_click(cx.listener(|this, _, _, cx| this.new_thread(cx))))
                        .child(if self.searching {
                            div()
                                .h(px(34.))
                                .my(px(2.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .rounded_full()
                                .bg(t.field)
                                .child(icon("search", 14., t.faint))
                                .child(div().flex_1().min_w_0().text_size(px(13.)).child(self.search.clone()))
                                .child(icon_button("search-close", "close", 13., cx, cx.listener(|this, _, _, cx| {
                                    this.searching = false;
                                    this.search.update(cx, |s, cx| s.clear(cx));
                                    cx.notify();
                                })).size(px(20.)).rounded_full())
                                .into_any_element()
                        } else {
                            self.nav_row("search", "search", tr("Search"), None, false, cx)
                                .on_click(cx.listener(|this, _, window, cx| this.start_search(window, cx)))
                                .into_any_element()
                        })
                        .child(self.nav_row("attention", "list", tr("My Attention"), None, self.attention_open, cx).on_click(cx.listener(|this, _, _, cx| this.show_attention(cx))))
                        .child(self.nav_row("tides", "tides", tr("Tides"), None, self.tides.open, cx).on_click(cx.listener(|this, _, _, cx| {
                            this.attention_open = false;
                            this.show_tides(cx);
                        })))
                        .when(crate::config::crew_beta_enabled(), |d| {
                            d.child(self.nav_row("crew", "crew", tr("Crew"), None, self.crew.open, cx).on_click(cx.listener(|this, _, _, cx| {
                                this.attention_open = false;
                                this.open_crew(cx);
                            })).children((!self.crew.open).then(|| self.crew.unread()).filter(|n| *n > 0).map(|n| {
                                div().min_w(px(18.)).h(px(18.)).px(px(5.)).flex().items_center().justify_center().rounded_full().bg(t.accent).text_size(px(11.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(t.on_accent).child(n.to_string())
                            })))
                        })
                        .child(self.nav_row("ext", "puzzle", tr("Extensions"), None, false, cx).on_click(cx.listener(|this, _, _, cx| {
                            this.attention_open = false;
                            this.show_extensions(crate::view_extensions::Tab::Connectors, cx);
                        }))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pl(px(16.))
                        .pr(px(10.))
                        .pt(px(18.))
                        .child(
                            div()
                                .id("toggle-projects")
                                .group("proj-hdr")
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(t.faint)
                                .hover(|s| s.text_color(t.soft))
                                .child(tr("Projects"))
                                .child(icon(if self.projects_hidden { "chevron-right" } else { "chevron-down" }, 10., t.faint).invisible().group_hover("proj-hdr", |s| s.visible()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.projects_hidden = !this.projects_hidden;
                                    cx.notify();
                                })),
                        )
                        .child({
                            let open = self.menu.as_deref() == Some("addproj");
                            div()
                                .relative()
                                .child(icon_button("addproj", "folder-add", 16.5, cx, cx.listener(|this, _, _, cx| {
                                    this.menu = if this.menu.as_deref() == Some("addproj") { None } else { Some("addproj".into()) };
                                    cx.notify();
                                })).size(px(24.)).rounded(px(7.)))
                                .children(open.then(|| {
                                    let row = |id: &'static str, ic: &'static str, label: String| {
                                        div().id(id).h(px(30.)).px(px(8.)).flex().items_center().gap(px(9.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(t.hover)).text_size(px(13.)).text_color(t.soft).child(icon(ic, 16.5, t.soft)).child(label)
                                    };
                                    gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.)).child(crate::ui::appear(
                                        "addproj-menu",
                                        div()
                                            .id("addproj-pop")
                                            .mt(px(26.))
                                            .w(px(200.))
                                            .p(px(5.))
                                            .rounded(px(12.))
                                            .bg(t.menu)
                                            .occlude()
                                            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                                                this.menu = None;
                                                cx.notify();
                                            }))
                                            .child(row("ap-open", "folder", tr("Open folder")).on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))))
                                            .child(row("ap-new", "folder-add", tr("New project")).on_click(cx.listener(|this, _, _, cx| this.create_project(cx)))),
                                        -4.,
                                    )))
                                    .priority(1)
                                }))
                        }),
                )
                .child(
                    self.sidebar_scroll.attach(
                        div().id("threads").flex_1().min_h_0().overflow_y_scroll()
                            .when(!self.projects_hidden, |d| d.child(div().pb(px(30.)).child(self.render_threads(window, cx)))),
                    )
                )
                .child(
                    div()
                        .p(px(8.))
                        .when_some(match &self.update {
                            crate::update::State::Available(r) => Some(r.version.clone()),
                            _ => None,
                        }, |d, version| {
                            d.child(self.nav_row("update", "download", crate::tf!("Update to {version}", version = version), None, false, cx).on_click(cx.listener(|this, _, _, cx| {
                                this.attention_open = false;
                                this.show_settings(crate::view_settings::Section::About, cx);
                            })))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(div().flex_1().min_w_0().child(self.nav_row("settings", "settings", tr("Settings"), None, false, cx).on_click(cx.listener(|this, _, _, cx| {
                                    this.attention_open = false;
                                    this.show_settings(this.prefs.section, cx);
                                }))))
                                .when(crate::config::glide_beta_enabled(), |d| {
                                    d.child(
                                        div()
                                            .id("glide-btn")
                                            .size(px(34.))
                                            .rounded_full()
                                            .flex()
                                            .flex_none()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(!(self.glide.open || self.glide.hud_open), |d| d.hover(|s| s.bg(t.hover)))
                                            .child(if self.glide.open || self.glide.hud_open {
                                                icon("glide-filled", 18., t.text)
                                            } else {
                                                icon("glide", 18., t.soft)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.attention_open = false;
                                                this.open_glide(cx);
                                            })),
                                    )
                                }),
                        ),
                )
                .into_any_element()
        };
        let _ = window;
        div()
            .w(px(260.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(52.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .map(crate::ui::window_drag)
                    .when(cfg!(windows), |d| d.child(crate::ui::mark(28., t.text).ml(px(4.))))
                    .when(cfg!(target_os = "linux"), |d| d.child(div().pl(px(6.)).child(crate::ui::wordmark(13., t.text))))
                    .child(div().flex_1().h_full().map(crate::ui::titlebar_space))
                    .child(self.nav_arrows(cx))
                    .when(self.crew.open, |d| {
                        d.child(icon_button("crew-home", "home", 18.5, cx, cx.listener(|this, _, _, cx| {
                            this.crew.open = false;
                            this.crew.inspector_open = false;
                            cx.notify();
                        })))
                    })
                    .child(icon_button("collapse", "sidebar", 20., cx, cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))),
            )
            .child(body)
    }

    fn nav_arrows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let (back, fwd) = (!self.nav_back.is_empty() || self.settings_open || self.ext.open || self.attention_open, !self.nav_fwd.is_empty());
        div()
            .flex()
            .items_center()
            .mr(px(2.))
            .child(icon_button("nav-back", "arrow-left", 20., cx, cx.listener(|this, _, _, cx| this.go_back(cx))).when(!back, |d| d.opacity(0.35)))
            .child(icon_button("nav-fwd", "arrow-right", 20., cx, cx.listener(|this, _, _, cx| this.go_forward(cx))).when(!fwd, |d| d.opacity(0.35)))
    }

    fn clamp_context_pos(pos: gpui::Point<gpui::Pixels>, menu_w: f32, menu_h: f32, window: &Window) -> gpui::Point<gpui::Pixels> {
        let vp = window.viewport_size();
        let margin = 8.0_f32;
        let max_x = (f32::from(vp.width) - menu_w - margin).max(margin);
        let max_y = (f32::from(vp.height) - menu_h - margin).max(margin);
        gpui::point(
            px(f32::from(pos.x).clamp(margin, max_x)),
            px(f32::from(pos.y).clamp(margin, max_y)),
        )
    }

    fn thread_context_menu(&self, id: &str, is_archived: bool, is_pinned: bool, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = *Theme::get(cx);
        let (id_pin, id_fork, id_arch, id_del) = (id.to_string(), id.to_string(), id.to_string(), id.to_string());
        let row = |item_id: &'static str, ic: &'static str, label: String, color: gpui::Hsla| {
            div()
                .id(item_id)
                .h(px(30.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .text_size(px(13.))
                .text_color(color)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon(ic, 15.5, color))
                .child(label)
        };
        let menu_w = 188.0_f32;
        let menu_h = if is_archived { 80.0_f32 } else { 144.0_f32 };
        let pos = self.menu_pos.unwrap_or_else(|| gpui::point(px(16.), px(16.)));
        let clamped = Self::clamp_context_pos(pos, menu_w, menu_h, window);
        let panel = div()
            .id("thread-ctx-menu")
            .w(px(menu_w))
            .p(px(5.))
            .rounded(px(12.))
            .bg(t.menu)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.menu_pos = None;
                cx.notify();
            }))
            .when(!is_archived, |d| {
                d.child(
                    row(
                        "tm-pin",
                        if is_pinned { "pin-off" } else { "pin" },
                        tr(if is_pinned { "Unpin" } else { "Pin to top" }),
                        t.soft,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_pin_thread(id_pin.clone(), cx);
                    })),
                )
                .child(row("tm-fork", "fork", tr("Fork"), t.soft).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.menu = None;
                    this.menu_pos = None;
                    this.fork_thread(id_fork.clone(), cx);
                })))
            })
            .child(
                row(
                    "tm-archive",
                    "archive",
                    tr(if is_archived { "Unarchive" } else { "Archive" }),
                    t.soft,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_archive(id_arch.clone(), cx);
                })),
            )
            .child(row("tm-delete", "trash", tr("Delete"), t.danger).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.delete_thread(id_del.clone(), cx);
            })));
        gpui::deferred(
            gpui::anchored()
                .position(clamped)
                .snap_to_window_with_margin(px(8.))
                .child(crate::ui::appear("thread-ctx-pop", panel, -4.)),
        )
        .priority(2)
        .into_any_element()
    }

    fn project_style_menu(&self, path: &str, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = *Theme::get(cx);
        let archive_ids: Vec<_> = self.projects.iter().filter(|p| p.path == path).flat_map(|p| &p.threads)
            .filter(|t| !self.archived.contains(&t.id) && !self.sessions.get(&t.id).is_some_and(|s|s.running)).map(|t|t.id.clone()).collect();
        let (current, color) = crate::config::project_style(path);
        let mut icons = div().flex().flex_wrap().gap(px(2.)).w(px(196.));
        for (i, name) in crate::config::PROJECT_ICONS.iter().enumerate() {
            let p = path.to_string();
            let on = current.as_deref() == Some(*name) || (current.is_none() && i == 0);
            icons = icons.child(
                div()
                    .id(("pi", i))
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.selected))
                    .hover(|s| s.bg(t.hover))
                    .child(icon(name, 18., if on { t.text } else { t.muted }))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = crate::config::set_project_style(&p, Some(name), None);
                        cx.notify();
                    })),
            );
        }
        let mut colors = div().flex().gap(px(6.)).pt(px(6.));
        for (i, c) in crate::config::PROJECT_COLORS.iter().enumerate() {
            let p = path.to_string();
            let fill: gpui::Hsla = if *c == 0 { t.muted } else { gpui::rgb(*c).into() };
            let on = color == *c;
            colors = colors.child(
                div()
                    .id(("pc", i))
                    .size(px(18.))
                    .p(px(3.))
                    .rounded_full()
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.selected))
                    .child(div().size_full().rounded_full().bg(fill))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = crate::config::set_project_style(&p, None, Some(*c));
                        cx.notify();
                    })),
            );
        }
        let panel = div()
            .id("style-menu")
            .when(self.menu_pos.is_none(), |d| d.mt(px(26.)))
            .p(px(8.))
            .rounded(px(14.))
            .bg(t.menu)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.menu_pos = None;
                this.renaming = None;
                cx.notify();
            }))
                    .when(self.renaming.as_deref() == Some(path), |d| {
                        d.child(
                            div()
                                .w(px(196.))
                                .pb(px(8.))
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(crate::ui::field(&self.rename_input, cx))
                                .child(crate::ui::button("pm-rename-save", tr("Save"), true, cx).on_click(cx.listener(|this, _, _, cx| this.finish_rename(cx)))),
                        )
                    })
                    .child(icons)
                    .child(colors)
                    .child({
                        let (p1, p2, p3) = (path.to_string(), path.to_string(), path.to_string());
                        let pinned = crate::db::project_pinned(path);
                        let row = |id: &'static str, ic: &'static str, label: String, color: gpui::Hsla| {
                            div()
                                .id(id)
                                .mt(px(2.))
                                .h(px(30.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(9.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .text_size(px(13.))
                                .text_color(color)
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(icon(ic, 16.5, color))
                                .child(label)
                        };
                        div()
                            .pt(px(8.))
                            .flex()
                            .flex_col()
                            .child(row("pm-rename", "edit", tr("Rename"), t.soft).on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                let name = crate::threads::display_name(&p3);
                                this.renaming = Some(p3.clone());
                                this.rename_input.update(cx, |i, cx| i.set_text(name, cx));
                                window.focus(&gpui::Focusable::focus_handle(this.rename_input.read(cx), cx), cx);
                                cx.notify();
                            })))
                            .child(row("pm-pin", if pinned { "pin-off" } else { "pin" }, tr(if pinned { "Unpin" } else { "Pin to top" }), t.soft).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_pin(p1.clone(), cx);
                            })))
                            .when(!archive_ids.is_empty(), |d| d.child(row("pm-archive", "archive", tr("Archive chats"), t.soft).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.menu = None;
                                this.menu_pos = None;
                                let mut archived = this.archived.clone();
                                archived.extend(archive_ids.iter().cloned());
                                match crate::db::set_pref("archived_threads", serde_json::json!(archived)) {
                                    Ok(()) => this.archived=archived,
                                    Err(e) => this.engine_error=Some(e),
                                }
                                cx.notify();
                            }))))
                            .child(row("pm-hide", "trash", tr("Remove from sidebar"), t.danger).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.hide_project(p2.clone(), cx);
                            })))
                    });
        let anchor = if let Some(pos) = self.menu_pos {
            let clamped = Self::clamp_context_pos(pos, 216., 280., window);
            gpui::anchored().position(clamped).snap_to_window_with_margin(px(8.))
        } else {
            gpui::anchored().snap_to_window_with_margin(px(8.))
        };
        gpui::deferred(anchor.child(panel))
            .priority(2)
            .into_any_element()
    }

    pub fn start_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar {
            self.toggle_sidebar(cx);
        }
        self.settings_open = false;
        self.attention_open = false;
        self.tides.open = false;
        self.searching = true;
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let (edit_count, adds, dels, _) = self.session().map(|s| s.edit_stats()).unwrap_or((0, 0, 0, None));
        let total_files = edit_count.max(self.git_changes.len());
        let has_preview = self.session().and_then(|s| s.detect_preview_url()).is_some();
        let rounded = crate::theme::rounded_canvas();
        let top_h = if cfg!(any(target_os = "macos", windows)) { 52. } else if rounded { 38. } else { 50. };
        let in_special_view = self.settings_open || self.attention_open || self.tides.open || self.crew.open || self.glide.open;
        let show_thread = !in_special_view && !self.is_empty_thread();
        let task_running = show_thread && self.session().is_some_and(|s| s.running);
        div()
            .h(px(top_h))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(12.))
            .map(crate::ui::window_drag)
            .when(!self.sidebar, |d| {
                let left_pad = if cfg!(target_os = "macos") { if rounded { 88. } else { 94. } } else { 12. };
                d.pl(px(left_pad))
                    .gap(px(4.))
                    .when(cfg!(windows), |d| d.child(crate::ui::mark(28., t.text)))
                    .child(icon_button("expand", "sidebar", 18., cx, cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))))
                    .child(icon_button("new2", "compose", 18., cx, cx.listener(|this, _, _, cx| this.new_thread(cx))))
                    .child(self.nav_arrows(cx))
            })
            .when(show_thread, |d| {
                let title = self.title();
                d.child(
                    div().flex_1().min_w_0().overflow_hidden().pr(px(8.)).child(crate::ui::appear(
                        SharedString::from(format!("hdr-{title}")),
                        div()
                            .pl(px(8.))
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .when(task_running, |r| r.child(crate::ui::spinner("hdr-run-spin", 13., t.accent)))
                            .child({
                                let cwd = self.cwd.clone();
                                div()
                                    .id("hdr-project")
                                    .when(cfg!(windows), |d| d.occlude())
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(3.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(t.hover).text_color(t.text))
                                    .text_size(px(14.))
                                    .text_color(t.muted)
                                    .child(self.project_name())
                                    .on_click(cx.listener(move |this, _, _, cx| this.new_thread_in(cwd.clone(), cx)))
                            })
                            .child(div().flex_none().text_size(px(14.)).text_color(t.faint).child("/"))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).map(crate::ui::titlebar_space).child(title)),
                        4.,
                    )),
                )
            })
            .when(!show_thread, |d| d.child(div().flex_1().h_full().map(crate::ui::titlebar_space)))
            .when(show_thread, |d| d.children(self.worktree_chip(cx)))
            .when(show_thread, |d| {
                let id = self.active.clone().unwrap_or_default();
                d.child(icon_button("tb-fork", "fork", 16.5, cx, cx.listener(move |this, _, _, cx| this.fork_thread(id.clone(), cx))))
                    .children(self.extras_menu(cx))
            })
            .when(!in_special_view && has_preview, |d| {
                d.child(
                    div()
                        .id("tb-preview")
                        .when(cfg!(windows), |d| d.occlude())
                        .h(px(28.))
                        .px(px(8.))
                        .mr(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(if self.right_panel && self.right_tab == crate::app::RightTab::Browser { t.text } else { t.muted })
                        .hover(|s| s.bg(t.hover).text_color(t.text))
                        .child(icon("globe", 15.5, t.muted))
                        .child(tr("Browser"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_preview(None, cx))),
                )
            })
            .when(!in_special_view && !self.projects.is_empty() && total_files > 0, |d| {
                d.child(
                    div()
                        .id("tb-changes")
                        .when(cfg!(windows), |d| d.occlude())
                        .h(px(28.))
                        .px(px(8.))
                        .mr(px(2.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(9.))
                        .cursor_pointer()
                        .text_size(px(12.5))
                        .text_color(if self.right_panel && self.right_tab == crate::app::RightTab::Review { t.text } else { t.muted })
                        .hover(|s| s.bg(t.hover).text_color(t.text))
                        .child(icon("file-edit", 15.5, t.muted))
                        .child(format!("{total_files}"))
                        .when(adds + dels > 0, |x| {
                            x.child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .font_family("Geist")
                                    .text_size(px(11.5))
                                    .child(div().text_color(t.good).child(format!("+{adds}")))
                                    .child(div().text_color(t.danger).child(format!("-{dels}"))),
                            )
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right_tab = crate::app::RightTab::Review;
                            if !this.right_panel {
                                this.toggle_right_panel(cx);
                            } else {
                                this.refresh_git(cx);
                                cx.notify();
                            }
                        })),
                )
            })
            .when(!self.settings_open, |d| {
                d.child(icon_button("tb-panel", "panel", 19., cx, cx.listener(|this, _, _, cx| this.toggle_right_panel(cx))))
            })
            .when(!cfg!(target_os = "macos") && !self.right_panel, |d| d.pr(px(if cfg!(target_os = "windows") { 136. } else { 100. })))
    }

    pub fn window_controls(&self, _window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let t = *Theme::get(cx);
        let win = cfg!(target_os = "windows");
        let button = |id: &'static str, ic: &'static str, area: gpui::WindowControlArea, danger: bool| {
            let base = div().id(id).flex().items_center().justify_center().cursor_pointer().occlude().window_control_area(area);
            let base = if win { base.w(px(38.)).h(px(26.)).rounded(px(6.)) } else { base.size(px(24.)).rounded(px(6.)) };
            base.hover(move |s| if danger && win { s.bg(gpui::rgb(0xc42b1c)) } else if win { s.bg(t.selected) } else { s.bg(t.hover) }).child(icon(ic, 10., t.soft))
        };
        div()
            .flex()
            .items_center()
            .gap(px(if win { 0. } else { 6. }))
            .child(button("win-min", "win-min", gpui::WindowControlArea::Min, false).on_click(|_, window, _| window.minimize_window()))
            .child(button("win-max", "win-max", gpui::WindowControlArea::Max, false).on_click(|_, window, _| window.zoom_window()))
            .child(button("win-close", "win-close", gpui::WindowControlArea::Close, true).on_click(|_, window, _| window.remove_window()))
    }
}
