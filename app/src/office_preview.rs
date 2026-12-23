use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, prelude::*, px,
};

use crate::theme::Theme;

#[derive(Clone, Debug)]
pub struct SheetCell {
    pub value: String,
    pub formula: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SheetData {
    pub name: String,
    pub rows: Vec<Vec<SheetCell>>,
}

#[derive(Clone, Debug)]
pub struct SpreadsheetDoc {
    #[allow(dead_code)]
    pub title: String,
    pub sheets: Vec<SheetData>,
}

#[derive(Clone, Debug)]
pub enum DocBlock {
    Heading(u8, String),
    Paragraph(String),
    Bullet(String),
    Table(Vec<Vec<String>>),
}

#[derive(Clone, Debug)]
pub struct WordDoc {
    #[allow(dead_code)]
    pub title: String,
    pub blocks: Vec<DocBlock>,
}

#[derive(Clone, Debug)]
pub struct SlideData {
    #[allow(dead_code)]
    pub index: usize,
    pub title: String,
    pub bullets: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct DeckDoc {
    #[allow(dead_code)]
    pub title: String,
    pub slides: Vec<SlideData>,
}

#[derive(Clone, Debug)]
pub struct PdfDoc {
    pub title: String,
    pub path: PathBuf,
    pub file_url: String,
    pub bytes: u64,
    pub page_count: Option<usize>,
    pub excerpt: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum OfficeDoc {
    Spreadsheet(SpreadsheetDoc),
    WordDoc(WordDoc),
    Deck(DeckDoc),
    Pdf(PdfDoc),
}

pub fn is_office_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "xlsx" | "csv" | "tsv" | "docx" | "pptx" | "pdf"
    )
}

pub fn load_office_doc(path: &Path) -> Result<OfficeDoc, String> {
    if !path.is_file() {
        return Err(format!("File not found: {}", path.display()));
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let title = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Document".into());

    match ext.as_str() {
        "csv" => load_delimited(path, &title, ',').map(OfficeDoc::Spreadsheet),
        "tsv" => load_delimited(path, &title, '\t').map(OfficeDoc::Spreadsheet),
        "xlsx" => load_xlsx(path, &title).map(OfficeDoc::Spreadsheet),
        "docx" => load_docx(path, &title).map(OfficeDoc::WordDoc),
        "pptx" => load_pptx(path, &title).map(OfficeDoc::Deck),
        "pdf" => load_pdf(path, &title).map(OfficeDoc::Pdf),
        _ => Err(format!("Unsupported document type: .{ext}")),
    }
}

// ---------------------------------------------------------------------------
// RFC-4180 CSV / TSV parser
// ---------------------------------------------------------------------------

pub fn parse_rfc4180(input: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            row.push(field.trim().to_string());
            field.clear();
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(field.trim().to_string());
            field.clear();
            if row.iter().any(|s| !s.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else if c == '\n' {
            row.push(field.trim().to_string());
            field.clear();
            if row.iter().any(|s| !s.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field.trim().to_string());
        if row.iter().any(|s| !s.is_empty()) {
            rows.push(row);
        }
    }
    rows
}

fn load_delimited(path: &Path, title: &str, delim: char) -> Result<SpreadsheetDoc, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let parsed = parse_rfc4180(&text, delim);
    let cols = parsed.iter().map(Vec::len).max().unwrap_or(0);
    let rows = parsed
        .into_iter()
        .map(|mut r| {
            r.resize(cols, String::new());
            r.into_iter()
                .map(|value| SheetCell { value, formula: None })
                .collect()
        })
        .collect();
    let sheet_name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Sheet1".into());
    Ok(SpreadsheetDoc {
        title: title.to_string(),
        sheets: vec![SheetData {
            name: sheet_name,
            rows,
        }],
    })
}

// ---------------------------------------------------------------------------
// Minimal pure-Rust ZIP central directory reader + system Deflate extraction
// ---------------------------------------------------------------------------

struct ZipEntryMeta {
    name: String,
    method: u16,
    comp_size: usize,
    local_header_offset: usize,
}

fn read_u16_le(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(off)?, *b.get(off + 1)?]))
}

fn read_u32_le(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(off)?,
        *b.get(off + 1)?,
        *b.get(off + 2)?,
        *b.get(off + 3)?,
    ]))
}

