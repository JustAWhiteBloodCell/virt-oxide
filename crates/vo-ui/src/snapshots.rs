//! The Snapshot Manager (VMware's VM > Snapshot > Snapshot Manager, Ctrl+M):
//! the VM's snapshots drawn as a tree with "You are here", a details panel,
//! and Take Snapshot, Go To and Delete. Going to or deleting a snapshot asks
//! first, in the panel, because neither can be undone.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, Hsla, IntoElement, ParentElement,
    Render, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use gpui_component::scroll::ScrollableElement as _;
use vo_core::snapshots::{NodeKind, SnapshotTree, format_taken};
use vo_libvirt::SnapshotInfo;
use vo_model::PowerState;

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, kv_row, primary_button};

/// Grid cell of the tree, in logical pixels.
const COL_W: f32 = 120.;
const ROW_H: f32 = 92.;
const ICON: f32 = 40.;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotEvent {
    Take {
        snapshot: String,
        description: String,
    },
    Revert(String),
    Delete {
        snapshot: String,
        children: bool,
    },
    Close,
}

/// What the side panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Details of the selected node.
    Browse,
    /// The Take Snapshot form.
    Take,
    ConfirmRevert(String),
    ConfirmDelete {
        snapshot: String,
        children: bool,
    },
}

pub struct SnapshotManager {
    theme: Theme,
    vm: String,
    /// Whether the VM runs now, so a snapshot would save its memory too.
    running: bool,
    /// `None` until the host has listed the snapshots.
    tree: Option<SnapshotTree>,
    /// The selected snapshot; `None` is "You are here".
    selected: Option<String>,
    mode: Mode,
    /// Waiting for the host to finish an action.
    busy: bool,
    error: Option<String>,
    name_input: Entity<InputState>,
    description_input: Entity<InputState>,
    /// A name to put in the Take form at the next render (which has the
    /// window an input needs).
    suggest: Option<String>,
    /// Show "Taken" in the local time zone rather than UTC.
    local_time: bool,
}

impl EventEmitter<SnapshotEvent> for SnapshotManager {}

