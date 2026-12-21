//! Checkpoints for one-click "Undo turn".
//!
//! Every project gets a private Git object store under `~/.vouy/checkpoints/<key>`. The project's own
//! repository is only ever read (its ignore rules, and its objects through `alternates`, so unchanged
//! files are not copied): the index, HEAD, refs, stash and hooks of the user are never touched. The same
//! store works for folders without Git. Attributes in the private store switch off every content filter,
//! so blobs hold the exact bytes on disk whatever `autocrlf`, LFS or `.gitattributes` say.
//!
//! All work for a folder runs in order on one worker thread, so the end of a turn is always recorded
//! before the next turn's start, and before any undo.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

const MAX_FILE: u64 = 20 * 1024 * 1024;
const MAX_CHANGES: usize = 5_000;
const MAX_LIST: usize = 48 * 1024 * 1024;
const CHUNK: usize = 2_000;
const KEEP: usize = 40;
const KEEP_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const STORE_KB: u64 = 1024 * 1024;
const LINK: &str = "120000";
const EXEC: &str = "100755";
const SUBMODULE: &str = "160000";

/// Why a turn has no checkpoint.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    NoGit,
    Home,
    TooLarge,
    Slow,
    Failed,
}

impl Why {
    fn code(self) -> &'static str {
        match self {
            Why::NoGit => "no-git",
            Why::Home => "home",
            Why::TooLarge => "too-large",
            Why::Slow => "slow",
            Why::Failed => "failed",
        }
    }

    fn parse(code: &str) -> Option<Why> {
        [Why::NoGit, Why::Home, Why::TooLarge, Why::Slow, Why::Failed].into_iter().find(|w| w.code() == code)
    }
}

type Res<T> = Result<T, Why>;

/// Content of one path: Git mode and raw blob id.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Blob {
    pub mode: String,
    pub oid: String,
}

/// Move `path` from the state it should be in now to another one. `None` means the file does not exist.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Step {
    pub path: String,
    pub from: Option<Blob>,
    pub to: Option<Blob>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Record {
    pub id: String,
    pub ord: usize,
    pub prompt: String,
    pub root: PathBuf,
    pub store: PathBuf,
    /// The turn's own changes: `from` is before the turn, `to` is its end state.
    pub changes: Vec<Step>,
    /// Changed while another task worked in the same folder, and not by this turn's edit tools.
    pub shared: Vec<String>,
    /// Large or unreadable files that changed but were not saved.
    pub skipped: usize,
    pub why: Option<Why>,
    /// Steps that bring back what the undo replaced. Set while the turn is undone.
    pub undone: Option<Vec<Step>>,
    /// Files the model was last told are undone. Differs from `undone` while a note is due.
    pub told: Vec<String>,
}

fn blob_json(b: &Option<Blob>) -> Value {
    b.as_ref().map_or(Value::Null, |b| json!([b.mode, b.oid]))
}

fn steps_json(steps: &[Step]) -> Value {
    steps.iter().map(|s| json!([s.path, blob_json(&s.from), blob_json(&s.to)])).collect()
}

fn blob_of(v: &Value) -> Option<Blob> {
    Some(Blob { mode: v[0].as_str()?.into(), oid: v[1].as_str()?.into() })
}

fn steps_of(v: &Value) -> Vec<Step> {
    v.as_array().into_iter().flatten().filter_map(|s| Some(Step { path: s[0].as_str()?.into(), from: blob_of(&s[1]), to: blob_of(&s[2]) })).collect()
}

impl Record {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "ord": self.ord, "prompt": self.prompt,
            "root": self.root.to_string_lossy(), "store": self.store.file_name().map(|n| n.to_string_lossy().to_string()),
            "changes": steps_json(&self.changes), "shared": self.shared, "skipped": self.skipped,
            "why": self.why.map(Why::code), "undone": self.undone.as_deref().map(steps_json), "told": self.told,
        })
    }

    fn from_json(base: &Path, v: &Value) -> Option<Record> {
        let store = v["store"].as_str().unwrap_or_default();
        if !store.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        Some(Record {
            id: v["id"].as_str()?.into(),
            ord: v["ord"].as_u64()? as usize,
            prompt: v["prompt"].as_str().unwrap_or_default().into(),
            root: v["root"].as_str().unwrap_or_default().into(),
            store: base.join(store),
            changes: steps_of(&v["changes"]),
            shared: v["shared"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            skipped: v["skipped"].as_u64().unwrap_or(0) as usize,
            why: v["why"].as_str().and_then(Why::parse),
            undone: v["undone"].is_array().then(|| steps_of(&v["undone"])),
            told: v["told"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        })
    }

    pub fn undone_paths(&self) -> Vec<String> {
        self.undone.iter().flatten().map(|s| s.path.clone()).collect()
    }
}

pub fn base() -> PathBuf {
    crate::config::dir().join("checkpoints")
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Absolute path with symlinks resolved, in a form Git accepts on Windows.
pub fn canonical(path: &Path) -> Option<PathBuf> {
    let full = path.canonicalize().ok()?;
    #[cfg(windows)]
    {
        let text = full.to_string_lossy().to_string();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return Some(format!(r"\\{rest}").into());
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return Some(rest.into());
        }
    }
    Some(full)
}

fn slashes(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.to_string() }
}

