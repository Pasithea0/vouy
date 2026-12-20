use serde::{Deserialize, Serialize};

/// Telemetry describing how the mid-stream auto-repair state machine stabilized input.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairReport {
    pub repaired: String,
    pub was_repaired: bool,
    pub closed_fence: bool,
    pub closed_quotes: usize,
    pub closed_brackets: usize,
    pub closed_tags: Vec<String>,
    pub stripped_trailing_fragment: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanState {
    Text,
    OpenTagName,
    CloseTagName,
    InTagAttrs,
}

pub(crate) fn is_void_component(tag: &str) -> bool {
    matches!(
        tag.to_ascii_lowercase().as_str(),
        "input"
            | "toggle"
            | "slider"
            | "datepicker"
            | "date_picker"
            | "date-picker"
            | "sparkline"
            | "progressring"
            | "progress_ring"
            | "progress-ring"
            | "confirmgate"
            | "confirm_gate"
            | "confirm-gate"
            | "bar"
            | "series"
            | "action"
    )
}

/// Strips optional opening/closing ```` ```openui ```` code fences cleanly mid-stream.
fn unwrap_openui_fence(input: &str) -> (&str, bool, bool) {
    let trimmed_start = input.trim_start();
    let lower_start = trimmed_start.to_ascii_lowercase();

    for fence in ["```openui", "```open-ui"] {
        if lower_start.starts_with(fence) {
            let Some(newline_idx) = trimmed_start.find('\n') else {
                // Fence header itself is still streaming.
                return ("", true, true);
            };
            let after_header = &trimmed_start[newline_idx + 1..];
            if let Some(close_idx) = find_closing_fence(after_header) {
                return (&after_header[..close_idx], false, false);
            }
            return (after_header, true, false);
        }
    }

    // Handle very early partial fence like "```op" without flickering raw backticks.
    if trimmed_start.starts_with("```") && trimmed_start.len() < 10 && !trimmed_start.contains('\n') {
        let lower_tok = trimmed_start[3..].to_ascii_lowercase();
        if "openui".starts_with(&lower_tok) || "open-ui".starts_with(&lower_tok) {
            return ("", true, true);
        }
    }

    (input, false, false)
}

fn find_closing_fence(s: &str) -> Option<usize> {
    let mut offset = 0;
    for line in s.split_inclusive('\n') {
        if line.trim() == "```" {
            return Some(offset);
        }
        offset += line.len();
    }
    None
}

/// Mid-stream auto-repair state machine that gracefully closes unclosed code fences,
/// quotes, JSON array/object brackets in attributes, dangling partial tags, and open
/// container tags in LIFO order so progressive renders never flicker or emit raw markup.
pub fn repair_openui_stream(input: &str) -> RepairReport {
    let (body, closed_fence, stripped_fence_stub) = unwrap_openui_fence(input);

    let mut out = String::with_capacity(body.len() + 32);
    let mut state = ScanState::Text;
    let mut open_tags: Vec<String> = Vec::new();
    let mut current_tag = String::new();
    let mut tag_start_out_len = 0usize;

    let mut quote: Option<char> = None;
    let mut escape = false;
    let mut bracket_stack: Vec<char> = Vec::new();
    let mut prev_non_ws_was_slash = false;

    let mut closed_quotes = 0usize;
    let mut closed_brackets = 0usize;
    let mut stripped_trailing_fragment = stripped_fence_stub;

    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        match state {
            ScanState::Text => {
                if ch == '<' {
                    match chars.peek().copied() {
                        Some('/') => {
                            tag_start_out_len = out.len();
                            out.push('<');
                            out.push('/');
                            chars.next();
                            current_tag.clear();
                            state = ScanState::CloseTagName;
                        }
                        Some(next) if next.is_ascii_alphabetic() => {
                            tag_start_out_len = out.len();
                            out.push('<');
                            current_tag.clear();
                            state = ScanState::OpenTagName;
                        }
                        None => {
                            // Dangling `<` at EOF — suppress so UI doesn't flicker.
                            stripped_trailing_fragment = true;
                        }
                        Some(_) => {
                            // Plain text comparison like `x < 5`.
                            out.push(ch);
                        }
                    }
                } else {
                    out.push(ch);
                }
            }
            ScanState::OpenTagName => {
                if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                    current_tag.push(ch);
                    out.push(ch);
                } else if ch == '>' {
                    out.push('>');
                    if !current_tag.is_empty() {
                        open_tags.push(current_tag.clone());
                    }
                    state = ScanState::Text;
                } else if ch == '/' {
                    out.push('/');
                    prev_non_ws_was_slash = true;
                    quote = None;
                    escape = false;
                    bracket_stack.clear();
                    state = ScanState::InTagAttrs;
                } else if ch.is_ascii_whitespace() {
                    out.push(ch);
                    prev_non_ws_was_slash = false;
                    quote = None;
                    escape = false;
                    bracket_stack.clear();
                    state = ScanState::InTagAttrs;
                } else {
                    // Malformed tag name; revert to text safely.
                    out.push(ch);
                    state = ScanState::Text;
                }
            }
            ScanState::CloseTagName => {
                if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                    current_tag.push(ch);
                    out.push(ch);
                } else if ch == '>' {
                    out.push('>');
                    pop_matching_tag(&mut open_tags, &current_tag);
                    state = ScanState::Text;
                } else if ch.is_ascii_whitespace() {
                    out.push(ch);
                } else {
                    out.push(ch);
                    state = ScanState::Text;
                }
            }
            ScanState::InTagAttrs => {
                if let Some(q) = quote {
                    if escape {
                        out.push(ch);
                        escape = false;
                    } else if ch == '\\' {
                        out.push(ch);
                        escape = true;
                    } else if ch == q {
                        out.push(ch);
                        quote = None;
                        bracket_stack.clear();
                    } else {
                        track_json_delimiter(&mut bracket_stack, ch);
                        out.push(ch);
                    }
                } else {
                    match ch {
                        '"' | '\'' => {
                            quote = Some(ch);
                            bracket_stack.clear();
                            prev_non_ws_was_slash = false;
                            out.push(ch);
                        }
                        '>' if bracket_stack.is_empty() => {
                            out.push('>');
                            if !prev_non_ws_was_slash && !current_tag.is_empty() {
                                open_tags.push(current_tag.clone());
                            }
                            prev_non_ws_was_slash = false;
                            state = ScanState::Text;
                        }
                        '/' => {
                            prev_non_ws_was_slash = true;
                            out.push(ch);
                        }
                        _ => {
                            if !ch.is_ascii_whitespace() {
                                prev_non_ws_was_slash = false;
                                track_json_delimiter(&mut bracket_stack, ch);
                            }
                            out.push(ch);
                        }
                    }
                }
            }
        }
    }

    // Repair any incomplete state at EOF.
    match state {
        ScanState::Text => {}
        ScanState::OpenTagName | ScanState::CloseTagName => {
            out.truncate(tag_start_out_len);
            stripped_trailing_fragment = true;
        }
        ScanState::InTagAttrs => {
            if escape && out.ends_with('\\') {
                out.pop();
            }
            if !bracket_stack.is_empty() {
                trim_incomplete_collection_tail(&mut out);
                while let Some(open) = bracket_stack.pop() {
                    out.push(match open {
                        '[' => ']',
                        '{' => '}',
                        other => other,
                    });
                    closed_brackets += 1;
                }
            }
            if let Some(q) = quote {
                out.push(q);
                closed_quotes += 1;
            }
            if is_void_component(&current_tag) {
                if prev_non_ws_was_slash {
                    out.push('>');
                } else {
                    out.push_str("/>");
                }
            } else if prev_non_ws_was_slash {
                out.push('>');
            } else {
                out.push('>');
                if !current_tag.is_empty() {
                    open_tags.push(current_tag);
                }
            }
        }
    }

    let mut closed_tags = Vec::with_capacity(open_tags.len());
    while let Some(tag) = open_tags.pop() {
        out.push_str("</");
        out.push_str(&tag);
        out.push('>');
        closed_tags.push(tag);
    }

    let was_repaired = closed_fence
        || closed_quotes > 0
        || closed_brackets > 0
        || !closed_tags.is_empty()
        || stripped_trailing_fragment;

    RepairReport {
        repaired: out,
        was_repaired,
        closed_fence,
        closed_quotes,
        closed_brackets,
        closed_tags,
        stripped_trailing_fragment,
    }
}

