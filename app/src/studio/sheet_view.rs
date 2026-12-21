//! The sheet page: a grid for CSV and TSV files that can be edited, and the
//! same grid for looking at JSON, SQLite and Excel files.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, SharedString, Task, TextAlign, TextRun, Window, canvas, div,
    fill, point, prelude::*, px, size,
};

use super::chart::Chart;
use super::data::{self, Sheet};
use super::file::{self, Loader, Page, Shell, Writer};
use super::formula::{self, Calc, Value};
use super::table::{self, Filter, Key, Table};
use super::ui::{self, Ask, item, popup, tip, tool, word};
use crate::i18n::tr;
use crate::theme::Theme;
use crate::ui::text_input::{Copy, Cut, InputEvent, Paste, SelectAll, Submit, TextInput};

const ROW: f32 = 26.;
const HEAD: f32 = 22.;
const THUMB: f32 = 9.;

/// Where things are, apart from how they look.
#[derive(Clone, Debug, Default)]
struct Geometry {
    w: f32,
    h: f32,
    gutter: f32,
    /// Rows pinned under the column letters.
    frozen: usize,
    total: usize,
    /// Left edge of each column, plus the right edge of the last.
    xs: Vec<f32>,
    sx: f64,
    sy: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Corner,
    Letter(usize),
    /// The right edge of a column, to drag its width.
    Edge(usize),
    Number(usize),
    Cell(usize, usize),
    Thumb,
    Nothing,
}

impl Geometry {
    fn top(&self) -> f32 {
        HEAD + self.frozen as f32 * ROW
    }

    fn body(&self) -> f32 {
        (self.h - self.top()).max(0.)
    }

    fn max_scroll(&self) -> (f64, f64) {
        let tall = (self.total - self.frozen.min(self.total)) as f64 * ROW as f64 + 12.;
        let wide = self.xs.last().copied().unwrap_or(0.) + self.gutter + 24.;
        (((wide - self.w).max(0.)) as f64, (tall - self.body() as f64).max(0.))
    }

    fn clamp(&mut self) {
        let (x, y) = self.max_scroll();
        self.sx = self.sx.clamp(0., x);
        self.sy = self.sy.clamp(0., y);
    }

    fn col_at(&self, x: f32) -> Option<usize> {
        let x = x - self.gutter + self.sx as f32;
        if x < 0. || self.xs.last().is_none_or(|l| x >= *l) { None } else { Some(self.xs.partition_point(|e| *e <= x) - 1) }
    }

    fn row_at(&self, y: f32) -> Option<usize> {
        if y < HEAD {
            return None;
        }
        let r = if y < self.top() { ((y - HEAD) / ROW) as usize } else { self.frozen + (((y - self.top()) as f64 + self.sy) / ROW as f64) as usize };
        (r < self.total).then_some(r)
    }

    fn row_y(&self, r: usize) -> f32 {
        if r < self.frozen { HEAD + r as f32 * ROW } else { self.top() + ((r - self.frozen) as f64 * ROW as f64 - self.sy) as f32 }
    }

    fn cell(&self, r: usize, c: usize) -> (f32, f32, f32, f32) {
        let x = self.xs.get(c).copied().unwrap_or(0.);
        (self.gutter + x - self.sx as f32, self.row_y(r), self.xs.get(c + 1).map_or(80., |n| n - x), ROW)
    }

    fn rows_seen(&self) -> std::ops::Range<usize> {
        let from = self.frozen + (self.sy / ROW as f64) as usize;
        from.min(self.total)..(from + (self.body() / ROW) as usize + 2).min(self.total)
    }

    fn cols_seen(&self) -> std::ops::Range<usize> {
        let n = self.xs.len().saturating_sub(1);
        let (a, b) = (self.sx as f32, self.sx as f32 + self.w - self.gutter);
        let from = self.xs.partition_point(|x| *x <= a).saturating_sub(1);
        from.min(n)..self.xs.partition_point(|x| *x < b).min(n)
    }

    /// Top and height of the scroll thumb, when there is something to scroll.
    fn thumb(&self) -> Option<(f32, f32)> {
        let max = self.max_scroll().1;
        if max <= 0. {
            return None;
        }
        let track = self.body();
        let tall = (track as f64 * track as f64 / (track as f64 + max)).max(28.) as f32;
        Some((self.top() + ((track - tall) as f64 * self.sy / max) as f32, tall))
    }

    fn hit(&self, x: f32, y: f32) -> Hit {
        if let Some((ty, th)) = self.thumb()
            && x > self.w - THUMB - 3.
            && (ty..ty + th).contains(&y)
        {
            return Hit::Thumb;
        }
        if y < HEAD {
            if x < self.gutter {
                return Hit::Corner;
            }
            let at = x - self.gutter + self.sx as f32;
            if let Some(i) = self.xs.iter().skip(1).position(|e| (e - at).abs() < 4.) {
                return Hit::Edge(i);
            }
            return self.col_at(x).map_or(Hit::Nothing, Hit::Letter);
        }
        let Some(r) = self.row_at(y) else { return Hit::Nothing };
        if x < self.gutter {
            return Hit::Number(r);
        }
        self.col_at(x).map_or(Hit::Nothing, |c| Hit::Cell(r, c))
    }

    /// Scrolls just enough to show a cell.
    fn reveal(&mut self, r: usize, c: usize) {
        if r >= self.frozen {
            let y = (r - self.frozen) as f64 * ROW as f64;
            self.sy = self.sy.min(y).max(y + ROW as f64 - self.body() as f64);
        }
        if let (Some(a), Some(b)) = (self.xs.get(c), self.xs.get(c + 1)) {
            self.sx = self.sx.max((b - (self.w - self.gutter)) as f64).min(*a as f64);
        }
        self.clamp();
    }
}

enum Drag {
    Cells,
    Rows,
    Cols,
    Width(usize, f32),
    Thumb(f32),
}

struct Plot {
    label: Option<usize>,
    value: Option<usize>,
    chart: Chart,
    /// The table row behind each point.
    rows: Vec<u32>,
    skipped: usize,
    hover: Option<usize>,
}

