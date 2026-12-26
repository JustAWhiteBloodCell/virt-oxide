//! Small building blocks shared by views.

use gpui::{
    Div, Entity, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Stateful, Styled, div,
    prelude::*, px,
};
use gpui_component::input::InputState;
use gpui_component::scroll::ScrollableElement as _;

use crate::theme::{MONO_FONT, Theme, text_caps};

/// A control Tab and Shift+Tab reach in a dialog. Enter or Space presses
/// it, and it shows a ring while it has the keyboard (not after a click).
///
/// A click leaves the keyboard where it was: a control that goes away when
/// clicked (Rename, Add) would otherwise take it along, and Esc with it.
pub trait TabStop: InteractiveElement + Styled {
    fn tab_ring(self) -> Self {
        self.tab_index(0)
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
            .focus_visible(|s| {
                s.shadow(vec![gpui::BoxShadow {
                    color: gpui::rgb(0x4f8cff).into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                    inset: true,
                }])
            })
    }
}

impl<T: InteractiveElement + Styled> TabStop for T {}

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
/// The group a clickable row with a radio or checkbox joins, so the box
/// lights up while the pointer is anywhere on the row.
pub const CHOICE: &str = "choice";

pub fn button(t: &Theme, label: impl Into<SharedString>) -> Div {
    styled_button(t, label, t.border, t.border_strong, t.border_strong, t.text)
}

/// A secondary button on `bg` that turns `hover` under the pointer (the
/// same colour for one that does nothing).
pub fn button_on(t: &Theme, label: impl Into<SharedString>, bg: Hsla, hover: Hsla) -> Div {
    styled_button(t, label, bg, hover, t.border_strong, t.text)
}

pub fn primary_button(t: &Theme, label: impl Into<SharedString>) -> Div {
    styled_button(t, label, t.accent_strong, t.accent, t.accent, gpui::white())
}

/// A button that lightens under the pointer. Hover can only be set once
/// on an element, so each kind of button passes its own colours here.
fn styled_button(
    _t: &Theme,
    label: impl Into<SharedString>,
    bg: Hsla,
    hover: Hsla,
    border: Hsla,
    text: Hsla,
) -> Div {
    div()
        .h(px(32.))
        .px(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(text)
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.into())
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
        .group_hover(CHOICE, |s| s.border_color(t.accent))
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
        .group_hover(CHOICE, |s| s.border_color(t.accent))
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

/// The box Help opens above a dialog page: what the page is for and what
/// its choices mean.
pub fn help_panel(t: &Theme, id: &'static str, title: &str, text: &'static str) -> Div {
    div()
        .debug_selector(move || id.to_owned())
        .mb(px(16.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(8.))
        .bg(t.info_bg)
        .border_1()
        .border_color(t.info_border)
        .text_color(t.text_body)
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.info_text)
                .child(SharedString::from(title.to_owned())),
        )
        .children(text.split("\n\n").map(|para| div().child(para)))
}

/// One entry in a [`dropdown`]: its element id, the name shown, and
/// optional detail shown dimmer beside it.
pub struct Choice {
    pub id: String,
    pub label: String,
    pub detail: Option<String>,
    pub on: bool,
}

/// A box showing `current` that, while `open`, has `choices` in a list
/// over it (the list's top row covers the box, so clicking the box again
/// shuts it). `toggle` runs for a click on the box, `close` for a press
/// anywhere outside the list, `pick` with the index of the chosen entry.
/// The box is `id`, the scrolling list `{id}-list`.
#[allow(clippy::too_many_arguments)]
pub fn dropdown(
    t: &Theme,
    id: &str,
    current: String,
    open: bool,
    choices: Vec<Choice>,
    toggle: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    close: impl Fn(&gpui::MouseDownEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    pick: impl Fn(&usize, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let t = *t;
    let face = |id: String, border: Hsla| {
        let sel = id.clone();
        div()
            .id(SharedString::from(id))
            .debug_selector(move || sel.clone())
            .h(px(28.))
            .w(px(280.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(t.bg_sunken)
            .text_color(t.text)
            .cursor_pointer()
            .hover(|d| d.bg(t.border))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(current.clone()),
            )
            .child(div().flex_none().text_color(t.text_muted).child("▾"))
    };
    let toggle = std::rc::Rc::new(toggle);
    let shut = toggle.clone();
    let root = div().relative().child(
        face(id.to_owned(), t.border_strong)
            .tab_ring()
            .on_click(move |e, w, cx| toggle(e, w, cx)),
    );
    if !open {
        return root;
    }
    let pick = std::rc::Rc::new(pick);
    let list_id = format!("{id}-list");
    let sel = list_id.clone();
    let list = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .p(px(4.))
        .m(px(-5.))
        .bg(t.panel)
        .border_1()
        .border_color(t.border_strong)
        .rounded(px(8.))
        .shadow_lg()
        .occlude()
        .on_mouse_down_out(close)
        .child(
            face(format!("{id}-open"), t.accent)
                .tab_ring()
                .on_click(move |e, w, cx| shut(e, w, cx)),
        )
        .child(
            // The list's viewport, which its scrollbar runs down.
            div().debug_selector(move || sel.clone()).child(
                div()
                    .id(SharedString::from(list_id))
                    .w(px(360.))
                    .max_h(px(300.))
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .children(choices.into_iter().enumerate().map(|(i, c)| {
                        let sel = c.id.clone();
                        let pick = pick.clone();
                        let detail = if c.on { gpui::white() } else { t.text_muted };
                        div()
                            .id(SharedString::from(c.id))
                            .debug_selector(move || sel.clone())
                            .flex_none()
                            .h(px(28.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .when(c.on, |d| d.bg(t.selection).text_color(gpui::white()))
                            .when(!c.on, |d| d.text_color(t.text).hover(|d| d.bg(t.border)))
                            .child(div().flex_none().child(c.label))
                            .children(c.detail.map(|d| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(detail)
                                    .child(d)
                            }))
                            .tab_ring()
                            .on_click(move |_, w, cx| pick(&i, w, cx))
                    })),
            ),
        );
    root.child(div().absolute().top_0().left_0().child(gpui::deferred(
        gpui::anchored().snap_to_window().child(list),
    )))
}

/// The warning that Venus lowers a VM's security, with a link to the wiki's
/// page on why the sandbox matters. `prefix` names them: `{prefix}-venus-security` for the
/// notice, `{prefix}-seccomp-docs` for the link.
pub fn venus_security_notice(t: &Theme, prefix: &'static str) -> Stateful<Div> {
    let notice: SharedString = format!("{prefix}-venus-security").into();
    let docs: SharedString = format!("{prefix}-seccomp-docs").into();
    div()
        .id(notice.clone())
        .debug_selector(move || notice.to_string())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.warn_border)
        .bg(t.warn_bg)
        .text_color(t.warn_text)
        .text_size(crate::theme::text_xs())
        .child(div().flex_1().min_w_0().child(vo_core::gpu::VENUS_SECURITY))
        .child(
            button_on(t, "Why This Matters", t.warn_bg, t.warn_border)
                .id(docs.clone())
                .debug_selector(move || docs.to_string())
                .flex_none()
                .active(|s| s.opacity(0.75))
                .tab_ring()
                .on_click(|_, _, cx| cx.open_url(vo_core::gpu::SECCOMP_DOCS_URL)),
        )
}
