//! Host cards: full (per-core strips, GPU rows with utilisation/VRAM history,
//! nvtop-style per-GPU charts — also the top of the detail view) and compact
//! (metrics line + GPU cell grid).

use super::draw::{bar, buckets, cell, cores, fill, frame, graph, line_chart, spark_vals, text, text_right, value};
use super::layout::{self, Shape};
use crate::data::config::Settings;
use crate::data::model::{HostState, Status};
use crate::data::protocol::GpuStat;
use crate::data::view;
use crate::ui::theme::{History, Meter, Rgb, Theme};
use crate::util::{fmt_pct, truncate, truncate_middle, width, wrap};
use ratatui::buffer::Buffer;
use ratatui::style::Style;
use std::collections::VecDeque;
use std::time::Instant;

pub struct Ctx<'a> {
    pub th: &'a Theme,
    pub s: &'a Settings,
    pub now: Instant,
}

pub fn shape(h: &HostState) -> Shape {
    Shape { ngpu: h.ngpu(), gerr: h.frame.gpu_error.is_some() }
}

/// GPU models of a host as text: `"8× H100 80GB HBM3"`, `"4× A100 + V100"`.
pub fn gpu_summary(names: &[String], th: &Theme) -> String {
    view::gpu_models(names)
        .iter()
        .map(|(n, k)| if *k > 1 { format!("{k}{} {n}", th.g.times) } else { n.clone() })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Right side of a card title; detailed views add machine facts.
pub fn right_text(h: &HostState, st: Status, detail: bool, th: &Theme) -> String {
    let state = view::status_text(h, st);
    if !(detail && st == Status::Up) {
        return state;
    }
    let mut parts = view::host_facts(h);
    parts.push(state);
    parts.retain(|p| !p.is_empty());
    parts.join(&format!("  {}  ", th.g.dot))
}

/// `╭─ ● name addr ─────────── right ─╮` (drawn over the top border).
#[allow(clippy::too_many_arguments)]
pub fn title(
    buf: &mut Buffer,
    cx: &Ctx,
    h: &HostState,
    st: Status,
    x: i32,
    y: i32,
    w: i32,
    right: &str,
    selected: bool,
) {
    let th = cx.th;
    let scol = th.status_rgb(st);
    let mut rtxt = if right.is_empty() { String::new() } else { format!(" {right} ") };
    let mut rstart = x + w - 2 - width(&rtxt) as i32;
    // tabs: the title sits on a filled tab with half-block ends (needs a background
    // colour); the selected card's tab is in the accent colour
    let tab = (th.tabs && th.panel().is_some()).then_some(if selected { th.p.accent } else { th.p.tab });
    let on = |st: Style| match tab {
        Some(bg) => st.bg(th.c(bg)),
        None => st,
    };
    let lead = selected && tab.is_some();
    let ink = |st: Style| if lead { th.bold(th.p.ink) } else { st };
    let mut tx = x + 2;
    if let Some(bg) = tab {
        tx = text(buf, tx, y, "▐", th.fg(bg), 1);
    }
    tx = text(buf, tx, y, " ", on(Style::new()), 1);
    tx = text(buf, tx, y, th.status_icon(st), on(ink(th.bold(scol))), 2);
    tx = text(buf, tx, y, " ", on(Style::new()), 1);
    if rstart - tx < 12 {
        rtxt.clear();
        rstart = x + w - 2;
    }
    let close = if tab.is_some() { 2 } else { 1 }; // trailing space (+ tab end)
    let (primary, secondary) = h.titles();
    let room = |tx: i32| (rstart - tx - close).max(0);
    let name = truncate_middle(&primary, room(tx) as usize, th.g.ellipsis);
    tx = text(buf, tx, y, &name, on(ink(th.bold(th.p.text))), room(tx));
    if !secondary.is_empty() && rstart - tx - 1 - close >= (width(&secondary) as i32).min(9) {
        tx = text(buf, tx, y, " ", on(Style::new()), 1);
        let addr = truncate(&secondary, room(tx) as usize, th.g.ellipsis);
        let addr_st = if lead { th.fg(th.p.ink) } else { th.fg(th.p.muted) };
        tx = text(buf, tx, y, &addr, on(addr_st), room(tx));
    }
    tx = text(buf, tx, y, " ", on(Style::new()), 1);
    if let Some(bg) = tab {
        text(buf, tx, y, "▌", th.fg(bg), 1);
    }
    if !rtxt.is_empty() {
        let st_style = if st == Status::Up { th.fg(th.p.muted) } else { th.fg(scol) };
        text(buf, rstart, y, &rtxt, st_style, w);
    }
}

fn border_style(th: &Theme, selected: bool) -> Style {
    match (selected, th.tabs) {
        (true, true) => th.fg(th.p.accent),
        (true, false) => th.bold(th.p.accent),
        (false, _) => th.fg(th.p.border),
    }
}

/// Column layout shared by every GPU row of a card, so the columns line up:
/// `idx │ util bar  87% util-history │ VRAM bar  used/total VRAM-history │ 49° 469W`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuCols {
    pub ub: i32,
    /// utilisation history cells (0 = none)
    pub us: i32,
    pub vb: i32,
    pub vw: i32,
    /// VRAM history cells (0 = none)
    pub vs: i32,
    pub temp: bool,
    /// power column width (0 = none)
    pub pw: i32,
    /// samples averaged per history value (≈ one minute across the sparkline)
    pub k: usize,
    /// history values per cell: 2 in braille, 1 with blocks
    pub per: usize,
}

