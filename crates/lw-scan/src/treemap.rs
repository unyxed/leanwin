//! Squarified treemap layout on a grid of terminal cells.
//!
//! Why it exists: the Map view of the analyzer shows each folder's children as rectangles whose
//! areas follow their sizes. The layout is pure arithmetic, so it is tested on its own: the
//! tiles must cover the area exactly, never overlap, and have areas close to their weights.
//! Terminal cells are about twice as tall as wide; the layout accounts for that so tiles look
//! square on screen, not stretched.

// Sizes only set proportions here; losing the low bits of a multi-petabyte size is harmless.
#![allow(clippy::cast_precision_loss)]

/// A rectangle of whole cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cells {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width in cells.
    pub w: u32,
    /// Height in cells.
    pub h: u32,
}

impl Cells {
    /// True when the rectangle holds no cell.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

/// How much taller than wide a terminal cell is.
const CELL_ASPECT: f64 = 2.0;

#[derive(Clone, Copy)]
struct Frac {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Lays out one tile per weight inside `area`, in the given order (callers pass weights biggest
/// first for the best shapes). Zero weights get an empty tile. The result has one entry per weight.
#[must_use]
pub fn layout(weights: &[u64], area: Cells) -> Vec<Cells> {
    let mut out = vec![Cells::default(); weights.len()];
    let total: f64 = weights.iter().map(|w| *w as f64).sum();
    if total <= 0.0 || area.is_empty() {
        return out;
    }
    let mut free = Frac {
        x: f64::from(area.x),
        y: f64::from(area.y),
        w: f64::from(area.w),
        h: f64::from(area.h),
    };
    let scale = f64::from(area.w) * f64::from(area.h) / total;
    let items: Vec<(usize, f64)> = weights
        .iter()
        .enumerate()
        .filter(|(_, w)| **w > 0)
        .map(|(i, w)| (i, *w as f64 * scale))
        .collect();
    let mut fracs: Vec<(usize, Frac)> = Vec::with_capacity(items.len());
    let mut at = 0;
    while at < items.len() {
        // Grow the row while the worst tile shape keeps improving.
        // Physical shape: a cell is `CELL_ASPECT` times taller than wide.
        let along_width = free.w >= free.h * CELL_ASPECT;
        let side = if along_width {
            free.h * CELL_ASPECT
        } else {
            free.w
        };
        let mut end = at + 1;
        let mut worst = worst_ratio(&items[at..end], side);
        while end < items.len() {
            let next = worst_ratio(&items[at..=end], side);
            if next > worst {
                break;
            }
            worst = next;
            end += 1;
        }
        let row_area: f64 = items[at..end].iter().map(|(_, a)| a).sum();
        if along_width {
            // A column on the left, tiles stacked top to bottom.
            let col_w = if free.h > 0.0 { row_area / free.h } else { 0.0 };
            let mut y = free.y;
            for (i, a) in &items[at..end] {
                let h = if col_w > 0.0 { a / col_w } else { 0.0 };
                fracs.push((
                    *i,
                    Frac {
                        x: free.x,
                        y,
                        w: col_w,
                        h,
                    },
                ));
                y += h;
            }
            free.x += col_w;
            free.w -= col_w;
        } else {
            // A band on top, tiles side by side.
            let band_h = if free.w > 0.0 { row_area / free.w } else { 0.0 };
            let mut x = free.x;
            for (i, a) in &items[at..end] {
                let w = if band_h > 0.0 { a / band_h } else { 0.0 };
                fracs.push((
                    *i,
                    Frac {
                        x,
                        y: free.y,
                        w,
                        h: band_h,
                    },
                ));
                x += w;
            }
            free.y += band_h;
            free.h -= band_h;
        }
        at = end;
    }
    // Snap shared edges to the same cell boundary so tiles tile exactly.
    let right = area.x + area.w;
    let bottom = area.y + area.h;
    for (i, f) in fracs {
        let x0 = snap(f.x, area.x, right);
        let y0 = snap(f.y, area.y, bottom);
        let x1 = snap(f.x + f.w, area.x, right);
        let y1 = snap(f.y + f.h, area.y, bottom);
        out[i] = Cells {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        };
    }
    out
}

// `r` is clamped into `low..high` (both `u32`) before the cast, so nothing is truncated.
#[allow(clippy::cast_possible_truncation)]
fn snap(v: f64, low: u32, high: u32) -> u32 {
    let r = v.round();
    if r <= f64::from(low) {
        low
    } else if r >= f64::from(high) {
        high
    } else {
        // `r` is within `low..high`, so it fits.
        low + u32::try_from((r - f64::from(low)) as i64).unwrap_or(0)
    }
}

/// The worst width-to-height ratio among the tiles of one row laid along a side of `side`
/// (in cell-aspect-corrected units).
fn worst_ratio(row: &[(usize, f64)], side: f64) -> f64 {
    let sum: f64 = row.iter().map(|(_, a)| a * CELL_ASPECT).sum();
    if sum <= 0.0 || side <= 0.0 {
        return f64::MAX;
    }
    let mut worst: f64 = 1.0;
    for (_, a) in row {
        if *a <= 0.0 {
            continue;
        }
        let r = (side * side * a * CELL_ASPECT) / (sum * sum);
        worst = worst.max(r).max(1.0 / r);
    }
    worst
}
