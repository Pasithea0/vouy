//! Simple spreadsheet formulas over a grid of text.
//!
//! A CSV file has no formula type. A formula is saved as the text the person
//! typed, such as `=SUM(A2:A9)`. Excel, Numbers and LibreOffice work it out
//! again when they open the file; other programs see the text.

use std::collections::{HashMap, HashSet};

/// Cells one recalculation may read before it gives up.
const BUDGET: usize = 4_000_000;
const DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Axis {
    Row,
    Col,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Num(f64),
    Text(String),
    Blank,
    Err(&'static str),
}

/// A plain number, as people type it. `inf` and `nan` are words, not numbers.
pub fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.bytes().any(|b| b.is_ascii_digit()) || !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')) {
        return None;
    }
    s.parse().ok()
}

pub fn show(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if n.abs() >= 1e15 || n.abs() < 1e-9 {
        return format!("{n:e}");
    }
    let s = format!("{n:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub fn col_name(mut c: usize) -> String {
    let mut out = vec![];
    loop {
        out.push(b'A' + (c % 26) as u8);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    out.iter().rev().map(|b| *b as char).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Ref {
    row: usize,
    col: usize,
    fixed_row: bool,
    fixed_col: bool,
}

impl Ref {
    fn show(&self) -> String {
        format!("{}{}{}{}", if self.fixed_col { "$" } else { "" }, col_name(self.col), if self.fixed_row { "$" } else { "" }, self.row + 1)
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Num(f64),
    Str(String),
    Ref(Ref),
    Name(String),
    Op(char),
}

/// Reads `$A$1` at the start of `s`.
fn read_ref(s: &str) -> Option<(Ref, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    let fixed_col = b.first() == Some(&b'$');
    i += usize::from(fixed_col);
    let (from, mut col) = (i, 0usize);
    while i < b.len() && b[i].is_ascii_alphabetic() && i - from < 4 {
        col = col * 26 + (b[i].to_ascii_uppercase() - b'A') as usize + 1;
        i += 1;
    }
    if i == from || i - from > 3 {
        return None;
    }
    let fixed_row = b.get(i) == Some(&b'$');
    i += usize::from(fixed_row);
    let from = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let row: usize = s[from..i].parse().ok()?;
    if row == 0 || row > 10_000_000 || b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'(' | b'_')) {
        return None;
    }
    Some((Ref { row: row - 1, col: col - 1, fixed_row, fixed_col }, i))
}

/// Tokens of a formula without its `=`, each with where it sits.
fn tokens(s: &str) -> Result<Vec<(Token, std::ops::Range<usize>)>, &'static str> {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let from = i;
        let t = match b[i] {
            c if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'"' => {
                let mut text = String::new();
                i += 1;
                loop {
                    let end = s[i..].find('"').ok_or("#ERROR")? + i;
                    text.push_str(&s[i..end]);
                    i = end + 1;
                    if b.get(i) != Some(&b'"') {
                        break;
                    }
                    text.push('"');
                    i += 1;
                }
                Token::Str(text)
            }
            c if c.is_ascii_digit() || c == b'.' => {
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || (matches!(b[i], b'e' | b'E') && b.get(i + 1).is_some_and(|n| n.is_ascii_digit() || matches!(n, b'-' | b'+')))) {
                    i += if matches!(b[i], b'e' | b'E') { 2 } else { 1 };
                }
                Token::Num(s[from..i].parse().map_err(|_| "#ERROR")?)
            }
            c if c.is_ascii_alphabetic() || c == b'$' => {
                if let Some((r, n)) = read_ref(&s[i..]) {
                    i += n;
                    Token::Ref(r)
                } else {
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                        i += 1;
                    }
                    if i == from {
                        return Err("#ERROR");
                    }
                    Token::Name(s[from..i].to_ascii_uppercase())
                }
            }
            b'#' => return Err("#REF!"),
            c @ (b'+' | b'-' | b'*' | b'/' | b'(' | b')' | b',' | b';' | b':') => {
                i += 1;
                Token::Op(c as char)
            }
            _ => return Err("#ERROR"),
        };
        out.push((t, from..i));
    }
    Ok(out)
}

