//! Set Up 3D Acceleration: a wizard that gets a host ready for virgl and
//! Venus. Check lists what the host has and lacks (QEMU's GL display
//! package, virglrenderer's render server, a Vulkan driver, the GPU's
//! permissions, SELinux or AppArmor; libvirt's seccomp sandbox is handled
//! per VM and never changed on the host); Review
//! shows the commands that fix it, which run as root; Done reads the host
//! again and says what's left.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, ClipboardItem, Context, EventEmitter, FontWeight, IntoElement, ParentElement,
    Render, SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::host_3d::{Probe, State, Step, StepId, anything_to_fix, fix_script, steps};

use crate::theme::{MONO_FONT, Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, primary_button};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host3dPage {
    /// What the host has and lacks.
    Check,
    /// The commands that fix it.
    Review,
    /// What they did.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host3dEvent {
    /// Run this script as root on the host.
    Apply(String),
    /// Read the host again.
    Recheck,
    Close,
}

pub struct Host3dDialog {
    theme: Theme,
    host: String,
    /// On this computer (pkexec asks for the password), not over ssh.
    local: bool,
    /// Why it opened, when a VM couldn't power on.
    reason: Option<String>,
    /// `None` while the host is being read.
    probe: Option<Result<Probe, String>>,
    page: Host3dPage,
    /// The script sent, while it runs.
    applying: bool,
    /// What running it gave: `Err` with what went wrong.
    applied: Option<Result<(), String>>,
    copied: bool,
}

impl EventEmitter<Host3dEvent> for Host3dDialog {}

impl Host3dDialog {
    pub fn new(host: String, local: bool, reason: Option<String>) -> Self {
        Self {
            theme: Theme::dark(),
            host,
            local,
            reason,
            probe: None,
            page: Host3dPage::Check,
            applying: false,
            applied: None,
            copied: false,
        }
    }

    /// Esc: Cancel or Close where the page has it. Review has neither (Back
    /// and Set Up), so Esc leaves it be, above all while the fix runs.
    pub fn escape(&mut self, cx: &mut Context<Self>) {
        if self.page != Host3dPage::Review {
            cx.emit(Host3dEvent::Close);
        }
    }

    pub fn page(&self) -> Host3dPage {
        self.page
    }

    /// Goes to Review, as Next does.
    pub fn show_review(&mut self, cx: &mut Context<Self>) {
        self.go(Host3dPage::Review, cx);
    }

    /// The host's steps, once it's been read.
    pub fn steps(&self) -> Vec<Step> {
        match &self.probe {
            Some(Ok(p)) => steps(p),
            _ => Vec::new(),
        }
    }

    /// The commands Review shows and Apply runs.
    pub fn script(&self) -> Option<String> {
        match &self.probe {
            Some(Ok(p)) => Some(fix_script(p)),
            _ => None,
        }
    }

    pub fn set_probe(&mut self, probe: Result<Probe, String>, cx: &mut Context<Self>) {
        self.probe = Some(probe);
        cx.notify();
    }

    /// The fix ran: on success, what the host has now.
    pub fn set_applied(&mut self, result: Result<Probe, String>, cx: &mut Context<Self>) {
        self.applying = false;
        self.copied = false;
        self.page = Host3dPage::Done;
        match result {
            Ok(p) => {
                self.probe = Some(Ok(p));
                self.applied = Some(Ok(()));
            }
            Err(e) => self.applied = Some(Err(e)),
        }
        cx.notify();
    }

    fn go(&mut self, page: Host3dPage, cx: &mut Context<Self>) {
        self.page = page;
        self.copied = false;
        cx.notify();
    }