fn pop_matching_tag(stack: &mut Vec<String>, target: &str) {
    if let Some(pos) = stack
        .iter()
        .rposition(|open| open.eq_ignore_ascii_case(target))
    {
        stack.truncate(pos);
    }
}

fn track_json_delimiter(stack: &mut Vec<char>, ch: char) {
    match ch {
        '[' | '{' => stack.push(ch),
        ']' => {
            if stack.last() == Some(&'[') {
                stack.pop();
            }
        }
        '}' => {
            if stack.last() == Some(&'{') {
                stack.pop();
            }
        }
        _ => {}
    }
}

fn trim_incomplete_collection_tail(out: &mut String) {
    loop {
        let trimmed_len = out.trim_end().len();
        out.truncate(trimmed_len);
        if out.ends_with(',') || out.ends_with(':') {
            out.pop();
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closes_unclosed_tags_quotes_brackets_and_fence() {
        let raw = "```openui\n<Card title=\"Metrics\">\n  <Sparkline label=\"CPU\" values=\"[12, 18, ";
        let report = repair_openui_stream(raw);
        assert!(report.was_repaired);
        assert!(report.closed_fence);
        assert_eq!(report.closed_quotes, 1);
        assert_eq!(report.closed_brackets, 1);
        assert_eq!(report.closed_tags, vec!["Card".to_string()]);
        assert!(report.repaired.contains("values=\"[12, 18]\"/>"));
        assert!(report.repaired.ends_with("</Card>"));
    }

    #[test]
    fn strips_partial_opening_and_closing_tag_fragments() {
        let r1 = repair_openui_stream("<Card title=\"A\"><Bar");
        assert!(r1.stripped_trailing_fragment);
        assert_eq!(r1.repaired, "<Card title=\"A\"></Card>");

        let r2 = repair_openui_stream("<Card title=\"A\"></Ca");
        assert!(r2.stripped_trailing_fragment);
        assert_eq!(r2.repaired, "<Card title=\"A\"></Card>");

        let r3 = repair_openui_stream("```ope");
        assert!(r3.stripped_trailing_fragment);
        assert_eq!(r3.repaired, "");
    }

    #[test]
    fn leaves_complete_document_unrepaired() {
        let complete = "<Card title=\"Done\"><Text>OK</Text></Card>";
        let report = repair_openui_stream(complete);
        assert!(!report.was_repaired);
        assert_eq!(report.repaired, complete);
    }

    #[test]
    fn preserves_plain_less_than_operator_in_text() {
        let complete = "<Text>latency < 15ms</Text>";
        let report = repair_openui_stream(complete);
        assert!(!report.was_repaired);
        assert_eq!(report.repaired, complete);
    }
}
