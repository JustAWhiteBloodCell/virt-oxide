//! The Virtual Network Editor (VMware's Edit > Virtual Network Editor): a
//! table of the host's libvirt networks and, below it, the selected one's
//! settings: NAT, routed, host-only, bridged or macvtap, its subnet, DHCP
//! and DHCP reservations. Changes are kept until OK or Apply, which hand
//! the host one plan per changed network (see `vo_core::networks`). When a
//! running network has to restart for a change, the dialog says so first.

use crate::widgets::TabStop as _;
use std::net::Ipv4Addr;
use vo_core::connection::Driver;

use gpui::{
    AnyElement, ClickEvent, Context, Div, Entity, EventEmitter, FontWeight, IntoElement,
    ParentElement, Render, SharedString, Stateful, Styled, Subscription, Window, div, prelude::*,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::networks::{NetworkPlan, Wanted, plan, suggest_new, summary, validate};
use vo_libvirt::{HostNic, NetworkDef};
use vo_model::network::{DhcpHost, Ipv4Subnet, Network, NetworkMode};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, checkbox, dot, input_box, mono, primary_button, radio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkEditorEvent {
    /// Carry these out on the host. `close` when OK had nothing to save;
    /// otherwise the editor sends [`NetworkEditorEvent::Close`] once it's saved.
    Apply {
        plans: Vec<NetworkPlan>,
        deletes: Vec<String>,
        close: bool,
    },
    Cancel,
    /// OK's changes are all saved: close the window.
    Close,
}

/// The connection types offered, as VMware's radio buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeChoice {
    Nat,
    Routed,
    HostOnly,
    Bridged,
    Macvtap,
}

impl ModeChoice {
    fn of(mode: &NetworkMode) -> Option<Self> {
        Some(match mode {
            NetworkMode::Nat { .. } => Self::Nat,
            NetworkMode::Routed { .. } | NetworkMode::Open => Self::Routed,
            NetworkMode::Isolated => Self::HostOnly,
            NetworkMode::Bridge(_) => Self::Bridged,
            NetworkMode::Macvtap(_) => Self::Macvtap,
            NetworkMode::Other(_) => return None,
        })
    }
}

struct Entry {
    /// What the host has; `None` for a network added in this dialog.
    before: Option<NetworkDef>,
    net: Network,
    autostart: bool,
    /// Leave it running after OK (new networks start).
    running: bool,
}

/// Text fields, each written back to the selected network as it changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Subnet,
    RangeStart,
    RangeEnd,
}

pub struct NetworkEditor {
    theme: Theme,
    host: String,
    entries: Vec<Entry>,
    /// Host networks removed in this dialog, and those of them running.
    removed: Vec<String>,
    removed_running: Vec<String>,
    nics: Vec<HostNic>,
    /// The host's hypervisor: bhyve hosts have no macvtap.
    driver: Driver,
    /// What the host says is wrong with its networking, such as pf.
    notes: Vec<String>,
    selected: Option<usize>,
    loaded: bool,
    busy: bool,
    /// Commands sent by the last OK/Apply that the host hasn't answered.
    pending: usize,
    /// Close once `pending` reaches 0, unless something failed.
    closing: bool,
    /// A field that doesn't parse ("10.0.8" as a subnet).
    field_error: Option<String>,
    reservation_error: Option<String>,
    /// An error from the host after Apply.
    host_error: Option<String>,
    inputs: Vec<(Field, Entity<InputState>)>,
    reservation_inputs: [Entity<InputState>; 3],
    /// Fill the fields from the selected network at the next render; with
    /// `true`, the subnet too.
    resync: Option<bool>,
    /// Set while the fields are being filled, so that is not an edit.
    syncing: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<NetworkEditorEvent> for NetworkEditor {}

impl NetworkEditor {
    pub fn new(host: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        let mut inputs = Vec::new();
        for (field, placeholder) in [
            (Field::Name, "Network name"),
            (Field::Subnet, "192.168.100.0/24"),
            (Field::RangeStart, "First address"),
            (Field::RangeEnd, "Last address"),
        ] {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            subs.push(
                cx.subscribe_in(&input, window, move |this, input, ev, _, cx| {
                    if matches!(ev, InputEvent::Change) && !this.syncing {
                        let text = input.read(cx).value().to_string();
                        this.field_changed(field, &text, cx);
                    }
                }),
            );
            inputs.push((field, input));
        }
        let reservation_inputs = [
            "52:54:00:12:34:56",
            "192.168.122.50",
            "Host name (optional)",
        ]
        .map(|p| cx.new(|cx| InputState::new(window, cx).placeholder(p)));
        Self {
            theme: Theme::dark(),
            host: host.to_owned(),
            entries: Vec::new(),
            removed: Vec::new(),
            removed_running: Vec::new(),
            nics: Vec::new(),
            driver: Driver::Qemu,
            notes: Vec::new(),
            selected: None,
            loaded: false,
            busy: false,
            pending: 0,
            closing: false,
            field_error: None,
            reservation_error: None,
            host_error: None,
            inputs,
            reservation_inputs,
            resync: None,
            syncing: false,
            _subs: subs,
        }
    }

