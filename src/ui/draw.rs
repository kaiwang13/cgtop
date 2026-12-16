//! Drawing primitives on a ratatui `Buffer`.  All coordinates are `i32` and every
//! write is clipped to the buffer, so layout math can never underflow or panic.

use crate::ui::theme::{History, Meter, ROW_LEVELS, Rgb, Theme};
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

/// Blends between two colours (a gauge's partial cell, a sparkline's fade with
/// age) come in this many steps, so a long session draws from a fixed set of
/// colours.  Terminals that cache every glyph and colour pair they render — the
/// WebGL renderer of VS Code and Cursor — would otherwise keep growing that
/// cache all day, and get slower with it.
const FADE_STEPS: f64 = 8.0;

pub fn cell(buf: &mut Buffer, x: i32, y: i32, sym: &str, st: Style) {
    let a = buf.area;
    if x < a.x as i32 || y < a.y as i32 || x >= a.right() as i32 || y >= a.bottom() as i32 {
        return;
    }
    let c = &mut buf[(x as u16, y as u16)];
    c.set_symbol(sym);
    c.fg = st.fg.unwrap_or(Color::Reset);
    c.bg = st.bg.unwrap_or(Color::Reset);
    c.modifier = st.add_modifier;
}

/// `"62%"` → (`"62"`, `"%"`), `"69.1/79.6G"` → (`"69.1"`, `"/79.6G"`), `"13G"` →
/// (`"13"`, `"G"`); text without digits stays whole.
pub fn split_unit(s: &str) -> (&str, &str) {
    let digits_end = |t: &str| t.rfind(|c: char| c.is_ascii_digit()).map(|i| i + 1);
    match s.find('/') {
        Some(i) if digits_end(&s[..i]).is_some() => s.split_at(i),
        _ => s.split_at(digits_end(s).unwrap_or(s.len())),
    }
}

/// A number with its unit; the unit in `unit` style where the look mutes units.
#[allow(clippy::too_many_arguments)]
pub fn value(buf: &mut Buffer, th: &Theme, x: i32, y: i32, s: &str, st: Style, unit: Style, maxw: i32) -> i32 {
    if !th.dims_units() {
        return text(buf, x, y, s, st, maxw);
    }
    let (num, rest) = split_unit(s);
    let nx = text(buf, x, y, num, st, maxw);
    text(buf, nx, y, rest, unit, maxw - (nx - x))
}

/// `value`, right-aligned to end just before `right`.
pub fn value_right(buf: &mut Buffer, th: &Theme, right: i32, y: i32, s: &str, st: Style, unit: Style) -> i32 {
    let w = crate::util::width(s) as i32;
    value(buf, th, right - w, y, s, st, unit, w);
    right - w
}

/// Slim vertical scrollbar, `h` cells tall: `shown` of `total` rows from `offset`.
#[allow(clippy::too_many_arguments)]
pub fn scrollbar(buf: &mut Buffer, th: &Theme, x: i32, y: i32, h: i32, offset: usize, shown: usize, total: usize) {
    if h <= 0 || total <= shown {
        return;
    }
    let thumb = (h as usize * shown).div_ceil(total).clamp(1, h as usize) as i32;
    let room = (h - thumb) as f64;
    let top = (offset.min(total - shown) as f64 / (total - shown) as f64 * room).round() as i32;
    let (rail, grip) = if th.ascii { ("|", "#") } else { ("│", "┃") };
    for i in 0..h {
        let on = (top..top + thumb).contains(&i);
        cell(buf, x, y + i, if on { grip } else { rail }, th.fg(if on { th.p.muted } else { th.p.track }));
    }
}

/// Write `s` at (x, y), at most `maxw` cells; returns the x after the text.
pub fn text(buf: &mut Buffer, x: i32, y: i32, s: &str, st: Style, maxw: i32) -> i32 {
    let a = buf.area;
    if y < a.y as i32 || y >= a.bottom() as i32 || maxw <= 0 {
        return x;
    }
    let limit = x.saturating_add(maxw).min(a.right() as i32);
    let mut cx = x;
    let mut tmp = [0u8; 4];
    for ch in s.chars() {
        let w = ch.width().unwrap_or(0) as i32;
        if w == 0 {
            continue;
        }
        if cx + w > limit {
            break;
        }
        cell(buf, cx, y, ch.encode_utf8(&mut tmp), st);
        if w == 2 {
            cell(buf, cx + 1, y, " ", st); // covered by the wide glyph; ratatui skips it
        }
        cx += w;
    }
    cx
}