/// True when work in one folder can touch the other.
pub fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

// ---------------------------------------------------------------- git

fn git_cmd(dir: &Path) -> std::process::Command {
    let mut cmd = crate::engine::silent_cmd("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().to_ascii_uppercase().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.current_dir(dir).env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").env("GIT_DEFAULT_REF_FORMAT", "files").env("LC_ALL", "C").stderr(Stdio::null());
    cmd
}

/// Runs to the end, the deadline, or the output limit, whichever comes first.
fn run(mut cmd: std::process::Command, input: Option<Vec<u8>>, deadline: Instant) -> Res<Vec<u8>> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Why::Slow);
    }
    cmd.stdout(Stdio::piped()).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    let mut child = cmd.spawn().map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { Why::NoGit } else { Why::Failed })?;
    if let (Some(mut pipe), Some(input)) = (child.stdin.take(), input) {
        std::thread::spawn(move || {
            let _ = pipe.write_all(&input);
        });
    }
    let (tx, rx) = mpsc::channel();
    if let Some(out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.take(MAX_LIST as u64 + 1).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
    }
    let got = rx.recv_timeout(left);
    let over = got.as_ref().is_ok_and(|b| b.len() > MAX_LIST);
    if got.is_err() || over {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| Why::Failed)?;
    match got {
        Err(_) => Err(Why::Slow),
        Ok(_) if over => Err(Why::TooLarge),
        Ok(buf) if status.success() => Ok(buf),
        Ok(_) => Err(Why::Failed),
    }
}

fn split_nul(out: &[u8]) -> impl Iterator<Item = &str> {
    out.split(|b| *b == 0).filter(|p| !p.is_empty()).filter_map(|p| std::str::from_utf8(p).ok())
}

fn join_nul<'a>(paths: impl IntoIterator<Item = &'a String>) -> Vec<u8> {
    let mut out = Vec::new();
    for p in paths {
        out.extend_from_slice(p.as_bytes());
        out.push(0);
    }
    out
}

/// Where a folder is snapshotted: `cwd` inside worktree `root`, objects in `store`.
#[derive(Clone, Debug)]
pub struct Place {
    root: PathBuf,
    cwd: PathBuf,
    store: PathBuf,
    git: bool,
}

struct Snapshot {
    tree: String,
    /// Existed but was not saved (ignored, large, unreadable, nested repository). Directories end in `/`.
    uncovered: HashSet<String>,
    /// Size and time of single files that were not saved, to notice when they change.
    large: HashMap<String, (u64, Option<SystemTime>)>,
}

impl Place {
    pub fn resolve(base: &Path, cwd: &Path) -> Res<Place> {
        let cwd = canonical(cwd).ok_or(Why::Failed)?;
        let home = dirs::home_dir().and_then(|h| canonical(&h));
        let private = canonical(base);
        if cwd.parent().is_none() || home.is_some_and(|h| h.starts_with(&cwd)) || private.is_some_and(|b| overlaps(&b, &cwd)) {
            return Err(Why::Home);
        }
        let soon = || Instant::now() + Duration::from_secs(5);
        let ask = |args: &[&str]| {
            let mut cmd = git_cmd(&cwd);
            cmd.args(args);
            run(cmd, None, soon())
        };
        let mut root = cwd.clone();
        let mut git = false;
        if cwd.ancestors().any(|d| d.join(".git").exists())
            && let Ok(out) = ask(&["rev-parse", "--show-toplevel"])
            && let Some(top) = canonical(Path::new(String::from_utf8_lossy(&out).trim_end_matches(['\r', '\n'])))
            && cwd.starts_with(&top)
            // A folder the surrounding repository ignores is a project of its own.
            && (top == cwd || ask(&["check-ignore", "-q", "."]).is_err())
        {
            root = top;
            git = true;
        }
        use sha2::Digest;
        let hash = sha2::Sha256::digest(format!("{}\0{}\0{git}", root.display(), cwd.display()).as_bytes());
        let key: String = hash.iter().take(12).map(|b| format!("{b:02x}")).collect();
        let place = Place { store: base.join(key), root, cwd, git };
        place.prepare(soon())?;
        Ok(place)
    }

