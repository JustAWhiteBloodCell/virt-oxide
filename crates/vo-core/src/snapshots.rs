//! The Snapshot Manager's model: a VM's snapshots as a tree, laid out on a
//! grid the way VMware Workstation draws it. The VM sits at the left, each
//! snapshot one column right of its parent, and a "You are here" node hangs
//! off the snapshot the VM's current state grew from. A first child stays on
//! its parent's row, so a plain chain of snapshots is one straight line;
//! later children (branches) start new rows below.

use vo_libvirt::SnapshotInfo;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotTree {
    snapshots: Vec<SnapshotInfo>,
    current: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// The VM itself, where every tree starts.
    Root,
    /// Index into [`SnapshotTree::snapshots`].
    Snapshot(usize),
    /// "You are here": the VM's current state.
    Here,
}

/// One node of the drawn tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub kind: NodeKind,
    pub col: usize,
    pub row: usize,
    /// Index of the parent node in the layout, for drawing the connector.
    pub parent: Option<usize>,
}

impl SnapshotTree {
    /// `snapshots` oldest first, as the host lists them.
    pub fn new(snapshots: Vec<SnapshotInfo>, current: Option<String>) -> Self {
        Self { snapshots, current }
    }

    pub fn snapshots(&self) -> &[SnapshotInfo] {
        &self.snapshots
    }

    pub fn current(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&SnapshotInfo> {
        self.snapshots.iter().find(|s| s.name == name)
    }

    /// Names of `name`'s direct children, oldest first.
    pub fn children(&self, name: &str) -> Vec<&str> {
        self.child_indices(Some(name))
            .into_iter()
            .map(|i| self.snapshots[i].name.as_str())
            .collect()
    }

    /// VMware's default name for the next snapshot: "Snapshot N" with the
    /// lowest N not taken.
    pub fn next_name(&self) -> String {
        (1..)
            .map(|n| format!("Snapshot {n}"))
            .find(|n| self.get(n).is_none())
            .expect("a free name exists")
    }

    /// The nodes in drawing order (depth first, oldest branch first).
    pub fn layout(&self) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut next_row = 0;
        self.place(NodeKind::Root, None, 0, &mut next_row, &mut nodes);
        nodes
    }

    /// Width of the grid in columns.
    pub fn columns(&self) -> usize {
        self.layout().iter().map(|n| n.col + 1).max().unwrap_or(1)
    }

    /// Height of the grid in rows.
    pub fn rows(&self) -> usize {
        self.layout().iter().map(|n| n.row + 1).max().unwrap_or(1)
    }

    /// Snapshots whose parent is `parent` (`None`: roots, including any
    /// whose parent the host didn't list).
    fn child_indices(&self, parent: Option<&str>) -> Vec<usize> {
        (0..self.snapshots.len())
            .filter(|&i| {
                let p = self.snapshots[i].parent.as_deref();
                match parent {
                    Some(_) => p == parent,
                    None => p.is_none_or(|p| self.get(p).is_none()),
                }
            })
            .collect()
    }

    /// Places `kind` and its subtree; returns the node's row.
    fn place(
        &self,
        kind: NodeKind,
        parent: Option<usize>,
        col: usize,
        next_row: &mut usize,
        nodes: &mut Vec<Node>,
    ) -> usize {
        let index = nodes.len();
        nodes.push(Node {
            kind,
            col,
            row: 0,
            parent,
        });
        let name = match kind {
            NodeKind::Root => None,
            NodeKind::Snapshot(i) => Some(self.snapshots[i].name.as_str()),
            NodeKind::Here => {
                nodes[index].row = *next_row;
                *next_row += 1;
                return nodes[index].row;
            }
        };
        let mut children: Vec<NodeKind> = self
            .child_indices(name)
            .into_iter()
            .map(NodeKind::Snapshot)
            .collect();
        let here_here = match (name, self.current.as_deref()) {
            (None, None) => true,
            (None, Some(c)) => self.get(c).is_none(),
            (Some(n), Some(c)) => n == c,
            (Some(_), None) => false,
        };
        if here_here {
            children.push(NodeKind::Here);
        }
        let mut row = None;
        for child in children {
            let r = self.place(child, Some(index), col + 1, next_row, nodes);
            row.get_or_insert(r);
        }
        let row = row.unwrap_or_else(|| {
            *next_row += 1;
            *next_row - 1
        });
        nodes[index].row = row;
        row
    }
}

/// "19 Dec 2025, 14:05": when a snapshot was taken, `epoch` seconds in a
/// time zone `offset` seconds east of UTC.
pub fn format_taken(epoch: i64, offset: i64) -> String {
    let t = epoch + offset;
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{day} {} {year}, {:02}:{:02}",
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs % 3600 / 60
    )
}