/// Right-align `s` so that it ends just before `right`.
pub fn text_right(buf: &mut Buffer, right: i32, y: i32, s: &str, st: Style) -> i32 {
    let w = crate::util::width(s) as i32;
    text(buf, right - w, y, s, st, w);
    right - w
}

pub fn fill(buf: &mut Buffer, x: i32, y: i32, w: i32, h: i32, sym: &str, st: Style) {
    for yy in y..y + h {
        for xx in x..x + w {
            cell(buf, xx, yy, sym, st);
        }
    }
}

/// Rounded box outline.
pub fn frame(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, st: Style) {
    if w < 2 || h < 2 {
        return;
    }
    let b = &th.g.boxc;
    cell(buf, x, y, b[0], st);
    cell(buf, x + w - 1, y, b[1], st);
    cell(buf, x, y + h - 1, b[2], st);
    cell(buf, x + w - 1, y + h - 1, b[3], st);
    for xx in x + 1..x + w - 1 {
        cell(buf, xx, y, b[4], st);
        cell(buf, xx, y + h - 1, b[4], st);
    }
    for yy in y + 1..y + h - 1 {
        cell(buf, x, yy, b[5], st);
        cell(buf, x + w - 1, yy, b[5], st);
    }
}

/// Gauge of `th.bar` cells on a track of the same glyph.  Its meter colours it
/// along its length (classic) or in one colour for the value; the last cell is
/// blended for sub-cell precision.
pub fn bar(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, frac: Option<f64>, m: &Meter) {
    if w <= 0 {
        return;
    }
    let v = frac.filter(|f| f.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0);
    let f = v * w as f64;
    let (full, part) = if th.blend { (f.floor() as i32, f - f.floor()) } else { (f.round() as i32, 0.0) };
    let track = th.fg(th.p.track);
    for i in 0..w {
        let pos = m.cell(i, w, v);
        if i < full {
            cell(buf, x + i, y, &th.bar, th.fg(pos));
        } else if i == full && part >= 0.12 {
            // in eighths, like the glyphs: a fixed set of colours (see `FADE_STEPS`)
            let part = (part * FADE_STEPS).round() / FADE_STEPS;
            let mix = |a: u8, t: u8| (t as f64 + (a as f64 - t as f64) * part) as u8;
            let c = (mix(pos.0, th.p.track.0), mix(pos.1, th.p.track.1), mix(pos.2, th.p.track.2));
            cell(buf, x + i, y, &th.bar, th.fg(c));
        } else {
            cell(buf, x + i, y, &th.bar_empty, track);
        }
    }
}

/// Glyph + style for a single-row level indicator (sparklines, per-GPU strips).
pub fn level(th: &Theme, frac: f64, m: &Meter) -> (&'static str, Style) {
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    let lvl = (f * ROW_LEVELS).round() as usize;
    if lvl == 0 { (th.g.spark[1], th.fg(th.p.border)) } else { (th.g.spark[lvl], th.fg(m.at(f))) }
}

/// Newest sample on the right.
pub fn spark(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, vals: &VecDeque<f32>, m: &Meter) {
    if w <= 0 {
        return;
    }
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
        let (g, st) = history_level(th, *v as f64 / 100.0, m, 0.0);
        cell(buf, x + pad + i as i32, y, g, st);
    }
}

/// Braille dot bits of one cell, per dot column (left, right), bottom row first.
const DOTS: [[u8; 4]; 2] = [[0x40, 0x04, 0x02, 0x01], [0x80, 0x20, 0x10, 0x08]];

fn braille(bits: u8) -> char {
    char::from_u32(0x2800 + bits as u32).unwrap_or(' ')
}

