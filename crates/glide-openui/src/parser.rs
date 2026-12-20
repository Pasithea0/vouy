use std::collections::BTreeMap;

use glide_core::DesktopPlan;
use serde::{Deserialize, Serialize};

use crate::ast::{
    ActionItem, ActionVariant, ChartDatum, InputType, LineSeries, OpenUiMode, OpenUiNode,
    SelectOption, should_render_openui,
};
use crate::repair::{RepairReport, repair_openui_stream};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParseSnapshot {
    pub nodes: Vec<OpenUiNode>,
    pub complete: bool,
    pub repair: RepairReport,
    #[serde(default)]
    pub diagnostics: Vec<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Open {
        name: String,
        attrs: BTreeMap<String, String>,
        self_closing: bool,
    },
    Close {
        name: String,
    },
    Text(String),
}

/// Parses a complete or truncated OpenUI Lang snippet with automatic mid-stream repair.
pub fn parse_openui(input: &str) -> ParseSnapshot {
    let repair = repair_openui_stream(input);
    let tokens = tokenize(&repair.repaired);
    let mut cursor = 0usize;
    let mut diagnostics = Vec::new();
    let mut next_auto_id = 1u64;
    let nodes = parse_nodes(&tokens, &mut cursor, None, &mut diagnostics, &mut next_auto_id);
    ParseSnapshot {
        complete: !repair.was_repaired,
        nodes,
        repair,
        diagnostics,
        revision: 1,
    }
}

/// Parses `plan.openui` if present and enabled by `mode`.
pub fn parse_plan_openui(plan: &DesktopPlan, mode: OpenUiMode) -> Option<ParseSnapshot> {
    let raw = plan.openui.as_deref()?;
    if !should_render_openui(mode, raw) {
        return None;
    }
    Some(parse_openui(raw))
}

/// Stateful streaming parser with flicker-free revision tracking.
/// `revision` increments only when the repaired AST structurally changes.
#[derive(Default)]
pub struct StreamingOpenUiParser {
    buf: String,
    last_nodes: Vec<OpenUiNode>,
    revision: u64,
}

impl StreamingOpenUiParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &str) -> ParseSnapshot {
        self.buf.push_str(chunk);
        self.snapshot()
    }

    pub fn finish(self) -> ParseSnapshot {
        let mut s = self;
        s.snapshot()
    }

    pub fn buffer(&self) -> &str {
        &self.buf
    }

    pub fn last_stable_nodes(&self) -> &[OpenUiNode] {
        &self.last_nodes
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn reset(&mut self) {
        self.buf.clear();
        self.last_nodes.clear();
        self.revision = 0;
    }

    fn snapshot(&mut self) -> ParseSnapshot {
        let mut snap = parse_openui(&self.buf);
        if snap.nodes != self.last_nodes {
            self.revision += 1;
            self.last_nodes = snap.nodes.clone();
        }
        snap.revision = self.revision;
        snap
    }
}

