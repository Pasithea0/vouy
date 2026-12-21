use super::*;

struct Lab {
    top: PathBuf,
    base: PathBuf,
    dir: PathBuf,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.top);
    }
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

impl Lab {
    fn plain() -> Lab {
        let top = canonical(&std::env::temp_dir()).unwrap().join(format!("vouy-cp-{}", new_id()));
        let dir = top.join("my projet é");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(top.join("base")).unwrap();
        Lab { base: top.join("base"), dir, top }
    }

    fn repo() -> Lab {
        let lab = Lab::plain();
        lab.git(&["init", "-q", "-b", "main"]);
        lab.git(&["config", "user.name", "t"]);
        lab.git(&["config", "user.email", "t@example.com"]);
        lab.git(&["config", "commit.gpgsign", "false"]);
        lab
    }

    fn git(&self, args: &[&str]) -> String {
        let out = git_cmd(&self.dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "x"]);
    }

    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let full = self.dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, data).unwrap();
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(path)).ok()
    }

    fn rm(&self, path: &str) {
        std::fs::remove_file(self.dir.join(path)).unwrap();
    }

    fn turn_with(&self, turn: Turn, work: impl FnOnce()) -> Option<Record> {
        let start = begin(&self.base, &self.dir, soon());
        work();
        finish(&self.base, &self.dir, start, &turn, soon())
    }

    fn turn(&self, ord: usize, work: impl FnOnce()) -> Record {
        self.turn_with(Turn { sid: "s1".into(), ord, ..Default::default() }, work).expect("the turn changed files")
    }

    fn flip(&self, r: &Record, mode: Mode) -> Outcome {
        flip(&self.base, "s1", r, mode)
    }

    fn done(&self, r: &Record, mode: Mode) -> Record {
        match self.flip(r, mode) {
            Outcome::Done { record, failed, .. } if failed.is_empty() => *record,
            other => panic!("{other:?}"),
        }
    }
}

fn paths(r: &Record) -> Vec<&str> {
    r.changes.iter().map(|s| s.path.as_str()).collect()
}

#[test]
fn undoes_and_redoes_every_kind_of_change() {
    let lab = Lab::repo();
    let bin: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    lab.write("a.txt", "one\n");
    lab.write("dir with space/naïve 日本.txt", "keep\n");
    lab.write("gone.txt", "gone\n");
    lab.write("old name.txt", "same\n");
    lab.write("img.bin", &bin);
    lab.commit();
    lab.write("untracked.txt", "mine\n");
    let r = lab.turn(0, || {
        lab.write("a.txt", "two\n");
        lab.write("dir with space/naïve 日本.txt", "changed\n");
        lab.rm("gone.txt");
        std::fs::rename(lab.dir.join("old name.txt"), lab.dir.join("new name.txt")).unwrap();
        lab.write("img.bin", b"\0\r\n\0");
        lab.write("untracked.txt", "agent\n");
        lab.write("fresh/deep/x.txt", "new\n");
    });
    assert_eq!(r.changes.len(), 8);
    let undone = lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"one\n");
    assert_eq!(lab.read("dir with space/naïve 日本.txt").unwrap(), b"keep\n");
    assert_eq!(lab.read("gone.txt").unwrap(), b"gone\n");
    assert_eq!(lab.read("old name.txt").unwrap(), b"same\n");
    assert_eq!(lab.read("new name.txt"), None);
    assert_eq!(lab.read("img.bin").unwrap(), bin);
    assert_eq!(lab.read("untracked.txt").unwrap(), b"mine\n");
    assert_eq!(lab.read("fresh/deep/x.txt"), None);
    #[cfg(target_os = "macos")]
    assert!(!lab.dir.join("fresh").exists(), "folders the turn made are gone");
    // Survives a restart.
    assert_eq!(load(&lab.base, "s1")[&0], undone);
    let redone = lab.done(&undone, Mode::Ask);
    assert_eq!(redone.undone, None);
    assert_eq!(lab.read("a.txt").unwrap(), b"two\n");
    assert_eq!(lab.read("gone.txt"), None);
    assert_eq!(lab.read("new name.txt").unwrap(), b"same\n");
    assert_eq!(lab.read("img.bin").unwrap(), b"\0\r\n\0");
    assert_eq!(lab.read("fresh/deep/x.txt").unwrap(), b"new\n");
    lab.done(&redone, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"one\n");
}

