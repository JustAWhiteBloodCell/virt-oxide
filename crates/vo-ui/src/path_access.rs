//! "QEMU can't open this file": an image in a folder the emulator's user
//! can't get into, as virt-manager asks about. Copy it into a storage
//! pool, or let the emulator through those folders.

use crate::widgets::TabStop as _;
use std::path::PathBuf;

use gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, IntoElement, ParentElement, Render, Styled,
    Window, div, prelude::*, px,
};

use crate::theme::{MONO_FONT, Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, primary_button};

/// Checks and fixes access for the emulator's user on this computer.
pub trait PathAccess {
    /// Folders above `path` the emulator can't pass through.
    fn blocked(&self, path: &std::path::Path) -> Vec<PathBuf>;
    /// Lets it pass through `dirs`.
    fn grant(&self, dirs: &[PathBuf]) -> Result<(), String>;
    /// The emulator's user name, to say who can't get in.
    fn user(&self) -> String;
}

/// The real check, against this computer's emulator account.
pub struct LocalAccess(pub vo_core::path_access::Account);

impl LocalAccess {
    pub fn detect() -> Option<Self> {
        vo_core::path_access::emulator_account().map(Self)
    }
}

impl PathAccess for LocalAccess {
    fn blocked(&self, path: &std::path::Path) -> Vec<PathBuf> {
        vo_core::path_access::blocked_dirs(path, &self.0)
    }

    fn grant(&self, dirs: &[PathBuf]) -> Result<(), String> {
        vo_core::path_access::grant_search(dirs, &self.0)
    }

    fn user(&self) -> String {
        self.0.name.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathAccessEvent {
    /// Copy the files into the pool and use the copies.
    Copy,
    /// Let the emulator through the folders.
    Allow,
    /// Leave things as they are.
    Skip,
}

pub struct PathAccessDialog {
    theme: Theme,
    user: String,
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
    /// The pool copies go to; `None` if the host has none to offer.
    pool: Option<String>,
    /// What leaving it does: "Create Anyway" or "Cancel".
    skip_label: &'static str,
}

impl EventEmitter<PathAccessEvent> for PathAccessDialog {}

impl PathAccessDialog {
    pub fn new(
        user: String,
        files: Vec<PathBuf>,
        dirs: Vec<PathBuf>,
        pool: Option<String>,
        skip_label: &'static str,
    ) -> Self {
        Self {
            theme: Theme::dark(),
            user,
            files,
            dirs,
            pool,
            skip_label,
        }
    }

    /// Esc: Cancel where there is one. "Create Anyway" goes on, so Esc
    /// leaves the question open instead.
    pub fn escape(&mut self, cx: &mut Context<Self>) {
        if self.skip_label == "Cancel" {
            cx.emit(PathAccessEvent::Skip);
        }
    }
}

impl Render for PathAccessDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let one = self.files.len() == 1;
        let mono_list = |paths: &[PathBuf]| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(6.))
                .bg(t.bg_sunken)
                .font_family(MONO_FONT)
                .text_size(text_xs())
                .children(paths.iter().map(|p| div().child(p.display().to_string())))
        };
        div()
            .id("path-access")
            .debug_selector(|| "path-access".into())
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
                    .child(if one {
                        "QEMU can't open this file"
                    } else {
                        "QEMU can't open these files"
                    }),
            )
            .child(mono_list(&self.files))
            .child(div().text_color(t.text_body).child(format!(
                "VMs on this computer run as the “{}” user, which can't get into:",
                self.user
            )))
            .child(mono_list(&self.dirs))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(text_xs())
                    .text_color(t.text_muted)
                    .children(self.pool.as_ref().map(|p| {
                        format!(
                            "Copy to pool: puts a copy in the “{p}” storage pool and uses that. Your folders stay as they are."
                        )
                    }))
                    .child(format!(
                        "Let QEMU through: lets “{}” pass through these folders, as virt-manager does. It still can't list them or open anything else in them.",
                        self.user
                    )),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button(&t, self.skip_label)
                            .id("path-access-skip")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "path-access-skip".into())
                            .tab_ring().on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(PathAccessEvent::Skip)
                            })),
                    )
                    .child(
                        button(&t, "Let QEMU Through")
                            .id("path-access-allow")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "path-access-allow".into())
                            .tab_ring().on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(PathAccessEvent::Allow)
                            })),
                    )
                    .when(self.pool.is_some(), |d| {
                        d.child(
                            primary_button(&t, "Copy to Pool")
                                .id("path-access-copy")
                                .active(|s| s.opacity(0.75))
                                .debug_selector(|| "path-access-copy".into())
                                .tab_ring().on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    cx.emit(PathAccessEvent::Copy)
                                })),
                        )
                    }),
            )
    }
}