    fn step_rows(&self, steps: Vec<Step>) -> impl IntoElement {
        let t = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(steps.into_iter().map(move |s| {
                let (mark, color, tag) = match s.state {
                    State::Ready => ("✓", t.ok, ""),
                    State::Needed => ("●", t.accent, "setup fixes this"),
                    State::Unknown if s.fix.is_some() => ("?", t.paused, "setup makes sure"),
                    State::Unknown => ("?", t.text_muted, "checked after setup"),
                    State::Blocked => ("✕", t.fail, "can't be fixed here"),
                };
                let id = format!("host3d-step-{}", s.id.slug());
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id.clone())
                    .flex()
                    .flex_none()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(14.))
                            .flex_none()
                            .text_color(color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(mark),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(s.title))
                                    .child(
                                        div()
                                            .text_size(text_xs())
                                            .text_color(t.text_muted)
                                            .child(tag),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_body)
                                    .child(s.detail),
                            ),
                    )
            }))
    }

    fn mono_box(&self, id: &'static str, text: String) -> impl IntoElement {
        let t = self.theme;
        // The rounded box stays put; the text scrolls inside it.
        div()
            .debug_selector(move || id.to_owned())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(6.))
            .bg(t.bg_sunken)
            .overflow_hidden()
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px(px(12.))
                    .py(px(8.))
                    .font_family(MONO_FONT)
                    .text_size(text_xs())
                    .whitespace_normal()
                    .children(
                        text.lines()
                            .map(|l| div().min_h(px(14.)).child(l.to_owned()))
                            .collect::<Vec<_>>(),
                    ),
            )
    }

    fn check_page(&self, cx: &mut Context<Self>) -> (gpui::AnyElement, Vec<gpui::AnyElement>) {
        let t = self.theme;
        let steps = self.steps();
        let fixable = anything_to_fix(&steps);
        let blocked = steps.iter().any(|s| s.state == State::Blocked);
        let venus_blocked = steps
            .iter()
            .any(|s| s.id == StepId::Venus && s.state == State::Blocked);
        let body = match &self.probe {
            None => div()
                .text_color(t.text_muted)
                .child(format!("Checking {}…", self.host))
                .into_any_element(),
            Some(Err(e)) => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_color(t.fail).child("Couldn't check this host."))
                .child(div().text_size(text_xs()).text_color(t.text_body).child(e.clone()))
                .into_any_element(),
            Some(Ok(_)) => div()
                .id("host3d-steps")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(self.step_rows(steps))
                .child(
                    div()
                        .id("host3d-summary")
                        .debug_selector(|| "host3d-summary".into())
                        .text_color(t.text_body)
                        .child(if fixable {
                            "Next shows the commands that set this up. They run as root."
                        } else if venus_blocked {
                            "This host can't run Venus. virgl (OpenGL) works with what's here."
                        } else if blocked {
                            "The rest is in place, but what's marked ✕ has to be sorted on the host itself."
                        } else {
                            "Everything 3D needs is in place on this host."
                        }),
                )
                .into_any_element(),
        };
        let mut buttons = vec![
            button(&t, if fixable { "Cancel" } else { "Close" })
                .id("host3d-close")
                .debug_selector(|| "host3d-close".into())
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Host3dEvent::Close)))
                .into_any_element(),
            button(&t, "Check Again")
                .id("host3d-recheck")
                .debug_selector(|| "host3d-recheck".into())
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.probe = None;
                    cx.emit(Host3dEvent::Recheck);
                    cx.notify();
                }))
                .into_any_element(),
        ];
        if fixable {
            buttons.push(
                primary_button(&t, "Next")
                    .id("host3d-next")
                    .debug_selector(|| "host3d-next".into())
                    .active(|s| s.opacity(0.75))
                    .tab_ring()
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.go(Host3dPage::Review, cx)),
                    )
                    .into_any_element(),
            );
        }
        (body, buttons)
    }

    fn review_page(&self, cx: &mut Context<Self>) -> (gpui::AnyElement, Vec<gpui::AnyElement>) {
        let t = self.theme;
        let script = self.script().unwrap_or_default();
        let how = if self.local {
            "These commands run as root on this computer: you'll be asked for your password."
        } else {
            "These commands run as root on the host, with sudo over ssh. sudo can't ask for a password over ssh: if it wants one, Set Up stops and says how to run them in a terminal instead."
        };
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(crate::widgets::venus_security_notice(&t, "host3d"))
            .child(div().text_color(t.text_body).child(how))
            .child(self.mono_box("host3d-script", script.clone()))
            .when(self.applying, |d| {
                d.child(
                    div()
                        .id("host3d-applying")
                        .debug_selector(|| "host3d-applying".into())
                        .text_color(t.info_text)
                        .child(if self.local {
                            "Setting up… approve the password prompt if one is showing."
                        } else {
                            "Setting up…"
                        }),
                )
            })
            .into_any_element();
        let copy = script.clone();
        let buttons = vec![
            button(&t, "Back")
                .id("host3d-back")
                .debug_selector(|| "host3d-back".into())
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go(Host3dPage::Check, cx)))
                .into_any_element(),
            self.copy_button(copy, cx).into_any_element(),
            primary_button(
                &t,
                if self.applying {
                    "Setting Up…"
                } else {
                    "Set Up"
                },
            )
            .id("host3d-apply")
            .debug_selector(|| "host3d-apply".into())
            .when(self.applying, |d| d.opacity(0.55))
            .active(|s| s.opacity(0.75))
            .tab_ring()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.applying {
                    return;
                }
                this.applying = true;
                cx.emit(Host3dEvent::Apply(script.clone()));
                cx.notify();
            }))
            .into_any_element(),
        ];
        (body, buttons)
    }

    fn done_page(&self, cx: &mut Context<Self>) -> (gpui::AnyElement, Vec<gpui::AnyElement>) {
        let t = self.theme;
        let body = match &self.applied {
            Some(Err(e)) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .id("host3d-failed")
                        .debug_selector(|| "host3d-failed".into())
                        .text_color(t.fail)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Setup didn't finish."),
                )
                .child(self.mono_box("host3d-error", e.clone()))
                .into_any_element(),
            _ => {
                let steps = self.steps();
                let left = steps.iter().any(|s| s.state != State::Ready);
                div()
                    .id("host3d-result")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .id("host3d-done")
                            .debug_selector(|| "host3d-done".into())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if left {
                                "Setup ran. This is the host now:"
                            } else {
                                "Done. Power the VM on again to use 3D."
                            }),
                    )
                    .child(self.step_rows(steps))
                    .into_any_element()
            }
        };
        let failed = matches!(self.applied, Some(Err(_)));
        let mut buttons = vec![
            button(&t, "Back")
                .id("host3d-back")
                .debug_selector(|| "host3d-back".into())
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.applied = None;
                    this.go(Host3dPage::Check, cx)
                }))
                .into_any_element(),
        ];
        if failed {
            let copy = self.script().unwrap_or_default();
            buttons.push(self.copy_button(copy, cx).into_any_element());
            buttons.push(
                button(&t, "Check Again")
                    .id("host3d-recheck")
                    .debug_selector(|| "host3d-recheck".into())
                    .active(|s| s.opacity(0.75))
                    .tab_ring()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.applied = None;
                        this.probe = None;
                        this.go(Host3dPage::Check, cx);
                        cx.emit(Host3dEvent::Recheck);
                    }))
                    .into_any_element(),
            );
        }
        buttons.push(
            primary_button(&t, "Close")
                .id("host3d-close")
                .debug_selector(|| "host3d-close".into())
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Host3dEvent::Close)))
                .into_any_element(),
        );
        (body, buttons)
    }

    /// Copy Commands: puts `script` on the clipboard.
    fn copy_button(&self, script: String, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        button(
            &self.theme,
            if self.copied {
                "Copied"
            } else {
                "Copy Commands"
            },
        )
        .id("host3d-copy")
        .debug_selector(|| "host3d-copy".into())
        .active(|s| s.opacity(0.75))
        .tab_ring()
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(script.clone()));
            this.copied = true;
            cx.notify();
        }))
    }
}

