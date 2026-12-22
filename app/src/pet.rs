//! Desktop pets: who they are, where they sit, what they show. Nothing here
//! draws; `view_pet` turns it into windows.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};

use crate::i18n::tr;
use crate::session::{Item, Session, ToolCall};

pub const MAX_PETS: usize = 24;
/// How many can be on the desktop at once.
pub const MAX_OUT: usize = 3;
/// Air between a pet and its bubble.
const GAP: f32 = 4.;
pub const NAME_LEN: usize = 24;
pub const LINE_LEN: usize = 80;
/// Quiet time before a pet falls asleep.
pub const NAP_AFTER: Duration = Duration::from_secs(5 * 60);

pub const LOOKS: [(&str, &str); 7] = [
    ("vouy", "Vouy"),
    ("scout", "Scout"),
    ("maker", "Maker"),
    ("critic", "Critic"),
    ("tester", "Tester"),
    ("writer", "Writer"),
    ("keeper", "Keeper"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Cheerful,
    Calm,
    Cheeky,
    Brief,
}

impl Tone {
    pub const ALL: [Tone; 4] = [Tone::Cheerful, Tone::Calm, Tone::Cheeky, Tone::Brief];

    pub fn key(self) -> &'static str {
        ["cheerful", "calm", "cheeky", "brief"][self as usize]
    }

    pub fn label(self) -> String {
        match self {
            Tone::Cheerful => tr("Cheerful"),
            Tone::Calm => tr("Calm"),
            Tone::Cheeky => tr("Cheeky"),
            Tone::Brief => tr("Brief"),
        }
    }

    fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|t| t.key() == s).unwrap_or(Tone::Cheerful)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Large];

    pub fn key(self) -> &'static str {
        ["small", "medium", "large"][self as usize]
    }

    pub fn label(self) -> String {
        match self {
            Size::Small => tr("Small"),
            Size::Medium => tr("Medium"),
            Size::Large => tr("Large"),
        }
    }

    /// Side of the square picture, in points. All of them fit the light packs.
    pub fn points(self) -> f32 {
        [96., 128., 168.][self as usize]
    }

    fn parse(s: &str) -> Self {
        Self::ALL.into_iter().find(|t| t.key() == s).unwrap_or(Size::Medium)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pet {
    pub id: String,
    pub name: String,
    /// One of `LOOKS`, or a fur with clothes, as `wardrobe` spells it.
    pub look: String,
    pub size: Size,
    pub tone: Tone,
    pub line: String,
    pub out: bool,
    /// Bottom center of the picture on the desktop.
    pub spot: Option<(f32, f32)>,
}

impl Pet {
    pub fn new(look: &str) -> Self {
        let name = LOOKS.iter().find(|(k, _)| *k == look).map_or("Vouy", |(_, n)| n);
        Self { id: fresh_id(), name: name.into(), look: look.into(), size: Size::Medium, tone: Tone::Cheerful, line: String::new(), out: false, spot: None }
    }

    fn parse(v: &Value) -> Option<Self> {
        let id = v["id"].as_str().filter(|s| is_id(s))?.to_string();
        let look = v["look"].as_str().filter(|l| crate::wardrobe::valid(l)).unwrap_or("vouy").to_string();
        let spot = v["spot"].as_array().and_then(|a| Some((a.first()?.as_f64()? as f32, a.get(1)?.as_f64()? as f32))).filter(|(x, y)| x.is_finite() && y.is_finite());
        Some(Self {
            id,
            name: tidy(v["name"].as_str().unwrap_or("Vouy"), NAME_LEN),
            look,
            size: Size::parse(v["size"].as_str().unwrap_or_default()),
            tone: Tone::parse(v["tone"].as_str().unwrap_or_default()),
            line: tidy(v["line"].as_str().unwrap_or_default(), LINE_LEN),
            out: v["out"].as_bool().unwrap_or(false),
            spot,
        })
    }

    fn to_json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "look": self.look, "size": self.size.key(), "tone": self.tone.key(), "line": self.line, "out": self.out, "spot": self.spot.map(|(x, y)| [x, y])})
    }
}

