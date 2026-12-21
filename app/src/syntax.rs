use gpui::{Hsla, TextRun, font, hsla};

use crate::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Zig,
    Js,
    Python,
    Go,
    Json,
    Css,
    Html,
    Md,
    Sh,
    Toml,
    Yaml,
    Plain,
}

impl Lang {
    pub fn from_path(path: &str) -> Lang {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
        let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        match ext {
            "rs" => Lang::Rust,
            "zig" | "zon" => Lang::Zig,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" => Lang::Js,
            "py" | "pyi" => Lang::Python,
            "go" => Lang::Go,
            "json" | "jsonc" | "json5" => Lang::Json,
            "css" | "scss" | "less" => Lang::Css,
            "html" | "htm" | "xml" | "svg" | "vue" | "svelte" => Lang::Html,
            "md" | "markdown" | "mdx" => Lang::Md,
            "sh" | "bash" | "zsh" | "fish" | "env" => Lang::Sh,
            "toml" => Lang::Toml,
            "yml" | "yaml" => Lang::Yaml,
            _ => match name.as_str() {
                "makefile" | "dockerfile" | ".gitignore" | ".zshrc" | ".bashrc" => Lang::Sh,
                _ => Lang::Plain,
            },
        }
    }

    pub fn from_fence(lang: &str) -> Lang {
        match lang.trim().to_ascii_lowercase().as_str() {
            "rs" | "rust" => Lang::Rust,
            "zig" | "zon" => Lang::Zig,
            "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" | "mjs" | "cjs" => Lang::Js,
            "py" | "python" => Lang::Python,
            "go" | "golang" => Lang::Go,
            "json" | "jsonc" | "json5" => Lang::Json,
            "css" | "scss" | "less" => Lang::Css,
            "html" | "htm" | "xml" | "svg" | "vue" | "svelte" => Lang::Html,
            "md" | "markdown" | "mdx" => Lang::Md,
            "sh" | "bash" | "zsh" | "fish" | "shell" | "console" => Lang::Sh,
            "toml" => Lang::Toml,
            "yml" | "yaml" => Lang::Yaml,
            _ => Lang::Plain,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct State {
    mode: u8,
    delim: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Kw,
    Str,
    Num,
    Com,
    Head,
}

struct Cfg {
    kw: &'static [&'static str],
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static [u8],
    triple: bool,
    backtick: bool,
    key_colon: bool,
    key_eq: bool,
    dollar_var: bool,
    dollar_ident: bool,
    lifetimes: bool,
}

const RUST_KW: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
];
const ZIG_KW: &[&str] = &[
    "align", "and", "anytype", "break", "catch", "comptime", "const", "continue", "defer", "else", "enum", "errdefer", "error", "export", "extern", "false", "fn", "for", "if", "inline", "noalias", "null", "opaque", "or", "orelse", "packed", "pub", "return", "struct", "switch", "test", "threadlocal", "true", "try", "undefined", "union", "unreachable", "usingnamespace", "var", "volatile", "while",
];
const JS_KW: &[&str] = &[
    "abstract", "as", "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "from", "function", "if", "implements", "import", "in", "instanceof", "interface", "let", "new", "null", "of", "private", "protected", "public", "readonly", "return", "static", "super", "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "void", "while", "yield",
];
const PY_KW: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while", "with", "yield",
];
const GO_KW: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface", "map", "nil", "package", "range", "return", "select", "struct", "switch", "true", "type", "var",
];
const JSON_KW: &[&str] = &["true", "false", "null"];
const SH_KW: &[&str] = &["if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac", "in", "function", "return", "export", "local", "set", "unset", "source", "alias", "exit", "echo", "cd", "true", "false"];
const TOML_KW: &[&str] = &["true", "false"];
const YAML_KW: &[&str] = &["true", "false", "null", "yes", "no"];
const NONE_KW: &[&str] = &[];