fn tokenize(src: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = src.chars().peekable();
    let mut text_buf = String::new();

    let flush_text = |buf: &mut String, out: &mut Vec<Token>| {
        if !buf.is_empty() {
            let decoded = unescape_xml(buf);
            if !decoded.is_empty() {
                out.push(Token::Text(decoded));
            }
            buf.clear();
        }
    };

    while let Some(ch) = chars.next() {
        if ch == '<' {
            match chars.peek().copied() {
                Some('/') => {
                    flush_text(&mut text_buf, &mut tokens);
                    chars.next();
                    let mut name = String::new();
                    while let Some(&c) = chars.peek() {
                        if c == '>' {
                            chars.next();
                            break;
                        }
                        if !c.is_ascii_whitespace() {
                            name.push(c);
                        }
                        chars.next();
                    }
                    if !name.is_empty() {
                        tokens.push(Token::Close { name });
                    }
                }
                Some(next) if next.is_ascii_alphabetic() => {
                    flush_text(&mut text_buf, &mut tokens);
                    let mut name = String::new();
                    while let Some(&c) = chars.peek() {
                        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                            name.push(c);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    let (attrs, self_closing) = parse_attrs(&mut chars);
                    tokens.push(Token::Open {
                        name,
                        attrs,
                        self_closing,
                    });
                }
                _ => {
                    text_buf.push(ch);
                }
            }
        } else {
            text_buf.push(ch);
        }
    }
    flush_text(&mut text_buf, &mut tokens);
    tokens
}

fn parse_attrs(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> (BTreeMap<String, String>, bool) {
    let mut attrs = BTreeMap::new();
    let mut self_closing = false;

    loop {
        while let Some(&c) = chars.peek() {
            if c.is_ascii_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
        match chars.peek().copied() {
            None => break,
            Some('>') => {
                chars.next();
                break;
            }
            Some('/') => {
                chars.next();
                if chars.peek() == Some(&'>') {
                    chars.next();
                    self_closing = true;
                    break;
                }
            }
            Some(_) => {
                let mut key = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        key.push(c);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if key.is_empty() {
                    chars.next();
                    continue;
                }
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_whitespace() {
                        chars.next();
                    } else {
                        break;
                    }
                }
                if chars.peek() != Some(&'=') {
                    // Boolean attribute shorthand, e.g. `required` or `destructive`.
                    attrs.insert(key.to_ascii_lowercase(), "true".into());
                    continue;
                }
                chars.next(); // consume '='
                while let Some(&c) = chars.peek() {
                    if c.is_ascii_whitespace() {
                        chars.next();
                    } else {
                        break;
                    }
                }
                let value = match chars.peek().copied() {
                    Some(q @ ('"' | '\'')) => {
                        chars.next();
                        let mut val = String::new();
                        let mut esc = false;
                        for c in chars.by_ref() {
                            if esc {
                                match c {
                                    'n' => val.push('\n'),
                                    't' => val.push('\t'),
                                    'r' => val.push('\r'),
                                    other => val.push(other),
                                }
                                esc = false;
                            } else if c == '\\' {
                                esc = true;
                            } else if c == q {
                                break;
                            } else {
                                val.push(c);
                            }
                        }
                        unescape_xml(&val)
                    }
                    Some('[') | Some('{') => {
                        let mut val = String::new();
                        let mut depth = 0usize;
                        let mut in_str: Option<char> = None;
                        while let Some(&c) = chars.peek() {
                            if let Some(q) = in_str {
                                val.push(c);
                                chars.next();
                                if c == q {
                                    in_str = None;
                                }
                            } else {
                                match c {
                                    '"' | '\'' => {
                                        in_str = Some(c);
                                        val.push(c);
                                        chars.next();
                                    }
                                    '[' | '{' => {
                                        depth += 1;
                                        val.push(c);
                                        chars.next();
                                    }
                                    ']' | '}' => {
                                        depth = depth.saturating_sub(1);
                                        val.push(c);
                                        chars.next();
                                        if depth == 0 {
                                            break;
                                        }
                                    }
                                    _ => {
                                        val.push(c);
                                        chars.next();
                                    }
                                }
                            }
                        }
                        val
                    }
                    Some(_) => {
                        let mut val = String::new();
                        while let Some(&c) = chars.peek() {
                            if c.is_ascii_whitespace() || c == '>' || c == '/' {
                                break;
                            }
                            val.push(c);
                            chars.next();
                        }
                        unescape_xml(&val)
                    }
                    None => String::new(),
                };
                attrs.insert(key.to_ascii_lowercase(), value);
            }
        }
    }

    (attrs, self_closing)
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[derive(Clone, Debug)]
struct RawElement {
    name: String,
    attrs: BTreeMap<String, String>,
    children: Vec<RawChild>,
}

#[derive(Clone, Debug)]
enum RawChild {
    Elem(RawElement),
    Text(String),
}

fn parse_nodes(
    tokens: &[Token],
    cursor: &mut usize,
    expected_close: Option<&str>,
    diagnostics: &mut Vec<String>,
    next_id: &mut u64,
) -> Vec<OpenUiNode> {
    let mut out = Vec::new();
    for child in parse_raw_children(tokens, cursor, expected_close) {
        match child {
            RawChild::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    out.push(OpenUiNode::Text {
                        content: trimmed.to_string(),
                        muted: false,
                    });
                }
            }
            RawChild::Elem(el) => {
                if el.name.eq_ignore_ascii_case("openui") {
                    out.extend(convert_children(el.children, diagnostics, next_id));
                } else if let Some(node) = convert_element(el, diagnostics, next_id) {
                    out.push(node);
                }
            }
        }
    }
    out
}

fn parse_raw_children(
    tokens: &[Token],
    cursor: &mut usize,
    expected_close: Option<&str>,
) -> Vec<RawChild> {
    let mut children = Vec::new();
    while *cursor < tokens.len() {
        match &tokens[*cursor] {
            Token::Close { name } => {
                if let Some(exp) = expected_close
                    && name.eq_ignore_ascii_case(exp)
                {
                    *cursor += 1;
                    break;
                }
                // Consume stray close tag so parser always makes forward progress.
                *cursor += 1;
                if expected_close.is_some() {
                    break;
                }
            }
            Token::Text(t) => {
                children.push(RawChild::Text(t.clone()));
                *cursor += 1;
            }
            Token::Open {
                name,
                attrs,
                self_closing,
            } => {
                *cursor += 1;
                let nested = if *self_closing {
                    Vec::new()
                } else {
                    parse_raw_children(tokens, cursor, Some(name))
                };
                children.push(RawChild::Elem(RawElement {
                    name: name.clone(),
                    attrs: attrs.clone(),
                    children: nested,
                }));
            }
        }
    }
    children
}

fn convert_children(
    children: Vec<RawChild>,
    diagnostics: &mut Vec<String>,
    next_id: &mut u64,
) -> Vec<OpenUiNode> {
    let mut out = Vec::new();
    for child in children {
        match child {
            RawChild::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    out.push(OpenUiNode::Text {
                        content: trimmed.to_string(),
                        muted: false,
                    });
                }
            }
            RawChild::Elem(el) => {
                if el.name.eq_ignore_ascii_case("openui") {
                    out.extend(convert_children(el.children, diagnostics, next_id));
                } else if let Some(node) = convert_element(el, diagnostics, next_id) {
                    out.push(node);
                }
            }
        }
    }
    out
}

