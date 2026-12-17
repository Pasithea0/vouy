use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use crate::assets::Assets;
use crate::config;

pub const LANGS: [(&str, &str); 22] = [
    ("en", "English"),
    ("zh", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ar", "العربية"),
    ("fr", "Français"),
    ("es", "Español"),
    ("de", "Deutsch"),
    ("pt-BR", "Português (Brasil)"),
    ("ru", "Русский"),
    ("it", "Italiano"),
    ("tr", "Türkçe"),
    ("hi", "हिन्दी"),
    ("fa", "فارسی"),
    ("nl", "Nederlands"),
    ("pl", "Polski"),
    ("uk", "Українська"),
    ("id", "Bahasa Indonesia"),
    ("vi", "Tiếng Việt"),
    ("sv", "Svenska"),
    ("ro", "Română"),
];

struct State {
    code: &'static str,
    map: HashMap<String, String>,
}

fn state() -> &'static RwLock<State> {
    static STATE: OnceLock<RwLock<State>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(State { code: "en", map: HashMap::new() }))
}

fn catalog(code: &str) -> HashMap<String, String> {
    if code == "en" {
        return HashMap::new();
    }
    Assets::get(&format!("locales/{code}.json")).and_then(|f| serde_json::from_slice(&f.data).ok()).unwrap_or_default()
}

fn known(code: &str) -> Option<&'static str> {
    LANGS.iter().find(|(c, _)| c.eq_ignore_ascii_case(code)).map(|(c, _)| *c)
}

fn from_tag(tag: &str) -> Option<&'static str> {
    let tag = tag.trim().replace('_', "-");
    let tag = tag.split(['.', '@']).next().unwrap_or_default().to_lowercase();
    let mut parts = tag.split('-');
    let lang = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    match lang {
        "zh" => Some(if rest.iter().any(|p| ["tw", "hk", "mo", "hant"].contains(p)) { "zh-TW" } else { "zh" }),
        "pt" => Some("pt-BR"),
        "in" => Some("id"),
        other => known(other),
    }
}

fn system() -> &'static str {
    if let Some(l) = sys_locale::get_locale().as_deref().and_then(from_tag) {
        return l;
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(l) = std::env::var(var).ok().as_deref().and_then(from_tag) {
            return l;
        }
    }
    "en"
}

fn resolve(pref: Option<&str>) -> &'static str {
    pref.and_then(known).unwrap_or_else(system)
}

pub fn init() {
    apply(resolve(config::language().as_deref()));
}

fn apply(code: &'static str) {
    let map = catalog(code);
    if let Ok(mut s) = state().write() {
        s.code = code;
        s.map = map;
    }
}

pub fn set_language(pref: Option<&str>) {
    apply(resolve(pref));
}

pub fn code() -> &'static str {
    state().read().map(|s| s.code).unwrap_or("en")
}

#[allow(dead_code)]
pub fn engine_lang() -> Option<String> {
    Some(code().to_string())
}

pub const APP_NAME: &str = "Vouy";

pub fn tr(key: &str) -> String {
    state()
        .read()
        .ok()
        .and_then(|s| s.map.get(key).cloned())
        .filter(|v| !key.contains(APP_NAME) || v.contains(APP_NAME))
        .unwrap_or_else(|| key.to_string())
}

pub fn format(key: &str, args: &[(&str, String)]) -> String {
    let mut out = tr(key);
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[macro_export]
macro_rules! tf {
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::format($key, &[$((stringify!($name), ($value).to_string())),*])
    };
}
