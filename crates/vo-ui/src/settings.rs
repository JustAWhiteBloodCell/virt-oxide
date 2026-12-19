//! VM Settings dialog, laid out like VMware's: the hardware list on the left,
//! one page per item on the right, OK and Cancel at the bottom. Nothing
//! reaches the host until OK; the dialog then emits the new definition.

use gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, SharedString, Window, div, prelude::*, px,
};
use vo_core::firmware::{FirmwareCaps, FirmwarePlan, PlanError, plan_firmware_switch};
use vo_core::summary::{device_rows, format_kib};
use vo_model::{Domain, Firmware};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, mono, primary_button};

const MIB: u64 = 1024;
const GIB: u64 = 1024 * 1024;
const MIN_MEMORY_KIB: u64 = 256 * MIB;
const MEMORY_STEP_KIB: u64 = 512 * MIB;
const MAX_VCPUS: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Memory,
    Processors,
    Firmware,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsEvent {
    /// OK with changes: the full new domain XML to define, and the snapshot
    /// to take first when the change is hard to undo.
    Save {
        xml: String,
        snapshot_first: Option<String>,
    },
    /// Cancel, or OK with nothing changed.
    Close,
}

pub struct SettingsDialog {
    theme: Theme,
    domain: Domain,
    caps: FirmwareCaps,
    page: SettingsPage,
    memory_kib: u64,
    vcpus: u32,
    selected: Firmware,
    plan: Result<FirmwarePlan, PlanError>,
    /// Drawn over the main window: no backdrop of its own.
    modal: bool,
}

impl EventEmitter<SettingsEvent> for SettingsDialog {}

impl SettingsDialog {
    pub fn new(domain: Domain, caps: FirmwareCaps, _cx: &mut Context<Self>) -> Self {
        Self {
            theme: Theme::dark(),
            plan: Ok(FirmwarePlan::default()),
            page: SettingsPage::Memory,
            modal: false,
            memory_kib: domain.memory_kib(),
            vcpus: domain.vcpus(),
            selected: domain.firmware(),
            domain,
            caps,
        }
    }

    /// For use as a layer over the main window, which provides the backdrop.
    pub fn modal(mut self) -> Self {
        self.modal = true;
        self
    }

    pub fn domain_name(&self) -> &str {
        self.domain.name()
    }

    pub fn show(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    pub fn page(&self) -> SettingsPage {
        self.page
    }

    pub fn select(&mut self, firmware: Firmware, cx: &mut Context<Self>) {
        self.selected = firmware;
        self.plan = plan_firmware_switch(&self.domain, firmware, &self.caps);
        cx.notify();
    }

    pub fn selected(&self) -> Firmware {
        self.selected
    }

    /// The current plan; an error plan counts as empty.
    pub fn plan(&self) -> FirmwarePlan {
        self.plan.clone().unwrap_or_default()
    }

    pub fn set_memory_kib(&mut self, kib: u64, cx: &mut Context<Self>) {
        self.memory_kib = kib.max(MIN_MEMORY_KIB);
        cx.notify();
    }

    pub fn memory_kib(&self) -> u64 {
        self.memory_kib
    }

    pub fn set_vcpus(&mut self, n: u32, cx: &mut Context<Self>) {
        self.vcpus = n.clamp(1, MAX_VCPUS);
        cx.notify();
    }

    pub fn vcpus(&self) -> u32 {
        self.vcpus
    }

    /// The definition OK would save, or `None` when nothing changed.
    pub fn pending_xml(&self) -> Option<String> {
        let mut d = self.domain.clone();
        if let Ok(plan) = &self.plan {
            plan.apply(&mut d).ok()?;
        }
        if self.memory_kib != self.domain.memory_kib() {
            d.set_memory_kib(self.memory_kib);
        }
        if self.vcpus != self.domain.vcpus() {
            d.set_vcpus(self.vcpus);
        }
        (d != self.domain).then(|| d.to_xml())
    }

    pub fn ok(&mut self, cx: &mut Context<Self>) {
        cx.emit(match self.pending_xml() {
            Some(xml) => SettingsEvent::Save {
                xml,
                snapshot_first: self.plan().snapshot_first,
            },
            None => SettingsEvent::Close,
        });
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::Close);
    }

