//! System notifications: which kinds are on, whether the window is in front,
//! how each system shows them, and what a click on one opens.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use gpui::Context;

use crate::app::VouyApp;
use crate::i18n::tr;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Finished,
    Answer,
    Failed,
    Tide,
}

pub const KINDS: [(Kind, &str); 4] = [
    (Kind::Finished, "When a task finishes"),
    (Kind::Answer, "When Vouy needs an answer"),
    (Kind::Failed, "When a task fails"),
    (Kind::Tide, "When a Tide ran"),
];

impl Kind {
    pub fn pref(self) -> &'static str {
        match self {
            Kind::Finished => "notify_finished",
            Kind::Answer => "notify_answer",
            Kind::Failed => "notify_failed",
            Kind::Tide => "notify_tide",
        }
    }

    pub fn on(self) -> bool {
        crate::db::pref(self.pref()).and_then(|v| v.as_bool()).unwrap_or(true)
    }
}

/// How often the app says it is alive, and for how long that counts.
const BEAT: Duration = Duration::from_secs(20);
const FRESH: Duration = Duration::from_secs(50);

fn state_file() -> PathBuf {
    crate::config::dir().join("window-state")
}

fn click_file() -> PathBuf {
    crate::config::dir().join("open-task")
}

/// What the running app last said about its window. `None` when no app runs.
/// Tides run in a process of their own, so they read it from a file.
fn window_in_front() -> Option<bool> {
    let file = state_file();
    let age = SystemTime::now().duration_since(std::fs::metadata(&file).ok()?.modified().ok()?).unwrap_or_default();
    (age < FRESH).then(|| std::fs::read_to_string(&file).is_ok_and(|s| s == "front"))
}

/// Tells the person, unless they switched it off or are already looking.
pub fn tell(kind: Kind, title: &str, body: &str, session: &str) {
    if crate::config::notifications() && kind.on() {
        // The app plays its own sound for these two.
        show(title, body, Some(session), matches!(kind, Kind::Finished | Kind::Answer));
    }
}

/// For Tides, which run outside the app.
pub fn tide_ran(name: &str, ok: bool, session: &str) {
    if window_in_front() == Some(true) {
        return;
    }
    tell(Kind::Tide, name, &tr(if ok { "The Tide ran. Open it to see the result." } else { "The Tide failed. Open it to see why." }), session);
}

fn safe_id(id: &str) -> Option<&str> {
    (!id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))).then_some(id)
}

/// The task in a `vouy://task/ID` link.
pub fn linked_task(arg: &str) -> Option<&str> {
    safe_id(arg.strip_prefix("vouy://task/")?.trim_end_matches('/'))
}

/// Asks the running app to open a task. False when no app runs, and then the
/// caller is the app that opens it.
pub fn hand_over(id: &str) -> bool {
    let _ = std::fs::write(click_file(), id);
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn AllowSetForegroundWindow(pid: u32) -> i32;
        }
        // Only the program that was clicked may bring a window to the front.
        unsafe { AllowSetForegroundWindow(u32::MAX) };
    }
    window_in_front().is_some()
}

/// Shows a notification. A click opens `session`.
pub fn show(title: &str, body: &str, session: Option<&str>, quiet: bool) {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control() && *c != '"' && *c != '\\').take(120).collect::<String>();
    let (title, body) = (clean(title), clean(body));
    let session = session.and_then(safe_id).unwrap_or_default().to_string();
    platform(title, body, session, quiet);
}

#[cfg(target_os = "macos")]
fn platform(title: String, body: String, session: String, quiet: bool) {
    #[cfg(vouy_preview)]
    {
        use std::ffi::CString;
        if let (Ok(t), Ok(b), Ok(s)) = (CString::new(title.as_str()), CString::new(body.as_str()), CString::new(session.as_str()))
            && unsafe { vouy_notify(t.as_ptr(), b.as_ptr(), s.as_ptr(), quiet as i32) == 1 }
        {
            return;
        }
    }
    let _ = (session, quiet);
    crate::config::reap(std::process::Command::new("osascript").args(["-e", &format!("display notification \"{body}\" with title \"Vouy\" subtitle \"{title}\"")]).spawn());
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform(title: String, body: String, session: String, _quiet: bool) {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let body = escape(&body);
    std::thread::spawn(move || {
        let plain = || {
            let _ = std::process::Command::new("notify-send").args(["-a", "Vouy", "--", &title, &body]).status();
        };
        if session.is_empty() {
            return plain();
        }
        // Waits until it is clicked or gone. Older versions cannot, and fail at once.
        let action = format!("--action=default={}", tr("Open"));
        match std::process::Command::new("notify-send").args(["-a", "Vouy", &action, "--wait", "--", &title, &body]).output() {
            Ok(out) if out.status.success() => {
                if String::from_utf8_lossy(&out.stdout).trim() == "default"
                    && !hand_over(&session)
                    && let Ok(app) = std::env::current_exe()
                {
                    crate::config::reap(std::process::Command::new(app).spawn());
                }
            }
            Ok(_) => plain(),
            Err(_) => {}
        }
    });
}

#[cfg(any(windows, test))]
fn toast_xml(title: &str, body: &str, session: &str) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let open = if session.is_empty() { String::new() } else { format!(" activationType=\"protocol\" launch=\"vouy://task/{session}\"") };
    format!("<toast{open}><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", escape(title), escape(body))
}