#[test]
fn restores_exact_bytes_despite_line_ending_and_filter_settings() {
    let lab = Lab::repo();
    lab.git(&["config", "core.autocrlf", "true"]);
    lab.git(&["config", "filter.up.clean", "tr a-z A-Z"]);
    lab.git(&["config", "filter.up.smudge", "tr A-Z a-z"]);
    lab.write(".gitattributes", "*.txt text=auto eol=lf\n*.up filter=up\n*.id ident\n");
    lab.write("sub/.gitattributes", "*.txt text\n");
    lab.write("crlf.txt", "a\r\nb\r\n");
    lab.write("sub/mixed.txt", "a\r\nb\nc\r\n");
    lab.write("f.up", "Mixed Case\n");
    lab.write("v.id", "$Id: not touched $\n");
    lab.commit();
    let r = lab.turn(0, || {
        for f in ["crlf.txt", "sub/mixed.txt", "f.up", "v.id"] {
            lab.write(f, "agent\r\n");
        }
    });
    assert_eq!(r.changes.len(), 4);
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("crlf.txt").unwrap(), b"a\r\nb\r\n");
    assert_eq!(lab.read("sub/mixed.txt").unwrap(), b"a\r\nb\nc\r\n");
    assert_eq!(lab.read("f.up").unwrap(), b"Mixed Case\n");
    assert_eq!(lab.read("v.id").unwrap(), b"$Id: not touched $\n");
}

#[test]
fn a_line_ending_only_change_is_seen() {
    let lab = Lab::repo();
    lab.git(&["config", "core.autocrlf", "input"]);
    lab.write("a.txt", "a\r\nb\r\n");
    lab.commit();
    let r = lab.turn(0, || lab.write("a.txt", "a\nb\n"));
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"a\r\nb\r\n");
}

#[test]
fn asks_before_replacing_what_the_user_changed_later() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    lab.write("b.txt", "one\n");
    lab.commit();
    let r = lab.turn(0, || {
        lab.write("a.txt", "agent\n");
        lab.write("b.txt", "agent\n");
    });
    lab.write("a.txt", "user\n");
    assert_eq!(lab.flip(&r, Mode::Ask), Outcome::Ask { changed: vec!["a.txt".into()], shared: vec![] });
    assert_eq!(lab.read("b.txt").unwrap(), b"agent\n", "asking writes nothing");
    let Outcome::Done { record, kept, .. } = lab.flip(&r, Mode::KeepThem) else { panic!() };
    assert_eq!(kept, 1);
    assert_eq!(lab.read("a.txt").unwrap(), b"user\n");
    assert_eq!(lab.read("b.txt").unwrap(), b"one\n");
    let r = lab.done(&record, Mode::Ask);
    // Replacing keeps the user's version for Redo.
    let undone = lab.done(&r, Mode::Replace);
    assert_eq!(lab.read("a.txt").unwrap(), b"one\n");
    lab.done(&undone, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"user\n");
    // A file the user deleted since is also a change.
    lab.rm("b.txt");
    assert!(matches!(lab.flip(&r, Mode::Ask), Outcome::Ask { changed, .. } if changed == ["a.txt", "b.txt"]));
}

#[test]
fn leaves_the_users_repository_alone() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    lab.write("s.txt", "one\n");
    lab.commit();
    lab.write("s.txt", "stashed\n");
    lab.git(&["stash", "-q"]);
    lab.write("s.txt", "staged\n");
    lab.git(&["add", "s.txt"]);
    lab.write("s.txt", "staged then edited\n");
    let hook = lab.dir.join(".git/hooks/post-index-change");
    lab.write(".git/hooks/post-index-change", "#!/bin/sh\ntouch hooked\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _ = hook;
    let state = || (lab.read(".git/index"), lab.read(".git/HEAD"), lab.git(&["for-each-ref"]), lab.git(&["count-objects", "-v"]), lab.git(&["stash", "list"]));
    let before = state();
    let r = lab.turn(0, || {
        lab.write("s.txt", "agent\n");
        lab.write("a.txt", "agent\n");
    });
    lab.done(&r, Mode::Ask);
    assert!(state() == before);
    assert!(!lab.dir.join("hooked").exists());
    assert_eq!(lab.read("s.txt").unwrap(), b"staged then edited\n");
    assert_eq!(lab.git(&["show", ":s.txt"]), "staged\n");
}