    fn prepare(&self, deadline: Instant) -> Res<()> {
        let fail = |_| Why::Failed;
        if !self.store.join("ready").exists() {
            let _ = std::fs::remove_dir_all(&self.store);
            std::fs::create_dir_all(&self.store).map_err(fail)?;
            private_dir(self.store.parent().unwrap_or(&self.store));
            private_dir(&self.store);
            let mut cmd = git_cmd(&self.store);
            cmd.args(["init", "-q", "--bare", "--template=", "."]);
            run(cmd, None, deadline)?;
            let mut extra = String::from("[core]\n\tautocrlf = false\n\tsafecrlf = false\n\tsymlinks = true\n\tlongpaths = true\n\tfsmonitor = false\n\tlooseCompression = 1\n\thooksPath = no-hooks\n[gc]\n\tauto = 0\n[index]\n\tsparse = false\n");
            if self.git {
                let config = |key: &str| {
                    let mut cmd = git_cmd(&self.root);
                    cmd.args(["config", "--get", key]);
                    run(cmd, None, deadline).ok().map(|o| String::from_utf8_lossy(&o).trim().to_string())
                };
                if let Some(v) = config("core.ignorecase").filter(|v| v == "true" || v == "false") {
                    extra.push_str(&format!("[core]\n\tignorecase = {v}\n"));
                }
                // Borrow the project's objects. Only possible when both use the same hash.
                let mut cmd = git_cmd(&self.root);
                cmd.args(["rev-parse", "--git-path", "objects"]);
                let sha1 = config("extensions.objectformat").is_none_or(|v| v == "sha1");
                if let Some(objects) = run(cmd, None, deadline).ok().filter(|_| sha1).and_then(|o| canonical(&self.root.join(String::from_utf8_lossy(&o).trim_end_matches(['\r', '\n'])))) {
                    std::fs::create_dir_all(self.store.join("objects/info")).map_err(fail)?;
                    std::fs::write(self.store.join("objects/info/alternates"), format!("{}\n", slashes(&objects))).map_err(fail)?;
                }
            }
            let config = self.store.join("config");
            let old = std::fs::read_to_string(&config).map_err(fail)?;
            std::fs::write(&config, old + &extra).map_err(fail)?;
            std::fs::create_dir_all(self.store.join("info")).map_err(fail)?;
            // Highest precedence attributes: no conversion of any kind.
            std::fs::write(self.store.join("info/attributes"), "* -text -eol -ident -filter -working-tree-encoding\n").map_err(fail)?;
            std::fs::write(self.store.join("ready"), "").map_err(fail)?;
        }
        let mut exclude = String::new();
        if self.git {
            let mut cmd = git_cmd(&self.root);
            cmd.args(["rev-parse", "--git-path", "info/exclude"]);
            if let Ok(out) = run(cmd, None, deadline) {
                exclude = std::fs::read_to_string(self.root.join(String::from_utf8_lossy(&out).trim_end_matches(['\r', '\n']))).unwrap_or_default();
            }
        }
        exclude.push_str("\nnode_modules/\n.DS_Store\n.env\n.env.*\n!.env.example\n!.env.sample\n!.env.template\n.vouy-undo-*\n");
        if !self.git {
            exclude.push_str(".venv/\nvenv/\n__pycache__/\ntarget/\n.next/\n.zig-cache/\n");
        }
        std::fs::write(self.store.join("info/exclude"), exclude).map_err(fail)?;
        std::fs::write(self.store.join("used"), "").map_err(fail)
    }

