use std::collections::HashSet;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, ClipboardItem, Context, Entity, FontWeight, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Window, div, ease_out_quint,
    prelude::*, px,
};

use crate::attention::{self, AttentionDb, AttentionPage, AttentionRow, AttentionTask};
use crate::i18n::tr;
use crate::markdown;
use crate::theme::Theme;
use crate::ui::text_input::{InputEvent, TextInput};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AttentionTab {
    Now,
    History,
    Pages,
    Tables,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TableView {
    Table,
    Board,
    Chart,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskSort {
    Recent,
    Priority,
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskSourceFilter {
    All,
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub struct TableCondition {
    pub col_idx: usize,
    pub op: &'static str,
    pub value: String,
}

pub struct AttentionState {
    pub tab: AttentionTab,
    pub tasks: Vec<AttentionTask>,
    pub pages: Vec<AttentionPage>,
    pub dbs: Vec<AttentionDb>,
    pub rows: Vec<AttentionRow>,
    pub selected_page: Option<i64>,
    pub selected_db: Option<i64>,
    pub editing_page: bool,
    pub collapsed_stages: HashSet<&'static str>,
    pub density: Density,
    pub task_sort: TaskSort,
    pub source_filter: TaskSourceFilter,
    pub table_view: TableView,
    pub table_grouped: bool,
    pub table_sort_col: Option<usize>,
    pub table_sort_desc: bool,
    pub selected_rows: HashSet<i64>,
    pub filter_open: bool,
    pub filter_conj_or: bool,
    pub conditions: Vec<TableCondition>,
    pub anim_gen: u64,
    pub task_input: Entity<TextInput>,
    pub page_title_input: Entity<TextInput>,
    pub page_body_input: Entity<TextInput>,
    pub new_db_input: Entity<TextInput>,
    pub new_row_input: Entity<TextInput>,
    pub filter_val_input: Entity<TextInput>,
    pub notice: Option<String>,
    _subs: Vec<Subscription>,
}

impl AttentionState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let task_input = cx.new(|cx| {
            TextInput::new("Add something that needs your attention…", cx).translated()
        });
        let page_title_input = cx.new(|cx| TextInput::new("Untitled", cx).translated());
        let page_body_input =
            cx.new(|cx| TextInput::new("Write notes…", cx).translated().multiline());
        let new_db_input = cx.new(|cx| TextInput::new("New table name…", cx).translated());
        let new_row_input =
            cx.new(|cx| TextInput::new("Add a row (use | between columns)…", cx).translated());
        let filter_val_input = cx.new(|cx| TextInput::new("Value to match…", cx).translated());

        let s1 = cx.subscribe(&task_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit(_)) {
                this.submit_task(cx);
            } else {
                cx.notify();
            }
        });
        let s2 = cx.subscribe(&page_title_input, |_, _, _: &InputEvent, cx| cx.notify());
        let s3 = cx.subscribe(&page_body_input, |_, _, _: &InputEvent, cx| cx.notify());
        let s4 = cx.subscribe(&new_db_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit(_)) {
                this.submit_new_db(cx);
            } else {
                cx.notify();
            }
        });
        let s5 = cx.subscribe(&new_row_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit(_)) {
                this.submit_new_row(cx);
            } else {
                cx.notify();
            }
        });
        let s6 = cx.subscribe(&filter_val_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Submit(_)) {
                this.add_filter_condition(cx);
            } else {
                cx.notify();
            }
        });

        let tasks = attention::list_tasks();
        let pages = attention::list_pages();
        let dbs = attention::list_dbs();
        let selected_page = pages.first().map(|p| p.id);
        let selected_db = dbs.first().map(|d| d.id);
        let rows = selected_db.map(attention::list_rows).unwrap_or_default();

        Self {
            tab: AttentionTab::Now,
            tasks,
            pages,
            dbs,
            rows,
            selected_page,
            selected_db,
            editing_page: false,
            collapsed_stages: HashSet::new(),
            density: Density::Comfortable,
            task_sort: TaskSort::Recent,
            source_filter: TaskSourceFilter::All,
            table_view: TableView::Table,
            table_grouped: false,
            table_sort_col: None,
            table_sort_desc: false,
            selected_rows: HashSet::new(),
            filter_open: false,
            filter_conj_or: false,
            conditions: Vec::new(),
            anim_gen: 1,
            task_input,
            page_title_input,
            page_body_input,
            new_db_input,
            new_row_input,
            filter_val_input,
            notice: None,
            _subs: vec![s1, s2, s3, s4, s5, s6],
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.tasks = attention::list_tasks();
        self.pages = attention::list_pages();
        self.dbs = attention::list_dbs();
        if self.selected_page.is_none()
            || !self.pages.iter().any(|p| Some(p.id) == self.selected_page)
        {
            self.selected_page = self.pages.first().map(|p| p.id);
        }
        if self.selected_db.is_none() || !self.dbs.iter().any(|d| Some(d.id) == self.selected_db) {
            self.selected_db = self.dbs.first().map(|d| d.id);
        }
        self.rows = self
            .selected_db
            .map(attention::list_rows)
            .unwrap_or_default();
        cx.notify();
    }

    pub fn select_tab(&mut self, tab: AttentionTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.anim_gen = self.anim_gen.wrapping_add(1);
        }
        self.tab = tab;
        self.editing_page = false;
        self.notice = None;
        self.refresh(cx);
    }

    fn bump_anim(&mut self) {
        self.anim_gen = self.anim_gen.wrapping_add(1);
    }

    fn submit_task(&mut self, cx: &mut Context<Self>) {
        let title = self.task_input.read(cx).text().trim().to_string();
        if title.is_empty() {
            return;
        }
        if attention::add_task(&title, "medium", "", "", "", None, "user").is_ok() {
            self.task_input.update(cx, |i, cx| i.clear(cx));
            self.notice = None;
            self.bump_anim();
            self.refresh(cx);
        }
    }

    fn toggle_done(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = attention::toggle_task_done(id);
        self.bump_anim();
        self.refresh(cx);
    }

    fn cycle_task(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = attention::cycle_task_status(id);
        self.bump_anim();
        self.refresh(cx);
    }

    fn delete_task(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = attention::delete_task(id);
        self.refresh(cx);
    }

    fn toggle_stage(&mut self, stage: &'static str, cx: &mut Context<Self>) {
        if !self.collapsed_stages.remove(stage) {
            self.collapsed_stages.insert(stage);
        }
        self.bump_anim();
        cx.notify();
    }

    fn create_blank_page(&mut self, cx: &mut Context<Self>) {
        if let Ok(page) = attention::create_page(&tr("Untitled"), "", "", None) {
            self.selected_page = Some(page.id);
            self.editing_page = true;
            self.page_title_input
                .update(cx, |i, cx| i.set_text(page.title.clone(), cx));
            self.page_body_input
                .update(cx, |i, cx| i.set_text(page.content_md.clone(), cx));
            self.refresh(cx);
        }
    }

    fn start_edit_page(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self
            .pages
            .iter()
            .find(|p| Some(p.id) == self.selected_page)
            .cloned()
        {
            self.page_title_input
                .update(cx, |i, cx| i.set_text(p.title, cx));
            self.page_body_input
                .update(cx, |i, cx| i.set_text(p.content_md, cx));
            self.editing_page = true;
            cx.notify();
        }
    }

    fn save_edit_page(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_page else {
            return;
        };
        let title = self.page_title_input.read(cx).text().trim().to_string();
        let body = self.page_body_input.read(cx).text().to_string();
        let title = if title.is_empty() {
            tr("Untitled")
        } else {
            title
        };
        let _ = attention::update_page(id, Some(&title), Some(&body), None);
        self.editing_page = false;
        self.refresh(cx);
    }

    fn delete_selected_page(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_page {
            let _ = attention::delete_page(id);
            self.selected_page = None;
            self.editing_page = false;
            self.refresh(cx);
        }
    }

    fn submit_new_db(&mut self, cx: &mut Context<Self>) {
        let name = self.new_db_input.read(cx).text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let cols = vec![tr("Item"), tr("Owner"), tr("Notes")];
        if let Ok(db) = attention::create_db(&name, &cols, "table") {
            self.new_db_input.update(cx, |i, cx| i.clear(cx));
            self.selected_db = Some(db.id);
            self.bump_anim();
            self.refresh(cx);
        }
    }

    fn submit_new_row(&mut self, cx: &mut Context<Self>) {
        let Some(db_id) = self.selected_db else {
            return;
        };
        let raw = self.new_row_input.read(cx).text().trim().to_string();
        if raw.is_empty() {
            return;
        }
        let cols = self
            .dbs
            .iter()
            .find(|d| d.id == db_id)
            .map(|d| d.columns())
            .unwrap_or_default();
        let parts: Vec<String> = raw.split('|').map(|s| s.trim().to_string()).collect();
        let mut cells: Vec<String> = Vec::with_capacity(cols.len().max(1));
        for i in 0..cols.len().max(1) {
            cells.push(parts.get(i).cloned().unwrap_or_default());
        }
        if attention::add_row(db_id, &cells, "todo").is_ok() {
            self.new_row_input.update(cx, |i, cx| i.clear(cx));
            self.bump_anim();
            self.refresh(cx);
        }
    }

    fn cycle_row_status(&mut self, row: &AttentionRow, cx: &mut Context<Self>) {
        let next = match row.status.as_str() {
            "todo" => "in_progress",
            "in_progress" => "done",
            _ => "todo",
        };
        let _ = attention::update_row(row.id, None, Some(next));
        self.refresh(cx);
    }

    fn delete_row(&mut self, id: i64, cx: &mut Context<Self>) {
        self.selected_rows.remove(&id);
        let _ = attention::delete_row(id);
        self.refresh(cx);
    }

    fn add_filter_condition(&mut self, cx: &mut Context<Self>) {
        let val = self.filter_val_input.read(cx).text().trim().to_string();
        if val.is_empty() {
            return;
        }
        self.conditions.push(TableCondition {
            col_idx: 0,
            op: "contains",
            value: val,
        });
        self.filter_val_input.update(cx, |i, cx| i.clear(cx));
        self.bump_anim();
        cx.notify();
    }

    fn filtered_rows(&self) -> Vec<&AttentionRow> {
        let mut out: Vec<&AttentionRow> = self
            .rows
            .iter()
            .filter(|row| {
                if self.conditions.is_empty() {
                    return true;
                }
                let cells = row.cells();
                let eval = |c: &TableCondition| {
                    let cell = cells
                        .get(c.col_idx)
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    let needle = c.value.to_ascii_lowercase();
                    match c.op {
                        "is" => cell == needle,
                        "not_empty" => !cell.trim().is_empty(),
                        _ => {
                            cell.contains(&needle)
                                || row.status.to_ascii_lowercase().contains(&needle)
                        }
                    }
                };
                if self.filter_conj_or {
                    self.conditions.iter().any(eval)
                } else {
                    self.conditions.iter().all(eval)
                }
            })
            .collect();

        if let Some(col) = self.table_sort_col {
            out.sort_by(|a, b| {
                let ca = a
                    .cells()
                    .get(col)
                    .cloned()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let cb = b
                    .cells()
                    .get(col)
                    .cloned()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if self.table_sort_desc {
                    cb.cmp(&ca)
                } else {
                    ca.cmp(&cb)
                }
            });
        }
        out
    }

    fn export_csv(&mut self, cols: &[String], cx: &mut Context<Self>) {
        let rows = self.filtered_rows();
        let esc = |s: &str| {
            if s.contains(',') || s.contains('"') || s.contains('\n') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let mut lines = Vec::with_capacity(rows.len() + 1);
        let mut head: Vec<String> = cols.iter().map(|c| esc(c)).collect();
        head.push(esc(&tr("Status")));
        lines.push(head.join(","));
        for row in &rows {
            let cells = row.cells();
            let mut vals: Vec<String> = (0..cols.len())
                .map(|i| esc(cells.get(i).map(String::as_str).unwrap_or("")))
                .collect();
            vals.push(esc(&row.status));
            lines.push(vals.join(","));
        }
        cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\n")));
        self.notice = Some(crate::tf!("Copied {count} rows as CSV", count = rows.len()));
        cx.notify();
    }

    /// Clean, borderless, generously rounded empty state matching the reference screenshot.
    fn render_empty_state(
        &self,
        t: Theme,
        title: String,
        subtitle: String,
        input: Option<Entity<TextInput>>,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .pb(px(56.))
            .child(
                gpui::img("icon/vouy-full.png")
                    .size(px(72.))
                    .opacity(0.32),
            )
            .child(
                div()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(t.muted)
                    .child(subtitle),
            )
            .when_some(input, |d, inp| {
                d.child(
                    div()
                        .mt(px(16.))
                        .w(px(360.))
                        .max_w_full()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(14.))
                        .bg(t.composer)
                        .child(inp),
                )
            })
            .with_animation(
                SharedString::from(format!("attn-empty-{}", self.anim_gen)),
                Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()),
                |el, d| el.opacity(0.2 + d * 0.8).mt(px((1.0 - d) * 8.0)),
            )
            .into_any_element()
    }

    /// Borderless, softly rounded AdaptiveList for Now & History.
    fn render_adaptive_list(
        &self,
        t: Theme,
        show_done: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut matching: Vec<&AttentionTask> = self
            .tasks
            .iter()
            .filter(|task| {
                let status_ok = if show_done {
                    task.status == "done"
                } else {
                    task.status != "done"
                };
                let src_ok = match self.source_filter {
                    TaskSourceFilter::All => true,
                    TaskSourceFilter::User => task.created_by != "agent",
                    TaskSourceFilter::Agent => task.created_by == "agent",
                };
                status_ok && src_ok
            })
            .collect();

        if matching.is_empty() && self.source_filter == TaskSourceFilter::All {
            return self.render_empty_state(
                t,
                if show_done {
                    tr("No history yet")
                } else {
                    tr("Nothing needs your attention")
                },
                if show_done {
                    tr("Completed items will appear here")
                } else {
                    tr("Enjoy the present :)")
                },
                if show_done {
                    None
                } else {
                    Some(self.task_input.clone())
                },
            );
        }

        match self.task_sort {
            TaskSort::Recent => matching.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms)),
            TaskSort::Title => {
                matching.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            }
            TaskSort::Priority => {
                let rank = |p: &str| match p {
                    "urgent" => 0,
                    "high" => 1,
                    "medium" => 2,
                    _ => 3,
                };
                matching.sort_by(|a, b| rank(&a.priority).cmp(&rank(&b.priority)));
            }
        }

        let row_py = match self.density {
            Density::Comfortable => 10.0,
            Density::Compact => 6.0,
        };

        // Quiet borderless controls row
        let controls = div()
            .pb(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(seg_group(
                t,
                vec![
                    seg_item(
                        "attn-src-all",
                        tr("All"),
                        self.source_filter == TaskSourceFilter::All,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.source_filter = TaskSourceFilter::All;
                            this.bump_anim();
                            cx.notify();
                        }),
                    ),
                    seg_item(
                        "attn-src-user",
                        tr("Mine"),
                        self.source_filter == TaskSourceFilter::User,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.source_filter = TaskSourceFilter::User;
                            this.bump_anim();
                            cx.notify();
                        }),
                    ),
                    seg_item(
                        "attn-src-agent",
                        tr("Vouy"),
                        self.source_filter == TaskSourceFilter::Agent,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.source_filter = TaskSourceFilter::Agent;
                            this.bump_anim();
                            cx.notify();
                        }),
                    ),
                ],
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(soft_btn(
                        "attn-sort-cycle",
                        match self.task_sort {
                            TaskSort::Recent => tr("Recent"),
                            TaskSort::Priority => tr("Priority"),
                            TaskSort::Title => tr("Title"),
                        },
                        false,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.task_sort = match this.task_sort {
                                TaskSort::Recent => TaskSort::Priority,
                                TaskSort::Priority => TaskSort::Title,
                                TaskSort::Title => TaskSort::Recent,
                            };
                            this.bump_anim();
                            cx.notify();
                        }),
                    ))
                    .child(soft_btn(
                        "attn-density-toggle",
                        match self.density {
                            Density::Comfortable => tr("Compact"),
                            Density::Compact => tr("Comfortable"),
                        },
                        self.density == Density::Compact,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.density = match this.density {
                                Density::Comfortable => Density::Compact,
                                Density::Compact => Density::Comfortable,
                            };
                            this.bump_anim();
                            cx.notify();
                        }),
                    )),
            );

        let mut body = div().flex().flex_col().gap(px(6.)).child(controls);

        if !show_done {
            body = body.child(
                div()
                    .mb(px(8.))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(14.))
                    .bg(t.composer)
                    .child(self.task_input.clone()),
            );
        }

        let stages: Vec<(&'static str, String)> = if show_done {
            vec![("done", tr("Completed"))]
        } else {
            vec![("in_progress", tr("In progress")), ("todo", tr("Up next"))]
        };

        let mut global_row = 0usize;
        for (stage_key, stage_label) in stages {
            let stage_tasks: Vec<&AttentionTask> = matching
                .iter()
                .copied()
                .filter(|task| task.status == stage_key)
                .collect();
            if stage_tasks.is_empty() {
                continue;
            }
            let open = !self.collapsed_stages.contains(stage_key);
            let count = stage_tasks.len();

            let stage_header = div()
                .id(SharedString::from(format!("attn-stage-{stage_key}")))
                .px(px(12.))
                .py(px(7.))
                .rounded(px(10.))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(12.))
                .hover(|s| s.bg(t.hover))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_stage(stage_key, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(crate::ui::icon(
                            if open { "chevron-down" } else { "chevron-right" },
                            12.,
                            t.muted,
                        ))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.muted)
                                .child(stage_label),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(t.faint)
                                .child(format!("{count}")),
                        ),
                )
                .child(
                    div()
                        .w(px(130.))
                        .text_size(px(11.5))
                        .text_color(t.faint)
                        .child(tr("Topic")),
                )
                .child(
                    div()
                        .w(px(90.))
                        .text_size(px(11.5))
                        .text_color(t.faint)
                        .child(tr("Priority")),
                )
                .child(
                    div()
                        .w(px(80.))
                        .text_size(px(11.5))
                        .text_color(t.faint)
                        .child(tr("Source")),
                )
                .child(div().w(px(92.)));

            let mut group = div().flex().flex_col().gap(px(2.)).pb(px(10.)).child(stage_header);

            if open {
                for task in stage_tasks {
                    let tid = task.id;
                    let done = task.status == "done";
                    let row_i = global_row;
                    global_row += 1;

                    let topic = if task.tags.trim().is_empty() {
                        "—".to_string()
                    } else {
                        task.tags.trim().to_string()
                    };
                    let prio = match task.priority.as_str() {
                        "urgent" => tr("Urgent"),
                        "high" => tr("High"),
                        "low" => tr("Low"),
                        _ => tr("Medium"),
                    };
                    let src = if task.created_by == "agent" {
                        tr("Vouy")
                    } else {
                        tr("You")
                    };

                    let anim_ms = 180 + (row_i.min(10) as u64) * 22;
                    let anim_id =
                        SharedString::from(format!("attn-row-anim-{}-{tid}", self.anim_gen));

                    let row_el = div()
                        .id(SharedString::from(format!("attn-task-{tid}")))
                        .group("attn-row")
                        .px(px(12.))
                        .py(px(row_py))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .hover(|s| s.bg(t.hover))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("attn-check-{tid}")))
                                        .size(px(16.))
                                        .rounded(px(5.))
                                        .bg(if done { t.text } else { t.composer })
                                        .cursor_pointer()
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|s| s.bg(if done { t.text } else { t.selected }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_done(tid, cx);
                                            cx.stop_propagation();
                                        }))
                                        .when(done, |d| {
                                            d.child(crate::ui::icon("check", 10., t.canvas))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.5))
                                        .text_color(if done { t.muted } else { t.text })
                                        .when(done, |d| d.line_through())
                                        .child(task.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(px(130.))
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(t.muted)
                                .child(topic),
                        )
                        .child(
                            div()
                                .w(px(90.))
                                .text_size(px(12.5))
                                .text_color(t.muted)
                                .child(prio),
                        )
                        .child(
                            div()
                                .w(px(80.))
                                .text_size(px(12.5))
                                .text_color(t.faint)
                                .child(src),
                        )
                        .child(
                            div()
                                .w(px(92.))
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(10.))
                                .opacity(0.0)
                                .group_hover("attn-row", |s| s.opacity(1.0))
                                .when(!done, |d| {
                                    let next_lbl = if task.status == "in_progress" {
                                        tr("Done")
                                    } else {
                                        tr("Start")
                                    };
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("attn-step-{tid}")))
                                            .cursor_pointer()
                                            .text_size(px(12.))
                                            .text_color(t.muted)
                                            .hover(|s| s.text_color(t.text))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.cycle_task(tid, cx);
                                                cx.stop_propagation();
                                            }))
                                            .child(next_lbl),
                                    )
                                })
                                .child(
                                    div()
                                        .id(SharedString::from(format!("attn-del-{tid}")))
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(t.faint)
                                        .hover(|s| s.text_color(t.danger))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_task(tid, cx);
                                            cx.stop_propagation();
                                        }))
                                        .child(tr("Remove")),
                                ),
                        )
                        .with_animation(
                            anim_id,
                            Animation::new(Duration::from_millis(anim_ms))
                                .with_easing(ease_out_quint()),
                            |el, d| el.opacity(0.2 + d * 0.8).mt(px((1.0 - d) * 6.0)),
                        );

                    group = group.child(row_el);
                }
            }

            body = body.child(group);
        }

        div()
            .id("attn-tasks-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }

    fn render_pages(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.pages.is_empty() {
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .pb(px(56.))
                .child(gpui::img("icon/vouy-full.png").size(px(68.)).opacity(0.3))
                .child(
                    div()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(tr("No pages yet")),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.muted)
                        .child(tr("Create a page or ask Vouy to write one here.")),
                )
                .child(
                    div()
                        .id("attn-empty-new-page")
                        .mt(px(10.))
                        .px(px(16.))
                        .py(px(8.))
                        .rounded_full()
                        .bg(t.composer)
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(t.text)
                        .hover(|s| s.bg(t.hover))
                        .on_click(cx.listener(|this, _, _, cx| this.create_blank_page(cx)))
                        .child(tr("+ New page")),
                )
                .into_any_element();
        }

        let selected = self
            .pages
            .iter()
            .find(|p| Some(p.id) == self.selected_page)
            .cloned();

        let mut sidebar = div()
            .w(px(220.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .id("attn-new-page")
                    .px(px(12.))
                    .py(px(7.))
                    .mb(px(6.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(t.muted)
                    .hover(|s| s.bg(t.hover).text_color(t.text))
                    .on_click(cx.listener(|this, _, _, cx| this.create_blank_page(cx)))
                    .child(tr("+ New page")),
            );

        for page in &self.pages {
            let pid = page.id;
            let active = Some(pid) == self.selected_page;
            sidebar = sidebar.child(
                div()
                    .id(SharedString::from(format!("attn-page-{pid}")))
                    .px(px(12.))
                    .py(px(7.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active { t.text } else { t.muted })
                    .when(active, |d| d.bg(t.composer))
                    .hover(|s| s.bg(t.hover).text_color(t.text))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_page = Some(pid);
                        this.editing_page = false;
                        this.bump_anim();
                        cx.notify();
                    }))
                    .child(div().truncate().child(page.title.clone())),
            );
        }

        let main_area = if let Some(page) = selected {
            if self.editing_page {
                div()
                    .flex_1()
                    .min_w_0()
                    .p(px(18.))
                    .rounded(px(16.))
                    .bg(t.composer)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().flex_1().child(self.page_title_input.clone()))
                            .child(soft_btn(
                                "attn-save-page",
                                tr("Save"),
                                true,
                                t,
                                cx.listener(|this, _, _, cx| this.save_edit_page(cx)),
                            ))
                            .child(soft_btn(
                                "attn-cancel-page",
                                tr("Cancel"),
                                false,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.editing_page = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(div().flex_1().min_h(px(260.)).child(self.page_body_input.clone()))
                    .into_any_element()
            } else {
                div()
                    .id("attn-page-reader")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text)
                                    .child(page.title.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(soft_btn(
                                        "attn-edit-page",
                                        tr("Edit"),
                                        false,
                                        t,
                                        cx.listener(|this, _, _, cx| this.start_edit_page(cx)),
                                    ))
                                    .child(soft_btn(
                                        "attn-del-page",
                                        tr("Remove"),
                                        false,
                                        t,
                                        cx.listener(|this, _, _, cx| this.delete_selected_page(cx)),
                                    )),
                            ),
                    )
                    .child(markdown::render(&page.content_md, &t, 14.))
                    .into_any_element()
            }
        } else {
            div().flex_1().into_any_element()
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(px(28.))
            .child(sidebar)
            .child(main_area)
            .into_any_element()
    }

    /// Borderless, softly rounded QueryTable + FilterBuilder.
    fn render_tables(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let active_db = self
            .dbs
            .iter()
            .find(|d| Some(d.id) == self.selected_db)
            .cloned();

        let Some(db) = active_db else {
            return self.render_empty_state(
                t,
                tr("No tables yet"),
                tr("Create a table below or ask Vouy to build one."),
                Some(self.new_db_input.clone()),
            );
        };

        let cols = db.columns();
        let filtered = self.filtered_rows();
        let row_py = match self.density {
            Density::Comfortable => 10.0,
            Density::Compact => 6.0,
        };
        let cols_for_csv = cols.clone();

        let mut db_tabs = div().flex().items_center().gap(px(6.));
        for d in &self.dbs {
            let did = d.id;
            let active = Some(did) == self.selected_db;
            db_tabs = db_tabs.child(soft_btn(
                SharedString::from(format!("attn-db-{did}")),
                d.name.clone(),
                active,
                t,
                cx.listener(move |this, _, _, cx| {
                    this.selected_db = Some(did);
                    this.selected_rows.clear();
                    this.conditions.clear();
                    this.bump_anim();
                    this.refresh(cx);
                }),
            ));
        }

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(db_tabs)
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.faint)
                            .child(crate::tf!("{count} rows", count = filtered.len())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(seg_group(
                        t,
                        vec![
                            seg_item(
                                "attn-tv-table",
                                tr("Table"),
                                self.table_view == TableView::Table,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.table_view = TableView::Table;
                                    this.bump_anim();
                                    cx.notify();
                                }),
                            ),
                            seg_item(
                                "attn-tv-board",
                                tr("Board"),
                                self.table_view == TableView::Board,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.table_view = TableView::Board;
                                    this.bump_anim();
                                    cx.notify();
                                }),
                            ),
                            seg_item(
                                "attn-tv-chart",
                                tr("Chart"),
                                self.table_view == TableView::Chart,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.table_view = TableView::Chart;
                                    this.bump_anim();
                                    cx.notify();
                                }),
                            ),
                        ],
                    ))
                    .child(soft_btn(
                        "attn-tbl-filter",
                        if self.conditions.is_empty() {
                            tr("Filters")
                        } else {
                            crate::tf!("Filters · {count}", count = self.conditions.len())
                        },
                        self.filter_open || !self.conditions.is_empty(),
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.filter_open = !this.filter_open;
                            cx.notify();
                        }),
                    ))
                    .child(soft_btn(
                        "attn-tbl-group",
                        if self.table_grouped {
                            tr("Grouped")
                        } else {
                            tr("Group")
                        },
                        self.table_grouped,
                        t,
                        cx.listener(|this, _, _, cx| {
                            this.table_grouped = !this.table_grouped;
                            this.bump_anim();
                            cx.notify();
                        }),
                    ))
                    .child(soft_btn(
                        "attn-tbl-export",
                        tr("Export"),
                        false,
                        t,
                        cx.listener(move |this, _, _, cx| {
                            this.export_csv(&cols_for_csv, cx);
                        }),
                    )),
            );

        let filter_panel = if self.filter_open {
            let mut fcol = div()
                .p(px(14.))
                .rounded(px(14.))
                .bg(t.composer)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(t.muted)
                                        .child(tr("Where")),
                                )
                                .child(soft_btn(
                                    "attn-conj-toggle",
                                    if self.filter_conj_or {
                                        tr("Or")
                                    } else {
                                        tr("And")
                                    },
                                    true,
                                    t,
                                    cx.listener(|this, _, _, cx| {
                                        this.filter_conj_or = !this.filter_conj_or;
                                        this.bump_anim();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .when(!self.conditions.is_empty(), |d| {
                            d.child(soft_btn(
                                "attn-clear-filters",
                                tr("Clear filters"),
                                false,
                                t,
                                cx.listener(|this, _, _, cx| {
                                    this.conditions.clear();
                                    this.bump_anim();
                                    cx.notify();
                                }),
                            ))
                        }),
                );

            for (idx, cond) in self.conditions.iter().enumerate() {
                let col_name = cols
                    .get(cond.col_idx)
                    .cloned()
                    .unwrap_or_else(|| tr("Column"));
                let col_count = cols.len().max(1);
                let op_label = match cond.op {
                    "is" => tr("is"),
                    "not_empty" => tr("is not empty"),
                    _ => tr("contains"),
                };
                fcol = fcol.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(soft_btn(
                            SharedString::from(format!("attn-cond-col-{idx}")),
                            col_name,
                            false,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(c) = this.conditions.get_mut(idx) {
                                    c.col_idx = (c.col_idx + 1) % col_count;
                                    this.bump_anim();
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(soft_btn(
                            SharedString::from(format!("attn-cond-op-{idx}")),
                            op_label,
                            false,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(c) = this.conditions.get_mut(idx) {
                                    c.op = match c.op {
                                        "contains" => "is",
                                        "is" => "not_empty",
                                        _ => "contains",
                                    };
                                    this.bump_anim();
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(t.text)
                                .child(cond.value.clone()),
                        )
                        .child(soft_btn(
                            SharedString::from(format!("attn-cond-rm-{idx}")),
                            "×".to_string(),
                            false,
                            t,
                            cx.listener(move |this, _, _, cx| {
                                if idx < this.conditions.len() {
                                    this.conditions.remove(idx);
                                    this.bump_anim();
                                    cx.notify();
                                }
                            }),
                        )),
                );
            }

            fcol = fcol.child(self.filter_val_input.clone());
            Some(
                fcol.with_animation(
                    SharedString::from(format!("attn-filter-open-{}", self.anim_gen)),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |el, d| el.opacity(0.2 + d * 0.8),
                ),
            )
        } else {
            None
        };

        let main_view = match self.table_view {
            TableView::Board => {
                let lanes = [
                    ("todo", tr("Up next")),
                    ("in_progress", tr("In progress")),
                    ("done", tr("Completed")),
                ];
                let mut board = div().flex().gap(px(18.)).flex_1().min_h_0();
                for (lane_key, lane_label) in lanes {
                    let lane_rows: Vec<&AttentionRow> = filtered
                        .iter()
                        .copied()
                        .filter(|r| r.status == lane_key)
                        .collect();
                    let mut col = div()
                        .flex_1()
                        .min_w(px(180.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .px(px(4.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.muted)
                                        .child(lane_label),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(t.faint)
                                        .child(format!("{}", lane_rows.len())),
                                ),
                        );
                    for (ri, row) in lane_rows.iter().enumerate() {
                        let r_clone = (*row).clone();
                        let rid = row.id;
                        let cells = row.cells();
                        let title = cells
                            .first()
                            .filter(|s| !s.is_empty())
                            .cloned()
                            .unwrap_or_else(|| tr("Untitled"));
                        let secondary = cells.get(1).filter(|s| !s.is_empty()).cloned();
                        let anim_ms = 180 + (ri.min(8) as u64) * 22;
                        col = col.child(
                            div()
                                .id(SharedString::from(format!("attn-card-{rid}")))
                                .px(px(14.))
                                .py(px(11.))
                                .rounded(px(14.))
                                .bg(t.composer)
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .hover(|s| s.bg(t.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cycle_row_status(&r_clone, cx);
                                }))
                                .child(div().text_size(px(13.)).text_color(t.text).child(title))
                                .when_some(secondary, |d, s| {
                                    d.child(div().text_size(px(12.)).text_color(t.muted).child(s))
                                })
                                .with_animation(
                                    SharedString::from(format!(
                                        "attn-card-anim-{}-{rid}",
                                        self.anim_gen
                                    )),
                                    Animation::new(Duration::from_millis(anim_ms))
                                        .with_easing(ease_out_quint()),
                                    |el, d| el.opacity(0.2 + d * 0.8).mt(px((1.0 - d) * 6.0)),
                                ),
                        );
                    }
                    board = board.child(col);
                }
                board.into_any_element()
            }
            TableView::Chart => {
                let total = filtered.len().max(1) as f32;
                let buckets = [
                    ("in_progress", tr("In progress")),
                    ("todo", tr("Up next")),
                    ("done", tr("Completed")),
                ];
                let mut bars = div().pt(px(8.)).flex().flex_col().gap(px(16.));
                for (bi, (key, label)) in buckets.iter().enumerate() {
                    let n = filtered.iter().filter(|r| r.status == *key).count();
                    let pct = (n as f32 / total).clamp(0.0, 1.0);
                    bars = bars.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(t.text)
                                            .child(label.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(t.muted)
                                            .child(format!("{n}")),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(10.))
                                    .rounded_full()
                                    .bg(t.composer)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .rounded_full()
                                            .bg(t.text.opacity(0.7))
                                            .with_animation(
                                                SharedString::from(format!(
                                                    "attn-bar-{}-{bi}",
                                                    self.anim_gen
                                                )),
                                                Animation::new(Duration::from_millis(
                                                    260 + bi as u64 * 45,
                                                ))
                                                .with_easing(ease_out_quint()),
                                                move |el, d| el.w(gpui::relative(pct * d)),
                                            ),
                                    ),
                            ),
                    );
                }
                bars.into_any_element()
            }
            TableView::Table => {
                let mut col_head = div()
                    .px(px(12.))
                    .py(px(7.))
                    .rounded(px(10.))
                    .bg(t.composer.opacity(0.6))
                    .flex()
                    .items_center()
                    .gap(px(12.));
                col_head = col_head.child(div().w(px(16.)));
                for (ci, col) in cols.iter().enumerate() {
                    let is_sorted = self.table_sort_col == Some(ci);
                    let arrow = if is_sorted {
                        if self.table_sort_desc { " ↓" } else { " ↑" }
                    } else {
                        ""
                    };
                    col_head = col_head.child(
                        div()
                            .id(SharedString::from(format!("attn-col-sort-{ci}")))
                            .flex_1()
                            .min_w(px(90.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .font_weight(if is_sorted {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_sorted { t.text } else { t.muted })
                            .hover(|s| s.text_color(t.text))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.table_sort_col == Some(ci) {
                                    this.table_sort_desc = !this.table_sort_desc;
                                } else {
                                    this.table_sort_col = Some(ci);
                                    this.table_sort_desc = false;
                                }
                                this.bump_anim();
                                cx.notify();
                            }))
                            .child(format!("{col}{arrow}")),
                    );
                }
                col_head = col_head.child(
                    div()
                        .w(px(88.))
                        .text_size(px(12.))
                        .text_color(t.muted)
                        .child(tr("Status")),
                );

                let mut table = div().flex().flex_col().gap(px(3.)).child(col_head);
                let render_row = |row: &AttentionRow, ri: usize, cx: &mut Context<Self>| {
                    let rid = row.id;
                    let r_clone = row.clone();
                    let cells = row.cells();
                    let checked = self.selected_rows.contains(&rid);
                    let anim_ms = 175 + (ri.min(10) as u64) * 20;

                    let mut tr_el = div()
                        .id(SharedString::from(format!("attn-tr-{rid}")))
                        .group("attn-tr")
                        .px(px(12.))
                        .py(px(row_py))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .when(checked, |d| d.bg(t.composer))
                        .hover(|s| s.bg(t.hover))
                        .child(
                            div()
                                .id(SharedString::from(format!("attn-row-sel-{rid}")))
                                .size(px(15.))
                                .rounded(px(5.))
                                .bg(if checked { t.text } else { t.composer })
                                .cursor_pointer()
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.selected_rows.remove(&rid) {
                                        this.selected_rows.insert(rid);
                                    }
                                    cx.notify();
                                }))
                                .when(checked, |d| {
                                    d.child(crate::ui::icon("check", 9., t.canvas))
                                }),
                        );

                    for (idx, _col) in cols.iter().enumerate() {
                        let val = cells.get(idx).cloned().unwrap_or_default();
                        tr_el = tr_el.child(
                            div()
                                .flex_1()
                                .min_w(px(90.))
                                .text_size(px(13.))
                                .text_color(t.text)
                                .truncate()
                                .child(val),
                        );
                    }

                    let st_label = match row.status.as_str() {
                        "done" => tr("Completed"),
                        "in_progress" => tr("In progress"),
                        _ => tr("Up next"),
                    };
                    tr_el
                        .child(
                            div()
                                .id(SharedString::from(format!("attn-row-st-{rid}")))
                                .w(px(72.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(t.muted)
                                .hover(|s| s.text_color(t.text))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cycle_row_status(&r_clone, cx);
                                }))
                                .child(st_label),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("attn-row-del-{rid}")))
                                .w(px(16.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(t.faint)
                                .opacity(0.0)
                                .group_hover("attn-tr", |s| s.opacity(1.0))
                                .hover(|s| s.text_color(t.danger))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_row(rid, cx);
                                }))
                                .child("×"),
                        )
                        .with_animation(
                            SharedString::from(format!("attn-tr-anim-{}-{rid}", self.anim_gen)),
                            Animation::new(Duration::from_millis(anim_ms))
                                .with_easing(ease_out_quint()),
                            |el, d| el.opacity(0.2 + d * 0.8).mt(px((1.0 - d) * 5.0)),
                        )
                };

                if self.table_grouped {
                    let mut ri = 0usize;
                    for (gkey, glabel) in [
                        ("in_progress", tr("In progress")),
                        ("todo", tr("Up next")),
                        ("done", tr("Completed")),
                    ] {
                        let group_rows: Vec<&AttentionRow> = filtered
                            .iter()
                            .copied()
                            .filter(|r| r.status == gkey)
                            .collect();
                        if group_rows.is_empty() {
                            continue;
                        }
                        table = table.child(
                            div()
                                .px(px(12.))
                                .pt(px(10.))
                                .pb(px(4.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.muted)
                                .child(format!("{glabel} · {}", group_rows.len())),
                        );
                        for r in group_rows {
                            table = table.child(render_row(r, ri, cx));
                            ri += 1;
                        }
                    }
                } else {
                    for (ri, r) in filtered.iter().enumerate() {
                        table = table.child(render_row(r, ri, cx));
                    }
                }

                div()
                    .id("attn-table-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(table)
                    .into_any_element()
            }
        };

        let footer_text = if self.selected_rows.is_empty() {
            crate::tf!(
                "Showing {shown} of {total}",
                shown = filtered.len(),
                total = self.rows.len()
            )
        } else {
            crate::tf!(
                "{selected} selected · Showing {shown} of {total}",
                selected = self.selected_rows.len(),
                shown = filtered.len(),
                total = self.rows.len()
            )
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(header)
            .children(filter_panel)
            .child(
                div()
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(14.))
                    .bg(t.composer)
                    .child(self.new_row_input.clone()),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(main_view))
            .child(
                div()
                    .pt(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.faint)
                            .child(footer_text),
                    )
                    .when_some(self.notice.clone(), |d, msg| {
                        d.child(div().text_size(px(12.)).text_color(t.text).child(msg))
                    }),
            )
            .into_any_element()
    }
}

