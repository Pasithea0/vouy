//! Saves the open task as a Markdown file.

use gpui::Context;

use crate::app::VouyApp;
use crate::i18n::tr;
use crate::session::{EditedFile, Item};

/// What was said, what was run, and which files changed. Command output is left
/// out: it is long, and it is where keys and private data turn up.
fn to_markdown(title: &str, project: &str, items: &[Item], files: &[EditedFile]) -> String {
    let mut out = format!("# {}\n\n", title.trim());
    if !project.is_empty() {
        out.push_str(&format!("Project: {project}\n\n"));
    }
    let mut steps = false;
    for item in items {
        let step = match item {
            Item::Tool(c) => {
                let subject = c.subject();
                let what = if subject.trim().is_empty() { c.title.clone() } else { subject };
                let what = what.split_whitespace().collect::<Vec<_>>().join(" ");
                (!what.is_empty()).then(|| format!("- {}{}\n", code(&what), if c.status == "failed" { " (failed)" } else { "" }))
            }
            _ => None,
        };
        if let Some(step) = step {
            out.push_str(&step);
            steps = true;
            continue;
        }
        let block = match item {
            Item::User { text, .. } => {
                let (text, media) = crate::media_viewer::split_message(text);
                let mut b = format!("## You\n\n{text}\n\n");
                for m in media {
                    b.push_str(&format!("Attached: {}\n\n", m.path.file_name().unwrap_or_default().to_string_lossy()));
                }
                b
            }
            Item::Agent { text, .. } => {
                let text = text.split(crate::engine::FOLLOWUP_TAG).next().unwrap_or_default().trim();
                if text.is_empty() { continue }
                format!("## Vouy\n\n{text}\n\n")
            }
            Item::Error(e) => format!("> {}\n\n", e.replace('\n', "\n> ")),
            _ => continue,
        };
        if std::mem::take(&mut steps) {
            out.push('\n');
        }
        out.push_str(&block);
    }
    if !files.is_empty() {
        if steps {
            out.push('\n');
        }
        out.push_str("## Files changed\n\n");
        for f in files {
            out.push_str(&format!("- {} (+{} -{})\n", code(&f.path), f.adds, f.dels));
        }
    }
    out.trim_end().to_string() + "\n"
}

/// Inline code, fenced so that backticks inside it survive.
fn code(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    if longest == 0 { format!("`{text}`") } else { format!("{fence} {text} {fence}") }
}

/// A name every system accepts.
fn file_name(title: &str) -> String {
    let clean: String = title.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { ' ' }).collect();
    let name: String = clean.split_whitespace().collect::<Vec<_>>().join("-").chars().take(60).collect();
    format!("{}.md", if name.is_empty() { "task" } else { name.trim_matches('-') })
}

impl VouyApp {
    pub(crate) fn export_task(&mut self, cx: &mut Context<Self>) {
        let title = self.title();
        let Some(s) = self.session().filter(|s| !s.items.is_empty()) else {
            self.extras_notice(tr("Open a task with messages to export it."), cx);
            return;
        };
        let text = to_markdown(&title, &crate::threads::display_name(&crate::memory::project_of(&s.cwd)), &s.items, &s.edited_files());
        let dir = dirs::download_dir().or_else(dirs::home_dir).unwrap_or_default();
        let picked = cx.prompt_for_new_path(&dir, Some(&file_name(&title)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else { return };
            let shown = path.file_name().unwrap_or_default().to_string_lossy().to_string();
            let res = cx.background_executor().spawn(async move { std::fs::write(&path, text) }).await;
            let _ = this.update(cx, |app, cx| {
                let text = match res {
                    Ok(()) => crate::tf!("Saved {name}", name = shown),
                    Err(e) => crate::tf!("Couldn't save the file: {error}", error = e),
                };
                app.extras_notice(text, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::ToolCall;

    #[test]
    fn exports_the_talk_and_the_steps_but_not_command_output() {
        let items = vec![
            Item::User { text: "Fix it\n![Image](file:///tmp/shot.png)".into(), mid: None },
            Item::Tool(ToolCall { id: "1".into(), name: "bash".into(), title: "Run".into(), kind: "execute".into(), status: "failed".into(), input: serde_json::json!({"command": "echo `date`"}), output: "TOKEN=abc".into(), diffs: vec![], locations: vec![] }),
            Item::Agent { text: "Done.".into(), mid: None },
        ];
        let files = [EditedFile { path: "src/a.rs".into(), adds: 2, dels: 1, running: false, failed: false, deleted: false, diffs: vec![] }];
        let md = to_markdown("My task", "app", &items, &files);
        assert_eq!(md, "# My task\n\nProject: app\n\n## You\n\nFix it\n\nAttached: shot.png\n\n- `` echo `date` `` (failed)\n\n## Vouy\n\nDone.\n\n## Files changed\n\n- `src/a.rs` (+2 -1)\n");
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Fix: a/b \\ c?"), "Fix-a-b-c.md");
        assert_eq!(file_name("///"), "task.md");
    }
}