fn cfg(lang: Lang) -> Cfg {
    let base = Cfg { kw: NONE_KW, line: &[], block: None, quotes: b"\"'", triple: false, backtick: false, key_colon: false, key_eq: false, dollar_var: false, dollar_ident: false, lifetimes: false };
    match lang {
        Lang::Rust => Cfg { kw: RUST_KW, line: &["//"], block: Some(("/*", "*/")), quotes: b"\"", lifetimes: true, ..base },
        Lang::Zig => Cfg { kw: ZIG_KW, line: &["//"], quotes: b"\"'", ..base },
        Lang::Js => Cfg { kw: JS_KW, line: &["//"], block: Some(("/*", "*/")), backtick: true, dollar_ident: true, ..base },
        Lang::Python => Cfg { kw: PY_KW, line: &["#"], triple: true, ..base },
        Lang::Go => Cfg { kw: GO_KW, line: &["//"], block: Some(("/*", "*/")), backtick: true, ..base },
        Lang::Json => Cfg { kw: JSON_KW, quotes: b"\"", key_colon: true, ..base },
        Lang::Css => Cfg { line: &[], block: Some(("/*", "*/")), key_colon: true, ..base },
        Lang::Sh => Cfg { kw: SH_KW, line: &["#"], dollar_var: true, ..base },
        Lang::Toml => Cfg { kw: TOML_KW, line: &["#"], triple: true, key_eq: true, ..base },
        Lang::Yaml => Cfg { kw: YAML_KW, line: &["#"], key_colon: true, ..base },
        _ => base,
    }
}