/// Two stacked rounded cards holding the handled count — matches the reference screenshot.
fn stacked_count_card(count: usize, t: Theme) -> impl IntoElement {
    let back_bg = if t.is_dark() {
        gpui::hsla(0., 0., 1., 0.12)
    } else {
        gpui::hsla(0., 0., 0., 0.08)
    };
    let front_bg = if t.is_dark() {
        gpui::hsla(0., 0., 1., 0.16)
    } else {
        gpui::rgb(0xffffff).into()
    };
    let num_color: gpui::Hsla = if t.is_dark() {
        t.text
    } else {
        gpui::rgb(0x1f5c3a).into()
    };

    div()
        .relative()
        .w(px(28.))
        .h(px(28.))
        .mx(px(2.))
        .flex_none()
        // Back stacked card (offset slightly top-right)
        .child(
            div()
                .absolute()
                .left(px(4.))
                .top(px(0.))
                .w(px(22.))
                .h(px(22.))
                .rounded(px(7.))
                .bg(back_bg),
        )
        // Front card with crisp count
        .child(
            div()
                .absolute()
                .left(px(0.))
                .top(px(4.))
                .w(px(23.))
                .h(px(23.))
                .rounded(px(7.))
                .bg(front_bg)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(num_color)
                .child(format!("{count}")),
        )
}

