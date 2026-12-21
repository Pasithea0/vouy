//! Rows of text, compact enough for large files, with undo.
//!
//! A row is one string plus the place each cell ends. Rows are shared, so an
//! undo step or a background save costs a pointer per row, not a copy.

use std::collections::VecDeque;
use std::sync::Arc;

use super::formula::{self, Axis};

pub const MAX_ROWS: usize = 500_000;
pub const MAX_COLS: usize = 1_024;
const UNDO_BYTES: usize = 32 << 20;

#[derive(Debug, PartialEq, Clone)]
pub struct Row {
    text: Box<str>,
    ends: Box<[u32]>,
    /// The exact source, kept when writing the cells back would change it.
    raw: Option<Box<str>>,
    /// The line ending, when it differs from the rest of the file.
    eol: Option<bool>,
}

impl Row {
    pub fn new<S: AsRef<str>>(cells: &[S]) -> Self {
        let mut text = String::with_capacity(cells.iter().map(|c| c.as_ref().len()).sum());
        let ends = cells
            .iter()
            .map(|c| {
                text.push_str(c.as_ref());
                text.len() as u32
            })
            .collect();
        Self { text: text.into(), ends, raw: None, eol: None }
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn cell(&self, i: usize) -> &str {
        let Some(end) = self.ends.get(i) else { return "" };
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        &self.text[start as usize..*end as usize]
    }

    pub fn cells(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(|i| self.cell(i))
    }

    fn with(&self, f: impl FnOnce(&mut Vec<String>)) -> Self {
        let mut cells: Vec<String> = self.cells().map(str::to_string).collect();
        f(&mut cells);
        Self { eol: self.eol, ..Row::new(&cells) }
    }

    fn weight(&self) -> usize {
        self.text.len() + self.ends.len() * 4 + self.raw.as_ref().map_or(0, |r| r.len()) + 96
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dialect {
    pub delim: char,
    pub crlf: bool,
    pub last_newline: bool,
}

impl Default for Dialect {
    fn default() -> Self {
        Self { delim: ',', crlf: false, last_newline: true }
    }
}

/// Finds the separator from the first lines. Some locales use `;` in .csv.
pub fn sniff(text: &str) -> char {
    let (mut counts, mut quoted, mut lines) = ([0usize; 3], false, 0);
    for c in text.chars().take(16_384) {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => {
                lines += 1;
                if lines == 5 {
                    break;
                }
            }
            ',' if !quoted => counts[0] += 1,
            ';' if !quoted => counts[1] += 1,
            '\t' if !quoted => counts[2] += 1,
            _ => {}
        }
    }
    if counts[1] > counts[0] && counts[1] >= counts[2] {
        ';'
    } else if counts[2] > counts[0] {
        '\t'
    } else {
        ','
    }
}

fn push_cell(out: &mut String, cell: &str, delim: char) {
    if cell.contains([delim, '"', '\n', '\r']) {
        out.push('"');
        for c in cell.chars() {
            if c == '"' {
                out.push('"');
            }
            out.push(c);
        }
        out.push('"');
    } else {
        out.push_str(cell);
    }
}

fn push_row(out: &mut String, row: &Row, delim: char) {
    if let Some(raw) = &row.raw {
        out.push_str(raw);
        return;
    }
    for (i, c) in row.cells().enumerate() {
        if i > 0 {
            out.push(delim);
        }
        push_cell(out, c, delim);
    }
}

/// Parses delimited text. Returns false when the row limit cut it short.
pub fn parse(text: &str, delim: char) -> (Vec<Arc<Row>>, Dialect, bool) {
    let bytes = text.as_bytes();
    let d = delim as u8;
    let mut rows = vec![];
    let mut dialect = Dialect { delim, crlf: false, last_newline: true };
    let (mut at, mut cell, mut ends, mut buf) = (0, String::new(), Vec::<u32>::new(), String::new());
    let mut first = true;
    while at < bytes.len() {
        if rows.len() == MAX_ROWS {
            return (rows, dialect, false);
        }
        let start = at;
        cell.clear();
        ends.clear();
        let stop;
        loop {
            if bytes.get(at) == Some(&b'"') {
                at += 1;
                loop {
                    let from = at;
                    while at < bytes.len() && bytes[at] != b'"' {
                        at += 1;
                    }
                    cell.push_str(&text[from..at]);
                    if at >= bytes.len() {
                        break;
                    }
                    at += 1;
                    if bytes.get(at) != Some(&b'"') {
                        break;
                    }
                    cell.push('"');
                    at += 1;
                }
            }
            let from = at;
            while at < bytes.len() && bytes[at] != d && bytes[at] != b'\n' {
                at += 1;
            }
            let end = at;
            if bytes.get(at) == Some(&d) {
                cell.push_str(&text[from..end]);
                ends.push(cell.len() as u32);
                at += 1;
                continue;
            }
            let cr = at < bytes.len() && end > from && bytes[end - 1] == b'\r';
            let end = if cr { end - 1 } else { end };
            cell.push_str(&text[from..end]);
            ends.push(cell.len() as u32);
            stop = (end, cr, at < bytes.len());
            at += 1;
            break;
        }
        let (end, cr, terminated) = stop;
        dialect.last_newline = terminated;
        if first {
            dialect.crlf = cr;
            first = false;
        }
        let mut row = Row { text: cell.as_str().into(), ends: ends.as_slice().into(), raw: None, eol: (terminated && cr != dialect.crlf).then_some(cr) };
        buf.clear();
        push_row(&mut buf, &row, delim);
        if buf != text[start..end] {
            row.raw = Some(text[start..end].into());
        }
        rows.push(Arc::new(row));
    }
    (rows, dialect, true)
}

pub fn write(rows: &[Arc<Row>], dialect: Dialect) -> String {
    let mut out = String::with_capacity(rows.iter().map(|r| r.text.len() + r.len() + 2).sum());
    for (i, row) in rows.iter().enumerate() {
        push_row(&mut out, row, dialect.delim);
        if i + 1 < rows.len() || dialect.last_newline {
            out.push_str(if row.eol.unwrap_or(dialect.crlf) { "\r\n" } else { "\n" });
        }
    }
    out
}

/// One undo step: the rows at `at` that a change took out, and how many it
/// put in their place.
struct Splice {
    at: usize,
    old: Vec<Arc<Row>>,
    new_len: usize,
    weight: usize,
}

#[derive(Default)]
pub struct Table {
    pub rows: Arc<Vec<Arc<Row>>>,
    pub cols: usize,
    pub dialect: Dialect,
    /// The file starts with a byte order mark.
    pub bom: bool,
    undo: VecDeque<Splice>,
    redo: Vec<Splice>,
    undo_bytes: usize,
}

impl Table {
    pub fn new(rows: Vec<Arc<Row>>, dialect: Dialect) -> Self {
        let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
        Self { rows: Arc::new(rows), cols, dialect, ..Default::default() }
    }

    /// The same rows without the history, for work on another thread.
    pub fn snapshot(&self) -> Table {
        Table { rows: self.rows.clone(), cols: self.cols, dialect: self.dialect, bom: self.bom, ..Default::default() }
    }

    pub fn cell(&self, r: usize, c: usize) -> &str {
        self.rows.get(r).map_or("", |row| row.cell(c))
    }

    fn swap(&mut self, at: usize, take: usize, put: Vec<Arc<Row>>) -> Splice {
        let new_len = put.len();
        let rows = Arc::make_mut(&mut self.rows);
        let old: Vec<_> = rows.splice(at..at + take, put).collect();
        // Rows still in the table cost only their pointer.
        let weight = old.iter().map(|r| 16 + if Arc::strong_count(r) == 1 { r.weight() } else { 0 }).sum();
        if new_len + old.len() < 64 {
            let widest = self.rows[at..at + new_len].iter().map(|r| r.len()).max().unwrap_or(0);
            self.cols = self.cols.max(widest);
        } else {
            self.cols = self.rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
        }
        Splice { at, old, new_len, weight }
    }

    fn apply(&mut self, at: usize, take: usize, put: Vec<Arc<Row>>) {
        let step = self.swap(at, take, put);
        self.undo_bytes += step.weight;
        self.undo.push_back(step);
        self.redo.clear();
        while self.undo_bytes > UNDO_BYTES && self.undo.len() > 1 {
            self.undo_bytes -= self.undo.pop_front().map_or(0, |s| s.weight);
        }
    }

    /// Returns the first row that changed.
    pub fn undo(&mut self) -> Option<usize> {
        let s = self.undo.pop_back()?;
        self.undo_bytes -= s.weight;
        let at = s.at;
        let back = self.swap(at, s.new_len, s.old);
        self.redo.push(back);
        Some(at)
    }

    pub fn redo(&mut self) -> Option<usize> {
        let s = self.redo.pop()?;
        let at = s.at;
        let back = self.swap(at, s.new_len, s.old);
        self.undo_bytes += back.weight;
        self.undo.push_back(back);
        Some(at)
    }

    /// Sets a block of cells. Missing rows and columns are added. The rows go
    /// where `row_at` says, which differs from their order under a filter.
    pub fn set(&mut self, edits: Vec<(usize, usize, String)>) -> bool {
        let edits: Vec<_> = edits.into_iter().filter(|(r, c, v)| *r < MAX_ROWS && *c < MAX_COLS && self.cell(*r, *c) != v).collect();
        let (Some(first), Some(last)) = (edits.iter().map(|e| e.0).min(), edits.iter().map(|e| e.0).max()) else { return false };
        let len = self.rows.len();
        let from = first.min(len);
        let mut by_row: std::collections::BTreeMap<usize, Vec<(usize, String)>> = Default::default();
        for (r, c, v) in edits {
            by_row.entry(r).or_default().push((c, v));
        }
        let blank = Arc::new(Row::new(&vec![""; self.cols]));
        let put = (from..=last)
            .map(|r| {
                let row = self.rows.get(r).unwrap_or(&blank);
                match by_row.remove(&r) {
                    None => row.clone(),
                    Some(cells) => Arc::new(row.with(|out| {
                        for (c, v) in cells {
                            if out.len() <= c {
                                out.resize(c + 1, String::new());
                            }
                            out[c] = v;
                        }
                    })),
                }
            })
            .collect();
        self.apply(from, (last + 1).min(len) - from, put);
        true
    }

    /// Rewrites every formula that points past an inserted or removed line.
    fn shifted(axis: Axis, at: usize, by: isize) -> impl Fn(&Arc<Row>) -> Arc<Row> {
        move |row| {
            if !row.text.contains('=') || !row.cells().any(|c| c.starts_with('=')) {
                return row.clone();
            }
            let next = row.with(|cells| {
                for c in cells.iter_mut().filter(|c| c.starts_with('=')) {
                    *c = formula::shift(c, axis, at, by);
                }
            });
            if next.text == row.text { row.clone() } else { Arc::new(next) }
        }
    }

    pub fn insert_row(&mut self, at: usize) {
        if self.rows.len() >= MAX_ROWS {
            return;
        }
        let shift = Self::shifted(Axis::Row, at, 1);
        let blank = Arc::new(Row::new(&vec![""; self.cols]));
        self.reshape(at, 0, vec![blank], shift);
    }

    pub fn delete_rows(&mut self, at: usize, n: usize) {
        let n = n.min(self.rows.len().saturating_sub(at));
        if n > 0 {
            let shift = Self::shifted(Axis::Row, at, -(n as isize));
            self.reshape(at, n, vec![], shift);
        }
    }

    /// Splices rows, and only touches the rest of the table when a formula
    /// there has to move with them.
    fn reshape(&mut self, at: usize, take: usize, put: Vec<Arc<Row>>, shift: impl Fn(&Arc<Row>) -> Arc<Row>) {
        let moved: Vec<Arc<Row>> = self.rows.iter().map(shift).collect();
        let quiet = moved.iter().zip(self.rows.iter()).enumerate().all(|(i, (a, b))| (at..at + take).contains(&i) || Arc::ptr_eq(a, b));
        if quiet {
            self.apply(at, take, put);
        } else {
            let len = self.rows.len();
            let mut all = moved;
            all.splice(at..at + take, put);
            self.apply(0, len, all);
        }
    }

    pub fn insert_col(&mut self, at: usize) {
        if self.cols >= MAX_COLS {
            return;
        }
        let shift = Self::shifted(Axis::Col, at, 1);
        let all = self.rows.iter().map(|r| Arc::new(shift(r).with(|c| if at <= c.len() { c.insert(at, String::new()) }))).collect();
        self.apply(0, self.rows.len(), all);
        self.cols = self.cols.max(at + 1);
    }

    pub fn delete_cols(&mut self, at: usize, n: usize) {
        let n = n.min(self.cols.saturating_sub(at));
        if n == 0 || n == self.cols {
            return;
        }
        let shift = Self::shifted(Axis::Col, at, -(n as isize));
        let all = self
            .rows
            .iter()
            .map(|r| {
                let r = shift(r);
                if r.len() <= at { r } else { Arc::new(r.with(|c| drop(c.drain(at..(at + n).min(c.len()))))) }
            })
            .collect();
        self.apply(0, self.rows.len(), all);
    }

    /// Sorts whole rows. A formula that reads its own row keeps
    /// reading its own row afterwards.
    pub fn sort(&mut self, down: bool, header: bool, keys: impl Fn(usize) -> Key) {
        let from = usize::from(header).min(self.rows.len());
        let order = order_by(from..self.rows.len(), down, keys);
        if order.iter().enumerate().all(|(i, &r)| i + from == r) {
            return;
        }
        let put = order
            .iter()
            .enumerate()
            .map(|(i, &r)| {
                let row = &self.rows[r];
                if r == i + from || !row.cells().any(|c| c.starts_with('=')) {
                    return row.clone();
                }
                Arc::new(row.with(|cells| {
                    for c in cells.iter_mut().filter(|c| c.starts_with('=')) {
                        *c = formula::move_row(c, r, i + from);
                    }
                }))
            })
            .collect();
        self.apply(from, self.rows.len() - from, put);
    }
}

/// What a cell sorts by: numbers first, then text, then blanks.
#[derive(PartialEq, Debug)]
pub enum Key {
    Num(f64),
    Text(String),
    Blank,
}

impl Key {
    pub fn of(s: &str) -> Key {
        if s.trim().is_empty() {
            Key::Blank
        } else {
            formula::number(s).map_or_else(|| Key::Text(s.to_lowercase()), Key::Num)
        }
    }
}

pub fn order_by(rows: std::ops::Range<usize>, down: bool, keys: impl Fn(usize) -> Key) -> Vec<usize> {
    use std::cmp::Ordering::*;
    let mut keyed: Vec<(Key, usize)> = rows.map(|r| (keys(r), r)).collect();
    keyed.sort_by(|(a, _), (b, _)| {
        let o = match (a, b) {
            (Key::Num(a), Key::Num(b)) => a.total_cmp(b),
            (Key::Text(a), Key::Text(b)) => a.cmp(b),
            // Blanks stay last in both directions.
            (Key::Blank, Key::Blank) => return Equal,
            (Key::Blank, _) => return Greater,
            (_, Key::Blank) => return Less,
            (Key::Num(_), _) => Less,
            _ => Greater,
        };
        if down { o.reverse() } else { o }
    });
    keyed.into_iter().map(|k| k.1).collect()
}

/// A filter: every word must match. `price>10`, `city:paris` and `ok=yes`
/// look at one column, a plain word looks at all of them.
pub struct Filter {
    terms: Vec<(Option<usize>, char, String)>,
}

impl Filter {
    pub fn new(query: &str, header: &[String]) -> Option<Self> {
        let clean = |s: &str| s.to_lowercase().split_whitespace().collect::<String>();
        let names: Vec<String> = header.iter().map(|h| clean(h)).collect();
        let terms: Vec<_> = query
            .split_whitespace()
            .map(|w| {
                if let Some(i) = w.find([':', '=', '>', '<'])
                    && let Some(col) = names.iter().position(|n| !n.is_empty() && *n == w[..i].to_lowercase())
                {
                    return (Some(col), w.as_bytes()[i] as char, w[i + 1..].to_lowercase());
                }
                (None, ':', w.to_lowercase())
            })
            .collect();
        (!terms.is_empty()).then_some(Self { terms })
    }

    pub fn hit<'a>(&self, cols: usize, cell: impl Fn(usize) -> std::borrow::Cow<'a, str>) -> bool {
        let has = |c: usize, w: &str| {
            let s = cell(c);
            if s.is_ascii() && w.is_ascii() { s.as_bytes().windows(w.len().max(1)).any(|x| x.eq_ignore_ascii_case(w.as_bytes())) || w.is_empty() } else { s.to_lowercase().contains(w) }
        };
        self.terms.iter().all(|(col, op, w)| match (col, op) {
            (None, _) => (0..cols).any(|c| has(c, w)),
            (Some(c), ':') => has(*c, w),
            (Some(c), '=') => {
                let s = cell(*c);
                match (formula::number(&s), formula::number(w)) {
                    (Some(a), Some(b)) => a == b,
                    _ => s.to_lowercase() == *w,
                }
            }
            (Some(c), op) => match (formula::number(&cell(*c)), formula::number(w)) {
                (Some(a), Some(b)) => if *op == '>' { a > b } else { a < b },
                _ => w.is_empty(),
            },
        })
    }
}

/// Guesses whether the first row names the columns: all filled, none a number.
pub fn looks_like_header(rows: &[Arc<Row>]) -> bool {
    rows.len() > 1 && rows[0].cells().all(|c| !c.trim().is_empty() && formula::number(c).is_none() && !c.starts_with('='))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        let (rows, d, whole) = parse(text, sniff(text));
        assert!(whole);
        Table::new(rows, d)
    }

