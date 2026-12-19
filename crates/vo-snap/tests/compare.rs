use image::{Rgba, RgbaImage};
use vo_snap::{Outcome, Tolerance, compare};

fn solid(w: u32, h: u32, px: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba(px))
}

#[test]
fn identical_images_match() {
    let a = solid(4, 4, [10, 20, 30, 255]);
    assert_eq!(
        compare(&a, &a.clone(), Tolerance::default()),
        Outcome::Match
    );
}

#[test]
fn small_channel_noise_is_tolerated() {
    let a = solid(4, 4, [100, 100, 100, 255]);
    let b = solid(4, 4, [102, 99, 101, 255]);
    assert_eq!(
        compare(
            &a,
            &b,
            Tolerance {
                channel: 2,
                max_pixels: 0
            }
        ),
        Outcome::Match
    );
}

#[test]
fn real_differences_are_counted_and_drawn_in_red() {
    let a = solid(4, 4, [0, 0, 0, 255]);
    let mut b = a.clone();
    b.put_pixel(1, 2, Rgba([255, 255, 255, 255]));
    b.put_pixel(3, 3, Rgba([0, 90, 0, 255]));
    match compare(&a, &b, Tolerance::default()) {
        Outcome::Differs { pixels, diff } => {
            assert_eq!(pixels, 2);
            assert_eq!(diff.get_pixel(1, 2), &Rgba([255, 0, 0, 255]));
            assert_eq!(diff.get_pixel(3, 3), &Rgba([255, 0, 0, 255]));
            // Unchanged pixels are dimmed, not red.
            assert_ne!(diff.get_pixel(0, 0)[0], 255);
        }
        other => panic!("expected a difference, got {other:?}"),
    }
}

#[test]
fn a_few_pixels_can_be_allowed() {
    let a = solid(4, 4, [0, 0, 0, 255]);
    let mut b = a.clone();
    b.put_pixel(0, 0, Rgba([200, 0, 0, 255]));
    assert_eq!(
        compare(
            &a,
            &b,
            Tolerance {
                channel: 2,
                max_pixels: 1
            }
        ),
        Outcome::Match
    );
}

#[test]
fn size_change_is_reported_not_compared() {
    let a = solid(4, 4, [0, 0, 0, 255]);
    let b = solid(5, 4, [0, 0, 0, 255]);
    assert_eq!(
        compare(&a, &b, Tolerance::default()),
        Outcome::SizeChanged {
            expected: (4, 4),
            actual: (5, 4)
        }
    );
}
