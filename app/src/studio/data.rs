//! Reads JSON, JSON Lines, SQLite, Excel and delimited files as one table.
//!
//! Only delimited files can be written back. The rest are for looking at.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rusqlite::types::ValueRef;
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use super::file::{self, Loaded};
use super::table::{self, Dialect, Row, Table};
use crate::i18n::tr;

const CSV_BYTES: u64 = 24 << 20;
const JSON_BYTES: u64 = 32 << 20;
const READ_ROWS: usize = 100_000;
const CELL_CHARS: usize = 2_000;

pub struct Sheet {
    pub table: Table,
    /// Tables of a database or sheets of a workbook.
    pub names: Vec<String>,
    pub active: usize,
    /// The first row names the columns.
    pub header: bool,
    /// What was left out, if anything.
    pub note: Option<String>,
}

pub fn load(path: &Path, active: usize) -> Result<Loaded<Sheet>, String> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "csv" | "tsv" => delimited(path, ext == "tsv"),
        "xlsx" => workbook(path, active),
        "json" => json(path, false),
        "jsonl" | "ndjson" => json(path, true),
        _ if super::is_database(path) => database(path, active),
        _ => Err(tr("This file type can't be shown as a table")),
    }
}

fn delimited(path: &Path, tabs: bool) -> Result<Loaded<Sheet>, String> {
    let (bytes, whole) = file::read_limited(path, CSV_BYTES)?;
    let stamp = whole.then(|| file::stamp_of(&bytes)).flatten();
    let utf8 = std::str::from_utf8(&bytes).is_ok();
    let (text, shape) = if utf8 {
        file::decode(bytes)?
    } else {
        // A cut can land inside a character, and old files may not be UTF-8.
        (String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string(), Default::default())
    };
    let delim = if tabs { '\t' } else { table::sniff(&text) };
    let (mut rows, dialect, all) = table::parse(&text, delim);
    if !whole {
        rows.pop();
    }
    let read_only = if !whole || !all {
        Some(tr("This file is large, so only the first part is shown and it can't be edited here"))
    } else if !utf8 {
        Some(tr("This file is not UTF-8 text, so it can't be edited here"))
    } else {
        None
    };
    let header = table::looks_like_header(&rows);
    let mut sheet = Sheet { table: Table::new(rows, dialect), names: vec![], active: 0, header, note: None };
    sheet.table.bom = shape.bom;
    Ok(Loaded { value: sheet, stamp, read_only })
}

fn view(names: Vec<String>, active: usize, header: bool, rows: Vec<Arc<Row>>, cut: bool) -> Loaded<Sheet> {
    let note = cut.then(|| crate::tf!("Showing the first {n} rows", n = rows.len().saturating_sub(1)));
    Loaded { value: Sheet { table: Table::new(rows, Dialect::default()), names, active, header, note }, stamp: None, read_only: Some(tr("Read only")) }
}

fn workbook(path: &Path, active: usize) -> Result<Loaded<Sheet>, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > JSON_BYTES {
        return Err(tr("This file is too large to open here"));
    }
    let crate::office_preview::OfficeDoc::Spreadsheet(doc) = crate::office_preview::load_office_doc(path)? else {
        return Err(tr("This file type can't be shown as a table"));
    };
    let names: Vec<String> = doc.sheets.iter().map(|s| s.name.clone()).collect();
    let active = active.min(names.len().saturating_sub(1));
    let rows: Vec<Arc<Row>> = doc
        .sheets
        .get(active)
        .map(|s| s.rows.iter().take(READ_ROWS).map(|r| Arc::new(Row::new(&r.iter().map(|c| c.value.as_str()).collect::<Vec<_>>()))).collect())
        .unwrap_or_default();
    let cut = doc.sheets.get(active).is_some_and(|s| s.rows.len() > READ_ROWS);
    let header = table::looks_like_header(&rows);
    Ok(view(names, active, header, rows, cut))
}

/// Collects records while the parser walks the file, so the whole document
/// is never held as a tree. Columns keep the order they first appear in.
#[derive(Default)]
struct Records {
    names: Vec<String>,
    index: HashMap<String, usize>,
    rows: Vec<Vec<String>>,
    cut: bool,
}

