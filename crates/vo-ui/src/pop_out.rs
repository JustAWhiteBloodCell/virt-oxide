//! A VM tab popped out into a window of its own: its console (or why there
//! is none) under a small toolbar. The main window keeps owning the VM's
//! tab and console; this window shows them, and closing it brings the VM
//! back to its tab.

use gpui::{
    ClickEvent, Context, FocusHandle, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use vo_model::PowerState;

use crate::icons::{self, Icon};
use crate::main_window::{MainWindow, Power, tool_button};
use crate::theme::{UI_FONT, text_sm, text_xs};
use crate::widgets::{button, primary_button};
use crate::{GrabConsole, SendCtrlAltDel, ToggleFullScreen};

/// The title of `name`'s pop-out window.
pub fn title(name: &str) -> String {
    format!("{name} · virt-oxide")
}

pub struct PopOutWindow {
    main: WeakEntity<MainWindow>,
    host: usize,
    name: String,
    focus: FocusHandle,
    _main_changed: Option<Subscription>,
}

impl PopOutWindow {
    pub fn new(
        main: WeakEntity<MainWindow>,
        host: usize,
        name: String,
        cx: &mut Context<Self>,
    ) -> Self {
        // Redraw with the main window: its VM state and console live there.
        let sub = main
            .upgrade()
            .map(|m| cx.observe(&m, |_, _, cx| cx.notify()));
        Self {
            main,
            host,
            name,
            focus: cx.focus_handle(),
            _main_changed: sub,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn with_main(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut MainWindow, &str, &mut Context<MainWindow>),
    ) {
        let name = self.name.clone();
        if let Some(m) = self.main.upgrade() {
            m.update(cx, |m, cx| f(m, &name, cx));
        }
    }

    fn power(&mut self, action: Power, cx: &mut Context<Self>) {
        let host = self.host;
        self.with_main(cx, |m, name, cx| m.power_vm(host, name, action, cx));
    }

    fn console(&self, cx: &gpui::App) -> Option<gpui::Entity<crate::console::ConsoleView>> {
        self.main
            .upgrade()?
            .read(cx)
            .console_of(self.host, &self.name)
    }

    fn send_ctrl_alt_del(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.console(cx) {
            c.update(cx, |c, _| c.send_ctrl_alt_del());
        }
    }

    fn dock(&mut self, cx: &mut Context<Self>) {
        let host = self.host;
        self.with_main(cx, |m, name, cx| m.dock(host, name, cx));
    }
}

impl Render for PopOutWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::theme::active(cx);
        let Some(main) = self.main.upgrade() else {
            return div().size_full().bg(t.bg).into_any_element();
        };
        // Follow a rename: the main window knows which VM this window shows.
        let id = window.window_handle().window_id();
        if let Some((host, name)) = main.read(cx).popped_vm(id)
            && (host, name.as_str()) != (self.host, self.name.as_str())
        {
            self.host = host;
            self.name = name;
            window.set_window_title(&title(&self.name));
        }
        let m = main.read(cx);
        let state = m.state_of(self.host, &self.name);
        let console = m.console_of(self.host, &self.name);
        // The main window's status-bar hint: how input goes to the VM and
        // how to get it back.
        let hint = console.as_ref().map(|c| m.input_hint(c.read(cx), cx));
        let connecting = m.console_connecting(self.host, &self.name);
        let can_pause = m.can_pause(self.host);
        let labels = m.toolbar_labels();
        let full = window.is_fullscreen();

        let allowed = |a: Power| {
            let pauses = matches!(a, Power::Pause | Power::Resume);
            state.is_some_and(|s| a.allowed(s)) && (!pauses || can_pause)
        };
        let power = |id, icon, label, keys, action: Power, color, cx: &mut Context<Self>| {
            tool_button(t, labels, id, icon, label, keys, allowed(action), color, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.power(action, cx)))
        };
        let pause = if state == Some(PowerState::Paused) {
            power(
                "pop-resume",
                Icon::Play,
                "Resume",
                None,
                Power::Resume,
                None,
                cx,
            )
        } else {
            power(
                "pop-pause",
                Icon::Pause,
                "Pause",
                None,
                Power::Pause,
                None,
                cx,
            )
        };
        let sep = || div().w(px(1.)).h(px(22.)).mx(px(6.)).bg(t.border_strong);
        let has_console = console.is_some();
        let toolbar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(10.))
            .py(px(6.))
            .bg(t.surface)
            .border_b_1()
            .border_color(t.border)
            .child(power(
                "pop-power-on-tool",
                Icon::Play,
                "Power on",
                None,
                Power::On,
                Some(t.ok),
                cx,
            ))
            .child(pause)
            .child(power(
                "pop-shut-down",
                Icon::Power,
                "Shut down",
                None,
                Power::ShutDown,
                None,
                cx,
            ))
            .child(power(
                "pop-power-off",
                Icon::Unplug,
                "Power off",
                None,
                Power::Off,
                None,
                cx,
            ))
            .child(sep())
            .child(
                tool_button(
                    t,
                    labels,
                    "pop-ctrl-alt-del",
                    Icon::Keyboard,
                    "Send Ctrl+Alt+Del",
                    Some(vo_core::hotkeys::Hotkey::SendCtrlAltDel),
                    has_console,
                    None,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send_ctrl_alt_del(cx))),
            )
            .child(
                tool_button(
                    t,
                    labels,
                    "pop-fullscreen",
                    Icon::Maximize,
                    "Full screen",
                    Some(vo_core::hotkeys::Hotkey::FullScreen),
                    has_console,
                    None,
                    cx,
                )
                .on_click(cx.listener(|_, _: &ClickEvent, window, _| window.toggle_fullscreen())),
            )
            .child(div().flex_1())
            .child(
                tool_button(
                    t,
                    labels,
                    "pop-dock",
                    Icon::Dock,
                    "Bring back to tab",
                    None,
                    true,
                    None,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.dock(cx))),
            );

        let running = matches!(state, Some(PowerState::Running | PowerState::Paused));
        let message = |id: &'static str, text: String| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex_1()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(14.))
                .text_color(t.text_muted)
                .child(text)
        };
        let body = match console {
            Some(c) => c.into_any_element(),
            None if running && connecting => message(
                "pop-connecting",
                format!("Connecting to {}'s display…", self.name),
            )
            .bg(gpui::black())
            .into_any_element(),
            None if running => message("pop-console-closed", "The console closed.".into())
                .bg(gpui::black())
                .child(
                    button(&t, "Reconnect")
                        .id("pop-reconnect")
                        .active(|s| s.opacity(0.75))
                        .debug_selector(|| "pop-reconnect".into())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let host = this.host;
                            this.with_main(cx, |m, name, cx| m.reconnect(host, name, cx));
                        })),
                )
                .into_any_element(),
            None => message(
                "pop-powered-off",
                format!(
                    "{} is {}.",
                    self.name,
                    state.map_or("not listed", |s| s.label())
                ),
            )
            .bg(t.bg)
            .child(icons::icon(Icon::Monitor, 40., t.text_muted, cx))
            .when(allowed(Power::On), |d| {
                d.child(
                    primary_button(&t, "Power On")
                        .id("pop-power-on")
                        .active(|s| s.opacity(0.75))
                        .debug_selector(|| "pop-power-on".into())
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.power(Power::On, cx)),
                        ),
                )
            })
            .into_any_element(),
        };

        div()
            .key_context("PopOut")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SendCtrlAltDel, _, cx| this.send_ctrl_alt_del(cx)))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &GrabConsole, window, cx| {
                if let Some(c) = this.console(cx) {
                    c.update(cx, |c, cx| c.grab(window, cx));
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .font_family(UI_FONT)
            .text_size(text_sm())
            .when(!full, |d| d.child(toolbar))
            .child(div().flex_1().min_h_0().flex().child(body))
            .when_some(hint.filter(|_| !full), |d, h| {
                d.child(
                    div()
                        .h(px(28.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .bg(t.chrome)
                        .border_t_1()
                        .border_color(t.border)
                        .text_size(text_xs())
                        .text_color(t.text_muted)
                        .child(
                            div()
                                .debug_selector(|| "pop-console-hint".into())
                                .min_w_0()
                                .truncate()
                                .child(h),
                        ),
                )
            })
            .into_any_element()
    }
}