/// Everything saved about pets.
#[derive(Clone, Debug, PartialEq)]
pub struct Den {
    pub on: bool,
    pub top: bool,
    pub steps: bool,
    pub pets: Vec<Pet>,
}

impl Default for Den {
    fn default() -> Self {
        Self { on: false, top: true, steps: true, pets: vec![] }
    }
}

impl Den {
    pub fn load() -> Self {
        let kept = crate::db::pref("pets").unwrap_or_default();
        let mut den = Self::parse(&kept);
        // Every character is a pet from the start. Later on, a removed one stays removed.
        if kept["all"].as_bool() != Some(true) {
            den.fill();
        }
        den
    }

    fn fill(&mut self) {
        for (look, _) in LOOKS {
            if self.pets.len() < MAX_PETS && !self.pets.iter().any(|p| p.look == look) {
                self.pets.push(Pet::new(look));
            }
        }
    }

    pub fn save(&self) {
        let _ = crate::db::set_pref("pets", self.to_json());
    }

    pub fn parse(v: &Value) -> Self {
        let mut pets: Vec<Pet> = vec![];
        for p in v["pets"].as_array().into_iter().flatten().filter(|p| !p["look"].as_str().is_some_and(|l| l.starts_with("own:"))).filter_map(Pet::parse) {
            if pets.len() < MAX_PETS && !pets.iter().any(|q| q.id == p.id) {
                pets.push(p);
            }
        }
        let mut den = Self { on: v["on"].as_bool().unwrap_or(false), top: v["top"].as_bool().unwrap_or(true), steps: v["steps"].as_bool().unwrap_or(true), pets };
        den.limit();
        den
    }

    pub fn to_json(&self) -> Value {
        json!({"all": true, "on": self.on, "top": self.top, "steps": self.steps, "pets": self.pets.iter().map(Pet::to_json).collect::<Vec<_>>()})
    }

    fn limit(&mut self) {
        let mut out = 0;
        for p in &mut self.pets {
            out += p.out as usize;
            p.out &= out <= MAX_OUT;
        }
    }

    pub fn out(&self) -> impl Iterator<Item = &Pet> {
        self.pets.iter().filter(|p| self.on && p.out)
    }

    pub fn get(&mut self, id: &str) -> Option<&mut Pet> {
        self.pets.iter_mut().find(|p| p.id == id)
    }

    /// Turning pets on always puts at least one on the desktop.
    pub fn switch(&mut self, on: bool) {
        self.on = on;
        if on {
            if self.pets.is_empty() {
                self.pets.push(Pet::new("vouy"));
            }
            if !self.pets.iter().any(|p| p.out) {
                self.pets[0].out = true;
            }
        }
    }

    /// False when the desktop is full.
    pub fn show(&mut self, id: &str, out: bool) -> bool {
        if out && self.on && self.pets.iter().filter(|p| p.out && p.id != id).count() >= MAX_OUT {
            return false;
        }
        if let Some(p) = self.get(id) {
            p.out = out;
        }
        if out {
            self.on = true;
            self.limit();
        } else if !self.pets.iter().any(|p| p.out) {
            self.on = false;
        }
        true
    }

    /// Puts `to` where `from` was sitting.
    pub fn swap(&mut self, from: &str, to: &str) {
        let Some(spot) = self.get(from).map(|p| {
            p.out = false;
            p.spot
        }) else { return };
        if let Some(p) = self.get(to) {
            p.out = true;
            p.spot = spot;
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.pets.retain(|p| p.id != id);
        self.on &= self.pets.iter().any(|p| p.out);
    }
}

fn fresh_id() -> String {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Ids name files, so nothing but hex gets through.
fn is_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn tidy(s: &str, max: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(max).collect()
}

// Places.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn holds(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn clamp(&self, r: Rect) -> Rect {
        Rect { x: r.x.min(self.x + self.w - r.w).max(self.x), y: r.y.min(self.y + self.h - r.h).max(self.y), ..r }
    }
}

