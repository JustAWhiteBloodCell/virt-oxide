//! Connection Manager: every libvirt host in the library, whether it's
//! connected, and whether it connects when virt-oxide starts (virt-manager's
//! connection list with its Autoconnect setting).
//!
//! The dialog never talks to libvirt. Its buttons are events; the main
//! window acts on them and hands back fresh rows with [`ConnectionManager::set_rows`].

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, SharedString, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::library::HostStatus;

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, checkbox, dot, mono, primary_button};

/// One host, as the manager shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnRow {
    /// The host's index in the library.
    pub host: usize,
    pub label: String,
    pub uri: String,
    pub status: HostStatus,
    pub autoconnect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionsEvent {
    Connect(usize),
    Disconnect(usize),
    SetAutoconnect(usize, bool),
    Remove(usize),
    /// Open Connect to Host, to add one.
    Add,
    Close,
}

pub struct ConnectionManager {
    theme: Theme,
    rows: Vec<ConnRow>,
}

impl EventEmitter<ConnectionsEvent> for ConnectionManager {}

pub const HELP: &str = "Hosts on this computer connect when virt-oxide starts. Remote \
     hosts wait until you connect them, so an unreachable one never holds anything up. \
     Tick \"Connect at start\" to change that. A host whose connection drops is tried \
     again by itself until you disconnect it.";

impl ConnectionManager {
    pub fn new(rows: Vec<ConnRow>) -> Self {
        Self {
            theme: Theme::dark(),
            rows,
        }
    }

    pub fn set_rows(&mut self, rows: Vec<ConnRow>, cx: &mut Context<Self>) {
        if self.rows != rows {
            self.rows = rows;
            cx.notify();
        }
    }

    pub fn rows(&self) -> &[ConnRow] {
        &self.rows
    }
}

fn status_text(s: HostStatus) -> &'static str {
    match s {
        HostStatus::Connected => "Connected",
        HostStatus::Connecting => "Connecting…",
        HostStatus::Disconnected => "Not connected",
        HostStatus::Offline => "Retrying…",
    }
}

impl Render for ConnectionManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let small = |id: String, label: &'static str| {
            let sel = id.clone();
            button(&t, label)
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .active(|s| s.opacity(0.75))
                .flex_none()
        };
        let rows = self.rows.iter().map(|r| {
            let hi = r.host;
            let color = match r.status {
                HostStatus::Connected => t.ok,
                HostStatus::Connecting => t.paused,
                HostStatus::Disconnected => t.off,
                HostStatus::Offline => t.fail,
            };
            let sel = format!("conn-row-{hi}");
            let auto = format!("conn-auto-{hi}");
            let auto_sel = auto.clone();
            let on = r.autoconnect;
            let connected = matches!(r.status, HostStatus::Connected | HostStatus::Connecting);
            let lost = r.status == HostStatus::Offline;
            div()
                .debug_selector(move || sel.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(8.))
                .bg(t.surface)
                .child(dot(color))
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
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(r.label.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(t.text_muted)
                                        .child(status_text(r.status)),
                                ),
                        )
                        .child(
                            mono(r.uri.clone())
                                .text_size(text_xs())
                                .text_color(t.text_muted)
                                .truncate(),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(auto))
                        .debug_selector(move || auto_sel.clone())
                        .group(crate::widgets::CHOICE)
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .text_size(text_xs())
                        .text_color(t.text_body)
                        .child(checkbox(&t, on))
                        .child("Connect at start")
                        .tab_ring()
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ConnectionsEvent::SetAutoconnect(hi, !on))
                        })),
                )
                // A lost host is tried again until it's disconnected.
                .when(lost || !connected, |d| {
                    d.child(
                        small(
                            format!("conn-connect-{hi}"),
                            if lost { "Reconnect" } else { "Connect" },
                        )
                        .tab_ring()
                        .on_click(cx.listener(
                            move |_, _: &ClickEvent, _, cx| cx.emit(ConnectionsEvent::Connect(hi)),
                        )),
                    )
                })
                .when(lost || connected, |d| {
                    d.child(
                        small(format!("conn-disconnect-{hi}"), "Disconnect")
                            .tab_ring()
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(ConnectionsEvent::Disconnect(hi))
                            })),
                    )
                })
                .child(
                    small(format!("conn-remove-{hi}"), "Remove")
                        .tab_ring()
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ConnectionsEvent::Remove(hi))
                        })),
                )
        });
        div()
            .id("connections")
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
                    .child("Connection Manager"),
            )
            .child(div().text_color(t.text_body).child(HELP))
            .child(
                div()
                    .id("conn-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .when(self.rows.is_empty(), |d| {
                        d.child(
                            div()
                                .text_color(t.text_muted)
                                .child("No hosts yet. Add one to get started."),
                        )
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(
                        button(&t, "Add Connection…")
                            .id("conn-add")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "conn-add".into())
                            .tab_ring()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ConnectionsEvent::Add)
                            })),
                    )
                    .child(
                        primary_button(&t, "Close")
                            .id("conn-close")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "conn-close".into())
                            .tab_ring()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ConnectionsEvent::Close)
                            })),
                    ),
            )
    }
}