fn is_ident_start(c: u8, dollar: bool) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || (dollar && c == b'$')
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn char_len(b: u8) -> usize {
    match b {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

fn find_close(b: &[u8], from: usize, delim: u8, triple: bool) -> Option<usize> {
    let mut i = from;
    while i < b.len() {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        if b[i] == delim {
            if !triple {
                return Some(i + 1);
            }
            if b[i..].starts_with(&[delim, delim, delim]) {
                return Some(i + 3);
            }
        }
        i += 1;
    }
    None
}

fn find_str(b: &[u8], from: usize, pat: &str) -> Option<usize> {
    let p = pat.as_bytes();
    if from > b.len() {
        return None;
    }
    b[from..].windows(p.len()).position(|w| w == p).map(|x| x + from)
}

fn next_nonspace(b: &[u8], mut i: usize) -> Option<u8> {
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    b.get(i).copied()
}

type Spans = Vec<(usize, usize, Kind)>;

fn scan_generic(line: &str, c: &Cfg, st: &mut State, out: &mut Spans) {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0;
    match st.mode {
        1 => {
            let (_, end) = c.block.unwrap_or(("", "*/"));
            match find_str(b, 0, end) {
                Some(p) => {
                    out.push((0, p + end.len(), Kind::Com));
                    i = p + end.len();
                    st.mode = 0;
                }
                None => {
                    out.push((0, n, Kind::Com));
                    return;
                }
            }
        }
        2 | 5 => {
            let triple = st.mode == 2;
            match find_close(b, 0, st.delim, triple) {
                Some(p) => {
                    out.push((0, p, Kind::Str));
                    i = p;
                    st.mode = 0;
                }
                None => {
                    out.push((0, n, Kind::Str));
                    return;
                }
            }
        }
        _ => {}
    }
    while i < n {
        let ch = b[i];
        if c.line.iter().any(|p| b[i..].starts_with(p.as_bytes())) {
            out.push((i, n, Kind::Com));
            return;
        }
        if let Some((open, close)) = c.block
            && b[i..].starts_with(open.as_bytes())
        {
            match find_str(b, i + open.len(), close) {
                Some(p) => {
                    out.push((i, p + close.len(), Kind::Com));
                    i = p + close.len();
                }
                None => {
                    out.push((i, n, Kind::Com));
                    st.mode = 1;
                    return;
                }
            }
            continue;
        }
        let is_quote = c.quotes.contains(&ch) || (c.backtick && ch == b'`');
        if is_quote {
            let tri = c.triple && b[i..].starts_with(&[ch, ch, ch]);
            let (start_in, triple) = if tri { (i + 3, true) } else { (i + 1, false) };
            match find_close(b, start_in, ch, triple) {
                Some(p) => {
                    let is_key = c.key_colon && next_nonspace(b, p) == Some(b':');
                    out.push((i, p, if is_key { Kind::Kw } else { Kind::Str }));
                    i = p;
                }
                None => {
                    out.push((i, n, Kind::Str));
                    if tri {
                        st.mode = 2;
                        st.delim = ch;
                    } else if ch == b'`' {
                        st.mode = 5;
                        st.delim = ch;
                    }
                    return;
                }
            }
            continue;
        }
        if ch == b'\'' && c.lifetimes {
            if i + 2 < n && (b[i + 2] == b'\'' || b[i + 1] == b'\\') {
                if let Some(p) = find_close(b, i + 1, b'\'', false) {
                    out.push((i, p, Kind::Str));
                    i = p;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() && (i == 0 || !is_ident(b[i - 1])) {
            let mut j = i + 1;
            while j < n && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || (b[j] == b'.' && j + 1 < n && b[j + 1].is_ascii_digit())) {
                j += 1;
            }
            out.push((i, j, Kind::Num));
            i = j;
            continue;
        }
        if c.dollar_var && ch == b'$' {
            let mut j = i + 1;
            if j < n && b[j] == b'{' {
                while j < n && b[j] != b'}' {
                    j += 1;
                }
                j = (j + 1).min(n);
            } else {
                while j < n && (is_ident(b[j]) || b[j] == b'@' || b[j] == b'?') {
                    j += 1;
                }
            }
            out.push((i, j, Kind::Num));
            i = j;
            continue;
        }
        if is_ident_start(ch, c.dollar_ident) {
            let mut j = i + 1;
            while j < n && (is_ident(b[j]) || (c.key_colon && b[j] == b'-')) {
                j += 1;
            }
            let word = &line[i..j];
            let after = next_nonspace(b, j);
            let is_kw = c.kw.contains(&word);
            let is_key = (c.key_colon && after == Some(b':') && b.get(j + 1) != Some(&b':')) || (c.key_eq && after == Some(b'=') && i == 0);
            if is_kw || is_key {
                out.push((i, j, Kind::Kw));
            }
            i = j;
            continue;
        }
        i += char_len(ch);
    }
}

fn scan_html(line: &str, st: &mut State, out: &mut Spans) {
    let b = line.as_bytes();
    let n = b.len();
    let mut i = 0;
    if st.mode == 4 {
        match find_str(b, 0, "-->") {
            Some(p) => {
                out.push((0, p + 3, Kind::Com));
                i = p + 3;
                st.mode = 0;
            }
            None => {
                out.push((0, n, Kind::Com));
                return;
            }
        }
    }
    while i < n {
        if b[i..].starts_with(b"<!--") {
            match find_str(b, i + 4, "-->") {
                Some(p) => {
                    out.push((i, p + 3, Kind::Com));
                    i = p + 3;
                }
                None => {
                    out.push((i, n, Kind::Com));
                    st.mode = 4;
                    return;
                }
            }
            continue;
        }
        if b[i] == b'<' && i + 1 < n && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'/' || b[i + 1] == b'!' || b[i + 1] == b'?') {
            let mut j = i + 1;
            while j < n && (b[j].is_ascii_alphanumeric() || matches!(b[j], b'/' | b'!' | b'?' | b'-' | b':' | b'_')) {
                j += 1;
            }
            out.push((i, j, Kind::Kw));
            while j < n && b[j] != b'>' {
                if b[j] == b'"' || b[j] == b'\'' {
                    let p = find_close(b, j + 1, b[j], false).unwrap_or(n);
                    out.push((j, p, Kind::Str));
                    j = p;
                } else {
                    j += char_len(b[j]);
                }
            }
            if j < n {
                out.push((j, j + 1, Kind::Kw));
                j += 1;
            }
            i = j;
            continue;
        }
        i += char_len(b[i]);
    }
}

fn scan_md(line: &str, st: &mut State, out: &mut Spans) {
    let n = line.len();
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        st.mode = if st.mode == 3 { 0 } else { 3 };
        out.push((0, n, Kind::Com));
        return;
    }
    if st.mode == 3 {
        return;
    }
    if trimmed.starts_with('#') {
        out.push((0, n, Kind::Head));
        return;
    }
    let b = line.as_bytes();
    let mut i = line.len() - trimmed.len();
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("> ") {
        out.push((i, i + 1, Kind::Kw));
        i += 1;
    }
    while i < n {
        if b[i] == b'`' {
            let end = b[i + 1..].iter().position(|&x| x == b'`').map(|p| p + i + 2).unwrap_or(n);
            out.push((i, end, Kind::Str));
            i = end;
        } else {
            i += char_len(b[i]);
        }
    }
}

fn spans(line: &str, lang: Lang, st: &mut State) -> Spans {
    let mut out = Vec::new();
    match lang {
        Lang::Plain => {}
        Lang::Html => scan_html(line, st, &mut out),
        Lang::Md => scan_md(line, st, &mut out),
        _ => scan_generic(line, &cfg(lang), st, &mut out),
    }
    out
}

fn palette(t: &Theme) -> (Hsla, Hsla) {
    if t.canvas.l < 0.5 {
        (hsla(0.38, 0.34, 0.68, 1.), hsla(0.6, 0.5, 0.74, 1.))
    } else {
        (hsla(0.38, 0.5, 0.28, 1.), hsla(0.6, 0.55, 0.42, 1.))
    }
}

pub fn add_ink(t: &Theme) -> Hsla {
    palette(t).0
}

pub fn add_tint(t: &Theme) -> Hsla {
    let (a, _) = palette(t);
    a.opacity(0.13)
}

pub fn del_tint(t: &Theme) -> Hsla {
    t.danger.opacity(0.13)
}

pub fn runs(line: &str, lang: Lang, st: &mut State, t: &Theme) -> Vec<TextRun> {
    let (green, blue) = palette(t);
    let color = |k: Kind| match k {
        Kind::Plain => t.soft,
        Kind::Kw => blue,
        Kind::Str => green,
        Kind::Num => t.text,
        Kind::Com => t.muted,
        Kind::Head => t.text,
    };
    let mut mono_font = font("Geist Mono");
    mono_font.fallbacks = Some(crate::assets::emoji_fallbacks());
    let mk = |len: usize, k: Kind| TextRun { len, font: mono_font.clone(), color: color(k), background_color: None, underline: None, strikethrough: None };
    let sp = spans(line, lang, st);
    let mut out: Vec<TextRun> = Vec::with_capacity(sp.len() * 2 + 1);
    let mut pos = 0;
    let mut last: Option<(Kind, usize)> = None;
    let mut push = |out: &mut Vec<TextRun>, len: usize, k: Kind| {
        if len == 0 {
            return;
        }
        match last {
            Some((lk, _)) if lk == k => {
                if let Some(r) = out.last_mut() {
                    r.len += len;
                }
            }
            _ => {
                out.push(mk(len, k));
                last = Some((k, len));
            }
        }
    };
    for (s, e, k) in sp {
        let s = s.max(pos);
        let e = e.min(line.len());
        if e <= s {
            continue;
        }
        push(&mut out, s - pos, Kind::Plain);
        push(&mut out, e - s, k);
        pos = e;
    }
    push(&mut out, line.len() - pos, Kind::Plain);
    out
}
