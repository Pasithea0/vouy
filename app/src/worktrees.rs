//! Tasks that run on their own git branch in their own folder, and the way back into the project.
//!
//! Everything here blocks on git, so call it from a background thread. Nothing pushes, resets, or
//! stashes, and `--force` is only used after the person confirmed what a removal loses.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::{Value, json};

use crate::threads::norm_path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worktree {
    /// The folder the person opened, which may be a subfolder of the repository.
    pub project: String,
    /// The root of the checkout the task branched from. Merges land here.
    pub repo: String,
    /// The root of the worktree.
    pub root: String,
    /// `project`, mapped into the worktree. The task runs here.
    pub cwd: String,
    pub branch: String,
    pub base: String,
    pub created: u64,
    pub merged: bool,
    pub removed: bool,
}

impl Worktree {
    fn to_json(&self) -> Value {
        json!({
            "project": self.project, "repo": self.repo, "root": self.root, "cwd": self.cwd,
            "branch": self.branch, "base": self.base, "created": self.created,
            "merged": self.merged, "removed": self.removed,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        Some(Self {
            project: s("project")?,
            repo: s("repo")?,
            root: s("root")?,
            cwd: s("cwd")?,
            branch: s("branch")?,
            base: s("base")?,
            created: v["created"].as_u64().unwrap_or(0),
            merged: v["merged"].as_bool().unwrap_or(false),
            removed: v["removed"].as_bool().unwrap_or(false),
        })
    }

    fn holds(&self, path: &str) -> bool {
        let root = norm_path(&self.root);
        path.strip_prefix(root.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

// Registry: which folder belongs to which project. Kept after a removal, so the
// conversation stays under its project.

fn registry() -> &'static RwLock<Arc<Vec<Worktree>>> {
    static LIST: OnceLock<RwLock<Arc<Vec<Worktree>>>> = OnceLock::new();
    LIST.get_or_init(|| {
        let saved = if cfg!(test) { None } else { crate::db::pref("worktrees") };
        RwLock::new(Arc::new(parse(&saved.unwrap_or(Value::Null))))
    })
}

fn parse(v: &Value) -> Vec<Worktree> {
    v.as_array().into_iter().flatten().filter_map(Worktree::from_json).collect()
}

fn list() -> Arc<Vec<Worktree>> {
    registry().read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn change(edit: impl FnOnce(&mut Vec<Worktree>)) {
    let mut slot = registry().write().unwrap_or_else(|e| e.into_inner());
    let mut next = slot.as_ref().clone();
    edit(&mut next);
    if !cfg!(test) {
        let _ = crate::db::set_pref("worktrees", Value::Array(next.iter().map(Worktree::to_json).collect()));
    }
    *slot = Arc::new(next);
}

pub fn register(w: &Worktree) {
    let w = w.clone();
    change(|l| l.push(w));
}

pub fn unregister(root: &str) {
    change(|l| l.retain(|w| w.root != root));
}

pub fn mark(root: &str, merged: Option<bool>, removed: Option<bool>) {
    change(|l| {
        for w in l.iter_mut().filter(|w| w.root == root) {
            w.merged = merged.unwrap_or(w.merged);
            w.removed = removed.unwrap_or(w.removed);
        }
    });
}

fn find(path: &str) -> Option<Worktree> {
    let all = list();
    if all.is_empty() {
        return None;
    }
    let key = norm_path(path);
    all.iter().find(|w| w.holds(&key)).cloned()
}

/// The worktree that holds `path`, unless it was removed.
pub fn at(path: &str) -> Option<Worktree> {
    find(path).filter(|w| !w.removed)
}

/// The project a folder belongs to: the original project for a worktree, else the folder itself.
pub fn project_of(path: &str) -> String {
    find(path).map(|w| w.project).unwrap_or_else(|| path.to_string())
}

/// Where a saved conversation reopens: its worktree, or the project once the worktree is gone.
pub fn live_cwd(path: &str) -> String {
    match find(path) {
        Some(w) if w.removed || !Path::new(&w.root).is_dir() => w.project,
        _ => path.to_string(),
    }
}

pub fn owns_branch(branch: &str) -> bool {
    list().iter().any(|w| !w.removed && w.branch == branch)
}

// Git plumbing.

/// Git does not take the `\\?\` form that canonical Windows paths have.
fn plain(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
}

fn git(dir: &str) -> Command {
    let mut c = crate::engine::silent_cmd("git");
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX"] {
        c.env_remove(var);
    }
    c.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true").stdin(std::process::Stdio::null());
    if cfg!(windows) {
        c.args(["-c", "core.longpaths=true"]);
    }
    c.args(["-c", "core.quotepath=false", "-C", &plain(dir)]);
    c
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Out {
    fn error(&self) -> String {
        let lines = || self.stderr.lines().chain(self.stdout.lines()).map(str::trim).filter(|l| !l.is_empty());
        let line = lines()
            .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
            .or_else(|| lines().next())
            .unwrap_or("Git stopped without saying why.");
        line.trim_start_matches("fatal: ").trim_start_matches("error: ").to_string()
    }
}

fn run(dir: &str, args: &[&str]) -> Result<Out, String> {
    let out = git(dir).args(args).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound { "Git isn't installed.".to_string() } else { format!("Git error: {e}") }
    })?;
    Ok(Out {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

fn ok(dir: &str, args: &[&str]) -> Result<String, String> {
    let out = run(dir, args)?;
    if out.code == 0 { Ok(out.stdout) } else { Err(out.error()) }
}

fn line(dir: &str, args: &[&str]) -> Result<String, String> {
    ok(dir, args).map(|s| s.trim_end_matches(['\n', '\r']).to_string())
}

fn nul_list(text: &str) -> Vec<String> {
    text.split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn current_branch(dir: &str) -> Option<String> {
    line(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok().filter(|b| !b.is_empty())
}

fn count(dir: &str, args: &[&str]) -> Result<usize, String> {
    let mut all = vec!["rev-list", "--count"];
    all.extend(args);
    line(dir, &all)?.trim().parse().map_err(|_| "Git gave an unexpected answer.".to_string())
}

fn head_ref(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

fn has_ref(dir: &str, name: &str) -> Result<bool, String> {
    Ok(run(dir, &["show-ref", "--verify", "--quiet", name])?.code == 0)
}

fn is_ancestor(dir: &str, a: &str, b: &str) -> Result<bool, String> {
    let out = run(dir, &["merge-base", "--is-ancestor", a, b])?;
    match out.code {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(out.error()),
    }
}

fn git_path_exists(dir: &str, name: &str) -> Result<bool, String> {
    let p = line(dir, &["rev-parse", "--git-path", name])?;
    Ok(Path::new(&plain(dir)).join(p).exists())
}

/// Paths `git status` reports, split into changed (with untracked) and ignored.
fn status(dir: &str, extra: &[&str]) -> Result<(Vec<String>, Vec<String>), String> {
    let mut args = vec!["--no-optional-locks", "status", "--porcelain", "-z"];
    args.extend(extra);
    let text = ok(dir, &args)?;
    let (mut changed, mut ignored) = (vec![], vec![]);
    let mut parts = text.split('\0');
    while let Some(entry) = parts.next() {
        let (Some(code), Some(path)) = (entry.get(..2), entry.get(3..)) else { continue };
        if code == "!!" {
            ignored.push(path.to_string());
            continue;
        }
        changed.push(path.to_string());
        if code.contains(['R', 'C'])
            && let Some(old) = parts.next()
        {
            changed.push(old.to_string());
        }
    }
    Ok((changed, ignored))
}

// Create.

#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    NotRepo,
    NoCommits,
    Detached,
    /// The opened folder is not in the last commit, so a worktree would not have it.
    NotCommitted,
    Ready { base: String, dirty: bool, submodules: bool },
}

impl Probe {
    pub fn problem(&self) -> Option<&'static str> {
        match self {
            Probe::NotRepo => Some("This folder isn't a Git repository."),
            Probe::NoCommits => Some("Make a first commit to use worktrees."),
            Probe::Detached => Some("Switch to a branch first, so there is somewhere to merge."),
            Probe::NotCommitted => Some("Commit this folder first. A worktree only has committed files."),
            Probe::Ready { .. } => None,
        }
    }
}

struct Source {
    top: String,
    prefix: String,
    head: String,
    probe: Probe,
}

fn inspect_source(cwd: &str) -> Result<Source, String> {
    let blank = |probe| Source { top: String::new(), prefix: String::new(), head: String::new(), probe };
    let out = run(cwd, &["rev-parse", "--show-toplevel"])?;
    let top = out.stdout.trim_end_matches(['\n', '\r']).to_string();
    if out.code != 0 || top.is_empty() {
        // "Not a repository" is an answer. Anything else, such as an ownership refusal, is worth showing.
        if out.code != 0 && !out.stderr.contains("not a git repository") && !out.stderr.contains("must be run in a work tree") {
            return Err(out.error());
        }
        return Ok(blank(Probe::NotRepo));
    }
    let prefix = line(cwd, &["rev-parse", "--show-prefix"])?.trim_end_matches('/').to_string();
    let Ok(head) = line(cwd, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]) else {
        return Ok(blank(Probe::NoCommits));
    };
    let Some(base) = current_branch(cwd) else { return Ok(blank(Probe::Detached)) };
    if !prefix.is_empty() && line(&top, &["cat-file", "-t", &format!("{head}:{prefix}")]).ok().as_deref() != Some("tree") {
        return Ok(blank(Probe::NotCommitted));
    }
    let dirty = !status(&top, &[])?.0.is_empty();
    let submodules = Path::new(&top).join(".gitmodules").exists();
    Ok(Source { top, prefix, head, probe: Probe::Ready { base, dirty, submodules } })
}

pub fn probe(cwd: &str) -> Probe {
    if cwd.is_empty() {
        return Probe::NotRepo;
    }
    inspect_source(cwd).map(|s| s.probe).unwrap_or(Probe::NotRepo)
}

fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut n = hash(&format!("{nanos}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    (0..6)
        .map(|_| {
            let c = b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize] as char;
            n /= 36;
            c
        })
        .collect()
}

/// ASCII words joined by dashes, short enough for a Windows path.
fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if !out.is_empty() && out.len() + 1 + word.len() > max {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(&word.to_ascii_lowercase());
    }
    out.truncate(max);
    out
}

pub fn home() -> PathBuf {
    crate::config::dir().join("worktrees")
}

/// Branches from the current commit of `cwd`'s repository into a new worktree under `home`.
pub fn create(cwd: &str, title: &str, home: &Path) -> Result<Worktree, String> {
    create_with(cwd, title, home, new_id)
}

fn create_with(cwd: &str, title: &str, home: &Path, mut id: impl FnMut() -> String) -> Result<Worktree, String> {
    let src = inspect_source(cwd)?;
    if let Some(problem) = src.probe.problem() {
        return Err(crate::i18n::tr(problem));
    }
    let Probe::Ready { base, .. } = src.probe else { unreachable!() };
    let name = Path::new(&src.top).file_name().map(|n| slug(&n.to_string_lossy(), 24)).filter(|s| !s.is_empty()).unwrap_or_else(|| "project".into());
    let parent = home.join(format!("{name}-{:08x}", hash(&norm_path(&src.top)) as u32));
    std::fs::create_dir_all(&parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    // The engine records real paths, so keep the same form here.
    let parent = PathBuf::from(plain(&parent.canonicalize().unwrap_or(parent).to_string_lossy()));

    let words = Some(slug(title, 32)).filter(|s| !s.is_empty()).unwrap_or_else(|| "task".into());
    // A branch that is itself named `vouy` leaves no room for `vouy/...`.
    let prefix = if has_ref(&src.top, "refs/heads/vouy")? { "vouy-" } else { "vouy/" };
    for _ in 0..20 {
        let id = id();
        let branch = format!("{prefix}{words}-{id}");
        let root = parent.join(&id);
        if root.exists() || has_ref(&src.top, &head_ref(&branch))? {
            continue;
        }
        let root = root.to_string_lossy().into_owned();
        let made = ok(&src.top, &["worktree", "add", "--no-track", "-b", &branch, &root, &src.head]);
        if let Err(e) = made {
            // Only what this call made: a fresh checkout and a branch with no commits of its own.
            if Path::new(&root).exists() {
                let _ = run(&src.top, &["worktree", "remove", "--force", &root]);
            }
            if line(&src.top, &["rev-parse", "--verify", "--quiet", &head_ref(&branch)]).ok().as_deref() == Some(src.head.as_str()) {
                let _ = run(&src.top, &["branch", "-D", &branch]);
            }
            return Err(e);
        }
        let mut dir = PathBuf::from(&root);
        dir.extend(src.prefix.split('/').filter(|p| !p.is_empty()));
        return Ok(Worktree {
            project: cwd.to_string(),
            repo: src.top,
            cwd: dir.to_string_lossy().into_owned(),
            root,
            branch,
            base,
            created: crate::threads::now_ms(),
            merged: false,
            removed: false,
        });
    }
    Err("Could not find a free branch name.".into())
}

/// Stops before any command could act on another repository, such as a dotfiles
/// repository in the home folder when the worktree's own `.git` file is gone.
fn ensure_own(w: &Worktree) -> Result<(), String> {
    let real = |p: &str| norm_path(&Path::new(p).canonicalize().unwrap_or_else(|_| p.into()).to_string_lossy());
    let top = line(&w.root, &["rev-parse", "--show-toplevel"])?;
    if real(&top) == real(&w.root) { Ok(()) } else { Err(crate::i18n::tr("This worktree is no longer connected to its repository.")) }
}

// Merge.

#[derive(Clone, Debug, PartialEq)]
pub enum Merge {
    Merged(usize),
    NothingNew,
    /// The base folder is as it was. These files need a decision.
    Conflicts(Vec<String>),
    /// Uncommitted files in the base folder that the merge would replace.
    Overlap(Vec<String>),
}

fn busy_with(dir: &str) -> Result<bool, String> {
    for name in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"] {
        if git_path_exists(dir, name)? {
            return Ok(true);
        }
    }
    Ok(!ok(dir, &["ls-files", "--unmerged"])?.is_empty())
}

fn commit_message(title: &str) -> String {
    let first = title.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    if first.is_empty() || crate::threads::placeholder(first) { "Update from task".into() } else { first.to_string() }
}

fn has_conflict_markers(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| b.split(|c| *c == b'\n').any(|l| l.starts_with(b"<<<<<<< ") || l.starts_with(b">>>>>>> ")))
}

/// Commits everything pending in the worktree on its own branch.
fn commit_pending(w: &Worktree, title: &str) -> Result<(), String> {
    let mut open: Vec<String> = nul_list(&ok(&w.root, &["diff", "--name-only", "--diff-filter=U", "-z"])?);
    open.dedup();
    if let Some(file) = open.iter().find(|f| has_conflict_markers(&Path::new(&w.root).join(f))) {
        return Err(crate::tf!("{file} still has conflict markers in the worktree.", file = file));
    }
    ok(&w.root, &["add", "-A"])?;
    let staged = run(&w.root, &["diff", "--cached", "--quiet"])?;
    if staged.code > 1 || staged.code < 0 {
        return Err(staged.error());
    }
    if staged.code == 1 || git_path_exists(&w.root, "MERGE_HEAD")? {
        ok(&w.root, &["commit", "-m", &commit_message(title)])?;
    }
    Ok(())
}

/// Incoming paths that would land on an uncommitted, untracked, or ignored file.
fn overlap(w: &Worktree, incoming: &[String]) -> Result<Vec<String>, String> {
    let key = |p: &str| {
        let p = p.trim_end_matches('/');
        if cfg!(any(windows, target_os = "macos")) { p.to_lowercase() } else { p.to_string() }
    };
    let (dirty, _) = status(&w.repo, &["--untracked-files=all"])?;
    let tracked: HashSet<String> = nul_list(&ok(&w.repo, &["ls-tree", "-r", "--name-only", "-z", "HEAD"])?).iter().map(|p| key(p)).collect();
    let dirty: Vec<(String, String)> = dirty.into_iter().map(|p| (key(&p), p)).collect();
    let mut hits = vec![];
    for path in incoming {
        let k = key(path);
        let clash = |a: &str, b: &str| a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/')) || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'));
        if let Some((_, p)) = dirty.iter().find(|(d, _)| clash(&k, d)) {
            hits.push(p.clone());
        } else if !tracked.contains(&k) {
            // Git replaces ignored files in a merge without asking.
            let mut at = PathBuf::from(&w.repo);
            let mut seen = String::new();
            for part in path.split('/') {
                at.push(part);
                seen = if seen.is_empty() { part.to_string() } else { format!("{seen}/{part}") };
                let Ok(meta) = at.symlink_metadata() else { break };
                if !meta.is_dir() || seen == *path {
                    if !tracked.contains(&key(&seen)) {
                        hits.push(seen);
                    }
                    break;
                }
            }
        }
    }
    hits.sort();
    hits.dedup();
    Ok(hits)
}

/// Commits the worktree and merges its branch into the base branch in the original folder.
/// Whatever stops the merge leaves the original folder exactly as it was.
pub fn merge(w: &Worktree, title: &str) -> Result<Merge, String> {
    ensure_own(w)?;
    match current_branch(&w.repo) {
        Some(b) if b == w.base => {}
        Some(b) => return Err(crate::tf!("The main folder is on {current}. Switch it to {base}, then merge.", current = b, base = w.base)),
        None => return Err(crate::tf!("The main folder isn't on a branch. Switch it to {base}, then merge.", base = w.base)),
    }
    if busy_with(&w.repo)? {
        return Err(crate::i18n::tr("The main folder is in the middle of another merge or rebase. Finish that first."));
    }
    if current_branch(&w.root).as_deref() != Some(w.branch.as_str()) {
        return Err(crate::tf!("The worktree is no longer on {branch}. Switch it back, then merge.", branch = w.branch));
    }
    commit_pending(w, title)?;

    let (base, branch) = (head_ref(&w.base), head_ref(&w.branch));
    let ahead = count(&w.repo, &[&branch, "--not", &base])?;
    if ahead == 0 {
        return Ok(Merge::NothingNew);
    }

    // Git 2.38 and later can work out the result without touching any folder.
    let trial = run(&w.repo, &["merge-tree", "--write-tree", "--name-only", "--no-messages", "-z", &base, &branch])?;
    let incoming = match trial.code {
        0 | 1 => {
            let mut parts = nul_list(&trial.stdout);
            if parts.is_empty() {
                return Err(trial.error());
            }
            let tree = parts.remove(0);
            if trial.code == 1 {
                parts.sort();
                parts.dedup();
                return Ok(Merge::Conflicts(parts));
            }
            ok(&w.repo, &["diff-tree", "-r", "--no-renames", "--name-only", "-z", &base, &tree])?
        }
        _ => ok(&w.repo, &["diff", "--no-renames", "--name-only", "-z", &format!("{base}...{branch}")])?,
    };
    let hits = overlap(w, &nul_list(&incoming))?;
    if !hits.is_empty() {
        return Ok(Merge::Overlap(hits));
    }
    if !is_ancestor(&w.repo, &base, &branch)? {
        let staged = nul_list(&ok(&w.repo, &["diff", "--cached", "--name-only", "-z"])?);
        if !staged.is_empty() {
            return Err(crate::i18n::tr("The main folder has staged changes. Commit or unstage them, then merge."));
        }
    }

    // The options undo config that would stash, squash, or refuse.
    let out = run(&w.repo, &["-c", "merge.autoStash=false", "merge", "--ff", "--commit", "--no-squash", "--no-edit", &w.branch])?;
    if out.code == 0 {
        return Ok(Merge::Merged(ahead));
    }
    if git_path_exists(&w.repo, "MERGE_HEAD")? {
        let mut files = nul_list(&ok(&w.repo, &["diff", "--name-only", "--diff-filter=U", "-z"])?);
        files.dedup();
        ok(&w.repo, &["merge", "--abort"])?;
        if !files.is_empty() {
            return Ok(Merge::Conflicts(files));
        }
    }
    Err(out.error())
}

/// What to ask the agent after a conflict. It works in the worktree, never in the main folder.
pub fn resolve_prompt(w: &Worktree, files: &[String]) -> String {
    format!(
        "Merging this branch into `{base}` conflicts in:\n{files}\n\nIn this worktree, run `git merge {base}`, resolve the conflicts so both sides keep their intent, check that the project still builds, and commit the merge with a plain message and no co-author lines. Do not push, and do not change any other folder.",
        base = w.base,
        files = files.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"),
    )
}

// Remove.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Check {
    /// Uncommitted files, lost by a removal.
    pub dirty: Vec<String>,
    /// Commits the base branch does not have. They stay on the branch.
    pub unmerged: usize,
    /// Commits on no branch at all, lost by a removal.
    pub stray: usize,
    /// Submodules or nested repositories, which git only removes by force.
    pub nested: bool,
    pub ignored: Vec<String>,
}

impl Check {
    pub fn loses_work(&self) -> bool {
        !self.dirty.is_empty() || self.stray > 0
    }

