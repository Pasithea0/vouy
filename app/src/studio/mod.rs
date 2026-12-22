//! Pages in the side panel that open real project files: sheets, tables,
//! whiteboards, documents, designs and 3D models. The agent edits the same
//! files with its ordinary tools, and an open page follows along.

mod board;
mod board_view;
mod chart;
mod data;
mod editor;
mod file;
mod formula;
mod mesh;
mod model_view;
mod sheet_view;
mod table;
mod text_view;
pub(crate) mod ui;

use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, Context, Entity, IntoElement, ParentElement, Styled, Subscription, Window, div, prelude::*, px};

use crate::app::{RightTab, VouyApp};
use crate::i18n::tr;
use crate::theme::Theme;
use crate::ui::icon;
use board_view::BoardView;
use model_view::ModelView;
use sheet_view::SheetView;
use text_view::TextView;
use ui::Ask;

const MAX_OPEN: usize = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Sheet,
    Data,
    Board,
    Doc,
    Design,
    Model,
}

impl Kind {
    fn icon(self) -> &'static str {
        match self {
            Kind::Sheet | Kind::Data => "st-sheet",
            Kind::Board => "st-board",
            Kind::Doc => "st-doc",
            Kind::Design => "st-design",
            Kind::Model => "st-model",
        }
    }
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_database(path: &Path) -> bool {
    matches!(ext(path).as_str(), "sqlite" | "sqlite3" | "db" | "db3")
}

/// The page for a file, or `None` when the plain file view is right.
pub fn kind_of(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if name.ends_with(".vouyboard.json") || name.ends_with(".vouyboard") {
        return Some(Kind::Board);
    }
    Some(match ext(path).as_str() {
        "csv" | "tsv" => Kind::Sheet,
        "xlsx" | "jsonl" | "ndjson" | "sqlite" | "sqlite3" | "db3" => Kind::Data,
        // Thumbs.db and friends are not SQLite, so look before promising.
        "db" => {
            use std::io::Read;
            let mut head = [0u8; 16];
            std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
            if &head != b"SQLite format 3\0" {
                return None;
            }
            Kind::Data
        }
        // Most JSON is configuration, which reads better as text.
        "json" => return json_is_table(path).then_some(Kind::Data),
        "md" | "markdown" => Kind::Doc,
        "svg" | "html" | "htm" => Kind::Design,
        "obj" | "stl" | "glb" | "gltf" => Kind::Model,
        _ => return None,
    })
}

/// A list of objects, judged by how the file starts.
fn json_is_table(path: &Path) -> bool {
    let Ok((head, _)) = file::read_limited(path, 4096) else { return false };
    let mut c = head.iter().filter(|b| !b.is_ascii_whitespace() && !matches!(b, 0xef | 0xbb | 0xbf));
    c.next() == Some(&b'[') && c.next() == Some(&b'{')
}

enum View {
    Sheet(Entity<SheetView>),
    Board(Entity<BoardView>),
    Text(Entity<TextView>),
    Model(Entity<ModelView>),
}

macro_rules! each {
    ($v:expr, $e:ident => $body:expr) => {
        match $v {
            View::Sheet($e) => $body,
            View::Board($e) => $body,
            View::Text($e) => $body,
            View::Model($e) => $body,
        }
    };
}

struct Open {
    id: u32,
    kind: Kind,
    path: PathBuf,
    view: View,
    _sub: Subscription,
}

/// Everything open, plus the files offered in the menu.
#[derive(Default)]
pub struct Studio {
    open: Vec<Open>,
    next: u32,
    nearby: Vec<PathBuf>,
    looked: Option<String>,
}

impl Studio {
    /// Label and icon for a tab.
    pub fn tab(&self, id: u32) -> (String, &'static str) {
        self.open.iter().find(|o| o.id == id).map_or((String::new(), "file"), |o| (o.path.file_name().unwrap_or_default().to_string_lossy().to_string(), o.kind.icon()))
    }

    /// Whether an open page has the keyboard.
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.open.iter().any(|o| each!(&o.view, v => v.read(cx).typing(window, cx)))
    }

    pub fn render(&self, id: u32) -> AnyElement {
        match self.open.iter().find(|o| o.id == id) {
            Some(o) => div().flex_1().min_h_0().child(each!(&o.view, v => v.clone().into_any_element())).into_any_element(),
            None => div().flex_1().into_any_element(),
        }
    }

    /// Saves and closes a page. False keeps it open, because it still holds
    /// edits that are not on disk; the page says why.
    fn close(&mut self, id: u32, cx: &mut Context<VouyApp>) -> bool {
        let Some(i) = self.open.iter().position(|o| o.id == id) else { return true };
        let safe = each!(&self.open[i].view, v => v.update(cx, |v, cx| {
            v.finish(cx);
            let safe = file::flush(v);
            cx.notify();
            safe
        }));
        if safe {
            self.open.remove(i);
        }
        safe
    }
}