#[derive(Clone, Debug)]
enum Expr {
    Num(f64),
    Str(String),
    Cell(usize, usize),
    Range(usize, usize, usize, usize),
    Neg(Box<Expr>),
    Bin(char, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum Func {
    Sum,
    Average,
    Min,
    Max,
    Count,
}

struct Parser {
    toks: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn eat(&mut self, c: char) -> bool {
        let hit = self.toks.get(self.at) == Some(&Token::Op(c));
        self.at += usize::from(hit);
        hit
    }

    fn expr(&mut self) -> Result<Expr, &'static str> {
        self.depth += 1;
        if self.depth > DEPTH {
            return Err("#ERROR");
        }
        let mut left = self.term()?;
        loop {
            let op = if self.eat('+') { '+' } else if self.eat('-') { '-' } else { break };
            left = Expr::Bin(op, Box::new(left), Box::new(self.term()?));
        }
        self.depth -= 1;
        Ok(left)
    }

    fn term(&mut self) -> Result<Expr, &'static str> {
        let mut left = self.atom()?;
        loop {
            let op = if self.eat('*') { '*' } else if self.eat('/') { '/' } else { break };
            left = Expr::Bin(op, Box::new(left), Box::new(self.atom()?));
        }
        Ok(left)
    }

    fn atom(&mut self) -> Result<Expr, &'static str> {
        let mut minus = false;
        loop {
            if self.eat('-') {
                minus = !minus;
            } else if !self.eat('+') {
                break;
            }
        }
        let t = self.toks.get(self.at).cloned().ok_or("#ERROR")?;
        self.at += 1;
        let e = match t {
            Token::Num(n) => Expr::Num(n),
            Token::Str(s) => Expr::Str(s),
            Token::Ref(a) => {
                if self.eat(':') {
                    let Some(Token::Ref(b)) = self.toks.get(self.at).cloned() else { return Err("#ERROR") };
                    self.at += 1;
                    Expr::Range(a.row.min(b.row), a.col.min(b.col), a.row.max(b.row), a.col.max(b.col))
                } else {
                    Expr::Cell(a.row, a.col)
                }
            }
            Token::Op('(') => {
                let e = self.expr()?;
                if !self.eat(')') {
                    return Err("#ERROR");
                }
                e
            }
            Token::Name(n) => {
                let f = match n.as_str() {
                    "SUM" => Func::Sum,
                    "AVERAGE" | "AVG" => Func::Average,
                    "MIN" => Func::Min,
                    "MAX" => Func::Max,
                    "COUNT" => Func::Count,
                    _ => return Err("#NAME?"),
                };
                if !self.eat('(') {
                    return Err("#NAME?");
                }
                let mut args = vec![];
                while !self.eat(')') {
                    if !args.is_empty() && !self.eat(',') && !self.eat(';') {
                        return Err("#ERROR");
                    }
                    args.push(self.expr()?);
                }
                Expr::Call(f, args)
            }
            Token::Op(_) => return Err("#ERROR"),
        };
        Ok(if minus { Expr::Neg(Box::new(e)) } else { e })
    }
}

fn parse(src: &str) -> Result<Expr, &'static str> {
    let toks = tokens(src.strip_prefix('=').unwrap_or(src))?.into_iter().map(|t| t.0).collect();
    let mut p = Parser { toks, at: 0, depth: 0 };
    let e = p.expr()?;
    if p.at == p.toks.len() { Ok(e) } else { Err("#ERROR") }
}

/// Works out cells on demand and remembers them until the sheet changes.
#[derive(Default)]
pub struct Calc {
    done: HashMap<(usize, usize), Value>,
}

/// The grid a formula reads from.
pub trait Grid {
    fn rows(&self) -> usize;
    fn cols(&self) -> usize;
    fn text(&self, r: usize, c: usize) -> &str;
}

impl Grid for super::table::Table {
    fn rows(&self) -> usize {
        self.rows.len()
    }
    fn cols(&self) -> usize {
        self.cols
    }
    fn text(&self, r: usize, c: usize) -> &str {
        self.cell(r, c)
    }
}

impl Calc {
    pub fn clear(&mut self) {
        self.done.clear();
    }

    fn plain(&self, g: &dyn Grid, r: usize, c: usize) -> Value {
        let s = g.text(r, c);
        if s.starts_with('=') && s.len() > 1 {
            return self.done.get(&(r, c)).cloned().unwrap_or(Value::Err("#ERROR"));
        }
        match number(s) {
            Some(n) => Value::Num(n),
            None if s.is_empty() => Value::Blank,
            None => Value::Text(s.to_string()),
        }
    }

