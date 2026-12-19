//! Every definition virt-oxide saves is kept on this machine, so a bad edit
//! can be undone by putting an earlier one back.

use std::path::PathBuf;

use vo_core::xml_history::{Change, DiffLine, XmlHistory, diff_hunks, diff_lines};

const ARCH_BIOS: &str = include_str!("../../vo-model/tests/fixtures/arch-gpu-bios.xml");

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vo-xml-history-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn with_vcpus(n: u32) -> String {
    let mut d = vo_model::Domain::parse(ARCH_BIOS).unwrap();
    d.set_vcpus(n);
    d.to_xml()
}

#[test]
fn keeps_each_new_definition_newest_first() {
    let h = XmlHistory::at(scratch("order")).host("qemu:///system");
    assert!(h.list(ARCH_BIOS).is_empty());
    assert!(h.record(ARCH_BIOS, "Original").unwrap());
    assert!(h.record(&with_vcpus(4), "Settings saved").unwrap());
    let list = h.list(ARCH_BIOS);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].reason, "Settings saved");
    assert_eq!(list[0].xml, with_vcpus(4));
    assert_eq!(list[1].reason, "Original");
    assert_eq!(list[1].xml, ARCH_BIOS);
    assert!(list[0].saved_ms >= list[1].saved_ms);
    assert_ne!(list[0].id, list[1].id);
    assert_eq!(h.get(ARCH_BIOS, &list[1].id).unwrap().xml, ARCH_BIOS);
}

#[test]
fn the_same_definition_twice_is_kept_once() {
    let h = XmlHistory::at(scratch("dedup")).host("qemu:///system");
    assert!(h.record(ARCH_BIOS, "Original").unwrap());
    assert!(!h.record(ARCH_BIOS, "Settings saved").unwrap());
    // Only whitespace between elements differs: still the same definition.
    let reflowed = ARCH_BIOS.replace("\n  ", "\n    ");
    assert!(!h.record(&reflowed, "Settings saved").unwrap());
    assert_eq!(h.list(ARCH_BIOS).len(), 1);
}

#[test]
fn a_vm_is_known_by_its_uuid_so_renaming_keeps_its_history() {
    let h = XmlHistory::at(scratch("uuid")).host("qemu:///system");
    h.record(ARCH_BIOS, "Original").unwrap();
    let renamed = ARCH_BIOS.replace("<name>arch-gpu</name>", "<name>arch-renamed</name>");
    assert_ne!(renamed, ARCH_BIOS);
    h.record(&renamed, "Settings saved").unwrap();
    assert_eq!(h.list(&renamed).len(), 2);
}

#[test]
fn hosts_keep_separate_histories() {
    let root = scratch("hosts");
    let a = XmlHistory::at(&root).host("qemu:///system");
    let b = XmlHistory::at(&root).host("qemu+ssh://root@nas/system");
    a.record(ARCH_BIOS, "Original").unwrap();
    assert!(b.list(ARCH_BIOS).is_empty());
}

#[test]
fn old_versions_beyond_the_limit_are_dropped() {
    let h = XmlHistory::at(scratch("limit"))
        .with_limit(3)
        .host("qemu:///system");
    for n in 1..=5 {
        h.record(&with_vcpus(n), "Settings saved").unwrap();
    }
    let kept: Vec<u32> = h
        .list(ARCH_BIOS)
        .iter()
        .map(|v| vo_model::Domain::parse(&v.xml).unwrap().vcpus())
        .collect();
    assert_eq!(kept, vec![5, 4, 3]);
}

#[test]
fn switched_off_it_records_nothing_but_still_lists() {
    let history = XmlHistory::at(scratch("off"));
    let h = history.host("qemu:///system");
    h.record(ARCH_BIOS, "Original").unwrap();
    history.set_enabled(false);
    assert!(!h.enabled());
    assert!(!h.record(&with_vcpus(4), "Settings saved").unwrap());
    assert_eq!(h.list(ARCH_BIOS).len(), 1);
    history.set_enabled(true);
    assert!(h.record(&with_vcpus(4), "Settings saved").unwrap());
}

#[test]
fn on_by_default_and_the_choice_is_remembered() {
    let root = scratch("prefs");
    let prefs = root.join("settings");
    let history = XmlHistory::at(root.join("data")).remember_choice_in(&prefs);
    assert!(history.enabled(), "on unless switched off");
    history.set_enabled(false);
    let again = XmlHistory::at(root.join("data")).remember_choice_in(&prefs);
    assert!(!again.enabled());
    again.set_enabled(true);
    assert!(
        XmlHistory::at(root.join("data"))
            .remember_choice_in(&prefs)
            .enabled()
    );
}

#[test]
fn default_location_follows_xdg() {
    assert_eq!(
        XmlHistory::default_path_from(Some("/x/data".into()), Some("/home/u".into())),
        Some(PathBuf::from("/x/data/virt-oxide/xml-history"))
    );
    assert_eq!(
        XmlHistory::default_path_from(None, Some("/home/u".into())),
        Some(PathBuf::from("/home/u/.local/share/virt-oxide/xml-history"))
    );
    assert_eq!(XmlHistory::default_path_from(None, None), None);
}

#[test]
fn a_line_diff_shows_what_changed() {
    let old = "a\nb\nc\nd\n";
    let new = "a\nB\nc\nd\ne\n";
    assert_eq!(
        diff_lines(old, new),
        vec![
            DiffLine::new(Change::Same, "a"),
            DiffLine::new(Change::Removed, "b"),
            DiffLine::new(Change::Added, "B"),
            DiffLine::new(Change::Same, "c"),
            DiffLine::new(Change::Same, "d"),
            DiffLine::new(Change::Added, "e"),
        ]
    );
}

#[test]
fn hunks_keep_a_little_context_and_skip_the_rest() {
    let old: String = (1..=20).map(|i| format!("line {i}\n")).collect();
    let new = old.replace("line 10\n", "line ten\n");
    let hunks = diff_hunks(&old, &new, 2);
    assert_eq!(hunks.len(), 1);
    let texts: Vec<&str> = hunks[0].iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts,
        vec![
            "line 8", "line 9", "line 10", "line ten", "line 11", "line 12"
        ]
    );
    assert!(diff_hunks(&old, &old, 2).is_empty());
}