pub struct SheetView {
    shell: Shell,
    focus: FocusHandle,
    table: Table,
    calc: Calc,
    names: Vec<String>,
    active: usize,
    header: bool,
    note: Option<String>,
    /// Table rows to show, when a filter or a sort picked them.
    order: Option<Arc<Vec<u32>>>,
    view_sort: Option<(usize, bool)>,
    filter: Entity<TextInput>,
    filtering: bool,
    arrange: Option<Task<()>>,
    widths: Vec<f32>,
    geo: Geometry,
    origin: Rc<Cell<Point<Pixels>>>,
    anchor: (usize, usize),
    head: (usize, usize),
    drag: Option<Drag>,
    editing: bool,
    input: Entity<TextInput>,
    menu: Option<&'static str>,
    plot: Option<Plot>,
    _subs: Vec<gpui::Subscription>,
}

impl EventEmitter<Ask> for SheetView {}

impl Focusable for SheetView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for SheetView {
    type Value = Sheet;
    fn shell(&mut self) -> &mut Shell {
        &mut self.shell
    }
    fn loader(&self) -> Loader<Sheet> {
        let (path, active) = (self.shell.path.clone(), self.active);
        Box::new(move || data::load(&path, active))
    }
    fn adopt(&mut self, s: Sheet, cx: &mut Context<Self>) {
        let same = self.widths.len() >= s.table.cols && !self.widths.is_empty() && self.active == s.active && self.names == s.names;
        self.table = s.table;
        self.names = s.names;
        self.active = s.active;
        self.header = s.header;
        self.note = s.note;
        self.calc.clear();
        self.editing &= same;
        if !same {
            self.measure();
            self.anchor = (0, 0);
            self.head = (0, 0);
            self.geo.sx = 0.;
            self.geo.sy = 0.;
            self.view_sort = None;
        }
        self.order = None;
        self.clamp();
        self.rearrange(cx);
        if let Some(p) = &self.plot {
            let (l, v) = (p.label, p.value);
            let ok = |c: Option<usize>| c.is_none_or(|c| c < self.table.cols);
            let line = p.chart.line;
            if ok(l) && ok(v) && same { self.replot() } else { self.start_plot(line) }
        }
        cx.emit(Ask::Touched(self.shell.path.clone()));
    }
    fn writer(&self) -> Option<Writer> {
        let t = self.table.snapshot();
        Some(Box::new(move || file::encode(&table::write(&t.rows, t.dialect), file::Shape { bom: t.bom, crlf: false })))
    }
}

/// Rows a filter and a sort leave, in order. Runs away from the UI thread.
fn arrange(t: &Table, header: bool, query: &str, sort: Option<(usize, bool)>) -> Option<Vec<u32>> {
    let mut calc = Calc::default();
    let names: Vec<String> = if header { t.rows.first().map(|r| r.cells().map(str::to_string).collect()).unwrap_or_default() } else { (0..t.cols).map(formula::col_name).collect() };
    let filter = Filter::new(query, &names);
    if filter.is_none() && sort.is_none() {
        return None;
    }
    let calc = std::cell::RefCell::new(&mut calc);
    let text = |r: usize, c: usize| -> std::borrow::Cow<'_, str> {
        let s = t.cell(r, c);
        if s.starts_with('=') { shown(calc.borrow_mut().value(t, r, c)).into() } else { s.into() }
    };
    let from = usize::from(header);
    let mut rows: Vec<usize> = (from..t.rows.len()).filter(|r| filter.as_ref().is_none_or(|f| f.hit(t.cols, |c| text(*r, c)))).collect();
    if let Some((c, down)) = sort {
        rows = table::order_by(0..rows.len(), down, |i| Key::of(&text(rows[i], c))).into_iter().map(|i| rows[i]).collect();
    }
    Some(rows.into_iter().map(|r| r as u32).collect())
}

fn shown(v: Value) -> String {
    match v {
        Value::Num(n) => formula::show(n),
        Value::Text(s) => s,
        Value::Blank => String::new(),
        Value::Err(e) => e.into(),
    }
}

/// One line of a cell, short enough to shape quickly.
fn one_line(s: &str) -> String {
    let mut out: String = s.chars().take(160).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if out.len() < s.len() && s.chars().count() > 160 {
        out.push('…');
    }
    out
}

struct Drawn {
    text: SharedString,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    align: TextAlign,
    color: Hsla,
    size: f32,
    bold: bool,
    pinned: bool,
}