    fn needs_force(&self) -> bool {
        self.loses_work() || self.nested
    }

    fn needs_yes(&self) -> bool {
        self.needs_force() || self.unmerged > 0
    }
}

pub fn check(w: &Worktree) -> Result<Check, String> {
    let mut c = Check::default();
    if has_ref(&w.repo, &head_ref(&w.branch))? {
        let branch = head_ref(&w.branch);
        c.unmerged = if has_ref(&w.repo, &head_ref(&w.base))? {
            count(&w.repo, &[&branch, "--not", &head_ref(&w.base)])?
        } else {
            count(&w.repo, &[&branch, "--not", &format!("--exclude={}", w.branch), "--branches"])?
        };
    }
    if Path::new(&w.root).exists() {
        ensure_own(w)?;
        (c.dirty, c.ignored) = status(&w.root, &["--ignored", "--untracked-files=normal", "--ignore-submodules=none"])?;
        c.stray = count(&w.root, &["HEAD", "--not", "--branches", "--tags", "--remotes"])?;
        c.nested = ok(&w.root, &["ls-files", "--stage", "-z"])?.split('\0').any(|l| l.starts_with("160000 "));
    }
    Ok(c)
}

#[derive(Debug, PartialEq)]
pub enum RemoveError {
    /// Something would be lost, or changed since it was confirmed. Ask again with this.
    Confirm(Check),
    Failed(String),
}

impl From<String> for RemoveError {
    fn from(e: String) -> Self {
        RemoveError::Failed(e)
    }
}

/// Removes the worktree folder. `confirmed` is the check the person said yes to.
/// Returns whether the branch went too, which happens only when it is merged.
pub fn remove(w: &Worktree, confirmed: Option<&Check>) -> Result<bool, RemoveError> {
    let now = check(w)?;
    if now.needs_yes() && confirmed != Some(&now) {
        return Err(RemoveError::Confirm(now));
    }
    let mut args = vec!["worktree", "remove"];
    if now.needs_force() {
        args.push("--force");
    }
    args.push(&w.root);
    // Windows keeps a folder busy for a moment after the engine inside it exits.
    let mut tries = if cfg!(windows) { 6 } else { 1 };
    loop {
        let out = run(&w.repo, &args)?;
        if out.code == 0 {
            break;
        }
        tries -= 1;
        if tries == 0 {
            return Err(RemoveError::Failed(out.error()));
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    if let Some(parent) = Path::new(&w.root).parent() {
        let _ = std::fs::remove_dir(parent);
    }
    let branch = head_ref(&w.branch);
    let merged = has_ref(&w.repo, &branch)? && has_ref(&w.repo, &head_ref(&w.base))? && is_ancestor(&w.repo, &branch, &head_ref(&w.base))?;
    // `-d` is git's own second opinion. A refusal just leaves the branch.
    Ok(merged && run(&w.repo, &["branch", "-d", &w.branch])?.code == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lab {
        dir: PathBuf,
        repo: String,
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Lab {
        /// A repository in a path with spaces, on `main`, with one commit.
        fn new(name: &str) -> Self {
            let lab = Self::empty(name);
            lab.write("a.txt", "one\ntwo\nthree\n");
            lab.write("pkg/app/b.txt", "b\n");
            lab.write(".gitignore", "*.log\n");
            lab.git(&["add", "-A"]);
            lab.git(&["commit", "-qm", "first"]);
            lab
        }

        fn empty(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("vouy wt {name} {}", new_id()));
            let repo = dir.join("My Repo");
            std::fs::create_dir_all(&repo).unwrap();
            let repo = plain(&repo.canonicalize().unwrap().to_string_lossy());
            let lab = Self { dir, repo };
            lab.git(&["init", "-q", "-b", "main"]);
            for (k, v) in [("user.name", "Test"), ("user.email", "test@example.com"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
                lab.git(&["config", k, v]);
            }
            lab
        }

        fn git(&self, args: &[&str]) -> String {
            ok(&self.repo, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
        }

        fn write(&self, path: &str, text: &str) {
            put(&self.repo, path, text);
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(Path::new(&self.repo).join(path)).unwrap()
        }

        fn create(&self, title: &str) -> Worktree {
            create(&self.repo, title, &self.dir.join("work trees")).unwrap()
        }

        /// Everything a failed merge must leave alone.
        fn state(&self) -> (String, String, String, String) {
            (self.git(&["rev-parse", "HEAD"]), self.git(&["status", "--porcelain", "--ignored"]), self.git(&["diff", "HEAD"]), self.git(&["stash", "list"]))
        }
    }

    fn put(root: &str, path: &str, text: &str) {
        let p = Path::new(root).join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn creates_side_by_side_from_head_without_uncommitted_changes() {
        let lab = Lab::new("create");
        lab.write("a.txt", "edited\n");
        assert_eq!(probe(&lab.repo), Probe::Ready { base: "main".into(), dirty: true, submodules: false });
        let (one, two) = (lab.create("Fix the Login bug!"), lab.create("Fix the Login bug!"));
        assert_ne!(one.root, two.root);
        assert_ne!(one.branch, two.branch);
        assert!(one.branch.starts_with("vouy/fix-the-login-bug-"), "{}", one.branch);
        assert_eq!(one.base, "main");
        assert_eq!(one.cwd, one.root);
        assert_eq!(std::fs::read_to_string(Path::new(&one.cwd).join("a.txt")).unwrap(), "one\ntwo\nthree\n");
        assert_eq!(current_branch(&two.root).as_deref(), Some(two.branch.as_str()));
        assert_eq!(lab.read("a.txt"), "edited\n");
        assert_eq!(current_branch(&lab.repo).as_deref(), Some("main"));
    }

    #[test]
    fn maps_a_subfolder_and_refuses_an_uncommitted_one() {
        let lab = Lab::new("subfolder");
        let sub = Path::new(&lab.repo).join("pkg").join("app").to_string_lossy().into_owned();
        let w = create(&sub, "Sub", &lab.dir.join("wt")).unwrap();
        assert_eq!(norm_path(&w.cwd), format!("{}/pkg/app", norm_path(&w.root)));
        assert!(Path::new(&w.cwd).join("b.txt").is_file());
        assert_eq!(w.project, sub);
        assert_eq!(norm_path(&w.repo), norm_path(&lab.repo));
        lab.write("fresh/x.txt", "x");
        assert_eq!(probe(&Path::new(&lab.repo).join("fresh").to_string_lossy()), Probe::NotCommitted);
    }

    #[test]
    fn names_what_stops_a_worktree() {
        let lab = Lab::empty("probe");
        assert_eq!(probe(&lab.repo), Probe::NoCommits);
        assert!(create(&lab.repo, "x", &lab.dir.join("wt")).is_err());
        assert_eq!(probe(&lab.dir.to_string_lossy()), Probe::NotRepo);
        lab.write("a", "a");
        lab.git(&["add", "-A"]);
        lab.git(&["commit", "-qm", "a"]);
        lab.git(&["checkout", "-q", "--detach"]);
        assert_eq!(probe(&lab.repo), Probe::Detached);
        assert!(create(&lab.repo, "x", &lab.dir.join("wt")).is_err());
    }

    #[test]
    fn steps_around_taken_names() {
        let lab = Lab::new("names");
        lab.git(&["branch", "vouy/task-aaaaaa"]);
        let mut ids = ["aaaaaa", "bbbbbb"].into_iter();
        let w = create_with(&lab.repo, "日本語", &lab.dir.join("wt"), || ids.next().unwrap().to_string()).unwrap();
        assert_eq!(w.branch, "vouy/task-bbbbbb");

        let lab = Lab::new("names2");
        lab.git(&["branch", "vouy"]);
        let w = lab.create("Hi");
        assert!(w.branch.starts_with("vouy-hi-"), "{}", w.branch);
    }

    #[test]
    fn merges_pending_work_with_a_plain_message() {
        let lab = Lab::new("merge");
        let w = lab.create("Add a file");
        put(&w.root, "new file.txt", "new\n");
        // Unrelated uncommitted work and a base that moved on must both survive.
        lab.write("other.txt", "base\n");
        lab.git(&["add", "other.txt"]);
        lab.git(&["commit", "-qm", "base moved"]);
        lab.write("a.txt", "mine\n");
        lab.write("notes.txt", "untracked\n");
        assert_eq!(merge(&w, "Add a file\nCo-Authored-By: someone").unwrap(), Merge::Merged(1));
        assert_eq!(lab.read("new file.txt"), "new\n");
        assert_eq!(lab.read("a.txt"), "mine\n");
        assert_eq!(lab.read("notes.txt"), "untracked\n");
        assert_eq!(line(&w.root, &["log", "-1", "--format=%B"]).unwrap().trim(), "Add a file");
        assert!(!lab.git(&["log", "--format=%B"]).to_lowercase().contains("co-authored"));
        assert_eq!(merge(&w, "Add a file").unwrap(), Merge::NothingNew);
    }

    #[test]
    fn conflict_leaves_the_base_untouched_and_can_be_resolved_in_the_worktree() {
        let lab = Lab::new("conflict");
        let w = lab.create("Conflict");
        put(&w.root, "a.txt", "one\ntheirs\nthree\n");
        lab.write("a.txt", "one\nours\nthree\n");
        lab.git(&["commit", "-qam", "ours"]);
        lab.write("pkg/app/b.txt", "uncommitted\n");
        lab.write("loose.txt", "loose\n");
        let before = lab.state();
        assert_eq!(merge(&w, "Conflict").unwrap(), Merge::Conflicts(vec!["a.txt".into()]));
        assert_eq!(lab.state(), before);
        assert!(!busy_with(&lab.repo).unwrap());
        assert!(resolve_prompt(&w, &["a.txt".into()]).contains("git merge main"));

        // Half resolved: markers must not reach the base.
        assert_ne!(run(&w.root, &["merge", "main"]).unwrap().code, 0);
        assert!(merge(&w, "Conflict").unwrap_err().contains("conflict markers"));
        assert_eq!(lab.state(), before);
        put(&w.root, "a.txt", "one\nboth\nthree\n");
        assert!(matches!(merge(&w, "Conflict").unwrap(), Merge::Merged(_)));
        assert_eq!(lab.read("a.txt"), "one\nboth\nthree\n");
        assert_eq!(lab.read("pkg/app/b.txt"), "uncommitted\n");
    }

    #[test]
    fn refuses_to_touch_uncommitted_untracked_and_ignored_files() {
        let lab = Lab::new("dirty");
        let w = lab.create("Dirty");
        put(&w.root, "a.txt", "from task\n");
        put(&w.root, "new.txt", "from task\n");
        put(&w.root, "keep.log", "from task\n");
        ok(&w.root, &["add", "-f", "keep.log"]).unwrap();
        lab.write("a.txt", "mine\n");
        lab.write("new.txt", "mine\n");
        lab.write("keep.log", "mine\n");
        let before = lab.state();
        assert_eq!(merge(&w, "Dirty").unwrap(), Merge::Overlap(vec!["a.txt".into(), "keep.log".into(), "new.txt".into()]));
        assert_eq!(lab.state(), before);
        assert_eq!(lab.read("keep.log"), "mine\n");
    }

    #[test]
    fn refuses_the_wrong_branch_and_staged_changes() {
        let lab = Lab::new("branch");
        let w = lab.create("Branch");
        put(&w.root, "new.txt", "x\n");
        lab.git(&["checkout", "-qb", "elsewhere"]);
        assert!(merge(&w, "Branch").unwrap_err().contains("elsewhere"));
        lab.git(&["checkout", "-q", "main"]);
        lab.git(&["commit", "-q", "--allow-empty", "-m", "moved"]);
        lab.write("a.txt", "staged\n");
        lab.git(&["add", "a.txt"]);
        let before = lab.state();
        assert!(merge(&w, "Branch").unwrap_err().contains("staged"));
        assert_eq!(lab.state(), before);
    }

    #[test]
    fn a_failing_hook_does_not_leave_a_half_merge() {
        let lab = Lab::new("hook");
        let w = lab.create("Hook");
        put(&w.root, "new.txt", "x\n");
        commit_pending(&w, "Hook").unwrap();
        lab.git(&["commit", "-q", "--allow-empty", "-m", "moved"]);
        let hook = Path::new(&lab.repo).join(".git/hooks/commit-msg");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let before = lab.state();
        assert!(merge(&w, "Hook").is_err());
        assert_eq!(lab.state(), before);
        assert!(!busy_with(&lab.repo).unwrap());
    }

    #[test]
    fn removal_asks_before_losing_anything() {
        let lab = Lab::new("remove");
        let w = lab.create("Remove");
        put(&w.root, "new.txt", "x\n");
        let Err(RemoveError::Confirm(seen)) = remove(&w, None) else { panic!("removed uncommitted work") };
        assert_eq!(seen.dirty, ["new.txt"]);
        assert!(Path::new(&w.root).join("new.txt").exists());
        // Work that appears after the question needs a new answer.
        put(&w.root, "later.txt", "y\n");
        assert!(matches!(remove(&w, Some(&seen)), Err(RemoveError::Confirm(_))));

        commit_pending(&w, "Work").unwrap();
        let Err(RemoveError::Confirm(seen)) = remove(&w, None) else { panic!("removed unmerged work") };
        assert_eq!((seen.unmerged, seen.loses_work()), (1, false));
        assert_eq!(remove(&w, Some(&seen)), Ok(false));
        assert!(!Path::new(&w.root).exists());
        // Unmerged commits stay on the branch.
        assert!(has_ref(&lab.repo, &head_ref(&w.branch)).unwrap());
    }

    #[test]
    fn removal_after_a_merge_takes_the_branch_and_confirmed_loss_works() {
        let lab = Lab::new("remove2");
        let w = lab.create("Done");
        put(&w.root, "new.txt", "x\n");
        merge(&w, "Done").unwrap();
        assert_eq!(remove(&w, None), Ok(true));
        assert!(!has_ref(&lab.repo, &head_ref(&w.branch)).unwrap());
        assert_eq!(lab.read("new.txt"), "x\n");

        let w = lab.create("Scrap");
        put(&w.root, "junk.txt", "x\n");
        let seen = check(&w).unwrap();
        assert_eq!(remove(&w, Some(&seen)), Ok(true));
        assert!(!Path::new(&w.root).exists());

        // A folder deleted by hand can still be cleaned up.
        let w = lab.create("Gone");
        std::fs::remove_dir_all(&w.root).unwrap();
        assert_eq!(remove(&w, None), Ok(true));
    }

    #[test]
    fn commits_on_no_branch_count_as_lost_work() {
        let lab = Lab::new("stray");
        let w = lab.create("Stray");
        ok(&w.root, &["checkout", "-q", "--detach"]).unwrap();
        ok(&w.root, &["commit", "-q", "--allow-empty", "-m", "floating"]).unwrap();
        let Err(RemoveError::Confirm(seen)) = remove(&w, None) else { panic!("lost a commit") };
        assert_eq!(seen.stray, 1);
        assert!(merge(&w, "Stray").is_err());
    }

    #[test]
    fn a_broken_worktree_never_acts_on_an_outer_repository() {
        let lab = Lab::new("outer");
        let w = create(&lab.repo, "Inner", &Path::new(&lab.repo).join("nested")).unwrap();
        std::fs::remove_file(Path::new(&w.root).join(".git")).unwrap();
        put(&w.root, "x.txt", "x");
        let head = lab.git(&["rev-parse", "HEAD"]);
        assert!(merge(&w, "Inner").is_err());
        assert!(matches!(remove(&w, None), Err(RemoveError::Failed(_))));
        assert_eq!(lab.git(&["rev-parse", "HEAD"]), head);
        assert_eq!(lab.git(&["diff", "--cached", "--name-only"]), "");
    }

    #[test]
    fn submodules_are_reported_and_need_a_yes() {
        let lab = Lab::new("sub");
        let inner = Lab::new("sub-inner");
        lab.git(&["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &inner.repo, "dep"]);
        lab.git(&["commit", "-qm", "submodule"]);
        assert!(matches!(probe(&lab.repo), Probe::Ready { submodules: true, .. }));
        let w = lab.create("With submodule");
        put(&w.root, "new.txt", "x\n");
        assert_eq!(merge(&w, "With submodule").unwrap(), Merge::Merged(1));
        let Err(RemoveError::Confirm(seen)) = remove(&w, None) else { panic!("no question") };
        assert!(seen.nested && !seen.loses_work());
        assert_eq!(remove(&w, Some(&seen)), Ok(true));
        assert!(Path::new(&lab.repo).join("dep/a.txt").exists());
    }

    #[test]
    fn worktree_tasks_stay_under_their_project_after_a_restart() {
        let w = Worktree {
            project: "/code/My App/pkg".into(),
            repo: "/code/My App".into(),
            root: "/h/.vouy/worktrees/my-app-1/abc123".into(),
            cwd: "/h/.vouy/worktrees/my-app-1/abc123/pkg".into(),
            branch: "vouy/x-abc123".into(),
            base: "main".into(),
            created: 5,
            merged: true,
            removed: false,
        };
        let saved = Value::Array(vec![w.to_json(), json!({"root": "broken"})]).to_string();
        assert_eq!(parse(&serde_json::from_str(&saved).unwrap()), [w.clone()]);

        register(&w);
        assert_eq!(project_of(&w.cwd), w.project);
        assert_eq!(project_of("/h/.vouy/worktrees/my-app-1/abc1234"), "/h/.vouy/worktrees/my-app-1/abc1234");
        assert_eq!(at(&w.cwd), Some(w.clone()));
        // The folder does not exist here, so the conversation reopens in the project.
        assert_eq!(live_cwd(&w.cwd), w.project);
        mark(&w.root, None, Some(true));
        assert_eq!(at(&w.cwd), None);
        assert_eq!(project_of(&w.cwd), w.project);
        unregister(&w.root);
        assert_eq!(project_of(&w.cwd), w.cwd);
    }
}