fn show(v: &Value) -> String {
    let s = match v {
        Value::Null => return String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    clip(s)
}

fn clip(mut s: String) -> String {
    if s.len() > CELL_CHARS {
        let end = s.floor_char_boundary(CELL_CHARS);
        s.truncate(end);
        s.push('…');
    }
    s
}

impl Records {
    fn col(&mut self, name: String) -> Option<usize> {
        if let Some(i) = self.index.get(&name) {
            return Some(*i);
        }
        if self.names.len() >= 256 {
            self.cut = true;
            return None;
        }
        self.names.push(name.clone());
        self.index.insert(name, self.names.len() - 1);
        Some(self.names.len() - 1)
    }

    fn finish(self) -> Vec<Arc<Row>> {
        let mut out = vec![Arc::new(Row::new(&self.names))];
        out.extend(self.rows.iter().map(|r| Arc::new(Row::new(r))));
        out
    }
}

/// One record: an object spreads over columns, anything else is one value.
struct One<'a>(&'a mut Records);

impl<'de> DeserializeSeed<'de> for One<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

macro_rules! scalar {
    ($($f:ident $t:ty),*) => {$(
        fn $f<E: serde::de::Error>(self, v: $t) -> Result<(), E> {
            self.value(Value::from(v));
            Ok(())
        }
    )*};
}

impl One<'_> {
    fn value(self, v: Value) {
        if let Some(c) = self.0.col("value".into()) {
            let mut row = vec![String::new(); c + 1];
            row[c] = show(&v);
            self.0.rows.push(row);
        }
    }
}

impl<'de> Visitor<'de> for One<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a record")
    }
    scalar!(visit_bool bool, visit_i64 i64, visit_u64 u64, visit_f64 f64, visit_str &str);
    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        self.value(Value::Null);
        Ok(())
    }
    fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> Result<(), M::Error> {
        let mut row = vec![];
        while let Some(k) = m.next_key::<String>()? {
            let v: Value = m.next_value()?;
            if let Some(c) = self.0.col(k) {
                if row.len() <= c {
                    row.resize(c + 1, String::new());
                }
                row[c] = show(&v);
            }
        }
        self.0.rows.push(row);
        Ok(())
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut s: S) -> Result<(), S::Error> {
        // A list of lists: number the columns.
        let (mut row, mut i) = (vec![], 0);
        while let Some(v) = s.next_element::<Value>()? {
            i += 1;
            if let Some(c) = self.0.col(i.to_string()) {
                row.resize(c + 1, String::new());
                row[c] = show(&v);
            }
        }
        self.0.rows.push(row);
        Ok(())
    }
}

struct List<'a>(&'a mut Records);

impl<'de> Visitor<'de> for List<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a list")
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut s: S) -> Result<(), S::Error> {
        while self.0.rows.len() < READ_ROWS {
            if s.next_element_seed(One(self.0))?.is_none() {
                return Ok(());
            }
        }
        while s.next_element::<IgnoredAny>()?.is_some() {
            self.0.cut = true;
        }
        Ok(())
    }
}

fn json(path: &Path, lines: bool) -> Result<Loaded<Sheet>, String> {
    let (mut bytes, whole) = file::read_limited(path, JSON_BYTES)?;
    if !whole && !lines {
        return Err(tr("This file is too large to open here"));
    }
    if !whole {
        let end = bytes.iter().rposition(|b| *b == b'\n').unwrap_or(0);
        bytes.truncate(end);
    }
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_start_matches('\u{feff}').trim();
    let mut rec = Records { cut: !whole, ..Default::default() };
    let bad = |line: usize, e: serde_json::Error| {
        let line = if lines { line } else { e.line() };
        crate::tf!("Line {line} is not valid JSON: {error}", line = line, error = e)
    };
    if lines {
        for (i, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            if rec.rows.len() >= READ_ROWS {
                rec.cut = true;
                break;
            }
            One(&mut rec).deserialize(&mut serde_json::Deserializer::from_str(line)).map_err(|e| bad(i + 1, e))?;
        }
    } else if text.starts_with('[') {
        let mut d = serde_json::Deserializer::from_str(text);
        d.deserialize_seq(List(&mut rec)).and_then(|_| d.end()).map_err(|e| bad(0, e))?;
    } else {
        // An object: show its longest list of records, or its own keys.
        let v: Value = serde_json::from_str(text).map_err(|e| bad(0, e))?;
        let list = v.as_object().and_then(|o| o.iter().filter_map(|(k, v)| v.as_array().map(|a| (k, a))).filter(|(_, a)| a.iter().any(Value::is_object)).max_by_key(|(_, a)| a.len()));
        if let Some((_, items)) = list {
            let s = Value::Array(items.clone()).to_string();
            serde_json::Deserializer::from_str(&s).deserialize_seq(List(&mut rec)).map_err(|e| bad(0, e))?;
        } else if let Some(o) = v.as_object() {
            rec.names = vec!["key".into(), "value".into()];
            rec.rows = o.iter().map(|(k, v)| vec![k.clone(), show(v)]).collect();
        } else {
            One(&mut rec).value(v);
        }
    }
    let cut = rec.cut;
    Ok(view(vec![], 0, true, rec.finish(), cut))
}

