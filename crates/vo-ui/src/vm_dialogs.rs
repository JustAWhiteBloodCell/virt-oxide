//! Delete and Rename, for a powered-off VM; Type Text, for a running one.

use gpui::{
    ClickEvent, Context, Entity, EventEmitter, FontWeight, IntoElement, ParentElement, Render,
    Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::vm_ops::{DiskChoice, delete_choices, rename_problem};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, checkbox, input_box, primary_button};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteVmEvent {
    /// Delete the VM and these disk images.
    Delete(Vec<String>),
    Cancel,
}

pub struct DeleteVmDialog {
    theme: Theme,
    vm: String,
    /// `None` until the VM's configuration has been read.
    choices: Option<Vec<DiskChoice>>,
}

impl EventEmitter<DeleteVmEvent> for DeleteVmDialog {}

impl DeleteVmDialog {
    /// `xml`: the VM's configuration, or `None` while it's being read
    /// (Delete waits for it, so no disk goes unoffered).
    pub fn new(vm: &str, xml: Option<&str>) -> Self {
        Self {
            theme: Theme::dark(),
            vm: vm.to_owned(),
            choices: xml.map(delete_choices),
        }
    }

    pub fn set_xml(&mut self, xml: &str, cx: &mut Context<Self>) {
        if self.choices.is_none() {
            self.choices = Some(delete_choices(xml));
            cx.notify();
        }
    }

    /// Which disks are ticked, in order.
    pub fn checked(&self) -> Vec<bool> {
        self.choices.iter().flatten().map(|c| c.checked).collect()
    }

    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.choices.as_mut().and_then(|c| c.get_mut(i)) {
            c.checked = !c.checked;
            cx.notify();
        }
    }
}

impl Render for DeleteVmDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let loaded = self.choices.is_some();
        let choices = self.choices.clone().unwrap_or_default();
        let n = choices.iter().filter(|c| c.checked).count();
        let what = match n {
            0 => "The disk images stay where they are.".to_owned(),
            1 => "The ticked disk image is deleted too. This can't be undone.".to_owned(),
            n => format!("The {n} ticked disk images are deleted too. This can't be undone."),
        };
        div()
            .id("delete-dialog")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(14.))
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
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Delete {}?", self.vm)),
            )
            .child(
                div()
                    .text_color(t.text_body)
                    .child("Its configuration and snapshots are removed from the host. ")
                    .child(what),
            )
            .child(
                div()
                    .id("delete-disks")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when(!loaded, |d| {
                        d.child(div().text_color(t.text_muted).child("Reading its disks…"))
                    })
                    .when(loaded && choices.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(t.text_muted)
                                .child("It has no disk images."),
                        )
                    })
                    .children(choices.iter().enumerate().map(|(i, c)| {
                        let id = format!("delete-disk-{i}");
                        div()
                            .id(i)
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(move || id.clone())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .hover(|d| d.bg(t.surface))
                            .on_click(
                                cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(i, cx)),
                            )
                            .child(checkbox(&t, c.checked))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(c.label().to_owned())
                                    .child(
                                        div()
                                            .text_size(text_xs())
                                            .text_color(t.text_muted)
                                            .child(c.detail()),
                                    ),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button(&t, "Cancel")
                            .id("delete-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "delete-cancel".into())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(DeleteVmEvent::Cancel)
                            })),
                    )
                    .child(
                        primary_button(&t, "Delete")
                            .bg(t.fail)
                            .border_color(t.fail)
                            .when(!loaded, |d| d.opacity(0.5))
                            .id("delete-confirm")
                            .debug_selector(|| "delete-confirm".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let Some(choices) = &this.choices else {
                                    return;
                                };
                                let disks = choices
                                    .iter()
                                    .filter(|c| c.checked)
                                    .map(|c| c.path.clone())
                                    .collect();
                                cx.emit(DeleteVmEvent::Delete(disks))
                            })),
                    ),
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameVmEvent {
    Rename(String),
    Cancel,
}

/// Asks for a VM's new name, or for its clone's name.
pub struct RenameVmDialog {
    theme: Theme,
    vm: String,
    /// Names a clone instead of renaming.
    cloning: bool,
    taken: Vec<String>,
    input: Entity<InputState>,
    text: String,
    _sub: Subscription,
}

impl EventEmitter<RenameVmEvent> for RenameVmDialog {}