    /// The host's hypervisor, which decides the modes on offer.
    pub fn set_driver(&mut self, driver: Driver, cx: &mut Context<Self>) {
        self.driver = driver;
        cx.notify();
    }

    /// What the host says is wrong with its networking.
    pub fn set_notes(&mut self, notes: Vec<String>, cx: &mut Context<Self>) {
        self.notes = notes;
        cx.notify();
    }

    /// The host's networks and NICs. Throws away unsaved edits, keeping the
    /// selection where it can.
    pub fn set_networks(
        &mut self,
        list: Vec<NetworkDef>,
        nics: Vec<HostNic>,
        cx: &mut Context<Self>,
    ) {
        let keep = self.selected_name().map(str::to_owned);
        self.entries = list
            .into_iter()
            .filter_map(|d| {
                let net = Network::parse(&d.xml).ok()?;
                Some(Entry {
                    autostart: d.autostart,
                    running: d.active,
                    before: Some(d),
                    net,
                })
            })
            .collect();
        self.entries.sort_by(|a, b| a.net.name().cmp(b.net.name()));
        self.removed.clear();
        self.removed_running.clear();
        self.nics = nics;
        self.loaded = true;
        self.pending = self.pending.saturating_sub(1);
        if self.pending == 0 {
            self.busy = false;
            if std::mem::take(&mut self.closing) && self.host_error.is_none() {
                cx.emit(NetworkEditorEvent::Close);
            }
        }
        self.selected = keep
            .and_then(|k| self.entries.iter().position(|e| e.net.name() == k))
            .or((!self.entries.is_empty()).then_some(0));
        self.field_error = None;
        self.reservation_error = None;
        self.resync = Some(true);
        cx.notify();
    }

    /// The host refused part of an Apply.
    pub fn set_host_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.closing = false;
        self.host_error = Some(error);
        cx.notify();
    }

    /// What the footer shows in red: a field problem or the host's refusal.
    pub fn error_text(&self) -> Option<String> {
        self.error().or_else(|| self.host_error.clone())
    }

    /// Waiting for the host to answer OK or Apply.
    pub fn is_busy(&self) -> bool {
        self.busy
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected_name()
    }

    fn selected_name(&self) -> Option<&str> {
        self.selected.map(|i| self.entries[i].net.name())
    }

    /// A network as edited so far.
    pub fn network(&self, name: &str) -> Option<&Network> {
        self.entries
            .iter()
            .find(|e| e.net.name() == name)
            .map(|e| &e.net)
    }

    pub fn select(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.entries.iter().position(|e| e.net.name() == name);
        self.select_index(at, window, cx);
    }

    fn select_index(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = at;
        self.field_error = None;
        self.reservation_error = None;
        self.sync_inputs(true, window, cx);
        cx.notify();
    }

