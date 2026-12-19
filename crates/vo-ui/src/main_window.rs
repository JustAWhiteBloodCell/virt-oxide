//! The main window: menu bar, toolbar, Library, VM tabs, Summary, status bar.

use gpui::{
    ClickEvent, Context, FocusHandle, FontWeight, Hsla, SharedString, Window, div, prelude::*, px,
};
use vo_core::library::{HostKind, HostNode, HostStatus};
use vo_core::summary::VmSummary;
use vo_model::{Domain, PowerState};

use crate::CloseTab;
use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, dot, kv_row, mono};

struct VmTab {
    name: String,
    state: PowerState,
    summary: VmSummary,
}

pub struct MainWindow {
    theme: Theme,
    hosts: Vec<HostNode>,
    /// Open VM tabs. Index 0 in the tab strip is always Home.
    tabs: Vec<VmTab>,
    /// `None` means Home.
    active: Option<usize>,
    focus: FocusHandle,
}

impl MainWindow {
    pub fn new(hosts: Vec<HostNode>, cx: &mut Context<Self>) -> Self {
        Self {
            theme: Theme::dark(),
            hosts,
            tabs: Vec::new(),
            active: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// Opens (or switches to) the tab for `name`, built from its domain XML.
    pub fn open_vm(&mut self, name: &str, xml: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.name == name) {
            self.active = Some(i);
            cx.notify();
            return;
        }
        let Some((host, state)) = self.find_vm(name) else {
            return;
        };
        let Ok(domain) = Domain::parse(xml) else {
            return;
        };
        let host_label = host_label(host);
        self.tabs.push(VmTab {
            name: name.to_owned(),
            state,
            summary: VmSummary::new(&domain, state, &host_label),
        });
        self.active = Some(self.tabs.len() - 1);
        cx.notify();
    }

    pub fn tab_titles(&self) -> Vec<&str> {
        std::iter::once("Home")
            .chain(self.tabs.iter().map(|t| t.name.as_str()))
            .collect()
    }

    pub fn active_tab_title(&self) -> &str {
        self.active.map_or("Home", |i| self.tabs[i].name.as_str())
    }

    pub fn selected_vm(&self) -> Option<&str> {
        self.active.map(|i| self.tabs[i].name.as_str())
    }

    fn find_vm(&self, name: &str) -> Option<(&HostNode, PowerState)> {
        self.hosts
            .iter()
            .find_map(|h| h.vms.iter().find(|v| v.name == name).map(|v| (h, v.state)))
    }

    fn close_active(&mut self, _: &CloseTab, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active.take() {
            self.tabs.remove(i);
            // Like VMware: focus moves to the tab on the left, Home for the first.
            self.active = i.checked_sub(1);
            cx.notify();
        }
    }

    fn state_color(&self, s: PowerState) -> Hsla {
        match s {
            PowerState::Running => self.theme.ok,
            PowerState::Paused | PowerState::Suspended => self.theme.paused,
            PowerState::ShutOff | PowerState::Crashed => self.theme.off,
        }
    }

    fn menu_bar(&self) -> impl IntoElement {
        let t = &self.theme;
        div()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(18.))
            .bg(t.chrome)
            .border_b_1()
            .border_color(t.border)
            .text_color(t.text_muted)
            .child(
                div()
                    .mr(px(6.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child("virt-oxide"),
            )
            .children(["File", "Edit", "View", "VM", "Tabs", "Help"].map(|m| div().child(m)))
    }

    fn toolbar(&self) -> impl IntoElement {
        let t = &self.theme;
        let tool = |label: &'static str| {
            div()
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_color(t.text_body)
                .child(label)
        };
        let sep = || div().w(px(1.)).h(px(22.)).mx(px(6.)).bg(t.border_strong);
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .py(px(6.))
            .bg(t.surface)
            .border_b_1()
            .border_color(t.border)
            .child(
                tool("Power on")
                    .text_color(t.ok)
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(tool("Suspend"))
            .child(tool("Shut down"))
            .child(sep())
            .child(tool("Snapshot"))
            .child(tool("Snapshot manager"))
            .child(sep())
            .child(tool("Full screen"))
            .child(div().flex_1())
            .child(
                div()
                    .w(px(320.))
                    .h(px(32.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .bg(t.chrome)
                    .border_1()
                    .border_color(t.border_strong)
                    .text_color(t.text_muted)
                    .child("Search VMs, hosts, commands")
                    .child(
                        mono("Ctrl K")
                            .text_size(px(11.))
                            .px(px(6.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(t.border_strong),
                    ),
            )
    }

    fn library(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let selected = self.selected_vm().map(str::to_owned);
        let mut list = div()
            .w(px(260.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(8.))
                    .child(caps_heading(&t, "LIBRARY"))
                    .child(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_body)
                            .child("+ Host"),
                    ),
            );
        for (hi, host) in self.hosts.iter().enumerate() {
            let offline = host.status == HostStatus::Offline;
            let tag = if offline { "offline" } else { host.kind.tag() };
            list = list.child(
                div()
                    .h(px(30.))
                    .px(px(8.))
                    .when(hi > 0, |d| d.mt(px(6.)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if offline { t.text_muted } else { t.text })
                    .child(host.label.clone())
                    .child(
                        div()
                            .text_size(text_xs())
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text_muted)
                            .child(tag),
                    ),
            );
            for vm in &host.vms {
                let is_sel = selected.as_deref() == Some(vm.name.as_str());
                let name = vm.name.clone();
                let xml = xml_for(&host.kind, &vm.name);
                let right: Option<gpui::AnyElement> = if vm.gpu {
                    Some(
                        div()
                            .px(px(5.))
                            .rounded(px(4.))
                            .bg(t.gpu_badge_bg)
                            .text_color(t.gpu_badge_text)
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("GPU")
                            .into_any_element(),
                    )
                } else if vm.state != PowerState::ShutOff {
                    Some(
                        div()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(vm.state.label())
                            .into_any_element(),
                    )
                } else {
                    None
                };
                list = list.child(
                    div()
                        .id(SharedString::from(format!("library-vm-{}", vm.name)))
                        .debug_selector(|| format!("library-vm-{}", vm.name))
                        .h(px(30.))
                        .pl(px(28.))
                        .pr(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .text_color(if is_sel { gpui::white() } else { t.text_body })
                        .when(is_sel, |d| d.bg(t.selection))
                        .hover(|d| d.bg(t.border))
                        .child(dot(self.state_color(vm.state)))
                        .child(div().flex_1().child(vm.name.clone()))
                        .children(right)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_vm(&name, &xml, cx)
                        })),
                );
            }
        }
        list.child(div().flex_1())
    }

    fn tab_strip(&self) -> impl IntoElement {
        let t = &self.theme;
        let tab = |label: String, color: Option<Hsla>, active: bool| {
            div()
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_t(px(6.))
                .text_color(if active { gpui::white() } else { t.text_body })
                .when(active, |d| {
                    d.bg(t.bg).border_1().border_b_0().border_color(t.border)
                })
                .children(color.map(dot))
                .child(label)
                .when(color.is_some(), |d| {
                    d.child(div().text_color(t.off).child("×"))
                })
        };
        div()
            .flex()
            .gap(px(2.))
            .px(px(8.))
            .pt(px(6.))
            .bg(t.panel)
            .border_b_1()
            .border_color(t.border)
            .child(tab("Home".into(), None, self.active.is_none()))
            .children(self.tabs.iter().enumerate().map(|(i, vm)| {
                tab(
                    vm.name.clone(),
                    Some(self.state_color(vm.state)),
                    self.active == Some(i),
                )
            }))
    }

    fn summary(&self, vm: &VmTab) -> impl IntoElement {
        let t = &self.theme;
        let s = &vm.summary;
        let action = |label: &'static str| {
            div()
                .py(px(8.))
                .px(px(10.))
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.link)
                .child(label)
        };
        div()
            .flex_1()
            .flex()
            .gap(px(28.))
            .p(px(24.))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .child(
                        div()
                            .child(div().text_size(px(24.)).font_weight(FontWeight::BOLD).child(s.title.clone()))
                            .child(div().mt(px(4.)).text_size(text_xs()).text_color(t.text_muted).child(s.subtitle.clone())),
                    )
                    .child(div().child(action(s.primary_action)).child(action("Edit virtual machine settings")))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(caps_heading(t, "DEVICES").px(px(16.)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .p(px(4.))
                                    .rounded(px(10.))
                                    .border_1()
                                    .border_color(t.border)
                                    .bg(t.panel)
                                    .children(s.devices.iter().map(|(k, v)| {
                                        kv_row(t, 150., k.clone(), div().text_color(t.text).child(v.clone()))
                                            .py(px(9.))
                                            .px(px(12.))
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(360.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .h(px(220.))
                            .rounded(px(10.))
                            .bg(t.bg_sunken)
                            .border_1()
                            .border_color(t.border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(t.off)
                            .child("No screenshot yet"),
                    )
                    .when(vm.summary.devices.iter().any(|(k, _)| k == "PCI passthrough"), |d| {
                        d.child(
                            div()
                                .p(px(14.))
                                .rounded(px(10.))
                                .bg(t.warn_bg)
                                .border_1()
                                .border_color(t.warn_border)
                                .text_color(t.warn_text)
                                .line_height(px(19.))
                                .child("This VM passes PCI devices through. virt-oxide rebinds them to vfio-pci at power on and back after shutdown."),
                        )
                    }),
            )
    }

    fn home(&self) -> impl IntoElement {
        let t = &self.theme;
        let running: usize = self
            .hosts
            .iter()
            .flat_map(|h| &h.vms)
            .filter(|v| v.state == PowerState::Running)
            .count();
        let total: usize = self.hosts.iter().map(|h| h.vms.len()).sum();
        div()
            .flex_1()
            .p(px(32.))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(
                div()
                    .text_size(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child("Home"),
            )
            .child(
                div()
                    .text_color(t.text_muted)
                    .child(format!("{running} of {total} virtual machines running")),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(button(t, "Create a New Virtual Machine"))
                    .child(button(t, "Open a Virtual Machine"))
                    .child(button(t, "Connect to a Host")),
            )
    }

    fn status_bar(&self) -> impl IntoElement {
        let t = &self.theme;
        let online = self
            .hosts
            .iter()
            .filter(|h| h.status == HostStatus::Connected)
            .count();
        let offline = self.hosts.len() - online;
        div()
            .h(px(28.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap(px(18.))
            .bg(t.chrome)
            .border_t_1()
            .border_color(t.border)
            .text_size(text_xs())
            .text_color(t.text_muted)
            .child(format!("{online} hosts connected · {offline} offline"))
    }
}

fn host_label(host: &HostNode) -> String {
    match host.kind {
        HostKind::System => format!("{} (qemu:///system)", host.label),
        HostKind::Session => format!("{} (qemu:///session)", host.label),
        HostKind::Ssh => host.label.clone(),
    }
}

/// Spike shortcut: library rows look their XML up in the demo fixtures.
/// The real app asks the host's worker thread instead.
fn xml_for(_kind: &HostKind, name: &str) -> String {
    match name {
        "arch-gpu" => crate::fixtures::ARCH_GPU_XML.to_owned(),
        "win11-dev" => crate::fixtures::WIN11_XML.to_owned(),
        other => crate::fixtures::minimal_domain(other),
    }
}

impl Render for MainWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let content = match self.active {
            Some(i) => self.summary(&self.tabs[i]).into_any_element(),
            None => self.home().into_any_element(),
        };
        div()
            .key_context("MainWindow")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::close_active))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_sm())
            .child(self.menu_bar())
            .child(self.toolbar())
            .child(
                div()
                    .flex_1()
                    .flex()
                    .min_h_0()
                    .child(self.library(cx))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(self.tab_strip())
                            .child(content)
                            .child(self.status_bar()),
                    ),
            )
    }
}
