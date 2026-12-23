//! Local dates and times for the chat. SQLite knows the time zone on every
//! system, so nothing else has to.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::i18n::tr;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Local {
    /// Days in a row have numbers in a row.
    pub day: i64,
    pub date: String,
    pub weekday: usize,
    pub time: String,
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// None when the time zone can't be read.
pub fn local(ms: u64) -> Option<Local> {
    thread_local! {
        static ASK: Option<rusqlite::Connection> = rusqlite::Connection::open_in_memory().ok();
        static KNOWN: RefCell<HashMap<u64, Local>> = RefCell::default();
    }
    let minute = ms / 60_000;
    if let Some(l) = KNOWN.with_borrow(|k| k.get(&minute).cloned()) {
        return Some(l);
    }
    let read = |r: &rusqlite::Row| Ok(Local { day: r.get(0)?, date: r.get(1)?, weekday: r.get::<_, i64>(2)? as usize, time: r.get(3)? });
    let sql = "SELECT CAST(julianday(date(?1,'unixepoch','localtime')) AS INTEGER), date(?1,'unixepoch','localtime'), CAST(strftime('%w',?1,'unixepoch','localtime') AS INTEGER), strftime('%H:%M',?1,'unixepoch','localtime')";
    let l = ASK.with(|c| c.as_ref()?.query_row(sql, [minute as i64 * 60], read).ok())?;
    KNOWN.with_borrow_mut(|k| {
        if k.len() > 4000 {
            k.clear();
        }
        k.insert(minute, l.clone());
    });
    Some(l)
}

/// What a day is called between messages.
pub fn day_name(then: &Local, now: &Local) -> String {
    match now.day - then.day {
        0 => tr("Today"),
        1 => tr("Yesterday"),
        2..7 => tr(DAYS[then.weekday % 7]),
        _ => then.date.clone(),
    }
}
