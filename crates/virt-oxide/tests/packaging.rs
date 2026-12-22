//! The files in `packaging/` agree with each other and with the app.

use std::fs;
use std::path::PathBuf;

const ID: &str = "io.github.justawhitebloodcell.VirtOxide";

fn packaging(file: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging")
        .join(file);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn the_window_desktop_file_icon_and_metainfo_share_one_id() {
    // Every window (the main one and pop-outs) uses vo_ui::APP_ID.
    assert_eq!(vo_ui::APP_ID, ID);
    let desktop = packaging(&format!("{ID}.desktop"));
    assert!(desktop.contains(&format!("\nIcon={ID}\n")));
    assert!(desktop.contains(&format!("\nStartupWMClass={ID}\n")));
    assert!(desktop.contains("\nExec=virt-oxide\n"));
    let meta = packaging(&format!("{ID}.metainfo.xml"));
    assert!(meta.contains(&format!("<id>{ID}</id>")));
    assert!(meta.contains(&format!(
        "<launchable type=\"desktop-id\">{ID}.desktop</launchable>"
    )));
    assert!(packaging(&format!("{ID}.svg")).starts_with("<svg"));
}

#[test]
fn the_rpm_is_the_crate_version_and_ships_every_file() {
    let spec = packaging("rpm/virt-oxide.spec");
    let version = spec
        .lines()
        .find_map(|l| l.strip_prefix("Version:"))
        .expect("a Version line")
        .trim();
    assert_eq!(version, env!("CARGO_PKG_VERSION_MAJOR"));
    let meta = packaging(&format!("{ID}.metainfo.xml"));
    assert!(
        meta.contains(&format!("<release version=\"{version}\"")),
        "metainfo lists this release"
    );
    assert!(spec.contains(&format!("%global app_id {ID}\n")));
    for f in ["desktop", "metainfo.xml", "svg"] {
        let installed = format!("packaging/%{{app_id}}.{f}");
        assert!(spec.contains(&installed), "spec installs {installed}");
    }
}

/// rpmbuild refuses files that are installed but not listed: the tray's
/// symbolic icon once stopped the RPM building.
#[test]
fn every_file_the_rpm_installs_is_listed_in_it() {
    let spec = packaging("rpm/virt-oxide.spec");
    let section = |from: &str, to: &str| {
        let s = spec.split_once(from).expect(from).1;
        s.split_once(to).expect(to).0.to_owned()
    };
    let install = section("\n%install\n", "\n%check\n");
    let files = section("\n%files\n", "\n%changelog\n");
    let installed: Vec<&str> = install
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("%{buildroot}"))
        .collect();
    assert!(installed.len() >= 5, "{installed:?}");
    for f in installed {
        assert!(files.lines().any(|l| l == f), "%files lacks {f}");
    }
}

/// Copr clones the repository and runs this file's `srpm` target; without
/// it no update reaches people who installed with dnf.
#[test]
fn copr_can_make_the_source_rpm() {
    let makefile = packaging("../.copr/Makefile");
    assert!(makefile.contains("\nsrpm:\n"), "{makefile}");
    assert!(makefile.contains("packaging/rpm/build.sh\" --srpm"));
    assert!(
        makefile.contains("\"$(outdir)\""),
        "where Copr looks for it"
    );
    // Copr builds the source RPM without network.
    let spec = packaging("rpm/virt-oxide.spec");
    assert!(spec.contains("\ncargo build --release --frozen "));
    assert!(spec.contains("directory = \"vendor\""));
}

fn release_sh(args: &[&str]) -> std::process::Output {
    std::process::Command::new("sh")
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packaging/release.sh"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn this_version_can_be_tagged_and_has_release_notes() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION_MAJOR"));
    let out = release_sh(&["check", &tag]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let notes = String::from_utf8(release_sh(&["notes", &tag]).stdout).unwrap();
    assert!(!notes.trim().is_empty());
    assert!(!notes.contains("\n## "), "only this version's notes");
}

#[test]
fn a_tag_that_is_not_this_version_is_refused() {
    for tag in ["v99.0.0", env!("CARGO_PKG_VERSION_MAJOR"), "v"] {
        assert!(!release_sh(&["check", tag]).status.success(), "{tag}");
    }
}

/// A made-up workspace at v1 with the real packaging files, cloned from a
/// bare "GitHub".
struct Checkout(PathBuf);