/// The pet window for a saved spot. A spot on a screen that is gone, or no spot
/// at all, lands in the bottom right corner of the first screen.
pub fn settle(spot: Option<(f32, f32)>, (w, h): (f32, f32), slot: usize, screens: &[Rect]) -> Rect {
    let main = screens.first().copied().unwrap_or(Rect::new(0., 0., 1280., 800.));
    if let Some((x, y)) = spot
        && let Some(s) = screens.iter().find(|s| s.holds(x, y - h / 2.))
    {
        return s.clamp(Rect::new(x - w / 2., y - h, w, h));
    }
    main.clamp(Rect::new(main.x + main.w - (w + 12.) * (slot + 1) as f32 - 12., main.y + main.h - h - 12., w, h))
}

/// The screen a pet sits on.
pub fn screen_of(pet: Rect, screens: &[Rect]) -> Rect {
    let (x, y) = (pet.x + pet.w / 2., pet.y + pet.h / 2.);
    screens.iter().find(|s| s.holds(x, y)).or(screens.first()).copied().unwrap_or(Rect::new(0., 0., 1280., 800.))
}

/// Where a bubble goes: above the pet when it fits, else below, always on
/// screen. Also says if it is above, and where its tail points.
pub fn place_bubble(pet: Rect, (w, h): (f32, f32), screen: Rect) -> (Rect, bool, f32) {
    let above = pet.y - h - GAP >= screen.y || pet.y - screen.y >= screen.y + screen.h - (pet.y + pet.h);
    let center = pet.x + pet.w / 2.;
    let area = Rect::new(screen.x + 8., screen.y, screen.w - 16., screen.h);
    let r = area.clamp(Rect::new(center - w / 2., if above { pet.y - h - GAP } else { pet.y + pet.h + GAP }, w, h));
    (r, above, center - r.x)
}

// What the pet shows.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Idle,
    Working,
    Asking,
    Happy,
    Sad,
    Asleep,
}

/// A permission prompt or a question, as the pet may show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    /// Engine and request this is about. An answer to anything newer is dropped.
    pub key: (u64, String),
    pub question: bool,
    pub kind: String,
    /// The whole command or question, never shortened.
    pub what: String,
    /// Answers offered here. Empty when it has to be read in the chat first.
    pub options: Vec<(String, String)>,
}

impl Ask {
    pub fn of(p: &crate::session::Permission) -> Self {
        let what = if p.question || p.subject.is_empty() { p.title.clone() } else { p.subject.clone() };
        let complete = p.question || p.kind == "execute" && !p.subject.is_empty();
        let options: Vec<(String, String)> = p
            .options
            .iter()
            .filter(|(_, _, kind)| p.question || matches!(kind.as_str(), "allow_once" | "reject_once"))
            .map(|(id, name, _)| (id.clone(), name.clone()))
            .collect();
        let fits = complete && plain_to_read(&what) && (1..=5).contains(&options.len()) && options.iter().all(|(_, n)| plain_to_read(n) && n.chars().count() <= 60);
        Self { key: (p.engine.key, p.rpc_id.to_string()), question: p.question, kind: p.kind.clone(), what, options: if fits { options } else { vec![] } }
    }
}

/// Short enough to show whole, with nothing that could make it read differently from what runs.
fn plain_to_read(s: &str) -> bool {
    s.chars().count() <= 320
        && s.lines().count() <= 8
        && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t' || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{2028}' | '\u{2029}'))
}

/// One task, reduced to what a pet needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Snap {
    pub id: String,
    pub running: bool,
    pub since: u64,
    pub ask: Option<Ask>,
    pub step: String,
    pub failed: bool,
}