    fn text(t: &Table) -> String {
        write(&t.rows, t.dialect)
    }

    #[test]
    fn untouched_files_write_back_byte_for_byte() {
        for src in [
            "",
            "a,b\n1,2\n",
            "a,b\r\n1,2",
            "\"a\",b\n1,\"x \"\"q\"\" y\"\n",
            "a,b\r\n1,2\n3,4\r\n",
            "a\n\n\nb\n",
            "a,\"line\nbreak\",c\n",
            "x\"y,\"open\n",
            "a;b\n1,5;2\n",
            "héllo,wörld\n日本,語\n",
            "a,b\r",
        ] {
            assert_eq!(text(&table(src)), src, "{src:?}");
        }
    }

    #[test]
    fn an_edit_changes_only_its_own_row() {
        let mut t = table("\"a\",b\r\n\"1\",2\r\n\"3\",4");
        t.set(vec![(1, 1, "x,y".into())]);
        assert_eq!(text(&t), "\"a\",b\r\n1,\"x,y\"\r\n\"3\",4");
        t.undo();
        assert_eq!(text(&t), "\"a\",b\r\n\"1\",2\r\n\"3\",4");
        t.redo();
        assert_eq!(t.cell(1, 1), "x,y");
        assert!(!t.set(vec![(1, 1, "x,y".into())]), "no change, no undo step");
    }

