//! Browse… for an ISO or disk image, as virt-manager does it: the host's
//! storage pools and their volumes, so it works on remote hosts too, with
//! "Browse Local…" for a file anywhere on this computer.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::host::StorageView;
use vo_core::storage::{BrowseKind, browsable, human_bytes};
use vo_libvirt::VolumeInfo;

use crate::theme::{Theme, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, primary_button};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VolumeBrowserEvent {
    Chosen(String),
    /// Pick a file on this computer instead.
    BrowseLocal,
    /// Re-read the host's pools, for files copied in since.
    Refresh,
    Cancel,
}

pub struct VolumeBrowser {
    theme: Theme,
    kind: BrowseKind,
    /// The host is this computer, so Browse Local… makes sense.
    local: bool,
    /// `None` until the host answers.
    storage: Option<StorageView>,
    pool: Option<String>,
    selected: Option<String>,
    /// Refresh was pressed and the host hasn't answered yet.
    refreshing: bool,
}

impl EventEmitter<VolumeBrowserEvent> for VolumeBrowser {}

impl VolumeBrowser {
    pub fn new(kind: BrowseKind, local: bool) -> Self {
        Self {
            theme: Theme::dark(),
            kind,
            local,
            storage: None,
            pool: None,
            selected: None,
            refreshing: false,
        }
    }

    pub fn set_storage(&mut self, storage: StorageView, cx: &mut Context<Self>) {
        let active: Vec<&str> = storage
            .pools
            .iter()
            .filter(|p| p.active)
            .map(|p| p.name.as_str())
            .collect();
        if self.pool.as_deref().is_none_or(|p| !active.contains(&p)) {
            // `default` first, as libvirt's tools do; else the first pool
            // holding something to choose.
            self.pool = active
                .iter()
                .find(|p| **p == "default")
                .or_else(|| {
                    active.iter().find(|p| {
                        storage
                            .volumes
                            .get(**p)
                            .is_some_and(|v| !browsable(v, self.kind).is_empty())
                    })
                })
                .or(active.first())
                .map(|p| (*p).to_owned());
        }
        self.storage = Some(storage);
        self.refreshing = false;
        cx.notify();
    }

    /// The volumes listed for the chosen pool.
    pub fn listed(&self) -> Vec<VolumeInfo> {
        let (Some(s), Some(p)) = (&self.storage, &self.pool) else {
            return Vec::new();
        };
        s.volumes
            .get(p)
            .map(|v| browsable(v, self.kind))
            .unwrap_or_default()
    }

    pub fn pick_pool(&mut self, pool: &str, cx: &mut Context<Self>) {
        self.pool = Some(pool.to_owned());
        self.selected = None;
        cx.notify();
    }

    /// The image picked so far, if any.
    pub fn selected_path(&self) -> Option<String> {
        self.selected.clone()
    }

    pub fn select(&mut self, path: &str, cx: &mut Context<Self>) {
        self.selected = Some(path.to_owned());
        cx.notify();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.selected.clone() {
            cx.emit(VolumeBrowserEvent::Chosen(p));
        }
    }
}

