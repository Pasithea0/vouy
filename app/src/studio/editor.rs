//! A plain text editor for whole files: wrapped lines, selection, undo and
//! input methods. Only the lines on screen are shaped.
//!
//! Text is held with `\n` endings. `restore_endings` puts back the ones the
//! file came with.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, SharedString,
    TextAlign, UTF16Selection, UnderlineStyle, Window, WrappedLine, canvas, div, fill, point, prelude::*, px, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::syntax::{self, Lang};
use crate::theme::Theme;
use crate::ui::text_input::{Copy, Cut, Paste, SelectAll};

const LINE: f32 = 20.;
const SIZE: f32 = 12.5;
const PAD: f32 = 16.;
const UNDO_BYTES: usize = 8 << 20;
/// Lines before the first visible one that coloring starts from.
const RUN_UP: usize = 200;

/// The text itself: edits, selection and history, with nothing about looks.
#[derive(Default)]
pub struct Buffer {
    text: String,
    /// Where each line starts.
    starts: Vec<usize>,
    pub anchor: usize,
    pub head: usize,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    last: Option<Instant>,
}

struct Edit {
    at: usize,
    out: String,
    put: String,
    anchor: usize,
    head: usize,
}

impl Buffer {
    pub fn new(text: String) -> Self {
        let mut b = Self { text, ..Default::default() };
        b.index();
        b
    }

    fn index(&mut self) {
        self.starts.clear();
        self.starts.push(0);
        self.starts.extend(self.text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn lines(&self) -> usize {
        self.starts.len()
    }

    pub fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|s| *s <= at) - 1
    }

    pub fn span(&self, line: usize) -> Range<usize> {
        let from = self.starts[line];
        from..self.starts.get(line + 1).map_or(self.text.len(), |n| n - 1)
    }

