//! Configuration history: the definitions virt-oxide kept for a VM, newest
//! first, what restoring the selected one would change, and Restore. A
//! restore is itself kept, so it can be undone the same way.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, Div, EventEmitter, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::snapshots::format_taken;
use vo_core::xml_history::{Change, DiffLine, XmlVersion, diff_hunks, same_definition};

use crate::theme::{MONO_FONT, Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, checkbox, primary_button};

/// Unchanged lines shown around each change.
const CONTEXT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlHistoryEvent {
    /// Define this version again.
    Restore(String),
    /// Keep (or stop keeping) a history, for every VM.
    SetEnabled(bool),
    Close,
}

pub struct XmlHistoryDialog {
    theme: Theme,
    vm: String,
    running: bool,
    enabled: bool,
    /// `None` until the host answers.
    versions: Option<Vec<XmlVersion>>,
    current: String,
    selected: Option<String>,
    /// The selected version against the current definition.
    diff: Vec<Vec<DiffLine>>,
    busy: bool,
    error: Option<String>,
    local_time: bool,
}

impl EventEmitter<XmlHistoryEvent> for XmlHistoryDialog {}

impl XmlHistoryDialog {
    pub fn new(vm: &str, running: bool, enabled: bool) -> Self {
        Self {
            theme: Theme::dark(),
            vm: vm.to_owned(),
            running,
            enabled,
            versions: None,
            current: String::new(),
            selected: None,
            diff: Vec::new(),
            busy: false,
            error: None,
            local_time: false,
        }
    }

    /// Shows times in the computer's time zone (tests keep UTC).
    pub fn with_local_time(mut self) -> Self {
        self.local_time = true;
        self
    }

    pub fn vm(&self) -> &str {
        &self.vm
    }

    /// Fills the list. Selects the newest version that differs from the
    /// current definition, since undoing the last change is the usual ask;
    /// keeps the selection if it is still there.
    pub fn set_history(
        &mut self,
        versions: Vec<XmlVersion>,
        current: String,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        self.current = current;
        let keep = self
            .selected
            .as_ref()
            .filter(|s| versions.iter().any(|v| &v.id == *s))
            .cloned();
        self.selected = keep.or_else(|| {
            versions
                .iter()
                .find(|v| !same_definition(&v.xml, &self.current))
                .or(versions.first())
                .map(|v| v.id.clone())
        });
        self.versions = Some(versions);
        self.rediff();
        cx.notify();
    }