impl GpuCols {
    pub fn new(w: i32, vw: i32, has_temp: bool, power_w: i32, interval: f64, per: usize) -> Self {
        let mut flex = w - (3 + 5 + 2 + 1 + vw); // idx, " 87%", gap, " used/total"
        let hist_min = 2 * (4 + 1 + 8); // two groups of bar ≥4 + space + history ≥8
        let reserve = if flex >= hist_min { hist_min } else { 8 };
        let temp = has_temp && flex - 5 >= reserve;
        if temp {
            flex -= 5;
        }
        let pw = if power_w > 0 && flex - power_w >= reserve { power_w } else { 0 };
        flex -= pw;
        let (mut ub, mut us, mut vb, mut vs) = (0, 0, 0, 0);
        if flex >= hist_min {
            // history gets ~60 %, bars ~40 % (bars capped: the history is the point)
            let split = |g: i32| {
                let s = ((g - 1) * 3 / 5).max(8);
                let b = g - 1 - s;
                if b > 24 { (24, g - 1 - 24) } else { (b, s) }
            };
            (ub, us) = split(flex / 2);
            (vb, vs) = split(flex - flex / 2);
        } else if flex >= 8 {
            ub = flex / 2;
            vb = flex - ub;
        }
        let per = per.max(1);
        let cells = us.max(vs).max(1) as f64 * per as f64;
        let k = ((60.0 / (cells * interval.max(0.01))).round() as usize).clamp(1, 6);
        GpuCols { ub, us, vb, vw, vs, temp, pw, k, per }
    }

    /// x offsets (relative to the row) where the two history columns start.
    pub fn history_x(&self) -> (i32, i32) {
        let u = 3 + self.ub + 5 + 1;
        let v = 3 + self.ub + 5 + if self.us > 0 { 1 + self.us } else { 0 } + 2 + self.vb + 1 + self.vw + 1;
        (u, v)
    }

    /// Time covered by the history columns.
    pub fn window(&self, interval: f64) -> u64 {
        (self.us.max(self.vs) as f64 * (self.per * self.k) as f64 * interval).round() as u64
    }
}

fn gpu_cols(h: &HostState, w: i32, th: &Theme, s: &Settings, detail: bool) -> GpuCols {
    let gpus = &h.frame.gpus;
    let vw = gpus.iter().map(|g| width(&view::vram_text(g)) as i32).max().unwrap_or(9).max(9);
    let has_temp = gpus.iter().any(|g| g.temp.is_some());
    let power_w = if detail && gpus.iter().any(|g| g.power_cap.is_some()) {
        10
    } else if gpus.iter().any(|g| g.power.is_some()) {
        6
    } else {
        0
    };
    GpuCols::new(w, vw, has_temp, power_w, s.interval, th.samples_per_cell())
}