#[test]
fn works_without_git_and_reports_no_change() {
    let lab = Lab::plain();
    lab.write("notes.md", "a\r\n");
    lab.write(".env", "KEY=1\n");
    let r = lab.turn(0, || {
        lab.write("notes.md", "b\n");
        lab.write("new.md", "n\n");
        lab.write(".env", "KEY=2\n");
        lab.write("node_modules/x/i.js", "x\n");
    });
    assert_eq!(paths(&r), ["new.md", "notes.md"]);
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("notes.md").unwrap(), b"a\r\n");
    assert_eq!(lab.read("new.md"), None);
    assert_eq!(lab.read(".env").unwrap(), b"KEY=2\n");
    assert!(!lab.dir.join(".git").exists());
    assert_eq!(lab.turn_with(Turn { sid: "s1".into(), ord: 1, ..Default::default() }, || {}), None);
}

#[test]
fn never_deletes_files_that_were_there_but_not_saved() {
    let lab = Lab::repo();
    lab.write(".gitignore", "secret.txt\nbuild/\n");
    lab.write("inner/f.txt", "inner\n");
    git_cmd(&lab.dir.join("inner")).args(["init", "-q"]).output().unwrap();
    lab.write("secret.txt", "s\n");
    lab.write("build/out.txt", "o\n");
    lab.write("tracked.txt", "t\n");
    lab.write("big.bin", vec![1u8; MAX_FILE as usize + 1]);
    let r = lab.turn(0, || {
        lab.write(".gitignore", "tracked.txt\n");
        std::fs::remove_dir_all(lab.dir.join("inner/.git")).unwrap();
        lab.write("big.bin", "small now\n");
    });
    assert_eq!(paths(&r), [".gitignore"]);
    lab.done(&r, Mode::Ask);
    for f in ["secret.txt", "build/out.txt", "tracked.txt", "inner/f.txt", "big.bin"] {
        assert!(lab.read(f).is_some(), "{f}");
    }
}

#[test]
fn counts_large_files_it_could_not_save() {
    let lab = Lab::repo();
    lab.write("big.bin", vec![1u8; MAX_FILE as usize + 1]);
    let r = lab.turn(0, || lab.write("big.bin", vec![2u8; MAX_FILE as usize + 2]));
    assert_eq!((r.changes.len(), r.skipped), (0, 1));
}