impl Snap {
    pub fn of(s: &Session) -> Self {
        Self {
            id: s.id.clone(),
            running: s.running,
            since: s.started.map_or(u64::MAX, |t| t.elapsed().as_millis() as u64),
            ask: s.permission.as_ref().map(Ask::of),
            step: if s.running { step(&s.items, s.recovery.as_deref()) } else { String::new() },
            failed: matches!(s.items.last(), Some(Item::Error(_))),
        }
    }
}

/// What the task is doing right now, in a few words.
pub fn step(items: &[Item], recovery: Option<&str>) -> String {
    if let Some(r) = recovery.filter(|r| !r.trim().is_empty()) {
        return tidy(r, 60);
    }
    let turn = items.iter().rposition(|i| matches!(i, Item::User { .. })).map_or(items, |u| &items[u + 1..]);
    if let Some(Item::Tool(c)) = turn.iter().rev().find(|i| matches!(i, Item::Tool(c) if c.running())) {
        return tool_step(c);
    }
    match turn.last() {
        None => tr("Getting started"),
        Some(Item::Agent { .. }) => tr("Writing a reply"),
        _ => tr("Thinking"),
    }
}

fn tool_step(c: &ToolCall) -> String {
    let subject = c.subject();
    let file = || short(subject.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&subject), 34);
    match c.kind.as_str() {
        "execute" if subject.is_empty() || crate::memory::contains_secret(&subject) => tr("Running a command"),
        "execute" => crate::tf!("Running {x}", x = short(&tidy(&subject, 200), 34)),
        _ if subject.is_empty() => short(&tidy(&c.title, 200), 44),
        "edit" => crate::tf!("Editing {x}", x = file()),
        "read" => crate::tf!("Reading {x}", x = file()),
        "delete" => crate::tf!("Deleting {x}", x = file()),
        "move" => crate::tf!("Moving {x}", x = file()),
        "search" => crate::tf!("Looking for {x}", x = short(&tidy(&subject, 200), 30)),
        "fetch" => crate::tf!("Opening {x}", x = short(subject.split("://").last().unwrap_or(&subject).split(['/', '?']).next().unwrap_or_default(), 34)),
        _ => short(&tidy(&c.title, 200), 44),
    }
}

pub fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end())
}

/// The first lines of the last answer, without markdown.
pub fn answer(items: &[Item]) -> String {
    let turn = items.iter().rposition(|i| matches!(i, Item::User { .. })).map_or(items, |u| &items[u + 1..]);
    let Some(text) = turn.iter().rev().find_map(|i| match i {
        Item::Agent { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
        Item::Error(e) => Some(e.as_str()),
        _ => None,
    }) else { return String::new() };
    let text = text.split(crate::engine::FOLLOWUP_TAG).next().unwrap_or_default();
    if crate::memory::contains_secret(text) {
        return String::new();
    }
    let mut out = String::new();
    let mut code = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") {
            code = !code;
            continue;
        }
        if code || line.starts_with('|') || line.starts_with("![") {
            continue;
        }
        let line = line.trim_start_matches(['#', '>', ' ']);
        let line = line.strip_prefix("- ").or(line.strip_prefix("* ")).unwrap_or(line);
        let line = unlink(&line.replace("**", "").replace('`', ""));
        if !line.is_empty() {
            out.push_str(if out.is_empty() { "" } else { " " });
            out.push_str(&line);
        }
        if out.chars().count() > 240 {
            break;
        }
    }
    short(&out, 200)
}

/// `[text](url)` becomes `text`.
fn unlink(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(a) = rest.find('[') {
        let Some(m) = rest[a..].find("](").map(|m| a + m) else { break };
        let Some(e) = rest[m..].find(')').map(|e| m + e) else { break };
        out.push_str(&rest[..a]);
        out.push_str(&rest[a + 1..m]);
        rest = &rest[e + 1..];
    }
    out + rest
}

