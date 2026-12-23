//! The panel beside the chat: who is in it, where they work, and one
//! teammate's own settings.

use super::*;
use crate::ui::toggle;

impl VouyApp {
    pub(super) fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let bot = c.selected.as_ref().filter(|_| c.inspector_open).and_then(|id| c.bots.iter().find(|b| b.id == *id));
        let body = match bot {
            Some(bot) => self.render_mate_panel(bot, cx),
            None => self.render_members(cx),
        };
        div().id("crew-details").size_full().overflow_y_scroll().occlude().rounded(px(20.)).bg(t.composer).child(body).into_any_element()
    }

    fn render_members(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let c = &self.crew;
        let title = |s: &str| div().px(px(16.)).pt(px(18.)).pb(px(4.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.muted).child(tr(s));
        let busy = c.chat.typing_bot();
        let working = c.run.as_ref().and_then(|r| r.relay.runner()).map(|m| m.id.clone());
        let rows: Vec<AnyElement> = c
            .bots
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let id = b.id.clone();
                let job = if working.as_deref() == Some(b.id.as_str()) {
                    tr("Working on a team task")
                } else if busy == Some(b.id.as_str()) {
                    tr("Writing")
                } else if Kind::from_id(&b.id).is_some() {
                    tr(&b.role)
                } else {
                    b.role.clone()
                };
                div()
                    .id(("crew-member", i))
                    .mx(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .child(self.head(&b.id, 36., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(13.5)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(b.name.clone()))
                            .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(t.muted).child(job)),
                    )
                    .child(icon("chevron-right", 11., t.faint))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_mate_panel(&id, cx)))
                    .into_any_element()
            })
            .collect();
        let away: Vec<AnyElement> = c
            .saved
            .hidden()
            .into_iter()
            .map(|kind| {
                let id = kind.id();
                div()
                    .mx(px(8.))
                    .px(px(8.))
                    .py(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().opacity(0.5).child(self.head(&id, 30., cx)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(t.muted).child(c.name_of(&id)))
                    .child(button(SharedString::from(format!("crew-return-{}", kind.key())), tr("Bring back"), false, cx).on_click(cx.listener(move |this, _, _, cx| this.bring_back(kind, cx))))
                    .into_any_element()
            })
            .collect();
        let (first, own) = (c.chat.talks_first, c.chat.own_words);
        let row = |title: String, note: String, switch: gpui::Stateful<gpui::Div>| {
            div()
                .px(px(16.))
                .py(px(7.))
                .flex()
                .items_center()
                .gap(px(14.))
                .child(div().flex_1().min_w_0().child(div().text_size(px(13.5)).line_height(px(18.)).text_color(t.text).child(title)).child(div().text_size(px(12.)).line_height(px(16.)).text_color(t.muted).child(note)))
                .child(switch)
        };
        let ids: Vec<String> = c.bots.iter().take(4).map(|b| b.id.clone()).collect();
        let n = c.bots.len();
        div()
            .pb(px(16.))
            .flex()
            .flex_col()
            .child(div().px(px(10.)).pt(px(10.)).flex().justify_end().child(icon_button("crew-details-close", "close", 14., cx, cx.listener(|this, _, _, cx| {
                this.crew.details = false;
                cx.notify();
            }))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(self.heads(&ids, 54., t.composer, cx))
                    .child(div().pt(px(8.)).text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(tr("Crew")))
                    .child(div().pt(px(1.)).text_size(px(12.5)).text_color(t.muted).child(if n == 1 { tr("1 teammate") } else { crate::tf!("{n} teammates", n = n) })),
            )
            .child(title("Teammates"))
            .children(rows)
            .child(
                div()
                    .id("crew-member-add")
                    .mx(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .child(div().size(px(36.)).flex_none().flex().items_center().justify_center().rounded_full().bg(t.hover).child(icon("plus", 16., t.soft)))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(tr("New teammate")))
                    .on_click(cx.listener(|this, _, _, cx| this.add_mate(cx))),
            )
            .when(!away.is_empty(), |d| d.child(title("Removed")).children(away))
            .child(title("Project folder"))
            .child(div().px(px(7.)).flex().child(self.render_project_chip("crew-details-project", cx)))
            .child(title("Messages"))
            .child(row(
                tr("Teammates can write first"),
                tr("When a team task ends or edits wait for a commit. Three a day at most."),
                toggle("crew-first-on", first, cx).on_click(cx.listener(move |this, _, _, cx| this.set_talk_flag("talks_first", !first, cx))),
            ))
            .when(first, |d| {
                d.child(row(
                    tr("In their own words"),
                    tr("The model writes those messages. Each one costs a small call."),
                    toggle("crew-first-own", own, cx).on_click(cx.listener(move |this, _, _, cx| this.set_talk_flag("own_words", !own, cx))),
                ))
            })
            .into_any_element()
    }

    fn render_mate_panel(&self, bot: &BotProfile, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let mate = Mate::of(bot);
        let own = Kind::from_id(&bot.id).is_none();
        let block = |s: &str| div().flex().flex_col().gap(px(6.)).child(div().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(t.muted).child(tr(s)));
        let kinds = Kind::ALL.iter().enumerate().map(|(i, kind)| {
            let (kind, on) = (*kind, mate.kind == *kind);
            div()
                .id(("crew-kind", i))
                .h(px(28.))
                .px(px(11.))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { t.text } else { t.muted })
                .when(on, |d| d.bg(t.selected))
                .when(!on, |d| d.hover(|s| s.bg(t.hover)))
                .child(tr(kind.name()))
                .on_click(cx.listener(move |this, _, _, cx| this.set_mate_kind(kind, cx)))
        });
        let sure = self.crew.confirm_remove;
        let remove = if sure {
            div()
                .p(px(14.))
                .rounded(px(16.))
                .bg(t.hover)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(crate::tf!("Remove {name}?", name = bot.name)))
                .child(div().text_size(px(12.5)).line_height(px(18.)).text_color(t.muted).child(if own { tr("Its settings are deleted. Its messages stay in the chat.") } else { tr("Its messages stay in the chat, and you can bring it back here.") }))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("crew-remove-no", tr("Cancel"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                            this.crew.confirm_remove = false;
                            cx.notify();
                        })))
                        .child(
                            div()
                                .id("crew-remove-yes")
                                .h(px(30.))
                                .px(px(14.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .bg(t.danger)
                                .hover(|s| s.opacity(0.88))
                                .cursor_pointer()
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .child(tr("Remove"))
                                .on_click(cx.listener(|this, _, _, cx| this.remove_mate(cx))),
                        ),
                )
        } else {
            div().flex().child(
                div()
                    .id("crew-remove")
                    .h(px(30.))
                    .ml(px(-8.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.hover))
                    .text_size(px(13.))
                    .text_color(t.danger)
                    .child(icon("trash", 14., t.danger))
                    .child(tr("Remove from crew"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.crew.confirm_remove = true;
                        cx.notify();
                    })),
            )
        };
        div()
            .p(px(16.))
            .pt(px(10.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .mx(px(-6.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(icon_button("crew-panel-back", "arrow-left", 16., cx, cx.listener(|this, _, _, cx| this.close_mate_panel(cx))))
                    .child(icon_button("crew-panel-close", "close", 14., cx, cx.listener(|this, _, _, cx| {
                        this.close_mate_panel(cx);
                        this.crew.details = false;
                    }))),
            )
            .child(
                div()
                    .mt(px(-14.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(self.head_doing(&bot.id, 92., Some(("crew-panel-face".into(), "idle")), cx))
                    .child(div().pt(px(8.)).max_w_full().truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(bot.name.clone()))
                    .child(div().pt(px(1.)).text_center().text_size(px(12.5)).line_height(px(17.)).text_color(t.muted).child(if mate.kind.can_write() { tr("May change files in the project.") } else { tr("Reads only. The engine blocks edits and commands.") })),
            )
            .child(block("Name").child(field(&self.crew.edit_name, cx).bg(t.hover)))
            .when(own, |d| d.child(block("Role").child(field(&self.crew.edit_role, cx).bg(t.hover))).child(block("Works like").child(div().flex().flex_wrap().gap(px(2.)).children(kinds))))
            .child(
                block("Model").child(
                    div()
                        .ml(px(-8.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(self.model_selector(cx).unwrap_or_else(|| div().pl(px(8.)).text_size(px(13.)).text_color(t.soft).child(tr("The default model")).into_any_element()))
                        .when(bot.model.is_some(), |d| d.child(self.fold_button("crew-model-reset", tr("Use default"), cx).on_click(cx.listener(|this, _, _, cx| this.set_crew_model(None, cx))))),
                ),
            )
            .child(block("Extra instructions").child(div().id("crew-extra").min_h(px(64.)).max_h(px(120.)).overflow_y_scroll().px(px(14.)).py(px(9.)).rounded(px(14.)).bg(t.hover).text_size(px(13.)).child(self.crew.edit_extra.clone())))
            .when(crew_pets_enabled() && !self.crew.looks_open, |d| {
                d.child(div().flex().child(button("crew-change-look", tr("Change look"), false, cx).on_click(cx.listener(|this, _, _, cx| {
                    this.crew.looks_open = true;
                    cx.notify();
                }))))
            })
            .when(crew_pets_enabled() && self.crew.looks_open, |d| {
                let look = self.crew.look(bot);
                let app = cx.entity().downgrade();
                let change = std::rc::Rc::new(move |look: String, _: &mut Window, cx: &mut gpui::App| {
                    let _ = app.update(cx, |app, cx| app.dress_mate(look, cx));
                });
                d.child(crate::wardrobe::picker("crew-look", &look, change, cx))
            })
            .children(self.crew.problem.clone().map(|p| div().text_size(px(12.5)).line_height(px(18.)).text_color(t.danger).child(p)))
            .child(remove)
            .into_any_element()
    }
}