    pub fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error);
        cx.notify();
    }

    pub fn loading(&self) -> bool {
        self.versions.is_none()
    }

    pub fn versions(&self) -> &[XmlVersion] {
        self.versions.as_deref().unwrap_or_default()
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// What restoring the selected version would change, in hunks.
    pub fn diff(&self) -> &[Vec<DiffLine>] {
        &self.diff
    }

    /// Whether the version matches the VM's definition now.
    pub fn is_current(&self, id: &str) -> bool {
        self.versions()
            .iter()
            .find(|v| v.id == id)
            .is_some_and(|v| same_definition(&v.xml, &self.current))
    }

    pub fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected = Some(id.to_owned());
        self.error = None;
        self.rediff();
        cx.notify();
    }

    pub fn restore(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if self.busy || self.is_current(&id) {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.emit(XmlHistoryEvent::Restore(id));
        cx.notify();
    }

    pub fn toggle_enabled(&mut self, cx: &mut Context<Self>) {
        self.enabled = !self.enabled;
        cx.emit(XmlHistoryEvent::SetEnabled(self.enabled));
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        cx.emit(XmlHistoryEvent::Close);
    }

    fn rediff(&mut self) {
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| self.versions().iter().find(|v| &v.id == id));
        self.diff = match selected {
            Some(v) => diff_hunks(&self.current, &v.xml, CONTEXT),
            None => Vec::new(),
        };
    }

    fn when(&self, ms: u64) -> String {
        let secs = (ms / 1000) as i64;
        let offset = if self.local_time {
            crate::snapshots::local_offset(secs)
        } else {
            0
        };
        format_taken(secs, offset)
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let rows = self.versions().iter().map(|v| {
            let selected = self.selected.as_deref() == Some(v.id.as_str());
            let current = same_definition(&v.xml, &self.current);
            let id = format!("xmlh-row-{}", v.id);
            let sel = id.clone();
            let pick = v.id.clone();
            div()
                .id(SharedString::from(id))
                .debug_selector(move || sel.clone())
                .px(px(12.))
                .py(px(9.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(selected, |d| d.bg(t.selection))
                .when(!selected, |d| d.hover(|d| d.bg(t.border)))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if selected { gpui::white() } else { t.text })
                                .child(self.when(v.saved_ms)),
                        )
                        .when(current, |d| {
                            d.child(
                                div()
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(t.info_bg)
                                    .border_1()
                                    .border_color(t.info_border)
                                    .text_color(t.info_text)
                                    .text_size(px(11.))
                                    .child("Current"),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(text_xs())
                        .text_color(if selected {
                            t.selection_muted
                        } else {
                            t.text_muted
                        })
                        .child(v.reason.clone()),
                )
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(&pick, cx)))
        });
        div()
            .id("xmlh-list")
            .debug_selector(|| "xmlh-list".into())
            .w(px(280.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(8.))
            .border_r_1()
            .border_color(t.border)
            .overflow_y_scrollbar()
            .children(rows)
    }

    fn details(&self) -> Div {
        let t = self.theme;
        let muted = |text: &str| {
            div()
                .p(px(20.))
                .text_color(t.text_muted)
                .line_height(px(20.))
                .child(text.to_owned())
        };
        if self.loading() {
            return muted("Reading the history…");
        }
        if self.versions().is_empty() {
            return muted(if self.enabled {
                "Nothing kept yet. virt-oxide keeps this VM's configuration each time you change its settings, so you can come back here and undo a change."
            } else {
                "History is off, so nothing is kept. Turn it on below to keep this VM's configuration each time you change its settings."
            });
        }
        let Some(id) = self.selected.as_deref() else {
            return muted("Pick a version on the left.");
        };
        if self.is_current(id) {
            return muted("This is the VM's configuration now.");
        }
        let (red, green) = (t.diff_removed, t.diff_added);
        let line = |l: &DiffLine| {
            let (mark, bg, fg) = match l.change {
                Change::Same => (" ", None, t.text_muted),
                Change::Removed => ("−", Some(red.0), red.1),
                Change::Added => ("+", Some(green.0), green.1),
            };
            div()
                .flex()
                .px(px(10.))
                .when_some(bg, |d, bg| d.bg(bg))
                .text_color(fg)
                .child(div().w(px(16.)).flex_none().child(mark))
                .child(div().whitespace_nowrap().child(l.text.clone()))
        };
        let hunks = self.diff.iter().enumerate().map(|(i, h)| {
            div()
                .flex()
                .flex_col()
                .when(i > 0, |d| {
                    d.border_t_1().border_color(t.border).mt(px(6.)).pt(px(6.))
                })
                .children(h.iter().map(line))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .child(caps_heading(&t, "RESTORING THIS VERSION CHANGES"))
            .child(
                // The frame stays put; the diff scrolls inside it.
                div()
                    .debug_selector(|| "xmlh-diff".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.bg_sunken)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("xmlh-diff")
                            .flex_1()
                            .min_h_0()
                            .py(px(8.))
                            .font_family(MONO_FONT)
                            .text_size(px(12.))
                            .line_height(px(19.))
                            .overflow_scrollbar()
                            .children(hunks),
                    ),
            )
            .when(self.running, |d| {
                d.child(
                    div()
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child("The VM is running: it picks up the restored configuration the next time it starts."),
                )
            })
    }
}

impl Render for XmlHistoryDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let can_restore = !self.busy
            && self
                .selected
                .as_deref()
                .is_some_and(|id| !self.is_current(id));
        let enabled = self.enabled;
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
                            .child("Configuration History"),
                    )
                    .child(
                        div()
                            .text_color(t.text_muted)
                            .child(format!("— {}", self.vm)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(!self.versions().is_empty(), |d| d.child(self.list(cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(self.details())
                            .when_some(self.error.clone(), |d, e| {
                                d.child(
                                    div()
                                        .id("xmlh-error")
                                        .debug_selector(|| "xmlh-error".into())
                                        .mx(px(16.))
                                        .mb(px(12.))
                                        .p(px(10.))
                                        .rounded(px(6.))
                                        .bg(t.warn_bg)
                                        .border_1()
                                        .border_color(t.warn_border)
                                        .text_color(t.warn_text)
                                        .text_size(text_xs())
                                        .child(e),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .h(px(56.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .id("xmlh-keep")
                            .group(crate::widgets::CHOICE)
                            .cursor_pointer()
                            .debug_selector(|| "xmlh-keep".into())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .child(checkbox(&t, enabled))
                            .child(
                                div()
                                    .text_color(t.text_body)
                                    .child("Keep a history of configuration changes"),
                            )
                            .tab_ring()
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_enabled(cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                button(&t, "Close")
                                    .id("xmlh-close")
                                    .active(|s| s.opacity(0.75))
                                    .debug_selector(|| "xmlh-close".into())
                                    .cursor_pointer()
                                    .tab_ring()
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)),
                                    ),
                            )
                            .child(
                                primary_button(
                                    &t,
                                    if self.busy {
                                        "Restoring…"
                                    } else {
                                        "Restore This Version"
                                    },
                                )
                                .id("xmlh-restore")
                                .debug_selector(|| "xmlh-restore".into())
                                .when(!can_restore, |d| d.opacity(0.4))
                                .when(can_restore, |d| d.cursor_pointer())
                                .tab_ring()
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.restore(cx)),
                                ),
                            ),
                    ),
            )
    }
}
