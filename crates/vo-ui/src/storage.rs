//! The Virtual Storage Manager: the host's storage pools on the left, the
//! selected pool's disk images on the right with the VMs that use each, and
//! the disk tools VMware keeps in its Disk Utilities (expand, compact) plus
//! new disk, convert and delete. Every tool is checked first (see
//! `vo_core::storage`), so a disk in use or under a snapshot is never
//! changed; the host does the work and answers with the new listing.

use gpui::{
    ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, prelude::*, px, relative,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::host::StorageView;
use vo_core::storage::{
    DiskUser, StorageOp, check_compact, check_copy, check_delete, check_expand, check_new,
    converted_name, human_bytes, parse_size,
};
use vo_libvirt::{PoolInfo, VolumeInfo};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, dot, input_box, mono, primary_button, radio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageEvent {
    /// Carry this out on the host.
    Run(StorageOp),
    Close,
}

/// The tool open under the disk list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    New,
    Expand,
    Convert,
    Compact,
    Delete,
}

const GIB: u64 = 1 << 30;
const ROW_H: f32 = 32.;

pub struct StorageManager {
    theme: Theme,
    host: String,
    view: StorageView,
    loaded: bool,
    pool: Option<String>,
    volume: Option<String>,
    tool: Option<Tool>,
    /// What the name and size fields hold.
    name_text: String,
    size_text: String,
    format: String,
    name_input: Entity<InputState>,
    size_input: Entity<InputState>,
    /// Copy `name_text` and `size_text` into the fields at the next render
    /// (setting a field needs the window).
    fill: bool,
    filling: bool,
    busy: bool,
    host_error: Option<String>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<StorageEvent> for StorageManager {}

impl StorageManager {
    pub fn new(host: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("disk.qcow2"));
        let size_input = cx.new(|cx| InputState::new(window, cx).placeholder("40 GiB"));
        let subs = vec![
            cx.subscribe_in(&name_input, window, |this, input, ev, _, cx| {
                if matches!(ev, InputEvent::Change) && !this.filling {
                    let text = input.read(cx).value().to_string();
                    this.set_name_text(&text, cx);
                }
            }),
            cx.subscribe_in(&size_input, window, |this, input, ev, _, cx| {
                if matches!(ev, InputEvent::Change) && !this.filling {
                    let text = input.read(cx).value().to_string();
                    this.set_size_text(&text, cx);
                }
            }),
        ];
        Self {
            theme: Theme::dark(),
            host: host.to_owned(),
            view: StorageView::default(),
            loaded: false,
            pool: None,
            volume: None,
            tool: None,
            name_text: String::new(),
            size_text: String::new(),
            format: "qcow2".into(),
            name_input,
            size_input,
            fill: false,
            filling: false,
            busy: false,
            host_error: None,
            _subs: subs,
        }
    }

    /// The host's storage, which also ends a wait for a tool. Keeps the
    /// pool and disk picked where they still exist.
    pub fn set_storage(&mut self, view: StorageView, cx: &mut Context<Self>) {
        self.view = view;
        self.loaded = true;
        self.busy = false;
        self.tool = None;
        if !self
            .pool
            .as_ref()
            .is_some_and(|p| self.view.pools.iter().any(|x| &x.name == p))
        {
            self.pool = self.view.pools.first().map(|p| p.name.clone());
        }
        if !self
            .volume
            .as_ref()
            .is_some_and(|v| self.volumes().iter().any(|x| &x.name == v))
        {
            self.volume = None;
        }
        cx.notify();
    }

