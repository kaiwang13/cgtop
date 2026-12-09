//! Tiles for large fleets.  Two-line tile:
//! ```text
//! ● gpu01      7%     status, name, CPU %
//! ▆▆▆▆▆▆▆▆    41%     per-GPU utilisation strip, MEM %
//! ```
//! Micro tile (one line): status, name, per-GPU strip (or CPU % without GPUs).

use super::card::Ctx;
use super::draw::{cell, level, text, value_right};
use crate::data::model::{HostState, Status};
use crate::util::{fmt_pct, truncate, truncate_middle};
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

fn name_style(cx: &Ctx, selected: bool) -> Style {
    let th = cx.th;
    if selected { cx.th.bold(th.p.accent).add_modifier(Modifier::REVERSED) } else { cx.th.bold(th.p.text) }
}

/// Per-GPU utilisation strip in at most `max` cells; when GPUs outnumber the
/// cells, each cell averages a group (and shows ✗ if any GPU in it failed).
fn strip(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, max: i32) -> i32 {
    let th = cx.th;
    let gpus = &h.frame.gpus;
    if gpus.is_empty() || max <= 0 {
        return 0;
    }
    let k = gpus.len().div_ceil(max as usize);
    let mut n = 0;
    for group in gpus.chunks(k) {
        if group.iter().any(|g| g.err.is_some()) {
            cell(buf, x + n, y, cx.th.g.cross, cx.th.bold(th.p.err));
        } else {
            let u = group.iter().map(|g| g.util.unwrap_or(0.0)).sum::<f64>() / group.len() as f64;
            let (gl, gs) = level(cx.th, u / 100.0, &cx.th.heat);
            cell(buf, x + n, y, gl, gs);
        }
        n += 1;
    }
    n
}

/// Cells the strip needs for `ng` GPUs when at most `max` are available.
fn strip_cells(ng: usize, max: i32) -> i32 {
    if ng == 0 || max <= 0 { 0 } else { ng.div_ceil(ng.div_ceil(max as usize)) as i32 }
}

pub fn tile(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, selected: bool) {
    let th = cx.th;
    let w = w - 1; // keep one blank column between tiles
    let st = h.status(cx.now, cx.s.stale_after());
    text(buf, x, y, th.status_icon(st), th.bold(th.status_rgb(st)), 1);
    let live = h.seen && st.is_live();
    let name_w = if live { w - 7 } else { w - 2 };
    text(
        buf,
        x + 2,
        y,
        &truncate_middle(&h.titles().0, name_w.max(1) as usize, th.g.ellipsis),
        name_style(cx, selected),
        name_w,
    );
    if !live {
        let (msg, sty) = match st {
            Status::Connecting(_) => (format!("connecting{}", th.g.ellipsis), th.fg(th.p.accent)),
            _ => (format!("{} {}", th.g.cross, if h.error.is_empty() { "offline" } else { &h.error }), th.fg(th.p.err)),
        };
        text(buf, x, y + 1, &truncate(&msg, w.max(0) as usize, th.g.ellipsis), sty, w);
        return;
    }
    let f = &h.frame;
    let cpu = f.cpu.map(|c| c / 100.0);
    let (cs, cu) = cpu.map(|c| (th.value(c, &th.heat), th.unit(c, &th.heat))).unwrap_or_default();
    value_right(buf, th, x + w, y, &fmt_pct(cpu), cs, cu);
    let mem = f.mem_frac();
    let mem_s = fmt_pct(mem);
    let (ms, mu) = mem.map(|m| (th.value(m, &th.cool), th.unit(m, &th.cool))).unwrap_or_default();
    value_right(buf, th, x + w, y + 1, &mem_s, ms, mu);
    if f.gpus.is_empty() {
        text(buf, x, y + 1, "no GPU", th.fg(th.p.faint), w - 5);
    } else {
        let n = strip(buf, cx, h, x, y + 1, w - 5);
        let idle = h.idle_gpus(cx.s);
        if idle > 0 && n + 3 <= w - 5 {
            text(buf, x + n + 1, y + 1, &format!("{idle}"), th.bold(th.p.ok), 2);
        }
    }
}

pub fn micro(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, selected: bool) {
    let th = cx.th;
    let w = w - 1;
    let st = h.status(cx.now, cx.s.stale_after());
    text(buf, x, y, th.status_icon(st), th.bold(th.status_rgb(st)), 1);
    let live = h.seen && st.is_live();
    let ng = if live { h.frame.gpus.len() } else { 0 };
    // the name keeps at least 5 cells; the GPU strip is downsampled to fit the rest
    let tail = if !live {
        0
    } else if ng > 0 {
        strip_cells(ng, w - 2 - 1 - 5)
    } else {
        4
    };
    let name_w = (w - 2 - if tail > 0 { tail + 1 } else { 0 }).max(1);
    text(
        buf,
        x + 1,
        y,
        &truncate_middle(&h.titles().0, name_w as usize, th.g.ellipsis),
        name_style(cx, selected),
        name_w,
    );
    if !live {
        return;
    }
    if ng > 0 && tail > 0 {
        strip(buf, cx, h, x + w - tail, y, tail);
    } else {
        let cpu = h.frame.cpu.map(|c| c / 100.0);
        let (cs, cu) = cpu.map(|c| (th.value(c, &th.heat), th.unit(c, &th.heat))).unwrap_or_default();
        value_right(buf, th, x + w, y, &fmt_pct(cpu), cs, cu);
    }
}