/// Full card.  `detail` = top of the detail view (model/kernel, power caps, bigger charts).
#[allow(clippy::too_many_arguments)]
pub fn card(
    buf: &mut Buffer,
    cx: &Ctx,
    h: &HostState,
    x: i32,
    y: i32,
    w: i32,
    ht: i32,
    selected: bool,
    gc: usize,
    detail: bool,
) {
    let th = cx.th;
    let st = h.status(cx.now, cx.s.stale_after());
    let bst = border_style(th, selected);
    frame(buf, th, x, y, w, ht, bst);
    title(buf, cx, h, st, x, y, w, &right_text(h, st, detail, th), selected);
    let (ix, iw, top, bottom) = (x + 2, w - 4, y + 1, y + ht - 1);
    if iw < 12 || bottom <= top {
        return;
    }
    if !h.seen || matches!(st, Status::Down(_) | Status::Connecting(_)) {
        message(buf, cx, h, st, ix, top, iw, bottom - top);
        return;
    }
    let f = &h.frame;
    let cpu_d = view::cpu_details(h, th.g.dot);
    let mem_d = view::mem_details(h);
    let shm_d = view::shm_details(h);
    let (mut rw, mut bw) = (0, iw - 9);
    for lvl in 0..3 {
        let cand = [&cpu_d, &mem_d, &shm_d].iter().map(|d| width(&d[lvl.min(d.len() - 1)]) as i32).max().unwrap_or(0);
        if iw - 10 - cand >= 8.max(iw / 3) {
            (rw, bw) = (cand, iw - 10 - cand);
            break;
        }
    }
    let pick = |d: &[String]| -> String {
        if rw == 0 { String::new() } else { d.iter().find(|t| width(t) as i32 <= rw).cloned().unwrap_or_default() }
    };
    let metric = |buf: &mut Buffer, yy: i32, label: &str, frac: Option<f64>, grad: &Meter, txt: &str| {
        text(buf, ix, yy, label, th.label(), 3);
        bar(buf, th, ix + 4, yy, bw, frac, grad);
        let pst = frac.map(|fr| th.value(fr, grad)).unwrap_or_else(|| th.fg(th.p.faint));
        let ust = frac.map(|fr| th.unit(fr, grad)).unwrap_or(pst);
        value(buf, th, ix + 5 + bw, yy, &fmt_pct(frac), pst, ust, 4);
        if rw > 0 && !txt.is_empty() {
            text_right(buf, ix + iw, yy, txt, th.fg(th.p.muted));
        }
    };

    let mut yy = top;
    metric(buf, yy, "CPU", f.cpu.map(|c| c / 100.0), &th.heat, &pick(&cpu_d));
    yy += 1;
    let extra = ht - layout::card_h(&shape(h), gc);
    if extra >= 1 && !f.cores.is_empty() && bw >= 8 {
        let n = f.cores.len();
        let need = n.div_ceil(bw as usize) as i32;
        let crow = if detail && extra >= need.min(6) + 4 {
            need.min(6)
        } else if extra >= 4 {
            1
        } else {
            extra.min(need).clamp(1, 3)
        };
        let per_row = n.div_ceil(crow as usize);
        for (r, chunk) in f.cores.chunks(per_row).enumerate() {
            cores(buf, th, ix + 4, yy + r as i32, bw, chunk);
        }
        let k = per_row.div_ceil(bw as usize);
        let lab = if k == 1 { "per core".to_string() } else { format!("{k} cores/cell") };
        if rw >= width(&lab) as i32 {
            text_right(buf, ix + iw, yy, &lab, th.fg(th.p.faint));
        }
        yy += crow;
    }
    metric(buf, yy, "MEM", f.mem_frac(), &th.cool, &pick(&mem_d));
    metric(buf, yy + 1, "SHM", f.shm_frac(), &th.cool, &pick(&shm_d));
    yy += 2;

    if h.ngpu() > 0 || f.gpu_error.is_some() {
        let gw = (iw - 3 * (gc as i32 - 1)) / gc as i32;
        let cols = gpu_cols(h, gw, th, cx.s, detail);
        separator(buf, cx, h, x, yy, w, bst, &cols, gc, gw);
        yy += 1;
        if f.gpus.is_empty() {
            let msg = f.gpu_error.clone().unwrap_or_else(|| "no GPU data".into());
            let lines =
                wrap(&format!("{} {msg}", th.g.warn), iw as usize, (bottom - yy).max(1) as usize, th.g.ellipsis);
            for (i, line) in lines.iter().enumerate() {
                text(buf, ix, yy + i as i32, line, th.fg(th.p.warn), iw);
            }
            yy += 1;
        } else {
            let rows_n = f.gpus.len().div_ceil(gc) as i32;
            for (k, g) in f.gpus.iter().enumerate() {
                let (c, r) = (k as i32 / rows_n, k as i32 % rows_n);
                let gx = ix + c * (gw + 3);
                if yy + r < bottom {
                    gpu_row(buf, cx, h, k, g, gx, yy + r, &cols);
                    if c > 0 {
                        cell(buf, gx - 2, yy + r, th.g.vsep, th.fg(th.p.border));
                    }
                }
            }
            yy += rows_n;
        }
    }
    if bottom - yy >= 3 {
        history(buf, cx, h, ix, yy, iw, bottom - yy);
    }
}

