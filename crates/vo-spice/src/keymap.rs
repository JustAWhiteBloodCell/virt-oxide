//! X keysyms (what the console view sends, as for VNC) to the PC/AT set 1
//! scancodes SPICE's inputs channel takes. The guest applies its own
//! keyboard layout to the scancodes, so characters map to the key that
//! types them on a US keyboard; Shift is sent separately by the view.

/// The set 1 scancode for `keysym`, with `0x100` added for keys that send
/// an `E0` prefix. `None` for keysyms with no key on a PC keyboard.
pub fn scancode(keysym: u32) -> Option<u32> {
    let named = match keysym {
        0xff08 => 0x0e,           // BackSpace
        0xff09 => 0x0f,           // Tab
        0xff0d => 0x1c,           // Return
        0xff1b => 0x01,           // Escape
        0xffff => 0x153,          // Delete
        0xff63 => 0x152,          // Insert
        0xff50 => 0x147,          // Home
        0xff57 => 0x14f,          // End
        0xff55 => 0x149,          // Prior (Page Up)
        0xff56 => 0x151,          // Next (Page Down)
        0xff51 => 0x14b,          // Left
        0xff52 => 0x148,          // Up
        0xff53 => 0x14d,          // Right
        0xff54 => 0x150,          // Down
        0xffe1 => 0x2a,           // Shift_L
        0xffe2 => 0x36,           // Shift_R
        0xffe3 => 0x1d,           // Control_L
        0xffe4 => 0x11d,          // Control_R
        0xffe9 | 0xffe7 => 0x38,  // Alt_L, Meta_L
        0xffea | 0xfe03 => 0x138, // Alt_R, ISO_Level3_Shift (AltGr)
        0xffeb => 0x15b,          // Super_L
        0xffec => 0x15c,          // Super_R
        0xff67 => 0x15d,          // Menu
        0xffe5 => 0x3a,           // Caps_Lock
        0xff7f => 0x45,           // Num_Lock
        0xff14 => 0x46,           // Scroll_Lock
        0xff61 => 0x137,          // Print
        0xff13 => 0x45,           // Pause (approximation: no make/break pair)
        _ => 0,
    };
    if named != 0 {
        return Some(named);
    }
    // F1..F12; F11 and F12 are not contiguous with F1..F10.
    if (0xffbe..=0xffc9).contains(&keysym) {
        let n = keysym - 0xffbe;
        return Some(match n {
            0..=9 => 0x3b + n,
            10 => 0x57,
            _ => 0x58,
        });
    }
    let c = char::from_u32(keysym).filter(|c| c.is_ascii())?;
    Some(match c.to_ascii_lowercase() {
        '1' | '!' => 0x02,
        '2' | '@' => 0x03,
        '3' | '#' => 0x04,
        '4' | '$' => 0x05,
        '5' | '%' => 0x06,
        '6' | '^' => 0x07,
        '7' | '&' => 0x08,
        '8' | '*' => 0x09,
        '9' | '(' => 0x0a,
        '0' | ')' => 0x0b,
        '-' | '_' => 0x0c,
        '=' | '+' => 0x0d,
        'q' => 0x10,
        'w' => 0x11,
        'e' => 0x12,
        'r' => 0x13,
        't' => 0x14,
        'y' => 0x15,
        'u' => 0x16,
        'i' => 0x17,
        'o' => 0x18,
        'p' => 0x19,
        '[' | '{' => 0x1a,
        ']' | '}' => 0x1b,
        'a' => 0x1e,
        's' => 0x1f,
        'd' => 0x20,
        'f' => 0x21,
        'g' => 0x22,
        'h' => 0x23,
        'j' => 0x24,
        'k' => 0x25,
        'l' => 0x26,
        ';' | ':' => 0x27,
        '\'' | '"' => 0x28,
        '`' | '~' => 0x29,
        '\\' | '|' => 0x2b,
        'z' => 0x2c,
        'x' => 0x2d,
        'c' => 0x2e,
        'v' => 0x2f,
        'b' => 0x30,
        'n' => 0x31,
        'm' => 0x32,
        ',' | '<' => 0x33,
        '.' | '>' => 0x34,
        '/' | '?' => 0x35,
        ' ' => 0x39,
        _ => return None,
    })
}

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