fn alloc_id(prefix: &str, next_id: &mut u64) -> String {
    let id = format!("{prefix}-{}", *next_id);
    *next_id += 1;
    id
}

fn collect_text(children: &[RawChild]) -> String {
    let mut parts = Vec::new();
    for c in children {
        match c {
            RawChild::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
            RawChild::Elem(el) => {
                let inner = collect_text(&el.children);
                if !inner.is_empty() {
                    parts.push(inner);
                }
            }
        }
    }
    parts.join(" ")
}

fn convert_element(
    el: RawElement,
    diagnostics: &mut Vec<String>,
    next_id: &mut u64,
) -> Option<OpenUiNode> {
    let tag = el.name.to_ascii_lowercase();
    let get = |k: &str| el.attrs.get(k).cloned();

    match tag.as_str() {
        "card" => Some(OpenUiNode::Card {
            id: get("id"),
            title: get("title"),
            subtitle: get("subtitle"),
            children: convert_children(el.children, diagnostics, next_id),
        }),
        "grid" => Some(OpenUiNode::Grid {
            id: get("id"),
            columns: parse_u64_attr(&el.attrs, "columns").unwrap_or(2).clamp(1, 12) as u8,
            gap: parse_u64_attr(&el.attrs, "gap").map(|v| v.min(u16::MAX as u64) as u16),
            children: convert_children(el.children, diagnostics, next_id),
        }),
        "form" => Some(OpenUiNode::Form {
            id: get("id").unwrap_or_else(|| alloc_id("form", next_id)),
            submit_label: get("submit").or_else(|| get("submit_label")),
            children: convert_children(el.children, diagnostics, next_id),
        }),
        "input" => Some(OpenUiNode::Input {
            id: get("id").unwrap_or_else(|| alloc_id("input", next_id)),
            label: get("label"),
            placeholder: get("placeholder"),
            value: get("value"),
            input_type: get("type")
                .or_else(|| get("input_type"))
                .map(|s| InputType::from_attr(&s))
                .unwrap_or_default(),
            required: parse_bool_attr(&el.attrs, "required").unwrap_or(false),
        }),
        "toggle" => {
            let text_label = collect_text(&el.children);
            let label = get("label").unwrap_or(text_label);
            Some(OpenUiNode::Toggle {
                id: get("id").unwrap_or_else(|| alloc_id("toggle", next_id)),
                label,
                checked: parse_bool_attr(&el.attrs, "checked")
                    .or_else(|| parse_bool_attr(&el.attrs, "value"))
                    .unwrap_or(false),
            })
        }
        "slider" => {
            let min = parse_f64_attr(&el.attrs, "min").unwrap_or(0.0);
            let max = parse_f64_attr(&el.attrs, "max").unwrap_or(100.0);
            let value = parse_f64_attr(&el.attrs, "value").unwrap_or(min);
            Some(OpenUiNode::Slider {
                id: get("id").unwrap_or_else(|| alloc_id("slider", next_id)),
                label: get("label"),
                min,
                max,
                step: parse_f64_attr(&el.attrs, "step"),
                value,
                unit: get("unit"),
            })
        }
        "select" => {
            let mut options = parse_select_options(&el.attrs);
            for child in &el.children {
                if let RawChild::Elem(opt) = child
                    && opt.name.eq_ignore_ascii_case("option")
                {
                    let label = opt
                        .attrs
                        .get("label")
                        .cloned()
                        .unwrap_or_else(|| collect_text(&opt.children));
                    let value = opt
                        .attrs
                        .get("value")
                        .cloned()
                        .unwrap_or_else(|| label.clone());
                    options.push(SelectOption { value, label });
                }
            }
            Some(OpenUiNode::Select {
                id: get("id").unwrap_or_else(|| alloc_id("select", next_id)),
                label: get("label"),
                options,
                selected: get("selected").or_else(|| get("value")),
            })
        }
        "datepicker" | "date_picker" | "date-picker" => Some(OpenUiNode::DatePicker {
            id: get("id").unwrap_or_else(|| alloc_id("date", next_id)),
            label: get("label"),
            value: get("value"),
            min: get("min"),
            max: get("max"),
        }),
        "table" => Some(parse_table(&el)),
        "barchart" | "bar_chart" | "bar-chart" => Some(parse_bar_chart(&el)),
        "linechart" | "line_chart" | "line-chart" => Some(parse_line_chart(&el)),
        "sparkline" => Some(OpenUiNode::Sparkline {
            id: get("id"),
            label: get("label").or_else(|| get("title")),
            values: el
                .attrs
                .get("values")
                .map(|s| parse_f64_list(s))
                .unwrap_or_default(),
            color: get("color"),
        }),
        "progressring" | "progress_ring" | "progress-ring" => Some(OpenUiNode::ProgressRing {
            id: get("id"),
            label: get("label").or_else(|| get("title")),
            value: parse_f64_attr(&el.attrs, "value").unwrap_or(0.0),
            max: parse_f64_attr(&el.attrs, "max").unwrap_or(100.0),
            unit: get("unit"),
        }),
        "actionbar" | "action_bar" | "action-bar" => Some(parse_action_bar(&el, next_id)),
        "confirmgate" | "confirm_gate" | "confirm-gate" => Some(parse_confirm_gate(&el, next_id)),
        "text" | "p" => Some(OpenUiNode::Text {
            content: get("content").unwrap_or_else(|| collect_text(&el.children)),
            muted: parse_bool_attr(&el.attrs, "muted").unwrap_or(false),
        }),
        "heading" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let default_level = tag
                .strip_prefix('h')
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(2);
            let level = parse_u64_attr(&el.attrs, "level")
                .map(|l| l.clamp(1, 6) as u8)
                .unwrap_or(default_level);
            Some(OpenUiNode::Heading {
                level,
                text: get("text").unwrap_or_else(|| collect_text(&el.children)),
            })
        }
        other => {
            diagnostics.push(format!("unknown OpenUI tag <{other}>; flattened children"));
            let nested = convert_children(el.children, diagnostics, next_id);
            if nested.len() == 1 {
                nested.into_iter().next()
            } else if nested.is_empty() {
                None
            } else {
                Some(OpenUiNode::Card {
                    id: get("id"),
                    title: None,
                    subtitle: None,
                    children: nested,
                })
            }
        }
    }
}

