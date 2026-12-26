//! The shortcuts set in Preferences > Hot Keys, bound as GPUI key
//! bindings. Rebinding swaps only virt-oxide's own bindings; text inputs
//! and other component bindings stay.

use std::rc::Rc;

use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate};
use vo_core::hotkeys::{Hotkey, Hotkeys};

/// Key context while Preferences waits for a new shortcut: no app
/// shortcut fires, so the keys can be recorded.
pub const RECORDING_CONTEXT: &str = "RecordingShortcut";

struct Active(Hotkeys);

impl Global for Active {}

/// The shortcuts in use (VMware's unless changed).
pub fn current(cx: &App) -> Hotkeys {
    cx.try_global::<Active>()
        .map(|a| a.0.clone())
        .unwrap_or_default()
}

/// Uses `keys` from now on, in every window.
pub fn set(keys: Hotkeys, cx: &mut App) {
    cx.set_global(Active(keys));
    bind(cx);
}

fn action(h: Hotkey) -> Box<dyn Action> {
    use Hotkey::*;
    match h {
        GrabInput => Box::new(crate::GrabConsole),
        SendCtrlAltDel => Box::new(crate::SendCtrlAltDel),
        FullScreen => Box::new(crate::ToggleFullScreen),
        NextVm => Box::new(crate::NextVm),
        PreviousVm => Box::new(crate::PreviousVm),
        PowerOn => Box::new(crate::PowerOn),
        Pause => Box::new(crate::Pause),
        ShutDown => Box::new(crate::ShutDown),
        PowerOff => Box::new(crate::PowerOff),
        Restart => Box::new(crate::RestartGuest),
        Reset => Box::new(crate::ResetVm),
        Settings => Box::new(crate::OpenSettings),
        Snapshots => Box::new(crate::OpenSnapshots),
        TypeText => Box::new(crate::TypeText),
        PopOut => Box::new(crate::PopOutVm),
        NewVm => Box::new(crate::NewVm),
        OpenVm => Box::new(crate::OpenVm),
        CloseTab => Box::new(crate::CloseTab),
        NextTab => Box::new(crate::NextTab),
        PreviousTab => Box::new(crate::PreviousTab),
        Palette => Box::new(crate::OpenPalette),
        Library => Box::new(crate::ToggleLibrary),
        Preferences => Box::new(crate::OpenPreferences),
        Quit => Box::new(crate::Quit),
    }
}

/// Where each shortcut works. App shortcuts never fire while a console
/// has the grab (every key goes to the guest then, Ctrl+Tab included);
/// Send Ctrl+Alt+Del, Full Screen and the full-screen VM switch do, as in
/// VMware. A popped-out VM window takes the console's, but has no other
/// VM to switch to.
fn contexts(h: Hotkey) -> &'static [&'static str] {
    use Hotkey::*;
    match h {
        GrabInput => &[
            "MainWindow && !ConsoleGrabbed && !RecordingShortcut",
            "PopOut && !ConsoleGrabbed",
        ],
        SendCtrlAltDel | FullScreen => &["MainWindow && !RecordingShortcut", "PopOut"],
        NextVm | PreviousVm => &["MainWindow && !RecordingShortcut"],
        _ => &["MainWindow && !ConsoleGrabbed && !RecordingShortcut"],
    }
}

/// Binds the current shortcuts, replacing virt-oxide's earlier ones.
pub fn bind(cx: &mut App) {
    let keys = current(cx);
    let mut ours = Vec::new();
    for h in Hotkey::all() {
        let Some(k) = keys.keys(h) else {
            continue;
        };
        for ctx in contexts(h) {
            let pred = KeyBindingContextPredicate::parse(ctx).expect("valid context");
            match KeyBinding::load(k, action(h), Some(Rc::new(pred)), false, None, cx) {
                Ok(b) => ours.push(b),
                Err(e) => eprintln!("virt-oxide: can't bind {k} for {h:?}: {e}"),
            }
        }
    }
    // Esc closes the menu or dialog on top, as its Cancel would. It isn't
    // a shortcut to change, and it reaches the guest while a console has
    // the grab.
    ours.push(KeyBinding::new(
        "escape",
        crate::Dismiss,
        Some("MainWindow && !ConsoleGrabbed && !RecordingShortcut"),
    ));
    // Tab and Shift+Tab move between a dialog's controls; likewise fixed,
    // and the guest's while a console has the grab.
    for (keys, next) in [("tab", true), ("shift-tab", false)] {
        let ctx = Some("MainWindow && !ConsoleGrabbed && !RecordingShortcut");
        ours.push(if next {
            KeyBinding::new(keys, crate::FocusNextControl, ctx)
        } else {
            KeyBinding::new(keys, crate::FocusPrevControl, ctx)
        });
    }
    let keymap = cx.key_bindings();
    let others: Vec<KeyBinding> = keymap
        .borrow()
        .bindings()
        .filter(|b| !b.action().name().starts_with("virt_oxide::"))
        .cloned()
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(others);
    cx.bind_keys(ours);
}