    /// Fills the fields from the selected network; the subnet only with
    /// `subnet` (not while it is being typed).
    fn sync_inputs(&mut self, subnet: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let n = &self.entries[i].net;
        let range = n.dhcp_range();
        let values = [
            (Field::Name, Some(n.name().to_owned())),
            (
                Field::Subnet,
                subnet.then(|| n.ipv4().map(|s| s.to_string()).unwrap_or_default()),
            ),
            (
                Field::RangeStart,
                Some(range.map(|r| r.0.to_string()).unwrap_or_default()),
            ),
            (
                Field::RangeEnd,
                Some(range.map(|r| r.1.to_string()).unwrap_or_default()),
            ),
        ];
        self.syncing = true;
        for (field, value) in values {
            let Some(value) = value else { continue };
            if let Some((_, input)) = self.inputs.iter().find(|(f, _)| *f == field) {
                input.update(cx, |i, cx| {
                    if i.value() != value.as_str() {
                        i.set_value(value, window, cx)
                    }
                });
            }
        }
        // An example address inside this subnet, not some other network's.
        let example = n
            .ipv4()
            .map(|s| {
                let o = s.network().octets();
                format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3].saturating_add(50))
            })
            .unwrap_or_default();
        self.reservation_inputs[1].update(cx, |i, cx| i.set_placeholder(example, window, cx));
        self.syncing = false;
    }

    fn input(&self, field: Field) -> Entity<InputState> {
        self.inputs
            .iter()
            .find(|(f, _)| *f == field)
            .map(|(_, i)| i.clone())
            .expect("every field has an input")
    }

    pub fn set_subnet_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        self.input(Field::Subnet)
            .update(cx, |i, cx| i.set_value(text.to_owned(), window, cx));
        self.syncing = false;
        self.field_changed(Field::Subnet, text, cx);
    }

    fn field_changed(&mut self, field: Field, text: &str, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.field_error = None;
        match field {
            Field::Name => {
                if self.entries[i].before.is_none() {
                    self.entries[i].net.set_name(text.trim());
                }
            }
            Field::Subnet => match text.parse::<Ipv4Subnet>() {
                Ok(s) => {
                    self.entries[i].net.set_ipv4(Some(s));
                    self.resync = Some(false);
                }
                Err(e) => self.field_error = Some(format!("{e}.")),
            },
            Field::RangeStart | Field::RangeEnd => {
                let read = |f| self.input(f).read(cx).value().trim().to_owned();
                let (start, end) = if field == Field::RangeStart {
                    (text.trim().to_owned(), read(Field::RangeEnd))
                } else {
                    (read(Field::RangeStart), text.trim().to_owned())
                };
                match (start.parse::<Ipv4Addr>(), end.parse::<Ipv4Addr>()) {
                    (Ok(s), Ok(e)) => self.entries[i].net.set_dhcp_range(s, e),
                    _ => {
                        self.field_error = Some(
                            "Write the DHCP range as two addresses, like 192.168.100.2.".into(),
                        )
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn set_mode(&mut self, choice: ModeChoice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let others: Vec<Network> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, e)| e.net.clone())
            .collect();
        let net = &mut self.entries[i].net;
        let old = net.mode();
        let dev = match &old {
            NetworkMode::Nat { dev } | NetworkMode::Routed { dev } => dev.clone(),
            _ => None,
        };
        let mode = match choice {
            ModeChoice::Nat => NetworkMode::Nat { dev },
            ModeChoice::Routed => NetworkMode::Routed { dev },
            ModeChoice::HostOnly => NetworkMode::Isolated,
            ModeChoice::Bridged => match &old {
                NetworkMode::Bridge(b) => NetworkMode::Bridge(b.clone()),
                _ => NetworkMode::Bridge(String::new()),
            },
            ModeChoice::Macvtap => match &old {
                NetworkMode::Macvtap(d) => NetworkMode::Macvtap(d.clone()),
                _ => NetworkMode::Macvtap(String::new()),
            },
        };
        net.set_mode(&mode);
        // Leaving a host bridge or NIC: libvirt needs its own bridge and
        // subnet again.
        if mode.has_subnet() && !old.has_subnet() {
            let fresh = suggest_new(&others);
            net.set_bridge(fresh.bridge().unwrap_or("virbr0"));
            net.set_ipv4(fresh.ipv4());
            net.set_dhcp(true);
        }
        self.field_error = None;
        self.sync_inputs(true, window, cx);
        cx.notify();
    }

    /// Uses host interface `nic` for a bridged or macvtap network.
    pub fn pick_nic(&mut self, nic: &str, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let net = &mut self.entries[i].net;
        match net.mode() {
            NetworkMode::Bridge(_) => net.set_mode(&NetworkMode::Bridge(nic.to_owned())),
            NetworkMode::Macvtap(_) => net.set_mode(&NetworkMode::Macvtap(nic.to_owned())),
            _ => return,
        }
        cx.notify();
    }

    pub fn set_dhcp(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.entries[i].net.set_dhcp(on);
            self.sync_inputs(false, window, cx);
            cx.notify();
        }
    }

    pub fn set_running(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.entries[i].running = on;
            cx.notify();
        }
    }

    pub fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.entries[i].autostart = on;
            cx.notify();
        }
    }

    pub fn add_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all: Vec<Network> = self.entries.iter().map(|e| e.net.clone()).collect();
        self.entries.push(Entry {
            before: None,
            net: suggest_new(&all),
            autostart: true,
            running: true,
        });
        self.select_index(Some(self.entries.len() - 1), window, cx);
    }

    pub fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        let e = self.entries.remove(i);
        if let Some(b) = &e.before {
            self.removed.push(e.net.name().to_owned());
            if b.active {
                self.removed_running.push(e.net.name().to_owned());
            }
        }
        let next = (!self.entries.is_empty()).then_some(0);
        self.select_index(next, window, cx);
    }

    pub fn add_reservation(
        &mut self,
        mac: &str,
        ip: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(i) = self.selected else {
            return Err("Pick a network first.".into());
        };
        let mac = mac.trim().to_ascii_lowercase();
        let is_mac = mac.split(':').count() == 6
            && mac
                .split(':')
                .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
        if !is_mac {
            return Err(format!(
                "“{mac}” is not a MAC address like 52:54:00:12:34:56."
            ));
        }
        let ip: Ipv4Addr = ip
            .trim()
            .parse()
            .map_err(|_| format!("“{}” is not an IPv4 address.", ip.trim()))?;
        let net = &mut self.entries[i].net;
        if let Some(s) = net.ipv4().filter(|s| !s.contains(ip)) {
            return Err(format!("{ip} is outside {s}."));
        }
        if net.dhcp_hosts().iter().any(|h| h.ip == ip) {
            return Err(format!("{ip} is already reserved."));
        }
        let name = name.trim();
        net.add_dhcp_host(&DhcpHost {
            mac: Some(mac),
            name: (!name.is_empty()).then(|| name.to_owned()),
            ip,
        });
        cx.notify();
        Ok(())
    }

    pub fn remove_reservation(&mut self, ip: Ipv4Addr, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.entries[i].net.remove_dhcp_host(ip);
            cx.notify();
        }
    }

    fn others(&self, i: usize) -> Vec<Network> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, e)| e.net.clone())
            .collect()
    }

    fn check(&self, i: usize) -> Result<(), String> {
        let e = &self.entries[i];
        validate(&e.net, &self.others(i), e.before.is_none())
    }

    /// Why OK can't go ahead now, for the selected network.
    pub fn error(&self) -> Option<String> {
        if let Some(e) = &self.field_error {
            return Some(e.clone());
        }
        self.selected.and_then(|i| self.check(i).err())
    }

    /// What saving will do to running VMs, if anything.
    pub fn warning(&self) -> Option<String> {
        let plans = self.plans();
        let names = |f: fn(&NetworkPlan) -> bool| -> Vec<String> {
            plans
                .iter()
                .filter(|p| f(p))
                .map(|p| p.name.clone())
                .collect()
        };
        let restarts = names(|p| p.restart);
        let stops = names(|p| p.stop);
        let mut out = Vec::new();
        if !stops.is_empty() {
            out.push(format!(
                "Saving stops {}. VMs on {} lose their network.",
                join(&stops),
                if stops.len() == 1 { "it" } else { "them" }
            ));
        }
        if !restarts.is_empty() {
            out.push(format!(
                "Saving restarts {}. Running VMs on {} lose their network until they are powered off and on again.",
                join(&restarts),
                if restarts.len() == 1 { "it" } else { "them" }
            ));
        }
        if !self.removed_running.is_empty() {
            out.push(format!(
                "Removing {} disconnects the VMs on it.",
                join(&self.removed_running)
            ));
        }
        (!out.is_empty()).then(|| out.join(" "))
    }

    /// One plan per changed network.
    pub fn plans(&self) -> Vec<NetworkPlan> {
        self.entries
            .iter()
            .map(|e| {
                let want = Wanted {
                    running: e.running,
                    autostart: e.autostart,
                };
                plan(e.before.as_ref(), &e.net, want)
            })
            .filter(|p| !p.is_empty())
            .collect()
    }

    pub fn ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(true, window, cx);
    }

    pub fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(false, window, cx);
    }

    fn submit(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.field_error.is_some() {
            return;
        }
        if let Some(bad) = (0..self.entries.len()).find(|&i| self.check(i).is_err()) {
            if self.selected != Some(bad) {
                self.select_index(Some(bad), window, cx);
            }
            return;
        }
        let plans = self.plans();
        let deletes = self.removed.clone();
        let count = plans.len() + deletes.len();
        self.host_error = None;
        if count > 0 {
            self.busy = true;
            self.pending = count;
            self.closing = close;
        }
        cx.emit(NetworkEditorEvent::Apply {
            plans,
            deletes,
            close: close && count == 0,
        });
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(NetworkEditorEvent::Cancel);
    }

    fn table(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let cols: [(&str, f32); 6] = [
            ("Name", 150.),
            ("Type", 100.),
            ("External connection", 170.),
            ("Host connection", 130.),
            ("DHCP", 80.),
            ("Subnet", 160.),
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
            .children(cols.iter().map(|(label, w)| cell(*w).child(*label)));
        let rows = self.entries.iter().enumerate().map(|(i, e)| {
            let s = summary(&e.net);
            let on = self.selected == Some(i);
            let running = e.before.as_ref().is_some_and(|b| b.active);
            let name = e.net.name().to_owned();
            let id = format!("net-row-{name}");
            let sel = id.clone();
            let status = if e.before.is_none() {
                t.accent
            } else if running {
                t.ok
            } else {
                t.off
            };
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                .child(
                    cell(cols[0].1)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(dot(status))
                        .child(div().truncate().child(name)),
                )
                .child(cell(cols[1].1).child(s.kind))
                .child(cell(cols[2].1).child(s.external))
                .child(cell(cols[3].1).child(s.host))
                .child(cell(cols[4].1).child(if s.dhcp { "Enabled" } else { "—" }))
                .child(cell(cols[5].1).child(if s.subnet == "—" {
                    div().child(s.subnet)
                } else {
                    mono(s.subnet)
                }))
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.select_index(Some(i), window, cx)
                }))
        });
        div()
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
                    .id("net-table")
                    .debug_selector(|| "net-table".into())
                    .h(px(4. * 32.))
                    .overflow_y_scrollbar()
                    .children(rows)
                    .when(self.loaded && self.entries.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(12.))
                                .text_color(t.text_muted)
                                .child("This host has no virtual networks."),
                        )
                    })
                    .when(!self.loaded, |d| {
                        d.child(
                            div()
                                .p(px(12.))
                                .text_color(t.text_muted)
                                .child("Reading networks…"),
                        )
                    }),
            )
    }

    fn mode_option(
        &self,
        choice: ModeChoice,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        current: Option<ModeChoice>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        div()
            .id(id)
            .group(crate::widgets::CHOICE)
            .cursor_pointer()
            .debug_selector(move || id.to_owned())
            .flex()
            .gap(px(10.))
            .items_start()
            .cursor_pointer()
            .items_center()
            .child(radio(&t, current == Some(choice)))
            .child(div().w(px(84.)).flex_none().child(label))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .truncate()
                    .child(hint),
            )
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.set_mode(choice, window, cx)
            }))
    }

    fn nic_chips(&self, mode: &NetworkMode, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let (current, bridges) = match mode {
            NetworkMode::Bridge(b) => (b.as_str(), true),
            NetworkMode::Macvtap(d) => (d.as_str(), false),
            _ => return None,
        };
        let mut names: Vec<&str> = self
            .nics
            .iter()
            .filter(|n| {
                if bridges {
                    !n.physical && is_host_bridge(&n.name)
                } else {
                    n.physical
                }
            })
            .map(|n| n.name.as_str())
            .collect();
        // Only when the host's interfaces are known: an empty list may just
        // mean they couldn't be read.
        let missing = bridges
            && !current.is_empty()
            && !self.nics.is_empty()
            && self.nics.iter().all(|n| n.name != current);
        if !current.is_empty() && !names.contains(&current) {
            names.push(current);
        }
        let chips = names.into_iter().map(|name| {
            let on = name == current;
            let id = format!("net-nic-{name}");
            let sel = id.clone();
            let owned = name.to_owned();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(13.))
                .border_1()
                .border_color(if on { t.accent } else { t.border_strong })
                .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                .cursor_pointer()
                .child(mono(name.to_owned()))
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.pick_nic(&owned, cx)))
        });
        let empty = if bridges && self.driver == Driver::Bhyve {
            "No bridges on this host. Create one first: in /etc/rc.conf, cloned_interfaces=\"bridge0\" and ifconfig_bridge0=\"addm em0 up\" with your wired card for em0."
        } else if bridges {
            "No bridges on this host. Create one (for example br0 on your wired card) first."
        } else {
            "No network cards found on this host."
        };
        let chips: Vec<_> = chips.collect();
        Some(
            div()
                .pl(px(26.))
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .when(chips.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(empty),
                    )
                })
                .children(chips)
                .when(missing, |d| {
                    d.child(
                        div()
                            .id("net-missing-bridge")
                            .debug_selector(|| "net-missing-bridge".into())
                            .w_full()
                            .text_size(text_xs())
                            .text_color(t.warn_text)
                            .child(format!(
                                "This host has no bridge named {current}. VMs on this network won't start until it does."
                            )),
                    )
                }),
        )
    }

    fn field(&self, label: &'static str, field: Field, id: &'static str) -> Div {
        let t = self.theme;
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .w(px(96.))
                    .flex_none()
                    .text_color(t.text_muted)
                    .child(label),
            )
            .child(input_box(&t, id, self.input(field)))
    }

    fn details(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(i) = self.selected else {
            return div()
                .id("net-details")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.text_muted)
                .child(if self.loaded {
                    "Add a network to get started."
                } else {
                    ""
                })
                .into_any_element();
        };
        let e = &self.entries[i];
        let n = &e.net;
        let mode = n.mode();
        let current = ModeChoice::of(&mode);
        let is_new = e.before.is_none();
        let name_row = if is_new {
            self.field("Name", Field::Name, "net-name")
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(n.name().to_owned()),
                )
                .child(div().text_color(t.text_muted).text_size(text_xs()).child(
                    match e.before.as_ref().map(|b| b.active) {
                        Some(true) => "running",
                        _ => "stopped",
                    },
                ))
                .into_any_element()
        };
        let left = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(caps_heading(&t, "CONNECTION"))
            .child(name_row)
            .child(self.mode_option(
                ModeChoice::Nat,
                "net-mode-nat",
                "NAT",
                "Share the host's IP address",
                current,
                cx,
            ))
            .child(self.mode_option(
                ModeChoice::Routed,
                "net-mode-routed",
                "Routed",
                "Own subnet, routed by the host",
                current,
                cx,
            ))
            .child(self.mode_option(
                ModeChoice::HostOnly,
                "net-mode-hostonly",
                "Host-only",
                "Private to the VMs and the host",
                current,
                cx,
            ))
            .child(self.mode_option(
                ModeChoice::Bridged,
                "net-mode-bridged",
                "Bridged",
                "Join the LAN through a host bridge",
                current,
                cx,
            ))
            .children(
                matches!(mode, NetworkMode::Bridge(_))
                    .then(|| self.nic_chips(&mode, cx))
                    .flatten(),
            )
            .when(self.driver.has_macvtap() || current == Some(ModeChoice::Macvtap), |d| {
                d.child(self.mode_option(
                    ModeChoice::Macvtap,
                    "net-mode-macvtap",
                    "Macvtap",
                    "Straight onto a network card; the host can't reach them",
                    current,
                    cx,
                ))
            })
            .children(
                matches!(mode, NetworkMode::Macvtap(_))
                    .then(|| self.nic_chips(&mode, cx))
                    .flatten(),
            )
            .when(current.is_none(), |d| {
                d.child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.warn_text)
                        .child(format!(
                            "This network uses libvirt's “{}” mode, which the editor leaves as it is.",
                            mode.label()
                        )),
                )
            });
        let autostart = e.autostart;
        let running = e.running;
        let right = div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(caps_heading(&t, "ADDRESSES"))
            .when(!mode.has_subnet(), |d| {
                d.child(div().text_color(t.text_muted).child(
                    "VMs get their addresses from your LAN's router, like any other device on it.",
                ))
            })
            .when(mode.has_subnet(), |d| {
                let host = match (n.ipv4(), n.bridge()) {
                    (Some(s), Some(b)) => format!("The host is {} on {b}.", s.address()),
                    _ => String::new(),
                };
                let dhcp = n.dhcp_range().is_some();
                d.child(self.field("Subnet", Field::Subnet, "net-subnet"))
                    .child(
                        div()
                            .pl(px(106.))
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(host),
                    )
                    .child(
                        div()
                            .id("net-dhcp")
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(|| "net-dhcp".into())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(checkbox(&t, dhcp))
                            .child("Give VMs addresses with DHCP")
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_dhcp(!dhcp, window, cx)
                            })),
                    )
                    .when(dhcp, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .w(px(96.))
                                        .flex_none()
                                        .text_color(t.text_muted)
                                        .child("Range"),
                                )
                                .child(input_box(
                                    &t,
                                    "net-range-start",
                                    self.input(Field::RangeStart),
                                ))
                                .child(div().text_color(t.text_muted).child("to"))
                                .child(input_box(&t, "net-range-end", self.input(Field::RangeEnd))),
                        )
                        .child(self.reservations(n, cx))
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .child(
                        div()
                            .id("net-running")
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(|| "net-running".into())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(checkbox(&t, running))
                            .child("Running")
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_running(!running, cx)
                            })),
                    )
                    .child(
                        div()
                            .id("net-autostart")
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(|| "net-autostart".into())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .cursor_pointer()
                            .child(checkbox(&t, autostart))
                            .child("Start with the host")
                            .tab_ring()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_autostart(!autostart, cx)
                            })),
                    ),
            );
        div()
            .id("net-details")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .gap(px(28.))
            .child(left)
            .child(right)
            .into_any_element()
    }

    fn reservations(&self, n: &Network, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let rows = n.dhcp_hosts().into_iter().map(|h| {
            let id = format!("net-reservation-remove-{}", h.ip);
            let sel = id.clone();
            let ip = h.ip;
            div()
                .h(px(26.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(text_xs())
                .child(
                    div()
                        .w(px(130.))
                        .child(mono(h.mac.clone().unwrap_or_default())),
                )
                .child(div().w(px(110.)).child(mono(h.ip.to_string())))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(t.text_body)
                        .child(h.name.clone().unwrap_or_default()),
                )
                .child(
                    div()
                        .id(SharedString::from(id))
                        .debug_selector(move || sel.clone())
                        .px(px(6.))
                        .rounded(px(4.))
                        .text_color(t.text_muted)
                        .hover(|d| d.bg(t.border).text_color(t.text))
                        .cursor_pointer()
                        .child("Remove")
                        .tab_ring()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.remove_reservation(ip, cx)
                        })),
                )
        });
        let [mac, ip, name] = self.reservation_inputs.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_color(t.text_muted).child("Reserved addresses"))
            .children(rows)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(input_box(&t, "net-res-mac", mac).w(px(150.)).flex_none())
                    .child(input_box(&t, "net-res-ip", ip).w(px(120.)).flex_none())
                    .child(input_box(&t, "net-res-name", name))
                    .child(
                        button(&t, "Reserve")
                            .id("net-reserve")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "net-reserve".into())
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let [m, i, n] = this
                                    .reservation_inputs
                                    .clone()
                                    .map(|e| e.read(cx).value().to_string());
                                match this.add_reservation(&m, &i, &n, cx) {
                                    Ok(()) => {
                                        this.reservation_error = None;
                                        for input in this.reservation_inputs.clone() {
                                            input.update(cx, |s, cx| s.set_value("", window, cx));
                                        }
                                    }
                                    Err(e) => this.reservation_error = Some(e),
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.reservation_error.clone(), |d, e| {
                d.child(div().text_size(text_xs()).text_color(t.warn_text).child(e))
            })
    }
}