impl SnapshotManager {
    pub fn new(vm: &str, running: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Snapshot name"));
        let description_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("What is in this snapshot (optional)")
        });
        Self {
            theme: Theme::dark(),
            vm: vm.to_owned(),
            running,
            tree: None,
            selected: None,
            mode: Mode::Browse,
            busy: false,
            error: None,
            name_input,
            description_input,
            suggest: None,
            local_time: false,
        }
    }

    /// Shows times in the computer's time zone (tests keep UTC).
    pub fn with_local_time(mut self) -> Self {
        self.local_time = true;
        self
    }

    pub fn vm(&self) -> &str {
        &self.vm
    }

    pub fn tree(&self) -> Option<&SnapshotTree> {
        self.tree.as_ref()
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_running(&mut self, running: bool, cx: &mut Context<Self>) {
        self.running = running;
        cx.notify();
    }

    /// The host's current list. Ends any wait; the Take form keeps what
    /// the user typed but refreshes a suggested name.
    pub fn set_tree(&mut self, tree: SnapshotTree, cx: &mut Context<Self>) {
        if self.mode == Mode::Take {
            let typed = self.take_name(cx);
            let old = self.tree.as_ref().map(SnapshotTree::next_name);
            if typed.is_empty() || Some(&typed) == old.as_ref() {
                self.suggest = Some(tree.next_name());
            }
        } else if self.busy {
            self.mode = Mode::Browse;
        }
        if self
            .selected
            .as_deref()
            .is_some_and(|s| tree.get(s).is_none())
        {
            self.selected = None;
        }
        self.tree = Some(tree);
        self.busy = false;
        cx.notify();
    }

    /// An action failed on the host.
    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error);
        cx.notify();
    }

    pub fn select(&mut self, snapshot: Option<String>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.selected = snapshot;
        self.mode = Mode::Browse;
        self.error = None;
        cx.notify();
    }

    pub fn start_take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self
            .tree
            .as_ref()
            .map(SnapshotTree::next_name)
            .unwrap_or_default();
        self.set_take_fields(&name, "", window, cx);
        self.mode = Mode::Take;
        self.error = None;
        cx.notify();
    }

    pub fn set_take_fields(
        &mut self,
        name: &str,
        description: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suggest = None;
        self.name_input
            .update(cx, |i, cx| i.set_value(name.to_owned(), window, cx));
        self.description_input
            .update(cx, |i, cx| i.set_value(description.to_owned(), window, cx));
    }

    /// The name in the Take form.
    pub fn take_name(&self, cx: &gpui::App) -> String {
        self.suggest
            .clone()
            .unwrap_or_else(|| self.name_input.read(cx).value().trim().to_owned())
    }

    pub fn confirm_take(&mut self, cx: &mut Context<Self>) {
        let name = self.take_name(cx);
        let taken = self.tree.as_ref().is_some_and(|t| t.get(&name).is_some());
        self.error = if name.is_empty() {
            Some("Give the snapshot a name.".into())
        } else if taken {
            Some(format!("There is already a snapshot named “{name}”."))
        } else {
            None
        };
        if self.error.is_none() {
            let description = self.description_input.read(cx).value().trim().to_owned();
            self.busy = true;
            self.mode = Mode::Browse;
            cx.emit(SnapshotEvent::Take {
                snapshot: name,
                description,
            });
        }
        cx.notify();
    }

    pub fn ask_revert(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.selected.clone().filter(|_| !self.busy) {
            self.mode = Mode::ConfirmRevert(s);
            self.error = None;
            cx.notify();
        }
    }

    pub fn ask_delete(&mut self, children: bool, cx: &mut Context<Self>) {
        if let Some(s) = self.selected.clone().filter(|_| !self.busy) {
            self.mode = Mode::ConfirmDelete {
                snapshot: s,
                children,
            };
            self.error = None;
            cx.notify();
        }
    }

    /// OK on a confirmation.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let event = match self.mode.clone() {
            Mode::ConfirmRevert(s) => SnapshotEvent::Revert(s),
            Mode::ConfirmDelete { snapshot, children } => {
                SnapshotEvent::Delete { snapshot, children }
            }
            Mode::Take => return self.confirm_take(cx),
            Mode::Browse => return,
        };
        self.busy = true;
        self.mode = Mode::Browse;
        cx.emit(event);
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Browse;
        self.error = None;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(SnapshotEvent::Close);
    }

    /// Esc: backs out of Take Snapshot or a confirmation, and otherwise
    /// closes the manager.
    pub fn escape(&mut self, cx: &mut Context<Self>) {
        if self.mode == Mode::Browse {
            self.close(cx);
        } else {
            self.cancel(cx);
        }
    }

    fn selected_info(&self) -> Option<&SnapshotInfo> {
        let tree = self.tree.as_ref()?;
        tree.get(self.selected.as_deref()?)
    }

    fn tree_view(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(tree) = &self.tree else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.text_muted)
                .child("Reading snapshots…");
        };
        let nodes = tree.layout();
        let center = |col: usize, row: usize| {
            (
                col as f32 * COL_W + COL_W / 2.,
                row as f32 * ROW_H + 12. + ICON / 2.,
            )
        };
        let line_color = t.border_strong;
        let mut lines = Vec::new();
        for n in &nodes {
            let Some(p) = n.parent else { continue };
            let p = nodes[p];
            let (px0, py) = center(p.col, p.row);
            let (nx, ny) = center(n.col, n.row);
            let from = px0 + ICON / 2.;
            let to = nx - ICON / 2.;
            if p.row == n.row {
                lines.push(hline(from, to, py, line_color));
            } else {
                // Out of the parent, down the gutter, into the child.
                let mid = nx - COL_W / 2.;
                lines.push(hline(from, mid, py, line_color));
                lines.push(vline(mid, py, ny, line_color));
                lines.push(hline(mid, to, ny, line_color));
            }
        }
        let icons = nodes.iter().map(|n| {
            let (x, y) = center(n.col, n.row);
            self.node(n.kind, tree, x, y, cx).into_any_element()
        });
        let width = tree.columns() as f32 * COL_W;
        let height = tree.rows() as f32 * ROW_H;
        div().p(px(16.)).child(
            div()
                .relative()
                .w(px(width))
                .h(px(height))
                .children(lines)
                .children(icons),
        )
    }

    fn node(
        &self,
        kind: NodeKind,
        tree: &SnapshotTree,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let (id, label, selected, icon): (String, String, bool, Div) = match kind {
            NodeKind::Root => (
                "snap-root".into(),
                self.vm.clone(),
                false,
                div()
                    .size(px(ICON))
                    .rounded(px(8.))
                    .bg(t.chrome)
                    .border_1()
                    .border_color(t.border_strong)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(24.))
                            .h(px(16.))
                            .rounded(px(3.))
                            .border_2()
                            .border_color(t.text_muted),
                    ),
            ),
            NodeKind::Snapshot(i) => {
                let s = &tree.snapshots()[i];
                let on = self.selected.as_deref() == Some(s.name.as_str());
                let ring = if s.state == PowerState::ShutOff {
                    t.text_muted
                } else {
                    t.ok
                };
                (
                    format!("snap-node-{}", s.name),
                    s.name.clone(),
                    on,
                    div()
                        .size(px(ICON))
                        .rounded(px(10.))
                        .bg(t.surface)
                        .border_2()
                        .border_color(if on { t.accent } else { t.border_strong })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .border_2()
                                .border_color(ring),
                        ),
                )
            }
            NodeKind::Here => {
                let on = self.selected.is_none();
                (
                    "snap-here".into(),
                    "You are here".into(),
                    on,
                    div()
                        .size(px(ICON))
                        .rounded_full()
                        .bg(t.accent_strong)
                        .border_2()
                        .border_color(if on { gpui::white() } else { t.accent })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(12.)).rounded_full().bg(gpui::white())),
                )
            }
        };
        let select = match kind {
            NodeKind::Snapshot(i) => Some(Some(tree.snapshots()[i].name.clone())),
            NodeKind::Here => Some(None),
            NodeKind::Root => None,
        };
        let sel = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || sel.clone())
            .absolute()
            .left(px(x - COL_W / 2.))
            .top(px(y - ICON / 2.))
            .w(px(COL_W))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(icon)
            .child(
                div()
                    .max_w(px(COL_W - 12.))
                    .px(px(6.))
                    .rounded(px(4.))
                    .text_size(text_xs())
                    .truncate()
                    .when(selected, |d| d.bg(t.selection).text_color(gpui::white()))
                    .when(!selected, |d| d.text_color(t.text_body))
                    .when(kind == NodeKind::Here, |d| {
                        d.font_weight(FontWeight::MEDIUM)
                    })
                    .child(label),
            )
            .when_some(select, |d, select| {
                d.cursor_pointer().tab_ring().on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select(select.clone(), cx)),
                )
            })
    }

    fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        if let Some(name) = self.suggest.take() {
            self.name_input
                .update(cx, |i, cx| i.set_value(name, window, cx));
        }
        let body = match self.mode.clone() {
            Mode::Take => self.take_form(cx),
            Mode::ConfirmRevert(s) => {
                let lost = if self.running {
                    "The VM's current state, including what is running in it, is lost unless you take a snapshot first."
                } else {
                    "Changes since then are lost unless you take a snapshot first."
                };
                self.confirm_box(format!("Go to “{s}”?"), lost.into(), "Go To", cx)
            }
            Mode::ConfirmDelete { snapshot, children } => {
                let n = self
                    .tree
                    .as_ref()
                    .map(|t| descendants(t, &snapshot))
                    .unwrap_or(0);
                let (title, text) = if children {
                    (
                        format!(
                            "Delete “{snapshot}” and {n} snapshot{} after it?",
                            if n == 1 { "" } else { "s" }
                        ),
                        "They are gone for good. The VM's current state does not change.".into(),
                    )
                } else {
                    (
                        format!("Delete “{snapshot}”?"),
                        "Its data is merged into what came after it, so nothing else changes."
                            .into(),
                    )
                };
                self.confirm_box(title, text, "Delete", cx)
            }
            Mode::Browse => self.details(cx),
        };
        div()
            .w(px(272.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(20.))
            .border_l_1()
            .border_color(t.border)
            .bg(t.surface)
            .child(body)
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .id("snap-error")
                        .debug_selector(|| "snap-error".into())
                        .p(px(10.))
                        .rounded(px(6.))
                        .bg(t.warn_bg)
                        .border_1()
                        .border_color(t.warn_border)
                        .text_color(t.warn_text)
                        .text_size(text_xs())
                        .child(e),
                )
            })
    }

    fn details(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let busy = self.busy;
        let take = action(&t, "snap-take", "Take Snapshot…", !busy, true)
            .tab_ring()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start_take(window, cx)));
        let Some(s) = self.selected_info().cloned() else {
            let here = if self.running {
                "The VM as it is running now. Take a snapshot to keep this moment, memory included, and come back to it later."
            } else {
                "The VM as it is now. Take a snapshot to keep this state and come back to it later."
            };
            return div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(caps_heading(&t, "YOU ARE HERE"))
                .child(div().text_color(t.text_body).child(here))
                .when(busy, |d| d.child(working(&t)))
                .child(take);
        };
        let has_children = self
            .tree
            .as_ref()
            .is_some_and(|tr| !tr.children(&s.name).is_empty());
        let state = match s.state {
            PowerState::Running => "Running, memory saved",
            PowerState::Paused => "Paused, memory saved",
            _ => "Powered off",
        };
        let storage = if s.external {
            "Overlay files beside the disks"
        } else {
            "Inside the disk images"
        };
        let description = if s.description.is_empty() {
            div().text_color(t.text_muted).child("No description")
        } else {
            div().text_color(t.text_body).child(s.description.clone())
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(caps_heading(&t, "SNAPSHOT"))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s.name.clone()),
            )
            .child(description)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .text_size(text_xs())
                    .child(kv_row(
                        &t,
                        64.,
                        "Taken",
                        div().child(format_taken(
                            s.created,
                            if self.local_time {
                                local_offset(s.created)
                            } else {
                                0
                            },
                        )),
                    ))
                    .child(kv_row(&t, 64., "State", div().child(state)))
                    .child(kv_row(&t, 64., "Stored", div().child(storage))),
            )
            .when(busy, |d| d.child(working(&t)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .pt(px(4.))
                    .child(
                        action(&t, "snap-goto", "Go To", !busy, true)
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.ask_revert(cx)),
                            ),
                    )
                    .child(take)
                    .child(
                        action(&t, "snap-delete", "Delete", !busy, false)
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.ask_delete(false, cx)
                            })),
                    )
                    .when(has_children, |d| {
                        d.child(
                            action(
                                &t,
                                "snap-delete-children",
                                "Delete with children",
                                !busy,
                                false,
                            )
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.ask_delete(true, cx)
                                }),
                            ),
                        )
                    }),
            )
    }

    fn take_form(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let field = |label: &'static str, input: &Entity<InputState>, id: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_color(t.text_muted).child(label))
                .child(
                    div()
                        .id(id)
                        .debug_selector(move || id.to_owned())
                        .h(px(32.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .bg(t.bg_sunken)
                        .border_1()
                        .border_color(t.border_strong)
                        .child(input.clone()),
                )
        };
        let note = if self.running {
            "The VM keeps running. Its memory is saved too, so going back resumes it exactly where it was."
        } else {
            "The VM is off, so only its disks are saved."
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(caps_heading(&t, "TAKE SNAPSHOT"))
            .child(field("Name", &self.name_input, "snap-take-name"))
            .child(field(
                "Description",
                &self.description_input,
                "snap-take-description",
            ))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child(note),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        primary_button(&t, "Take Snapshot")
                            .id("snap-take-confirm")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "snap-take-confirm".into())
                            .flex_1()
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.confirm_take(cx)),
                            ),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("snap-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "snap-cancel".into())
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                    ),
            )
    }

    fn confirm_box(
        &self,
        title: String,
        text: String,
        ok: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(14.))
            .rounded(px(8.))
            .bg(t.warn_bg)
            .border_1()
            .border_color(t.warn_border)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.warn_text)
                    .child(title),
            )
            .child(div().text_color(t.text_body).child(text))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        primary_button(&t, ok)
                            .id("snap-confirm")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "snap-confirm".into())
                            .flex_1()
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx))),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("snap-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "snap-cancel".into())
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                    ),
            )
    }
}