    /// The host refused a tool.
    pub fn set_host_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.host_error = Some(error);
        cx.notify();
    }

    pub fn pool(&self) -> Option<&str> {
        self.pool.as_deref()
    }

    pub fn volume(&self) -> Option<&str> {
        self.volume.as_deref()
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn name_text(&self) -> &str {
        &self.name_text
    }

    pub fn select_pool(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.pool.as_deref() != Some(name) {
            self.pool = Some(name.to_owned());
            self.volume = None;
            self.tool = None;
        }
        self.host_error = None;
        cx.notify();
    }

    pub fn select_volume(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.volume.as_deref() != Some(name) {
            self.volume = Some(name.to_owned());
            if self.tool != Some(Tool::New) {
                self.tool = None;
            }
        }
        self.host_error = None;
        cx.notify();
    }

    /// Opens a tool, filling its fields with a sensible start.
    pub fn start(&mut self, tool: Tool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let vol = self.selected_volume().cloned();
        if tool != Tool::New && vol.is_none() {
            return;
        }
        self.host_error = None;
        self.tool = Some(tool);
        match tool {
            Tool::New => {
                self.format = self.formats_here()[0].into();
                self.name_text = self.free_name(&self.format);
                self.size_text = "40 GiB".into();
            }
            Tool::Expand => {
                let cap = vol.map_or(0, |v| v.capacity);
                // The next 10 GiB step up.
                let next = (cap / GIB / 10 + 1) * 10 * GIB;
                self.size_text = human_bytes(next);
            }
            Tool::Convert => {
                let v = vol.expect("checked");
                let other = if v.format == "qcow2" { "raw" } else { "qcow2" };
                self.format = if self.formats_here().contains(&other) {
                    other
                } else {
                    self.formats_here()[0]
                }
                .into();
                self.name_text = if self.block_pool() {
                    format!("{}-{}", v.name, self.format)
                } else {
                    converted_name(&v.name, &self.format)
                };
            }
            Tool::Compact | Tool::Delete => {}
        }
        self.fill = true;
        cx.notify();
    }

    pub fn cancel_tool(&mut self, cx: &mut Context<Self>) {
        self.tool = None;
        cx.notify();
    }

    /// As if typed into the name field.
    pub fn set_name_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.name_text = text.to_owned();
        self.host_error = None;
        cx.notify();
    }

    /// As if typed into the size field.
    pub fn set_size_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.size_text = text.to_owned();
        self.host_error = None;
        cx.notify();
    }

    /// Picks qcow2 or raw, renaming `x.qcow2` to `x.raw` and back.
    pub fn set_format(&mut self, format: &str, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.format, format.to_owned());
        if self.name_text.ends_with(&format!(".{old}")) {
            self.name_text = converted_name(&self.name_text, format);
            self.fill = true;
        }
        cx.notify();
    }

    fn pool_info(&self) -> Option<&PoolInfo> {
        let p = self.pool.as_ref()?;
        self.view.pools.iter().find(|x| &x.name == p)
    }

    fn volumes(&self) -> &[VolumeInfo] {
        self.pool
            .as_ref()
            .and_then(|p| self.view.volumes.get(p))
            .map_or(&[], Vec::as_slice)
    }

    fn selected_volume(&self) -> Option<&VolumeInfo> {
        let v = self.volume.as_ref()?;
        self.volumes().iter().find(|x| &x.name == v)
    }

    fn users(&self, vol: &VolumeInfo) -> &[DiskUser] {
        self.view.users.get(&vol.path).map_or(&[], Vec::as_slice)
    }

    /// The formats a disk in the selected pool can have: raw only on a
    /// block device pool (ZFS, LVM).
    fn formats_here(&self) -> &'static [&'static str] {
        vo_core::storage::formats_for(self.pool_info().map_or("dir", |p| p.kind.as_str()))
    }

    fn block_pool(&self) -> bool {
        self.pool_info()
            .is_some_and(|p| vo_core::storage::holds_block_devices(&p.kind))
    }

    fn free_name(&self, format: &str) -> String {
        let block = self.block_pool();
        (1..)
            .map(|i| {
                if block {
                    format!("disk{i}")
                } else {
                    format!("disk{i}.{format}")
                }
            })
            .find(|n| !self.volumes().iter().any(|v| &v.name == n))
            .expect("a free name exists")
    }

    /// What's wrong with the open tool, or the host's last refusal.
    pub fn error(&self) -> Option<String> {
        if let Some(e) = &self.host_error {
            return Some(e.clone());
        }
        self.check().err()
    }

    /// The operation the open tool would run, if it may.
    fn check(&self) -> Result<Option<StorageOp>, String> {
        let Some(tool) = self.tool else {
            return Ok(None);
        };
        let Some(pool) = self.pool_info() else {
            return Ok(None);
        };
        let size = || parse_size(&self.size_text).ok_or("Write a size like 40 GiB.".to_owned());
        let name = self.name_text.trim().to_owned();
        if tool == Tool::New {
            let capacity = size()?;
            check_new(&name, capacity, &self.format, self.volumes(), pool)?;
            return Ok(Some(StorageOp::Create {
                pool: pool.name.clone(),
                name,
                capacity,
                format: self.format.clone(),
            }));
        }
        let Some(vol) = self.selected_volume() else {
            return Ok(None);
        };
        let users = self.users(vol);
        let (p, v) = (pool.name.clone(), vol.name.clone());
        Ok(Some(match tool {
            Tool::New => unreachable!("handled above"),
            Tool::Expand => {
                let capacity = size()?;
                check_expand(vol, capacity, users)?;
                StorageOp::Expand {
                    pool: p,
                    name: v,
                    capacity,
                }
            }
            Tool::Convert => {
                check_copy(vol, &name, &self.format, self.volumes(), pool, users)?;
                StorageOp::Copy {
                    pool: p,
                    name: v,
                    new_name: name,
                    format: self.format.clone(),
                }
            }
            Tool::Compact => {
                check_compact(vol, pool, users)?;
                StorageOp::Compact { pool: p, name: v }
            }
            Tool::Delete => {
                check_delete(vol, users)?;
                StorageOp::Delete { pool: p, name: v }
            }
        }))
    }

    /// Runs the open tool, if its checks pass.
    pub fn go(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.host_error = None;
        if let Ok(Some(op)) = self.check() {
            if let StorageOp::Create { name, .. } | StorageOp::Copy { new_name: name, .. } = &op {
                // Show the new disk picked once it's there.
                self.volume = Some(name.clone());
            }
            self.busy = true;
            cx.emit(StorageEvent::Run(op));
        }
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(StorageEvent::Close);
    }

    fn pools_column(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let items = self.view.pools.iter().map(|p| {
            let on = self.pool.as_deref() == Some(p.name.as_str());
            let id = format!("sto-pool-{}", p.name);
            let sel = id.clone();
            let name = p.name.clone();
            let used = if p.capacity > 0 {
                (p.allocation as f32 / p.capacity as f32).clamp(0., 1.)
            } else {
                0.
            };
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .px(px(10.))
                .py(px(8.))
                .rounded(px(6.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.selection))
                .when(!on, |d| d.hover(|d| d.bg(t.border)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(dot(if p.active { t.ok } else { t.off }))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if on { gpui::white() } else { t.text })
                                .child(p.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .child(p.kind.clone()),
                        ),
                )
                .children(p.path.clone().map(|path| {
                    mono(path)
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .truncate()
                }))
                .child(
                    div().h(px(6.)).rounded(px(3.)).bg(t.bg_sunken).child(
                        div()
                            .h_full()
                            .w(relative(used))
                            .rounded(px(3.))
                            .bg(t.accent),
                    ),
                )
                .child(
                    div()
                        .text_size(text_xs())
                        .text_color(if on { t.text_body } else { t.text_muted })
                        .child(if p.active {
                            format!(
                                "{} free of {}",
                                human_bytes(p.available),
                                human_bytes(p.capacity)
                            )
                        } else {
                            "Not running".into()
                        }),
                )
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select_pool(&name, cx)),
                )
        });
        div()
            .w(px(232.))
            .flex_none()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .border_r_1()
            .border_color(t.border)
            .child(caps_heading(&t, "STORAGE POOLS"))
            .children(items)
    }

    fn table(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let cols: [(&str, f32); 4] = [
            ("Format", 60.),
            ("Size", 72.),
            ("On disk", 72.),
            ("Used by", 214.),
        ];
        let cell = |w: f32| div().w(px(w)).flex_none().truncate();
        let header = div()
            .h(px(30.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(t.border)
            .text_size(text_xs())
            .text_color(t.text_muted)
            .child(div().flex_1().min_w_0().child("Name"))
            .children(cols.iter().map(|(label, w)| cell(*w).child(*label)));
        let rows = self.volumes().iter().map(|v| {
            let on = self.volume.as_deref() == Some(v.name.as_str());
            let id = format!("sto-vol-{}", v.name);
            let sel = id.clone();
            let name = v.name.clone();
            let users = self.users(v);
            let used_by = match users {
                [] => div().text_color(t.text_muted).child("—"),
                [u, rest @ ..] => div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(dot(if u.running { t.ok } else { t.off }))
                    .child(div().truncate().child(if u.backing {
                        format!("{} (snapshot)", u.vm)
                    } else {
                        u.vm.clone()
                    }))
                    .when(!rest.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(t.text_muted)
                                .child(format!("+{}", rest.len())),
                        )
                    }),
            };
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .h(px(ROW_H))
                .flex_none()
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                .child(div().flex_1().min_w_0().truncate().child(v.name.clone()))
                .child(cell(cols[0].1).child(if v.format.is_empty() {
                    "—".to_owned()
                } else {
                    v.format.clone()
                }))
                .child(cell(cols[1].1).child(human_bytes(v.capacity)))
                .child(cell(cols[2].1).child(human_bytes(v.allocation)))
                .child(cell(cols[3].1).child(used_by))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select_volume(&name, cx)),
                )
        });
        let empty = self.loaded && self.volumes().is_empty();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .bg(t.bg_sunken)
            .overflow_hidden()
            .child(header)
            .child(
                div()
                    .id("sto-table")
                    .debug_selector(|| "sto-table".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scrollbar()
                    .children(rows)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .p(px(12.))
                                .text_color(t.text_muted)
                                .child("This pool has no disks yet."),
                        )
                    })
                    .when(!self.loaded, |d| {
                        d.child(div().p(px(12.)).text_color(t.text_muted).child("Loading…"))
                    }),
            )
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let has_vol = self.selected_volume().is_some();
        let tool_button =
            |label: &'static str, id: &'static str, tool: Tool, needs_vol: bool| {
                let off = needs_vol && !has_vol;
                let on = self.tool == Some(tool);
                button(&t, label)
                    .id(id)
                    .active(|s| s.opacity(0.75))
                    .debug_selector(move || id.to_owned())
                    .cursor_pointer()
                    .when(off, |d| d.text_color(t.off))
                    .when(on, |d| d.border_color(t.accent))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.start(tool, window, cx)
                    }))
            };
        div()
            .flex()
            .gap(px(8.))
            .child(tool_button("New Disk", "sto-new", Tool::New, false))
            .child(div().w(px(8.)))
            .child(tool_button("Expand…", "sto-expand", Tool::Expand, true))
            .child(tool_button("Convert…", "sto-convert", Tool::Convert, true))
            .child(tool_button("Compact…", "sto-compact", Tool::Compact, true))
            .child(tool_button("Delete…", "sto-delete", Tool::Delete, true))
    }

    fn field(&self, label: &str, id: &'static str, input: &Entity<InputState>) -> Div {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(label.to_owned()),
            )
            .child(input_box(&t, id, input.clone()).max_w(px(320.)))
    }

    fn formats(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let option = |format: &'static str, hint: &'static str| {
            let on = self.format == format;
            let id = if format == "raw" {
                "sto-fmt-raw"
            } else {
                "sto-fmt-qcow2"
            };
            div()
                .id(id)
                .group(crate::widgets::CHOICE)
                .cursor_pointer()
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .child(radio(&t, on))
                .child(div().w(px(48.)).child(format))
                .child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child(hint),
                )
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_format(format, cx)),
                )
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(84.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child("Format"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(24.))
                    .when(!self.block_pool(), |d| {
                        d.child(option("qcow2", "Grows as it fills; snapshots"))
                    })
                    .child(option(
                        "raw",
                        if self.block_pool() {
                            "The only format a ZFS or LVM volume holds"
                        } else {
                            "Full size up front; a little faster"
                        },
                    )),
            )
    }

    fn tool_panel(&self, tool: Tool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let vol = self.selected_volume();
        let vol_name = vol.map(|v| v.name.clone()).unwrap_or_default();
        let pool = self.pool.clone().unwrap_or_default();
        let note = |text: String| {
            div()
                .text_size(text_xs())
                .text_color(t.text_muted)
                .child(text)
        };
        let (title, go_label, body): (String, &str, Vec<Div>) = match tool {
            Tool::New => (
                format!("New disk in {pool}"),
                "Create",
                vec![
                    self.field("Name", "sto-name", &self.name_input),
                    self.field("Size", "sto-size", &self.size_input),
                    self.formats(cx),
                ],
            ),
            Tool::Expand => (
                format!(
                    "Expand {vol_name} ({})",
                    human_bytes(vol.map_or(0, |v| v.capacity))
                ),
                "Expand",
                vec![
                    self.field("New size", "sto-size", &self.size_input),
                    note("The guest still has to grow its partition into the new space.".into()),
                ],
            ),
            Tool::Convert => (
                format!("Convert {vol_name}"),
                "Convert",
                vec![
                    self.formats(cx),
                    self.field("New name", "sto-name", &self.name_input),
                    note(
                        "This makes a converted copy. VMs keep using the original until you \
                         switch them in VM Settings."
                            .into(),
                    ),
                ],
            ),
            Tool::Compact => (
                format!("Compact {vol_name}"),
                "Compact",
                vec![note(format!(
                    "Rewrites the disk without the space it no longer uses. It takes {} on \
                     disk now and needs that much free while it works.",
                    human_bytes(vol.map_or(0, |v| v.allocation))
                ))],
            ),
            Tool::Delete => (
                format!("Delete {vol_name}?"),
                "Delete",
                vec![note(format!(
                    "Its {} of data is gone for good.",
                    human_bytes(vol.map_or(0, |v| v.allocation))
                ))],
            ),
        };
        let error = self.error();
        let can_go = error.is_none() && !self.busy;
        div()
            .flex_none()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .bg(t.panel)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .id("sto-error")
                            .debug_selector(|| "sto-error".into())
                            .flex_1()
                            .min_w_0()
                            .text_size(text_xs())
                            .children(error.map(|e| {
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .bg(t.warn_bg)
                                    .border_color(t.warn_border)
                                    .text_color(t.warn_text)
                                    .line_clamp(2)
                                    .child(e)
                            }))
                            .when(self.busy, |d| {
                                d.child(div().text_color(t.info_text).child("Working…"))
                            }),
                    )
                    .child(
                        primary_button(&t, go_label)
                            .id("sto-go")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "sto-go".into())
                            .min_w(px(84.))
                            .when(!can_go, |d| d.opacity(0.5))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go(cx))),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("sto-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "sto-cancel".into())
                            .w(px(84.))
                            .cursor_pointer()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_tool(cx)),
                            ),
                    ),
            )
    }
}

