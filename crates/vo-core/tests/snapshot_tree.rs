//! The Snapshot Manager's tree, laid out like VMware's: the VM on the left,
//! snapshots to the right of their parents, and "You are here" after the
//! snapshot the VM's current state grew from.

use vo_core::snapshots::{NodeKind, SnapshotTree};
use vo_libvirt::SnapshotInfo;
use vo_model::PowerState;

fn snap(name: &str, parent: Option<&str>, created: i64) -> SnapshotInfo {
    SnapshotInfo {
        name: name.into(),
        description: String::new(),
        parent: parent.map(Into::into),
        created,
        state: PowerState::ShutOff,
        external: false,
        files: Vec::new(),
    }
}

/// (label, column, row, parent label) for each node.
fn drawn(t: &SnapshotTree) -> Vec<(String, usize, usize, Option<String>)> {
    let nodes = t.layout();
    let label = |k: &NodeKind| match k {
        NodeKind::Root => "VM".to_owned(),
        NodeKind::Snapshot(i) => t.snapshots()[*i].name.clone(),
        NodeKind::Here => "here".to_owned(),
    };
    nodes
        .iter()
        .map(|n| {
            (
                label(&n.kind),
                n.col,
                n.row,
                n.parent.map(|p| label(&nodes[p].kind)),
            )
        })
        .collect()
}

fn row(l: &str, c: usize, r: usize, p: Option<&str>) -> (String, usize, usize, Option<String>) {
    (l.into(), c, r, p.map(Into::into))
}

#[test]
fn no_snapshots_is_just_the_vm_and_you_are_here() {
    let t = SnapshotTree::new(vec![], None);
    assert_eq!(
        drawn(&t),
        [row("VM", 0, 0, None), row("here", 1, 0, Some("VM"))]
    );
    assert_eq!(t.next_name(), "Snapshot 1");
}

#[test]
fn a_chain_stays_on_one_line() {
    let t = SnapshotTree::new(
        vec![snap("a", None, 1), snap("b", Some("a"), 2)],
        Some("b".into()),
    );
    assert_eq!(
        drawn(&t),
        [
            row("VM", 0, 0, None),
            row("a", 1, 0, Some("VM")),
            row("b", 2, 0, Some("a")),
            row("here", 3, 0, Some("b")),
        ]
    );
}

#[test]
fn branches_go_below_their_older_siblings() {
    // a ─ b ─ c
    //   ├ d ─ here
    //   └ e
    let t = SnapshotTree::new(
        vec![
            snap("a", None, 1),
            snap("b", Some("a"), 2),
            snap("c", Some("b"), 3),
            snap("d", Some("a"), 4),
            snap("e", Some("a"), 5),
        ],
        Some("d".into()),
    );
    assert_eq!(
        drawn(&t),
        [
            row("VM", 0, 0, None),
            row("a", 1, 0, Some("VM")),
            row("b", 2, 0, Some("a")),
            row("c", 3, 0, Some("b")),
            row("d", 2, 1, Some("a")),
            row("here", 3, 1, Some("d")),
            row("e", 2, 2, Some("a")),
        ]
    );
    assert_eq!(t.columns(), 4);
    assert_eq!(t.rows(), 3);
    assert_eq!(t.children("a"), ["b", "d", "e"]);
    assert!(t.children("c").is_empty());
}

#[test]
fn reverting_to_a_snapshot_with_children_puts_here_on_a_new_row() {
    let t = SnapshotTree::new(
        vec![snap("a", None, 1), snap("b", Some("a"), 2)],
        Some("a".into()),
    );
    assert_eq!(
        drawn(&t),
        [
            row("VM", 0, 0, None),
            row("a", 1, 0, Some("VM")),
            row("b", 2, 0, Some("a")),
            row("here", 2, 1, Some("a")),
        ]
    );
}

#[test]
fn next_name_skips_taken_numbers() {
    let t = SnapshotTree::new(
        vec![snap("Snapshot 1", None, 1), snap("Snapshot 3", None, 2)],
        None,
    );
    assert_eq!(t.next_name(), "Snapshot 2");
    assert_eq!(t.get("Snapshot 3").unwrap().created, 2);
    assert!(t.get("Snapshot 2").is_none());
}

#[test]
fn taken_times_read_like_a_date() {
    use vo_core::snapshots::format_taken;
    assert_eq!(format_taken(1_766_102_400, 0), "19 Dec 2025, 00:00");
    // An hour west of UTC is still the 18th.
    assert_eq!(format_taken(1_766_102_400, -3600), "18 Dec 2025, 23:00");
    assert_eq!(format_taken(951_825_600, 0), "29 Feb 2000, 12:00");
}