/// Seconds east of UTC of the local time zone at `epoch` (UTC where
/// there's no `localtime_r`).
#[cfg(not(unix))]
pub(crate) fn local_offset(_epoch: i64) -> i64 {
    0
}

/// Seconds east of UTC of the local time zone at `epoch`.
#[cfg(unix)]
pub(crate) fn local_offset(epoch: i64) -> i64 {
    let t = epoch as libc::time_t;
    // SAFETY: localtime_r only writes the `tm` we hand it.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff
        }
    }
}

/// How many snapshots descend from `name`.
fn descendants(tree: &SnapshotTree, name: &str) -> usize {
    tree.children(name)
        .into_iter()
        .map(|c| 1 + descendants(tree, c))
        .sum()
}

fn hline(x0: f32, x1: f32, y: f32, color: Hsla) -> Div {
    let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    div()
        .absolute()
        .left(px(a))
        .top(px(y - 1.))
        .w(px(b - a))
        .h(px(2.))
        .bg(color)
}

fn vline(x: f32, y0: f32, y1: f32, color: Hsla) -> Div {
    let (a, b) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
    div()
        .absolute()
        .left(px(x - 1.))
        .top(px(a))
        .w(px(2.))
        .h(px(b - a))
        .bg(color)
}

fn working(t: &Theme) -> Div {
    div()
        .text_size(text_xs())
        .text_color(t.info_text)
        .child("Working…")
}

