//! Small building blocks shared by views.

use gpui::{
    Div, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Stateful, Styled, div,
    prelude::*, px,
};
use gpui_component::input::InputState;

use crate::theme::{MONO_FONT, Theme, text_caps};

/// Status dot for a VM's power state.
pub fn dot(color: Hsla) -> Div {
    div().size(px(8.)).flex_none().rounded_full().bg(color)
}

/// Small uppercase section heading ("LIBRARY", "DEVICES").
pub fn caps_heading(t: &Theme, label: impl Into<SharedString>) -> Div {
    div()
        .text_size(text_caps())
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_muted)
        .child(label.into())
}

/// Monospace text for paths, machine types and XML.
pub fn mono(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .child(text.into())
}

/// A flat bordered button.
pub fn button(t: &Theme, label: impl Into<SharedString>) -> Div {
    div()
        .h(px(32.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(t.border_strong)
        .bg(t.border)
        .text_color(t.text)
        .font_weight(FontWeight::MEDIUM)
        .child(label.into())
}

pub fn primary_button(t: &Theme, label: impl Into<SharedString>) -> Div {
    button(t, label)
        .bg(t.accent_strong)
        .border_color(t.accent)
        .text_color(gpui::white())
}

/// Two-column label/value row used in device lists and detail panels.
pub fn kv_row(
    t: &Theme,
    label_width: f32,
    label: impl Into<SharedString>,
    value: impl IntoElement,
) -> Div {
    div()
        .flex()
        .gap(px(16.))
        .child(
            div()
                .w(px(label_width))
                .flex_none()
                .text_color(t.text_muted)
                .child(label.into()),
        )
        .child(div().flex_1().min_w_0().child(value))
}

/// A radio button's circle.
pub fn radio(t: &Theme, checked: bool) -> impl IntoElement {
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

/// A checkbox's square.
pub fn checkbox(t: &Theme, checked: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .rounded(px(4.))
        .border_1()
        .border_color(if checked { t.accent } else { t.border_strong })
        .flex()
        .items_center()
        .justify_center()
        .when(checked, |d| {
            d.bg(t.accent).child(crate::icons::icon_element(
                crate::icons::Icon::Check,
                12.,
                gpui::white(),
            ))
        })
}

/// A text field drawn like the app's other controls.
pub fn input_box(t: &Theme, id: &'static str, input: Entity<InputState>) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex_1()
        .min_w_0()
        .h(px(30.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .bg(t.bg_sunken)
        .border_1()
        .border_color(t.border_strong)
        .child(input)
}
