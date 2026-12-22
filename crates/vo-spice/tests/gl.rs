//! SPICE OpenGL buffers copied into the console's picture.
#![cfg(target_os = "linux")]

use std::io::Write;
use std::os::fd::{FromRawFd, OwnedFd};

use vo_spice::gl::{Gpu, Layout, Scanout, decode_draw};
use vo_spice::surface::{Area, Surface};

/// A memfd standing in for a dmabuf, holding `bytes`.
fn buffer(bytes: &[u8]) -> OwnedFd {
    // SAFETY: a fresh memfd this test owns.
    let fd = unsafe { OwnedFd::from_raw_fd(libc::memfd_create(c"vo-test".as_ptr(), 0)) };
    std::fs::File::from(fd.try_clone().unwrap())
        .write_all(bytes)
        .unwrap();
    fd
}

/// `y0_top` is SPICE's flag as QEMU sets it.
fn layout(fourcc: &[u8; 4], y0_top: bool, stride: u32) -> Layout {
    let mut body = Vec::new();
    for v in [2, 2, stride, u32::from_le_bytes(*fourcc), u32::from(y0_top)] {
        body.extend_from_slice(&v.to_le_bytes());
    }
    Layout::decode(&body).expect("a sane layout")
}

/// Two rows of two pixels, padded to `stride`, in memory order.
fn rows(stride: usize, px: [[u8; 4]; 4]) -> Vec<u8> {
    let mut out = vec![0xee; stride * 2];
    for (i, p) in px.iter().enumerate() {
        let at = (i / 2) * stride + (i % 2) * 4;
        out[at..at + 4].copy_from_slice(p);
    }
    out
}

fn pixel(s: &Surface, x: u32, y: u32) -> [u8; 4] {
    s.pixel(x, y)
}

/// Will's guest came out upside down, flag set or not. spice-gtk (the
/// reference viewer) puts the buffer's first row at the bottom when SPICE's
/// Y0TOP flag is set, and at the top when it isn't; so do we.
#[test]
fn a_buffer_flagged_y0top_is_shown_with_its_first_row_at_the_bottom() {
    // XB24 is R, G, B, X in memory; the stride has 8 bytes of padding per
    // row.
    let red = [255, 0, 0, 0];
    let green = [0, 255, 0, 0];
    let blue = [0, 0, 255, 0];
    let white = [255, 255, 255, 0];
    let l = layout(b"XB24", true, 16);
    let mut gpu = Gpu::new(None);
    let gl = Scanout::new(l, buffer(&rows(16, [red, green, blue, white])), &mut gpu).unwrap();
    let mut s = Surface::new(2, 2);
    gl.copy_into(&mut s, Area::new(0, 0, 2, 2), &mut gpu)
        .unwrap();
    // Top row on screen is the buffer's second row; BGRA out, opaque.
    assert_eq!(pixel(&s, 0, 0), [255, 0, 0, 255], "blue");
    assert_eq!(pixel(&s, 1, 0), [255, 255, 255, 255], "white");
    assert_eq!(pixel(&s, 0, 1), [0, 0, 255, 255], "red");
    assert_eq!(pixel(&s, 1, 1), [0, 255, 0, 255], "green");
}

#[test]
fn only_the_drawn_part_is_copied() {
    let l = layout(b"XR24", false, 8);
    let mut gpu = Gpu::new(None);
    let gl = Scanout::new(l, buffer(&rows(8, [[9, 9, 9, 0]; 4])), &mut gpu).unwrap();
    let mut s = Surface::new(2, 2);
    let drawn = decode_draw(&[1, 0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0, 5, 0, 0, 0]).unwrap();
    gl.copy_into(&mut s, drawn, &mut gpu).unwrap();
    assert_eq!(
        pixel(&s, 1, 1),
        [9, 9, 9, 255],
        "drawn (clipped to the buffer)"
    );
    assert_eq!(pixel(&s, 0, 0), [0, 0, 0, 255], "not drawn");
}

#[test]
fn a_format_the_console_cant_read_is_explained() {
    let l = layout(b"NV12", true, 8);
    let e = Scanout::new(l, buffer(&[0; 16]), &mut Gpu::new(None)).unwrap_err();
    assert!(e.contains("NV12"), "{e}");
}

/// A tiled buffer (padded past stride x height, as AMD's are) that the GPU
/// can't take isn't read from memory, where it would come out scrambled.
#[test]
fn a_padded_buffer_is_not_read_from_memory() {
    let l = layout(b"XR24", true, 8);
    let e = Scanout::new(
        l,
        buffer(&[0; 64]),
        &mut Gpu::new(Some("/dev/dri/renderD200".into())),
    )
    .unwrap_err();
    assert!(
        e.contains("isn't laid out row by row (64 bytes for 2x2)"),
        "{e}"
    );
}

#[test]
fn a_buffer_without_the_y0top_flag_is_shown_with_its_first_row_at_the_top() {
    let (a, b, c, d) = ([1, 0, 0, 0], [2, 0, 0, 0], [3, 0, 0, 0], [4, 0, 0, 0]);
    let l = layout(b"XR24", false, 8);
    let mut gpu = Gpu::new(None);
    let gl = Scanout::new(l, buffer(&rows(8, [a, b, c, d])), &mut gpu).unwrap();
    let mut s = Surface::new(2, 2);
    gl.copy_into(&mut s, Area::new(0, 0, 2, 2), &mut gpu)
        .unwrap();
    assert_eq!(pixel(&s, 0, 0), [1, 0, 0, 255]);
    assert_eq!(pixel(&s, 1, 0), [2, 0, 0, 255]);
    assert_eq!(pixel(&s, 0, 1), [3, 0, 0, 255]);
    assert_eq!(pixel(&s, 1, 1), [4, 0, 0, 255]);
}