/// Bridges the user made (br0, bridge0), not libvirt's own (virbr*) or the
/// taps and container plumbing that also show up as virtual devices.
fn is_host_bridge(name: &str) -> bool {
    ![
        "virbr", "vnet", "tap", "veth", "docker", "lo", "ifb", "macvtap", "tun", "wg",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

fn join(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

impl Render for NetworkEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        if let Some(subnet) = self.resync.take() {
            self.sync_inputs(subnet, window, cx);
        }
        let t = self.theme;
        let error = self.error_text();
        let warning = self.warning();
        let can_ok = error.is_none() && !self.busy;
        let footer_note = match (&error, &warning) {
            (Some(e), _) => Some((e.clone(), false)),
            (None, Some(w)) => Some((w.clone(), true)),
            _ => None,
        };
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
                            .child("Virtual Network Editor"),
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
                    .flex_col()
                    .gap(px(12.))
                    .p(px(16.))
                    .child(self.table(cx))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button(&t, "Add Network")
                                    .id("net-add")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "net-add".into())
                                    .cursor_pointer()
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.add_network(window, cx)
                                    })),
                            )
                            .child(
                                button(&t, "Remove Network")
                                    .id("net-remove")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "net-remove".into())
                                    .cursor_pointer()
                                    .when(self.selected.is_none(), |d| d.text_color(t.off))
                                    .tab_ring()
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.remove_selected(window, cx)
                                    })),
                            ),
                    )
                    .children(self.notes.iter().enumerate().map(|(i, note)| {
                        let id = format!("net-host-note-{i}");
                        let sel = id.clone();
                        div()
                            .id(SharedString::from(id))
                            .debug_selector(move || sel.clone())
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .bg(t.warn_bg)
                            .border_color(t.warn_border)
                            .text_color(t.warn_text)
                            .text_size(text_xs())
                            .child(note.clone())
                    }))
                    .child(div().h(px(1.)).bg(t.border))
                    .child(self.details(cx)),
            )
            .child(
                div()
                    .min_h(px(56.))
                    .px(px(16.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .id("net-note")
                            .debug_selector(|| "net-note".into())
                            .flex_1()
                            .min_w_0()
                            .text_size(text_xs())
                            .children(footer_note.map(|(text, warn)| {
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(6.))
                                    .border_1()
                                    .bg(t.warn_bg)
                                    .border_color(t.warn_border)
                                    .text_color(t.warn_text)
                                    .when(warn, |d| d.font_weight(FontWeight::MEDIUM))
                                    .line_clamp(3)
                                    .child(text)
                            }))
                            .when(self.busy, |d| {
                                d.child(div().text_color(t.info_text).child("Saving…"))
                            }),
                    )
                    .child(
                        primary_button(&t, "OK")
                            .id("net-ok")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "net-ok".into())
                            .w(px(84.))
                            .when(!can_ok, |d| d.opacity(0.5))
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.ok(window, cx)),
                            ),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("net-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "net-cancel".into())
                            .w(px(84.))
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                    )
                    .child(
                        button(&t, "Apply")
                            .id("net-apply")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "net-apply".into())
                            .w(px(84.))
                            .when(!can_ok, |d| d.text_color(t.off))
                            .cursor_pointer()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.apply(window, cx)
                            })),
                    ),
            )
    }
}