/// The words inside a provider's JSON error, or the text as it is.
pub fn plain_error(s: &str) -> String {
    let found = s.find("\"message\"").map(|i| s[i + 9..].trim_start_matches([':', ' '])).and_then(|m| m.strip_prefix('"'));
    let words = found.map(|m| m.split('"').next().unwrap_or_default().trim_end_matches('\\').trim()).unwrap_or_default();
    if words.is_empty() { s.into() } else { words.into() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub id: String,
    pub ok: bool,
}

/// Notices tasks ending.
#[derive(Default)]
pub struct Watch {
    running: HashMap<String, bool>,
}

impl Watch {
    /// `stopped` says whether the person ended this task themselves; that is no news.
    pub fn look(&mut self, snaps: &[Snap], mut stopped: impl FnMut(&str) -> bool) -> Vec<News> {
        let mut news = vec![];
        for s in snaps {
            if self.running.get(&s.id) == Some(&true) && !s.running && !stopped(&s.id) {
                news.push(News { id: s.id.clone(), ok: !s.failed });
            }
        }
        self.running = snaps.iter().map(|s| (s.id.clone(), s.running)).collect();
        news
    }
}

/// Gives each pet a task to watch. A pet keeps its task while it runs; tasks
/// waiting for an answer come first, then the newest.
pub fn assign(held: &[Option<String>], snaps: &[Snap]) -> Vec<Option<String>> {
    let live = |id: &String| snaps.iter().find(|s| &s.id == id && (s.running || s.ask.is_some()));
    let mut out: Vec<Option<String>> = held.iter().map(|h| h.clone().filter(|id| live(id).is_some())).collect();
    let mut rest: Vec<&Snap> = snaps.iter().filter(|s| (s.running || s.ask.is_some()) && !out.iter().flatten().any(|id| *id == s.id)).collect();
    rest.sort_by_key(|s| (s.ask.is_none(), s.since));
    for s in rest {
        let free = out.iter().position(Option::is_none).or_else(|| {
            s.ask.as_ref()?;
            out.iter().position(|id| id.as_ref().and_then(live).is_some_and(|h| h.ask.is_none()))
        });
        if let Some(i) = free {
            out[i] = Some(s.id.clone());
        }
    }
    out
}

/// News beats work only once the work is over.
pub fn mood(task: Option<&Snap>, news: Option<&News>, quiet: Duration) -> Mood {
    match (task, news) {
        (Some(s), _) if s.ask.is_some() => Mood::Asking,
        (Some(s), _) if s.running => Mood::Working,
        (_, Some(n)) => if n.ok { Mood::Happy } else { Mood::Sad },
        _ if quiet >= NAP_AFTER => Mood::Asleep,
        _ => Mood::Idle,
    }
}

// What the pet says.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Done,
    Failed,
    Ask,
    Question,
    Pat,
    Wake,
}

