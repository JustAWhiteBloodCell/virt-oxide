//! Damage: which parts of a screen changed, so the console copies and
//! uploads only those (Will: the console "feels very cpu").

use vo_vnc::damage::{Damage, TILE};

fn screen(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| [i as u8, (i >> 8) as u8, 0, 255])
        .collect()
}

#[test]
fn a_new_screen_is_all_damaged_and_taking_it_cleans_it() {
    let (w, h) = (300, 200);
    let mut d = Damage::new(w, h);
    let tiles = d.take_tiles(&screen(w, h));
    // 300x200 in 128px tiles: 3 columns, 2 rows, the last ones cut short.
    assert_eq!(tiles.len(), 6);
    let covered: u32 = tiles.iter().map(|t| t.w * t.h).sum();
    assert_eq!(covered, w * h);
    assert!(
        tiles
            .iter()
            .any(|t| (t.x, t.y, t.w, t.h) == (256, 128, 44, 72))
    );
    assert!(d.is_clean());
    assert!(d.take_tiles(&screen(w, h)).is_empty());
}

#[test]
fn a_small_change_copies_only_its_tile() {
    let (w, h) = (1920, 1080);
    let px = screen(w, h);
    let mut d = Damage::new(w, h);
    d.take_tiles(&px);
    // A blinking text cursor.
    d.mark(300, 140, 2, 16);
    let tiles = d.take_tiles(&px);
    assert_eq!(tiles.len(), 1);
    let t = &tiles[0];
    assert_eq!((t.x, t.y, t.w, t.h), (256, 128, TILE, TILE));
    // Its pixels, row by row, from the screen, with a pixel of its
    // neighbours around it.
    assert_eq!(t.bgra.len(), ((TILE + 2) * (TILE + 2) * 4) as usize);
    let at = |x: u32, y: u32| ((y * w + x) * 4) as usize;
    assert_eq!(&t.bgra[..4], &px[at(255, 127)..at(255, 127) + 4]);
    let last = (((TILE + 2) * (TILE + 2) - 1) * 4) as usize;
    assert_eq!(
        &t.bgra[last..last + 4],
        &px[at(256 + TILE, 128 + TILE)..][..4]
    );
}

/// A scaled console samples between pixels, so each tile carries a pixel
/// of its neighbours; without it the tile edges show as faint seams.
#[test]
fn tiles_carry_a_pixel_of_their_neighbours_so_scaling_shows_no_seams() {
    let (w, h) = (300, 200);
    let mut d = Damage::new(w, h);
    let tiles = d.take_tiles(&screen(w, h));
    let px = screen(w, h);
    let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..4];
    let pixel = |t: &vo_vnc::damage::Tile, x: u32, y: u32| {
        t.bgra[((y * (t.w + 2) + x) * 4) as usize..][..4].to_vec()
    };
    let top = tiles.iter().find(|t| (t.x, t.y) == (128, 0)).unwrap();
    assert_eq!(top.bgra.len(), ((TILE + 2) * (TILE + 2) * 4) as usize);
    // Its left border is the last column of the tile before it.
    assert_eq!(pixel(top, 0, 1), at(127, 0));
    // Above the screen's top edge, the edge repeats.
    assert_eq!(pixel(top, 1, 0), at(128, 0));
    let corner = tiles.iter().find(|t| (t.x, t.y) == (256, 128)).unwrap();
    assert_eq!((corner.w, corner.h), (44, 72));
    assert_eq!(corner.bgra.len(), (46 * 74 * 4) as usize);
    assert_eq!(pixel(corner, 0, 0), at(255, 127));
    // Past the bottom right corner, the corner repeats.
    assert_eq!(pixel(corner, 45, 73), at(299, 199));
    // A change at a tile's edge shows in its neighbour's border, so both
    // are taken again.
    d.mark(127, 50, 1, 1);
    let again: Vec<_> = d
        .take_tiles(&screen(w, h))
        .iter()
        .map(|t| (t.x, t.y))
        .collect();
    assert_eq!(again, [(0, 0), (128, 0)]);
}

#[test]
fn a_change_across_tiles_and_off_the_edge_is_clipped() {
    let mut d = Damage::new(300, 200);
    d.take_tiles(&screen(300, 200));
    d.mark(120, 120, 20, 20); // four tiles meet here
    assert_eq!(d.take_tiles(&screen(300, 200)).len(), 4);
    d.mark(290, 190, 100, 100); // runs off the bottom right
    d.mark(-50, -50, 10, 10); // entirely off the top left
    let tiles = d.take_tiles(&screen(300, 200));
    assert_eq!(tiles.len(), 1);
    assert_eq!((tiles[0].x, tiles[0].y), (256, 128));
}

#[test]
fn a_new_size_damages_everything() {
    let mut d = Damage::new(300, 200);
    d.take_tiles(&screen(300, 200));
    d.resize(640, 480);
    assert_eq!(d.take_tiles(&screen(640, 480)).len(), 5 * 4);
    // The same size again changes nothing.
    d.resize(640, 480);
    assert!(d.is_clean());
}
