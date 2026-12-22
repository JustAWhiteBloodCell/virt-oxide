//! The command palette (Ctrl+K, or the toolbar's search box): type a few
//! letters of a VM or a command, pick with the arrows, Enter runs it.

use gpui::{
    Context, Entity, EventEmitter, FontWeight, KeyDownEvent, MouseButton, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use vo_core::palette::{PaletteAction, PaletteItem, search};

use crate::theme::{MONO_FONT, Theme, UI_FONT, text_sm, text_xs};

/// Rows shown at once.
const MAX_ROWS: usize = 9;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteEvent {
    Run(PaletteAction),
    Dismiss,
}

pub struct CommandPalette {
    theme: Theme,
    items: Vec<PaletteItem>,
    input: Entity<InputState>,
    /// Indices into `items` matching the query, best first.
    matches: Vec<usize>,
    /// Position in `matches`.
    selected: usize,
    _sub: Subscription,
}

impl EventEmitter<PaletteEvent> for CommandPalette {}

impl CommandPalette {
    pub fn new(items: Vec<PaletteItem>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search VMs, hosts, commands"));
        let sub = cx.subscribe(&input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.refilter(cx);
            }
        });
        Self {
            theme: Theme::dark(),
            matches: (0..items.len()).collect(),
            items,
            input,
            selected: 0,
            _sub: sub,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.focus(window, cx));
    }

    pub fn query(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The labels shown, best first.
    pub fn shown(&self) -> Vec<&str> {
        self.matches
            .iter()
            .map(|&i| self.items[i].label.as_str())
            .collect()
    }

    pub fn selected_label(&self) -> Option<&str> {
        self.matches
            .get(self.selected)
            .map(|&i| self.items[i].label.as_str())
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let q = self.query(cx);
        self.matches = search(&self.items, &q);
        self.selected = 0;
        cx.notify();
    }

    pub fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len() as isize;
        self.selected = (self.selected as isize + by).rem_euclid(n) as usize;
        cx.notify();
    }

    pub fn run_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(&i) = self.matches.get(self.selected) {
            cx.emit(PaletteEvent::Run(self.items[i].action.clone()));
        }
    }

    fn run(&mut self, pos: usize, cx: &mut Context<Self>) {
        self.selected = pos;
        self.run_selected(cx);
    }

    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
            return;
        }
        match k.key.as_str() {
            "down" => self.move_selection(1, cx),
            "up" => self.move_selection(-1, cx),
            "enter" => self.run_selected(cx),
            "escape" => cx.emit(PaletteEvent::Dismiss),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.theme = crate::theme::active(cx);
        let t = self.theme;
        // Keep the selected row in the window of rows shown.
        let start = self.selected.saturating_sub(MAX_ROWS - 1);
        let rows = self
            .matches
            .iter()
            .enumerate()
            .skip(start)
            .take(MAX_ROWS)
            .map(|(pos, &i)| {
                let item = &self.items[i];
                let selected = pos == self.selected;
                let id = format!("palette-row-{pos}");
                let sel = id.clone();
                div()
                    .id(SharedString::from(id))
                    .debug_selector(move || sel.clone())
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(t.selection))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if selected { gpui::white() } else { t.text })
                            .child(item.label.clone()),
                    )
                    .child(
                        div()
                            .text_size(text_xs())
                            .text_color(if selected {
                                t.selection_muted
                            } else {
                                t.text_muted
                            })
                            .child(item.detail.clone()),
                    )
                    .when_some(item.shortcut.clone(), |d, keys| {
                        d.child(
                            div()
                                .px(px(6.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(if selected {
                                    t.selection_muted
                                } else {
                                    t.border_strong
                                })
                                .font_family(MONO_FONT)
                                .text_size(px(11.))
                                .text_color(if selected {
                                    t.selection_muted
                                } else {
                                    t.text_muted
                                })
                                .child(keys),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| this.run(pos, cx)),
                    )
            });
        let empty = self.matches.is_empty();
        div()
            .id("palette")
            .debug_selector(|| "palette".into())
            .w(px(640.))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
            .overflow_hidden()
            .font_family(UI_FONT)
            .text_size(text_sm())
            .text_color(t.text)
            .capture_key_down(cx.listener(Self::key))
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .id("palette-input")
                            .debug_selector(|| "palette-input".into())
                            .child(Input::new(&self.input).appearance(false)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .p(px(6.))
                    .children(rows)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(10.))
                                .text_color(t.text_muted)
                                .child("Nothing matches"),
                        )
                    }),
            )
    }
}