impl Checkout {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("vo-release-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = root.join("ours");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("packaging/rpm")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[workspace.package]\nversion = \"1.0.0\"  # v1\n\n[package]\nname = \"demo\"\n\
             version.workspace = true\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(dir.join("src/lib.rs"), "").unwrap();
        fs::write(dir.join("CHANGELOG.md"), "# Changelog\n\n## v1\n\nFirst.\n").unwrap();
        fs::write(
            dir.join("packaging/rpm/virt-oxide.spec"),
            "Version:        1\n%changelog\n* Tue Dec 22 2026 us - 1-1\n- First\n",
        )
        .unwrap();
        fs::write(
            dir.join(format!("packaging/{ID}.metainfo.xml")),
            "  <releases>\n    <release version=\"1\" date=\"2026-12-22\"/>\n  </releases>\n",
        )
        .unwrap();
        for f in ["release.sh", "release-downloads.md"] {
            fs::write(dir.join("packaging").join(f), packaging(f)).unwrap();
        }
        let c = Self(root);
        c.run("ours", env!("CARGO"), &["generate-lockfile", "--offline"]);
        c.git("ours", &["init", "-q", "-b", "main"]);
        c.git("ours", &["add", "-A"]);
        c.git("ours", &["commit", "-q", "-m", "Start"]);
        c.git(".", &["clone", "-q", "--bare", "ours", "hub"]);
        c.git("ours", &["remote", "add", "origin", "../hub"]);
        c.git(".", &["clone", "-q", "hub", "theirs"]);
        // A stand-in for GitHub's CI: it answers with the file `ci`, and
        // notes what it was asked in `asked`.
        fs::write(
            c.0.join("gh"),
            "#!/bin/sh\necho \"$*\" >> \"$(dirname \"$0\")/asked\"\ncat \"$(dirname \"$0\")/ci\"\n",
        )
        .unwrap();
        c.run(".", "chmod", &["+x", "gh"]);
        c.ci("completed success");
        c
    }

    /// What CI says about every commit from now on.
    fn ci(&self, runs: &str) {
        fs::write(self.0.join("ci"), runs).unwrap();
    }