/// Multi-row area graph with a vertical colour ramp.
#[allow(clippy::too_many_arguments)]
pub fn graph(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, vals: &VecDeque<f32>, m: &Meter) {
    if w <= 0 || h <= 0 {
        return;
    }
    match th.history {
        History::Dots => return area_dots(buf, th, x, y, w, h, vals, m),
        History::Solid => return area_solid(buf, th, x, y, w, h, vals, m),
        History::Blocks => {}
    }
    fill(buf, x, y + h - 1, w, 1, th.g.spark[1], th.fg(th.p.border));
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
        let mut eighths = ((*v as f64 / 100.0).clamp(0.0, 1.0) * h as f64 * 8.0).round() as i32;
        let mut r = 0;
        while eighths > 0 && r < h {
            let g = th.g.spark[eighths.min(8) as usize];
            cell(buf, x + pad + i as i32, y + h - 1 - r, g, th.fg(m.at((r as f64 + 0.5) / h as f64)));
            eighths -= 8;
            r += 1;
        }
    }
}

/// Area chart of eighth blocks, one sample per column: a crisp top edge in the
/// full colour over a fill that fades towards the baseline.
#[allow(clippy::too_many_arguments)]
fn area_solid(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, vals: &VecDeque<f32>, m: &Meter) {
    fill(buf, x, y + h - 1, w, 1, th.g.spark[1], th.fg(th.p.track));
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
        let mut eighths = ((*v as f64 / 100.0).clamp(0.0, 1.0) * h as f64 * 8.0).round() as i32;
        let mut r = 0;
        while eighths > 0 && r < h {
            let level = (r as f64 + 0.5) / h as f64;
            let surface = eighths <= 8 || r == h - 1;
            let rgb = if surface { m.at(level) } else { th.toward_track(m.at(level), 0.6 * (1.0 - level)) };
            cell(buf, x + pad + i as i32, y + h - 1 - r, th.g.spark[eighths.min(8) as usize], th.fg(rgb));
            eighths -= 8;
            r += 1;
        }
    }
}

/// Area chart in braille dots (two samples per cell, four dot rows per cell),
/// coloured by height and fading towards the baseline; newest at the right.
#[allow(clippy::too_many_arguments)]
fn area_dots(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, vals: &VecDeque<f32>, m: &Meter) {
    let (cw, ch) = (w as usize, h as usize);
    let (dw, dh) = (cw * 2, ch * 4);
    let n = vals.len().min(dw);
    let skip = dw - n;
    // filled dot rows of each dot column, counted from the bottom
    let fill: Vec<usize> = (0..dw)
        .map(|d| match d.checked_sub(skip).map(|i| vals[vals.len() - n + i]) {
            Some(v) if v.is_finite() => ((v / 100.0).clamp(0.0, 1.0) * dh as f32).round() as usize,
            _ => 0,
        })
        .collect();
    let mut tmp = [0u8; 4];
    for cy in 0..ch {
        let below = (ch - 1 - cy) * 4; // dot rows under this cell row
        let level = (below as f64 + 2.0) / dh as f64; // height of the row's middle, 0‥1
        let rgb = th.toward_track(m.at(level), 0.6 * (1.0 - level));
        for cx in 0..cw {
            let mut bits = 0u8;
            for (half, column) in DOTS.iter().enumerate() {
                let f = fill[2 * cx + half];
                for (r, dot) in column.iter().enumerate() {
                    if f > below + r {
                        bits |= dot;
                    }
                }
            }
            let (bits, st) = match bits {
                0 if cy == ch - 1 => (DOTS[0][0] | DOTS[1][0], th.fg(th.p.track)), // baseline
                0 => continue,
                b => (b, th.fg(rgb)),
            };
            cell(buf, x + cx as i32, y + cy as i32, braille(bits).encode_utf8(&mut tmp), st);
        }
    }
}

/// One cell per core (cores averaged when they do not fit).
pub fn cores(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, cores: &[f64]) {
    if cores.is_empty() || w <= 0 {
        return;
    }
    let k = cores.len().div_ceil(w as usize);
    for (i, chunk) in cores.chunks(k).enumerate().take(w as usize) {
        let v = chunk.iter().sum::<f64>() / chunk.len() as f64;
        let (g, st) = level(th, v / 100.0, &th.heat);
        cell(buf, x + i as i32, y, g, st);
    }
}

