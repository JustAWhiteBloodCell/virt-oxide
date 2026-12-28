//! Edit > Preferences, laid out as VMware Workstation's: pages listed on
//! the left (Workspace, Input, Hot Keys), OK and Cancel at the bottom.
//! Nothing changes until OK.
//!
//! The dialog only edits [`PrefValues`]; the main window applies and saves
//! what OK hands it.

use crate::widgets::TabStop as _;
use gpui::{
    ClickEvent, Context, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent,
    SharedString, Window, div, prelude::*, px,
};
use gpui_component::scroll::ScrollableElement as _;
use vo_core::hotkeys::{Group, Hotkey, Hotkeys, KEYS_PREF, RELEASE_PREF};
use vo_core::prefs::Prefs;
use vo_core::tray::{CloseAction, TrayIcon};

use crate::theme::{Theme, ThemeChoice, UI_FONT, text_sm, text_xs};
use crate::widgets::{button, caps_heading, checkbox, primary_button, radio};

/// Everything Preferences sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefValues {
    pub theme: ThemeChoice,
    pub toolbar_labels: bool,
    /// A grabbed console takes the desktop's shortcuts (Super, Alt+Tab).
    pub system_keys: bool,
    /// The pointer leaving a console takes the keyboard back.
    pub release_on_leave: bool,
    /// A grabbed tablet console hides the host pointer over it.
    pub hide_pointer: bool,
    pub hotkeys: Hotkeys,
    pub tray_icon: TrayIcon,
    pub close_action: CloseAction,
    /// VM Settings tints each setting by when a running VM takes it.
    pub settings_tints: bool,
}

impl Default for PrefValues {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            toolbar_labels: false,
            system_keys: true,
            release_on_leave: false,
            hide_pointer: false,
            hotkeys: Hotkeys::default(),
            tray_icon: TrayIcon::default(),
            close_action: CloseAction::default(),
            settings_tints: false,
        }
    }
}

/// The shortcuts kept in `prefs`, else VMware's.
pub fn saved_hotkeys(prefs: &Prefs) -> Hotkeys {
    Hotkeys::decode(
        prefs.get(KEYS_PREF).as_deref(),
        prefs.get(RELEASE_PREF).as_deref(),
    )
}

