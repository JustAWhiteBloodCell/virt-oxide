//! Text typed into a guest key by key (VM > Type Text…).

use vo_vnc::keysym::{TypedKey, text_keys};

fn k(keysym: u32, shift: bool) -> TypedKey {
    TypedKey { keysym, shift }
}

#[test]
fn text_becomes_key_presses_with_shift_where_a_us_keyboard_needs_it() {
    assert_eq!(
        text_keys("Hi! a_b|~"),
        [
            k('H' as u32, true),
            k('i' as u32, false),
            k('!' as u32, true),
            k(' ' as u32, false),
            k('a' as u32, false),
            k('_' as u32, true),
            k('b' as u32, false),
            k('|' as u32, true),
            k('~' as u32, true),
        ]
    );
}

#[test]
fn lines_and_tabs_press_enter_and_tab() {
    const RETURN: u32 = 0xff0d;
    const TAB: u32 = 0xff09;
    // Windows line endings are one Enter, not two.
    assert_eq!(
        text_keys("a\r\nb\n\tc"),
        [
            k('a' as u32, false),
            k(RETURN, false),
            k('b' as u32, false),
            k(RETURN, false),
            k(TAB, false),
            k('c' as u32, false),
        ]
    );
}

#[test]
fn every_printable_ascii_character_can_be_typed() {
    for c in (0x20u8..0x7f).map(char::from) {
        let keys = text_keys(&c.to_string());
        assert_eq!(keys.len(), 1, "{c:?}");
        assert!(
            vo_vnc::keysym::scancode(keys[0].keysym).is_some(),
            "{c:?} has a key"
        );
    }
}