fn seg_group(t: Theme, items: Vec<AnyElement>) -> impl IntoElement {
    div()
        .p(px(3.))
        .rounded_full()
        .bg(t.composer)
        .flex()
        .items_center()
        .gap(px(2.))
        .children(items)
}

fn seg_item(
    id: impl Into<gpui::ElementId>,
    label: String,
    active: bool,
    t: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .px(px(10.))
        .py(px(4.))
        .rounded_full()
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { t.text } else { t.muted })
        .when(active, |d| d.bg(t.canvas))
        .hover(move |s| s.text_color(t.text))
        .on_click(on_click)
        .child(label)
        .into_any_element()
}

fn soft_btn(
    id: impl Into<gpui::ElementId>,
    label: String,
    active: bool,
    t: Theme,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(10.))
        .py(px(5.))
        .rounded_full()
        .cursor_pointer()
        .text_size(px(12.))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { t.text } else { t.muted })
        .when(active, |d| d.bg(t.composer))
        .hover(move |s| s.bg(t.hover).text_color(t.text))
        .on_click(on_click)
        .child(label)
}

impl Render for AttentionState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        let done_count = self.tasks.iter().filter(|x| x.status == "done").count();
        let open_count = self.tasks.len().saturating_sub(done_count);

        let headline = match open_count {
            0 => tr("Nothing needs your attention"),
            1 => tr("1 thing needs your attention"),
            n => crate::tf!("{count} things need your attention", count = n),
        };
        let tail_text = if open_count == 0 {
            tr("today, a pause is an opening")
        } else {
            tr("today")
        };

        let content = match self.tab {
            AttentionTab::Now => self.render_adaptive_list(t, false, cx),
            AttentionTab::History => self.render_adaptive_list(t, true, cx),
            AttentionTab::Pages => self.render_pages(t, cx),
            AttentionTab::Tables => self.render_tables(t, cx),
        };

        let nav_tab = |id: &'static str, label: String, tab: AttentionTab| {
            let active = self.tab == tab;
            div()
                .id(id)
                .px(px(12.))
                .py(px(5.))
                .rounded_full()
                .cursor_pointer()
                .text_size(px(13.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { t.text } else { t.muted })
                .when(active, |d| d.bg(t.composer))
                .hover(|s| s.bg(t.hover).text_color(t.text))
                .on_click(cx.listener(move |this, _, _, cx| this.select_tab(tab, cx)))
                .child(label)
        };

        div()
            .size_full()
            .bg(t.canvas)
            .px(px(36.))
            .pt(px(32.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(22.))
            // Calm editorial header with the 2 stacked rounded cards inline for the handled count
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(21.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text)
                            .child(headline),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.muted)
                            .child(tr("Handled"))
                            .child(stacked_count_card(done_count, t))
                            .child(tail_text),
                    ),
            )
            // Softly rounded tabs (matches Vouy's other tabs, zero borders)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(nav_tab("attn-tab-now", tr("Now"), AttentionTab::Now))
                    .child(nav_tab("attn-tab-history", tr("History"), AttentionTab::History))
                    .child(nav_tab("attn-tab-pages", tr("Pages"), AttentionTab::Pages))
                    .child(nav_tab("attn-tab-tables", tr("Tables"), AttentionTab::Tables)),
            )
            // Main workspace area
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(content)
                    .with_animation(
                        SharedString::from(format!("attn-view-{}", self.anim_gen)),
                        Animation::new(Duration::from_millis(190)).with_easing(ease_out_quint()),
                        |el, d| el.opacity(0.3 + d * 0.7),
                    ),
            )
    }
}