impl Render for StorageManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        if std::mem::take(&mut self.fill) {
            self.filling = true;
            let (name, size) = (self.name_text.clone(), self.size_text.clone());
            self.name_input
                .update(cx, |i, cx| i.set_value(name, window, cx));
            self.size_input
                .update(cx, |i, cx| i.set_value(size, window, cx));
            self.filling = false;
        }
        let t = self.theme;
        // A host error with no tool open shows in the footer.
        let footer_error = self
            .tool
            .is_none()
            .then(|| self.host_error.clone())
            .flatten();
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
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Virtual Storage Manager"),
                    )
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(format!("— {}", self.host)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.pools_column(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .child(self.table(cx))
                            .child(self.actions(cx))
                            .children(self.tool.map(|tool| self.tool_panel(tool, cx))),
                    ),
            )
            .child(
                div()
                    .h(px(56.))
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .id("sto-note")
                            .debug_selector(|| "sto-note".into())
                            .flex_1()
                            .min_w_0()
                            .text_size(text_xs())
                            .children(
                                footer_error
                                    .map(|e| div().text_color(t.warn_text).line_clamp(2).child(e)),
                            )
                            .when(self.busy && self.tool.is_none(), |d| {
                                d.child(div().text_color(t.info_text).child("Working…"))
                            }),
                    )
                    .child(
                        button(&t, "Close")
                            .id("sto-close")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "sto-close".into())
                            .w(px(84.))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                    ),
            )
    }
}