    fn command(&self, at: &str, program: &str, args: &[&str]) -> std::process::Output {
        std::process::Command::new(program)
            .args(args)
            .current_dir(self.0.join(at))
            .env("CARGO", env!("CARGO"))
            .env("GH", self.0.join("gh"))
            .envs([
                ("GIT_AUTHOR_NAME", "t"),
                ("GIT_AUTHOR_EMAIL", "t@example.com"),
                ("GIT_COMMITTER_NAME", "t"),
                ("GIT_COMMITTER_EMAIL", "t@example.com"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ])
            .output()
            .unwrap()
    }

    fn run(&self, at: &str, program: &str, args: &[&str]) -> String {
        let out = self.command(at, program, args);
        assert!(
            out.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn git(&self, at: &str, args: &[&str]) -> String {
        self.run(at, "git", args)
    }

    fn cut(&self, at: &str, what: &str) -> std::process::Output {
        self.command(at, "sh", &["packaging/release.sh", "cut", what])
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn cutting_a_version_bumps_and_pushes_it() {
    let c = Checkout::new("cut");
    c.git(
        "ours",
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Feature\n\nCo-Authored-By: A <a@example.com>",
        ],
    );
    let what = "Folders can be renamed & 100% more \"easily\".";
    let out = c.cut("ours", what);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(c.git("hub", &["tag"]), "", "tagging is Will's step");
    let log = c.git("hub", &["log", "--format=%B", "main"]);
    assert!(
        log.starts_with(&format!("v2: {what}\n\nCo-Authored-By: A")),
        "{log}"
    );
    assert!(log.contains("\nFeature\n"), "{log}");
    assert!(c.read("ours/Cargo.toml").contains("version = \"2.0.0\""));
    assert!(c.read("ours/Cargo.lock").contains("version = \"2.0.0\""));
    let spec = c.read("ours/packaging/rpm/virt-oxide.spec");
    assert!(spec.contains("Version:        2\n"), "{spec}");
    assert!(
        spec.contains(" - 2-1\n- Folders can be renamed & 100%% more"),
        "{spec}"
    );
    c.run("ours", "sh", &["packaging/release.sh", "check", "v2"]);
    let notes = c.run("ours", "sh", &["packaging/release.sh", "notes", "v2"]);
    assert!(notes.starts_with(&format!("- {what}\n")), "{notes}");
    assert!(
        !notes.contains("First."),
        "only this version's notes: {notes}"
    );
    assert!(notes.contains("### Downloads"), "{notes}");
    assert_eq!(c.git("ours", &["status", "--porcelain"]), "");
}

#[test]
fn losing_the_race_to_a_version_leaves_nothing_behind() {
    let c = Checkout::new("race");
    assert!(c.cut("theirs", "Theirs.").status.success());
    c.git("ours", &["commit", "-q", "--allow-empty", "-m", "Ours"]);
    let before = c.git("ours", &["rev-parse", "HEAD"]);
    let out = c.cut("ours", "Ours.");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("git pull --rebase origin main"));
    assert_eq!(c.git("ours", &["rev-parse", "HEAD"]), before);
    assert_eq!(c.git("ours", &["status", "--porcelain"]), "");
    // Doing as it says takes the number after theirs.
    c.git("ours", &["pull", "-q", "--rebase", "origin", "main"]);
    assert!(c.cut("ours", "Ours.").status.success());
    let log = c.git("hub", &["log", "--format=%s", "main"]);
    assert_eq!(log, "v3: Ours.\nOurs\nv2: Theirs.\nStart\n");
    // A push the server refuses is undone too.
    let hook = c.0.join("hub/hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    c.run(".", "chmod", &["+x", "hub/hooks/pre-receive"]);
    let before = c.git("ours", &["rev-parse", "HEAD"]);
    assert!(!c.cut("ours", "Refused.").status.success());
    assert_eq!(c.git("ours", &["rev-parse", "HEAD"]), before);
}

#[test]
fn a_version_waits_for_ci_to_pass_on_its_commit() {
    let c = Checkout::new("ci");
    c.git("ours", &["commit", "-q", "--allow-empty", "-m", "Feature"]);
    let head = c.git("ours", &["rev-parse", "HEAD"]);
    let refused = |runs: &str, why: &str| {
        c.ci(runs);
        let out = c.cut("ours", "Feature.");
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(!out.status.success(), "{runs}: numbered anyway");
        assert!(err.contains(why), "{runs}: {err}");
        assert!(err.contains(&head[..12]), "names the commit: {err}");
        assert_eq!(c.git("ours", &["rev-parse", "HEAD"]), head);
        assert_eq!(c.git("ours", &["status", "--porcelain"]), "");
        assert!(!c.git("hub", &["log", "--format=%s", "main"]).contains("v2"));
    };
    refused("", "hasn't run");
    refused("in_progress \n", "still running");
    refused("completed failure\n", "failed");
    refused("completed cancelled\ncompleted failure\n", "failed");
    let asked = c.read("asked");
    assert!(asked.contains(head.trim()), "asks about HEAD: {asked}");
    // A re-run that passed counts.
    c.ci("completed failure\ncompleted success\n");
    let out = c.cut("ours", "Feature.");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// What the Tag versions button tags.
#[test]
fn every_version_without_a_tag_is_offered_for_tagging() {
    let c = Checkout::new("untagged");
    let untagged = || c.run("ours", "sh", &["packaging/release.sh", "untagged"]);
    let head = || c.git("ours", &["rev-parse", "HEAD"]);
    assert_eq!(untagged(), format!("v1 {}", head()));
    c.git("ours", &["tag", "v1"]);
    assert_eq!(untagged(), "");
    assert!(c.cut("ours", "Two.").status.success());
    let two = head();
    assert!(c.cut("ours", "Three.").status.success());
    // A fix after v3 was cut goes into v3's release.
    c.git("ours", &["commit", "-q", "--allow-empty", "-m", "Fix"]);
    assert_eq!(untagged(), format!("v2 {two}v3 {}", head()));
    // Tagging only v3 leaves v2 behind for good, so the button won't try to
    // release it with v3's files.
    c.git("ours", &["tag", "v3"]);
    assert_eq!(untagged(), "");
    assert!(c.cut("ours", "Four.").status.success());
    assert_eq!(untagged(), format!("v4 {}", head()));
}

/// A tag the button pushes starts the Tag versions workflow again; only the
/// newest version's run may go on to make a release.
#[test]
fn only_the_newest_tag_is_the_one_released() {
    let c = Checkout::new("newest");
    let newest = || c.run("ours", "sh", &["packaging/release.sh", "newest"]);
    assert_eq!(newest(), "");
    c.git("ours", &["tag", "v0.1"]);
    assert_eq!(newest(), "", "v0.1 is not a version");
    for n in [1, 2, 10, 9] {
        c.git("ours", &["tag", &format!("v{n}")]);
    }
    assert_eq!(newest(), "v10\n", "by number, not by text");
}

/// GITHUB_TOKEN can't tag a commit whose workflow files differ from main's
/// ("refusing to allow a GitHub App to create or update workflow ... without
/// `workflows` permission"), and tags it pushes start no workflows.
#[test]
fn the_tag_versions_button_pushes_tags_with_the_release_token() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/release.yml");
    let wf = fs::read_to_string(&p).unwrap();
    let step = wf
        .split_once("- name: Tag the versions that have no tag")
        .expect("a tagging step")
        .1;
    let step = step.split("\n      - ").next().unwrap();
    assert!(
        step.contains("RELEASE_TOKEN: ${{ secrets.RELEASE_TOKEN }}"),
        "{step}"
    );
    assert!(
        step.contains("x-access-token:$RELEASE_TOKEN@github.com"),
        "{step}"
    );
    assert_eq!(step.matches("git push").count(), 1, "one push: {step}");
    assert!(step.contains("--atomic"), "{step}");
    // checkout's GITHUB_TOKEN would be sent in place of the release token.
    let draft = wf.split_once("\n  draft:").unwrap().1;
    assert!(draft.contains("persist-credentials: false"), "{draft}");
    // The run a pushed tag starts stops if it isn't the newest or is released.
    assert!(wf.contains("packaging/release.sh newest"));
    assert!(wf.contains("already has a release"));
}

#[test]
fn version_prints_without_opening_a_window() {
    // The RPM's %check runs this on a build machine with no display.
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_virt-oxide"))
        .arg("--version")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("virt-oxide {}\n", env!("CARGO_PKG_VERSION_MAJOR"))
    );
}
