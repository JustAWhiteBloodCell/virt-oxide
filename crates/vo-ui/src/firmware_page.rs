//! VM Settings, Firmware page: pick BIOS or UEFI and see exactly what will
//! change before clicking OK.

use gpui::{ClickEvent, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use vo_core::firmware::{FirmwareCaps, FirmwarePlan, PlanError, plan_firmware_switch};
use vo_core::summary::device_rows;
use vo_model::{Domain, Firmware};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, mono, primary_button};

pub struct FirmwarePage {
    theme: Theme,
    domain: Domain,
    caps: FirmwareCaps,
    selected: Firmware,
    plan: Result<FirmwarePlan, PlanError>,
}

impl FirmwarePage {
    pub fn new(domain: Domain, caps: FirmwareCaps, _cx: &mut Context<Self>) -> Self {
        let selected = domain.firmware();
        Self {
            theme: Theme::dark(),
            plan: Ok(FirmwarePlan::default()),
            domain,
            caps,
            selected,
        }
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

    fn hardware_list(&self) -> impl IntoElement {
        let t = &self.theme;
        let mut rows: Vec<(String, String)> = device_rows(&self.domain)
            .into_iter()
            .filter(|(k, _)| k != "Firmware" && k != "Machine")
            .collect();
        rows.push(("Firmware".into(), self.firmware_tag()));
        div()
            .w(px(280.))
            .flex_none()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_r_1()
            .border_color(t.border)
            .children(rows.into_iter().map(|(k, v)| {
                let active = k == "Firmware";
                div()
                    .flex()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .text_color(if active { gpui::white() } else { t.text_body })
                    .when(active, |d| d.bg(t.selection))
                    .child(div().flex_none().child(k))
                    .child(
                        div()
                            .truncate()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(v),
                    )
            }))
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

impl Render for FirmwarePage {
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

        div()
            .size_full()
            .bg(t.bg_sunken)
            .p(px(20.))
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
                            .child(self.hardware_list())
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(24.))
                                    .py(px(20.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(16.))
                                    .child(
                                        div()
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Firmware"),
                                    )
                                    .child(options)
                                    .child(secure_boot_row)
                                    .children(self.preview()),
                            ),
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
                            .child(button(&t, "Cancel"))
                            .child(primary_button(&t, "OK")),
                    ),
            )
    }
}