impl SheetView {
    pub fn new(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| TextInput::new("Filter, or try price>10", cx).translated());
        let input = cx.new(|cx| TextInput::new("", cx));
        let subs = vec![cx.subscribe(&filter, |this, _, _: &InputEvent, cx| this.rearrange(cx))];
        let mut this = Self {
            shell: Shell::new(path),
            focus: cx.focus_handle(),
            table: Table::default(),
            calc: Calc::default(),
            names: vec![],
            active: usize::MAX,
            header: false,
            note: None,
            order: None,
            view_sort: None,
            filter,
            filtering: false,
            arrange: None,
            widths: vec![],
            geo: Geometry::default(),
            origin: Rc::default(),
            anchor: (0, 0),
            head: (0, 0),
            drag: None,
            editing: false,
            input,
            menu: None,
            plot: None,
            _subs: subs,
        };
        file::open(&mut this, cx);
        this
    }

    pub fn finish(&mut self, cx: &mut Context<Self>) {
        self.commit(0, 0, cx);
    }

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.is_focused(window) || self.input.focus_handle(cx).is_focused(window) || self.filter.focus_handle(cx).is_focused(window)
    }

    fn editable(&self) -> bool {
        self.shell.editable()
    }

    /// Rows on screen, counting the empty one at the end that adds a row.
    fn total(&self) -> usize {
        match &self.order {
            Some(o) => o.len() + usize::from(self.header),
            None => self.table.rows.len() + usize::from(self.editable()),
        }
    }

    fn cols(&self) -> usize {
        self.table.cols + usize::from(self.editable() && self.table.cols < table::MAX_COLS)
    }

    /// The table row behind a row on screen.
    fn row(&self, view: usize) -> usize {
        match &self.order {
            Some(o) if self.header && view == 0 => o.first().map_or(0, |_| 0),
            Some(o) => o.get(view - usize::from(self.header)).map_or(usize::MAX, |r| *r as usize),
            None => view,
        }
    }

    fn value(&mut self, r: usize, c: usize) -> String {
        if self.table.cell(r, c).starts_with('=') { shown(self.calc.value(&self.table, r, c)) } else { self.table.cell(r, c).to_string() }
    }

    fn measure(&mut self) {
        let cols = self.table.cols + 1;
        self.widths = (0..cols)
            .map(|c| {
                let rows = &self.table.rows;
                let longest = rows.iter().take(200).chain(rows.iter().skip(200).rev().take(100)).map(|r| r.cell(c).chars().take(60).map(|c| if c.is_ascii() { 1. } else { 1.6 }).sum::<f32>()).fold(0., f32::max);
                (longest * 7.2 + 22.).clamp(72., 260.)
            })
            .collect();
    }

    fn clamp(&mut self) {
        let (rows, cols) = (self.total().max(1), self.cols().max(1));
        while self.widths.len() < cols {
            self.widths.push(88.);
        }
        for p in [&mut self.anchor, &mut self.head] {
            p.0 = p.0.min(rows - 1);
            p.1 = p.1.min(cols - 1);
        }
        self.geo.total = self.total();
        self.geo.frozen = usize::from(self.header && !self.table.rows.is_empty());
        self.geo.gutter = 18. + self.table.rows.len().max(99).ilog10() as f32 * 7. + 7.;
        let mut x = 0.;
        self.geo.xs = std::iter::once(0.)
            .chain(self.widths.iter().take(cols).map(|w| {
                x += w;
                x
            }))
            .collect();
        self.geo.clamp();
    }

    fn rearrange(&mut self, cx: &mut Context<Self>) {
        let query = if self.filtering { self.filter.read(cx).text().trim().to_string() } else { String::new() };
        if query.is_empty() && self.view_sort.is_none() {
            self.arrange = None;
            if self.order.take().is_some() {
                self.clamp();
                self.replot();
                cx.notify();
            }
            return;
        }
        let (t, header, sort) = (self.table.snapshot(), self.header, self.view_sort);
        self.arrange = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(90)).await;
            let order = cx.background_executor().spawn(async move { arrange(&t, header, &query, sort) }).await;
            let _ = this.update(cx, |this, cx| {
                this.order = order.map(Arc::new);
                this.clamp();
                this.replot();
                cx.notify();
            });
        }));
    }

    fn changed(&mut self, reshaped: bool, cx: &mut Context<Self>) {
        self.calc.clear();
        if reshaped && self.order.take().is_some() {
            self.rearrange(cx);
        }
        self.clamp();
        self.replot();
        file::edited(self, cx);
    }

    fn block(&self) -> (RangeInclusive<usize>, RangeInclusive<usize>) {
        let (a, b) = (self.anchor, self.head);
        (a.0.min(b.0)..=a.0.max(b.0), a.1.min(b.1)..=a.1.max(b.1))
    }

    fn select(&mut self, at: (usize, usize), extend: bool, cx: &mut Context<Self>) {
        self.head = at;
        if !extend {
            self.anchor = at;
        }
        self.clamp();
        let (r, c) = self.head;
        self.geo.reveal(r, c);
        cx.notify();
    }

    fn step(&mut self, dr: isize, dc: isize, extend: bool, cx: &mut Context<Self>) {
        let r = self.head.0.saturating_add_signed(dr).min(self.total().saturating_sub(1));
        let c = self.head.1.saturating_add_signed(dc).min(self.cols().saturating_sub(1));
        self.select((r, c), extend, cx);
    }

    fn edit(&mut self, start: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let r = self.row(self.head.0);
        if !self.editable() || r == usize::MAX {
            return;
        }
        self.anchor = self.head;
        let text = start.unwrap_or_else(|| self.table.cell(r, self.head.1).to_string());
        self.input.update(cx, |i, cx| i.set_text(text, cx));
        self.editing = true;
        self.geo.reveal(self.head.0, self.head.1);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn commit(&mut self, dr: isize, dc: isize, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.editing) {
            return;
        }
        let text = self.input.read(cx).text().to_string();
        let (r, c) = (self.row(self.head.0), self.head.1);
        if r != usize::MAX && self.table.set(vec![(r, c, text)]) {
            self.changed(false, cx);
        }
        self.step(dr, dc, false, cx);
    }

    fn put(&mut self, edits: Vec<(usize, usize, String)>, cx: &mut Context<Self>) {
        let edits = edits.into_iter().map(|(r, c, s)| (self.row(r), c, s)).filter(|e| e.0 != usize::MAX).collect();
        if self.editable() && self.table.set(edits) {
            self.changed(false, cx);
        }
    }

    fn erase(&mut self, cx: &mut Context<Self>) {
        let (rows, cols) = self.block();
        let last = self.table.cols;
        let edits = rows.flat_map(|r| cols.clone().take_while(|c| *c < last).map(move |c| (r, c, String::new())).collect::<Vec<_>>()).collect();
        self.put(edits, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (rows, cols) = self.block();
        let mut out = String::new();
        for r in rows {
            let r = self.row(r);
            if r >= self.table.rows.len() {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            for c in cols.clone() {
                if c > *cols.start() {
                    out.push('\t');
                }
                let v = self.value(r, c);
                if v.contains(['\t', '\n', '"']) { out.push_str(&format!("\"{}\"", v.replace('"', "\"\""))) } else { out.push_str(&v) }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(out));
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else { return };
        let (rows, ..) = table::parse(&text, '\t');
        let (at, cols) = self.block();
        let (r0, c0) = (*at.start(), *cols.start());
        let room = if self.order.is_some() { self.total().saturating_sub(r0) } else { usize::MAX };
        let edits: Vec<_> = rows.iter().take(room).enumerate().flat_map(|(i, row)| row.cells().enumerate().map(move |(j, s)| (r0 + i, c0 + j, s.to_string())).collect::<Vec<_>>()).collect();
        let far = edits.iter().map(|e| (e.0, e.1)).fold((r0, c0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        // Rows past the end have no place on screen yet, so name them directly.
        let edits: Vec<_> = edits.into_iter().map(|(r, c, s)| (if self.order.is_some() { self.row(r) } else { r }, c, s)).collect();
        if self.editable() && self.table.set(edits) {
            self.changed(false, cx);
            self.anchor = (r0, c0);
            self.head = far;
            self.clamp();
        }
    }

    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.editable() && let Some(at) = if redo { self.table.redo() } else { self.table.undo() } {
            self.changed(true, cx);
            if self.order.is_none() {
                self.select((at, self.head.1), false, cx);
            }
        }
    }

    fn sort(&mut self, down: bool, cx: &mut Context<Self>) {
        let c = self.head.1;
        if !self.editable() {
            // Nothing to write, so only the view is put in order.
            self.view_sort = if self.view_sort == Some((c, down)) { None } else { Some((c, down)) };
            self.rearrange(cx);
            return;
        }
        let snap = self.table.snapshot();
        let calc = std::cell::RefCell::new(&mut self.calc);
        let keys = |r: usize| {
            let s = snap.cell(r, c);
            if s.starts_with('=') { Key::of(&shown(calc.borrow_mut().value(&snap, r, c))) } else { Key::of(s) }
        };
        self.table.sort(down, self.header, keys);
        self.changed(true, cx);
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(0, 0, cx);
        window.focus(&self.focus, cx);
        let p = e.position - self.origin.get();
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        let (rows, cols) = (self.total(), self.cols());
        match self.geo.hit(x, y) {
            Hit::Cell(r, c) => {
                self.select((r, c), e.modifiers.shift, cx);
                if e.click_count == 2 {
                    self.edit(None, window, cx);
                } else {
                    self.drag = Some(Drag::Cells);
                }
            }
            Hit::Number(r) => {
                self.anchor = (if e.modifiers.shift { self.anchor.0 } else { r }, 0);
                self.head = (r, cols.saturating_sub(1));
                self.drag = Some(Drag::Rows);
            }
            Hit::Letter(c) => {
                self.anchor = (0, if e.modifiers.shift { self.anchor.1 } else { c });
                self.head = (rows.saturating_sub(1), c);
                self.drag = Some(Drag::Cols);
            }
            Hit::Edge(c) => self.drag = Some(Drag::Width(c, x - self.widths[c])),
            Hit::Thumb => self.drag = self.geo.thumb().map(|(ty, _)| Drag::Thumb(y - ty)),
            Hit::Corner => self.select_all(cx),
            Hit::Nothing => {}
        }
        cx.notify();
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.anchor = (0, 0);
        self.head = (self.total().saturating_sub(1), self.cols().saturating_sub(1));
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = &self.drag else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let p = e.position - self.origin.get();
        let (x, y) = (f32::from(p.x), f32::from(p.y));
        let g = &mut self.geo;
        // Past an edge, follow the pointer.
        let (row, col) = (
            g.row_at(y.clamp(HEAD, (g.h - 1.).max(HEAD))).unwrap_or(g.total.saturating_sub(1)),
            g.col_at(x.clamp(g.gutter, (g.w - 1.).max(g.gutter))).unwrap_or(g.xs.len().saturating_sub(2)),
        );
        match *drag {
            Drag::Cells => {
                if (row, col) != self.head {
                    self.select((row, col), true, cx);
                }
            }
            Drag::Rows => self.head.0 = row,
            Drag::Cols => self.head.1 = col,
            Drag::Width(c, from) => {
                self.widths[c] = (x - from).clamp(36., 640.);
                self.clamp();
            }
            Drag::Thumb(from) => {
                if let Some((_, tall)) = g.thumb() {
                    g.sy = ((y - from - g.top()) / (g.body() - tall).max(1.)) as f64 * g.max_scroll().1;
                    g.clamp();
                }
            }
        }
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut d = e.delta.pixel_delta(px(ROW));
        if e.modifiers.shift && d.x == px(0.) {
            std::mem::swap(&mut d.x, &mut d.y);
        }
        let before = (self.geo.sx, self.geo.sy);
        self.geo.sx -= f32::from(d.x) as f64;
        self.geo.sy -= f32::from(d.y) as f64;
        self.geo.clamp();
        cx.stop_propagation();
        if before != (self.geo.sx, self.geo.sy) {
            cx.notify();
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let m = e.keystroke.modifiers;
        let (cmd, shift) = (m.secondary(cx), m.shift);
        let far = 1 << 40;
        let page = (self.geo.body() / ROW) as isize - 1;
        match e.keystroke.key.as_str() {
            "up" => self.step(if cmd { -far } else { -1 }, 0, shift, cx),
            "down" => self.step(if cmd { far } else { 1 }, 0, shift, cx),
            "left" => self.step(0, if cmd { -far } else { -1 }, shift, cx),
            "right" => self.step(0, if cmd { far } else { 1 }, shift, cx),
            "pageup" => self.step(-page, 0, shift, cx),
            "pagedown" => self.step(page, 0, shift, cx),
            "home" => self.step(if cmd { -far } else { 0 }, -far, shift, cx),
            "end" => self.step(if cmd { far } else { 0 }, far, shift, cx),
            "tab" => self.step(0, if shift { -1 } else { 1 }, false, cx),
            "enter" if !cmd => {
                if self.editable() { self.edit(None, window, cx) } else { self.step(1, 0, false, cx) }
            }
            "f2" => self.edit(None, window, cx),
            "escape" => self.select(self.head, false, cx),
            "backspace" | "delete" if !cmd => self.erase(cx),
            "z" if cmd => self.undo(shift, cx),
            "y" if cmd => self.undo(true, cx),
            "c" if cmd => self.copy(cx),
            "x" if cmd => {
                self.copy(cx);
                self.erase(cx);
            }
            "v" if cmd => self.paste(cx),
            "a" if cmd => self.select_all(cx),
            "s" if cmd => file::save(self, false, cx),
            _ if !cmd && !m.control && !m.platform => {
                let Some(c) = e.keystroke.key_char.clone().filter(|c| !c.chars().any(char::is_control)) else { return };
                self.edit(Some(c), window, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Everything the grid shows right now, as text and places.
    fn draw(&mut self, t: &Theme) -> Vec<Drawn> {
        let (rows, cols) = (self.geo.rows_seen(), self.geo.cols_seen());
        let (sel_r, sel_c) = self.block();
        let mut out = vec![];
        let on = |a: bool| if a { t.text } else { t.faint };
        for c in cols.clone() {
            let (x, _, w, _) = self.geo.cell(0, c);
            let arrow = match self.view_sort {
                Some((s, down)) if s == c => if down { " ↓" } else { " ↑" },
                _ => "",
            };
            out.push(Drawn { text: format!("{}{arrow}", formula::col_name(c)).into(), x, y: 0., w, h: HEAD, align: TextAlign::Center, color: on(sel_c.contains(&c)), size: 10.5, bold: false, pinned: true });
        }
        // A heading lines up with the numbers under it.
        let mut heads = vec![];
        for c in cols.clone().filter(|_| self.geo.frozen > 0) {
            let first = (self.geo.frozen..self.table.rows.len().min(self.geo.frozen + 6)).find(|r| !self.table.cell(*r, c).is_empty());
            if first.is_some_and(|r| formula::number(self.table.cell(r, c)).is_some() || matches!(self.calc.value(&self.table, r, c), Value::Num(_))) {
                heads.push(c);
            }
        }
        for r in (0..self.geo.frozen).chain(rows) {
            let row = self.row(r);
            let pinned = r < self.geo.frozen;
            let y = self.geo.row_y(r);
            if row == usize::MAX {
                continue;
            }
            out.push(Drawn { text: (row + 1).to_string().into(), x: 0., y, w: self.geo.gutter - 6., h: ROW, align: TextAlign::Right, color: on(sel_r.contains(&r)), size: 10.5, bold: false, pinned });
            for c in cols.clone() {
                let raw = self.table.cell(row, c);
                if raw.is_empty() {
                    continue;
                }
                let formula = raw.len() > 1 && raw.starts_with('=');
                let (text, number, bad) = if formula {
                    let v = self.calc.value(&self.table, row, c);
                    (one_line(&shown(v.clone())), matches!(v, Value::Num(_)), matches!(v, Value::Err(_)))
                } else {
                    (one_line(raw), formula::number(raw).is_some() || (pinned && heads.contains(&c)), false)
                };
                let (x, _, w, _) = self.geo.cell(r, c);
                out.push(Drawn {
                    text: text.into(),
                    x: x + 8.,
                    y,
                    w: w - 16.,
                    h: ROW,
                    align: if number { TextAlign::Right } else { TextAlign::Left },
                    color: if bad { t.danger } else if pinned { t.text } else { t.soft },
                    size: 12.5,
                    bold: pinned,
                    pinned,
                });
            }
        }
        out
    }

    /// Sum, average and count of the chosen numbers.
    fn tally(&mut self) -> Option<String> {
        let (rows, cols) = self.block();
        let cells = (rows.end() - rows.start() + 1).saturating_mul(cols.end() - cols.start() + 1);
        if cells < 2 || cells > 200_000 {
            return None;
        }
        let (mut n, mut sum) = (0usize, 0.);
        for r in rows {
            let r = self.row(r);
            for c in cols.clone() {
                let s = self.table.cell(r, c);
                let v = if s.starts_with('=') { if let Value::Num(n) = self.calc.value(&self.table, r, c) { Some(n) } else { None } } else { formula::number(s) };
                if let Some(v) = v {
                    n += 1;
                    sum += v;
                }
            }
        }
        (n > 1).then(|| crate::tf!("Sum {sum}, average {average}, {count} numbers", sum = formula::show(sum), average = formula::show((sum / n as f64 * 1e4).round() / 1e4), count = n))
    }

    fn start_plot(&mut self, line: bool) {
        let (label, value) = data::guess_axes(&self.table.rows, self.table.cols, self.header);
        self.plot = Some(Plot { label, value, chart: Chart { values: vec![], line }, rows: vec![], skipped: 0, hover: None });
        self.replot();
    }

    fn replot(&mut self) {
        let Some(mut p) = self.plot.take() else { return };
        p.rows.clear();
        p.chart.values.clear();
        p.skipped = 0;
        p.hover = None;
        if let Some(c) = p.value {
            for v in usize::from(self.header)..self.total().min(100_000) {
                let r = self.row(v);
                if r >= self.table.rows.len() {
                    continue;
                }
                let s = self.table.cell(r, c);
                let n = if s.starts_with('=') { if let Value::Num(n) = self.calc.value(&self.table, r, c) { Some(n) } else { None } } else { formula::number(s) };
                match n.filter(|n| n.is_finite()) {
                    Some(n) => {
                        p.rows.push(r as u32);
                        p.chart.values.push(n);
                    }
                    None => p.skipped += 1,
                }
            }
        }
        self.plot = Some(p);
    }

    fn col_title(&self, c: usize) -> String {
        let name = if self.header { one_line(self.table.cell(0, c)) } else { String::new() };
        if name.trim().is_empty() { formula::col_name(c) } else { name }
    }

    fn render_plot(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::get(cx);
        let p = self.plot.as_ref()?;
        let (label, value, line, hover) = (p.label, p.value, p.chart.line, p.hover);
        let width = self.geo.w;
        let fits = p.chart.fits(width);
        let read = match hover {
            Some(i) => {
                let r = p.rows[i] as usize;
                let name = label.map_or_else(|| (r + 1).to_string(), |c| one_line(self.table.cell(r, c)));
                format!("{name}  {}", formula::show(p.chart.values[i]))
            }
            None if p.chart.values.is_empty() => tr("Pick a column with numbers"),
            None if fits < p.chart.values.len() => crate::tf!("First {n} of {total} rows. Drag the panel wider for more", n = fits, total = p.chart.values.len()),
            None if p.skipped > 0 => crate::tf!("{n} rows without a number left out", n = p.skipped),
            None => String::new(),
        };
        let pick = |id: &'static str, now: Option<usize>, cx: &mut Context<Self>| {
            let open = self.menu == Some(id);
            let title = now.map_or_else(|| tr("Row number"), |c| self.col_title(c));
            let items = open.then(|| {
                let mut v = vec![];
                if id == "ch-x" {
                    v.push(item("ch-none", tr("Row number"), now.is_none(), cx, |this: &mut Self, _, cx| {
                        this.menu = None;
                        if let Some(p) = &mut this.plot { p.label = None }
                        cx.notify();
                    }));
                }
                for c in 0..self.table.cols.min(100) {
                    v.push(item((id, c), self.col_title(c), now == Some(c), cx, move |this: &mut Self, _, cx| {
                        this.menu = None;
                        if let Some(p) = &mut this.plot {
                            if id == "ch-x" { p.label = Some(c) } else { p.value = Some(c) }
                        }
                        this.replot();
                        cx.notify();
                    }));
                }
                v
            });
            div()
                .relative()
                .child(word(SharedString::from(format!("{id}-b")), title, open, cx).max_w(px(130.)).overflow_hidden().whitespace_nowrap().on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = if this.menu == Some(id) { None } else { Some(id) };
                    cx.notify();
                })))
                .children(items.map(|i| popup(id, i, |this: &mut Self| this.menu = None, cx)))
        };
        let (y, x) = (pick("ch-y", value, cx), pick("ch-x", label, cx));
        let entity = cx.entity();
        let kind = |id: &'static str, name: String, on: bool, line: bool, cx: &mut Context<Self>| {
            word(id, name, on, cx).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = &mut this.plot {
                    p.chart.line = line;
                    p.hover = None;
                }
                cx.notify();
            }))
        };
        Some(
            div()
                .flex_none()
                .h(px(236.))
                .flex()
                .flex_col()
                .bg(t.code_bg)
                .child(
                    div()
                        .px(px(8.))
                        .pt(px(6.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(2.))
                        .child(kind("ch-bar", tr("Bars"), !line, false, cx))
                        .child(kind("ch-line", tr("Line"), line, true, cx))
                        .child(div().w(px(8.)))
                        .child(y)
                        .child(div().text_size(px(12.)).text_color(t.muted).child(tr("by")))
                        .child(x),
                )
                .child(div().h(px(18.)).px(px(16.)).truncate().text_size(px(11.5)).text_color(if hover.is_some() { t.text } else { t.muted }).child(read))
                .child(
                    div()
                        .id("ch-plot")
                        .flex_1()
                        .min_h_0()
                        .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                            let (x, w) = (f32::from(e.position.x - this.origin.get().x), this.geo.w);
                            if let Some(p) = &mut this.plot {
                                let h = p.chart.at(x, w);
                                if h != p.hover {
                                    p.hover = h;
                                    cx.notify();
                                }
                            }
                        }))
                        .on_hover(cx.listener(|this, on: &bool, _, cx| {
                            if let Some(p) = this.plot.as_mut().filter(|_| !on) {
                                p.hover = None;
                                cx.notify();
                            }
                        }))
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |b, _, window, cx| {
                                    entity.clone().update(cx, |v, cx| {
                                        let Some(p) = v.plot.take() else { return };
                                        let name = |i: usize| p.label.map_or_else(|| (p.rows[i] + 1).to_string(), |c| v.table.cell(p.rows[i] as usize, c).to_string());
                                        p.chart.paint(b, p.hover, name, window, cx);
                                        v.plot = Some(p);
                                    });
                                },
                            )
                            .size_full(),
                        ),
                )
                .into_any_element(),
        )
    }

    fn tools(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.shell.state != file::State::Ready {
            return vec![];
        }
        let mut out = vec![];
        if self.names.len() > 1 {
            let open = self.menu == Some("sh-names");
            let items = open.then(|| {
                self.names
                    .iter()
                    .enumerate()
                    .map(|(i, n)| {
                        item(("sh-n", i), n.clone(), i == self.active, cx, move |this: &mut Self, _, cx| {
                            this.menu = None;
                            this.active = i;
                            this.widths.clear();
                            file::reload(this, cx);
                            cx.notify();
                        })
                    })
                    .collect::<Vec<_>>()
            });
            out.push(
                div()
                    .relative()
                    .child(word("sh-name", self.names[self.active].clone(), open, cx).max_w(px(130.)).overflow_hidden().whitespace_nowrap().on_click(cx.listener(|this, _, _, cx| {
                        this.menu = if this.menu == Some("sh-names") { None } else { Some("sh-names") };
                        cx.notify();
                    })))
                    .children(items.map(|i| popup("sh-names", i, |this: &mut Self| this.menu = None, cx)))
                    .into_any_element(),
            );
        }
        out.push(
            tool("sh-find", "search", self.filtering, cx)
                .tooltip(tip(tr("Filter rows")))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.filtering = !this.filtering;
                    if this.filtering { window.focus(&this.filter.focus_handle(cx), cx) } else { window.focus(&this.focus, cx) }
                    this.rearrange(cx);
                    cx.notify();
                }))
                .into_any_element(),
        );
        out.push(
            tool("sh-chart", "usage", self.plot.is_some(), cx)
                .tooltip(tip(tr("Chart")))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.plot.take().is_none() {
                        this.start_plot(false);
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
        let open = self.menu == Some("sh-more");
        let edit = self.editable();
        let items = open.then(|| {
            let mut v = vec![];
            let mut add = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, f: fn(&mut Self, &mut Context<Self>)| {
                v.push(item(id, tr(label), on, cx, move |this: &mut Self, window, cx| {
                    this.menu = None;
                    window.focus(&this.focus, cx);
                    f(this, cx);
                    cx.notify();
                }))
            };
            let sorted = |down| self.view_sort == Some((self.head.1, down));
            add("m-up", "Sort by this column, A to Z", sorted(false), cx, |t, cx| t.sort(false, cx));
            add("m-down", "Sort by this column, Z to A", sorted(true), cx, |t, cx| t.sort(true, cx));
            if edit {
                add("m-ra", "Add a row above", false, cx, |t, cx| t.add_row(0, cx));
                add("m-rb", "Add a row below", false, cx, |t, cx| t.add_row(1, cx));
                add("m-cl", "Add a column before", false, cx, |t, cx| t.add_col(0, cx));
                add("m-cr", "Add a column after", false, cx, |t, cx| t.add_col(1, cx));
                add("m-dr", "Delete rows", false, cx, |t, cx| t.drop_rows(cx));
                add("m-dc", "Delete columns", false, cx, |t, cx| t.drop_cols(cx));
                add("m-undo", "Undo", false, cx, |t, cx| t.undo(false, cx));
                add("m-redo", "Redo", false, cx, |t, cx| t.undo(true, cx));
            }
            add("m-head", "First row is a header", self.header, cx, |t, cx| {
                t.header = !t.header;
                t.order = None;
                t.clamp();
                t.rearrange(cx);
                t.replot();
            });
            v
        });
        out.push(
            div()
                .relative()
                .child(tool("sh-more", "more", open, cx).on_click(cx.listener(|this, _, _, cx| {
                    this.commit(0, 0, cx);
                    this.menu = if this.menu == Some("sh-more") { None } else { Some("sh-more") };
                    cx.notify();
                })))
                .children(items.map(|i| popup("sh-menu", i, |this: &mut Self| this.menu = None, cx)))
                .into_any_element(),
        );
        out
    }

    fn add_row(&mut self, after: usize, cx: &mut Context<Self>) {
        let r = self.row(self.head.0);
        if r == usize::MAX || r > self.table.rows.len() {
            return;
        }
        self.table.insert_row((r + after).min(self.table.rows.len()));
        self.changed(true, cx);
        self.step(after as isize, 0, false, cx);
    }

    fn add_col(&mut self, after: usize, cx: &mut Context<Self>) {
        let c = (self.head.1 + after).min(self.table.cols);
        self.table.insert_col(c);
        self.widths.insert(c.min(self.widths.len()), 88.);
        self.changed(true, cx);
        self.step(0, after as isize, false, cx);
    }

    fn drop_rows(&mut self, cx: &mut Context<Self>) {
        let (rows, _) = self.block();
        let mut picked: Vec<usize> = rows.map(|r| self.row(r)).filter(|r| *r < self.table.rows.len()).collect();
        picked.sort_unstable();
        // A filter can leave gaps, so remove each run on its own, last first.
        let mut runs: Vec<(usize, usize)> = vec![];
        for r in picked {
            match runs.last_mut() {
                Some((at, n)) if *at + *n == r => *n += 1,
                _ => runs.push((r, 1)),
            }
        }
        if runs.is_empty() {
            return;
        }
        for (at, n) in runs.into_iter().rev() {
            self.table.delete_rows(at, n);
        }
        self.changed(true, cx);
        self.select((*self.block().0.start(), self.head.1), false, cx);
    }

    fn drop_cols(&mut self, cx: &mut Context<Self>) {
        let (_, cols) = self.block();
        let (at, n) = (*cols.start(), cols.end() - cols.start() + 1);
        self.table.delete_cols(at, n);
        self.widths.drain(at.min(self.widths.len())..(at + n).min(self.widths.len()));
        self.changed(true, cx);
        self.select((self.head.0, at), false, cx);
    }

    fn render_grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::get(cx);
        let entity = cx.entity();
        let editor = self.editing.then(|| {
            let (x, y, w, _) = self.geo.cell(self.head.0, self.head.1);
            let x = x.max(0.);
            let w = w.max(170.).min((self.geo.w - x).max(80.));
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(ROW))
                .px(px(7.))
                .flex()
                .items_center()
                .bg(t.menu)
                .rounded(px(4.))
                .shadow_md()
                .occlude()
                .capture_action(cx.listener(|this, _: &Submit, window, cx| {
                    cx.stop_propagation();
                    this.commit(1, 0, cx);
                    window.focus(&this.focus, cx);
                }))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    match e.keystroke.key.as_str() {
                        "tab" => this.commit(0, if e.keystroke.modifiers.shift { -1 } else { 1 }, cx),
                        "escape" => this.editing = false,
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(self.input.clone())
        });
        div()
            .id("sheet-grid")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                this.copy(cx);
                this.erase(cx);
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .on_scroll(cx.listener(Self::wheel))
            .on_action(cx.listener(|this, _: &crate::extras::FindInTask, window, cx| {
                this.filtering = true;
                window.focus(&this.filter.focus_handle(cx), cx);
                cx.notify();
            }))
            .child(
                canvas(
                    {
                        let entity = entity.clone();
                        move |b: Bounds<Pixels>, _, cx| {
                            entity.update(cx, |v, _| {
                                v.origin.set(b.origin);
                                (v.geo.w, v.geo.h) = (b.size.width.into(), b.size.height.into());
                                v.clamp();
                                v.draw(&t)
                            })
                        }
                    },
                    move |b, cells, window, cx| {
                        let v = entity.read(cx);
                        let (g, focused) = (v.geo.clone(), v.focus.is_focused(window) || v.editing);
                        let (rows, cols) = v.block();
                        let head = v.head;
                        paint(b, &g, cells, (rows, cols, head, focused), &t, window, cx);
                    },
                )
                .size_full(),
            )
            .children(editor)
            .into_any_element()
    }
}