/// `├─ 8× H100 80GB HBM3 ──── util 1m ─────── vram 1m ──── 3 idle ─┤`
#[allow(clippy::too_many_arguments)]
fn separator(
    buf: &mut Buffer,
    cx: &Ctx,
    h: &HostState,
    x: i32,
    y: i32,
    w: i32,
    bst: Style,
    cols: &GpuCols,
    gc: usize,
    gw: i32,
) {
    let th = cx.th;
    if th.tabs {
        // an inset rule: the card's sides stay unbroken
        fill(buf, x + 2, y, w - 4, 1, th.g.boxc[4], th.fg(th.p.track));
    } else {
        cell(buf, x, y, th.g.boxc[6], bst);
        fill(buf, x + 1, y, w - 2, 1, th.g.boxc[4], th.fg(th.p.border));
        cell(buf, x + w - 1, y, th.g.boxc[7], bst);
    }
    let f = &h.frame;
    let idle = h.idle_gpus(cx.s);
    let (rt, rs) = match (&f.gpu_error, f.gpus.is_empty()) {
        (Some(e), false) => (format!(" {} {e} ", th.g.warn), th.fg(th.p.warn)),
        (_, false) => (format!(" {idle} idle "), if idle > 0 { th.bold(th.p.ok) } else { th.fg(th.p.faint) }),
        _ => (String::new(), Style::new()),
    };
    let rt = truncate(&rt, (w / 2).max(0) as usize, th.g.ellipsis);
    let summary = if h.gpu_names.is_empty() { "GPU".to_string() } else { gpu_summary(&h.gpu_names, th) };
    let avail = (w - 8 - width(&rt) as i32).max(0) as usize;
    let left_end =
        text(buf, x + 2, y, &format!(" {} ", truncate(&summary, avail, th.g.ellipsis)), th.fg(th.p.muted), w - 4);
    let right_start = x + w - 2 - width(&rt) as i32;
    if !rt.is_empty() {
        text_right(buf, x + w - 2, y, &rt, rs);
    }
    // label the history columns when they do not collide with the texts above
    if cols.us > 0 && !f.gpus.is_empty() {
        let win = th.span(cols.window(cx.s.interval));
        let (ux, vx) = cols.history_x();
        let mut free_from = left_end + 1;
        for c in 0..gc as i32 {
            let gx = x + 2 + c * (gw + 3);
            for (lx, name) in [(gx + ux, "util"), (gx + vx, "vram")] {
                let label = format!(" {name} {win} ");
                let lw = width(&label) as i32;
                if lx > free_from && lx - 1 + lw < right_start {
                    text(buf, lx - 1, y, &label, th.fg(th.p.faint), lw);
                    free_from = lx - 1 + lw + 1;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn gpu_row(buf: &mut Buffer, cx: &Ctx, h: &HostState, k: usize, g: &GpuStat, x: i32, y: i32, c: &GpuCols) {
    let th = cx.th;
    let idle = g.is_idle(cx.s.idle_util, cx.s.idle_mem);
    text(buf, x, y, &format!("{:>2}", g.idx), if idle { th.bold(th.p.ok) } else { th.fg(th.p.muted) }, 2);
    if let Some(e) = &g.err {
        text(buf, x + 3, y, &format!("{} {e}", th.g.cross), th.fg(th.p.err), c.ub + c.vb + 30);
        return;
    }
    let uf = g.util.map(|u| u / 100.0);
    let mut px = x + 3;
    bar(buf, th, px, y, c.ub, uf, &th.heat);
    px += c.ub;
    let ust = uf.map(|u| th.value(u, &th.heat)).unwrap_or_else(|| th.fg(th.p.faint));
    let uu = uf.map(|u| th.unit(u, &th.heat)).unwrap_or(ust);
    value(buf, th, px, y, &format!(" {}", fmt_pct(uf)), ust, uu, 5);
    px += 5;
    if c.us > 0 {
        let vals = h.gpu_hist.get(k).map(|hh| buckets(hh, h.samples, c.k, c.us as usize * c.per)).unwrap_or_default();
        spark_vals(buf, th, px + 1, y, c.us, &vals, &th.heat);
        px += 1 + c.us;
    }
    px += 2;
    bar(buf, th, px, y, c.vb, g.mem_frac(), &th.cool);
    px += c.vb;
    let vram = format!(" {:>width$}", view::vram_text(g), width = c.vw as usize);
    value(buf, th, px, y, &vram, th.fg(th.p.text), th.fg(th.p.muted), 1 + c.vw);
    px += 1 + c.vw;
    if c.vs > 0 {
        let vals =
            h.gpu_mem_hist.get(k).map(|hh| buckets(hh, h.samples, c.k, c.vs as usize * c.per)).unwrap_or_default();
        spark_vals(buf, th, px + 1, y, c.vs, &vals, &th.cool);
        px += 1 + c.vs;
    }
    if c.temp {
        let t = g.temp.map(|t| format!(" {:>3}{}", t.round() as i64, th.g.deg)).unwrap_or_default();
        text(buf, px, y, &t, th.temp_style(g.temp), 5);
        px += 5;
    }
    if c.pw > 0 {
        let p = match (g.power, g.power_cap) {
            (Some(p), Some(cap)) if c.pw >= 10 => format!("{p:.0}/{cap:.0}W"),
            (Some(p), _) => format!("{p:.0}W"),
            _ => String::new(),
        };
        text(buf, px, y, &format!("{:>width$}", p, width = c.pw as usize), th.fg(th.p.muted), c.pw);
    }
}

/// Centered status text for hosts that are connecting or offline.
#[allow(clippy::too_many_arguments)]
pub fn message(buf: &mut Buffer, cx: &Ctx, h: &HostState, st: Status, x: i32, y: i32, w: i32, ht: i32) {
    let th = cx.th;
    let mut lines: Vec<(String, Style)> = Vec::new();
    match st {
        Status::Connecting(age) => {
            lines.push((
                format!("{} connecting{}  {}s", th.status_icon(st), th.g.ellipsis, age.as_secs()),
                th.fg(th.p.accent),
            ));
            if age.as_secs() >= 15 {
                for l in wrap("login is slow on this server (shell start-up, NFS home?)", w as usize, 2, th.g.ellipsis)
                {
                    lines.push((l, th.fg(th.p.muted)));
                }
            }
            if !h.error.is_empty() {
                for l in wrap(&format!("last error: {}", h.error), w as usize, 2, th.g.ellipsis) {
                    lines.push((l, th.fg(th.p.faint)));
                }
            }
        }
        Status::Down(retry) => {
            let err = if h.error.is_empty() { "offline" } else { h.error.as_str() };
            for l in wrap(&format!("{} {err}", th.g.cross), w as usize, (ht - 1).max(1) as usize, th.g.ellipsis) {
                lines.push((l, th.bold(th.p.err)));
            }
            lines.push((
                format!("retry in {}s {} press r to retry now", retry.as_secs() + 1, th.g.dot),
                th.fg(th.p.muted),
            ));
        }
        _ => lines.push(("waiting for data".into(), th.fg(th.p.muted))),
    }
    lines.truncate(ht.max(0) as usize);
    let y0 = y + ((ht - lines.len() as i32) / 2).max(0);
    for (i, (t, s)) in lines.iter().enumerate() {
        let tw = width(t) as i32;
        text(buf, x + ((w - tw) / 2).max(0), y0 + i as i32, t, *s, w);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    GpuUtil,
    GpuMem,
    Cpu,
    Mem,
}

/// Spare rows: nvtop-style per-GPU curves (utilisation and VRAM, one colour per
/// GPU) plus CPU / RAM history when there is room.
fn history(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, ht: i32) {
    let has_gpu = !h.frame.gpus.is_empty();
    let mut panels = if has_gpu { vec![Panel::GpuUtil, Panel::GpuMem] } else { vec![Panel::Cpu, Panel::Mem] };
    if has_gpu && w >= 120 {
        panels.push(Panel::Cpu);
    }
    if has_gpu && w >= 170 {
        panels.push(Panel::Mem);
    }
    let gap = 3;
    let pw = loop {
        let n = panels.len() as i32;
        let pw = (w - gap * (n - 1)) / n;
        if pw >= 24 || panels.len() == 1 {
            break pw;
        }
        panels.pop();
    };
    for (i, p) in panels.iter().enumerate() {
        let px = x + i as i32 * (pw + gap);
        match p {
            Panel::GpuUtil => gpu_chart(buf, cx, h, px, y, pw, ht, false),
            Panel::GpuMem => gpu_chart(buf, cx, h, px, y, pw, ht, true),
            Panel::Cpu => area_panel(buf, cx, "CPU", &h.cpu_hist, &cx.th.heat, px, y, pw, ht),
            Panel::Mem => area_panel(buf, cx, "MEM", &h.mem_hist, &cx.th.cool, px, y, pw, ht),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn gpu_chart(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, ht: i32, mem: bool) {
    let th = cx.th;
    let hists = if mem { &h.gpu_mem_hist } else { &h.gpu_hist };
    let per = if th.history == History::Solid { 1.0 } else { 2.0 }; // pixel lines: a sample per column
    let span = format!("last {}", th.span((w as f64 * per * cx.s.interval) as u64));
    if th.history != History::Blocks && ht <= 4 && hists.len() > 1 {
        // too short for one readable curve per GPU: their average, as one area
        let n = hists.iter().map(|v| v.len()).min().unwrap_or(0);
        let avg: VecDeque<f32> =
            (0..n).map(|i| hists.iter().map(|v| v[v.len() - n + i]).sum::<f32>() / hists.len() as f32).collect();
        let lx = text(buf, x, y, if mem { "VRAM %" } else { "GPU util %" }, th.label(), w) + 1;
        text(buf, lx, y, "avg", th.fg(th.p.muted), 3);
        text_right(buf, x + w, y, &span, th.fg(th.p.faint));
        graph(buf, th, x, y + 1, w, ht - 1, &avg, if mem { &th.cool } else { &th.heat });
        return;
    }
    let legend_end = x + w - width(&span) as i32 - 1;
    let mut lx = text(buf, x, y, if mem { "VRAM %" } else { "GPU util %" }, th.label(), w) + 1;
    for i in 0..hists.len() {
        let s = i.to_string();
        if lx + s.len() as i32 > legend_end {
            break;
        }
        lx = text(buf, lx, y, &s, th.bold(th.series(i)), 3) + 1;
    }
    text_right(buf, x + w, y, &span, th.fg(th.p.faint));
    let series: Vec<(&VecDeque<f32>, Rgb)> = hists.iter().enumerate().map(|(i, hh)| (hh, th.series(i))).collect();
    line_chart(buf, th, x, y + 1, w, ht - 1, &series, 100.0);
}

#[allow(clippy::too_many_arguments)]
fn area_panel(
    buf: &mut Buffer,
    cx: &Ctx,
    label: &str,
    hist: &VecDeque<f32>,
    grad: &Meter,
    x: i32,
    y: i32,
    w: i32,
    ht: i32,
) {
    let th = cx.th;
    let cur = hist.back().copied().unwrap_or(0.0) as f64;
    let lx = text(buf, x, y, label, th.label(), 3);
    let f = cur / 100.0;
    value(buf, th, lx + 1, y, &format!("{cur:.0}%"), th.value(f, grad), th.unit(f, grad), 5);
    let per = th.samples_per_cell() as f64;
    let span = format!("last {}", th.span((w as f64 * per * cx.s.interval) as u64));
    text_right(buf, x + w, y, &span, th.fg(th.p.faint));
    graph(buf, th, x, y + 1, w, ht - 1, hist, grad);
}

/// Compact card: one metrics line + a grid of GPU cells; GPU summary in the bottom border.
#[allow(clippy::too_many_arguments)]
pub fn compact(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, ht: i32, selected: bool) {
    let th = cx.th;
    let st = h.status(cx.now, cx.s.stale_after());
    let bst = border_style(th, selected);
    frame(buf, th, x, y, w, ht, bst);
    title(buf, cx, h, st, x, y, w, &right_text(h, st, false, th), selected);
    let (ix, iw, top, bottom) = (x + 2, w - 4, y + 1, y + ht - 1);
    if iw < 10 || bottom <= top {
        return;
    }
    if !h.seen || matches!(st, Status::Down(_) | Status::Connecting(_)) {
        message(buf, cx, h, st, ix, top, iw, bottom - top);
        return;
    }
    let f = &h.frame;
    if h.ngpu() > 0 {
        let idle = h.idle_gpus(cx.s);
        let rt = format!(" {idle} idle ");
        let summary = format!(" {} ", gpu_summary(&h.gpu_names, th));
        let room = (w - 6 - width(&rt) as i32).max(0);
        text(buf, x + 2, bottom, &truncate(&summary, room as usize, th.g.ellipsis), th.fg(th.p.muted), room);
        text_right(buf, x + w - 2, bottom, &rt, if idle > 0 { th.bold(th.p.ok) } else { th.fg(th.p.faint) });
    }
    let seg = (iw - 4) / 3;
    let b = seg - 9;
    let metrics =
        [("CPU", f.cpu.map(|c| c / 100.0), &th.heat), ("MEM", f.mem_frac(), &th.cool), ("SHM", f.shm_frac(), &th.cool)];
    for (i, (label, frac, grad)) in metrics.iter().enumerate() {
        let sx = ix + i as i32 * (seg + 2);
        text(buf, sx, top, label, th.label(), 3);
        let px = if b >= 2 {
            bar(buf, th, sx + 4, top, b, *frac, grad);
            sx + 5 + b
        } else {
            sx + 4
        };
        let pst = frac.map(|fr| th.value(fr, grad)).unwrap_or_else(|| th.fg(th.p.faint));
        let ust = frac.map(|fr| th.unit(fr, grad)).unwrap_or(pst);
        value(buf, th, px, top, &fmt_pct(*frac), pst, ust, 4);
    }
    if f.gpus.is_empty() {
        if let Some(e) = &f.gpu_error {
            text(buf, ix, top + 1, &format!("{} {e}", th.g.warn), th.fg(th.p.warn), iw);
        }
        return;
    }
    let per_row = layout::compact_per_row(w);
    let gw = (iw - 3 * (per_row as i32 - 1)) / per_row as i32;
    for (k, g) in f.gpus.iter().enumerate() {
        let (r, c) = ((k / per_row) as i32, (k % per_row) as i32);
        let (gx, gy) = (ix + c * (gw + 3), top + 1 + r);
        if gy >= bottom {
            break;
        }
        compact_gpu(buf, cx, h, k, gx, gy, gw, g);
        if c > 0 {
            cell(buf, gx - 2, gy, th.g.vsep, th.fg(th.p.border));
        }
    }
}

/// `0 ▆▆▆ 87% ▁▂▅▇ ▆▆▆ 70.2G ▅▅▆▆` — histories only when the cell is wide enough.
#[allow(clippy::too_many_arguments)]
fn compact_gpu(buf: &mut Buffer, cx: &Ctx, h: &HostState, k: usize, x: i32, y: i32, w: i32, g: &GpuStat) {
    let th = cx.th;
    let idle = g.is_idle(cx.s.idle_util, cx.s.idle_mem);
    text(buf, x, y, &format!("{:>2}", g.idx), if idle { th.bold(th.p.ok) } else { th.fg(th.p.muted) }, 2);
    if let Some(e) = &g.err {
        text(buf, x + 3, y, &format!("{} {e}", th.g.cross), th.fg(th.p.err), w - 3);
        return;
    }
    let uf = g.util.map(|u| u / 100.0);
    let used = view::vram_used_short(g);
    let rem = w - 15;
    // histories (≥6 cells each) once the bars can keep 3 cells each
    let s = if rem >= 2 * 3 + 2 * 7 { ((rem - 6) / 2 - 1).min(24) } else { 0 };
    let bars = rem - if s > 0 { 2 * (s + 1) } else { 0 };
    let (ub, vb) = if bars >= 4 { (bars / 2, bars - bars / 2) } else { (0, 0) };
    let per = th.samples_per_cell() as i32;
    let kk = ((60.0 / ((s.max(1) * per) as f64 * cx.s.interval.max(0.01))).round() as usize).clamp(1, 6);
    let mut c = x + 3;
    bar(buf, th, c, y, ub, uf, &th.heat);
    c += ub;
    let ust = uf.map(|u| th.value(u, &th.heat)).unwrap_or_else(|| th.fg(th.p.faint));
    let uu = uf.map(|u| th.unit(u, &th.heat)).unwrap_or(ust);
    value(buf, th, c, y, &format!(" {}", fmt_pct(uf)), ust, uu, 5);
    c += 5;
    if s > 0 {
        let vals = h.gpu_hist.get(k).map(|hh| buckets(hh, h.samples, kk, (s * per) as usize)).unwrap_or_default();
        spark_vals(buf, th, c + 1, y, s, &vals, &th.heat);
        c += 1 + s;
    }
    c += 1;
    bar(buf, th, c, y, vb, g.mem_frac(), &th.cool);
    c += vb;
    value(buf, th, c, y, &format!(" {used:>5}"), th.fg(th.p.text), th.fg(th.p.muted), 6);
    c += 6;
    if s > 0 {
        let vals = h.gpu_mem_hist.get(k).map(|hh| buckets(hh, h.samples, kk, (s * per) as usize)).unwrap_or_default();
        spark_vals(buf, th, c + 1, y, s, &vals, &th.cool);
    }
}

#[cfg(test)]
mod tests {
    use super::GpuCols;

    #[test]
    fn gpu_columns_fill_the_row_exactly() {
        for w in 20..260 {
            for (temp, pw) in [(true, 6), (false, 0), (true, 10)] {
                let c = GpuCols::new(w, 10, temp, pw, 1.0, 1);
                let used = 3
                    + c.ub
                    + 5
                    + if c.us > 0 { 1 + c.us } else { 0 }
                    + 2
                    + c.vb
                    + 1
                    + c.vw
                    + if c.vs > 0 { 1 + c.vs } else { 0 }
                    + if c.temp { 5 } else { 0 }
                    + c.pw;
                assert!(used <= w || c.ub + c.vb == 0, "w={w} {c:?} used={used}");
                if w >= 60 {
                    assert!(c.us >= 8 && c.vs >= 8, "w={w}: histories expected, {c:?}");
                }
            }
        }
        let c = GpuCols::new(91, 10, true, 6, 1.0, 1);
        assert_eq!(c.window(1.0) / 10, 6, "≈ one minute of history: {c:?}");
        // braille: two values per cell; about a minute, up to two on very wide rows
        // (a value never holds less than one sample)
        for w in [60, 91, 140, 200] {
            let c = GpuCols::new(w, 10, true, 6, 1.0, 2);
            assert!((40..=130).contains(&c.window(1.0)), "w={w}: {c:?} covers {}s", c.window(1.0));
        }
    }
}