    fn option(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        checked: bool,
        target: Firmware,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        div()
            .id(id)
            .debug_selector(|| id.to_owned())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
            .child(radio(t, checked))
            .child(div().child(label))
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child(hint),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(target, cx)))
    }

    fn hardware_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let mut rows: Vec<(String, String, Option<SettingsPage>)> = vec![
            (
                "Memory".into(),
                format_kib(self.memory_kib),
                Some(SettingsPage::Memory),
            ),
            (
                "Processors".into(),
                self.vcpus.to_string(),
                Some(SettingsPage::Processors),
            ),
        ];
        rows.extend(
            device_rows(&self.domain)
                .into_iter()
                .filter(|(k, _)| {
                    !["Memory", "Processors", "Firmware", "Machine"].contains(&k.as_str())
                })
                .map(|(k, v)| (k, v, None)),
        );
        rows.push((
            "Firmware".into(),
            self.firmware_tag(),
            Some(SettingsPage::Firmware),
        ));
        div()
            .w(px(280.))
            .flex_none()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_r_1()
            .border_color(t.border)
            .children(rows.into_iter().enumerate().map(|(i, (k, v, page))| {
                let active = page == Some(self.page);
                let id: SharedString = match page {
                    Some(p) => format!("hardware-{}", page_slug(p)).into(),
                    None => format!("hardware-row-{i}").into(),
                };
                let selector = id.to_string();
                div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .flex()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .text_color(if active { gpui::white() } else { t.text_body })
                    .when(active, |d| d.bg(t.selection))
                    .when(page.is_some() && !active, |d| d.hover(|d| d.bg(t.border)))
                    .child(div().flex_none().child(k))
                    .child(
                        div()
                            .truncate()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(v),
                    )
                    .when_some(page, |d, p| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show(p, cx)))
                    })
            }))
    }

    /// A row of `−  value  +` and preset chips, shared by Memory and Processors.
    #[allow(clippy::too_many_arguments)]
    fn stepper(
        &self,
        slug: &'static str,
        label: &'static str,
        value: String,
        presets: &[(u64, &'static str)],
        current: u64,
        on_set: fn(&mut Self, u64, &mut Context<Self>),
        step: (u64, u64),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme;
        let step_button = |id: String, glyph: &'static str, target: u64, cx: &mut Context<Self>| {
            let sel = id.clone();
            button(&t, glyph)
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .w(px(32.))
                .px(px(0.))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on_set(this, target, cx)))
        };
        let (minus, plus) = step;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(170.)).text_color(t.text_muted).child(label))
                    .child(step_button(format!("{slug}-minus"), "−", minus, cx))
                    .child(
                        div()
                            .w(px(110.))
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(t.bg_sunken)
                            .border_1()
                            .border_color(t.border_strong)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    )
                    .child(step_button(format!("{slug}-plus"), "+", plus, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .w(px(170.))
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child("Quick picks"),
                    )
                    .children(presets.iter().map(|&(v, name)| {
                        let id = format!("{slug}-preset-{name}");
                        let sel = id.clone();
                        let on = v == current;
                        div()
                            .id(SharedString::from(id))
                            .debug_selector(move || sel.clone())
                            .h(px(28.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(if on { t.accent } else { t.border_strong })
                            .when(on, |d| d.bg(t.selection).text_color(gpui::white()))
                            .when(!on, |d| d.text_color(t.text_body).hover(|d| d.bg(t.border)))
                            .text_size(text_xs())
                            .child(name)
                            .on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| on_set(this, v, cx)),
                            )
                    })),
            )
    }

    fn next_boot_note(&self, changed: bool) -> Option<impl IntoElement> {
        let t = &self.theme;
        changed.then(|| {
            div()
                .px(px(16.))
                .py(px(12.))
                .rounded(px(10.))
                .bg(t.info_bg)
                .border_1()
                .border_color(t.info_border)
                .text_color(t.info_text)
                .line_height(px(19.))
                .child("Saved to the VM's definition when you click OK. A running guest sees the change at its next power on.")
        })
    }

    fn memory_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let kib = self.memory_kib;
        let presets = [
            (GIB, "1"),
            (2 * GIB, "2"),
            (4 * GIB, "4"),
            (8 * GIB, "8"),
            (16 * GIB, "16"),
            (32 * GIB, "32"),
            (64 * GIB, "64"),
        ];
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Memory"))
            .child(
                div()
                    .text_color(self.theme.text_muted)
                    .child("How much memory this virtual machine gets. Quick picks are in GiB."),
            )
            .child(self.stepper(
                "memory",
                "Memory for this VM",
                format_kib(kib),
                &presets,
                kib,
                |this, v, cx| this.set_memory_kib(v, cx),
                (kib.saturating_sub(MEMORY_STEP_KIB), kib + MEMORY_STEP_KIB),
                cx,
            ))
            .children(self.next_boot_note(kib != self.domain.memory_kib()))
    }

    fn processors_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.vcpus as u64;
        let presets = [(1, "1"), (2, "2"), (4, "4"), (8, "8"), (16, "16")];
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(page_title("Processors"))
            .child(
                div()
                    .text_color(self.theme.text_muted)
                    .child("Virtual CPUs the guest sees. Pinning and topology come with the CPU page's advanced options."),
            )
            .child(self.stepper(
                "cpu",
                "Number of processors",
                self.vcpus.to_string(),
                &presets,
                n,
                |this, v, cx| this.set_vcpus(v as u32, cx),
                (n.saturating_sub(1), n + 1),
                cx,
            ))
            .children(self.next_boot_note(self.vcpus != self.domain.vcpus()))
    }

    fn firmware_tag(&self) -> String {
        let current = self.domain.firmware();
        if current == self.selected {
            current.to_string()
        } else {
            format!("{} → {}", short(current), short(self.selected))
        }
    }

    fn preview(&self) -> Option<impl IntoElement> {
        let t = &self.theme;
        match &self.plan {
            Ok(plan) if plan.is_empty() => None,
            Err(e) => Some(
                div()
                    .p(px(14.))
                    .rounded(px(10.))
                    .bg(t.warn_bg)
                    .border_1()
                    .border_color(t.warn_border)
                    .text_color(t.warn_text)
                    .child(e.to_string())
                    .into_any_element(),
            ),
            Ok(plan) => Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(t.info_bg)
                            .border_1()
                            .border_color(t.info_border)
                            .child(
                                div()
                                    .pb(px(6.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.info_text)
                                    .child("virt-oxide will make these changes when you click OK"),
                            )
                            .children(plan.preview_rows().into_iter().map(|(k, v)| {
                                div()
                                    .flex()
                                    .gap(px(12.))
                                    .py(px(8.))
                                    .border_t_1()
                                    .border_color(t.border)
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .flex_none()
                                            .text_size(text_xs())
                                            .text_color(t.text_muted)
                                            .child(k),
                                    )
                                    .child(mono(v).flex_1().text_color(t.text))
                            })),
                    )
                    .children(plan.warnings.iter().map(|w| {
                        div()
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(t.warn_bg)
                            .border_1()
                            .border_color(t.warn_border)
                            .text_color(t.warn_text)
                            .line_height(px(19.))
                            .child(w.message())
                    }))
                    .into_any_element(),
            ),
        }
    }
}