    /// Largest file this project's checkpoints save.
    fn file_limit(&self) -> u64 {
        std::fs::read_to_string(self.store.join("limit")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(MAX_FILE)
    }

    fn cmd(&self, dir: &Path, args: &[&str]) -> std::process::Command {
        let mut cmd = git_cmd(dir);
        cmd.env("GIT_DIR", &self.store).env("GIT_WORK_TREE", &self.root).args(args);
        cmd
    }

    fn git(&self, dir: &Path, args: &[&str], input: Option<Vec<u8>>, deadline: Instant) -> Res<Vec<u8>> {
        let out = run(self.cmd(dir, args), input, deadline);
        if out == Err(Why::Slow) {
            // This worker is the only writer, so a lock left by a killed process is stale.
            let _ = std::fs::remove_file(self.store.join("index.lock"));
        }
        out
    }

    /// Brings the private index up to date and writes it as a tree. Unchanged files cost one `stat`.
    fn snapshot(&self, deadline: Instant) -> Res<Snapshot> {
        let lock = self.store.join("index.lock");
        if std::fs::metadata(&lock).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 60)) {
            let _ = std::fs::remove_file(&lock);
        }
        let listed = self.git(&self.cwd, &["ls-files", "-z", "--full-name", "-m", "-d", "-o", "--exclude-standard", "--", "."], None, deadline)?;
        let ignored = self.git(&self.cwd, &["ls-files", "-z", "--full-name", "-o", "-i", "--exclude-standard", "--directory", "--", "."], None, deadline)?;
        let mut uncovered: HashSet<String> = split_nul(&ignored).map(str::to_string).collect();
        let mut large = HashMap::new();
        let (mut add, mut drop) = (vec![], vec![]);
        let max_files = if self.git { 60_000 } else { 10_000 };
        let max_bytes = 200u64 << 20;
        let mut limit = self.file_limit();
        let mut parents = HashMap::new();
        let mut seen = HashSet::new();
        for path in split_nul(&listed) {
            if !seen.insert(path) {
                continue;
            }
            if path.ends_with('/') {
                uncovered.insert(path.to_string());
                continue;
            }
            match probe(&self.root, path, &mut parents) {
                On::File(meta) => {
                    let seen = (meta.len(), meta.modified().ok());
                    if meta.len() > limit || std::fs::File::open(self.root.join(path)).is_err() {
                        uncovered.insert(path.to_string());
                        large.insert(path.to_string(), seen);
                        drop.push(path.to_string());
                    } else {
                        add.push((path.to_string(), seen));
                    }
                }
                On::Link => add.push((path.to_string(), (0, None))),
                On::Other => {
                    uncovered.insert(path.to_string());
                    drop.push(path.to_string());
                }
                On::Missing | On::Dir => drop.push(path.to_string()),
            }
            if add.len() > max_files {
                return Err(Why::TooLarge);
            }
        }
        // A pile of media or exports must not cost the project its checkpoints. Leave out the largest
        // files, and remember the limit so they do not creep in one turn at a time.
        if add.iter().map(|(_, s)| s.0).sum::<u64>() > max_bytes {
            let mut sizes: Vec<u64> = add.iter().map(|(_, s)| s.0).collect();
            sizes.sort_unstable();
            let mut total = 0;
            let over = sizes.into_iter().find(|n| {
                total += n;
                total > max_bytes
            });
            limit = over.unwrap_or(limit).saturating_sub(1);
            std::fs::write(self.store.join("limit"), limit.to_string()).map_err(|_| Why::Failed)?;
            add.retain(|(path, seen)| {
                if seen.0 > limit {
                    uncovered.insert(path.clone());
                    large.insert(path.clone(), *seen);
                    drop.push(path.clone());
                }
                seen.0 <= limit
            });
        }
        // Removals first, so a file replaced by a folder (or the reverse) does not clash.
        if !drop.is_empty() {
            self.git(&self.root, &["update-index", "-z", "--force-remove", "--stdin"], Some(join_nul(&drop)), deadline)?;
        }
        // In pieces, so a first run that hits the deadline keeps its progress.
        for part in add.chunks(CHUNK) {
            self.git(&self.root, &["update-index", "-z", "--add", "--remove", "--replace", "--stdin"], Some(join_nul(part.iter().map(|(p, _)| p))), deadline)?;
        }
        let tree = match self.git(&self.root, &["write-tree"], None, deadline) {
            Ok(out) => String::from_utf8_lossy(&out).trim().to_string(),
            Err(why) => {
                if why == Why::Failed {
                    // Borrowed objects were pruned from the project. Start over next time.
                    let _ = std::fs::remove_file(self.store.join("index"));
                }
                return Err(why);
            }
        };
        Ok(Snapshot { tree, uncovered, large })
    }

    fn diff(&self, before: &str, after: &str, deadline: Instant) -> Res<Vec<Step>> {
        if before == after {
            return Ok(vec![]);
        }
        let out = self.git(&self.root, &["diff-tree", "-r", "-z", "--raw", "--no-renames", "--no-abbrev", before, after], None, deadline)?;
        let mut steps = vec![];
        let mut parts = out.split(|b| *b == 0);
        while let (Some(head), Some(path)) = (parts.next(), parts.next()) {
            let head = String::from_utf8_lossy(head);
            let mut f = head.trim_start_matches(':').split(' ');
            let (Some(m1), Some(m2), Some(o1), Some(o2), Ok(path)) = (f.next(), f.next(), f.next(), f.next(), std::str::from_utf8(path)) else { continue };
            if m1 == SUBMODULE || m2 == SUBMODULE {
                continue;
            }
            let side = |mode: &str, oid: &str| (mode != "000000").then(|| Blob { mode: mode.into(), oid: oid.into() });
            steps.push(Step { path: path.to_string(), from: side(m1, o1), to: side(m2, o2) });
        }
        Ok(steps)
    }

    fn pin(&self, name: &str, oid: &str) -> Res<()> {
        let path = self.store.join("refs/vouy").join(name);
        std::fs::create_dir_all(path.parent().unwrap_or(&path)).map_err(|_| Why::Failed)?;
        std::fs::write(path, format!("{oid}\n")).map_err(|_| Why::Failed)
    }

    fn unpin(&self, name: &str) {
        let path = self.store.join("refs/vouy").join(name);
        let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    }

    /// Ids of finished checkpoints, oldest first. Ids start with a fixed-width time.
    fn kept(&self) -> Vec<String> {
        let mut ids: Vec<String> = std::fs::read_dir(self.store.join("refs/vouy/turn")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        ids.sort();
        ids
    }

    /// Drops checkpoints that are old or over the limit and returns their ids.
    fn prune(&self, keep: usize, max_kb: u64) -> Vec<String> {
        let ids = self.kept();
        let expired = |id: &str| id_ms(id) + KEEP_MS < now_ms();
        let old = ids.iter().filter(|id| expired(id)).count();
        if old == 0 && ids.len() < keep + 10 {
            return vec![];
        }
        let cut = old.max(ids.len().saturating_sub(keep));
        let mut gone: Vec<String> = ids[..cut].to_vec();
        let later = || Instant::now() + Duration::from_secs(60);
        let clean = |gone: &[String]| {
            gone.iter().for_each(|id| self.unpin(&format!("turn/{id}")));
            // The hour protects objects another Vouy window may be writing.
            let _ = self.git(&self.root, &["prune", "--expire=1.hour.ago"], None, later());
        };
        for e in std::fs::read_dir(self.store.join("refs/vouy/open")).into_iter().flatten().flatten() {
            if expired(&e.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        clean(&gone);
        let size = || {
            let out = self.git(&self.root, &["count-objects", "-v"], None, later()).unwrap_or_default();
            String::from_utf8_lossy(&out).lines().filter_map(|l| l.strip_prefix("size: ").or(l.strip_prefix("size-pack: ")).and_then(|n| n.trim().parse::<u64>().ok())).sum::<u64>()
        };
        if size() > max_kb {
            let rest = self.kept();
            let half = rest[..rest.len().div_ceil(2)].to_vec();
            clean(&half);
            gone.extend(half);
            if size() > max_kb {
                gone.extend(self.kept());
                let _ = std::fs::remove_dir_all(&self.store);
            }
        }
        gone
    }
}

fn private_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let _ = dir;
}

fn new_id() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{:013}-{}-{}", now_ms(), std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

fn id_ms(id: &str) -> u64 {
    id.split('-').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

// ---------------------------------------------------------------- files

enum On {
    Missing,
    File(std::fs::Metadata),
    Link,
    Dir,
    /// A device or socket, an unreadable entry, or a path that must not be used.
    Other,
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && !(cfg!(windows) && path.contains(['\\', ':']))
        && Path::new(path).components().all(|c| matches!(c, Component::Normal(n) if !n.eq_ignore_ascii_case(".git")))
}

/// Looks at `root/path` without following any symlink below `root`.
fn probe(root: &Path, path: &str, parents: &mut HashMap<PathBuf, bool>) -> On {
    if !safe_relative(path) {
        return On::Other;
    }
    let full = root.join(path);
    let rel_parents: Vec<&Path> = Path::new(path).ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()).collect();
    for dir in rel_parents.into_iter().rev() {
        // Below a symlink or a file there is nothing of ours.
        if !*parents.entry(dir.to_path_buf()).or_insert_with(|| std::fs::symlink_metadata(root.join(dir)).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())) {
            return On::Missing;
        }
    }
    match std::fs::symlink_metadata(&full) {
        Ok(m) if m.file_type().is_symlink() => On::Link,
        Ok(m) if m.is_file() => On::File(m),
        Ok(m) if m.is_dir() => On::Dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => On::Missing,
        _ => On::Other,
    }
}