fn open_database(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    use rusqlite::OpenFlags;
    // Without a log there is nothing to share, and an immutable open leaves
    // no side files next to the person's database.
    let quiet = !file::wal_of(path).exists();
    let mut uri = String::from("file:");
    let text = path.to_string_lossy().replace('\\', "/");
    if text.as_bytes().get(1) == Some(&b':') {
        uri.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') { uri.push(b as char) } else { uri.push_str(&format!("%{b:02X}")) }
    }
    uri.push_str(if quiet { "?mode=ro&immutable=1" } else { "?mode=ro" });
    let db = rusqlite::Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(db)
}

fn database(path: &Path, active: usize) -> Result<Loaded<Sheet>, String> {
    let run = || -> rusqlite::Result<Loaded<Sheet>> {
        let db = open_database(path)?;
        let names: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        // With nothing chosen yet, an empty table is a poor first sight.
        let holds = |n: &String| db.query_row(&format!("SELECT 1 FROM \"{}\" LIMIT 1", n.replace('"', "\"\"")), [], |_| Ok(())).is_ok();
        let active = if active == usize::MAX { names.iter().take(32).position(holds).unwrap_or(0) } else { active.min(names.len().saturating_sub(1)) };
        let Some(name) = names.get(active) else { return Ok(view(names, 0, false, vec![], false)) };
        let mut q = db.prepare(&format!("SELECT * FROM \"{}\" LIMIT {}", name.replace('"', "\"\""), READ_ROWS + 1))?;
        let cols = q.column_count().min(table::MAX_COLS);
        let mut rows = vec![Arc::new(Row::new(&q.column_names()[..cols]))];
        let (mut found, mut bytes, mut cut) = (q.query([])?, 0usize, false);
        while let Some(r) = found.next()? {
            if rows.len() > READ_ROWS || bytes > JSON_BYTES as usize {
                cut = true;
                break;
            }
            let mut cells = Vec::with_capacity(cols);
            for c in 0..cols {
                let s = match r.get_ref(c)? {
                    ValueRef::Null => String::new(),
                    ValueRef::Integer(i) => i.to_string(),
                    ValueRef::Real(f) => f.to_string(),
                    ValueRef::Text(t) => clip(String::from_utf8_lossy(&t[..t.len().min(CELL_CHARS * 4)]).into_owned()),
                    ValueRef::Blob(b) => crate::tf!("{n} bytes", n = b.len()),
                };
                bytes += s.len();
                cells.push(s);
            }
            rows.push(Arc::new(Row::new(&cells)));
        }
        drop(found);
        drop(q);
        Ok(view(names, active, true, rows, cut))
    };
    run().map_err(|e| e.to_string())
}

