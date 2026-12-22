use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Open,
    NewTask,
    Pet,
    Settings,
    Quit,
}

static SENDER: OnceLock<Mutex<UnboundedSender<Pick>>> = OnceLock::new();

#[cfg_attr(not(vouy_preview), allow(dead_code))]
extern "C" fn picked(tag: i32) {
    let pick = match tag {
        1 => Pick::Open,
        2 => Pick::NewTask,
        3 => Pick::Settings,
        4 => Pick::Pet,
        9 => Pick::Quit,
        _ => return,
    };
    if let Some(tx) = SENDER.get().and_then(|m| m.lock().ok()) {
        let _ = tx.unbounded_send(pick);
    }
}

#[cfg(vouy_preview)]
unsafe extern "C" {
    fn vouy_status_install(png: *const u8, len: usize, labels: *const std::ffi::c_char, cb: extern "C" fn(i32));
    fn vouy_status_set(text: *const std::ffi::c_char, running: i32);
    fn vouy_status_remove();
}

pub fn supported() -> bool {
    cfg!(vouy_preview)
}

pub fn enabled() -> bool {
    supported() && crate::db::pref("menu_bar").and_then(|v| v.as_bool()).unwrap_or(true)
}

pub fn install() -> Option<UnboundedReceiver<Pick>> {
    if !enabled() {
        return None;
    }
    let (tx, rx) = unbounded();
    match SENDER.get() {
        Some(m) => *m.lock().ok()? = tx,
        None => {
            let _ = SENDER.set(Mutex::new(tx));
        }
    }
    let labels = [tr_status(0), crate::i18n::tr("Open Vouy"), crate::i18n::tr("New task"), crate::i18n::tr("Settings"), crate::i18n::tr("Quit Vouy"), crate::i18n::tr(if crate::view_pet::on() { "Hide pet" } else { "Show pet" })].join("\n");
    let png = crate::assets::Assets::get("icon/tray.png").map(|f| f.data.to_vec()).unwrap_or_default();
    #[cfg(vouy_preview)]
    unsafe {
        let c = std::ffi::CString::new(labels).ok()?;
        vouy_status_install(png.as_ptr(), png.len(), c.as_ptr(), picked);
    }
    #[cfg(not(vouy_preview))]
    let _ = (labels, png);
    Some(rx)
}

fn tr_status(running: usize) -> String {
    if running == 0 { crate::i18n::tr("No tasks running") } else { crate::tf!("{count} running", count = running) }
}

pub fn set_running(running: usize) {
    if !enabled() {
        return;
    }
    #[cfg(vouy_preview)]
    unsafe {
        if let Ok(c) = std::ffi::CString::new(tr_status(running)) {
            vouy_status_set(c.as_ptr(), running as i32);
        }
    }
    #[cfg(not(vouy_preview))]
    let _ = running;
}

pub fn remove() {
    #[cfg(vouy_preview)]
    unsafe {
        vouy_status_remove();
    }
}