#[cfg(unix)]
#[test]
fn does_not_follow_symlinks_out_of_the_project() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let lab = Lab::repo();
    let out = lab.top.join("outside");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("f.txt"), "outside\n").unwrap();
    std::fs::write(out.join("x.txt"), "outside\n").unwrap();
    lab.write("sub/f.txt", "inside\n");
    lab.write("swap", "file\n");
    lab.write("run.sh", "#!/bin/sh\n");
    std::fs::set_permissions(lab.dir.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&out, lab.dir.join("link")).unwrap();
    lab.commit();
    let r = lab.turn(0, || {
        std::fs::remove_dir_all(lab.dir.join("sub")).unwrap();
        symlink(&out, lab.dir.join("sub")).unwrap();
        lab.rm("link");
        lab.write("link", "plain\n");
        lab.rm("swap");
        lab.write("swap/inner.txt", "x\n");
        std::fs::set_permissions(lab.dir.join("run.sh"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(out.join("f.txt"), "agent outside\n").unwrap();
    });
    let undone = lab.done(&r, Mode::Ask);
    assert!(!std::fs::symlink_metadata(lab.dir.join("sub")).unwrap().is_symlink());
    assert_eq!(lab.read("sub/f.txt").unwrap(), b"inside\n");
    assert_eq!(std::fs::read_link(lab.dir.join("link")).unwrap(), out);
    assert_eq!(lab.read("swap").unwrap(), b"file\n");
    assert!(is_exec(&std::fs::metadata(lab.dir.join("run.sh")).unwrap()));
    assert_eq!(std::fs::read(out.join("f.txt")).unwrap(), b"agent outside\n", "outside is never written");
    let r = lab.done(&undone, Mode::Ask);
    assert_eq!(lab.read("swap/inner.txt").unwrap(), b"x\n");
    // The user points a folder elsewhere after the turn: nothing goes through it.
    lab.write("sub2/x.txt", "one\n");
    let r2 = lab.turn(1, || lab.write("sub2/x.txt", "two\n"));
    std::fs::remove_dir_all(lab.dir.join("sub2")).unwrap();
    symlink(&out, lab.dir.join("sub2")).unwrap();
    assert!(matches!(lab.flip(&r2, Mode::Ask), Outcome::Ask { .. }));
    assert!(matches!(lab.flip(&r2, Mode::Replace), Outcome::Done { failed, .. } if failed == ["sub2/x.txt"]));
    assert_eq!(std::fs::read(out.join("x.txt")).unwrap(), b"outside\n");
    // A tampered record cannot leave the project either.
    let mut evil = r;
    evil.undone = None;
    for path in ["../outside/x.txt", "/etc/hosts", ".git/config", "a/../../x"] {
        evil.changes = vec![Step { path: path.into(), from: None, to: evil.changes.iter().find_map(|s| s.to.clone().or(s.from.clone())) }];
        assert!(!matches!(lab.flip(&evil, Mode::Replace), Outcome::Done { failed, .. } if failed.is_empty()), "{path}");
    }
}

#[test]
fn overlapping_tasks_only_undo_their_own_files_unless_told() {
    let lab = Lab::repo();
    lab.write("mine.txt", "1\n");
    lab.write("theirs.txt", "1\n");
    lab.commit();
    let turn = Turn { sid: "s1".into(), ord: 0, overlapped: true, edits: vec![lab.dir.join("mine.txt").to_string_lossy().to_string()], ..Default::default() };
    let r = lab
        .turn_with(turn, || {
            lab.write("mine.txt", "2\n");
            lab.write("theirs.txt", "2\n");
        })
        .unwrap();
    assert_eq!(lab.flip(&r, Mode::Ask), Outcome::Ask { changed: vec![], shared: vec!["theirs.txt".into()] });
    lab.done(&r, Mode::KeepThem);
    assert_eq!(lab.read("mine.txt").unwrap(), b"1\n");
    assert_eq!(lab.read("theirs.txt").unwrap(), b"2\n");
}

#[test]
fn a_subfolder_uses_the_parent_ignore_rules_and_stays_inside() {
    let mut lab = Lab::repo();
    lab.write(".gitignore", "*.log\n/scratch/\n");
    lab.write("pkg/a.txt", "1\n");
    lab.write("other.txt", "1\n");
    lab.write("scratch/s.txt", "1\n");
    lab.commit();
    let top = lab.dir.clone();
    lab.dir = top.join("pkg");
    let r = lab.turn(0, || {
        lab.write("a.txt", "2\n");
        lab.write("x.log", "log\n");
        std::fs::write(top.join("other.txt"), "2\n").unwrap();
    });
    assert_eq!(paths(&r), ["pkg/a.txt"]);
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"1\n");
    // A folder the repository ignores still gets checkpoints of its own.
    lab.dir = top.join("scratch");
    let r = lab.turn(1, || lab.write("s.txt", "2\n"));
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("s.txt").unwrap(), b"1\n");
    lab.dir = top;
}

#[test]
fn undoes_older_turns_in_order() {
    let lab = Lab::repo();
    lab.write("a.txt", "0\n");
    let r0 = lab.turn(0, || lab.write("a.txt", "1\n"));
    let r1 = lab.turn(1, || lab.write("a.txt", "2\n"));
    assert!(matches!(lab.flip(&r0, Mode::Ask), Outcome::Ask { .. }));
    lab.done(&r1, Mode::Ask);
    lab.done(&r0, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"0\n");
}

#[test]
fn refuses_when_saved_content_is_gone_and_prunes() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    let records: Vec<Record> = (0..14).map(|i| lab.turn(i, || lab.write("a.txt", format!("{i}\n")))).collect();
    let place = Place::resolve(&lab.base, &lab.dir).unwrap();
    let gone = place.prune(2, STORE_KB);
    assert_eq!(gone.len(), 12);
    assert_eq!(lab.flip(&records[0], Mode::Ask), Outcome::Expired);
    assert_eq!(load(&lab.base, "s1").keys().copied().collect::<Vec<_>>(), [12, 13]);
    lab.done(&records[13], Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"12\n");
    forget(&lab.base, "s1");
    assert!(load(&lab.base, "s1").is_empty() && place.kept().is_empty());
}

