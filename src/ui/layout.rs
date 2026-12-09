//! The density ladder.  Requirement #1 is that **every server is visible on one
//! screen**, so `auto` walks from the most detailed layout to the densest and
//! takes the first one in which *all* hosts fit:
//!
//! ```text
//! cards (1 GPU column) → cards (2 GPU columns) → compact cards
//!   → rows (1…k columns) → tiles (2 lines) → micro tiles (1 line) → scroll
//! ```
//! Scrolling only happens beyond what the screen can physically hold (or when the
//! user forces a specific view).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Cards,
    Compact,
    Rows,
    Tiles,
    Micro,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Level::Cards => "cards",
            Level::Compact => "compact",
            Level::Rows => "rows",
            Level::Tiles => "tiles",
            Level::Micro => "micro",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Auto,
    Cards,
    Compact,
    Rows,
    Tiles,
}

impl ViewMode {
    pub const ALL: [ViewMode; 5] =
        [ViewMode::Auto, ViewMode::Cards, ViewMode::Compact, ViewMode::Rows, ViewMode::Tiles];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == s || (s == "table" && *v == ViewMode::Rows))
    }

    pub fn name(self) -> &'static str {
        match self {
            ViewMode::Auto => "auto",
            ViewMode::Cards => "cards",
            ViewMode::Compact => "compact",
            ViewMode::Rows => "rows",
            ViewMode::Tiles => "tiles",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|v| *v == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// What the planner needs to know about a host.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    pub ngpu: usize,
    pub gerr: bool,
}

/// Rectangle for the host at display position `pos`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub pos: usize,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub level: Level,
    pub places: Vec<Place>,
    /// Column headers (rows level).
    pub headers: Vec<Place>,
    pub total_h: i32,
    pub gpu_cols: usize,
    /// Row-major grid columns (cards, compact, tiles).
    pub grid_cols: usize,
    /// Column-major layout: rows per column (rows level), else 0.
    pub rows_per_col: usize,
    /// Everything is visible without scrolling.
    pub fits: bool,
}

pub const CARD_MAX_W: i32 = 150;
const CARD_PREF_W: i32 = 84;
const COMPACT_PREF_W: i32 = 64;
const COMPACT_MIN_W: i32 = 34;
pub const COMPACT_CELL: i32 = 22;
pub const ROW_MIN_W: i32 = 34;
pub const ROW_GAP: i32 = 3;
const MAX_EXTRA: i32 = 12;

pub fn card_min_w(gpu_cols: usize) -> i32 {
    if gpu_cols >= 2 { 66 } else { 40 }
}

pub fn card_h(s: &Shape, gpu_cols: usize) -> i32 {
    5 + if s.ngpu > 0 {
        1 + s.ngpu.div_ceil(gpu_cols) as i32
    } else if s.gerr {
        2
    } else {
        0
    }
}

pub fn compact_per_row(w: i32) -> usize {
    ((w - 4 + 3) / (COMPACT_CELL + 3)).max(1) as usize
}

pub fn compact_h(s: &Shape, w: i32) -> i32 {
    3 + if s.ngpu > 0 {
        s.ngpu.div_ceil(compact_per_row(w)) as i32
    } else if s.gerr {
        1
    } else {
        0
    }
}

type HeightFn<'a> = &'a dyn Fn(&Shape, i32) -> i32;

/// Best column count for a grid of boxes that fits in `h`: (cols, total height).
#[allow(clippy::too_many_arguments)]
fn grid(shapes: &[Shape], w: i32, h: i32, min_w: i32, pref_w: i32, height: HeightFn, gap: i32) -> Option<(usize, i32)> {
    let n = shapes.len();
    let mut best: Option<(i32, usize, i32)> = None;
    for cols in 1..=n {
        let cw = (w - gap * (cols as i32 - 1)) / cols as i32;
        if cw < min_w {
            break;
        }
        if cols < n && cw > CARD_MAX_W {
            continue;
        }
        let total: i32 = shapes.chunks(cols).map(|row| row.iter().map(|s| height(s, cw)).max().unwrap_or(0)).sum();
        if total > h {
            continue;
        }
        let empty = (cols - n % cols) % cols;
        let score = (cw - pref_w).abs() + 25 * empty as i32;
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, cols, total));
        }
    }
    best.map(|(_, c, t)| (c, t))
}