impl Render for Host3dDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let (body, buttons) = match self.page {
            Host3dPage::Check => self.check_page(cx),
            Host3dPage::Review => self.review_page(cx),
            Host3dPage::Done => self.done_page(cx),
        };
        let crumb = |page: Host3dPage, text: &'static str| {
            div()
                .text_size(text_xs())
                .when(self.page == page, |d| {
                    d.text_color(t.text).font_weight(FontWeight::SEMIBOLD)
                })
                .when(self.page != page, |d| d.text_color(t.text_muted))
                .child(text)
        };
        div()
            .id("host3d")
            .debug_selector(|| "host3d".into())
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(22.))
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .rounded(px(12.))
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_sm())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Set Up 3D Acceleration"),
                            )
                            .child(
                                div()
                                    .text_size(text_xs())
                                    .text_color(t.text_muted)
                                    .child(format!("virgl and Venus on {}", self.host)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(6.))
                            .child(crumb(Host3dPage::Check, "1 Check"))
                            .child(crumb(Host3dPage::Review, "2 Review"))
                            .child(crumb(Host3dPage::Done, "3 Done")),
                    ),
            )
            .when_some(
                self.reason
                    .clone()
                    .filter(|_| self.page == Host3dPage::Check),
                |d, r| {
                    d.child(
                        div()
                            .id("host3d-reason")
                            .debug_selector(|| "host3d-reason".into())
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.warn_border)
                            .bg(t.warn_bg)
                            .text_color(t.warn_text)
                            .text_size(text_xs())
                            .child(r),
                    )
                },
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button(&t, "Help")
                            .id("host3d-help")
                            .debug_selector(|| "host3d-help".into())
                            .active(|s| s.opacity(0.75))
                            .tab_ring()
                            .on_click(|_, _, cx| cx.open_url(vo_core::host_3d::SETUP_DOCS_URL)),
                    )
                    .child(div().flex_1())
                    .children(buttons),
            )
    }
}