fn look(root: &Path, path: &str) -> On {
    probe(root, path, &mut HashMap::new())
}

#[cfg(unix)]
fn is_exec(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o100 != 0
}

fn link_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    let target = std::fs::read_link(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Ok(target.into_os_string().into_vec())
    }
    #[cfg(not(unix))]
    {
        Ok(target.to_string_lossy().replace('\\', "/").into_bytes())
    }
}

/// Mode and exact bytes on disk, `None` when no file is there (a folder may be). `Err` for anything that cannot be read or replaced safely.
fn read_now(root: &Path, path: &str) -> Result<Option<(String, Vec<u8>)>, ()> {
    let full = root.join(path);
    match look(root, path) {
        On::Missing | On::Dir => Ok(None),
        On::Link => link_bytes(&full).map(|b| Some((LINK.to_string(), b))).map_err(|_| ()),
        On::File(meta) if meta.len() <= MAX_FILE => {
            #[cfg(unix)]
            let exec = is_exec(&meta);
            #[cfg(not(unix))]
            let exec = false;
            std::fs::read(&full).map(|b| Some((if exec { EXEC } else { "100644" }.to_string(), b))).map_err(|_| ())
        }
        _ => Err(()),
    }
}

fn same_mode(a: &str, b: &str) -> bool {
    a == b || (cfg!(windows) && a != LINK && b != LINK)
}

/// Streams blobs from the private store.
struct Blobs {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Blobs {
    fn open(place: &Place) -> Res<Blobs> {
        let mut child = place.cmd(&place.root, &["cat-file", "--batch"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|_| Why::NoGit)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err(Why::Failed) };
        Ok(Blobs { child, input: Some(input), output: BufReader::new(output) })
    }

    fn get(&mut self, oid: &str) -> Option<Vec<u8>> {
        if oid.is_empty() || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        writeln!(self.input.as_mut()?, "{oid}").ok()?;
        let mut head = String::new();
        self.output.read_line(&mut head).ok()?;
        let mut f = head.split_whitespace().skip(1);
        if f.next()? != "blob" {
            return None;
        }
        let size: usize = f.next()?.parse().ok()?;
        let mut data = vec![0; size + 1];
        self.output.read_exact(&mut data).ok()?;
        data.pop();
        Some(data)
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn matches(now: &Option<(String, Vec<u8>)>, want: &Option<Blob>, blobs: &mut Blobs) -> bool {
    match (now, want) {
        (None, None) => true,
        (Some((mode, data)), Some(b)) => same_mode(mode, &b.mode) && blobs.get(&b.oid).as_ref() == Some(data),
        _ => false,
    }
}

fn make_parents(root: &Path, path: &str) -> std::io::Result<()> {
    let mut dir = root.to_path_buf();
    let parent = Path::new(path).parent().unwrap_or(Path::new(""));
    for part in parent.components() {
        dir.push(part);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() && !m.file_type().is_symlink() => {}
            Ok(_) => return Err(std::io::ErrorKind::NotADirectory.into()),
            Err(_) => std::fs::create_dir(&dir)?,
        }
    }
    Ok(())
}

fn put(root: &Path, path: &str, mode: &str, data: &[u8]) -> std::io::Result<()> {
    if !safe_relative(path) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    make_parents(root, path)?;
    let full = root.join(path);
    if matches!(look(root, path), On::Other | On::Dir) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    // Written next to the target and renamed, so a failure never leaves half a file.
    let temp = full.with_file_name(format!(".vouy-undo-{}", new_id()));
    let done = (|| {
        if mode == LINK {
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(data), &temp)?;
            }
            #[cfg(windows)]
            {
                let target = PathBuf::from(String::from_utf8_lossy(data).replace('/', "\\"));
                let aim = full.parent().unwrap_or(root).join(&target);
                if aim.is_dir() { std::os::windows::fs::symlink_dir(&target, &temp)? } else { std::os::windows::fs::symlink_file(&target, &temp)? }
            }
        } else {
            std::fs::OpenOptions::new().write(true).create_new(true).open(&temp)?.write_all(data)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let old = match look(root, path) {
                    On::File(m) => m.permissions().mode() & 0o7777,
                    _ => std::fs::metadata(&temp)?.permissions().mode() & 0o7777,
                };
                let bits = if mode == EXEC { old | 0o100 | ((old & 0o044) >> 2) } else { old & !0o111 };
                std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(bits))?;
            }
        }
        std::fs::rename(&temp, &full)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    done
}