/// Means of consecutive `k`-sample blocks, newest last, at most `cells` of them.
/// Blocks are aligned to the absolute sample count `total`, so a sparkline does
/// not jitter as new samples arrive.
pub fn buckets(vals: &VecDeque<f32>, total: u64, k: usize, cells: usize) -> Vec<f32> {
    let n = vals.len() as u64;
    if n == 0 || k == 0 || cells == 0 || total < n {
        return Vec::new();
    }
    let k = k as u64;
    let (first, last) = (total - n, total - 1);
    let mut out = Vec::with_capacity(cells);
    let mut b = last / k;
    loop {
        let (lo, hi) = ((b * k).max(first), (b * k + k - 1).min(last));
        let (sum, cnt) = (lo..=hi).fold((0.0f32, 0u32), |(s, c), a| (s + vals[(a - first) as usize], c + 1));
        out.push(sum / cnt.max(1) as f32);
        if out.len() == cells || b * k <= first || b == 0 {
            break;
        }
        b -= 1;
    }
    out.reverse();
    out
}

/// Sparkline of precomputed values (newest last), right-aligned in `w` cells; the
/// part without history yet shows a faint baseline.
pub fn spark_vals(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, vals: &[f32], m: &Meter) {
    if w <= 0 {
        return;
    }
    if th.history == History::Dots {
        return spark_dots(buf, th, x, y, w, vals, m);
    }
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for i in 0..pad {
        cell(buf, x + i, y, th.g.spark[1], th.fg(th.p.track));
    }
    for (i, v) in vals[vals.len() - n..].iter().enumerate() {
        let age = if n > 1 { 1.0 - i as f64 / (n - 1) as f64 } else { 0.0 }; // 1 = oldest
        let age = (age * FADE_STEPS).round() / FADE_STEPS;
        let (g, st) = history_level(th, *v as f64 / 100.0, m, age);
        cell(buf, x + pad + i as i32, y, g, st);
    }
}

/// Sparkline in braille: two samples per cell (pass `2 * w` values), filled
/// from the bottom in four steps; finer and lighter than blocks.
fn spark_dots(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, vals: &[f32], m: &Meter) {
    let dw = 2 * w as usize;
    let n = vals.len().min(dw);
    let skip = dw - n;
    let tail = &vals[vals.len() - n..];
    let mut tmp = [0u8; 4];
    for c in 0..w as usize {
        let (mut bits, mut peak) = (0u8, None::<f32>);
        for (half, column) in DOTS.iter().enumerate() {
            let Some(&v) = (2 * c + half).checked_sub(skip).and_then(|i| tail.get(i)) else { continue };
            let lvl = if v.is_finite() { (v / 25.0).round().clamp(0.0, 4.0) as usize } else { 0 };
            for dot in &column[..lvl] {
                bits |= dot;
            }
            peak = Some(peak.map_or(v, |p| p.max(v)));
        }
        let st = match peak {
            None => th.fg(th.p.track), // no history yet
            Some(_) if bits == 0 => th.fg(th.p.border),
            Some(p) => th.fg(th.faded(m.at(p as f64 / 100.0))),
        };
        let bits = if bits == 0 { DOTS[0][0] | DOTS[1][0] } else { bits }; // baseline
        cell(buf, x + c as i32, y, braille(bits).encode_utf8(&mut tmp), st);
    }
}

/// `level` for a history sample: faded per the look, so history never
/// outshines the current gauges; with solid history, older samples (`age` 1)
/// fade more than the newest (`age` 0), so the sparkline reads from "now".
fn history_level(th: &Theme, frac: f64, m: &Meter, age: f64) -> (&'static str, Style) {
    let (g, st) = level(th, frac, m);
    if th.fade <= 0.0 || g == th.g.spark[1] && st == th.fg(th.p.border) {
        return (g, st);
    }
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    let fade =
        if th.history == History::Solid { (th.fade + 0.25 * (2.0 * age - 1.0)).clamp(0.0, 0.9) } else { th.fade };
    (g, th.fg(th.toward_track(m.at(f), fade)))
}