    pub fn selected(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    fn splice(&mut self, r: Range<usize>, put: &str) -> String {
        let out = self.text[r.clone()].to_string();
        self.text.replace_range(r, put);
        self.index();
        out
    }

    /// Replaces a range. Quick typing in one place becomes one undo step.
    pub fn replace(&mut self, r: Range<usize>, put: &str) {
        if r.is_empty() && put.is_empty() {
            return;
        }
        let (anchor, head) = (self.anchor, self.head);
        let quick = self.last.is_some_and(|t| t.elapsed() < Duration::from_millis(900)) && self.redo.is_empty();
        let out = self.splice(r.clone(), put);
        let joined = quick
            && self.undo.last_mut().is_some_and(|e| {
                let small = put.len() <= 8 && out.len() <= 8 && !put.contains('\n') && !out.contains('\n');
                if small && out.is_empty() && !e.put.is_empty() && !e.put.ends_with('\n') && e.at + e.put.len() == r.start {
                    e.put.push_str(put);
                    true
                } else if small && put.is_empty() && e.put.is_empty() && r.end == e.at {
                    e.at = r.start;
                    e.out.insert_str(0, &out);
                    true
                } else {
                    false
                }
            });
        if !joined {
            self.undo.push(Edit { at: r.start, out, put: put.into(), anchor, head });
            let mut bytes: usize = self.undo.iter().map(|e| e.out.len() + e.put.len() + 64).sum();
            let mut drop = 0;
            while bytes > UNDO_BYTES && drop + 1 < self.undo.len() {
                bytes -= self.undo[drop].out.len() + self.undo[drop].put.len() + 64;
                drop += 1;
            }
            self.undo.drain(..drop);
        }
        self.redo.clear();
        self.last = Some(Instant::now());
        self.head = r.start + put.len();
        self.anchor = self.head;
    }

    pub fn step(&mut self, forward: bool) -> bool {
        self.last = None;
        let Some(e) = (if forward { self.redo.pop() } else { self.undo.pop() }) else { return false };
        if forward {
            self.splice(e.at..e.at + e.out.len(), &e.put);
            self.head = e.at + e.put.len();
            self.anchor = self.head;
            self.undo.push(e);
        } else {
            self.splice(e.at..e.at + e.put.len(), &e.out);
            (self.anchor, self.head) = (e.anchor, e.head);
            self.redo.push(e);
        }
        true
    }

    fn before(&self, at: usize) -> usize {
        let line = self.span(self.line_of(at));
        if at == line.start { at.saturating_sub(1) } else { self.text[line.start..at].grapheme_indices(true).next_back().map_or(at, |(i, _)| line.start + i) }
    }

    fn after(&self, at: usize) -> usize {
        let line = self.span(self.line_of(at));
        if at >= line.end { (at + 1).min(self.text.len()) } else { self.text[at..line.end].graphemes(true).next().map_or(at, |g| at + g.len()) }
    }

    fn word_before(&self, at: usize) -> usize {
        let line = self.span(self.line_of(at));
        if at == line.start {
            return at.saturating_sub(1);
        }
        self.text[line.start..at].unicode_word_indices().next_back().map_or(line.start, |(i, _)| line.start + i)
    }

    fn word_after(&self, at: usize) -> usize {
        let line = self.span(self.line_of(at));
        if at >= line.end {
            return (at + 1).min(self.text.len());
        }
        self.text[at..line.end].unicode_word_indices().next().map_or(line.end, |(i, w)| at + i + w.len())
    }

    /// The word around a place, for a double click.
    fn word_at(&self, at: usize) -> Range<usize> {
        let line = self.span(self.line_of(at));
        self.text[line.clone()].split_word_bound_indices().map(|(i, w)| line.start + i..line.start + i + w.len()).find(|r| r.contains(&at)).unwrap_or(at..at)
    }

    /// A new line that keeps the indent, and carries on a list.
    fn new_line(&mut self) {
        let line = self.span(self.line_of(self.selected().start));
        let before = &self.text[line.start..self.selected().start];
        let indent: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let rest = &before[indent.len()..];
        let mark = ["- [ ] ", "- [x] ", "- ", "* ", "+ ", "> "].iter().find(|m| rest.starts_with(**m));
        let number = rest.split_once(". ").and_then(|(n, _)| n.parse::<u32>().ok());
        let (mark, len) = match (mark, number) {
            (Some(m), _) => (m.replace("[x]", "[ ]"), m.len()),
            (None, Some(n)) => (format!("{}. ", n.saturating_add(1)), n.to_string().len() + 2),
            _ => (String::new(), 0),
        };
        if len > 0 && rest.len() == len && self.selected().is_empty() {
            // Enter on an empty item ends the list.
            self.replace(line.start + indent.len()..self.head, "");
        } else {
            self.replace(self.selected(), &format!("\n{indent}{mark}"));
        }
    }

    fn indent(&mut self, back: bool) {
        let sel = self.selected();
        let (a, b) = (self.line_of(sel.start), self.line_of(sel.end));
        if a == b && !back {
            self.replace(sel, "  ");
            return;
        }
        let range = self.span(a).start..self.span(b).end;
        let put: Vec<String> = self.text[range.clone()]
            .split('\n')
            .map(|l| if !back { format!("  {l}") } else { l.strip_prefix("  ").or_else(|| l.strip_prefix('\t')).or_else(|| l.strip_prefix(' ')).unwrap_or(l).into() })
            .collect();
        let put = put.join("\n");
        if put == self.text[range.clone()] {
            return;
        }
        self.replace(range.clone(), &put);
        self.anchor = range.start;
    }

    fn to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }

    fn from_utf16(&self, at: usize) -> usize {
        let mut seen = 0;
        for (i, c) in self.text.char_indices() {
            if seen >= at {
                return i;
            }
            seen += c.len_utf16();
        }
        self.text.len()
    }
}

