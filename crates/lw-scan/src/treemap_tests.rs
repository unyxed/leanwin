//! The treemap must tile its area exactly and follow the weights.

use crate::treemap::{Cells, layout};

fn area(w: u32, h: u32) -> Cells {
    Cells { x: 3, y: 2, w, h }
}

/// Paints every tile onto a grid; panics on overlap. Returns how many cells each tile got.
fn paint(tiles: &[Cells], a: Cells) -> Vec<u32> {
    let mut grid = vec![usize::MAX; (a.w * a.h) as usize];
    let mut counts = vec![0u32; tiles.len()];
    for (i, t) in tiles.iter().enumerate() {
        for y in t.y..t.y + t.h {
            for x in t.x..t.x + t.w {
                assert!(
                    x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h,
                    "tile {i} leaves the area"
                );
                let cell = &mut grid[((y - a.y) * a.w + (x - a.x)) as usize];
                assert_eq!(*cell, usize::MAX, "tile {i} overlaps tile {cell}");
                *cell = i;
                counts[i] += 1;
            }
        }
    }
    assert!(
        grid.iter().all(|c| *c != usize::MAX),
        "a cell is not covered"
    );
    counts
}

#[test]
fn tiles_cover_the_area_exactly_without_overlap() {
    for (w, h) in [(60, 20), (120, 40), (30, 10), (7, 5), (100, 3)] {
        let a = area(w, h);
        let weights = [500, 300, 120, 60, 10, 5, 5, 1];
        let tiles = layout(&weights, a);
        assert_eq!(tiles.len(), weights.len());
        let counts = paint(&tiles, a);
        assert_eq!(counts.iter().sum::<u32>(), w * h);
    }
}

#[test]
fn big_weights_get_big_tiles() {
    let a = area(120, 40);
    let weights = [6000, 3000, 1000];
    let counts = paint(&layout(&weights, a), a);
    let total = f64::from(a.w * a.h);
    for (c, w) in counts.iter().zip(weights) {
        let want = f64::from(u32::try_from(w).unwrap()) / 10_000.0 * total;
        assert!((f64::from(*c) - want).abs() < 0.04 * total, "{c} vs {want}");
    }
    assert!(counts[0] > counts[1] && counts[1] > counts[2]);
}

#[test]
fn zero_weights_get_empty_tiles_and_a_single_item_fills_everything() {
    let a = area(40, 10);
    let tiles = layout(&[0, 100, 0], a);
    assert!(tiles[0].is_empty() && tiles[2].is_empty());
    assert_eq!(tiles[1], a);
    assert_eq!(layout(&[], a).len(), 0);
    assert!(layout(&[0, 0], a).iter().all(Cells::is_empty));
    assert!(
        layout(
            &[5],
            Cells {
                x: 0,
                y: 0,
                w: 0,
                h: 5
            }
        )[0]
        .is_empty()
    );
}

#[test]
fn tiles_are_roughly_square_on_screen() {
    // Equal weights in a wide area: no tile should be a sliver. A cell is twice as tall as wide,
    // so a "square" tile is about twice as many columns as rows.
    let a = area(120, 40);
    let tiles = layout(&[1; 12], a);
    for t in tiles {
        let screen_ratio = f64::from(t.w) / (f64::from(t.h) * 2.0);
        assert!(
            (0.3..3.5).contains(&screen_ratio),
            "{t:?} is {screen_ratio:.2}"
        );
    }
}

#[test]
fn the_same_input_gives_the_same_layout() {
    let a = area(80, 24);
    let w = [900, 400, 400, 100, 50];
    assert_eq!(layout(&w, a), layout(&w, a));
}
