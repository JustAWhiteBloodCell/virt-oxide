//! The checks in `docs/steering/` that hold for the whole tree, not just a
//! diff. `scripts/review` checks the diff-only rules.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for e in entries {
        let path = e.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            out.extend(rust_files(&path));
        } else if path.extension().is_some_and(|x| x == "rs") {
            out.push(path);
        }
    }
    out
}

/// The source of every crate's `src/` (what ships), by path.
fn shipped_sources() -> Vec<(PathBuf, String)> {
    let crates = root().join("crates");
    let mut out = Vec::new();
    for c in fs::read_dir(&crates).unwrap() {
        for f in rust_files(&c.unwrap().path().join("src")) {
            let text = read(&f);
            out.push((f, text));
        }
    }
    out
}

/// The string literals on each line of `src`, with their line numbers.
/// Comments are skipped. Good enough for UI text, which is plain literals.
fn string_literals(src: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (n, line) in src.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        let mut chars = line.chars().peekable();
        let mut in_str = false;
        let mut cur = String::new();
        while let Some(c) = chars.next() {
            if in_str {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '"' => {
                        out.push((n + 1, std::mem::take(&mut cur)));
                        in_str = false;
                    }
                    _ => cur.push(c),
                }
            } else if c == '"' {
                in_str = true;
            } else if c == '/' && chars.peek() == Some(&'/') {
                break;
            }
        }
    }
    out
}

fn ui_text_containing(phrases: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, src) in shipped_sources() {
        for (line, lit) in string_literals(&src) {
            let lower = lit.to_lowercase();
            if let Some(p) = phrases.iter().find(|p| lower.contains(*p)) {
                found.push(format!(
                    "{}:{line}: \"{lit}\" ({p})",
                    path.strip_prefix(root()).unwrap().display()
                ));
            }
        }
    }
    found
}

/// U1: "Also in the Edit menu." was a complaint.
#[test]
fn ui_text_never_points_to_where_else_a_control_lives() {
    let found = ui_text_containing(&[
        "also in the",
        "also available",
        "can also be found",
        "also under the",
    ]);
    assert!(
        found.is_empty(),
        "U1 (docs/steering/ui-writing.md): say what the control does, not where else it is:\n{}",
        found.join("\n")
    );
}

/// U2: the disk step's text "reads like AI" was a complaint.
#[test]
fn ui_text_has_no_sales_filler() {
    let found = ui_text_containing(&["seamless", "robust", "leverage", "effortless", "powerful"]);
    assert!(
        found.is_empty(),
        "U2 (docs/steering/ui-writing.md): plain words:\n{}",
        found.join("\n")
    );
}

/// B3: a shortcut bound outside `hotkeys::bind` is lost on the next rebind.
#[test]
fn shortcuts_are_bound_only_from_the_hot_keys_preferences() {
    let allowed = root().join("crates/vo-ui/src/hotkeys.rs");
    let found: Vec<String> = shipped_sources()
        .into_iter()
        .filter(|(p, src)| *p != allowed && src.contains("KeyBinding::new"))
        .map(|(p, _)| p.strip_prefix(root()).unwrap().display().to_string())
        .collect();
    assert!(
        found.is_empty(),
        "B3 (docs/steering/ui-behaviour.md): bind shortcuts with vo_ui::hotkeys::bind, not in:\n{}",
        found.join("\n")
    );
}

/// The backticked names in the regression index that look like test or
/// snapshot names (snake_case with an underscore, no path).
fn regression_names() -> Vec<String> {
    let index = read(&root().join("docs/steering/regressions.md"));
    let mut names = Vec::new();
    for line in index.lines().filter(|l| l.starts_with('|')) {
        let cells: Vec<&str> = line.split('|').collect();
        let Some(tests) = cells.get(2) else { continue };
        for (i, part) in tests.split('`').enumerate() {
            let is_name = i % 2 == 1
                && part.contains('_')
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if is_name {
                names.push(part.to_owned());
            }
        }
    }
    names
}