fn parse_zip_directory(bytes: &[u8]) -> Vec<ZipEntryMeta> {
    if bytes.len() < 22 {
        return vec![];
    }
    let min_start = bytes.len().saturating_sub(65557);
    let mut eocd = None;
    for i in (min_start..=bytes.len() - 22).rev() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd = Some(i);
            break;
        }
    }
    let Some(eocd_pos) = eocd else { return vec![] };
    let total_entries = read_u16_le(bytes, eocd_pos + 10).unwrap_or(0) as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16).unwrap_or(0) as usize;

    let mut out = Vec::with_capacity(total_entries.min(4096));
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        if pos + 46 > bytes.len() || bytes[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let method = read_u16_le(bytes, pos + 10).unwrap_or(0);
        let comp_size = read_u32_le(bytes, pos + 20).unwrap_or(0) as usize;
        let name_len = read_u16_le(bytes, pos + 28).unwrap_or(0) as usize;
        let extra_len = read_u16_le(bytes, pos + 30).unwrap_or(0) as usize;
        let comment_len = read_u16_le(bytes, pos + 32).unwrap_or(0) as usize;
        let local_header_offset = read_u32_le(bytes, pos + 42).unwrap_or(0) as usize;
        let name_end = pos + 46 + name_len;
        if name_end > bytes.len() {
            break;
        }
        let name = String::from_utf8_lossy(&bytes[pos + 46..name_end]).to_string();
        out.push(ZipEntryMeta {
            name,
            method,
            comp_size,
            local_header_offset,
        });
        pos = name_end + extra_len + comment_len;
    }
    out
}