/// Keeps `keys` in `prefs` for the next start.
pub fn save_hotkeys(prefs: &Prefs, keys: &Hotkeys) {
    prefs.set(KEYS_PREF, &keys.encode_keys());
    prefs.set(RELEASE_PREF, &keys.release.encode());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefsPage {
    Workspace,
    Input,
    HotKeys,
}

impl PrefsPage {
    pub fn all() -> [Self; 3] {
        [Self::Workspace, Self::Input, Self::HotKeys]
    }

    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Input => "Input",
            Self::HotKeys => "Hot Keys",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Input => "input",
            Self::HotKeys => "hot-keys",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreferencesEvent {
    /// OK: apply and keep these.
    Save(PrefValues),
    Cancel,
}

/// Which modifier a release-key checkbox stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

pub struct Preferences {
    theme: Theme,
    page: PrefsPage,
    values: PrefValues,
    /// The action waiting for its new shortcut to be pressed.
    recording: Option<Hotkey>,
    /// What the last change did that isn't plain to see ("Power on no
    /// longer has a shortcut").
    note: Option<String>,
    /// The desktop shows tray icons; without, the tray choices can't apply.
    tray: bool,
    focus: FocusHandle,
}

impl EventEmitter<PreferencesEvent> for Preferences {}

impl Focusable for Preferences {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Preferences {
    pub fn new(values: PrefValues, cx: &mut Context<Self>) -> Self {
        Self {
            theme: crate::theme::active(cx),
            page: PrefsPage::Workspace,
            values,
            recording: None,
            note: None,
            tray: true,
            focus: cx.focus_handle(),
        }
    }

    /// Says whether the desktop shows tray icons.
    pub fn set_tray(&mut self, shown: bool) {
        self.tray = shown;
    }

    pub fn values(&self) -> &PrefValues {
        &self.values
    }

    pub fn page(&self) -> PrefsPage {
        self.page
    }

    pub fn recording(&self) -> Option<Hotkey> {
        self.recording
    }

    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    pub fn show(&mut self, page: PrefsPage, cx: &mut Context<Self>) {
        self.page = page;
        self.recording = None;
        cx.notify();
    }

    fn start_recording(&mut self, h: Hotkey, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(h);
        self.note = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = k.modifiers;
        let plain = !(m.control || m.alt || m.shift || m.platform);
        let Some(h) = self.recording else {
            if plain && k.key == "escape" {
                cx.emit(PreferencesEvent::Cancel);
            }
            return;
        };
        cx.stop_propagation();
        if plain && k.key == "escape" {
            self.recording = None;
            cx.notify();
            return;
        }
        let mut keys = String::new();
        for (on, name) in [
            (m.control, "ctrl-"),
            (m.alt, "alt-"),
            (m.shift, "shift-"),
            (m.platform, "super-"),
        ] {
            if on {
                keys.push_str(name);
            }
        }
        keys.push_str(&k.key);
        if vo_core::hotkeys::normalize(&keys).is_none() {
            // A key on its own would stop it being typed anywhere.
            self.note = Some(format!(
                "{} alone can't be a shortcut. Hold Ctrl, Alt, Shift or Super with it, or use a function key.",
                vo_core::hotkeys::keys_label(&k.key)
            ));
            cx.notify();
            return;
        }
        self.recording = None;
        let taken = self.values.hotkeys.set(h, Some(&keys));
        self.note = taken.map(|other| {
            format!(
                "{} now does \"{}\", so \"{}\" has no shortcut.",
                vo_core::hotkeys::keys_label(&keys),
                h.label(),
                other.label()
            )
        });
        cx.notify();
    }

    fn clear(&mut self, h: Hotkey, cx: &mut Context<Self>) {
        self.values.hotkeys.set(h, None);
        self.recording = None;
        self.note = None;
        cx.notify();
    }

    fn toggle_release(&mut self, m: Modifier, cx: &mut Context<Self>) {
        let mut r = self.values.hotkeys.release;
        let flag = match m {
            Modifier::Ctrl => &mut r.ctrl,
            Modifier::Alt => &mut r.alt,
            Modifier::Shift => &mut r.shift,
            Modifier::Super => &mut r.super_key,
        };
        *flag = !*flag;
        if r.is_valid() {
            self.values.hotkeys.release = r;
            self.note = None;
        } else {
            self.note = Some(
                "Input is released by at least two keys held together, so the guest still gets Ctrl, Alt and Shift on their own."
                    .into(),
            );
        }
        cx.notify();
    }

    fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.values.hotkeys.reset();
        self.recording = None;
        self.note = None;
        cx.notify();
    }

    fn release_label(&self) -> String {
        self.values.hotkeys.release.label()
    }

    fn workspace_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let themes = ThemeChoice::all().into_iter().map(|c| {
            let id = format!("prefs-theme-{}", c.name());
            let sel = id.clone();
            choice_row(&t, id, sel)
                .child(radio(&t, self.values.theme == c))
                .child(c.label())
                .tab_ring()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.values.theme = c;
                    cx.notify();
                }))
        });
        let labels = self.values.toolbar_labels;
        let tints = self.values.settings_tints;
        let tray = self.tray;
        let icons = TrayIcon::all().into_iter().map(|c| {
            let id = format!("prefs-tray-icon-{}", c.name().replace('_', "-"));
            let sel = id.clone();
            tray_row(&t, id, sel, tray)
                .child(radio(&t, tray && self.values.tray_icon == c))
                .child(match c {
                    TrayIcon::Always => "Always show the tray icon",
                    TrayIcon::WhileHidden => "Show it only while the window is closed",
                })
                .when(tray, |d| {
                    d.tab_ring()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.values.tray_icon = c;
                            cx.notify();
                        }))
                })
        });
        // Without a tray, closing the window quits whatever is chosen.
        let close = if tray {
            self.values.close_action
        } else {
            CloseAction::Quit
        };
        let closes = CloseAction::all().into_iter().map(|c| {
            let id = format!("prefs-close-{}", c.name());
            let sel = id.clone();
            tray_row(&t, id, sel, tray)
                .child(radio(&t, close == c))
                .child(match c {
                    CloseAction::Hide => "Keep running in the tray",
                    CloseAction::Quit => "Quit virt-oxide",
                })
                .when(tray, |d| {
                    d.tab_ring()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.values.close_action = c;
                            cx.notify();
                        }))
                })
        });
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(page_title("Workspace"))
            .child(
                section(&t, "APPEARANCE")
                    .children(themes)
                    .child(hint(&t, "\"Use system setting\" follows your desktop's light or dark style, and changes when it does.")),
            )
            .child(
                section(&t, "TOOLBAR").child(
                    choice_row(&t, "prefs-toolbar-labels".into(), "prefs-toolbar-labels".into())
                        .child(checkbox(&t, labels))
                        .child("Show toolbar labels")
                        .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.values.toolbar_labels = !this.values.toolbar_labels;
                            cx.notify();
                        })),
                ),
            )
            .child(section(&t, "TRAY ICON").children(icons))
            .child(
                section(&t, "CLOSING THE WINDOW")
                    .children(closes)
                    .when(!tray, |d| d.child(hint(&t, "Your desktop doesn't show tray icons."))),
            )
            .child(
                section(&t, "VM SETTINGS").child(
                    choice_row(&t, "prefs-settings-tints".into(), "prefs-settings-tints".into())
                        .child(checkbox(&t, tints))
                        .child("Color code hotpluggable settings")
                        .tab_ring()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.values.settings_tints = !this.values.settings_tints;
                            cx.notify();
                        })),
                )
                .child(hint(&t, "In VM Settings, orange settings change a running VM at once; blue ones at its next power on.")),
            )
    }

    fn input_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let grab = self
            .values
            .hotkeys
            .label(Hotkey::GrabInput)
            .unwrap_or_else(|| "no shortcut".into());
        let on = self.values.system_keys;
        let leave = self.values.release_on_leave;
        let hide = self.values.hide_pointer;
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(page_title("Input"))
            .child(
                section(&t, "GRABBING INPUT")
                    .child(div().text_color(t.text_body).child(format!(
                        "Click in a console, type with the pointer over it, or press {grab}, to send the keyboard and mouse to the virtual machine. Hold {} to get them back.",
                        self.release_label()
                    )))
                    .child(hint(&t, "Both can be changed on the Hot Keys page.")),
            )
            .child(
                section(&t, "WHILE A VIRTUAL MACHINE HAS INPUT")
                    .child(
                        choice_row(&t, "prefs-system-keys".into(), "prefs-system-keys".into())
                            .child(checkbox(&t, on))
                            .child("Send system keys to the virtual machine")
                            .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.values.system_keys = !this.values.system_keys;
                                cx.notify();
                            })),
                    )
                    .child(hint(&t, "Super, Alt+Tab and Print Screen go to the guest instead of your desktop."))
                    .child(
                        choice_row(&t, "prefs-release-on-leave".into(), "prefs-release-on-leave".into())
                            .child(checkbox(&t, leave))
                            .child("Release the keyboard when the pointer leaves the console")
                            .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.values.release_on_leave = !this.values.release_on_leave;
                                cx.notify();
                            })),
                    )
                    .child(hint(&t, format!(
                        "Otherwise the keyboard stays with the virtual machine until you press {}, click outside it or switch to another window.",
                        self.release_label()
                    )))
                    .child(
                        choice_row(&t, "prefs-hide-pointer".into(), "prefs-hide-pointer".into())
                            .child(checkbox(&t, hide))
                            .child("Hide the host pointer over a virtual machine that has input")
                            .tab_ring().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.values.hide_pointer = !this.values.hide_pointer;
                                cx.notify();
                            })),
                    )
                    .child(hint(&t, "With a tablet pointer only the guest's own pointer shows over its screen. Leave it off if the guest draws no pointer of its own.")),
            )
    }

    fn hot_keys_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let r = self.values.hotkeys.release;
        let modifier = |m: Modifier, label: &'static str, on: bool| {
            let id = format!("prefs-release-{}", label.to_lowercase());
            choice_row(&t, id.clone(), id)
                .child(checkbox(&t, on))
                .child(label)
                .tab_ring()
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle_release(m, cx)),
                )
        };
        let release = section(&t, "RELEASE INPUT")
            .child(div().text_color(t.text_body).child(
                "Hold these together to take the keyboard and mouse back from a virtual machine:",
            ))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .child(modifier(Modifier::Ctrl, "Ctrl", r.ctrl))
                    .child(modifier(Modifier::Alt, "Alt", r.alt))
                    .child(modifier(Modifier::Shift, "Shift", r.shift))
                    .child(modifier(Modifier::Super, "Super", r.super_key)),
            );
        let mut table = div().flex().flex_col().gap(px(2.));
        let mut group = None;
        for h in Hotkey::all() {
            if group != Some(h.group()) {
                group = Some(h.group());
                table = table.child(
                    div()
                        .pt(px(if matches!(h.group(), Group::Console) {
                            0.
                        } else {
                            10.
                        }))
                        .pb(px(4.))
                        .child(caps_heading(&t, h.group().label().to_uppercase())),
                );
            }
            table = table.child(self.hotkey_row(h, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(page_title("Hot Keys"))
            .child(release)
            .child(
                section(&t, "SHORTCUTS")
                    .child(hint(&t, "Click Change, then press the new keys. Esc stops without changing it. Shortcuts don't reach the app while a virtual machine has input, except Send Ctrl+Alt+Del, Full screen and the powered-on VM tab switch."))
                    .child(table),
            )
    }

    fn hotkey_row(&self, h: Hotkey, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let slug = h.slug();
        let recording = self.recording == Some(h);
        let keys = self.values.hotkeys.label(h);
        let chip_sel = format!("prefs-keys-{slug}");
        let chip = div()
            .debug_selector(move || chip_sel.clone())
            .min_w(px(130.))
            .flex_none()
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .text_size(text_xs())
            .map(|d| {
                if recording {
                    d.border_color(t.accent)
                        .bg(t.info_bg)
                        .text_color(t.info_text)
                        .child("Press the new keys…")
                } else if let Some(k) = keys.clone() {
                    d.border_color(t.border_strong)
                        .bg(t.bg_sunken)
                        .text_color(t.text)
                        .font_family(crate::theme::MONO_FONT)
                        .child(k)
                } else {
                    d.border_color(t.border)
                        .text_color(t.text_muted)
                        .child("None")
                }
            });
        let change_id = format!("prefs-change-{slug}");
        let change_sel = change_id.clone();
        let clear_id = format!("prefs-clear-{slug}");
        let clear_sel = clear_id.clone();
        let row_sel = format!("prefs-hotkey-{slug}");
        div()
            .debug_selector(move || row_sel.clone())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .when(recording, |d| d.bg(t.selection.opacity(0.35)))
            .child(div().flex_1().min_w_0().truncate().child(h.label()))
            .child(chip)
            .child(
                button(&t, if recording { "Cancel" } else { "Change" })
                    .h(px(26.))
                    .px(px(10.))
                    .flex_none()
                    .id(SharedString::from(change_id))
                    .debug_selector(move || change_sel.clone())
                    .active(|s| s.opacity(0.75))
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.recording == Some(h) {
                            this.recording = None;
                            cx.notify();
                        } else {
                            this.start_recording(h, window, cx);
                        }
                    })),
            )
            .child(
                button(&t, "Clear")
                    .h(px(26.))
                    .px(px(10.))
                    .flex_none()
                    .id(SharedString::from(clear_id))
                    .debug_selector(move || clear_sel.clone())
                    .active(|s| s.opacity(0.75))
                    .when(keys.is_none(), |d| d.opacity(0.5))
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.clear(h, cx))),
            )
    }
}