fn parse_table(el: &RawElement) -> OpenUiNode {
    let mut headers = el
        .attrs
        .get("headers")
        .map(|s| parse_string_list(s))
        .unwrap_or_default();
    let mut rows = el
        .attrs
        .get("rows")
        .and_then(|s| serde_json::from_str::<Vec<Vec<String>>>(s).ok())
        .unwrap_or_default();

    for child in &el.children {
        if let RawChild::Elem(sub) = child {
            let sub_tag = sub.name.to_ascii_lowercase();
            if sub_tag == "header" || sub_tag == "thead" {
                let cells = extract_row_cells(sub);
                if !cells.is_empty() {
                    headers = cells;
                }
            } else if sub_tag == "row" || sub_tag == "tr" {
                let cells = extract_row_cells(sub);
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
        }
    }

    OpenUiNode::Table {
        id: el.attrs.get("id").cloned(),
        headers,
        rows,
        caption: el.attrs.get("caption").or_else(|| el.attrs.get("title")).cloned(),
    }
}

fn extract_row_cells(row: &RawElement) -> Vec<String> {
    let mut cells = Vec::new();
    for c in &row.children {
        if let RawChild::Elem(cell) = c {
            let tag = cell.name.to_ascii_lowercase();
            if matches!(tag.as_str(), "cell" | "td" | "th" | "col") {
                cells.push(collect_text(&cell.children));
            }
        }
    }
    if !cells.is_empty() {
        return cells;
    }
    let text = collect_text(&row.children);
    if text.is_empty() {
        return Vec::new();
    }
    text.split('|').map(|s| s.trim().to_string()).collect()
}

fn parse_bar_chart(el: &RawElement) -> OpenUiNode {
    let mut series = el
        .attrs
        .get("series")
        .or_else(|| el.attrs.get("data"))
        .and_then(|s| serde_json::from_str::<Vec<ChartDatum>>(s).ok())
        .unwrap_or_default();

    for child in &el.children {
        if let RawChild::Elem(sub) = child
            && matches!(sub.name.to_ascii_lowercase().as_str(), "bar" | "datum" | "item")
        {
            let label = sub
                .attrs
                .get("label")
                .or_else(|| sub.attrs.get("name"))
                .cloned()
                .unwrap_or_else(|| collect_text(&sub.children));
            let value = parse_f64_attr(&sub.attrs, "value").unwrap_or(0.0);
            series.push(ChartDatum {
                label,
                value,
                color: sub.attrs.get("color").cloned(),
            });
        }
    }

    OpenUiNode::BarChart {
        id: el.attrs.get("id").cloned(),
        title: el.attrs.get("title").or_else(|| el.attrs.get("label")).cloned(),
        series,
        max: parse_f64_attr(&el.attrs, "max"),
        unit: el.attrs.get("unit").cloned(),
    }
}

fn parse_line_chart(el: &RawElement) -> OpenUiNode {
    let labels = el
        .attrs
        .get("labels")
        .map(|s| parse_string_list(s))
        .unwrap_or_default();
    let mut series = el
        .attrs
        .get("series")
        .and_then(|s| serde_json::from_str::<Vec<LineSeries>>(s).ok())
        .unwrap_or_default();

    for child in &el.children {
        if let RawChild::Elem(sub) = child
            && sub.name.eq_ignore_ascii_case("series")
        {
            let name = sub
                .attrs
                .get("name")
                .or_else(|| sub.attrs.get("label"))
                .cloned()
                .unwrap_or_default();
            let values = sub
                .attrs
                .get("values")
                .map(|s| parse_f64_list(s))
                .unwrap_or_default();
            series.push(LineSeries {
                name,
                values,
                color: sub.attrs.get("color").cloned(),
            });
        }
    }

    OpenUiNode::LineChart {
        id: el.attrs.get("id").cloned(),
        title: el.attrs.get("title").or_else(|| el.attrs.get("label")).cloned(),
        labels,
        series,
        unit: el.attrs.get("unit").cloned(),
    }
}

fn parse_action_bar(el: &RawElement, next_id: &mut u64) -> OpenUiNode {
    let mut actions = el
        .attrs
        .get("actions")
        .and_then(|s| serde_json::from_str::<Vec<ActionItem>>(s).ok())
        .unwrap_or_default();

    for child in &el.children {
        if let RawChild::Elem(sub) = child
            && matches!(sub.name.to_ascii_lowercase().as_str(), "action" | "button")
        {
            let label = sub
                .attrs
                .get("label")
                .cloned()
                .unwrap_or_else(|| collect_text(&sub.children));
            let id = sub
                .attrs
                .get("id")
                .cloned()
                .unwrap_or_else(|| alloc_id("action", next_id));
            let variant = sub
                .attrs
                .get("variant")
                .map(|v| ActionVariant::from_attr(v))
                .unwrap_or_default();
            let payload = sub
                .attrs
                .get("payload")
                .and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok());
            actions.push(ActionItem {
                id,
                label,
                variant,
                payload,
            });
        }
    }

    OpenUiNode::ActionBar {
        id: el.attrs.get("id").cloned(),
        actions,
    }
}