type Selection = (RangeInclusive<usize>, RangeInclusive<usize>, (usize, usize), bool);

fn paint(b: Bounds<Pixels>, g: &Geometry, cells: Vec<Drawn>, sel: Selection, t: &Theme, window: &mut Window, cx: &mut gpui::App) {
    let rect = |x: f32, y: f32, w: f32, h: f32| Bounds::new(b.origin + point(px(x), px(y)), size(px(w), px(h)));
    let mask = |r: Bounds<Pixels>| Some(gpui::ContentMask { bounds: r });
    let mut hair = t.line_strong;
    hair.a *= 0.42;
    let font = window.text_style().font();
    let right = (g.gutter + g.xs.last().copied().unwrap_or(0.) - g.sx as f32).min(g.w);
    let (sr, sc, head, focused) = sel;
    let place = |r: usize, c: usize| g.cell(r, c);
    let band = |window: &mut Window, frozen: bool| {
        let rows: Vec<usize> = if frozen { (0..g.frozen).collect() } else { g.rows_seen().collect() };
        for r in rows {
            let y = g.row_y(r);
            if sr.contains(&r) && (sr.start() != sr.end() || sc.start() != sc.end()) {
                let (x0, ..) = place(r, *sc.start());
                let (x1, _, w1, _) = place(r, *sc.end());
                window.paint_quad(fill(rect(x0, y, x1 + w1 - x0, ROW), t.hover));
            }
            window.paint_quad(fill(rect(g.gutter, y + ROW - 1., right - g.gutter, 1.), hair));
        }
        if (head.0 < g.frozen) == frozen {
            let (x, y, w, h) = place(head.0, head.1);
            let c = if focused { t.accent } else { t.faint };
            window.paint_quad(gpui::outline(rect(x, y - 1., w, h + 1.), c, gpui::BorderStyle::Solid).corner_radii(px(3.)));
        }
    };
    let text = |d: &Drawn, window: &mut Window, cx: &mut gpui::App| {
        if d.w <= 2. || d.x > g.w || d.x + d.w < 0. {
            return;
        }
        let mut font = font.clone();
        if d.bold {
            font.weight = gpui::FontWeight::MEDIUM;
        }
        let run = TextRun { len: d.text.len(), font, color: d.color, background_color: None, underline: None, strikethrough: None };
        let l = window.text_system().shape_line(d.text.clone(), px(d.size), &[run], None);
        let lw = f32::from(l.width());
        let x = match d.align {
            // Numbers that don't fit keep their first digits in view.
            TextAlign::Right if lw <= d.w => d.x + d.w - lw,
            TextAlign::Center => d.x + (d.w - lw) / 2.,
            _ => d.x,
        };
        window.with_content_mask(mask(rect(d.x, d.y, d.w + 1., d.h)), |window| {
            let _ = l.paint(b.origin + point(px(x), px(d.y + (d.h - 18.) / 2.)), px(18.), TextAlign::Left, None, window, cx);
        });
    };
    let is_side = |d: &Drawn| d.size < 11.;
    let body = rect(g.gutter, g.top(), g.w - g.gutter, g.body());
    window.with_content_mask(mask(body), |window| {
        band(window, false);
        cells.iter().filter(|d| !d.pinned && !is_side(d)).for_each(|d| text(d, window, cx));
    });
    window.with_content_mask(mask(rect(0., g.top(), g.gutter, g.body())), |window| cells.iter().filter(|d| !d.pinned && is_side(d)).for_each(|d| text(d, window, cx)));
    window.with_content_mask(mask(rect(g.gutter, 0., g.w - g.gutter, g.top())), |window| {
        if g.frozen > 0 {
            window.paint_quad(fill(rect(g.gutter, HEAD, right - g.gutter, ROW), t.code_bg));
        }
        band(window, true);
        cells.iter().filter(|d| d.pinned && d.x >= 1. - g.sx as f32 && !(is_side(d) && d.y > 0.)).for_each(|d| text(d, window, cx));
    });
    cells.iter().filter(|d| d.pinned && is_side(d) && d.y > 0.).for_each(|d| text(d, window, cx));
    if let Some((y, h)) = g.thumb() {
        window.paint_quad(fill(rect(g.w - 7., y + 2., 4., h - 4.), t.line_strong).corner_radii(px(2.)));
    }
}