/// nvtop-style line chart: one curve per series (newest sample at the right edge),
/// braille dots — 2 samples per cell, 4 dot rows per cell — with `vmax` at the top.
/// Where curves cross, the later series is drawn on top.
#[allow(clippy::too_many_arguments)]
pub fn line_chart(
    buf: &mut Buffer,
    th: &Theme,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    series: &[(&VecDeque<f32>, Rgb)],
    vmax: f32,
) {
    if w <= 0 || h <= 0 {
        return;
    }
    if th.history == History::Solid {
        return curves(buf, th, x, y, w, h, series, vmax);
    }
    let (cw, ch) = (w as usize, h as usize);
    let norm = |v: f32| if v.is_finite() { (v / vmax).clamp(0.0, 1.0) } else { 0.0 };
    if th.ascii {
        for (vals, rgb) in series {
            let n = vals.len().min(cw);
            for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
                let row = (ch - 1) - (norm(*v) * (ch - 1) as f32).round() as usize;
                cell(buf, x + (cw - n + i) as i32, y + row as i32, "*", th.fg(*rgb));
            }
        }
        return;
    }
    const BIT: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
    let (dw, dh) = (cw * 2, ch * 4);
    let mut bits = vec![0u8; cw * ch];
    let mut owner = vec![0usize; cw * ch];
    for (si, (vals, _)) in series.iter().enumerate() {
        let n = vals.len().min(dw);
        let mut prev: Option<usize> = None;
        for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
            let py = dh - 1 - (norm(*v) * (dh - 1) as f32).round() as usize;
            let px = dw - n + i;
            let mut dot = |xx: usize, lo: usize, hi: usize| {
                for yy in lo..=hi {
                    let c = (yy / 4) * cw + xx / 2;
                    bits[c] |= BIT[yy % 4][xx % 2];
                    owner[c] = si;
                }
            };
            match prev {
                // smooth: half of the step in the previous dot column, half in this one
                Some(p) if th.history == History::Dots && i > 0 && p != py => {
                    let mid = (p + py) / 2;
                    dot(px - 1, p.min(mid), p.max(mid));
                    dot(px, mid.min(py), mid.max(py));
                }
                Some(p) => dot(px, p.min(py), p.max(py)),
                None => dot(px, py, py),
            }
            prev = Some(py);
        }
    }
    // faint axis along the bottom (and a dotted 50 % guide), then the curves
    for cx in 0..cw {
        cell(buf, x + cx as i32, y + h - 1, "\u{28C0}", th.fg(th.p.track));
    }
    let mut tmp = [0u8; 4];
    if th.history == History::Dots && ch >= 3 {
        let gy = dh - 1 - ((dh - 1) as f32 * 0.5).round() as usize;
        let guide = braille(BIT[gy % 4][0] | BIT[gy % 4][1]);
        for cx in 0..cw {
            if bits[(gy / 4) * cw + cx] == 0 {
                cell(buf, x + cx as i32, y + (gy / 4) as i32, guide.encode_utf8(&mut tmp), th.fg(th.p.track));
            }
        }
    }
    for (c, &b) in bits.iter().enumerate() {
        if b != 0 {
            let glyph = char::from_u32(0x2800 + b as u32).unwrap_or(' ');
            let (cx, cy) = ((c % cw) as i32, (c / cw) as i32);
            cell(buf, x + cx, y + cy, glyph.encode_utf8(&mut tmp), th.fg(series[owner[c]].1));
        }
    }
}

/// Box-drawing glyph for a cell whose lines leave by `arms` (up 1, down 2,
/// left 4, right 8): rounded corners, straight junctions where three or four meet.
fn box_glyph(arms: u8) -> &'static str {
    match arms {
        3 => "│",
        12 => "─",
        10 => "╭",
        6 => "╮",
        9 => "╰",
        5 => "╯",
        11 => "├",
        7 => "┤",
        14 => "┬",
        13 => "┴",
        15 => "┼",
        1 | 2 => "│",
        _ => "─",
    }
}