fn parse_confirm_gate(el: &RawElement, next_id: &mut u64) -> OpenUiNode {
    let mut details = el
        .attrs
        .get("details")
        .map(|s| parse_string_list(s))
        .unwrap_or_default();
    let mut fallback_msg_parts = Vec::new();
    for child in &el.children {
        match child {
            RawChild::Elem(sub) if sub.name.eq_ignore_ascii_case("detail") => {
                let txt = collect_text(&sub.children);
                if !txt.is_empty() {
                    details.push(txt);
                }
            }
            RawChild::Text(t) => {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    fallback_msg_parts.push(trimmed.to_string());
                }
            }
            _ => {}
        }
    }

    OpenUiNode::ConfirmGate {
        id: el
            .attrs
            .get("id")
            .cloned()
            .unwrap_or_else(|| alloc_id("confirm", next_id)),
        title: el
            .attrs
            .get("title")
            .cloned()
            .unwrap_or_else(|| "Confirm action".into()),
        message: el
            .attrs
            .get("message")
            .cloned()
            .unwrap_or_else(|| fallback_msg_parts.join(" ")),
        confirm_label: el
            .attrs
            .get("confirm")
            .or_else(|| el.attrs.get("confirm_label"))
            .cloned()
            .unwrap_or_else(|| "Confirm".into()),
        cancel_label: el
            .attrs
            .get("cancel")
            .or_else(|| el.attrs.get("cancel_label"))
            .cloned()
            .unwrap_or_else(|| "Cancel".into()),
        destructive: parse_bool_attr(&el.attrs, "destructive").unwrap_or(false),
        details,
    }
}