/// Gives `text`, which ends its lines with `\n`, the endings of the file it
/// came from. Lines that did not change keep their own ending even when the
/// file mixes both kinds.
pub fn restore_endings(original: &str, text: &str, crlf: bool) -> String {
    if !original.contains('\r') {
        return text.into();
    }
    let old: Vec<&str> = original.split_inclusive('\n').collect();
    let new: Vec<&str> = text.split_inclusive('\n').collect();
    let same = |a: &str, b: &str| a.trim_end_matches('\n').trim_end_matches('\r') == b.trim_end_matches('\n') && a.ends_with('\n') == b.ends_with('\n');
    let head = old.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
    let mut out = String::with_capacity(text.len() + new.len());
    for (i, l) in new.iter().enumerate() {
        if i < head {
            out.push_str(old[i]);
        } else if i >= new.len() - tail {
            out.push_str(old[old.len() - (new.len() - i)]);
        } else if let Some(l) = l.strip_suffix('\n').filter(|_| crlf) {
            out.push_str(l);
            out.push_str("\r\n");
        } else {
            out.push_str(l);
        }
    }
    out
}

pub struct Edited;

pub struct Editor {
    focus: FocusHandle,
    pub buffer: Buffer,
    lang: Lang,
    pub read_only: bool,
    marked: Option<Range<usize>>,
    /// First line on screen, and how much of it is above the edge.
    top: usize,
    off: f32,
    reveal: bool,
    goal: Option<f32>,
    dragging: bool,
    bounds: Bounds<Pixels>,
    shown: Vec<(usize, f32, WrappedLine)>,
}