fn take_away(root: &Path, path: &str, since_ms: u64) -> std::io::Result<()> {
    let full = root.join(path);
    match look(root, path) {
        On::Missing => return Ok(()),
        On::File(_) | On::Link => {}
        _ => return Err(std::io::ErrorKind::InvalidInput.into()),
    }
    #[cfg(windows)]
    if full.is_dir() {
        std::fs::remove_dir(&full)?; // a directory symlink
    } else {
        std::fs::remove_file(&full)?;
    }
    #[cfg(not(windows))]
    std::fs::remove_file(&full)?;
    // Folders the turn made and that are empty now go too. Older ones stay.
    for dir in Path::new(path).ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()) {
        let dir = root.join(dir);
        let made = std::fs::metadata(&dir).and_then(|m| m.created()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
        if made.is_none_or(|m| m < since_ms) || std::fs::remove_dir(&dir).is_err() {
            break;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- undo and redo

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Stop and report if any file needs a decision.
    Ask,
    /// Leave those files alone.
    KeepThem,
    /// Replace them too. Their current content is saved for Redo.
    Replace,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Outcome {
    /// Nothing was written. `changed` differ from the recorded state, `shared` may be another task's.
    Ask { changed: Vec<String>, shared: Vec<String> },
    Done { record: Box<Record>, kept: usize, failed: Vec<String> },
    /// The saved content is gone. Nothing was written.
    Expired,
    Failed(Why),
}

/// Undoes the turn, or redoes it when it is already undone.
pub fn flip(base: &Path, sid: &str, record: &Record, mode: Mode) -> Outcome {
    let redo = record.undone.is_some();
    let steps: Vec<Step> = match &record.undone {
        Some(steps) => steps.clone(),
        None => record.changes.iter().map(|s| Step { path: s.path.clone(), from: s.to.clone(), to: s.from.clone() }).collect(),
    };
    let place = Place { root: record.root.clone(), cwd: record.root.clone(), store: record.store.clone(), git: false };
    // The project folder may have been replaced by a link since.
    if canonical(&place.root).as_ref() != Some(&place.root) {
        return Outcome::Failed(Why::Failed);
    }
    if !place.store.join("refs/vouy/turn").join(&record.id).is_dir() {
        return Outcome::Expired;
    }
    let mut blobs = match Blobs::open(&place) {
        Ok(b) => b,
        Err(why) => return Outcome::Failed(why),
    };
    let mut changed = vec![];
    for s in &steps {
        // Check everything that would be needed before writing anything.
        if s.to.as_ref().is_some_and(|b| blobs.get(&b.oid).is_none()) || s.from.as_ref().is_some_and(|b| blobs.get(&b.oid).is_none()) {
            return Outcome::Expired;
        }
        if !read_now(&place.root, &s.path).is_ok_and(|now| matches(&now, &s.from, &mut blobs)) {
            changed.push(s.path.clone());
        }
    }
    let shared: Vec<String> = if redo { vec![] } else { record.shared.iter().filter(|p| !changed.contains(p)).cloned().collect() };
    if mode == Mode::Ask && !(changed.is_empty() && shared.is_empty()) {
        return Outcome::Ask { changed, shared };
    }
    let hold: HashSet<&String> = if mode == Mode::KeepThem { changed.iter().chain(&shared).collect() } else { HashSet::new() };
    let (mut back, mut failed) = (vec![], vec![]);
    let kept = hold.len();
    // Removals first: a created `a/b` must go before the old file `a` can return.
    let mut order: Vec<&Step> = steps.iter().filter(|s| !hold.contains(&s.path)).collect();
    order.sort_by_key(|s| s.to.is_some());
    let since = id_ms(&record.id);
    for s in order {
        let mut go = || -> Option<Step> {
            let now = read_now(&place.root, &s.path).ok()?;
            let saved = if matches(&now, &s.from, &mut blobs) {
                s.from.clone()
            } else if mode != Mode::Replace {
                return None; // changed in the last moment
            } else if let Some((mode, data)) = now {
                let out = place.git(&place.root, &["hash-object", "-w", "--no-filters", "--stdin"], Some(data), Instant::now() + Duration::from_secs(30)).ok()?;
                let oid = String::from_utf8_lossy(&out).trim().to_string();
                place.pin(&format!("turn/{}/saved-{oid}", record.id), &oid).ok()?;
                Some(Blob { mode, oid })
            } else {
                None
            };
            match &s.to {
                None => take_away(&place.root, &s.path, since).ok()?,
                Some(b) => put(&place.root, &s.path, &b.mode, &blobs.get(&b.oid)?).ok()?,
            }
            Some(Step { path: s.path.clone(), from: s.to.clone(), to: saved })
        };
        match go() {
            Some(step) => back.push(step),
            None => failed.push(s.path.clone()),
        }
    }
    let mut record = record.clone();
    if !back.is_empty() {
        record.undone = (!redo).then_some(back);
        save(base, sid, &record);
    }
    Outcome::Done { record: Box::new(record), kept, failed }
}

// ---------------------------------------------------------------- records

static RECORDS: Mutex<()> = Mutex::new(());

fn record_path(base: &Path, sid: &str) -> Option<PathBuf> {
    let ok = !sid.is_empty() && sid.len() < 200 && sid.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    ok.then(|| base.join("turns").join(format!("{sid}.json")))
}

fn read_records(base: &Path, path: &Path) -> BTreeMap<usize, Record> {
    let v: Value = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.as_array().into_iter().flatten().filter_map(|r| Record::from_json(base, r)).map(|r| (r.ord, r)).collect()
}

fn write_records(path: &Path, records: &BTreeMap<usize, Record>) {
    if records.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    let Some(dir) = path.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    private_dir(dir);
    let temp = path.with_extension("tmp");
    let list: Value = records.values().map(Record::to_json).collect();
    if std::fs::write(&temp, list.to_string()).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

pub fn load(base: &Path, sid: &str) -> BTreeMap<usize, Record> {
    let _guard = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    let mut records = record_path(base, sid).map(|p| read_records(base, &p)).unwrap_or_default();
    records.retain(|_, r| r.changes.is_empty() || r.store.join("refs/vouy/turn").join(&r.id).is_dir());
    records
}

fn save(base: &Path, sid: &str, record: &Record) {
    let _guard = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = record_path(base, sid) else { return };
    let mut records = read_records(base, &path);
    records.insert(record.ord, record.clone());
    while records.len() > 200 {
        records.pop_first();
    }
    write_records(&path, &records);
}

// ---------------------------------------------------------------- telling the model

const NOTE_OPEN: &str = "<system-reminder>\nThe user changed files with Undo or Redo.";
const NOTE_CLOSE: &str = "\n</system-reminder>";

/// What the model must hear before its next turn: files whose state differs from what it was last told.
/// Always English, and never part of the visible message.
pub fn note<'a>(records: impl IntoIterator<Item = &'a Record>, cwd: &Path) -> Option<String> {
    use std::collections::BTreeSet;
    let (mut undone, mut redone) = (BTreeSet::new(), BTreeSet::new());
    for r in records {
        let now = r.undone_paths();
        let name = |p: &String| {
            let full = r.root.join(p);
            let text = slashes(full.strip_prefix(cwd).unwrap_or(&full));
            text.chars().map(|c| if c.is_control() || matches!(c, '<' | '>') { '?' } else { c }).collect::<String>()
        };
        undone.extend(now.iter().filter(|p| !r.told.contains(p)).map(name));
        redone.extend(r.told.iter().filter(|p| !now.contains(p)).map(name));
    }
    redone.retain(|p| !undone.contains(p));
    let list = |files: &BTreeSet<String>| {
        const SHOWN: usize = 20;
        let more = files.len().saturating_sub(SHOWN);
        let names = files.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
        if more > 0 { format!("{names}, and {more} more") } else { names }
    };
    let mut text = String::from(NOTE_OPEN);
    if !undone.is_empty() {
        text += &format!(" Your earlier changes to these files were undone, and they are back to their previous content: {}.", list(&undone));
    }
    if !redone.is_empty() {
        text += &format!(" Your earlier changes to these files were undone before and are now back in place: {}.", list(&redone));
    }
    (!undone.is_empty() || !redone.is_empty()).then(|| text + " Read them again before editing." + NOTE_CLOSE)
}

/// Removes the note from a replayed user message.
pub fn without_note(text: &str) -> &str {
    text.strip_prefix(NOTE_OPEN).and_then(|t| t.split_once(NOTE_CLOSE)).map_or(text, |(_, rest)| rest.trim_start_matches('\n'))
}

/// Remembers on disk what the model was told, by record id.
pub fn save_told(base: &Path, sid: &str, told: &[(String, Vec<String>)]) {
    let _guard = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = record_path(base, sid) else { return };
    let mut records = read_records(base, &path);
    for r in records.values_mut() {
        if let Some((_, paths)) = told.iter().find(|(id, _)| *id == r.id) {
            r.told.clone_from(paths);
        }
    }
    write_records(&path, &records);
}

/// Forgets a deleted task. Its saved files go with the next prune.
pub fn forget(base: &Path, sid: &str) {
    let _guard = RECORDS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = record_path(base, sid) else { return };
    for r in read_records(base, &path).values().filter(|r| !r.id.is_empty()) {
        let _ = std::fs::remove_dir_all(r.store.join("refs/vouy/turn").join(&r.id));
    }
    let _ = std::fs::remove_file(path);
}

/// Removes stores no project has used for a month.
fn sweep(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let old = std::fs::metadata(e.path().join("used")).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a.as_secs() > 30 * 24 * 3600));
        if old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

// ---------------------------------------------------------------- turns

/// State at the start of a turn.
pub struct Start {
    id: String,
    place: Place,
    snap: Snapshot,
}

/// What the app knows about a turn that just ended.
#[derive(Default)]
pub struct Turn {
    pub sid: String,
    pub ord: usize,
    pub prompt: String,
    /// Paths this turn's edit tools reported.
    pub edits: Vec<String>,
    pub overlapped: bool,
}

pub fn begin(base: &Path, cwd: &Path, deadline: Instant) -> Res<Start> {
    let place = Place::resolve(base, cwd)?;
    let snap = place.snapshot(deadline)?;
    let id = new_id();
    place.pin(&format!("open/{id}"), &snap.tree)?;
    Ok(Start { id, place, snap })
}

/// Releases a start that no turn will use.
pub fn discard(start: Start) {
    start.place.unpin(&format!("open/{}", start.id));
}

fn relative(root: &Path, cwd: &Path, path: &str) -> Option<String> {
    let full = cwd.join(path);
    // The file may be gone, so resolve the closest folder that still exists.
    let real = full.ancestors().skip(1).find_map(|d| canonical(d).map(|c| c.join(full.strip_prefix(d).unwrap_or(&full))))?;
    Some(slashes(real.strip_prefix(root).ok()?))
}

/// Compares the folder with the start of the turn. `None` when there is nothing to show.
pub fn finish(base: &Path, cwd: &Path, start: Res<Start>, turn: &Turn, deadline: Instant) -> Option<Record> {
    let mut record = Record { ord: turn.ord, prompt: turn.prompt.clone(), ..Default::default() };
    let made = start.and_then(|start| {
        let place = &start.place;
        let out = (|| {
            let after = place.snapshot(deadline)?;
            let mut steps = place.diff(&start.snap.tree, &after.tree, deadline)?;
            let before = &start.snap.uncovered;
            let existed = |path: &str| before.contains(path) || path.match_indices('/').any(|(i, _)| before.contains(&path[..=i]));
            steps.retain(|s| match (&s.from, &s.to) {
                // There before but not saved, for example an ignore rule changed. Undo must not delete it.
                (None, _) => !existed(&s.path),
                // Only left the snapshot, still on disk.
                (_, None) => matches!(look(&place.root, &s.path), On::Missing | On::Dir),
                _ => true,
            });
            if steps.len() > MAX_CHANGES {
                return Err(Why::TooLarge);
            }
            let on_disk = |p: &str| match look(&place.root, p) {
                On::File(m) => Some((m.len(), m.modified().ok())),
                _ => None,
            };
            let skipped = start.snap.large.iter().filter(|(p, seen)| on_disk(p) != Some(**seen)).count() + after.large.keys().filter(|p| !start.snap.large.contains_key(*p)).count();
            if !steps.is_empty() {
                place.pin(&format!("turn/{}/before", start.id), &start.snap.tree)?;
                place.pin(&format!("turn/{}/after", start.id), &after.tree)?;
            }
            Ok((steps, skipped))
        })();
        place.unpin(&format!("open/{}", start.id));
        out.map(|(steps, skipped)| (steps, skipped, start.id.clone(), start.place.clone()))
    });
    match made {
        Ok((steps, skipped, id, place)) => {
            if steps.is_empty() && skipped == 0 {
                return None;
            }
            if turn.overlapped {
                let own: HashSet<String> = turn.edits.iter().filter_map(|p| relative(&place.root, cwd, p)).collect();
                record.shared = steps.iter().map(|s| s.path.clone()).filter(|p| !own.contains(p)).collect();
            }
            (record.id, record.root, record.store, record.changes, record.skipped) = (id, place.root, place.store, steps, skipped);
        }
        Err(_) if turn.edits.is_empty() => return None,
        Err(why) => record.why = Some(why),
    }
    save(base, &turn.sid, &record);
    Some(record)
}

// ---------------------------------------------------------------- workers

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` after everything queued earlier for this folder.
pub fn queue(cwd: &Path, job: impl FnOnce() + Send + 'static) {
    static LANES: OnceLock<Mutex<HashMap<PathBuf, mpsc::Sender<Job>>>> = OnceLock::new();
    let lanes = LANES.get_or_init(|| {
        std::thread::spawn(|| sweep(&base()));
        Default::default()
    });
    let mut lanes = lanes.lock().unwrap_or_else(|e| e.into_inner());
    let lane = lanes.entry(cwd.to_path_buf()).or_insert_with(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for job in rx {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        });
        tx
    });
    let _ = lane.send(Box::new(job));
}

/// Fills the private index ahead of the first message, so sending does not wait for it.
pub fn warm(base: &Path, cwd: &Path) -> Res<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let place = Place::resolve(base, cwd)?;
    let _ = place.git(&place.root, &["update-index", "-q", "--refresh"], None, deadline);
    place.snapshot(deadline).map(|_| ())
}

/// Drops old checkpoints of the folder and returns their ids.
pub fn tidy(record: &Record) -> Vec<String> {
    if record.changes.is_empty() {
        return vec![];
    }
    Place { root: record.root.clone(), cwd: record.root.clone(), store: record.store.clone(), git: false }.prune(KEEP, STORE_KB)
}

#[cfg(test)]
#[path = "checkpoints_tests.rs"]
mod tests;