impl RenameVmDialog {
    /// `taken`: the names of the host's VMs.
    pub fn new(vm: &str, taken: Vec<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(vm.to_owned()));
        let sub = cx.subscribe_in(&input, window, |this, input, ev, _, cx| match ev {
            InputEvent::Change => {
                this.text = input.read(cx).value().to_string();
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => {}
        });
        Self {
            theme: Theme::dark(),
            vm: vm.to_owned(),
            cloning: false,
            taken,
            input,
            text: vm.to_owned(),
            _sub: sub,
        }
    }

    /// Names a clone of `vm`, suggesting a free name.
    pub fn for_clone(
        vm: &str,
        taken: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let names: Vec<&str> = taken.iter().map(String::as_str).collect();
        let suggested = vo_core::vm_ops::clone_name(vm, &names);
        let mut d = Self::new(vm, taken, window, cx);
        d.cloning = true;
        d.set_text(&suggested, window, cx);
        d
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |i, cx| i.set_value(text.to_owned(), window, cx));
        self.text = text.to_owned();
        cx.notify();
    }

    /// Why the typed name won't do, if it won't.
    pub fn problem(&self) -> Option<String> {
        let taken: Vec<&str> = self.taken.iter().map(String::as_str).collect();
        rename_problem(&self.vm, &self.text, &taken)
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.problem().is_none() {
            cx.emit(RenameVmEvent::Rename(self.text.trim().to_owned()));
        }
    }
}

impl Render for RenameVmDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        // Typing the current name isn't worth a warning, only a disabled
        // button.
        let problem = self.problem().filter(|_| self.text.trim() != self.vm);
        let ok = self.problem().is_none();
        div()
            .id("rename-dialog")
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
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.cloning {
                        format!("Clone {}", self.vm)
                    } else {
                        format!("Rename {}", self.vm)
                    }),
            )
            .when(self.cloning, |d| {
                d.child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child("Hard disks are copied. CD/DVD images are shared."),
                )
            })
            .child(
                div()
                    .flex()
                    .child(input_box(&t, "rename-input", self.input.clone())),
            )
            .child(
                div()
                    .id("rename-error")
                    .h(px(16.))
                    .text_size(text_xs())
                    .text_color(t.fail)
                    .children(problem),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button(&t, "Cancel")
                            .id("rename-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "rename-cancel".into())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(RenameVmEvent::Cancel)
                            })),
                    )
                    .child(
                        primary_button(&t, if self.cloning { "Clone" } else { "Rename" })
                            .when(!ok, |d| d.opacity(0.5))
                            .id("rename-confirm")
                            .debug_selector(|| "rename-confirm".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx))),
                    ),
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeTextEvent {
    Type(String),
    Cancel,
}

/// VM > Type Text…: text to type into the guest key by key, starting with
/// what's on the clipboard.
pub struct TypeTextDialog {
    theme: Theme,
    vm: String,
    input: Entity<TextareaState>,
    text: String,
    _sub: Subscription,
}

impl EventEmitter<TypeTextEvent> for TypeTextDialog {}

impl TypeTextDialog {
    pub fn new(vm: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .default_value(text.to_owned())
        });
        let sub = cx.subscribe(&input, |this, input, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.text = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        Self {
            theme: Theme::dark(),
            vm: vm.to_owned(),
            input,
            text: text.to_owned(),
            _sub: sub,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |i, cx| i.set_value(text.to_owned(), window, cx));
        self.text = text.to_owned();
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            cx.emit(TypeTextEvent::Type(self.text.clone()));
        }
    }
}

impl Render for TypeTextDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let n = self.text.chars().filter(|c| *c != '\r').count();
        div()
            .id("type-text-dialog")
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
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Type Text into {}", self.vm)),
            )
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child("Typed into the guest key by key, as on a US keyboard."),
            )
            .child(
                div()
                    .id("type-text-input")
                    .debug_selector(|| "type-text-input".into())
                    .flex_1()
                    .min_h(px(80.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border_strong)
                    .bg(t.bg_sunken)
                    .overflow_hidden()
                    .font_family(crate::theme::MONO_FONT)
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .h(gpui::relative(1.))
                            .text_color(t.text),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(text_xs())
                            .text_color(t.text_muted)
                            .child(match n {
                                1 => "1 character".to_owned(),
                                n => format!("{n} characters"),
                            }),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("type-text-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "type-text-cancel".into())
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(TypeTextEvent::Cancel)
                            })),
                    )
                    .child(
                        primary_button(&t, "Type")
                            .when(n == 0, |d| d.opacity(0.5))
                            .id("type-text-confirm")
                            .debug_selector(|| "type-text-confirm".into())
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx))),
                    ),
            )
    }
}
