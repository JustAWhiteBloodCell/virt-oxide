//! The wiki in `docs/wiki/` (published to GitHub's wiki by
//! `.github/workflows/wiki.yml`) has no broken links and no lost pages.

use std::fs;
use std::path::{Path, PathBuf};

const REPO: &str = "https://github.com/justawhitebloodcell/virt-oxide";
const RAW: &str = "https://raw.githubusercontent.com/justawhitebloodcell/virt-oxide/main/";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn wiki() -> PathBuf {
    root().join("docs/wiki")
}

/// Every `.md` page in the wiki, by name without `.md`.
fn pages() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(wiki())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter_map(|n| n.strip_suffix(".md").map(str::to_owned))
        .collect();
    v.sort();
    v
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The targets of every `[text](target)` link and image in `md`.
fn links(md: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = md;
    while let Some(i) = rest.find("](") {
        rest = &rest[i + 2..];
        let end = rest.find(')').expect("unclosed link");
        out.push(rest[..end].to_owned());
        rest = &rest[end..];
    }
    out
}

/// GitHub's anchors for the headings in `md`.
fn anchors(md: &str) -> Vec<String> {
    let mut in_code = false;
    let mut out = Vec::new();
    for line in md.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if in_code || !line.starts_with('#') {
            continue;
        }
        let title = line.trim_start_matches('#').trim().to_lowercase();
        let slug: String = title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect();
        out.push(slug);
    }
    out
}

/// Why `target`, linked from a wiki page, leads nowhere, if it does.
fn broken(target: &str) -> Option<String> {
    let (path, anchor) = match target.split_once('#') {
        Some((p, a)) => (p, Some(a)),
        None => (target, None),
    };
    let file = if let Some(rel) = path.strip_prefix(REPO).and_then(|p| {
        p.strip_prefix("/blob/main/")
            .or(p.strip_prefix("/tree/main/"))
    }) {
        root().join(rel)
    } else if let Some(rel) = path.strip_prefix(RAW) {
        root().join(rel)
    } else if path == REPO {
        root().join("README.md")
    } else if path.starts_with("https://") {
        // Issues, Actions and other sites: not checked here.
        return None;
    } else {
        wiki().join(format!("{path}.md"))
    };
    if !file.exists() {
        return Some(format!("{} doesn't exist", file.display()));
    }
    let anchor = anchor.filter(|a| *a != "readme")?;
    (!anchors(&read(&file)).iter().any(|a| a == anchor))
        .then(|| format!("{} has no heading #{anchor}", file.display()))
}

#[test]
fn every_wiki_link_leads_to_a_page_file_or_heading_that_exists() {
    let mut bad = Vec::new();
    for page in pages() {
        for target in links(&read(&wiki().join(format!("{page}.md")))) {
            if let Some(why) = broken(&target) {
                bad.push(format!("{page}: ({target}): {why}"));
            }
        }
    }
    assert!(bad.is_empty(), "broken wiki links:\n{}", bad.join("\n"));
}

#[test]
fn every_wiki_page_is_in_the_sidebar_and_on_home() {
    let sidebar = links(&read(&wiki().join("_Sidebar.md")));
    let home = links(&read(&wiki().join("Home.md")));
    for page in pages().iter().filter(|p| !p.starts_with('_')) {
        assert!(sidebar.contains(page), "{page} is missing from _Sidebar.md");
        if page != "Home" {
            assert!(home.contains(page), "{page} is missing from Home.md");
        }
    }
}

#[test]
fn the_wiki_checker_catches_a_missing_page_and_heading() {
    assert!(broken("No-such-page").is_some());
    assert!(broken("Home#no-such-heading").is_some());
    assert!(broken(&format!("{REPO}/blob/main/docs/guide.md#nope")).is_some());
    assert!(broken(&format!("{REPO}/blob/main/docs/guide.md#the-console")).is_none());
    assert!(broken(&format!("{REPO}#keyboard-shortcuts")).is_none());
    assert_eq!(
        anchors("## bhyve hosts (FreeBSD)\n```\n# not a heading\n```"),
        ["bhyve-hosts-freebsd"]
    );
}

/// The Venus warning's link (Settings, Set Up 3D, the guide) is the wiki's
/// page on why QEMU's seccomp sandbox matters, and that page exists.
#[test]
fn the_venus_warning_links_to_the_wikis_page_on_the_sandbox() {
    let url = vo_core::gpu::SECCOMP_DOCS_URL;
    let page = url
        .strip_prefix(&format!("{REPO}/wiki/"))
        .unwrap_or_else(|| panic!("{url} is not on the wiki"));
    assert!(pages().iter().any(|p| p == page), "no docs/wiki/{page}.md");
    let text = read(&wiki().join(format!("{page}.md")));
    for must in ["spawn", "elevateprivileges", "security research"] {
        assert!(text.contains(must), "the page explains {must}");
    }
}