    /// The value of a cell. Chains of formulas are walked with a list instead
    /// of recursion, so a running total down a long column is fine.
    pub fn value(&mut self, g: &dyn Grid, r: usize, c: usize) -> Value {
        let is_formula = |r: usize, c: usize| {
            let s = g.text(r, c);
            s.len() > 1 && s.starts_with('=')
        };
        if !is_formula(r, c) || self.done.contains_key(&(r, c)) {
            return self.plain(g, r, c);
        }
        let mut budget = BUDGET;
        let mut open: HashSet<(usize, usize)> = HashSet::new();
        let mut stack: Vec<((usize, usize), Option<Expr>)> = vec![((r, c), None)];
        while let Some((at, expr)) = stack.pop() {
            if self.done.contains_key(&at) {
                continue;
            }
            if let Some(e) = expr {
                let v = match self.eval(g, &e, &mut budget) {
                    Value::Blank => Value::Num(0.),
                    v => v,
                };
                open.remove(&at);
                self.done.insert(at, v);
                continue;
            }
            if !open.insert(at) {
                self.done.insert(at, Value::Err("#CYCLE"));
                continue;
            }
            match parse(g.text(at.0, at.1)) {
                Err(e) => {
                    self.done.insert(at, Value::Err(e));
                }
                Ok(e) => {
                    let mut needs = vec![];
                    let fits = visit(&e, g, &mut budget, &mut |r, c| {
                        if is_formula(r, c) && !self.done.contains_key(&(r, c)) {
                            needs.push((r, c));
                        }
                    });
                    if !fits {
                        self.done.insert(at, Value::Err("#LIMIT"));
                        continue;
                    }
                    if needs.iter().any(|n| open.contains(n)) {
                        self.done.insert(at, Value::Err("#CYCLE"));
                        continue;
                    }
                    stack.push((at, Some(e)));
                    stack.extend(needs.into_iter().map(|n| (n, None)));
                }
            }
        }
        self.plain(g, r, c)
    }

    fn eval(&self, g: &dyn Grid, e: &Expr, budget: &mut usize) -> Value {
        match e {
            Expr::Num(n) => Value::Num(*n),
            Expr::Str(s) => Value::Text(s.clone()),
            Expr::Cell(r, c) => self.plain(g, *r, *c),
            Expr::Range(..) => Value::Err("#VALUE!"),
            Expr::Neg(e) => match as_num(self.eval(g, e, budget)) {
                Ok(n) => Value::Num(-n),
                Err(e) => Value::Err(e),
            },
            Expr::Bin(op, a, b) => {
                let (a, b) = match (as_num(self.eval(g, a, budget)), as_num(self.eval(g, b, budget))) {
                    (Ok(a), Ok(b)) => (a, b),
                    (Err(e), _) | (_, Err(e)) => return Value::Err(e),
                };
                Value::Num(match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ if b == 0. => return Value::Err("#DIV/0!"),
                    _ => a / b,
                })
            }
            Expr::Call(f, args) => {
                let (mut n, mut sum, mut lo, mut hi, mut bad) = (0usize, 0., f64::INFINITY, f64::NEG_INFINITY, None);
                let mut take = |x: f64| {
                    n += 1;
                    sum += x;
                    lo = lo.min(x);
                    hi = hi.max(x);
                };
                for a in args {
                    if let Expr::Range(r1, c1, r2, c2) = *a {
                        for r in r1..=r2.min(g.rows().wrapping_sub(1)) {
                            if r >= g.rows() {
                                break;
                            }
                            for c in c1..=c2.min(g.cols()) {
                                // Text and blanks in a range don't count, as in other spreadsheets.
                                match self.plain(g, r, c) {
                                    Value::Num(x) => take(x),
                                    Value::Err(e) => bad = bad.or(Some(e)),
                                    _ => {}
                                }
                            }
                        }
                    } else {
                        match self.eval(g, a, budget) {
                            Value::Num(x) => take(x),
                            Value::Err(e) => bad = bad.or(Some(e)),
                            _ => {}
                        }
                    }
                }
                if let (Some(e), false) = (bad, matches!(f, Func::Count)) {
                    return Value::Err(e);
                }
                Value::Num(match f {
                    Func::Count => n as f64,
                    Func::Sum => sum,
                    Func::Average if n == 0 => return Value::Err("#DIV/0!"),
                    Func::Average => sum / n as f64,
                    Func::Min | Func::Max if n == 0 => 0.,
                    Func::Min => lo,
                    Func::Max => hi,
                })
            }
        }
    }
}