/// A full-width panel button; greyed out and inert when disabled.
fn action(
    t: &Theme,
    id: &'static str,
    label: &'static str,
    enabled: bool,
    primary: bool,
) -> gpui::Stateful<Div> {
    let b = match (enabled, primary) {
        (true, true) => button(t, label),
        (true, false) => crate::widgets::button_on(t, label, t.surface, t.border_strong),
        (false, _) => crate::widgets::button_on(t, label, t.surface, t.surface)
            .text_color(t.off)
            .cursor_default(),
    };
    b.id(id)
        .debug_selector(move || id.to_owned())
        .w_full()
        .when(enabled, |d| d.active(|s| s.opacity(0.75)))
}

impl Render for SnapshotManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let count = self.tree.as_ref().map(|t| t.snapshots().len());
        let panel = self.panel(window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_strong)
            .overflow_hidden()
            .font_family(UI_FONT)
            .text_size(text_sm())
            .text_color(t.text)
            .child(
                div()
                    .h(px(42.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Snapshot Manager"),
                    )
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(format!("— {}", self.vm)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("snap-tree")
                            .debug_selector(|| "snap-tree".into())
                            .flex_1()
                            .min_w_0()
                            .bg(t.bg_sunken)
                            .overflow_scrollbar()
                            .child(self.tree_view(cx)),
                    )
                    .child(panel),
            )
            .child(
                div()
                    .h(px(56.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .text_size(text_xs())
                            .child(match count {
                                None => String::new(),
                                Some(0) => "No snapshots yet".into(),
                                Some(1) => "1 snapshot".into(),
                                Some(n) => format!("{n} snapshots"),
                            }),
                    )
                    .child(
                        button(&t, "Close")
                            .id("snap-close")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "snap-close".into())
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                    ),
            )
    }
}