    #[test]
    fn edits_past_the_edge_grow_the_sheet_and_undo() {
        let mut t = table("a,b\n");
        t.set(vec![(2, 3, "z".into())]);
        assert_eq!(text(&t), "a,b\n,\n,,,z\n");
        assert_eq!(t.cols, 4);
        t.undo();
        assert_eq!(text(&t), "a,b\n");
    }

    #[test]
    fn rows_and_columns_move_formulas_with_them() {
        let mut t = table("n,s\n1,\n2,=SUM(A2:A3)\n");
        t.insert_row(1);
        assert_eq!(text(&t), "n,s\n,\n1,\n2,=SUM(A3:A4)\n");
        t.delete_rows(1, 1);
        assert_eq!(text(&t), "n,s\n1,\n2,=SUM(A2:A3)\n");
        t.insert_col(0);
        assert_eq!(t.cell(2, 2), "=SUM(B2:B3)");
        t.delete_cols(0, 1);
        assert_eq!(text(&t), "n,s\n1,\n2,=SUM(A2:A3)\n");
        for _ in 0..4 {
            t.undo();
        }
        assert_eq!(text(&t), "n,s\n1,\n2,=SUM(A2:A3)\n");
        assert!(t.undo.is_empty());
    }

    #[test]
    fn sort_is_numeric_keeps_the_header_and_undoes() {
        let mut t = table("n,x\n10,=A2*2\n9,b\n,c\nzed,d\n");
        let keys = t.rows.clone();
        t.sort(false, true, |r| Key::of(keys[r].cell(0)));
        assert_eq!(text(&t), "n,x\n9,b\n10,=A3*2\nzed,d\n,c\n");
        let keys = t.rows.clone();
        t.sort(true, true, |r| Key::of(keys[r].cell(0)));
        assert_eq!(t.cell(4, 0), "", "blanks stay last");
        t.undo();
        t.undo();
        assert_eq!(text(&t), "n,x\n10,=A2*2\n9,b\n,c\nzed,d\n");
    }

    #[test]
    fn filters_read_words_and_columns() {
        let head = vec!["City Name".to_string(), "price".to_string()];
        let hit = |q: &str, row: [&'static str; 2]| Filter::new(q, &head).unwrap().hit(2, |c| row[c].into());
        assert!(hit("PAR", ["Paris", "12"]));
        assert!(hit("price>10 paris", ["Paris", "12"]));
        assert!(!hit("price>12", ["Paris", "12"]));
        assert!(hit("price=12.0", ["Paris", "12"]));
        assert!(hit("cityname:ÉV", ["Évry", "x"]));
        assert!(!hit("price<5", ["Paris", "n/a"]));
        assert!(Filter::new("  ", &head).is_none());
    }

    #[test]
    fn undo_memory_has_a_limit() {
        let row = vec!["x".repeat(1 << 20)];
        let mut t = Table::new(vec![Arc::new(Row::new(&row))], Dialect::default());
        for i in 0..80 {
            t.set(vec![(0, 0, format!("{i}{}", row[0]))]);
        }
        assert!(t.undo.len() < 40 && t.undo_bytes <= UNDO_BYTES);
    }
}