fn as_num(v: Value) -> Result<f64, &'static str> {
    match v {
        Value::Num(n) => Ok(n),
        Value::Blank => Ok(0.),
        Value::Text(_) => Err("#VALUE!"),
        Value::Err(e) => Err(e),
    }
}

/// Calls `f` for every cell the formula reads. False when that is too many.
fn visit(e: &Expr, g: &dyn Grid, budget: &mut usize, f: &mut dyn FnMut(usize, usize)) -> bool {
    match e {
        Expr::Num(_) | Expr::Str(_) => true,
        Expr::Cell(r, c) => {
            f(*r, *c);
            true
        }
        Expr::Range(r1, c1, r2, c2) => {
            let (r2, c2) = ((r2 + 1).min(g.rows()), (c2 + 1).min(g.cols()));
            let count = r2.saturating_sub(*r1) * c2.saturating_sub(*c1);
            if count > *budget {
                return false;
            }
            *budget -= count;
            for r in *r1..r2 {
                for c in *c1..c2 {
                    f(r, c);
                }
            }
            true
        }
        Expr::Neg(e) => visit(e, g, budget, f),
        Expr::Bin(_, a, b) => visit(a, g, budget, f) && visit(b, g, budget, f),
        Expr::Call(_, args) => args.iter().all(|a| visit(a, g, budget, f)),
    }
}

fn rewrite(src: &str, f: impl Fn(Ref) -> Ref) -> String {
    let Some(body) = src.strip_prefix('=') else { return src.into() };
    let Ok(toks) = tokens(body) else { return src.into() };
    let mut out = String::from("=");
    let mut from = 0;
    for (t, span) in toks {
        if let Token::Ref(r) = t {
            out.push_str(&body[from..span.start]);
            out.push_str(&f(r).show());
            from = span.end;
        }
    }
    out.push_str(&body[from..]);
    out
}

/// Points a formula at the same cells after `by` lines were added at `at`
/// (or `-by` lines removed from there).
pub fn shift(src: &str, axis: Axis, at: usize, by: isize) -> String {
    let Some(body) = src.strip_prefix('=') else { return src.into() };
    let Ok(toks) = tokens(body) else { return src.into() };
    let get = |r: &Ref| if axis == Axis::Row { r.row } else { r.col };
    let with = |r: Ref, v: usize| if axis == Axis::Row { Ref { row: v, ..r } } else { Ref { col: v, ..r } };
    let gone = if by < 0 { at..at + by.unsigned_abs() } else { 0..0 };
    let moved = |v: usize| if v < at { v } else { v.saturating_add_signed(by) };
    let mut out = String::from("=");
    let (mut from, mut i) = (0, 0);
    while i < toks.len() {
        let Token::Ref(a) = &toks[i].0 else {
            i += 1;
            continue;
        };
        out.push_str(&body[from..toks[i].1.start]);
        let pair = match (toks.get(i + 1), toks.get(i + 2)) {
            (Some((Token::Op(':'), _)), Some((Token::Ref(b), span))) => Some((*b, span.end)),
            _ => None,
        };
        if let Some((b, end)) = pair {
            // A range shrinks around what was removed.
            let (a, b) = if get(a) <= get(&b) { (*a, b) } else { (b, *a) };
            let (lo, hi) = (get(&a), get(&b));
            if gone.contains(&lo) && gone.contains(&hi) {
                out.push_str("#REF!");
            } else {
                let lo = if gone.contains(&lo) { at } else { moved(lo) };
                let hi = if gone.contains(&hi) { at.saturating_sub(1) } else { moved(hi) };
                out.push_str(&format!("{}:{}", with(a, lo).show(), with(b, hi).show()));
            }
            from = end;
            i += 3;
        } else {
            if gone.contains(&get(a)) {
                out.push_str("#REF!");
            } else {
                out.push_str(&with(*a, moved(get(a))).show());
            }
            from = toks[i].1.end;
            i += 1;
        }
    }
    out.push_str(&body[from..]);
    out
}

