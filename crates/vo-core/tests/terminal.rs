//! The serial console's screen: text a guest writes, with the cursor
//! movement and erasing a Linux console and getty use.

use vo_core::terminal::Terminal;

fn screen(t: &Terminal) -> Vec<String> {
    t.lines().map(|l| l.trim_end().to_owned()).collect()
}

#[test]
fn text_wraps_and_newlines_move_down() {
    let mut t = Terminal::new(10, 3);
    t.feed(b"fedora-41 login: ");
    assert_eq!(screen(&t), ["fedora-41", "login:", ""]);
    assert_eq!(t.cursor(), (7, 1));
    t.feed(b"\r\nPassword:");
    assert_eq!(screen(&t), ["fedora-41", "login:", "Password:"]);
}

#[test]
fn the_screen_scrolls_up_at_the_bottom() {
    let mut t = Terminal::new(10, 2);
    t.feed(b"one\r\ntwo\r\nthree");
    assert_eq!(screen(&t), ["two", "three"]);
    assert_eq!(t.scrollback().last().map(|l| l.trim_end()), Some("one"));
}

#[test]
fn backspace_and_carriage_return_overwrite() {
    let mut t = Terminal::new(20, 1);
    t.feed(b"helo\x08lo\rH");
    assert_eq!(screen(&t), ["Hello"]);
}

#[test]
fn escape_sequences_move_the_cursor_and_erase() {
    let mut t = Terminal::new(10, 3);
    t.feed(b"aaaaaaaaaa\r\nbbbbbbbbbb\r\ncccccccccc");
    // Home, then clear the screen.
    t.feed(b"\x1b[H\x1b[2J");
    assert_eq!(screen(&t), ["", "", ""]);
    assert_eq!(t.cursor(), (0, 0));
    t.feed(b"\x1b[2;4Hx\x1b[1;31mred\x1b[0m");
    assert_eq!(screen(&t), ["", "   xred", ""]);
    // Erase to the end of the line from column 5.
    t.feed(b"\x1b[2;6H\x1b[K");
    assert_eq!(screen(&t), ["", "   xr", ""]);
    // Titles (OSC) are skipped.
    t.feed(b"\x1b]0;title\x07!");
    assert_eq!(screen(&t), ["", "   xr!", ""]);
}

#[test]
fn utf8_is_kept_whole() {
    let mut t = Terminal::new(10, 1);
    t.feed("héllo ✓".as_bytes());
    assert_eq!(screen(&t), ["héllo ✓"]);
}

#[test]
fn keys_send_what_a_vt100_sends() {
    use vo_core::terminal::key_bytes;
    assert_eq!(key_bytes("enter", None, false), Some(b"\r".to_vec()));
    assert_eq!(key_bytes("up", None, false), Some(b"\x1b[A".to_vec()));
    assert_eq!(key_bytes("c", Some("c"), true), Some(vec![3]));
    assert_eq!(key_bytes("a", Some("A"), false), Some(b"A".to_vec()));
    assert_eq!(key_bytes("shift", None, false), None);
}
