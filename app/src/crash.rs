use std::path::PathBuf;

fn dir() -> PathBuf {
    crate::config::dir().join("crashes")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let message = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown".into());
        let report = format!(
            "Vouy {}\n{} {}\nthread: {thread}\nat: {place}\nmessage: {message}\n\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::backtrace::Backtrace::force_capture()
        );
        let _ = std::fs::create_dir_all(dir());
        let _ = std::fs::write(dir().join(format!("crash-{}.txt", now_secs())), report);
        previous(info);
    }));
}

pub fn latest() -> Option<(PathBuf, u64)> {
    let mut list: Vec<(PathBuf, u64)> = std::fs::read_dir(dir())
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let secs = name.strip_prefix("crash-")?.strip_suffix(".txt")?.parse().ok()?;
            Some((e.path(), secs))
        })
        .collect();
    list.sort_by_key(|(_, s)| *s);
    list.pop()
}

pub fn unseen() -> Option<(PathBuf, u64)> {
    let (path, secs) = latest()?;
    let seen = crate::db::pref("crash_seen").and_then(|v| v.as_u64()).unwrap_or(0);
    (secs > seen).then_some((path, secs))
}

pub fn mark_seen(secs: u64) {
    let _ = crate::db::set_pref("crash_seen", serde_json::json!(secs));
}

pub fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

pub fn ago(secs: u64) -> String {
    let d = now_secs().saturating_sub(secs);
    match d {
        0..3600 => crate::tf!("{n} min ago", n = (d / 60).max(1)),
        3600..86400 => crate::tf!("{n} h ago", n = d / 3600),
        _ => crate::tf!("{n} days ago", n = d / 86400),
    }
}