/// The chart's first guess: the first column of numbers, labelled by the
/// first column of anything else.
pub fn guess_axes(rows: &[Arc<Row>], cols: usize, header: bool) -> (Option<usize>, Option<usize>) {
    let sample = || rows.iter().skip(usize::from(header)).take(50);
    let numeric = |c: usize| {
        let filled = sample().filter(|r| !r.cell(c).trim().is_empty()).count();
        filled > 0 && sample().filter(|r| super::formula::number(r.cell(c)).is_some() || r.cell(c).starts_with('=')).count() * 10 >= filled * 8
    };
    let label = (0..cols).find(|c| !numeric(*c));
    // An id column is numeric but dull, so prefer a later one.
    let nums: Vec<usize> = (0..cols).filter(|c| numeric(*c)).collect();
    let dull = |c: &usize| header && rows.first().is_some_and(|r| matches!(r.cell(*c).to_lowercase().as_str(), "id" | "year" | "index" | "rowid"));
    let y = nums.iter().find(|c| !dull(c)).or(nums.first()).copied();
    if label.is_none() && nums.len() > 1 {
        // All numbers: the first is most likely what the others are about.
        return (Some(nums[0]), y.filter(|y| *y != nums[0]).or(Some(nums[1])));
    }
    (label, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(name: &str, body: &[u8]) -> Result<Loaded<Sheet>, String> {
        let dir = file::temp_dir(&format!("data-{name}"));
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let out = load(&p, 0);
        std::fs::remove_dir_all(dir).unwrap();
        out
    }

    fn cells(s: &Sheet) -> Vec<Vec<String>> {
        s.table.rows.iter().map(|r| r.cells().map(str::to_string).collect()).collect()
    }

    #[test]
    fn json_keeps_column_order_and_fills_gaps() {
        let s = sheet("a.json", br#"[{"z":1,"a":"x"},{"b":{"n":[1]},"z":2.5},null]"#).unwrap();
        assert_eq!(cells(&s.value), [vec!["z", "a", "b", "value"], vec!["1", "x"], vec!["2.5", "", "{\"n\":[1]}"], vec!["", "", "", ""]]);
        assert!(s.read_only.is_some());
        let s = sheet("b.json", br#"{"meta":1,"items":[{"a":1},{"a":2}]}"#).unwrap();
        assert_eq!(cells(&s.value), [["a"], ["1"], ["2"]]);
        let s = sheet("c.json", br#"{"k":1,"j":"v"}"#).unwrap();
        assert_eq!(cells(&s.value).len(), 3);
    }

    #[test]
    fn json_lines_name_the_bad_line() {
        let s = sheet("a.jsonl", b"{\"a\":1}\n\n{\"a\":2}\n").unwrap();
        assert_eq!(cells(&s.value), [["a"], ["1"], ["2"]]);
        assert!(sheet("b.jsonl", b"{\"a\":1}\n{oops}\n").err().unwrap().contains("Line 2"));
        assert!(sheet("d.json", b"[{\"a\":1}] trailing").is_err());
    }

    #[test]
    fn sqlite_opens_read_only_and_leaves_no_files() {
        let dir = file::temp_dir("sqlite");
        let p = dir.join("my data#1.sqlite");
        let db = rusqlite::Connection::open(&p).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE \"a \"\"b\"(id INTEGER, name TEXT, raw BLOB); INSERT INTO \"a \"\"b\" VALUES (1,'x',x'0102'),(2,NULL,NULL); CREATE TABLE z(q);").unwrap();
        drop(db);
        let s = load(&p, 0).unwrap();
        assert_eq!(s.value.names, ["a \"b", "z"]);
        assert_eq!(cells(&s.value), [["id", "name", "raw"], ["1", "x", "2 bytes"], ["2", "", ""]]);
        assert!(s.read_only.is_some());
        assert_eq!(cells(&load(&p, 1).unwrap().value), [["q"]]);
        assert_eq!(load(&p, usize::MAX).unwrap().value.active, 0);
        assert!(open_database(&p).unwrap().execute("DELETE FROM z", []).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_csv_that_is_not_utf8_can_be_read_but_not_edited() {
        let s = sheet("latin.csv", b"name,n\ncaf\xe9,1\n").unwrap();
        assert!(s.read_only.is_some());
        let s = sheet("ok.csv", b"name,n\nx,1\n").unwrap();
        assert!(s.read_only.is_none() && s.value.header);
    }

    #[test]
    fn a_chart_picks_a_label_and_a_number() {
        let (rows, ..) = table::parse("id,city,sales\n1,Oslo,20\n2,Rome,\n3,Lima,7\n", ',');
        assert_eq!(guess_axes(&rows, 3, true), (Some(1), Some(2)));
        let (rows, ..) = table::parse("x,y\n1,2\n2,3\n", ',');
        assert_eq!(guess_axes(&rows, 2, true), (Some(0), Some(1)));
    }
}