/// Line chart of thin box-drawing curves (`─╭╮╰╯│`), one sample per column and
/// one level per row, in each series' colour over a faint baseline.  Every
/// line adds its directions to the cells it passes, and a cell shared by
/// several lines draws the junction of all of them (`┬ ┴ ├ ┤ ┼`): no line is
/// ever cut where another crosses it.  A shared cell takes the later colour.
/// Lines change row with a little hysteresis, so jitter does not draw combs.
#[allow(clippy::too_many_arguments)]
fn curves(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, series: &[(&VecDeque<f32>, Rgb)], vmax: f32) {
    const U: u8 = 1;
    const D: u8 = 2;
    const L: u8 = 4;
    const R: u8 = 8;
    let (cw, ch) = (w as usize, h as usize);
    let norm = |v: f32| if v.is_finite() { (v / vmax).clamp(0.0, 1.0) } else { 0.0 };
    for cx in 0..w {
        cell(buf, x + cx, y + h - 1, "─", th.fg(th.p.track));
    }
    let mut arms = vec![0u8; cw * ch];
    let mut owner = vec![0usize; cw * ch];
    for (si, (vals, _)) in series.iter().enumerate() {
        let n = vals.len().min(cw);
        let mut prev: Option<usize> = None;
        for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
            let c = cw - n + i;
            // row from the bottom; a line changes row only when the value really
            // moved (¾ of a row), so noise at a row boundary does not flicker
            let exact = norm(*v) * (ch - 1) as f32;
            let r = match prev {
                Some(p) if (exact - p as f32).abs() < 0.75 => p,
                _ => exact.round() as usize,
            };
            let mut add = |rr: usize, m: u8| {
                let k = (ch - 1 - rr) * cw + c;
                arms[k] |= m;
                owner[k] = si;
            };
            match prev {
                Some(p) if p < r => {
                    add(p, L | U);
                    (p + 1..r).for_each(|rr| add(rr, U | D));
                    add(r, D | R);
                }
                Some(p) if p > r => {
                    add(p, L | D);
                    (r + 1..p).for_each(|rr| add(rr, U | D));
                    add(r, U | R);
                }
                _ => add(r, L | R),
            }
            prev = Some(r);
        }
    }
    for (k, &m) in arms.iter().enumerate().filter(|(_, m)| **m != 0) {
        let (cx, cy) = ((k % cw) as i32, (k / cw) as i32);
        cell(buf, x + cx, y + cy, box_glyph(m), th.fg(series[owner[k]].1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_are_aligned_means() {
        let v: VecDeque<f32> = (0..10).map(|i| i as f32).collect(); // samples 0..9
        assert_eq!(buckets(&v, 10, 1, 3), vec![7.0, 8.0, 9.0]);
        // k=4, total=10: blocks [8,9] (partial, newest), [4..7], [0..3]
        assert_eq!(buckets(&v, 10, 4, 5), vec![1.5, 5.5, 8.5]);
        // only the last 6 samples kept (absolute 4..9)
        let tail: VecDeque<f32> = (4..10).map(|i| i as f32).collect();
        assert_eq!(buckets(&tail, 10, 4, 5), vec![5.5, 8.5]);
        assert!(buckets(&VecDeque::new(), 0, 2, 4).is_empty());
    }

    #[test]
    fn curves_are_continuous_lines() {
        use crate::ui::theme::{ColorMode, Theme};
        use ratatui::layout::Rect;
        let th = Theme::new(ColorMode::True, false);
        assert_eq!(th.history, History::Solid);
        let col = |buf: &Buffer, x: u16, h: u16| (0..h).map(|y| buf[(x, y)].symbol().to_string()).collect::<String>();
        // 0 % for two samples, then 100 %: a flat line, a rise, a flat line
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 5));
        let step: VecDeque<f32> = vec![0.0, 0.0, 100.0, 100.0].into();
        line_chart(&mut buf, &th, 0, 0, 4, 5, &[(&step, (255, 0, 0))], 100.0);
        assert_eq!(col(&buf, 0, 5), "    ─", "0 %: on the baseline");
        assert_eq!(col(&buf, 2, 5), "╭│││╯", "the rise, corner to corner");
        assert_eq!(col(&buf, 3, 5), "─   ─", "100 %, over the faint baseline");
        assert_eq!(buf[(2, 0)].fg, Color::Rgb(255, 0, 0));
        // two lines crossing join at junctions instead of cutting each other
        let mut buf = Buffer::empty(Rect::new(0, 0, 2, 3));
        let up: VecDeque<f32> = vec![0.0, 100.0].into();
        let down: VecDeque<f32> = vec![100.0, 0.0].into();
        line_chart(&mut buf, &th, 0, 0, 2, 3, &[(&up, (255, 0, 0)), (&down, (0, 0, 255))], 100.0);
        assert_eq!(col(&buf, 1, 3), "┬│┴");
    }

    #[test]
    fn curves_ignore_jitter_but_follow_real_moves() {
        use crate::ui::theme::{ColorMode, Theme};
        use ratatui::layout::Rect;
        let th = Theme::new(ColorMode::True, false);
        // 9 rows: 12.5 % per row.  Jitter of ±7 % around 50 % (rows 3.5‥4.6, which
        // plain rounding would split over two rows) stays on one; a dip is drawn.
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 9));
        let v: VecDeque<f32> = vec![50.0, 58.0, 45.0, 57.0, 10.0, 52.0, 44.0, 57.0].into();
        line_chart(&mut buf, &th, 0, 0, 8, 9, &[(&v, (255, 0, 0))], 100.0);
        let row = |y: u16| (0..8).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>();
        assert_eq!(row(4), "────╮╭──", "steady around 50-60 %: one flat line, then the dip");
        assert_eq!(row(7), "    ╰╯  ", "the dip to 10 % reaches down");
    }

    #[test]
    fn curves_never_break() {
        use crate::ui::theme::{ColorMode, Theme};
        use ratatui::layout::Rect;
        // eight noisy series with dips, like busy GPUs: wherever a line leaves a
        // cell, the neighbouring cell has a line coming in
        let th = Theme::new(ColorMode::True, false);
        let (w, h) = (60u16, 9u16);
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f32 / (1u64 << 31) as f32
        };
        let series: Vec<VecDeque<f32>> = (0..8)
            .map(|g| (0..80).map(|t| if (t + 11 * g) % 45 < 3 { 40.0 } else { 55.0 + 45.0 * rnd() }).collect())
            .collect();
        let refs: Vec<(&VecDeque<f32>, Rgb)> = series.iter().map(|s| (s, (200, 200, 200))).collect();
        let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
        line_chart(&mut buf, &th, 0, 0, w as i32, h as i32, &refs, 100.0);
        let arms = |x: u16, y: u16| -> u8 {
            match buf[(x, y)].symbol() {
                "│" => 3,
                "─" => 12,
                "╭" => 10,
                "╮" => 6,
                "╰" => 9,
                "╯" => 5,
                "├" => 11,
                "┤" => 7,
                "┬" => 14,
                "┴" => 13,
                "┼" => 15,
                _ => 0,
            }
        };
        for y in 0..h {
            for x in 0..w {
                let a = arms(x, y);
                if a & 8 != 0 && x + 1 < w {
                    assert!(arms(x + 1, y) & 4 != 0, "line cut right of ({x},{y})");
                }
                if a & 4 != 0 && x > 0 {
                    assert!(arms(x - 1, y) & 8 != 0, "line cut left of ({x},{y})");
                }
                if a & 1 != 0 {
                    assert!(y > 0 && arms(x, y - 1) & 2 != 0, "line cut above ({x},{y})");
                }
                if a & 2 != 0 {
                    assert!(y + 1 < h && arms(x, y + 1) & 1 != 0, "line cut below ({x},{y})");
                }
            }
        }
    }

    #[test]
    fn braille_chart_draws_dots() {
        use crate::ui::theme::{ColorMode, Theme};
        use ratatui::layout::Rect;
        let th = Theme::with(ColorMode::True, false, crate::ui::theme::Look::classic());
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        let flat_top: VecDeque<f32> = vec![100.0; 8].into();
        line_chart(&mut buf, &th, 0, 0, 4, 2, &[(&flat_top, (255, 0, 0))], 100.0);
        // 100% → the top dot row of the top cell row: dots 1 and 4 (0x01 | 0x08)
        assert_eq!(buf[(0, 0)].symbol(), "\u{2809}");
        assert_eq!(buf[(3, 0)].symbol(), "\u{2809}");
    }
}
