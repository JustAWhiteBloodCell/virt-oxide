//! A running VM's serial console: the guest's text on an 80x24 screen,
//! and typing sent back as a VT100 would. Click in it to type; every key
//! then goes to the guest, like a grabbed graphical console.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;

use gpui::{Context, EventEmitter, FocusHandle, KeyDownEvent, Window, div, prelude::*, px};
use vo_core::terminal::{Terminal, key_bytes};

use crate::console::GRABBED_CONTEXT;
use crate::theme::MONO_FONT;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerialEvent {
    /// The guest or host hung up.
    Closed,
}

pub struct SerialView {
    name: String,
    term: Terminal,
    writer: Option<UnixStream>,
    focus: FocusHandle,
}

impl EventEmitter<SerialEvent> for SerialView {}

impl SerialView {
    pub fn new(name: &str, stream: UnixStream, cx: &mut Context<Self>) -> Self {
        use futures::StreamExt;
        let writer = stream.try_clone().ok();
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Vec<u8>>();
        let mut reader = stream;
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.unbounded_send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Some(chunk) = rx.next().await {
                let alive = this.update(cx, |v, cx| {
                    v.term.feed(&chunk);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |v, cx| {
                v.writer = None;
                cx.emit(SerialEvent::Closed);
            });
        })
        .detach();
        Self {
            name: name.to_owned(),
            term: Terminal::new(80, 24),
            writer,
            focus: cx.focus_handle(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The screen as text, one line per row.
    pub fn text(&self) -> String {
        self.term
            .lines()
            .map(|l| l.trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Shows `bytes` as if the guest wrote them.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.term.feed(bytes);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    fn send(&mut self, bytes: &[u8]) {
        if let Some(w) = &mut self.writer
            && w.write_all(bytes).is_err()
        {
            self.writer = None;
        }
    }

    fn key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        // Ctrl+Alt combinations stay the app's (Ctrl+Alt+Ins, full screen).
        if k.modifiers.control && k.modifiers.alt {
            return;
        }
        if let Some(bytes) = key_bytes(&k.key, k.key_char.as_deref(), k.modifiers.control) {
            self.send(&bytes);
            cx.stop_propagation();
        }
    }
}

impl Render for SerialView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::theme::active(cx);
        let focused = self.focus.is_focused(window);
        let (ccol, crow) = self.term.cursor();
        let fg = gpui::hsla(0., 0., 0.85, 1.);
        let rows = self.term.lines().enumerate().map(|(r, line)| {
            let row = div().h(px(18.)).flex().whitespace_nowrap();
            if r != crow || !focused {
                return row.child(line);
            }
            let chars: Vec<char> = line.chars().collect();
            let before: String = chars[..ccol.min(chars.len())].iter().collect();
            let at: String = chars.get(ccol).map_or(" ".into(), |c| c.to_string());
            let after: String = chars
                .get(ccol + 1..)
                .map_or(String::new(), |s| s.iter().collect());
            row.child(before)
                .child(div().bg(fg).text_color(gpui::black()).child(at))
                .child(after)
        });
        div()
            .id("serial-console")
            .debug_selector(|| "serial-console".into())
            .key_context(if focused {
                GRABBED_CONTEXT
            } else {
                "SerialConsole"
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .flex_1()
            .size_full()
            .min_h_0()
            .p(px(12.))
            .bg(gpui::black())
            .text_color(fg)
            .font_family(MONO_FONT)
            .text_size(px(14.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(rows)
            .when(!focused, |d| {
                d.child(
                    div()
                        .mt(px(8.))
                        .text_color(t.text_muted)
                        .font_family(crate::theme::UI_FONT)
                        .text_size(px(12.))
                        .child("Click to type in the serial console"),
                )
            })
    }
}