fn page_title(title: &'static str) -> impl IntoElement {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn page_slug(p: SettingsPage) -> &'static str {
    match p {
        SettingsPage::Memory => "memory",
        SettingsPage::Processors => "processors",
        SettingsPage::Firmware => "firmware",
    }
}

fn short(f: Firmware) -> &'static str {
    match f {
        Firmware::Bios => "BIOS",
        Firmware::Uefi { .. } => "UEFI",
    }
}

fn radio(t: &Theme, checked: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(if checked { t.accent } else { t.border_strong })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| {
            d.child(div().size(px(8.)).rounded_full().bg(t.accent))
        })
}

fn checkbox(t: &Theme, checked: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(if checked { t.accent } else { t.border_strong })
        .when(checked, |d| d.bg(t.accent))
}

impl Render for SettingsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let uefi = matches!(self.selected, Firmware::Uefi { .. });
        let secure_boot = matches!(self.selected, Firmware::Uefi { secure_boot: true });
        let title: SharedString =
            format!("Virtual Machine Settings · {}", self.domain.name()).into();

        let options = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(self.option(
                "firmware-option-uefi",
                "UEFI",
                "recommended for modern guests",
                uefi,
                Firmware::Uefi { secure_boot },
                cx,
            ))
            .child(self.option(
                "firmware-option-bios",
                "BIOS",
                "SeaBIOS, for old guests",
                !uefi,
                Firmware::Bios,
                cx,
            ));

        let sb_target = Firmware::Uefi {
            secure_boot: !secure_boot,
        };
        let secure_boot_row = div()
            .id("firmware-secure-boot")
            .debug_selector(|| "firmware-secure-boot".to_owned())
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(32.))
            .when(!uefi, |d| d.opacity(0.5))
            .child(checkbox(&t, secure_boot))
            .child("Enable Secure Boot")
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child("· Microsoft keys enrolled"),
            )
            .when(uefi, |d| {
                d.on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.select(sb_target, cx)),
                )
            });

        let page = match self.page {
            SettingsPage::Memory => self.memory_page(cx).into_any_element(),
            SettingsPage::Processors => self.processors_page(cx).into_any_element(),
            SettingsPage::Firmware => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(page_title("Firmware"))
                .child(options)
                .child(secure_boot_row)
                .children(self.preview())
                .into_any_element(),
        };
        div()
            .size_full()
            .when(!self.modal, |d| d.bg(t.bg_sunken).p(px(20.)))
            .font_family(UI_FONT)
            .text_size(text_sm())
            .text_color(t.text)
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(42.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .border_b_1()
                            .border_color(t.border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .child(self.hardware_list(cx))
                            .child(div().flex_1().min_w_0().px(px(24.)).py(px(20.)).child(page)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(t.border)
                            .child(button(&t, "Help"))
                            .child(div().flex_1())
                            .child(
                                button(&t, "Cancel")
                                    .id("settings-cancel")
                                    .debug_selector(|| "settings-cancel".into())
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)),
                                    ),
                            )
                            .child(
                                primary_button(&t, "OK")
                                    .id("settings-ok")
                                    .debug_selector(|| "settings-ok".into())
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.ok(cx)),
                                    ),
                            ),
                    ),
            )
    }
}