fn read_zip_entry(path: &Path, zip_bytes: &[u8], entries: &[ZipEntryMeta], entry_name: &str) -> Option<String> {
    let meta = entries.iter().find(|e| e.name == entry_name)?;
    // Fast path: Stored (method 0) directly from memory
    if meta.method == 0 {
        let lh = meta.local_header_offset;
        if lh + 30 <= zip_bytes.len() && zip_bytes[lh..lh + 4] == [0x50, 0x4b, 0x03, 0x04] {
            let nlen = read_u16_le(zip_bytes, lh + 26)? as usize;
            let elen = read_u16_le(zip_bytes, lh + 28)? as usize;
            let data_start = lh + 30 + nlen + elen;
            let data_end = data_start.checked_add(meta.comp_size)?;
            if data_end <= zip_bytes.len() {
                return Some(String::from_utf8_lossy(&zip_bytes[data_start..data_end]).to_string());
            }
        }
    }
    // Deflate path: use OS-native unzip (Unix) or PowerShell ZipFile (Windows)
    #[cfg(not(windows))]
    {
        let out = crate::engine::silent_cmd("unzip")
            .args(["-p", "--"])
            .arg(path)
            .arg(entry_name)
            .output()
            .ok()?;
        if out.status.success() {
            return Some(String::from_utf8_lossy(&out.stdout).to_string());
        }
    }
    #[cfg(windows)]
    {
        let p = crate::config::ps_quoted(&path.to_string_lossy());
        let e = crate::config::ps_quoted(entry_name);
        let script = format!(
            // Without this the text comes back in the console's old code page.
            "[Console]::OutputEncoding=New-Object System.Text.UTF8Encoding $false;\
             Add-Type -AssemblyName System.IO.Compression.FileSystem;\
             $z=[System.IO.Compression.ZipFile]::OpenRead('{p}');\
             try{{$en=$z.GetEntry('{e}');if($en){{$sr=New-Object System.IO.StreamReader($en.Open());$sr.ReadToEnd();$sr.Close()}}}}finally{{$z.Dispose()}}"
        );
        let out = crate::engine::silent_cmd("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .ok()?;
        if out.status.success() {
            return Some(String::from_utf8_lossy(&out.stdout).to_string());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Lightweight XML helpers
// ---------------------------------------------------------------------------

fn decode_xml_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            match ent {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    if let Ok(code) = u32::from_str_radix(&ent[2..], 16)
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                _ if ent.starts_with('#') => {
                    if let Ok(code) = ent[1..].parse::<u32>()
                        && let Some(ch) = char::from_u32(code)
                    {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(ent);
                    out.push(';');
                }
            }
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn xml_attr(tag_header: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    if let Some(pos) = tag_header.find(&needle) {
        let after = &tag_header[pos + needle.len()..];
        if let Some(end) = after.find('"') {
            return Some(decode_xml_entities(&after[..end]));
        }
    }
    let needle_sq = format!("{name}='");
    if let Some(pos) = tag_header.find(&needle_sq) {
        let after = &tag_header[pos + needle_sq.len()..];
        if let Some(end) = after.find('\'') {
            return Some(decode_xml_entities(&after[..end]));
        }
    }
    None
}

fn extract_all_tag_text(xml: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let start = pos + rel;
        let next_ch = xml.as_bytes().get(start + open.len()).copied();
        if !matches!(next_ch, Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')) {
            pos = start + open.len();
            continue;
        }
        let Some(gt_rel) = xml[start..].find('>') else { break };
        let gt = start + gt_rel;
        if xml.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/') {
            pos = gt + 1;
            continue;
        }
        if let Some(end_rel) = xml[gt + 1..].find(&close) {
            out.push_str(&decode_xml_entities(&xml[gt + 1..gt + 1 + end_rel]));
            pos = gt + 1 + end_rel + close.len();
        } else {
            break;
        }
    }
    out
}

fn find_tag_blocks<'a>(xml: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let start = pos + rel;
        let next_ch = xml.as_bytes().get(start + open.len()).copied();
        if !matches!(next_ch, Some(b'>' | b' ' | b'/' | b'\t' | b'\n' | b'\r')) {
            pos = start + open.len();
            continue;
        }
        let Some(gt_rel) = xml[start..].find('>') else { break };
        let gt = start + gt_rel;
        let header = &xml[start..=gt];
        if header.ends_with("/>") {
            out.push((header, ""));
            pos = gt + 1;
            continue;
        }
        if let Some(end_rel) = xml[gt + 1..].find(&close) {
            let body = &xml[gt + 1..gt + 1 + end_rel];
            out.push((header, body));
            pos = gt + 1 + end_rel + close.len();
        } else {
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// XLSX loader
// ---------------------------------------------------------------------------

fn parse_cell_ref(r: &str) -> Option<(usize, usize)> {
    let mut col = 0usize;
    let mut idx = 0usize;
    let bytes = r.as_bytes();
    while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
        let c = (bytes[idx].to_ascii_uppercase() - b'A') as usize + 1;
        col = col * 26 + c;
        idx += 1;
    }
    if col == 0 || idx >= bytes.len() {
        return None;
    }
    let row = r[idx..].parse::<usize>().ok()?;
    if row == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

fn col_label(mut idx: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn load_xlsx(path: &Path, title: &str) -> Result<SpreadsheetDoc, String> {
    let zip_bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let entries = parse_zip_directory(&zip_bytes);
    if entries.is_empty() {
        return Err("Not a valid .xlsx archive".into());
    }

    // Shared strings
    let shared: Vec<String> = read_zip_entry(path, &zip_bytes, &entries, "xl/sharedStrings.xml")
        .map(|xml| {
            find_tag_blocks(&xml, "si")
                .into_iter()
                .map(|(_, body)| extract_all_tag_text(body, "t"))
                .collect()
        })
        .unwrap_or_default();

    // Workbook sheet names & rels
    let mut rel_targets: HashMap<String, String> = HashMap::new();
    if let Some(rels_xml) = read_zip_entry(path, &zip_bytes, &entries, "xl/_rels/workbook.xml.rels") {
        for (hdr, _) in find_tag_blocks(&rels_xml, "Relationship") {
            if let (Some(id), Some(target)) = (xml_attr(hdr, "Id"), xml_attr(hdr, "Target")) {
                let normalized = if target.starts_with("xl/") {
                    target
                } else {
                    format!("xl/{}", target.trim_start_matches('/'))
                };
                rel_targets.insert(id, normalized);
            }
        }
    }

    let mut sheet_specs: Vec<(String, String)> = Vec::new();
    if let Some(wb_xml) = read_zip_entry(path, &zip_bytes, &entries, "xl/workbook.xml") {
        for (hdr, _) in find_tag_blocks(&wb_xml, "sheet") {
            let name = xml_attr(hdr, "name").unwrap_or_else(|| "Sheet".into());
            let rid = xml_attr(hdr, "r:id").unwrap_or_default();
            if let Some(target) = rel_targets.get(&rid) {
                sheet_specs.push((name, target.clone()));
            }
        }
    }
    if sheet_specs.is_empty() {
        let mut ws: Vec<String> = entries
            .iter()
            .map(|e| e.name.clone())
            .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
            .collect();
        ws.sort();
        for (i, p) in ws.into_iter().enumerate() {
            sheet_specs.push((format!("Sheet{}", i + 1), p));
        }
    }

    let mut sheets = Vec::new();
    for (sheet_name, entry_path) in sheet_specs {
        let Some(xml) = read_zip_entry(path, &zip_bytes, &entries, &entry_path) else {
            continue;
        };
        let mut sparse: HashMap<(usize, usize), SheetCell> = HashMap::new();
        let mut max_r = 0usize;
        let mut max_c = 0usize;

        for (c_hdr, c_body) in find_tag_blocks(&xml, "c") {
            let Some(cell_ref) = xml_attr(c_hdr, "r") else { continue };
            let Some((r, c)) = parse_cell_ref(&cell_ref) else { continue };
            let cell_type = xml_attr(c_hdr, "t").unwrap_or_default();
            let formula = find_tag_blocks(c_body, "f")
                .first()
                .map(|(_, f)| format!("={}", decode_xml_entities(f.trim())))
                .filter(|f| f.len() > 1);
            let value = match cell_type.as_str() {
                "s" => {
                    let raw = extract_all_tag_text(c_body, "v");
                    raw.trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|idx| shared.get(idx).cloned())
                        .unwrap_or_default()
                }
                "inlineStr" => extract_all_tag_text(c_body, "t"),
                "b" => {
                    if extract_all_tag_text(c_body, "v").trim() == "1" {
                        "TRUE".into()
                    } else {
                        "FALSE".into()
                    }
                }
                _ => extract_all_tag_text(c_body, "v"),
            };
            if !value.is_empty() || formula.is_some() {
                max_r = max_r.max(r + 1);
                max_c = max_c.max(c + 1);
                sparse.insert((r, c), SheetCell { value, formula });
            }
        }

        let max_r = max_r.min(250);
        let max_c = max_c.min(40);
        let mut rows = Vec::with_capacity(max_r);
        for r in 0..max_r {
            let mut row = Vec::with_capacity(max_c);
            for c in 0..max_c {
                row.push(sparse.remove(&(r, c)).unwrap_or(SheetCell {
                    value: String::new(),
                    formula: None,
                }));
            }
            rows.push(row);
        }
        sheets.push(SheetData {
            name: sheet_name,
            rows,
        });
    }

    if sheets.is_empty() {
        return Err("No readable worksheets found in .xlsx".into());
    }
    Ok(SpreadsheetDoc {
        title: title.to_string(),
        sheets,
    })
}

// ---------------------------------------------------------------------------
// DOCX loader
// ---------------------------------------------------------------------------

fn load_docx(path: &Path, title: &str) -> Result<WordDoc, String> {
    let zip_bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let entries = parse_zip_directory(&zip_bytes);
    let xml = read_zip_entry(path, &zip_bytes, &entries, "word/document.xml")
        .ok_or_else(|| "Could not read word/document.xml".to_string())?;

    let body = find_tag_blocks(&xml, "w:body")
        .into_iter()
        .next()
        .map(|(_, b)| b)
        .unwrap_or(&xml);

    let mut blocks = Vec::new();
    let mut pos = 0usize;
    while pos < body.len() {
        let next_p = body[pos..].find("<w:p").map(|o| pos + o);
        let next_t = body[pos..].find("<w:tbl").map(|o| pos + o);
        match (next_p, next_t) {
            (None, None) => break,
            (Some(tp), Some(tt)) if tt < tp => {
                if let Some(end_rel) = body[tt..].find("</w:tbl>") {
                    let tbl_xml = &body[tt..tt + end_rel + 8];
                    let mut table_rows = Vec::new();
                    for (_, tr_body) in find_tag_blocks(tbl_xml, "w:tr") {
                        let mut cells = Vec::new();
                        for (_, tc_body) in find_tag_blocks(tr_body, "w:tc") {
                            let text = extract_all_tag_text(tc_body, "w:t").trim().to_string();
                            cells.push(text);
                        }
                        if !cells.is_empty() {
                            table_rows.push(cells);
                        }
                    }
                    if !table_rows.is_empty() {
                        blocks.push(DocBlock::Table(table_rows));
                    }
                    pos = tt + end_rel + 8;
                } else {
                    break;
                }
            }
            (None, Some(tt)) => {
                if let Some(end_rel) = body[tt..].find("</w:tbl>") {
                    let tbl_xml = &body[tt..tt + end_rel + 8];
                    let mut table_rows = Vec::new();
                    for (_, tr_body) in find_tag_blocks(tbl_xml, "w:tr") {
                        let mut cells = Vec::new();
                        for (_, tc_body) in find_tag_blocks(tr_body, "w:tc") {
                            cells.push(extract_all_tag_text(tc_body, "w:t").trim().to_string());
                        }
                        if !cells.is_empty() {
                            table_rows.push(cells);
                        }
                    }
                    if !table_rows.is_empty() {
                        blocks.push(DocBlock::Table(table_rows));
                    }
                    pos = tt + end_rel + 8;
                } else {
                    break;
                }
            }
            (Some(tp), _) => {
                let next_ch = body.as_bytes().get(tp + 4).copied();
                if !matches!(next_ch, Some(b'>' | b' ' | b'/')) {
                    pos = tp + 4;
                    continue;
                }
                let Some(gt_rel) = body[tp..].find('>') else { break };
                let gt = tp + gt_rel;
                if body.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/') {
                    pos = gt + 1;
                    continue;
                }
                if let Some(end_rel) = body[gt + 1..].find("</w:p>") {
                    let p_body = &body[gt + 1..gt + 1 + end_rel];
                    let text = extract_all_tag_text(p_body, "w:t").trim().to_string();
                    if !text.is_empty() {
                        let style = find_tag_blocks(p_body, "w:pStyle")
                            .first()
                            .and_then(|(h, _)| xml_attr(h, "w:val"))
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        let is_list = p_body.contains("<w:numPr") || style.contains("list");
                        if style.contains("title") || style == "heading1" || style == "heading 1" {
                            blocks.push(DocBlock::Heading(1, text));
                        } else if style == "heading2" || style == "heading 2" {
                            blocks.push(DocBlock::Heading(2, text));
                        } else if style.starts_with("heading") {
                            blocks.push(DocBlock::Heading(3, text));
                        } else if is_list {
                            blocks.push(DocBlock::Bullet(text));
                        } else {
                            blocks.push(DocBlock::Paragraph(text));
                        }
                    }
                    pos = gt + 1 + end_rel + 6;
                } else {
                    break;
                }
            }
        }
    }

    Ok(WordDoc {
        title: title.to_string(),
        blocks,
    })
}

// ---------------------------------------------------------------------------
// PPTX loader
// ---------------------------------------------------------------------------

fn slide_number(name: &str) -> usize {
    let stem = name
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .trim_start_matches("slide")
        .trim_end_matches(".xml");
    stem.parse::<usize>().unwrap_or(usize::MAX)
}

fn load_pptx(path: &Path, title: &str) -> Result<DeckDoc, String> {
    let zip_bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let entries = parse_zip_directory(&zip_bytes);
    let mut slide_paths: Vec<String> = entries
        .iter()
        .map(|e| e.name.clone())
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .collect();
    slide_paths.sort_by_key(|s| slide_number(s));

    let mut slides = Vec::new();
    for (idx, sp) in slide_paths.iter().enumerate() {
        let Some(xml) = read_zip_entry(path, &zip_bytes, &entries, sp) else {
            continue;
        };
        let mut lines: Vec<String> = find_tag_blocks(&xml, "a:p")
            .into_iter()
            .map(|(_, body)| extract_all_tag_text(body, "a:t").trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let slide_title = if !lines.is_empty() {
            lines.remove(0)
        } else {
            format!("Slide {}", idx + 1)
        };
        slides.push(SlideData {
            index: idx + 1,
            title: slide_title,
            bullets: lines,
        });
    }
    if slides.is_empty() {
        return Err("No readable slides found in .pptx".into());
    }
    Ok(DeckDoc {
        title: title.to_string(),
        slides,
    })
}

// ---------------------------------------------------------------------------
// PDF loader
// ---------------------------------------------------------------------------

fn load_pdf(path: &Path, title: &str) -> Result<PdfDoc, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let raw = String::from_utf8_lossy(&bytes);
    // Estimate page count from PDF page object markers
    let page_hits = raw.matches("/Type /Page").count()
        .saturating_sub(raw.matches("/Type /Pages").count());
    let page_count = (page_hits > 0).then_some(page_hits);

    // Extract lightweight readable text snippets from uncompressed PDF text operators if present
    let mut excerpt: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_paren = false;
    let mut escape = false;
    for b in bytes.iter().take(256 * 1024) {
        let ch = *b as char;
        if in_paren {
            if escape {
                escape = false;
                if ch.is_ascii_graphic() || ch == ' ' {
                    cur.push(ch);
                }
            } else if ch == '\\' {
                escape = true;
            } else if ch == ')' {
                in_paren = false;
                let trimmed = cur.trim();
                if trimmed.len() >= 12
                    && trimmed.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 6
                    && !trimmed.starts_with("http")
                {
                    excerpt.push(trimmed.to_string());
                    if excerpt.len() >= 12 {
                        break;
                    }
                }
                cur.clear();
            } else if ch.is_ascii_graphic() || ch == ' ' {
                cur.push(ch);
            }
        } else if ch == '(' {
            in_paren = true;
            cur.clear();
        }
    }

    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let file_url = crate::app::local_file_uri(&abs);

    Ok(PdfDoc {
        title: title.to_string(),
        path: abs,
        file_url,
        bytes: meta.len(),
        page_count,
        excerpt,
    })
}

// ---------------------------------------------------------------------------
// GPUI Renderers
// ---------------------------------------------------------------------------

pub type PdfOpenCallback = Rc<dyn Fn(String, &mut Window, &mut App) + 'static>;

pub fn render_office_doc(
    id: impl Into<SharedString>,
    doc: &OfficeDoc,
    theme: Theme,
    on_open_pdf: Option<PdfOpenCallback>,
) -> AnyElement {
    OfficeDocView {
        id: id.into(),
        doc: doc.clone(),
        theme,
        on_open_pdf,
    }
    .into_any_element()
}

#[derive(Default)]
struct ViewerState {
    sheet_idx: usize,
    selected_cell: (usize, usize),
    slide_idx: usize,
}

#[derive(IntoElement)]
struct OfficeDocView {
    id: SharedString,
    doc: OfficeDoc,
    theme: Theme,
    on_open_pdf: Option<PdfOpenCallback>,
}

fn looks_numeric(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    let cleaned = t
        .trim_start_matches(['$', '€', '£', '¥', '+', '-', '('])
        .trim_end_matches(['%', ')'])
        .replace(',', "");
    !cleaned.is_empty() && cleaned.parse::<f64>().is_ok()
}

fn looks_total_row(row: &[SheetCell]) -> bool {
    row.first()
        .map(|c| {
            let l = c.value.trim().to_ascii_lowercase();
            l == "total" || l == "totals" || l == "subtotal" || l == "grand total" || l == "sum"
        })
        .unwrap_or(false)
}

fn format_bytes(b: u64) -> String {
    if b >= 1024 * 1024 {
        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
    } else if b >= 1024 {
        format!("{:.0} KB", b as f64 / 1024.0)
    } else {
        format!("{b} B")
    }
}

impl RenderOnce for OfficeDocView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            doc,
            theme,
            on_open_pdf,
        } = self;

        let state = window.use_keyed_state(SharedString::from(format!("office-view-{id}")), cx, |_, _| {
            ViewerState::default()
        });

        match doc {
            OfficeDoc::Spreadsheet(sheet_doc) => {
                let st = state.read(cx);
                let active_sheet_idx = st.sheet_idx.min(sheet_doc.sheets.len().saturating_sub(1));
                let (sel_r, sel_c) = st.selected_cell;
                let sheet = &sheet_doc.sheets[active_sheet_idx];
                let col_count = sheet.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let cell_ref = format!("{}{}", col_label(sel_c), sel_r + 1);
                let active_cell = sheet
                    .rows
                    .get(sel_r)
                    .and_then(|r| r.get(sel_c));
                let formula_text = active_cell
                    .and_then(|c| c.formula.clone().or_else(|| Some(c.value.clone())))
                    .unwrap_or_default();

                let header_bg = theme.composer;
                let alt_row_bg = if theme.is_dark() {
                    gpui::hsla(0., 0., 1., 0.025)
                } else {
                    gpui::hsla(0., 0., 0., 0.02)
                };

                // Column header bar
                let mut col_headers = div()
                    .flex()
                    .items_center()
                    .bg(header_bg)
                    .child(
                        div()
                            .w(px(40.))
                            .h(px(26.))
                            .flex_none(),
                    );
                for c in 0..col_count {
                    let is_sel = c == sel_c;
                    col_headers = col_headers.child(
                        div()
                            .w(px(124.))
                            .h(px(26.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(if is_sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .text_color(if is_sel { theme.text } else { theme.muted })
                            .when(is_sel, |d| d.bg(theme.selected))
                            .child(col_label(c)),
                    );
                }

                // Data rows
                let mut rows_el = div().flex().flex_col();
                for (r_idx, row) in sheet.rows.iter().enumerate() {
                    let is_header = r_idx == 0;
                    let is_total = r_idx > 0 && looks_total_row(row);
                    let row_bg = if is_header {
                        header_bg
                    } else if is_total {
                        theme.hover
                    } else if r_idx % 2 == 1 {
                        alt_row_bg
                    } else {
                        gpui::transparent_black()
                    };

                    let mut row_div = div()
                        .flex()
                        .items_center()
                        .bg(row_bg)
                        .child(
                            div()
                                .w(px(40.))
                                .h(px(28.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(header_bg)
                                .text_size(px(10.5))
                                .text_color(if r_idx == sel_r { theme.text } else { theme.faint })
                                .child(format!("{}", r_idx + 1)),
                        );

                    for c_idx in 0..col_count {
                        let cell = row.get(c_idx);
                        let val = cell.map(|c| c.value.clone()).unwrap_or_default();
                        let numeric = !is_header && looks_numeric(&val);
                        let selected = r_idx == sel_r && c_idx == sel_c;
                        let st_click = state.clone();
                        row_div = row_div.child(
                            div()
                                .id(SharedString::from(format!("{id}-cell-{r_idx}-{c_idx}")))
                                .w(px(124.))
                                .h(px(28.))
                                .px(px(8.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .when(numeric, |d| d.justify_end())
                                .overflow_hidden()
                                .when(selected, |d| d.bg(theme.selected).rounded(px(4.)))
                                .text_size(px(12.))
                                .font_weight(if is_header || is_total || selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_header || is_total || selected {
                                    theme.text
                                } else {
                                    theme.soft
                                })
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    st_click.update(cx, |s, cx| {
                                        s.selected_cell = (r_idx, c_idx);
                                        cx.notify();
                                    });
                                })
                                .child(div().min_w_0().truncate().child(val)),
                        );
                    }
                    rows_el = rows_el.child(row_div);
                }

                // Bottom sheet tabs
                let mut tabs = div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(10.))
                    .py(px(6.))
                    .bg(header_bg);
                for (i, s) in sheet_doc.sheets.iter().enumerate() {
                    let active = i == active_sheet_idx;
                    let st_tab = state.clone();
                    tabs = tabs.child(
                        div()
                            .id(SharedString::from(format!("{id}-sheet-{i}")))
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(if active { theme.text } else { theme.muted })
                            .when(active, |d| d.bg(theme.selected))
                            .hover(|s| s.bg(theme.hover))
                            .on_click(move |_, _, cx| {
                                st_tab.update(cx, |s, cx| {
                                    s.sheet_idx = i;
                                    s.selected_cell = (0, 0);
                                    cx.notify();
                                });
                            })
                            .child(s.name.clone()),
                    );
                }

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(theme.canvas)
                    // Cell bar
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(10.))
                            .py(px(6.))
                            .bg(header_bg)
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(2.))
                                    .rounded(px(6.))
                                    .bg(theme.selected)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(cell_ref),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme.soft)
                                    .child(formula_text),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(theme.faint)
                                    .child(format!("{} × {}", sheet.rows.len(), col_count)),
                            ),
                    )
                    // Scrollable grid
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-grid-scroll")))
                            .flex_1()
                            .min_h_0()
                            .overflow_scroll()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w(px(40. + col_count as f32 * 124.))
                                    .child(col_headers)
                                    .child(rows_el),
                            ),
                    )
                    // Sheet tabs
                    .child(tabs)
                    .into_any_element()
            }

            OfficeDoc::WordDoc(word) => {
                let mut paper = div()
                    .w_full()
                    .max_w(px(680.))
                    .mx_auto()
                    .my(px(16.))
                    .px(px(36.))
                    .py(px(32.))
                    .rounded(px(14.))
                    .bg(theme.composer)
                    .flex()
                    .flex_col()
                    .gap(px(10.));

                if word.blocks.is_empty() {
                    paper = paper.child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme.muted)
                            .child("Empty document."),
                    );
                } else {
                    for block in &word.blocks {
                        match block {
                            DocBlock::Heading(level, text) => {
                                let size = match level {
                                    1 => 20.0,
                                    2 => 16.0,
                                    _ => 14.0,
                                };
                                paper = paper.child(
                                    div()
                                        .pt(px(if *level == 1 { 4. } else { 8. }))
                                        .text_size(px(size))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .child(text.clone()),
                                );
                            }
                            DocBlock::Paragraph(text) => {
                                paper = paper.child(
                                    div()
                                        .text_size(px(13.5))
                                        .line_height(px(21.))
                                        .text_color(theme.soft)
                                        .child(text.clone()),
                                );
                            }
                            DocBlock::Bullet(text) => {
                                paper = paper.child(
                                    div()
                                        .flex()
                                        .items_start()
                                        .gap(px(8.))
                                        .pl(px(10.))
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .text_color(theme.accent)
                                                .child("•"),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_size(px(13.5))
                                                .line_height(px(20.))
                                                .text_color(theme.soft)
                                                .child(text.clone()),
                                        ),
                                );
                            }
                            DocBlock::Table(rows) => {
                                let mut tbl = div()
                                    .my(px(4.))
                                    .rounded(px(10.))
                                    .overflow_hidden()
                                    .bg(theme.canvas);
                                for (r_i, r) in rows.iter().enumerate() {
                                    let is_head = r_i == 0;
                                    let mut r_div = div()
                                        .flex()
                                        .when(is_head, |d| d.bg(theme.hover))
                                        .when(!is_head && r_i % 2 == 0, |d| d.bg(theme.hover.opacity(0.4)));
                                    for cell in r {
                                        r_div = r_div.child(
                                            div()
                                                .flex_1()
                                                .min_w(px(60.))
                                                .px(px(10.))
                                                .py(px(7.))
                                                .text_size(px(12.5))
                                                .font_weight(if is_head {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if is_head { theme.text } else { theme.soft })
                                                .child(cell.clone()),
                                        );
                                    }
                                    tbl = tbl.child(r_div);
                                }
                                paper = paper.child(tbl);
                            }
                        }
                    }
                }

                div()
                    .id(SharedString::from(format!("{id}-docx-scroll")))
                    .size_full()
                    .overflow_y_scroll()
                    .bg(theme.canvas)
                    .child(paper)
                    .into_any_element()
            }

            OfficeDoc::Deck(deck) => {
                let count = deck.slides.len().max(1);
                let cur_idx = state.read(cx).slide_idx.min(count - 1);
                let slide = &deck.slides[cur_idx];
                let st_prev = state.clone();
                let st_next = state.clone();

                let card = div()
                    .w_full()
                    .max_w(px(680.))
                    .min_h(px(360.))
                    .p(px(32.))
                    .rounded(px(14.))
                    .bg(theme.composer)
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text)
                            .child(slide.title.clone()),
                    )
                    .children(slide.bullets.iter().map(|line| {
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .child(div().text_size(px(14.)).text_color(theme.accent).child("•"))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(14.))
                                    .line_height(px(22.))
                                    .text_color(theme.soft)
                                    .child(line.clone()),
                            )
                    }));

                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .p(px(20.))
                    .bg(theme.canvas)
                    .child(card)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-prev")))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded_full()
                                    .bg(theme.hover)
                                    .cursor_pointer()
                                    .text_size(px(12.5))
                                    .text_color(if cur_idx > 0 { theme.text } else { theme.faint })
                                    .hover(|s| s.bg(theme.selected))
                                    .on_click(move |_, _, cx| {
                                        st_prev.update(cx, |s, cx| {
                                            if s.slide_idx > 0 {
                                                s.slide_idx -= 1;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .child("Prev"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme.muted)
                                    .child(format!("Slide {} / {}", cur_idx + 1, count)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("{id}-next")))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded_full()
                                    .bg(theme.hover)
                                    .cursor_pointer()
                                    .text_size(px(12.5))
                                    .text_color(if cur_idx + 1 < count { theme.text } else { theme.faint })
                                    .hover(|s| s.bg(theme.selected))
                                    .on_click(move |_, _, cx| {
                                        st_next.update(cx, |s, cx| {
                                            if s.slide_idx + 1 < count {
                                                s.slide_idx += 1;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .child("Next"),
                            ),
                    )
                    .into_any_element()
            }

            OfficeDoc::Pdf(pdf) => {
                let open_url = pdf.file_url.clone();
                let open_path = pdf.path.clone();
                let open_cb = on_open_pdf;
                let meta_line = match pdf.page_count {
                    Some(n) => format!("{n} pages · {}", format_bytes(pdf.bytes)),
                    None => format!("PDF Document · {}", format_bytes(pdf.bytes)),
                };

                div()
                    .id(SharedString::from(format!("{id}-pdf-scroll")))
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(24.))
                    .bg(theme.canvas)
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .mx_auto()
                            .p(px(24.))
                            .rounded(px(14.))
                            .bg(theme.composer)
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(3.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_size(px(16.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.text)
                                                    .truncate()
                                                    .child(pdf.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(theme.muted)
                                                    .child(meta_line),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("{id}-pdf-open")))
                                            .px(px(14.))
                                            .py(px(7.))
                                            .rounded_full()
                                            .bg(theme.accent)
                                            .text_color(theme.on_accent)
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.88))
                                            .on_click(move |_, win, cx| {
                                                if let Some(cb) = &open_cb {
                                                    cb(open_url.clone(), win, cx);
                                                } else {
                                                    crate::config::reveal(&open_path);
                                                }
                                            })
                                            .child("Open in WebView Preview"),
                                    ),
                            )
                            .when(!pdf.excerpt.is_empty(), |d| {
                                d.child(
                                    div()
                                        .pt(px(8.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .children(pdf.excerpt.iter().map(|line| {
                                            div()
                                                .text_size(px(12.5))
                                                .line_height(px(19.))
                                                .text_color(theme.soft)
                                                .child(line.clone())
                                        })),
                                )
                            }),
                    )
                    .into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc4180_quotes_and_commas() {
        let rows = parse_rfc4180("Name,Revenue,Note\n\"Acme, Inc.\",\"$1,200\",\"Said \"\"hi\"\"\"\nBeta,500,Clean", ',');
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], vec!["Acme, Inc.", "$1,200", "Said \"hi\""]);
        assert_eq!(rows[2], vec!["Beta", "500", "Clean"]);
    }

    #[test]
    fn parses_excel_cell_refs() {
        assert_eq!(parse_cell_ref("A1"), Some((0, 0)));
        assert_eq!(parse_cell_ref("C12"), Some((11, 2)));
        assert_eq!(parse_cell_ref("AA2"), Some((1, 26)));
        assert_eq!(col_label(0), "A");
        assert_eq!(col_label(26), "AA");
    }
}
