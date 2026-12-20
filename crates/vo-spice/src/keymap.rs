//! X keysyms (what the console view sends, as for VNC) to the PC/AT set 1
//! scancodes SPICE's inputs channel takes. The guest applies its own
//! keyboard layout to the scancodes, so characters map to the key that
//! types them on a US keyboard; Shift is sent separately by the view.

pub use vo_vnc::keysym::scancode;

/// The 32-bit value SPICE's KEY_DOWN / KEY_UP carry for `code` (from
/// [`scancode`]): the make or break byte, after an `E0` prefix byte for
/// extended keys, little-endian.
pub fn wire(code: u32, down: bool) -> u32 {
    let byte = (code & 0x7f) | if down { 0 } else { 0x80 };
    if code >= 0x100 {
        (byte << 8) | 0xe0
    } else {
        byte
    }
}