fn parse_select_options(attrs: &BTreeMap<String, String>) -> Vec<SelectOption> {
    let Some(raw) = attrs.get("options") else {
        return Vec::new();
    };
    if let Ok(objs) = serde_json::from_str::<Vec<SelectOption>>(raw) {
        return objs;
    }
    parse_string_list(raw)
        .into_iter()
        .map(|s| SelectOption {
            value: s.clone(),
            label: s,
        })
        .collect()
}

fn parse_bool_attr(attrs: &BTreeMap<String, String>, key: &str) -> Option<bool> {
    let raw = attrs.get(key)?.trim().to_ascii_lowercase();
    match raw.as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_u64_attr(attrs: &BTreeMap<String, String>, key: &str) -> Option<u64> {
    attrs.get(key)?.trim().parse::<u64>().ok()
}

fn parse_f64_attr(attrs: &BTreeMap<String, String>, key: &str) -> Option<f64> {
    attrs.get(key)?.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_f64_list(raw: &str) -> Vec<f64> {
    if let Ok(vals) = serde_json::from_str::<Vec<f64>>(raw) {
        return vals.into_iter().filter(|v| v.is_finite()).collect();
    }
    raw.trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .filter_map(|tok| tok.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect()
}

fn parse_string_list(raw: &str) -> Vec<String> {
    if let Ok(vals) = serde_json::from_str::<Vec<String>>(raw) {
        return vals;
    }
    raw.trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|tok| tok.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_table_form_charts_and_confirm_gate() {
        let src = r#"
        <openui>
          <Card title="Deploy Panel">
            <Heading level="2">Cluster</Heading>
            <Grid columns="2" gap="12">
              <ProgressRing id="cpu" label="CPU" value="64" max="100" unit="%" />
              <Sparkline id="lat" label="Latency" values="[12, 18, 15, 22]" />
            </Grid>
            <BarChart title="Memory">
              <Bar label="API" value="4.2" />
              <Bar label="Worker" value="1.8" />
            </BarChart>
            <LineChart title="RPS" labels='["10:00","10:05"]'>
              <Series name="prod" values="[120, 185]" />
            </LineChart>
            <Table caption="Services">
              <Header>Service | Status</Header>
              <Row>api | healthy</Row>
              <Row>worker | degraded</Row>
            </Table>
            <Form id="cfg" submit="Save">
              <Input id="host" label="Host" value="127.0.0.1" required />
              <Toggle id="tls" label="TLS" checked="true" />
              <Slider id="workers" label="Workers" min="1" max="16" step="1" value="4" />
              <Select id="region" label="Region" selected="us-east">
                <Option value="us-east">US East</Option>
                <Option value="eu-west">EU West</Option>
              </Select>
              <DatePicker id="start" label="Start" value="2026-12-19" />
            </Form>
            <ActionBar>
              <Action id="restart" label="Restart" variant="primary" />
            </ActionBar>
            <ConfirmGate id="deploy-prod" title="Deploy?" message="Roll out 3 nodes" destructive="true">
              <Detail>Zero-downtime rolling restart</Detail>
            </ConfirmGate>
          </Card>
        </openui>
        "#;

        let snap = parse_openui(src);
        assert!(snap.complete);
        assert_eq!(snap.nodes.len(), 1);
        let OpenUiNode::Card { title, children, .. } = &snap.nodes[0] else {
            panic!("expected Card root");
        };
        assert_eq!(title.as_deref(), Some("Deploy Panel"));
        assert!(matches!(&children[0], OpenUiNode::Heading { level: 2, text } if text == "Cluster"));
        assert!(matches!(&children[1], OpenUiNode::Grid { columns: 2, gap: Some(12), children: gc, .. } if gc.len() == 2));
        assert!(matches!(&children[2], OpenUiNode::BarChart { series, .. } if series.len() == 2 && series[0].label == "API"));
        assert!(matches!(&children[3], OpenUiNode::LineChart { labels, series, .. } if labels.len() == 2 && series[0].values == vec![120.0, 185.0]));
        assert!(matches!(&children[4], OpenUiNode::Table { headers, rows, caption, .. } if caption.as_deref() == Some("Services") && headers == &vec!["Service", "Status"] && rows.len() == 2));
        assert!(matches!(&children[5], OpenUiNode::Form { id, submit_label, children: fc } if id == "cfg" && submit_label.as_deref() == Some("Save") && fc.len() == 5));
        assert!(matches!(&children[6], OpenUiNode::ActionBar { actions, .. } if actions[0].variant == ActionVariant::Primary));
        assert!(matches!(&children[7], OpenUiNode::ConfirmGate { id, destructive: true, details, .. } if id == "deploy-prod" && details.len() == 1));
    }

    #[test]
    fn streams_partial_chunks_without_flicker_and_repairs_mid_stream() {
        let mut p = StreamingOpenUiParser::new();

        let s1 = p.push("```openui\n<Card title=\"Live\">");
        assert!(!s1.complete);
        assert_eq!(s1.revision, 1);
        assert!(matches!(&s1.nodes[0], OpenUiNode::Card { title: Some(t), .. } if t == "Live"));

        // Partial opening tag fragment `<Sp` must not flicker raw `<Sp` text or bump revision.
        let s2 = p.push("<Sp");
        assert!(s2.repair.stripped_trailing_fragment);
        assert_eq!(s2.revision, s1.revision);
        assert_eq!(s2.nodes, s1.nodes);

        // Partial array attribute closes cleanly and emits Sparkline with partial values.
        let s3 = p.push("arkline label=\"CPU\" values=\"[10, 20, ");
        assert!(!s3.complete);
        assert!(s3.revision > s2.revision);
        let OpenUiNode::Card { children, .. } = &s3.nodes[0] else {
            panic!("expected Card");
        };
        assert!(matches!(&children[0], OpenUiNode::Sparkline { values, .. } if values == &vec![10.0, 20.0]));

        // Finish stream cleanly.
        let s4 = p.push("30]\"/></Card>\n```\n");
        assert!(s4.complete);
        let OpenUiNode::Card { children, .. } = &s4.nodes[0] else {
            panic!("expected Card");
        };
        assert!(matches!(&children[0], OpenUiNode::Sparkline { values, .. } if values == &vec![10.0, 20.0, 30.0]));
    }

    #[test]
    fn parses_plan_openui_respecting_mode() {
        let plan = DesktopPlan {
            say: Some("Here is your confirmation.".into()),
            openui: Some("<ConfirmGate id=\"rm\" title=\"Delete file?\" destructive=\"true\"/>".into()),
            actions: vec![],
            requires_confirm: true,
        };
        assert!(parse_plan_openui(&plan, OpenUiMode::Off).is_none());
        let snap = parse_plan_openui(&plan, OpenUiMode::Auto).unwrap();
        assert!(matches!(&snap.nodes[0], OpenUiNode::ConfirmGate { id, destructive: true, .. } if id == "rm"));
    }
}