fn place_grid(shapes: &[Shape], w: i32, cols: usize, height: HeightFn, extra: i32, gap: i32) -> (Vec<Place>, i32) {
    let avail = w - gap * (cols as i32 - 1);
    let base = avail / cols as i32;
    let rem = avail % cols as i32;
    let mut places = Vec::with_capacity(shapes.len());
    let mut y = 0;
    for (r, row) in shapes.chunks(cols).enumerate() {
        let rh = row.iter().map(|s| height(s, base)).max().unwrap_or(1) + extra;
        let mut x = 0;
        for c in 0..row.len() {
            let cw = base + i32::from((c as i32) < rem);
            places.push(Place { pos: r * cols + c, x, y, w: cw, h: rh });
            x += cw + gap;
        }
        y += rh;
    }
    (places, y)
}

#[allow(clippy::too_many_arguments)]
fn boxes(
    level: Level,
    shapes: &[Shape],
    (w, h, gap): (i32, i32, i32),
    cols: usize,
    gc: usize,
    height: HeightFn,
    extra: i32,
) -> Plan {
    let (places, total) = place_grid(shapes, w, cols, height, extra, gap);
    Plan {
        level,
        places,
        headers: vec![],
        total_h: total,
        gpu_cols: gc,
        grid_cols: cols,
        rows_per_col: 0,
        fits: total <= h,
    }
}

fn cards(shapes: &[Shape], w: i32, h: i32, gc: usize, fill: bool, overflow: bool, gap: i32) -> Option<Plan> {
    let hf = move |s: &Shape, _w: i32| card_h(s, gc);
    let (cols, total) = match grid(shapes, w, h, card_min_w(gc), CARD_PREF_W, &hf, gap) {
        Some(x) => x,
        None if overflow => (((w + gap) / (card_min_w(gc) + gap)).clamp(1, shapes.len() as i32) as usize, h),
        None => return None,
    };
    let nrows = shapes.len().div_ceil(cols) as i32;
    let extra = if fill { ((h - total) / nrows).clamp(0, MAX_EXTRA) } else { 0 };
    Some(boxes(Level::Cards, shapes, (w, h, gap), cols, gc, &hf, extra))
}

fn compact(shapes: &[Shape], w: i32, h: i32, overflow: bool, gap: i32) -> Option<Plan> {
    let hf = |s: &Shape, cw: i32| compact_h(s, cw);
    let cols = match grid(shapes, w, h, COMPACT_MIN_W, COMPACT_PREF_W, &hf, gap) {
        Some((c, _)) => c,
        None if overflow => ((w + gap) / (COMPACT_MIN_W + gap)).clamp(1, shapes.len() as i32) as usize,
        None => return None,
    };
    Some(boxes(Level::Compact, shapes, (w, h, gap), cols, 1, &hf, 0))
}

fn rows(n: usize, w: i32, h: i32, overflow: bool) -> Option<Plan> {
    let max_k = ((w + ROW_GAP) / (ROW_MIN_W + ROW_GAP)).max(1) as usize;
    let k = match (1..=max_k.min(n)).find(|&k| (n.div_ceil(k) as i32) < h) {
        Some(k) => k,
        None if overflow => max_k.min(n).max(1),
        None => return None,
    };
    let per = n.div_ceil(k);
    let cw = (w - ROW_GAP * (k as i32 - 1)) / k as i32;
    let places = (0..n)
        .map(|i| Place { pos: i, x: (i / per) as i32 * (cw + ROW_GAP), y: 1 + (i % per) as i32, w: cw, h: 1 })
        .collect();
    let headers = (0..k).map(|c| Place { pos: c, x: c as i32 * (cw + ROW_GAP), y: 0, w: cw, h: 1 }).collect();
    let total = per as i32 + 1;
    Some(Plan {
        level: Level::Rows,
        places,
        headers,
        total_h: total,
        gpu_cols: 1,
        grid_cols: k,
        rows_per_col: per,
        fits: total <= h,
    })
}