fn page_title(title: &'static str) -> impl IntoElement {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
}

fn section(t: &Theme, title: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(caps_heading(t, title))
        .text_color(t.text)
}

fn hint(t: &Theme, text: impl Into<gpui::SharedString>) -> impl IntoElement {
    div()
        .text_size(text_xs())
        .text_color(t.text_muted)
        .child(text.into())
}

/// A clickable row holding a radio button or checkbox and its label.
fn choice_row(_t: &Theme, id: String, selector: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .group(crate::widgets::CHOICE)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .h(px(28.))
        .cursor_pointer()
}

/// A choice row for the tray settings, greyed out and inert without a
/// tray.
fn tray_row(t: &Theme, id: String, selector: String, tray: bool) -> gpui::Stateful<gpui::Div> {
    let row = choice_row(t, id, selector);
    if tray {
        row
    } else {
        row.opacity(0.5).cursor_default()
    }
}

impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        let page = match self.page {
            PrefsPage::Workspace => self.workspace_page(cx).into_any_element(),
            PrefsPage::Input => self.input_page(cx).into_any_element(),
            PrefsPage::HotKeys => self.hot_keys_page(cx).into_any_element(),
        };
        let nav = div()
            .w(px(190.))
            .flex_none()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .border_r_1()
            .border_color(t.border)
            .children(PrefsPage::all().into_iter().map(|p| {
                let active = p == self.page;
                let id = format!("prefs-page-{}", p.slug());
                let sel = id.clone();
                div()
                    .id(SharedString::from(id))
                    .debug_selector(move || sel.clone())
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_color(if active { gpui::white() } else { t.text_body })
                    .when(active, |d| d.bg(t.selection))
                    .when(!active, |d| d.hover(|d| d.bg(t.border)))
                    .child(p.label())
                    .tab_ring()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show(p, cx)))
            }));
        div()
            .id("preferences")
            .track_focus(&self.focus)
            .key_context(if self.recording.is_some() {
                crate::hotkeys::RECORDING_CONTEXT
            } else {
                "Preferences"
            })
            .on_key_down(cx.listener(Self::key_down))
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
                    .flex_none()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Preferences"),
            )
            .child(
                div().flex_1().min_h_0().flex().child(nav).child(
                    div()
                        .id("prefs-page")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .px(px(24.))
                        .py(px(20.))
                        .child(page),
                ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(t.border)
                    .when(self.page == PrefsPage::HotKeys, |d| {
                        d.child(
                            button(&t, "Restore Defaults")
                                .id("prefs-restore-defaults")
                                .debug_selector(|| "prefs-restore-defaults".into())
                                .active(|s| s.opacity(0.75))
                                .flex_none()
                                .tab_ring()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.restore_defaults(cx)
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text_xs())
                            .text_color(t.warn_text)
                            .debug_selector(|| "prefs-note".into())
                            .children(self.note.clone()),
                    )
                    .child(
                        button(&t, "Cancel")
                            .id("prefs-cancel")
                            .debug_selector(|| "prefs-cancel".into())
                            .active(|s| s.opacity(0.75))
                            .flex_none()
                            .tab_ring()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(PreferencesEvent::Cancel)
                            })),
                    )
                    .child(
                        primary_button(&t, "OK")
                            .id("prefs-ok")
                            .debug_selector(|| "prefs-ok".into())
                            .active(|s| s.opacity(0.75))
                            .flex_none()
                            .tab_ring()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                cx.emit(PreferencesEvent::Save(this.values.clone()))
                            })),
                    ),
            )
    }
}