#[test]
fn refuses_home_and_respects_the_deadline() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    assert_eq!(Place::resolve(&lab.base, &dirs::home_dir().unwrap()).err(), Some(Why::Home));
    assert_eq!(Place::resolve(&lab.base, Path::new("/")).err(), Some(Why::Home));
    let turn = |edits: Vec<String>| Turn { sid: "s1".into(), edits, ..Default::default() };
    let late = || begin(&lab.base, &lab.dir, Instant::now());
    assert!(matches!(late(), Err(Why::Slow)));
    assert_eq!(finish(&lab.base, &lab.dir, late(), &turn(vec![]), soon()), None);
    assert_eq!(finish(&lab.base, &lab.dir, late(), &turn(vec!["a.txt".into()]), soon()).unwrap().why, Some(Why::Slow));
    // A slow start leaves nothing behind that blocks the next turn.
    let r = lab.turn(1, || lab.write("a.txt", "two\n"));
    lab.done(&r, Mode::Ask);
}

#[test]
fn a_pile_of_media_does_not_cost_the_project_its_checkpoints() {
    let lab = Lab::plain();
    lab.write("a.txt", "one\n");
    for i in 0..12 {
        lab.write(&format!("v{i}.bin"), vec![i as u8; 19 << 20]);
    }
    let r = lab.turn(0, || {
        lab.write("a.txt", "two\n");
        lab.write("v3.bin", "gone\n");
    });
    assert_eq!((paths(&r), r.skipped), (vec!["a.txt"], 1));
    lab.done(&r, Mode::Ask);
    assert_eq!(lab.read("a.txt").unwrap(), b"one\n");
    assert_eq!(lab.read("v3.bin").unwrap(), b"gone\n");
}

/// Marks the note as delivered, the way the app does after the model answered.
fn tell(lab: &Lab, r: &mut Record) {
    r.told = r.undone_paths();
    save_told(&lab.base, "s1", &[(r.id.clone(), r.told.clone())]);
}

#[test]
fn the_next_message_says_what_was_undone_once() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    let r = lab.turn(0, || {
        lab.write("a.txt", "two\n");
        lab.write("sub/b.txt", "new\n");
    });
    assert_eq!(note([&r], &lab.dir), None);
    let mut undone = lab.done(&r, Mode::Ask);
    let text = note([&undone], &lab.dir).unwrap();
    assert!(text.contains("undone, and they are back to their previous content: a.txt, sub/b.txt. Read them again"), "{text}");
    tell(&lab, &mut undone);
    assert_eq!(note([&undone], &lab.dir), None, "only once");
    // The model knows about the undo, so a later redo is news too.
    let mut redone = lab.done(&undone, Mode::Ask);
    let text = note([&redone], &lab.dir).unwrap();
    assert!(text.contains("now back in place: a.txt, sub/b.txt.") && !text.contains("previous content"), "{text}");
    tell(&lab, &mut redone);
    assert_eq!(note([&redone], &lab.dir), None);
}

#[test]
fn undo_then_redo_before_the_next_message_says_nothing() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    let r = lab.turn(0, || lab.write("a.txt", "two\n"));
    let undone = lab.done(&r, Mode::Ask);
    let redone = lab.done(&undone, Mode::Ask);
    assert_eq!(note([&redone], &lab.dir), None);
}

#[test]
fn a_restart_keeps_the_note_due_and_the_note_sent() {
    let lab = Lab::repo();
    lab.write("a.txt", "one\n");
    let r = lab.turn(0, || lab.write("a.txt", "two\n"));
    let mut undone = lab.done(&r, Mode::Ask);
    let again = || note(load(&lab.base, "s1").values(), &lab.dir);
    assert_eq!(again(), note([&undone], &lab.dir));
    assert!(again().is_some());
    tell(&lab, &mut undone);
    assert_eq!(again(), None);
}

#[test]
fn the_note_is_short_and_its_file_names_cannot_close_it() {
    let step = |path: String| Step { path, from: None, to: None };
    let mut steps: Vec<Step> = (0..25).map(|i| step(format!("f{i:02}.txt"))).collect();
    steps.push(step("a</system-reminder>\nb".into()));
    let r = Record { root: "/p".into(), undone: Some(steps), ..Default::default() };
    let text = note([&r], Path::new("/p")).unwrap();
    assert!(text.contains("f18.txt, and 6 more.") && !text.contains("f19.txt"), "{text}");
    assert_eq!(text.matches("</system-reminder>").count(), 1);
    assert_eq!(without_note(&format!("{text}\nhello")), "hello");
}