fn tiles(n: usize, w: i32, h: i32, two_line: bool, overflow: bool) -> Option<Plan> {
    let widths: &[i32] = if two_line { &[26, 22, 18, 16, 14] } else { &[18, 16, 14, 12, 10, 8] };
    let lines = if two_line { 2 } else { 1 };
    let fit = widths.iter().find(|&&tw| (n.div_ceil((w / tw).max(1) as usize) as i32) * lines <= h);
    let tw = match fit {
        Some(&tw) => tw,
        None if overflow => *widths.last().unwrap(),
        None => return None,
    };
    let per_row = ((w / tw).max(1) as usize).min(n);
    let nrows = n.div_ceil(per_row) as i32;
    // one blank line between two-line tiles when there is room
    let th = if two_line && nrows * 3 <= h { 3 } else { lines };
    let cw = w / per_row as i32;
    let places = (0..n)
        .map(|i| Place { pos: i, x: (i % per_row) as i32 * cw, y: (i / per_row) as i32 * th, w: cw, h: lines })
        .collect();
    let total = nrows * th;
    Some(Plan {
        level: if two_line { Level::Tiles } else { Level::Micro },
        places,
        headers: vec![],
        total_h: total,
        gpu_cols: 1,
        grid_cols: per_row,
        rows_per_col: 0,
        fits: total <= h,
    })
}

/// Choose the layout for `shapes` (in display order) inside a `w`×`h` body.
/// `fill` hands spare rows to full cards (per-core strips, history graphs).
pub fn plan(shapes: &[Shape], w: i32, h: i32, mode: ViewMode, fill: bool) -> Plan {
    plan_with(shapes, w, h, mode, fill, 0)
}

/// `plan` with a one-column gutter between cards where that costs nothing: the
/// same level, columns and GPU columns as without it (else no gutter).
pub fn plan_spaced(shapes: &[Shape], w: i32, h: i32, mode: ViewMode, fill: bool) -> Plan {
    let tight = plan_with(shapes, w, h, mode, fill, 0);
    if !matches!(tight.level, Level::Cards | Level::Compact) {
        return tight;
    }
    let airy = plan_with(shapes, w, h, mode, fill, 1);
    let same = (airy.level, airy.grid_cols, airy.gpu_cols, airy.fits)
        == (tight.level, tight.grid_cols, tight.gpu_cols, tight.fits);
    if same { airy } else { tight }
}