impl gpui::Render for SheetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::get(cx);
        if self.editing && !self.input.focus_handle(cx).is_focused(window) {
            // Clicking away keeps what was typed.
            cx.defer_in(window, |this, window, cx| {
                if !this.input.focus_handle(cx).is_focused(window) {
                    this.commit(0, 0, cx);
                }
            });
        }
        let ready = self.shell.state == file::State::Ready;
        let tools = self.tools(cx);
        let filter = (ready && self.filtering).then(|| {
            let count = self.order.as_ref().map(|o| crate::tf!("{n} of {total}", n = o.len(), total = self.table.rows.len().saturating_sub(usize::from(self.header))));
            div()
                .flex_none()
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(8.))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                    if e.keystroke.key == "escape" {
                        this.filtering = false;
                        window.focus(&this.focus, cx);
                        this.rearrange(cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(div().flex_1().min_w_0().child(self.filter.clone()))
                .children(count.map(|c| div().flex_none().text_size(px(11.5)).text_color(t.muted).child(c)))
        });
        let empty = ready && self.table.rows.is_empty() && !self.editable();
        let foot = ready.then(|| {
            let (r, c) = (self.row(self.head.0), self.head.1);
            let raw = one_line(self.table.cell(r, c));
            let formula = raw.starts_with('=') && raw.len() > 1;
            let left = match self.tally() {
                Some(s) => s,
                None if r == usize::MAX => String::new(),
                None => format!("{}{}  {raw}", formula::col_name(c), r + 1),
            };
            // CSV has no formulas, so say what ends up in the file.
            let right = if formula && self.editable() { Some(tr("Formula, saved as text")) } else { self.note.clone() };
            div()
                .flex_none()
                .h(px(26.))
                .px(px(14.))
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(11.5))
                .text_color(t.muted)
                .child(div().flex_1().min_w_0().truncate().child(left))
                .children(right.map(|s| div().flex_none().max_w(px(220.)).truncate().text_color(t.faint).child(s)))
        });
        let grid = if empty {
            div().flex_1().flex().items_center().justify_center().text_size(px(12.5)).text_color(t.muted).child(tr("Nothing in here yet")).into_any_element()
        } else {
            self.render_grid(cx)
        };
        let plot = if ready { self.render_plot(cx) } else { None };
        let body = div().flex_1().min_h_0().flex().flex_col().children(filter).child(grid).children(plot).children(foot).into_any_element();
        ui::frame(self, tools, body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo() -> Geometry {
        Geometry { w: 400., h: 300., gutter: 40., frozen: 1, total: 1000, xs: vec![0., 100., 180., 400., 500.], sx: 0., sy: 0. }
    }

    #[test]
    fn pointing_finds_cells_edges_and_heads() {
        let mut g = geo();
        assert_eq!(g.hit(10., 10.), Hit::Corner);
        assert_eq!(g.hit(90., 10.), Hit::Letter(0));
        assert_eq!(g.hit(141., 10.), Hit::Edge(0));
        assert_eq!(g.hit(10., HEAD + 3.), Hit::Number(0));
        assert_eq!(g.hit(150., HEAD + ROW + 1.), Hit::Cell(1, 1));
        (g.sx, g.sy) = (100., 260.);
        assert_eq!(g.hit(50., HEAD + 3.), Hit::Cell(0, 1), "the header row stays put");
        assert_eq!(g.hit(50., HEAD + ROW + 1.), Hit::Cell(11, 1));
    }

    #[test]
    fn far_rows_of_a_huge_sheet_stay_exact() {
        let mut g = Geometry { total: 500_000, ..geo() };
        g.reveal(499_999, 3);
        let y = g.row_y(499_999);
        assert!(y >= g.top() && y + ROW <= g.h, "{y}");
        assert_eq!(g.hit(100., y + 2.), Hit::Cell(499_999, g.col_at(100.).unwrap()));
        assert!(g.rows_seen().len() < 14 && g.rows_seen().contains(&499_999));
        g.reveal(1, 0);
        assert_eq!((g.sx, g.sy), (0., 0.));
        assert!(g.hit(395., g.thumb().unwrap().0 + 1.) == Hit::Thumb);
    }

    #[test]
    fn arranging_filters_and_sorts_by_value() {
        let (rows, d, _) = table::parse("n,k\n3,a\n=1+1,a\n10,b\n,a\n", ',');
        let t = Table::new(rows, d);
        assert_eq!(arrange(&t, true, "", None), None);
        assert_eq!(arrange(&t, true, "k=a", Some((0, false))), Some(vec![2, 1, 4]));
        assert_eq!(arrange(&t, true, "n>2", Some((0, true))), Some(vec![3, 1]));
    }
}