/// Follows a row that sorting moved: references to that same row go with it.
pub fn move_row(src: &str, from: usize, to: usize) -> String {
    rewrite(src, |r| if r.row == from && !r.fixed_row { Ref { row: to, ..r } } else { r })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cells(Vec<Vec<String>>);
    impl Grid for Cells {
        fn rows(&self) -> usize {
            self.0.len()
        }
        fn cols(&self) -> usize {
            self.0.iter().map(|r| r.len()).max().unwrap_or(0)
        }
        fn text(&self, r: usize, c: usize) -> &str {
            self.0.get(r).and_then(|x| x.get(c)).map_or("", |s| s)
        }
    }
    fn grid(rows: &[&[&str]]) -> Cells {
        Cells(rows.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect())
    }
    fn calc(rows: &[&[&str]], r: usize, c: usize) -> Value {
        Calc::default().value(&grid(rows), r, c)
    }

    #[test]
    fn arithmetic_and_functions() {
        let g: &[&[&str]] = &[&["1", "2", "x"], &["3", "", "=A1+B1*2-(A2/3)"], &["=sum(A1:B2; 4)", "=AVERAGE(A1:C1)", "=COUNT(A1:C2)"], &["=MIN(A1:B2)", "=MAX(A1:B2)", "=-A1"]];
        assert_eq!(calc(g, 1, 2), Value::Num(4.));
        assert_eq!(calc(g, 2, 0), Value::Num(10.));
        assert_eq!(calc(g, 2, 1), Value::Num(1.5));
        assert_eq!(calc(g, 2, 2), Value::Num(4.), "counts numbers, and the formula in C2");
        assert_eq!((calc(g, 3, 0), calc(g, 3, 1), calc(g, 3, 2)), (Value::Num(1.), Value::Num(3.), Value::Num(-1.)));
    }

    #[test]
    fn mistakes_have_names() {
        for (f, want) in [("=1/0", "#DIV/0!"), ("=A1", "#CYCLE"), ("=NOPE(1)", "#NAME?"), ("=1+", "#ERROR"), ("=\"a\"+1", "#VALUE!"), ("=#REF!+1", "#REF!"), ("=1)", "#ERROR"), ("=é", "#ERROR")] {
            assert_eq!(calc(&[&[f]], 0, 0), Value::Err(want), "{f}");
        }
        assert_eq!(calc(&[&["=B1", "=A1"]], 0, 0), Value::Err("#CYCLE"));
        assert_eq!(calc(&[&["="]], 0, 0), Value::Text("=".into()));
        assert_eq!(calc(&[&[&format!("={}1{}", "(".repeat(5000), ")".repeat(5000))]], 0, 0), Value::Err("#ERROR"));
    }

    #[test]
    fn a_long_running_total_does_not_recurse() {
        let mut rows = vec![vec!["1".to_string(), "=A1".to_string()]];
        for r in 1..60_000 {
            rows.push(vec!["1".into(), format!("=B{r}+A{}", r + 1)]);
        }
        assert_eq!(Calc::default().value(&Cells(rows), 59_999, 1), Value::Num(60_000.));
    }

    #[test]
    fn references_follow_inserts_and_deletes() {
        assert_eq!(shift("=A1+$B$3", Axis::Row, 1, 1), "=A1+$B$4");
        assert_eq!(shift("=SUM(A2:A5)", Axis::Row, 2, -2), "=SUM(A2:A3)");
        assert_eq!(shift("=SUM(A2:A5)", Axis::Row, 1, -4), "=SUM(#REF!)");
        assert_eq!(shift("=A2*2", Axis::Row, 1, -1), "=#REF!*2");
        assert_eq!(shift("=\"A2\"", Axis::Row, 0, 1), "=\"A2\"");
        assert_eq!(shift("=Z1", Axis::Col, 0, 1), "=AA1");
        assert_eq!(move_row("=A2*$B$2+C9", 1, 5), "=A6*$B$2+C9");
    }

    #[test]
    fn names_and_numbers_read_like_a_spreadsheet() {
        assert_eq!([0, 25, 26, 701, 702].map(col_name), ["A", "Z", "AA", "ZZ", "AAA"]);
        assert_eq!([0.1 + 0.2, -2., 1e20, 0.].map(show), ["0.3", "-2", "1e20", "0"]);
        assert_eq!(number("inf"), None);
        assert_eq!(number(" 12.5 "), Some(12.5));
        assert_eq!(number("2024-01-02"), None);
    }
}
