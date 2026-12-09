//! Drawing primitives on a ratatui `Buffer`.  All coordinates are `i32` and every
//! write is clipped to the buffer, so layout math can never underflow or panic.

use crate::ui::theme::{Meter, ROW_LEVELS, Rgb, Theme};
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthChar;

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
        let (g, st) = history_level(th, *v as f64 / 100.0, m);
        cell(buf, x + pad + i as i32, y, g, st);
    }
}

/// Multi-row area graph with a vertical colour ramp.
#[allow(clippy::too_many_arguments)]
pub fn graph(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, vals: &VecDeque<f32>, m: &Meter) {
    if w <= 0 || h <= 0 {
        return;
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
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for i in 0..pad {
        cell(buf, x + i, y, th.g.spark[1], th.fg(th.p.track));
    }
    for (i, v) in vals[vals.len() - n..].iter().enumerate() {
        let (g, st) = history_level(th, *v as f64 / 100.0, m);
        cell(buf, x + pad + i as i32, y, g, st);
    }
}

/// `level` for a history sample: faded per the look, so history never
/// outshines the current gauges.
fn history_level(th: &Theme, frac: f64, m: &Meter) -> (&'static str, Style) {
    let (g, st) = level(th, frac, m);
    if th.fade <= 0.0 || g == th.g.spark[1] && st == th.fg(th.p.border) {
        return (g, st);
    }
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    (g, th.fg(th.faded(m.at(f))))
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
            let (lo, hi) = prev.map_or((py, py), |p| (p.min(py), p.max(py)));
            for yy in lo..=hi {
                let c = (yy / 4) * cw + px / 2;
                bits[c] |= BIT[yy % 4][px % 2];
                owner[c] = si;
            }
            prev = Some(py);
        }
    }
    // faint axis along the bottom, then the curves
    for cx in 0..cw {
        cell(buf, x + cx as i32, y + h - 1, "\u{28C0}", th.fg(th.p.track));
    }
    let mut tmp = [0u8; 4];
    for (c, &b) in bits.iter().enumerate() {
        if b != 0 {
            let glyph = char::from_u32(0x2800 + b as u32).unwrap_or(' ');
            let (cx, cy) = ((c % cw) as i32, (c / cw) as i32);
            cell(buf, x + cx, y + cy, glyph.encode_utf8(&mut tmp), th.fg(series[owner[c]].1));
        }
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
    fn braille_chart_draws_dots() {
        use crate::ui::theme::{ColorMode, Theme};
        use ratatui::layout::Rect;
        let th = Theme::new(ColorMode::True, false);
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        let flat_top: VecDeque<f32> = vec![100.0; 8].into();
        line_chart(&mut buf, &th, 0, 0, 4, 2, &[(&flat_top, (255, 0, 0))], 100.0);
        // 100% → the top dot row of the top cell row: dots 1 and 4 (0x01 | 0x08)
        assert_eq!(buf[(0, 0)].symbol(), "\u{2809}");
        assert_eq!(buf[(3, 0)].symbol(), "\u{2809}");
    }
}
