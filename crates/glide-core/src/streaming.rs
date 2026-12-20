use crate::types::GlideAction;

/// Incremental parser that extracts `"say"` and dispatches each `GlideAction`
/// the exact instant its closing `}` arrives in a streamed JSON response —
/// starting Action #1 while Actions #2..#N are still streaming from the model.
#[derive(Default)]
pub struct StreamingActionParser {
    buf: String,
    actions_start: Option<usize>,
    scan_pos: usize,
    actions_done: bool,
    say_emitted: bool,
    emitted_count: usize,
}

impl StreamingActionParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &str) -> (Option<String>, Vec<GlideAction>) {
        self.buf.push_str(chunk);
        let say = if !self.say_emitted { self.try_extract_say() } else { None };
        let actions = if !self.actions_done { self.try_extract_actions() } else { Vec::new() };
        (say, actions)
    }

    pub fn finish(mut self) -> (Option<String>, Vec<GlideAction>, String) {
        let say = if !self.say_emitted { self.try_extract_say() } else { None };
        let actions = if !self.actions_done { self.try_extract_actions() } else { Vec::new() };
        (say, actions, self.buf)
    }

    pub fn emitted_count(&self) -> usize {
        self.emitted_count
    }

    fn try_extract_say(&mut self) -> Option<String> {
        let needle = "\"say\"";
        let idx = self.buf.find(needle)?;
        let rest = &self.buf[idx + needle.len()..];
        let colon = rest.find(':')?;
        let after_colon = rest[colon + 1..].trim_start();
        if !after_colon.starts_with('"') {
            return None;
        }
        let mut escaped = false;
        let mut out = String::new();
        for ch in after_colon[1..].chars() {
            if escaped {
                match ch {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    other => out.push(other),
                }
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                self.say_emitted = true;
                return Some(out);
            } else {
                out.push(ch);
            }
        }
        None
    }

    fn try_extract_actions(&mut self) -> Vec<GlideAction> {
        if self.actions_start.is_none() {
            let Some(k) = self.buf.find("\"actions\"") else { return Vec::new() };
            let rest = &self.buf[k + "\"actions\"".len()..];
            let Some(colon) = rest.find(':') else { return Vec::new() };
            let after_colon = rest[colon + 1..].trim_start();
            if !after_colon.starts_with('[') {
                return Vec::new();
            }
            let bracket_offset = self.buf.len() - after_colon.len() + 1;
            self.actions_start = Some(bracket_offset);
            self.scan_pos = bracket_offset;
        }

        let mut out = Vec::new();
        let bytes = self.buf.as_bytes();
        while self.scan_pos < bytes.len() {
            // Skip whitespace and commas
            while self.scan_pos < bytes.len()
                && matches!(bytes[self.scan_pos], b' ' | b'\t' | b'\r' | b'\n' | b',')
            {
                self.scan_pos += 1;
            }
            if self.scan_pos >= bytes.len() {
                break;
            }
            if bytes[self.scan_pos] == b']' {
                self.actions_done = true;
                self.scan_pos += 1;
                break;
            }
            if bytes[self.scan_pos] != b'{' {
                // Unexpected token; abort incremental array scan
                self.actions_done = true;
                break;
            }
            let start = self.scan_pos;
            let mut depth = 0usize;
            let mut in_str = false;
            let mut esc = false;
            let mut end = None;
            let mut i = start;
            while i < bytes.len() {
                let b = bytes[i];
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                } else {
                    match b {
                        b'"' => in_str = true,
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 {
                                end = Some(i + 1);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                i += 1;
            }
            if let Some(close) = end {
                let slice = &self.buf[start..close];
                if let Ok(action) = serde_json::from_str::<GlideAction>(slice) {
                    out.push(action);
                    self.emitted_count += 1;
                }
                self.scan_pos = close;
            } else {
                // Incomplete object; wait for next streamed chunk
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatches_first_action_before_stream_finishes() {
        let mut p = StreamingActionParser::new();
        let (say1, a1) = p.push(r#"{"say":"Opening app.","actions":[{"op":"open_app","app":"firefox"},"#);
        assert_eq!(say1.as_deref(), Some("Opening app."));
        assert_eq!(a1.len(), 1);
        assert_eq!(a1[0], GlideAction::OpenApp { app: "firefox".into() });

        let (say2, a2) = p.push(r#"{"op":"press","id":"e5"}]}"#);
        assert!(say2.is_none());
        assert_eq!(a2.len(), 1);
        assert_eq!(a2[0], GlideAction::Press { id: "e5".into() });
        assert_eq!(p.emitted_count(), 2);
    }
}