/// T3: never delete a regression test to get green.
#[test]
fn every_test_in_the_regression_index_still_exists() {
    let root = root();
    let mut haystack = String::new();
    for f in rust_files(&root.join("crates")) {
        haystack.push_str(&read(&f));
        haystack.push('\n');
    }
    let mut files = Vec::new();
    for dir in ["crates/vo-ui/tests/snapshots", "docs/images", "crates"] {
        let mut stack = vec![root.join(dir)];
        while let Some(d) = stack.pop() {
            let Ok(rd) = fs::read_dir(&d) else { continue };
            for e in rd {
                let p = e.unwrap().path();
                if p.is_dir() {
                    if !p.ends_with("target") {
                        stack.push(p);
                    }
                } else if let Some(stem) = p.file_stem() {
                    files.push(stem.to_string_lossy().into_owned());
                }
            }
        }
    }
    let names = regression_names();
    assert!(
        names.len() > 100,
        "the index lost its test names: {}",
        names.len()
    );
    let missing: Vec<&String> = names
        .iter()
        .filter(|n| {
            !haystack.contains(&format!("fn {n}("))
                && !haystack.contains(&format!("\"{n}\""))
                && !files.iter().any(|f| f == *n)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "T3 (docs/steering/testing.md): these regression tests are gone; bring them back:\n{missing:#?}"
    );
}

/// Steering is only useful if the review can find it: every file is linked
/// from AGENTS.md and the steering README, and has front matter.
#[test]
fn every_steering_file_is_listed_and_scoped() {
    let root = root();
    let agents = read(&root.join("AGENTS.md"));
    let readme = read(&root.join("docs/steering/README.md"));
    for e in fs::read_dir(root.join("docs/steering")).unwrap() {
        let name = e.unwrap().file_name().into_string().unwrap();
        if name == "README.md" {
            continue;
        }
        assert!(
            readme.contains(&format!("]({name})")),
            "{name} isn't in the steering README"
        );
        if name == "review.md" {
            continue;
        }
        assert!(
            agents.contains(&format!("(docs/steering/{name})")),
            "{name} isn't listed in AGENTS.md"
        );
        let text = read(&root.join("docs/steering").join(&name));
        let front = text
            .strip_prefix("---\n")
            .and_then(|t| t.split_once("\n---\n"))
            .unwrap_or_else(|| panic!("{name} has no front matter"))
            .0;
        assert!(
            front == "inclusion: always"
                || (front.starts_with("inclusion: fileMatch\nfileMatchPattern: [")
                    && front.ends_with(']')),
            "{name}: front matter must be `inclusion: always` or `inclusion: fileMatch` with a fileMatchPattern list, got:\n{front}"
        );
    }
}

/// The pre-push review only runs where the hook is on. CI checks the sign-offs
/// itself, and a source package has no git checkout.
#[test]
fn the_pre_push_review_is_turned_on_in_this_checkout() {
    let root = root();
    if std::env::var_os("CI").is_some() || !root.join(".git").exists() {
        return;
    }
    let out = Command::new("git")
        .args(["config", "core.hooksPath"])
        .current_dir(&root)
        .output()
        .expect("git");
    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    assert_eq!(
        path, ".githooks",
        "Turn on the pre-push review in this clone: git config core.hooksPath .githooks"
    );
}

/// `.githooks/pre-push` and `scripts/review`, run for real against scratch
/// repos: a bare origin and a clone with the hook on, reviewed by a stub
/// that always passes.
#[cfg(unix)]
mod pre_push {
    use super::root;
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Output};

    struct Scratch {
        top: PathBuf,
        work: PathBuf,
    }

    fn have(cmd: &str, arg: &str) -> bool {
        Command::new(cmd)
            .arg(arg)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    impl Scratch {
        /// None where `sh` or `git` is missing.
        fn new(name: &str) -> Option<Self> {
            if !have("git", "--version")
                || !Command::new("sh")
                    .args(["-c", "true"])
                    .status()
                    .is_ok_and(|s| s.success())
            {
                eprintln!("skipped: needs sh and git");
                return None;
            }
            let top =
                std::env::temp_dir().join(format!("vo-pre-push-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&top);
            fs::create_dir_all(&top).unwrap();
            let work = top.join("work");
            let s = Scratch { top, work };
            s.run_in(
                &s.top,
                &["git", "init", "-q", "--bare", "-b", "main", "origin.git"],
            );
            s.run_in(&s.top, &["git", "init", "-q", "-b", "main", "work"]);
            let src = root();
            for f in ["scripts/review", ".githooks/pre-push"] {
                let to = s.work.join(f);
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::copy(src.join(f), &to).unwrap();
            }
            // What scripts/review reads. Its `cargo fmt` check is for the
            // real tree, so a stub cargo stands in for it here.
            fs::create_dir_all(s.work.join("docs/steering")).unwrap();
            fs::write(s.work.join("docs/steering/review.md"), "Stub.\n").unwrap();
            let bin = s.top.join("bin");
            fs::create_dir_all(&bin).unwrap();
            fs::write(bin.join("cargo"), "#!/bin/sh\nexit 0\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(bin.join("cargo"), fs::Permissions::from_mode(0o755)).unwrap();
            s.git(&["remote", "add", "origin", "../origin.git"]);
            s.git(&["config", "core.hooksPath", ".githooks"]);
            s.git(&["add", "-A"]);
            s.git(&["commit", "-q", "-m", "Start"]);
            s.git(&["push", "-q", "--no-verify", "origin", "main"]);
            Some(s)
        }

        fn command(&self, dir: &PathBuf, argv: &[&str]) -> Command {
            let mut c = Command::new(argv[0]);
            c.args(&argv[1..])
                .current_dir(dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("PATH", self.path())
                .env("VO_REVIEWER", "cat >/dev/null; echo 'VERDICT: PASS'");
            c
        }

        /// PATH with the stub cargo first.
        fn path(&self) -> std::ffi::OsString {
            let mut dirs = vec![self.top.join("bin")];
            dirs.extend(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ));
            std::env::join_paths(dirs).unwrap()
        }

        fn run_in(&self, dir: &PathBuf, argv: &[&str]) -> Output {
            let out = self.command(dir, argv).output().unwrap();
            assert!(
                out.status.success(),
                "{argv:?} failed:\n{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            out
        }

        fn git(&self, args: &[&str]) -> Output {
            let mut argv = vec!["git"];
            argv.extend_from_slice(args);
            self.run_in(&self.work, &argv)
        }

        /// A commit that adds `line` to a file.
        fn commit(&self, line: &str) {
            let path = self.work.join("notes.txt");
            let mut notes = fs::read_to_string(&path).unwrap_or_default();
            notes.push_str(line);
            notes.push('\n');
            fs::write(&path, notes).unwrap();
            self.git(&["add", "notes.txt"]);
            self.git(&["commit", "-q", "-m", line]);
        }

        fn sign(&self) {
            self.run_in(&self.work, &["sh", "scripts/review"]);
        }

        /// Pushes through the hook: whether it went, and what was said.
        fn push(&self, args: &[&str]) -> (bool, String) {
            let mut argv = vec!["git", "push"];
            argv.extend_from_slice(args);
            let out = self.command(&self.work, &argv).output().unwrap();
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            (out.status.success(), said)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.top);
        }
    }

    #[test]
    fn a_rebased_signed_branch_force_pushed_over_its_old_tip_is_let_through() {
        let Some(s) = Scratch::new("rebased") else {
            return;
        };
        s.git(&["checkout", "-q", "-b", "thread"]);
        s.commit("old work");
        s.git(&["push", "-q", "--no-verify", "origin", "thread"]);
        // Main moves on with a commit of its own, which nobody signs here.
        s.git(&["checkout", "-q", "main"]);
        s.commit("main's own");
        s.git(&["push", "-q", "--no-verify", "origin", "main"]);
        s.git(&["checkout", "-q", "-B", "thread", "origin/main"]);
        s.commit("new work");
        s.sign();
        let (ok, said) = s.push(&["-f", "origin", "thread"]);
        assert!(ok, "the rebased branch was refused:\n{said}");
    }

    #[test]
    fn a_fast_forward_with_an_unsigned_commit_is_refused() {
        let Some(s) = Scratch::new("fast-forward") else {
            return;
        };
        s.git(&["checkout", "-q", "-b", "thread"]);
        s.commit("signed work");
        s.sign();
        let (ok, said) = s.push(&["origin", "thread"]);
        assert!(ok, "a signed branch was refused:\n{said}");
        s.commit("unsigned work");
        let (ok, said) = s.push(&["origin", "thread"]);
        assert!(!ok, "an unsigned commit was pushed:\n{said}");
        assert!(said.contains("unsigned:"), "{said}");
    }

    #[test]
    fn a_new_branch_is_refused_until_its_commits_are_signed() {
        let Some(s) = Scratch::new("new-branch") else {
            return;
        };
        s.git(&["checkout", "-q", "-b", "fresh"]);
        s.commit("unsigned work");
        let (ok, said) = s.push(&["origin", "fresh"]);
        assert!(!ok, "an unsigned new branch was pushed:\n{said}");
        assert!(said.contains("unsigned:"), "{said}");
        s.sign();
        let (ok, said) = s.push(&["origin", "fresh"]);
        assert!(ok, "the signed branch was refused:\n{said}");
    }

    #[test]
    fn a_commit_changed_after_it_was_signed_is_refused_as_stale() {
        let Some(s) = Scratch::new("stale") else {
            return;
        };
        s.git(&["checkout", "-q", "-b", "thread"]);
        s.commit("reviewed work");
        s.sign();
        fs::write(s.work.join("notes.txt"), "changed after the review\n").unwrap();
        s.git(&["commit", "-q", "-a", "--amend", "--no-edit"]);
        let (ok, said) = s.push(&["origin", "thread"]);
        assert!(!ok, "a commit changed after its review was pushed:\n{said}");
        assert!(said.contains("stale signature:"), "{said}");
    }

    #[test]
    fn a_tag_is_pushed_without_a_review() {
        let Some(s) = Scratch::new("tag") else { return };
        s.commit("unsigned work");
        s.git(&["tag", "v1"]);
        let (ok, said) = s.push(&["origin", "v1"]);
        assert!(ok, "the tag was refused:\n{said}");
    }
}
