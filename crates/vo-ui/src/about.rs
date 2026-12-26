//! Help > About virt-oxide: the version, the project's page, and where to
//! donate instead.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::*, px,
};

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::primary_button;

pub const PROJECT_URL: &str = "https://github.com/JustAWhiteBloodCell/virt-oxide";
pub const DONATE_URL: &str = "https://my.fsf.org/donate";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AboutEvent {
    Close,
}

pub struct AboutDialog {
    theme: Theme,
    version: SharedString,
}

impl EventEmitter<AboutEvent> for AboutDialog {}

impl Default for AboutDialog {
    fn default() -> Self {
        Self::new()
    }
}

impl AboutDialog {
    /// This build's version.
    pub fn new() -> Self {
        Self::with_version(env!("CARGO_PKG_VERSION_MAJOR"))
    }

    /// A fixed version, for screenshots that outlive a release.
    pub fn with_version(version: impl Into<SharedString>) -> Self {
        Self {
            theme: Theme::dark(),
            version: version.into(),
        }
    }
}

/// A link that opens `url` in the browser. `id` names it for tests.
fn link(t: &Theme, id: &'static str, url: &'static str) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .debug_selector(move || id.into())
        .cursor_pointer()
        .text_color(t.link)
        .hover(|d| d.underline())
        .child(url)
        .tab_ring()
        .on_click(move |_, _, cx| cx.open_url(url))
}

impl Render for AboutDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        div()
            .id("about-dialog")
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
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("virt-oxide"),
                    )
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(format!("Version {}", self.version)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_color(t.text_body).child("A libvirt manager."))
                    .child(link(&t, "about-project-link", PROJECT_URL)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_color(t.text_body).child(
                        "Want to donate? Don't donate to me, donate to an \
                         organization like the FSF.",
                    ))
                    .child(link(&t, "about-donate-link", DONATE_URL)),
            )
            .child(
                div()
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .child("Licensed under the GPL, version 3 or later."),
            )
            .child(div().flex_1())
            .child(
                div().flex().justify_end().child(
                    primary_button(&t, "Close")
                        .id("about-close")
                        .active(|s| s.opacity(0.75))
                        .debug_selector(|| "about-close".into())
                        .tab_ring()
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(AboutEvent::Close)),
                        ),
                ),
            )
    }
}