impl EventEmitter<Edited> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(lang: Lang, cx: &mut Context<Self>) -> Self {
        Self { focus: cx.focus_handle(), buffer: Buffer::new(String::new()), lang, read_only: false, marked: None, top: 0, off: 0., reveal: false, goal: None, dragging: false, bounds: Bounds::default(), shown: vec![] }
    }

    /// Takes new text from disk. The cursor and the scroll stay about where
    /// they were.
    pub fn load(&mut self, text: String, cx: &mut Context<Self>) {
        if self.buffer.text == text {
            return;
        }
        let head = self.buffer.head;
        self.buffer = Buffer::new(text);
        let head = self.buffer.text.floor_char_boundary(head.min(self.buffer.text.len()));
        (self.buffer.anchor, self.buffer.head) = (head, head);
        self.top = self.top.min(self.buffer.lines() - 1);
        self.marked = None;
        cx.notify();
    }

    fn width(&self) -> Pixels {
        (self.bounds.size.width - px(PAD * 2.)).max(px(40.))
    }

    /// Shapes a run of lines, coloring from a little above them.
    fn shape(&self, lines: Range<usize>, window: &Window, t: &Theme) -> Vec<WrappedLine> {
        let mut st = syntax::State::default();
        let from = lines.start.saturating_sub(RUN_UP);
        let mut out = vec![];
        for n in from..lines.end {
            let span = self.buffer.span(n);
            let src = &self.buffer.text[span.clone()];
            // A line this long is data. Shaping all of it would stall.
            let src = &src[..src.floor_char_boundary(src.len().min(20_000))];
            let mut runs = syntax::runs(src, self.lang, &mut st, t);
            if n < lines.start {
                continue;
            }
            if let Some(m) = &self.marked {
                let (a, b) = (m.start.clamp(span.start, span.end) - span.start, m.end.clamp(span.start, span.end) - span.start);
                if b > a {
                    let mut cut = vec![];
                    let mut at = 0;
                    for r in runs {
                        for (x, y, on) in [(at, a, false), (a, b, true), (b, usize::MAX, false)] {
                            let (x, y) = (x.max(at), y.min(at + r.len));
                            if y > x {
                                cut.push(gpui::TextRun { len: y - x, underline: on.then_some(UnderlineStyle { color: Some(r.color), thickness: px(1.), wavy: false }), ..r.clone() });
                            }
                        }
                        at += r.len;
                    }
                    runs = cut;
                }
            }
            let text: SharedString = src.replace(['\r', '\t'], " ").into();
            let line = window.text_system().shape_text(text, px(SIZE), &runs, Some(self.width()), None).ok().and_then(|mut l| l.drain(..).next()).unwrap_or_default();
            out.push(line);
        }
        out
    }

    fn tall(l: &WrappedLine) -> f32 {
        (l.wrap_boundaries().len() + 1) as f32 * LINE
    }

    fn line(&self, n: usize, window: &Window, cx: &App) -> WrappedLine {
        self.shape(n..n + 1, window, Theme::get(cx)).pop().unwrap_or_default()
    }

    fn scroll(&mut self, by: f32, window: &Window, cx: &App) {
        self.off += by;
        while self.off < 0. && self.top > 0 {
            self.top -= 1;
            self.off += Self::tall(&self.line(self.top, window, cx));
        }
        self.off = self.off.max(0.);
        loop {
            let tall = Self::tall(&self.line(self.top, window, cx));
            if self.top + 1 >= self.buffer.lines() {
                self.off = self.off.min(tall - LINE);
                return;
            }
            if self.off < tall {
                return;
            }
            self.off -= tall;
            self.top += 1;
        }
    }

    /// Scrolls just enough to show the cursor.
    fn show_cursor(&mut self, window: &Window, cx: &App) {
        let n = self.buffer.line_of(self.buffer.head);
        let l = self.line(n, window, cx);
        let y = l.position_for_index(self.buffer.head - self.buffer.span(n).start, px(LINE)).map_or(0., |p| f32::from(p.y));
        if n < self.top || (n == self.top && y < self.off) {
            (self.top, self.off) = (n, y);
            return;
        }
        // Walk up from the cursor until the page is full.
        let room = f32::from(self.bounds.size.height) - 2. * LINE;
        let (mut top, mut used) = (n, y + LINE);
        while top > self.top && used < room {
            top -= 1;
            used += Self::tall(&self.line(top, window, cx));
        }
        let above = if top == self.top { used - self.off } else { used };
        if above > room || top > self.top {
            (self.top, self.off) = (top, (used - room).max(0.));
        }
    }

    fn place(&self, q: Point<Pixels>) -> usize {
        let y = f32::from(q.y - self.bounds.origin.y);
        let Some((n, ly, l)) = self.shown.iter().rev().find(|(_, ly, _)| *ly <= y).or(self.shown.first()) else { return self.buffer.head };
        if *n >= self.buffer.lines() {
            return self.buffer.text.len();
        }
        let at = point((q.x - self.bounds.origin.x - px(PAD)).max(px(0.)), px((y - ly).clamp(0., Self::tall(l) - 1.)));
        let i = l.closest_index_for_position(at, px(LINE)).unwrap_or_else(|i| i);
        let span = self.buffer.span(*n);
        self.buffer.text.floor_char_boundary((span.start + i).min(span.end))
    }

    fn go(&mut self, to: usize, extend: bool, cx: &mut Context<Self>) {
        self.buffer.head = to;
        if !extend {
            self.buffer.anchor = to;
        }
        self.buffer.last = None;
        self.reveal = true;
        cx.notify();
    }

    fn vertical(&mut self, rows: isize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let mut n = self.buffer.line_of(self.buffer.head);
        let mut l = self.line(n, window, cx);
        let p = l.position_for_index(self.buffer.head - self.buffer.span(n).start, px(LINE)).unwrap_or_default();
        let goal = self.goal.unwrap_or(p.x.into());
        let mut row = (f32::from(p.y) / LINE) as isize + rows;
        while row < 0 {
            if n == 0 {
                self.go(0, extend, cx);
                return;
            }
            n -= 1;
            l = self.line(n, window, cx);
            row += l.wrap_boundaries().len() as isize + 1;
        }
        while row > l.wrap_boundaries().len() as isize {
            if n + 1 >= self.buffer.lines() {
                self.go(self.buffer.text.len(), extend, cx);
                return;
            }
            row -= l.wrap_boundaries().len() as isize + 1;
            n += 1;
            l = self.line(n, window, cx);
        }
        let i = l.closest_index_for_position(point(px(goal), px(row as f32 * LINE + 1.)), px(LINE)).unwrap_or_else(|i| i);
        let span = self.buffer.span(n);
        self.go(self.buffer.text.floor_char_boundary((span.start + i).min(span.end)), extend, cx);
        self.goal = Some(goal);
    }

    fn edit(&mut self, f: impl FnOnce(&mut Buffer), cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        f(&mut self.buffer);
        self.marked = None;
        self.goal = None;
        self.reveal = true;
        cx.emit(Edited);
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let r = self.buffer.selected();
        if !r.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.buffer.text[r].to_string()));
        }
    }

    fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        let r = self.buffer.selected();
        if !r.is_empty() {
            self.edit(|b| b.replace(r, ""), cx);
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = cx.read_from_clipboard().and_then(|i| i.text()) {
            let s = s.replace("\r\n", "\n").replace('\r', "\n");
            self.edit(|b| b.replace(b.selected(), &s), cx);
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        (self.buffer.anchor, self.buffer.head) = (0, self.buffer.text.len());
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let (cmd, shift) = (m.secondary(cx), m.shift);
        let mac = cfg!(target_os = "macos");
        let word = if mac { m.alt } else { m.control };
        let edge = mac && m.platform;
        let head = self.buffer.head;
        let line = self.buffer.span(self.buffer.line_of(head));
        let key = e.keystroke.key.as_str();
        if !matches!(key, "up" | "down" | "pageup" | "pagedown") {
            self.goal = None;
        }
        let sel = self.buffer.selected();
        match key {
            "left" => {
                let to = if edge { line.start } else if word { self.buffer.word_before(head) } else if !shift && !sel.is_empty() { sel.start } else { self.buffer.before(head) };
                self.go(to, shift, cx);
            }
            "right" => {
                let to = if edge { line.end } else if word { self.buffer.word_after(head) } else if !shift && !sel.is_empty() { sel.end } else { self.buffer.after(head) };
                self.go(to, shift, cx);
            }
            "up" if edge => self.go(0, shift, cx),
            "down" if edge => self.go(self.buffer.text.len(), shift, cx),
            "up" => self.vertical(-1, shift, window, cx),
            "down" => self.vertical(1, shift, window, cx),
            "pageup" | "pagedown" => {
                let page = (f32::from(self.bounds.size.height) / LINE) as isize - 2;
                self.vertical(if key == "pageup" { -page } else { page }, shift, window, cx);
            }
            "home" => self.go(if cmd { 0 } else { line.start }, shift, cx),
            "end" => self.go(if cmd { self.buffer.text.len() } else { line.end }, shift, cx),
            "backspace" => {
                let r = if !sel.is_empty() { sel } else if edge { line.start..head } else if word { self.buffer.word_before(head)..head } else { self.buffer.before(head)..head };
                self.edit(|b| b.replace(r, ""), cx);
            }
            "delete" => {
                let r = if !sel.is_empty() { sel } else if word { head..self.buffer.word_after(head) } else { head..self.buffer.after(head) };
                self.edit(|b| b.replace(r, ""), cx);
            }
            "enter" if !cmd => self.edit(Buffer::new_line, cx),
            "tab" if !cmd && !m.control => self.edit(|b| b.indent(shift), cx),
            "z" if cmd => self.edit(|b| { b.step(shift); }, cx),
            "y" if cmd => self.edit(|b| { b.step(true); }, cx),
            "a" if cmd => self.select_all(cx),
            "c" if cmd => self.copy(cx),
            "x" if cmd => self.cut(cx),
            "v" if cmd => self.paste(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.goal = None;
        let at = self.place(e.position);
        match e.click_count {
            1 => {
                self.dragging = true;
                self.go(at, e.modifiers.shift, cx);
            }
            2 => {
                let w = self.buffer.word_at(at);
                (self.buffer.anchor, self.buffer.head) = (w.start, w.end);
            }
            _ => {
                let s = self.buffer.span(self.buffer.line_of(at));
                (self.buffer.anchor, self.buffer.head) = (s.start, s.end);
            }
        }
        self.reveal = false;
        cx.notify();
    }

    fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging && e.pressed_button == Some(MouseButton::Left) {
            let at = self.place(e.position);
            if at != self.buffer.head {
                self.go(at, true, cx);
            }
        } else {
            self.dragging = false;
        }
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let b = &self.buffer;
        let r = b.from_utf16(r.start)..b.from_utf16(r.end);
        actual.replace(b.to_utf16(r.start)..b.to_utf16(r.end));
        Some(b.text[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let r = self.buffer.selected();
        Some(UTF16Selection { range: self.buffer.to_utf16(r.start)..self.buffer.to_utf16(r.end), reversed: self.buffer.head < self.buffer.anchor })
    }

    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.anchor = self.buffer.from_utf16(r.start);
        self.buffer.head = self.buffer.from_utf16(r.end);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.to_utf16(self.buffer.text.len()))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.buffer.to_utf16(r.start)..self.buffer.to_utf16(r.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let r = r.map(|r| self.buffer.from_utf16(r.start)..self.buffer.from_utf16(r.end)).or(self.marked.clone()).unwrap_or(self.buffer.selected());
        self.edit(|b| b.replace(r, text), cx);
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, sel: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let r = r.map(|r| self.buffer.from_utf16(r.start)..self.buffer.from_utf16(r.end)).or(self.marked.clone()).unwrap_or(self.buffer.selected());
        let from = r.start;
        self.edit(|b| b.replace(r, text), cx);
        self.marked = (!text.is_empty()).then(|| from..from + text.len());
        if let Some(s) = sel {
            let base = self.buffer.to_utf16(from);
            self.buffer.anchor = self.buffer.from_utf16(base + s.start);
            self.buffer.head = self.buffer.from_utf16(base + s.end);
        }
    }

    fn bounds_for_range(&mut self, r: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let at = self.buffer.from_utf16(r.start);
        let n = self.buffer.line_of(at);
        let (_, y, l) = self.shown.iter().find(|(m, ..)| *m == n)?;
        let p = l.position_for_index(at - self.buffer.span(n).start, px(LINE))?;
        Some(Bounds::new(self.bounds.origin + point(px(PAD) + p.x, px(*y) + p.y), size(px(2.), px(LINE))))
    }

    fn character_index_for_point(&mut self, q: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.to_utf16(self.place(q)))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let before = entity.clone();
        div()
            .id("st-editor")
            .size_full()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Cut, _, cx| this.cut(cx)))
            .on_action(cx.listener(|this, _: &Paste, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                this.scroll(-f32::from(e.delta.pixel_delta(px(LINE)).y), window, cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                canvas(
                    move |b, window, cx| {
                        let t = *Theme::get(cx);
                        before.update(cx, |v, cx| {
                            v.bounds = b;
                            if std::mem::take(&mut v.reveal) {
                                v.show_cursor(window, cx);
                            }
                            let count = (f32::from(b.size.height) / LINE) as usize + 2;
                            let last = (v.top + count).min(v.buffer.lines());
                            let mut y = 8. - v.off;
                            v.shown = v
                                .shape(v.top..last, window, &t)
                                .into_iter()
                                .enumerate()
                                .map(|(i, l)| {
                                    let at = y;
                                    y += Self::tall(&l);
                                    (v.top + i, at, l)
                                })
                                .take_while(|(_, y, _)| *y < f32::from(b.size.height))
                                .collect();
                        })
                    },
                    move |b, _, window, cx| {
                        let t = *Theme::get(cx);
                        let focus = entity.read(cx).focus.clone();
                        window.handle_input(&focus, ElementInputHandler::new(b, entity.clone()), cx);
                        let on = focus.is_focused(window);
                        entity.update(cx, |v, cx| {
                            let sel = v.buffer.selected();
                            let left = b.origin.x + px(PAD);
                            for (n, y, l) in &v.shown {
                                let span = v.buffer.span(*n);
                                let y = b.origin.y + px(*y);
                                let pos = |i: usize| l.position_for_index(i.min(l.len()), px(LINE)).unwrap_or_default();
                                if sel.start <= span.end && sel.end >= span.start && !sel.is_empty() {
                                    let (a, z) = (pos(sel.start.max(span.start) - span.start), pos(sel.end.min(span.end) - span.start));
                                    let (r0, r1) = ((f32::from(a.y) / LINE) as usize, (f32::from(z.y) / LINE) as usize);
                                    for r in r0..=r1 {
                                        let x0 = if r == r0 { a.x } else { px(0.) };
                                        // A chosen line break shows as a short stub.
                                        let x1 = if r == r1 { z.x + if sel.end > span.end { px(6.) } else { px(0.) } } else { v.width() };
                                        window.paint_quad(fill(Bounds::new(point(left + x0, y + px(r as f32 * LINE)), size(x1 - x0, px(LINE))), t.selection));
                                    }
                                }
                                let _ = l.paint(point(left, y), px(LINE), TextAlign::Left, None, window, cx);
                                if on && !v.read_only && (span.start..=span.end).contains(&v.buffer.head) {
                                    let p = pos(v.buffer.head - span.start);
                                    window.paint_quad(fill(Bounds::new(point(left + p.x, y + p.y + px(1.)), size(px(1.5), px(LINE - 2.))), t.text));
                                }
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_joins_into_one_undo_step() {
        let mut b = Buffer::new("ab\ncd".into());
        (b.anchor, b.head) = (2, 2);
        for c in ["x", "y", "é"] {
            b.replace(b.selected(), c);
        }
        assert_eq!((b.text(), b.head), ("abxyé\ncd", 6));
        b.replace(b.selected(), "\n");
        assert_eq!(b.lines(), 3);
        assert!(b.step(false));
        assert!(b.step(false));
        assert_eq!((b.text(), b.head), ("ab\ncd", 2));
        assert!(!b.step(false));
        assert!(b.step(true) && b.step(true) && !b.step(true));
        assert_eq!(b.text(), "abxyé\n\ncd");
    }

    #[test]
    fn deleting_backwards_undoes_whole() {
        let mut b = Buffer::new("héllo".into());
        b.head = b.text().len();
        b.anchor = b.head;
        for _ in 0..4 {
            b.replace(b.before(b.head)..b.head, "");
        }
        assert_eq!(b.text(), "h");
        b.step(false);
        assert_eq!((b.text(), b.head), ("héllo", 6));
    }

    #[test]
    fn new_lines_carry_on_lists() {
        let after = |s: &str| {
            let mut b = Buffer::new(s.into());
            (b.anchor, b.head) = (s.len(), s.len());
            b.new_line();
            b.text().to_string()
        };
        assert_eq!(after("  - one"), "  - one\n  - ");
        assert_eq!(after("9. nine"), "9. nine\n10. ");
        assert_eq!(after("- [x] done"), "- [x] done\n- [ ] ");
        assert_eq!(after("a\n- "), "a\n");
        assert_eq!(after("plain"), "plain\n");
    }

    #[test]
    fn moving_steps_over_whole_characters_and_words() {
        let b = Buffer::new("one 👩‍👩‍👧 two\nz".into());
        let family = "👩‍👩‍👧".len();
        assert_eq!(b.after(4), 4 + family);
        assert_eq!(b.before(4 + family), 4);
        assert_eq!(b.word_after(0), 3);
        assert_eq!(b.word_before(b.span(0).end), b.span(0).end - 3);
        assert_eq!(b.after(b.span(0).end), b.span(1).start);
        assert_eq!(b.from_utf16(b.to_utf16(4 + family)), 4 + family);
    }

    #[test]
    fn endings_come_back_line_by_line() {
        let mixed = "a\r\nb\nc\r\nd";
        let clean = mixed.replace("\r\n", "\n");
        assert_eq!(restore_endings(mixed, &clean, true), mixed);
        assert_eq!(restore_endings(mixed, "a\nb2\nnew\nc\nd", true), "a\r\nb2\r\nnew\r\nc\r\nd");
        assert_eq!(restore_endings("a\r\nb\r\n", "a\nb\nc\n", true), "a\r\nb\r\nc\r\n");
        assert_eq!(restore_endings("a\nb\n", "a\nc\n", false), "a\nc\n");
    }

    #[test]
    fn indent_and_back() {
        let mut b = Buffer::new("a\nb".into());
        (b.anchor, b.head) = (0, 3);
        b.indent(false);
        assert_eq!(b.text(), "  a\n  b");
        b.indent(true);
        assert_eq!(b.text(), "a\nb");
    }
}