impl Render for VolumeBrowser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let title = match self.kind {
            BrowseKind::Iso => "Choose an ISO image",
            BrowseKind::Disk => "Choose a disk image",
        };
        let pools: Vec<(String, String)> = self
            .storage
            .iter()
            .flat_map(|s| s.pools.iter().filter(|p| p.active))
            .map(|p| {
                (
                    p.name.clone(),
                    p.path.clone().unwrap_or_else(|| p.kind.clone()),
                )
            })
            .collect();
        let listed = self.listed();
        let empty_note = match (&self.storage, self.kind) {
            (None, _) => Some("Reading the host's storage…"),
            (Some(_), _) if pools.is_empty() => Some("This host has no active storage pools."),
            (Some(_), BrowseKind::Iso) if listed.is_empty() => Some("No ISO images in this pool."),
            (Some(_), BrowseKind::Disk) if listed.is_empty() => {
                Some("No disk images in this pool.")
            }
            _ => None,
        };
        let chosen = self.selected.is_some();
        div()
            .id("volume-browser")
            .size_full()
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_1()
            .border_color(t.border)
            .rounded(px(12.))
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_sm())
            .child(
                div()
                    .px(px(20.))
                    .py(px(14.))
                    .border_b_1()
                    .border_color(t.border)
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("browse-pools")
                            .w(px(220.))
                            .flex_none()
                            .p(px(8.))
                            .gap(px(2.))
                            .flex()
                            .flex_col()
                            .overflow_y_scrollbar()
                            .border_r_1()
                            .border_color(t.border)
                            .child(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .child(caps_heading(&t, "STORAGE POOLS")),
                            )
                            .children(pools.into_iter().map(|(name, detail)| {
                                let sel = self.pool.as_deref() == Some(name.as_str());
                                let id = format!("browse-pool-{name}");
                                let n = name.clone();
                                div()
                                    .id(SharedString::from(id.clone()))
                                    .debug_selector(move || id.clone())
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .when(sel, |d| d.bg(t.selection))
                                    .when(!sel, |d| d.hover(|d| d.bg(t.surface)))
                                    .tab_ring()
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.pick_pool(&n, cx)
                                    }))
                                    .child(name)
                                    .child(
                                        div()
                                            .text_size(text_xs())
                                            .text_color(if sel {
                                                t.selection_muted
                                            } else {
                                                t.text_muted
                                            })
                                            .child(detail),
                                    )
                            })),
                    )
                    .child(
                        // The list's viewport, which the scrollbar runs down.
                        div()
                            .debug_selector(|| "browse-volumes".into())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("browse-volumes")
                                    .flex_1()
                                    .min_h_0()
                                    .p(px(8.))
                                    .gap(px(2.))
                                    .flex()
                                    .flex_col()
                                    .overflow_y_scrollbar()
                                    .children(empty_note.map(|n| {
                                        div().p(px(12.)).text_color(t.text_muted).child(n)
                                    }))
                                    .children(listed.into_iter().enumerate().map(|(i, v)| {
                                        let sel = self.selected.as_deref() == Some(v.path.as_str());
                                        let id = format!("browse-vol-{i}");
                                        let path = v.path.clone();
                                        div()
                                            .id(i)
                                            .debug_selector(move || id.clone())
                                            .flex()
                                            .items_center()
                                            .gap(px(12.))
                                            .px(px(10.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .when(sel, |d| d.bg(t.selection))
                                            .when(!sel, |d| d.hover(|d| d.bg(t.surface)))
                                            .tab_ring()
                                            .on_click(cx.listener(
                                                move |this, ev: &ClickEvent, _, cx| {
                                                    this.select(&path, cx);
                                                    if ev.click_count() > 1 {
                                                        this.choose(cx);
                                                    }
                                                },
                                            ))
                                            .child(div().flex_1().min_w_0().child(v.name.clone()))
                                            .child(
                                                div()
                                                    .text_size(text_xs())
                                                    .text_color(if sel {
                                                        t.selection_muted
                                                    } else {
                                                        t.text_muted
                                                    })
                                                    .child(human_bytes(v.capacity)),
                                            )
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .when(self.local, |d| {
                        d.child(
                            button(&t, "Browse Local…")
                                .id("browse-local")
                                .active(|s| s.opacity(0.75))
                                .debug_selector(|| "browse-local".into())
                                .tab_ring()
                                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    cx.emit(VolumeBrowserEvent::BrowseLocal)
                                })),
                        )
                    })
                    .child(
                        button(
                            &t,
                            if self.refreshing {
                                "Refreshing…"
                            } else {
                                "Refresh"
                            },
                        )
                        .id("browse-refresh")
                        .active(|s| s.opacity(0.75))
                        .debug_selector(|| "browse-refresh".into())
                        .tab_ring()
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.refreshing = true;
                                cx.emit(VolumeBrowserEvent::Refresh);
                                cx.notify();
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(
                        button(&t, "Cancel")
                            .id("browse-cancel")
                            .active(|s| s.opacity(0.75))
                            .debug_selector(|| "browse-cancel".into())
                            .tab_ring()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(VolumeBrowserEvent::Cancel)
                            })),
                    )
                    .child(
                        primary_button(&t, "Choose")
                            .when(!chosen, |d| d.opacity(0.5))
                            .id("browse-choose")
                            .debug_selector(|| "browse-choose".into())
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.choose(cx))),
                    ),
            )
    }
}