/// `n` picks between lines so it does not repeat itself.
pub fn say(pet: &Pet, m: Moment, n: usize) -> String {
    use Moment::*;
    use Tone::*;
    if m == Pat && !pet.line.is_empty() && n.is_multiple_of(2) {
        return pet.line.clone();
    }
    match (m, pet.tone) {
        (Done, Cheerful) => tr("All done!"),
        (Done, Calm) => tr("That is finished."),
        (Done, Cheeky) => tr("Done. You may clap."),
        (Done, Brief) => tr("Done."),
        (Failed, Cheerful) => tr("Hmm, that one got stuck."),
        (Failed, Calm) => tr("This did not work out."),
        (Failed, Cheeky) => tr("It broke. Not me, it."),
        (Failed, Brief) => tr("It failed."),
        (Ask, Cheerful) => tr("Can I run this?"),
        (Ask, Calm) => tr("I need your OK first."),
        (Ask, Cheeky) => tr("Psst, permission please."),
        (Ask, Brief) => tr("OK to run?"),
        (Question, _) => tr("Quick question"),
        (Pat, Cheerful) => [tr("Hehe, that tickles!"), tr("Hi there!"), tr("More please!")][n % 3].clone(),
        (Pat, Calm) => [tr("Hello."), tr("That is nice."), tr("I am here.")][n % 3].clone(),
        (Pat, Cheeky) => [tr("Careful with the hair."), tr("Again? Fine."), tr("I charge for that.")][n % 3].clone(),
        (Pat, Brief) => [tr("Hey."), tr("Hm?"), tr("Yes?")][n % 3].clone(),
        (Wake, Cheerful) => tr("I am up!"),
        (Wake, Calm) => tr("Good to see you."),
        (Wake, Cheeky) => tr("I was only resting my eyes."),
        (Wake, Brief) => tr("Awake."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn tool(kind: &str, input: Value, status: &str) -> Item {
        Item::Tool(ToolCall { id: "1".into(), name: String::new(), title: "Tool".into(), kind: kind.into(), status: status.into(), input, output: String::new(), diffs: vec![], locations: vec![] })
    }

    fn user() -> Item {
        Item::User { text: "hi".into(), mid: None }
    }

    fn agent(t: &str) -> Item {
        Item::Agent { text: t.into(), mid: None }
    }

    fn snap(id: &str, running: bool, since: u64, asks: bool) -> Snap {
        let ask = asks.then(|| Ask { key: (1, "1".into()), question: false, kind: "execute".into(), what: "ls".into(), options: vec![] });
        Snap { id: id.into(), running, since, ask, step: String::new(), failed: false }
    }

    #[test]
    fn says_the_real_step() {
        let s = |items: &[Item]| step(items, None);
        assert_eq!(s(&[user()]), "Getting started");
        assert_eq!(s(&[user(), tool("edit", json!({"path": "/a/b/main.rs"}), "in_progress")]), "Editing main.rs");
        assert_eq!(s(&[user(), tool("edit", json!({"path": "C:\\a\\main.rs"}), "in_progress")]), "Editing main.rs");
        assert_eq!(s(&[user(), tool("execute", json!({"command": "cargo\n  test"}), "pending")]), "Running cargo test");
        assert_eq!(s(&[user(), tool("fetch", json!({"url": "https://vo.uy/docs?a=1"}), "pending")]), "Opening vo.uy");
        assert_eq!(s(&[user(), tool("execute", json!({"command": "ls"}), "completed")]), "Thinking");
        assert_eq!(s(&[user(), Item::Thought { text: "x".into(), done: false, started: Instant::now(), secs: 0 }]), "Thinking");
        assert_eq!(s(&[user(), agent("yes")]), "Writing a reply");
        // A tool left over from an earlier turn is not what is happening now.
        assert_eq!(s(&[tool("edit", json!({"path": "old"}), "pending"), user()]), "Getting started");
        assert_eq!(step(&[user()], Some("Waiting for the model")), "Waiting for the model");
    }

    #[test]
    fn keeps_secrets_off_the_desktop() {
        let key = "sk-ant-REDACTED";
        assert!(crate::memory::contains_secret(key));
        assert_eq!(step(&[user(), tool("execute", json!({"command": format!("curl -H {key}")}), "pending")], None), "Running a command");
        assert_eq!(answer(&[user(), agent(&format!("Your key is {key}"))]), "");
    }

    #[test]
    fn mood_follows_the_task() {
        let z = Duration::ZERO;
        let (ok, bad) = (News { id: "a".into(), ok: true }, News { id: "a".into(), ok: false });
        assert_eq!(mood(None, None, z), Mood::Idle);
        assert_eq!(mood(None, None, NAP_AFTER), Mood::Asleep);
        assert_eq!(mood(Some(&snap("a", true, 0, false)), Some(&ok), NAP_AFTER), Mood::Working);
        assert_eq!(mood(Some(&snap("a", true, 0, true)), None, z), Mood::Asking);
        assert_eq!(mood(None, Some(&ok), NAP_AFTER), Mood::Happy);
        assert_eq!(mood(None, Some(&bad), z), Mood::Sad);
    }

    #[test]
    fn notices_the_end_of_a_task_once() {
        let mut w = Watch::default();
        assert!(w.look(&[snap("old", false, 0, false)], |_| false).is_empty());
        assert!(w.look(&[snap("a", true, 0, false)], |_| false).is_empty());
        let mut end = snap("a", false, 0, false);
        assert_eq!(w.look(std::slice::from_ref(&end), |_| false), [News { id: "a".into(), ok: true }]);
        assert!(w.look(std::slice::from_ref(&end), |_| false).is_empty());
        w.look(&[snap("a", true, 0, false)], |_| false);
        end.failed = true;
        assert_eq!(w.look(std::slice::from_ref(&end), |_| false), [News { id: "a".into(), ok: false }]);
        w.look(&[snap("a", true, 0, false)], |_| false);
        assert!(w.look(&[end], |_| true).is_empty(), "stopping a task yourself is not news");
    }

    #[test]
    fn pets_share_tasks() {
        let s = |v: &str| Some(v.to_string());
        let two = [snap("old", true, 900, false), snap("new", true, 10, false)];
        assert_eq!(assign(&[None], &two), [s("new")]);
        assert_eq!(assign(&[None, None], &two), [s("new"), s("old")]);
        assert_eq!(assign(&[s("old")], &two), [s("old")], "keeps its task");
        assert_eq!(assign(&[s("gone")], &two), [s("new")]);
        let ask = [snap("a", true, 5, false), snap("b", true, 50, true)];
        assert_eq!(assign(&[s("a")], &ask), [s("b")], "a waiting question is never hidden");
        assert_eq!(assign(&[s("a"), None], &ask), [s("a"), s("b")]);
        assert_eq!(assign(&[s("a")], &[snap("a", false, 0, false)]), [None]);
    }

    #[test]
    fn only_shows_commands_it_can_show_whole() {
        assert!(plain_to_read("rm -rf build\n\tls"));
        assert!(!plain_to_read(&"x".repeat(321)));
        assert!(!plain_to_read("ls \u{202e}txt"));
        assert!(!plain_to_read("ls\u{200b}"));
        assert!(!plain_to_read("a\rb"));
        assert!(!plain_to_read(&"\n".repeat(20)));
    }

    #[test]
    fn shortens_answers() {
        assert_eq!(answer(&[user(), agent("## Done\n\nI fixed **it** in `a.rs`, see [docs](https://x.y).\n```\ncode\n```\n- one")]), "Done I fixed it in a.rs, see docs. one");
        assert_eq!(answer(&[agent("old"), user()]), "");
        assert_eq!(answer(&[user(), agent("part"), Item::Error("No network".into())]), "No network");
        assert!(answer(&[user(), agent(&"word ".repeat(200))]).chars().count() <= 200);
        assert_eq!(unlink("a [b] c"), "a [b] c");
    }

    #[test]
    fn spots_survive_a_missing_screen() {
        let (a, b) = (Rect::new(0., 25., 1440., 875.), Rect::new(1440., 0., 1920., 1080.));
        let size = (128., 100.);
        let home = settle(None, size, 0, &[a]);
        assert_eq!(home, Rect::new(1440. - 128. - 24., 900. - 112., 128., 100.));
        assert!(settle(None, size, 1, &[a]).x < home.x);
        assert_eq!(settle(Some((2000., 500.)), size, 0, &[a, b]), Rect::new(1936., 400., 128., 100.));
        assert_eq!(settle(Some((2000., 500.)), size, 0, &[a]), home, "that screen is gone");
        assert_eq!(settle(Some((-9999., 5.)), size, 0, &[a]), home);
        let edge = settle(Some((2., 400.)), size, 0, &[a]);
        assert_eq!(edge.x, 0., "never half off screen");
        assert_eq!(settle(None, size, 0, &[]).w, 128.);
    }

    #[test]
    fn bubbles_stay_on_screen() {
        let s = Rect::new(0., 0., 1000., 800.);
        let (r, above, tail) = place_bubble(Rect::new(400., 600., 100., 100.), (200., 100.), s);
        assert_eq!((r, above, tail), (Rect::new(350., 496., 200., 100.), true, 100.));
        let (r, above, tail) = place_bubble(Rect::new(900., 10., 100., 100.), (200., 100.), s);
        assert_eq!((r, above, tail), (Rect::new(792., 114., 200., 100.), false, 158.));
        let (r, _, _) = place_bubble(Rect::new(0., 780., 100., 100.), (200., 2000.), s);
        assert_eq!(r.y, 0.);
    }

    #[test]
    fn every_character_is_a_pet() {
        let mut den = Den::parse(&json!({"pets": [{"id": "0123456789abcdef", "look": "own:0123456789abcdef"}, {"id": "0123456789abcdea", "look": "tester", "name": "Pip"}]}));
        assert_eq!(den.pets.len(), 1, "hand made pictures are gone");
        den.fill();
        den.fill();
        assert_eq!(den.pets.len(), LOOKS.len());
        assert_eq!(den.pets[0].name, "Pip");
        assert_eq!(den.to_json()["all"], json!(true));
    }

    #[test]
    fn dens_survive_saving_and_damage() {
        let mut den = Den::default();
        assert!(!den.on, "off until asked for");
        den.switch(true);
        assert_eq!(den.out().count(), 1);
        den.pets[0].spot = Some((10., 20.));
        den.pets[0].line = "Hello".into();
        assert_eq!(Den::parse(&den.to_json()), den);
        assert_eq!(Den::parse(&json!("junk")), Den::default());
        let odd = Den::parse(&json!({"pets": [{"id": "../../etc"}, {"id": "0123456789abcdef", "look": "../x", "size": 4, "name": "a\n b"}, {"id": "0123456789abcdef"}]}));
        assert_eq!(odd.pets.len(), 1);
        assert_eq!((odd.pets[0].look.as_str(), odd.pets[0].name.as_str(), odd.pets[0].size), ("vouy", "a b", Size::Medium));
    }

    #[test]
    fn keeps_to_three_on_the_desktop() {
        let mut den = Den { pets: LOOKS.iter().map(|(k, _)| Pet::new(k)).collect(), ..Default::default() };
        den.switch(true);
        let ids: Vec<String> = den.pets.iter().map(|p| p.id.clone()).collect();
        assert!(den.show(&ids[1], true) && den.show(&ids[2], true));
        assert!(!den.show(&ids[3], true));
        assert_eq!(den.out().count(), MAX_OUT);
        den.get(&ids[0]).unwrap().spot = Some((5., 6.));
        den.swap(&ids[0], &ids[4]);
        assert_eq!(den.get(&ids[4]).unwrap().spot, Some((5., 6.)));
        assert_eq!(den.out().count(), MAX_OUT);
        for id in &ids {
            den.show(id, false);
        }
        assert!(!den.on, "hiding the last one turns pets off");
    }

    #[test]
    fn talks_in_its_own_voice() {
        let mut p = Pet::new("vouy");
        p.line = "Ship it".into();
        assert_eq!(say(&p, Moment::Pat, 0), "Ship it");
        assert_ne!(say(&p, Moment::Pat, 1), "Ship it");
        p.tone = Tone::Brief;
        assert_eq!(say(&p, Moment::Done, 0), "Done.");
    }

    #[test]
    fn reads_the_words_of_an_error() {
        assert_eq!(plain_error(r#"HTTP 400: {"error":{"message":"The model is not available"}}"#), "The model is not available");
        assert_eq!(plain_error(r#"HTTP 400: {"error":{"message": "cut of"#), "cut of");
        assert_eq!(plain_error("No network"), "No network");
        assert_eq!(plain_error(r#"{"message":""}"#), r#"{"message":""}"#);
    }
}
