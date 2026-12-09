//! Drawing primitives on a ratatui `Buffer`.  All coordinates are `i32` and every
//! write is clipped to the buffer, so layout math can never underflow or panic.

use crate::theme::{Gradient, ROW_LEVELS, Theme, pal};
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

/// Meter of 3/4-height blocks (rows stay visually separate).  Colour follows the
/// position (calm start, hot end); the last cell is blended for sub-cell precision.
pub fn bar(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, frac: Option<f64>, grad: &Gradient) {
    if w <= 0 {
        return;
    }
    let f = frac.filter(|f| f.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0) * w as f64;
    let (full, part) = if th.blend { (f.floor() as i32, f - f.floor()) } else { (f.round() as i32, 0.0) };
    let last = (w - 1).max(1) as f64;
    let track = th.fg(pal::TRACK);
    for i in 0..w {
        let pos = grad.at(i as f64 / last);
        if i < full {
            cell(buf, x + i, y, th.g.bar, th.fg(pos));
        } else if i == full && part >= 0.12 {
            let mix = |a: u8, t: u8| (t as f64 + (a as f64 - t as f64) * part) as u8;
            let c = (mix(pos.0, pal::TRACK.0), mix(pos.1, pal::TRACK.1), mix(pos.2, pal::TRACK.2));
            cell(buf, x + i, y, th.g.bar, th.fg(c));
        } else {
            cell(buf, x + i, y, th.bar_empty, track);
        }
    }
}

/// Glyph + style for a single-row level indicator (sparklines, per-GPU strips).
pub fn level(th: &Theme, frac: f64, grad: &Gradient) -> (&'static str, Style) {
    let f = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    let lvl = (f * ROW_LEVELS).round() as usize;
    if lvl == 0 { (th.g.spark[1], th.fg(pal::BORDER)) } else { (th.g.spark[lvl], th.fg(grad.at(f))) }
}

/// Newest sample on the right.
pub fn spark(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, vals: &VecDeque<f32>, grad: &Gradient) {
    if w <= 0 {
        return;
    }
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
        let (g, st) = level(th, *v as f64 / 100.0, grad);
        cell(buf, x + pad + i as i32, y, g, st);
    }
}

/// Multi-row area graph with a vertical colour ramp.
#[allow(clippy::too_many_arguments)]
pub fn graph(buf: &mut Buffer, th: &Theme, x: i32, y: i32, w: i32, h: i32, vals: &VecDeque<f32>, grad: &Gradient) {
    if w <= 0 || h <= 0 {
        return;
    }
    fill(buf, x, y + h - 1, w, 1, th.g.spark[1], th.fg(pal::BORDER));
    let n = vals.len().min(w as usize);
    let pad = w - n as i32;
    for (i, v) in vals.iter().skip(vals.len() - n).enumerate() {
        let mut eighths = ((*v as f64 / 100.0).clamp(0.0, 1.0) * h as f64 * 8.0).round() as i32;
        let mut r = 0;
        while eighths > 0 && r < h {
            let g = th.g.spark[eighths.min(8) as usize];
            cell(buf, x + pad + i as i32, y + h - 1 - r, g, th.fg(grad.at((r as f64 + 0.5) / h as f64)));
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