/// Files worth offering, newest first. Looks at a bounded part of the project.
fn nearby(root: &Path) -> Vec<PathBuf> {
    const SKIP: [&str; 9] = ["node_modules", "target", "dist", "build", "zig-out", "vendor", "venv", "__pycache__", "Library"];
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = vec![];
    let mut todo = std::collections::VecDeque::from([(root.to_path_buf(), 0)]);
    let mut seen = 0;
    while let Some((dir, depth)) = todo.pop_front() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            seen += 1;
            if seen > 6_000 {
                todo.clear();
                break;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(ft) = e.file_type() else { continue };
            if name.starts_with('.') || SKIP.contains(&name.as_str()) {
                continue;
            }
            let path = e.path();
            if ft.is_dir() {
                if depth < 4 {
                    todo.push_back((path, depth + 1));
                }
            } else if !matches!(ext(&path).as_str(), "json" | "html" | "htm" | "md") || name.ends_with(".vouyboard.json") || depth == 0 {
                if let (Some(_), Some(t)) = (kind_of(&path), e.metadata().ok().and_then(|m| m.modified().ok())) {
                    found.push((t, path));
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().take(6).map(|f| f.1).collect()
}

const NEW: [(&str, &str, &str, &str, &str); 4] = [
    ("New sheet", "st-sheet", "sheet", "csv", "\n"),
    ("New whiteboard", "st-board", "board", "vouyboard.json", ""),
    ("New document", "st-doc", "notes", "md", ""),
    ("New design", "st-design", "design", "svg", "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 800 500\">\n  <rect x=\"40\" y=\"40\" width=\"720\" height=\"420\" rx=\"24\" fill=\"#e8eefc\"/>\n  <text x=\"400\" y=\"262\" text-anchor=\"middle\" font-family=\"sans-serif\" font-size=\"36\" fill=\"#1b2b4b\">Design</text>\n</svg>\n"),
];

/// Creates a file under a name nothing else has.
fn create(dir: &Path, stem: &str, ext: &str, body: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    for n in 1..1000 {
        let path = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => return f.write_all(body.as_bytes()).map(|_| path).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tr("Could not find a free name"))
}

impl VouyApp {
    /// Opens a file in its page. False when it has none.
    pub fn open_in_studio(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(kind) = kind_of(path).filter(|_| path.is_file()) else { return false };
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(o) = self.studio.open.iter().find(|o| o.path == path) {
            let id = o.id;
            self.open_right_tab(RightTab::Studio(id), cx);
            return true;
        }
        if self.studio.open.len() >= MAX_OPEN {
            // Make room with the oldest page that has nothing unsaved.
            let ids: Vec<u32> = self.studio.open.iter().map(|o| o.id).collect();
            for id in ids {
                if self.studio.close(id, cx) {
                    self.open_tabs.retain(|t| *t != RightTab::Studio(id));
                    break;
                }
            }
        }
        let p = path.clone();
        macro_rules! open {
            ($variant:ident, $new:expr) => {{
                let v = cx.new($new);
                let sub = cx.subscribe(&v, |app: &mut VouyApp, _, ask: &Ask, cx| app.studio_ask(ask, cx));
                (View::$variant(v), sub)
            }};
        }
        let (view, sub) = match kind {
            Kind::Sheet | Kind::Data => open!(Sheet, |cx| SheetView::new(p, cx)),
            Kind::Board => open!(Board, |cx| BoardView::new(p, cx)),
            Kind::Doc => open!(Text, |cx| TextView::new(p, text_view::Kind::Markdown, cx)),
            Kind::Design if ext(&path) == "svg" => open!(Text, |cx| TextView::new(p, text_view::Kind::Svg, cx)),
            Kind::Design => open!(Text, |cx| TextView::new(p, text_view::Kind::Html, cx)),
            Kind::Model => open!(Model, |cx| ModelView::new(p, cx)),
        };
        self.studio.next += 1;
        let id = self.studio.next;
        self.studio.open.push(Open { id, kind, path, view, _sub: sub });
        self.open_right_tab(RightTab::Studio(id), cx);
        true
    }

    fn studio_ask(&mut self, ask: &Ask, cx: &mut Context<Self>) {
        match ask {
            Ask::Attach(p) => {
                let p = p.display().to_string();
                if !self.attachments.contains(&p) {
                    self.attachments.push(p);
                }
                self.pending_composer_focus = true;
            }
            Ask::Preview(p) => {
                if crate::preview::supported() {
                    self.open_preview(Some(crate::app::local_file_uri(p)), cx);
                } else {
                    crate::media_viewer::open_external(p);
                }
            }
            Ask::Touched(p) => {
                if let Some(id) = self.preview_id.filter(|_| self.preview_loaded == crate::app::local_file_uri(p)) {
                    crate::preview::reload(id);
                }
            }
        }
        cx.notify();
    }

    /// Runs before a tab closes. True when closing can go on.
    pub fn studio_close(&mut self, tab: RightTab, cx: &mut Context<Self>) -> bool {
        let RightTab::Studio(id) = tab else { return true };
        if !self.studio.close(id, cx) {
            self.right_tab = tab;
            cx.notify();
            return false;
        }
        if self.open_tabs.len() <= 1 {
            // The panel closes with its last tab. Next time it starts fresh.
            self.open_tabs = vec![RightTab::Review];
            self.right_tab = RightTab::Review;
        }
        true
    }

    /// Looks for files to offer when the menu opens.
    pub fn studio_look(&mut self, cx: &mut Context<Self>) {
        let cwd = self.active_cwd();
        if self.studio.looked.as_ref() != Some(&cwd) {
            self.studio.nearby.clear();
        }
        self.studio.looked = Some(cwd.clone());
        if cwd.is_empty() || dirs::home_dir().is_some_and(|h| h == Path::new(&cwd)) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let root = cwd.clone();
            let found = cx.background_executor().spawn(async move { nearby(Path::new(&root)) }).await;
            let _ = this.update(cx, |app, cx| {
                if app.studio.looked.as_ref() == Some(&cwd) {
                    app.studio.nearby = found;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The part of the panel's menu that opens and creates files.
    pub fn studio_menu(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::get(cx);
        let row = |id: gpui::ElementId, ic: &str, label: String| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(t.hover))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.5))
                .text_color(t.soft)
                .child(icon(ic, 13., t.muted))
                .child(div().min_w_0().truncate().child(label))
        };
        let title = |s: &str| crate::ui::menu_title(tr(s), cx);
        let mut out = vec![];
        if !self.active_cwd().is_empty() {
            out.push(title("Create"));
            for (i, (label, ic, stem, ext, body)) in NEW.into_iter().enumerate() {
                out.push(
                    row(("st-new", i).into(), ic, tr(label))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            match create(Path::new(&this.active_cwd()), stem, ext, body) {
                                Ok(p) => drop(this.open_in_studio(&p, cx)),
                                Err(e) => this.extras_notice(crate::tf!("Could not save: {error}", error = e), cx),
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        out.push(title("Open"));
        for (i, p) in self.studio.nearby.iter().enumerate() {
            let (name, ic, p) = (p.file_name().unwrap_or_default().to_string_lossy().to_string(), kind_of(p).map_or("file", Kind::icon), p.clone());
            out.push(
                row(("st-near", i).into(), ic, name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.open_in_studio(&p, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        out.push(
            row("st-pick".into(), "folder-open", tr("Choose a file"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    let ask = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                    cx.spawn(async move |this, cx| {
                        let Ok(Ok(Some(paths))) = ask.await else { return };
                        let _ = this.update(cx, |app, cx| {
                            for p in paths {
                                app.show_file(p.display().to_string(), cx);
                            }
                        });
                    })
                    .detach();
                    cx.notify();
                }))
                .into_any_element(),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_go_to_the_right_page() {
        let dir = file::temp_dir("kinds");
        let put = |n: &str, b: &str| {
            std::fs::write(dir.join(n), b).unwrap();
            kind_of(&dir.join(n))
        };
        assert_eq!(put("a.CSV", ""), Some(Kind::Sheet));
        assert_eq!(put("plan.vouyboard.json", "{}"), Some(Kind::Board));
        assert_eq!(put("package.json", "{\"a\":1}"), None);
        assert_eq!(put("rows.json", "[\n  {\"a\":1}]"), Some(Kind::Data));
        assert_eq!(put("Thumbs.db", "not sqlite at all"), None);
        assert_eq!(put("main.rs", ""), None);
        assert_eq!(put("m.stl", ""), Some(Kind::Model));
        assert_eq!(nearby(&dir).len(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_files_never_replace_old_ones() {
        let dir = file::temp_dir("create");
        let a = create(&dir, "sheet", "csv", "x").unwrap();
        let b = create(&dir, "sheet", "csv", "y").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(a).unwrap(), "x");
        for (_, _, _, ext, body) in NEW {
            if ext == "vouyboard.json" {
                assert!(board::Board::read(body).is_ok());
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