#[cfg(windows)]
fn platform(title: String, body: String, session: String, _quiet: bool) {
    use std::os::windows::process::CommandExt;
    let quoted = |s: &str| crate::config::ps_quoted(s);
    // A click opens a vouy:// link, which starts this program with the task in it.
    let link = match std::env::current_exe() {
        Ok(app) if !session.is_empty() => format!(
            "$k='HKCU:\\Software\\Classes\\vouy'; New-Item -Force \"$k\\shell\\open\\command\" > $null; Set-ItemProperty $k '(default)' 'URL:Vouy'; Set-ItemProperty $k 'URL Protocol' ''; \
             Set-ItemProperty \"$k\\shell\\open\\command\" '(default)' '\"{}\" \"%1\"'; ",
            quoted(&app.to_string_lossy())
        ),
        _ => String::new(),
    };
    let script = format!(
        "{link}[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null; \
         $x = New-Object Windows.Data.Xml.Dom.XmlDocument; $x.LoadXml('{xml}'); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show([Windows.UI.Notifications.ToastNotification]::new($x))",
        xml = quoted(&toast_xml(&title, &body, &session))
    );
    crate::config::reap(std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script]).creation_flags(0x0800_0000).spawn());
}

#[cfg(all(target_os = "macos", vouy_preview))]
unsafe extern "C" {
    fn vouy_notify(title: *const std::ffi::c_char, body: *const std::ffi::c_char, session: *const std::ffi::c_char, quiet: i32) -> i32;
    fn vouy_notify_clicks(cb: extern "C" fn(*const std::ffi::c_char));
}

/// macOS calls this in the app when a notification is clicked.
#[cfg(all(target_os = "macos", vouy_preview))]
extern "C" fn clicked(session: *const std::ffi::c_char) {
    if session.is_null() {
        return;
    }
    let id = unsafe { std::ffi::CStr::from_ptr(session) }.to_string_lossy().to_string();
    if let Some(id) = safe_id(&id) {
        let _ = std::fs::write(click_file(), id);
    }
}

impl VouyApp {
    /// Keeps the file about the window up to date, and opens the task of a
    /// clicked notification.
    pub(crate) fn start_notices(&mut self, cx: &mut Context<Self>) {
        #[cfg(all(target_os = "macos", vouy_preview))]
        unsafe {
            vouy_notify_clicks(clicked)
        };
        cx.spawn(async move |this, cx| {
            let mut said: Option<(bool, std::time::Instant)> = None;
            loop {
                let Ok(front) = this.update(cx, |_, cx| cx.active_window().is_some()) else { break };
                if said.is_none_or(|(was, at)| was != front || at.elapsed() > BEAT) {
                    let _ = std::fs::write(state_file(), if front { "front" } else { "back" });
                    said = Some((front, std::time::Instant::now()));
                }
                if let Ok(id) = std::fs::read_to_string(click_file()) {
                    let _ = std::fs::remove_file(click_file());
                    if let Some(id) = safe_id(id.trim()) {
                        let _ = this.update(cx, |app, cx| app.open_from_notice(id, cx));
                    }
                }
                cx.background_executor().timer(Duration::from_millis(600)).await;
            }
        })
        .detach();
    }

    fn open_from_notice(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.activate(true);
        let find = |app: &Self| app.projects.iter().flat_map(|p| p.threads.iter()).flat_map(|t| std::iter::once(t).chain(t.children.iter())).find(|t| t.id == id).cloned();
        let task = find(self).or_else(|| {
            // A Tide makes its task outside the app.
            self.refresh_threads();
            find(self)
        });
        if let Some(task) = task {
            self.open(&task, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_task_links_are_opened() {
        assert_eq!(linked_task("vouy://task/ab-12_c"), Some("ab-12_c"));
        assert_eq!(linked_task("vouy://task/ab/"), Some("ab"));
        for bad in ["vouy://task/", "vouy://task/../x", "vouy://task/a b", "vouy://pair?url=x", "ab-12"] {
            assert_eq!(linked_task(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_toast_cannot_be_broken_by_its_text() {
        let x = toast_xml("a <b> & \"c\"", "it's", "id-1");
        assert!(x.contains("<text>a &lt;b&gt; &amp; &quot;c&quot;</text>") && x.contains("launch=\"vouy://task/id-1\""));
        assert!(!toast_xml("a", "b", "").contains("launch"));
    }

    #[test]
    fn each_kind_has_its_own_switch() {
        let mut prefs: Vec<_> = KINDS.iter().map(|k| k.0.pref()).collect();
        prefs.dedup();
        assert_eq!(prefs.len(), 4);
    }
}