/// `plan` with a `gap`-column gutter between cards.
pub fn plan_with(shapes: &[Shape], w: i32, h: i32, mode: ViewMode, fill: bool, gap: i32) -> Plan {
    let n = shapes.len();
    if n == 0 || w <= 0 || h <= 0 {
        return Plan {
            level: Level::Rows,
            places: vec![],
            headers: vec![],
            total_h: 0,
            gpu_cols: 1,
            grid_cols: 1,
            rows_per_col: 0,
            fits: true,
        };
    }
    let found = match mode {
        ViewMode::Auto => cards(shapes, w, h, 1, fill, false, gap)
            .or_else(|| cards(shapes, w, h, 2, fill, false, gap))
            .or_else(|| compact(shapes, w, h, false, gap))
            .or_else(|| rows(n, w, h, false))
            .or_else(|| tiles(n, w, h, true, false))
            .or_else(|| tiles(n, w, h, false, false)),
        ViewMode::Cards => {
            cards(shapes, w, h, 1, fill, false, gap).or_else(|| cards(shapes, w, h, 2, fill, false, gap))
        }
        ViewMode::Compact => compact(shapes, w, h, false, gap),
        ViewMode::Rows => rows(n, w, h, false),
        ViewMode::Tiles => tiles(n, w, h, true, false).or_else(|| tiles(n, w, h, false, false)),
    };
    found.unwrap_or_else(|| {
        let p = match mode {
            ViewMode::Cards => cards(shapes, w, h, 1, false, true, gap),
            ViewMode::Compact => compact(shapes, w, h, true, gap),
            ViewMode::Rows => rows(n, w, h, true),
            ViewMode::Auto | ViewMode::Tiles => tiles(n, w, h, false, true),
        };
        p.expect("overflow layouts always exist")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(p: &Plan, n: usize, w: i32, h: i32) {
        assert_eq!(p.places.len(), n);
        let mut seen = vec![false; n];
        for a in &p.places {
            assert!(!seen[a.pos], "duplicate position");
            seen[a.pos] = true;
            assert!(a.x >= 0 && a.w > 0 && a.x + a.w <= w, "x out of range: {a:?} w={w}");
            if p.fits {
                assert!(a.y >= 0 && a.y + a.h <= h, "y out of range: {a:?} h={h}");
            }
            for b in &p.places {
                if a.pos != b.pos {
                    let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                    assert!(apart, "overlap {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn every_host_fits_when_physically_possible() {
        let sizes = [(80, 22), (100, 28), (120, 38), (160, 43), (200, 48), (250, 68)];
        for &(w, h) in &sizes {
            for n in [1, 2, 3, 5, 8, 12, 20, 40, 80, 160, 320] {
                for ngpu in [0, 4, 8, 16] {
                    let shapes = vec![Shape { ngpu, gerr: false }; n];
                    let p = plan(&shapes, w, h, ViewMode::Auto, true);
                    check(&p, n, w, h);
                    let capacity = (w / 8) as usize * h as usize; // micro tiles, 8 cells each
                    if n <= capacity {
                        assert!(p.fits, "n={n} ngpu={ngpu} {w}x{h} must fit, got {:?}", p.level);
                    }
                }
            }
        }
    }

    #[test]
    fn most_detailed_layout_wins() {
        let s8 = |n| vec![Shape { ngpu: 8, gerr: false }; n];
        assert_eq!(plan(&s8(5), 190, 48, ViewMode::Auto, true).level, Level::Cards);
        assert_eq!(plan(&s8(5), 120, 24, ViewMode::Auto, true).level, Level::Compact);
        assert_eq!(plan(&s8(5), 80, 22, ViewMode::Auto, true).level, Level::Rows);
        assert_eq!(plan(&s8(60), 200, 48, ViewMode::Auto, true).level, Level::Rows);
        let p = plan(&s8(300), 200, 48, ViewMode::Auto, true);
        assert!(matches!(p.level, Level::Tiles | Level::Micro) && p.fits);
    }

    #[test]
    fn gutters_never_cost_detail() {
        let shapes: Vec<Shape> = (0..6).map(|i| Shape { ngpu: if i % 3 == 0 { 0 } else { 8 }, gerr: false }).collect();
        for w in (60..=260).step_by(7) {
            for h in [24, 30, 40, 50] {
                let tight = plan(&shapes, w, h, ViewMode::Auto, true);
                let spaced = plan_spaced(&shapes, w, h, ViewMode::Auto, true);
                assert_eq!(
                    (spaced.level, spaced.grid_cols, spaced.gpu_cols),
                    (tight.level, tight.grid_cols, tight.gpu_cols)
                );
                check(&spaced, shapes.len(), w, h);
            }
        }
        // where there is room, the cards are spaced
        let p = plan_spaced(&shapes, 200, 50, ViewMode::Auto, true);
        assert!(p.places.windows(2).any(|ab| ab[0].y == ab[1].y && ab[1].x == ab[0].x + ab[0].w + 1), "{p:?}");
    }

    #[test]
    fn forced_views_scroll_instead_of_changing_level() {
        let shapes = vec![Shape { ngpu: 8, gerr: false }; 40];
        let p = plan(&shapes, 120, 30, ViewMode::Cards, true);
        assert_eq!(p.level, Level::Cards);
        assert!(!p.fits && p.total_h > 30);
        check(&p, 40, 120, 30);
    }

    #[test]
    fn rows_are_column_major() {
        let shapes = [Shape::default(); 10];
        let p = rows(10, 80, 6, false).unwrap();
        assert_eq!((p.grid_cols, p.rows_per_col), (2, 5));
        assert_eq!(p.places[5].y, 1);
        assert!(p.places[5].x > 0);
        check(&p, shapes.len(), 80, 6);
    }
}
