//! Host cards: full (with per-core strips, GPU rows and history graphs — also the
//! zoom view) and compact (metrics line + GPU cell grid).

use super::draw::{bar, cell, cores, fill, frame, graph, spark, text, text_right};
use super::layout::{self, Shape};
use crate::config::Settings;
use crate::model::{HostState, Status};
use crate::protocol::GpuStat;
use crate::theme::{Gradient, Theme, pal};
use crate::util::{MIB, fmt_dur, fmt_pair, fmt_pct, fmt_size, truncate, truncate_middle, width, wrap};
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

pub fn gpu_summary(names: &[String], th: &Theme) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for n in names {
        let n = n.trim_start_matches("NVIDIA ").trim_start_matches("AMD ").replace("GeForce ", "");
        let n = if n.trim().is_empty() { "GPU".to_string() } else { n.trim().to_string() };
        match counts.iter_mut().find(|c| c.0 == n) {
            Some(c) => c.1 += 1,
            None => counts.push((n, 1)),
        }
    }
    counts
        .iter()
        .map(|(n, k)| if *k > 1 { format!("{k}{} {n}", th.g.times) } else { n.clone() })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn short_cpu(model: &str) -> String {
    let mut s = model.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    if let Some(i) = s.find('@') {
        s.truncate(i);
    }
    s.split_whitespace()
        .filter(|w| !matches!(*w, "Intel" | "AMD" | "CPU" | "Processor") && !w.ends_with("-Core"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn right_text(h: &HostState, st: Status, detail: bool, th: &Theme) -> String {
    match st {
        Status::Up => {
            let up = h.frame.uptime.map(|u| format!("up {}", fmt_dur(u))).unwrap_or_default();
            if !detail {
                return up;
            }
            [short_cpu(&h.hello.model), h.hello.kernel.clone(), up]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(&format!("  {}  ", th.g.dot))
        }
        Status::Stale(age) => format!("no data for {}s", age.as_secs()),
        Status::Connecting(_) => "connecting".into(),
        Status::Down(_) => "offline".into(),
    }
}

/// `╭─ ● name addr ─────────── right ─╮` (drawn over the top border).
#[allow(clippy::too_many_arguments)]
fn title(buf: &mut Buffer, cx: &Ctx, h: &HostState, st: Status, x: i32, y: i32, w: i32, right: &str) {
    let th = cx.th;
    let scol = th.status_rgb(st);
    let mut rtxt = if right.is_empty() { String::new() } else { format!(" {right} ") };
    let mut rstart = x + w - 2 - width(&rtxt) as i32;
    let mut tx = text(buf, x + 2, y, " ", Style::new(), 1);
    tx = text(buf, tx, y, th.status_icon(st), th.bold(scol), 2);
    tx = text(buf, tx, y, " ", Style::new(), 1);
    if rstart - tx < 12 {
        rtxt.clear();
        rstart = x + w - 2;
    }
    let (primary, secondary) = h.titles();
    let room = |tx: i32| (rstart - tx - 1).max(0);
    tx = text(buf, tx, y, &truncate_middle(&primary, room(tx) as usize, th.g.ellipsis), th.bold(pal::FG), room(tx));
    if !secondary.is_empty() && rstart - tx - 2 >= (width(&secondary) as i32).min(9) {
        tx = text(buf, tx, y, " ", Style::new(), 1);
        tx = text(buf, tx, y, &truncate(&secondary, room(tx) as usize, th.g.ellipsis), th.fg(pal::MUTED), room(tx));
    }
    text(buf, tx, y, " ", Style::new(), 1);
    if !rtxt.is_empty() {
        let st_style = if st == Status::Up { th.fg(pal::MUTED) } else { th.fg(scol) };
        text(buf, rstart, y, &rtxt, st_style, w);
    }
}

fn border_style(th: &Theme, selected: bool) -> Style {
    if selected { th.bold(pal::ACCENT) } else { th.fg(pal::BORDER) }
}

/// Full card.  `detail` = zoom view (model/kernel, power caps, per-GPU history).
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
    title(buf, cx, h, st, x, y, w, &right_text(h, st, detail, th));
    let (ix, iw, top, bottom) = (x + 2, w - 4, y + 1, y + ht - 1);
    if iw < 12 || bottom <= top {
        return;
    }
    if !h.seen || matches!(st, Status::Down(_) | Status::Connecting(_)) {
        message(buf, cx, h, st, ix, top, iw, bottom - top);
        return;
    }
    let f = &h.frame;
    let ncpu = h.ncpu();
    let cpu_d: Vec<String> = match f.load {
        Some(l) => vec![
            format!("{ncpu} cores {} load {:.1}", th.g.dot, l[0]),
            format!("{ncpu}c load {:.0}", l[0]),
            format!("{ncpu}c"),
        ],
        None => vec![format!("{ncpu} cores"), format!("{ncpu}c")],
    };
    let mut mem_d: Vec<String> = vec![f.mem.map(|m| fmt_pair(m[1], m[0])).unwrap_or_else(|| "n/a".into())];
    if let Some(m) = f.mem.filter(|m| m[2] > 0.0 && m[3] > 64.0 * MIB) {
        mem_d.insert(0, format!("{} swap {}", mem_d[0], fmt_size(m[3])));
    }
    let shm_d: Vec<String> = vec![f.shm.map(|s| fmt_pair(s[1], s[0])).unwrap_or_else(|| "n/a".into())];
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
    let metric = |buf: &mut Buffer, yy: i32, label: &str, frac: Option<f64>, grad: &Gradient, txt: &str| {
        text(buf, ix, yy, label, th.bold(pal::ACCENT), 3);
        bar(buf, th, ix + 4, yy, bw, frac, grad);
        let pst = frac.map(|fr| th.bold(grad.at(fr))).unwrap_or_else(|| th.fg(pal::FAINT));
        text(buf, ix + 5 + bw, yy, &fmt_pct(frac), pst, 4);
        if rw > 0 && !txt.is_empty() {
            text_right(buf, ix + iw, yy, txt, th.fg(pal::MUTED));
        }
    };

    let mut yy = top;
    metric(buf, yy, "CPU", f.cpu.map(|c| c / 100.0), &th.heat, &pick(&cpu_d));
    yy += 1;
    let mut extra = ht - layout::card_h(&shape(h), gc);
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
            text_right(buf, ix + iw, yy, &lab, th.fg(pal::FAINT));
        }
        yy += crow;
        extra -= crow;
    }
    let _ = extra;
    metric(buf, yy, "MEM", f.mem_frac(), &th.cool, &pick(&mem_d));
    metric(buf, yy + 1, "SHM", f.shm_frac(), &th.cool, &pick(&shm_d));
    yy += 2;

    if h.ngpu() > 0 || f.gpu_error.is_some() {
        separator(buf, cx, h, x, yy, w, bst);
        yy += 1;
        if f.gpus.is_empty() {
            let msg = f.gpu_error.clone().unwrap_or_else(|| "no GPU data".into());
            let lines =
                wrap(&format!("{} {msg}", th.g.warn), iw as usize, (bottom - yy).max(1) as usize, th.g.ellipsis);
            for (i, line) in lines.iter().enumerate() {
                text(buf, ix, yy + i as i32, line, th.fg(pal::YELLOW), iw);
            }
            yy += 1;
        } else {
            let rows_n = f.gpus.len().div_ceil(gc) as i32;
            let gw = (iw - 3 * (gc as i32 - 1)) / gc as i32;
            for (k, g) in f.gpus.iter().enumerate() {
                let (c, r) = (k as i32 / rows_n, k as i32 % rows_n);
                let gx = ix + c * (gw + 3);
                if yy + r < bottom {
                    gpu_row(buf, cx, gx, yy + r, gw, g, h.gpu_hist.get(k), detail);
                    if c > 0 {
                        cell(buf, gx - 2, yy + r, th.g.vsep, th.fg(pal::BORDER));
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

fn separator(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, bst: Style) {
    let th = cx.th;
    cell(buf, x, y, th.g.boxc[6], bst);
    fill(buf, x + 1, y, w - 2, 1, th.g.boxc[4], th.fg(pal::BORDER));
    cell(buf, x + w - 1, y, th.g.boxc[7], bst);
    let f = &h.frame;
    let idle = h.idle_gpus(cx.s);
    let (rt, rs) = match (&f.gpu_error, f.gpus.is_empty()) {
        (Some(e), false) => (format!(" {} {e} ", th.g.warn), th.fg(pal::YELLOW)),
        (_, false) => (format!(" {idle} idle "), if idle > 0 { th.bold(pal::GREEN) } else { th.fg(pal::FAINT) }),
        _ => (String::new(), Style::new()),
    };
    let rt = truncate(&rt, (w / 2).max(0) as usize, th.g.ellipsis);
    let summary = if h.gpu_names.is_empty() { "GPU".to_string() } else { gpu_summary(&h.gpu_names, th) };
    let avail = (w - 8 - width(&rt) as i32).max(0) as usize;
    text(buf, x + 2, y, &format!(" {} ", truncate(&summary, avail, th.g.ellipsis)), th.fg(pal::MUTED), w - 4);
    if !rt.is_empty() {
        text_right(buf, x + w - 2, y, &rt, rs);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn gpu_row(
    buf: &mut Buffer,
    cx: &Ctx,
    x: i32,
    y: i32,
    w: i32,
    g: &GpuStat,
    hist: Option<&VecDeque<f32>>,
    detail: bool,
) {
    let th = cx.th;
    let idle = g.is_idle(cx.s.idle_util, cx.s.idle_mem);
    let ist = if idle { th.bold(pal::GREEN) } else { th.fg(pal::MUTED) };
    text(buf, x, y, &format!("{:>2}", g.idx), ist, 2);
    let (x1, avail) = (x + 3, w - 3);
    if let Some(e) = &g.err {
        text(buf, x1, y, &format!("{} {e}", th.g.cross), th.fg(pal::RED), avail);
        return;
    }
    let uf = g.util.map(|u| u / 100.0);
    let vt = match (g.mem_used, g.mem_total) {
        (Some(u), Some(t)) if t > 0.0 => fmt_pair(u * MIB, t * MIB),
        _ => "n/a".into(),
    };
    let vw = (width(&vt) as i32).max(9);
    let tt = g.temp.map(|t| format!("{:>3}{}", t.round() as i64, th.g.deg));
    let (pt, pw) = match (g.power, g.power_cap) {
        (None, _) => (None, 0),
        (Some(p), Some(c)) if detail => (Some(format!("{p:.0}/{c:.0}W")), 10),
        (Some(p), _) => (Some(format!("{p:.0}W")), 6),
    };
    let mut rem = avail - (5 + 2 + 1 + vw);
    let show_t = tt.is_some() && rem - 5 >= 16;
    if show_t {
        rem -= 5;
    }
    let show_p = pt.is_some() && rem - pw >= 22;
    if show_p {
        rem -= pw;
    }
    let mut sw = 0;
    if detail && hist.is_some() && rem >= 56 {
        sw = (rem - 44).min((rem / 3).max(12));
        rem -= sw + 2;
    }
    let (ub, vb) = if rem >= 8 { (rem / 2, rem - rem / 2) } else { (0, 0) };
    let mut c = x1;
    if ub > 0 {
        bar(buf, th, c, y, ub, uf, &th.heat);
        c += ub;
    }
    let ust = uf.map(|u| th.bold(th.heat.at(u))).unwrap_or_else(|| th.fg(pal::FAINT));
    text(buf, c, y, &format!(" {}", fmt_pct(uf)), ust, 5);
    c += 7;
    if vb > 0 {
        bar(buf, th, c, y, vb, g.mem_frac(), &th.cool);
        c += vb;
    }
    text(buf, c, y, &format!(" {:>width$}", vt, width = vw as usize), th.fg(pal::FG), 1 + vw);
    c += 1 + vw;
    if let (true, Some(t)) = (show_t, &tt) {
        text(buf, c, y, &format!(" {t}"), th.temp_style(g.temp), 5);
        c += 5;
    }
    if let (true, Some(p)) = (show_p, &pt) {
        text(buf, c, y, &format!("{:>width$}", p, width = pw as usize), th.fg(pal::MUTED), pw);
        c += pw;
    }
    if let (true, Some(hh)) = (sw > 0, hist) {
        spark(buf, th, c + 2, y, sw, hh, &th.heat);
    }
}

/// Centered status text for hosts that are connecting or offline.
#[allow(clippy::too_many_arguments)]
fn message(buf: &mut Buffer, cx: &Ctx, h: &HostState, st: Status, x: i32, y: i32, w: i32, ht: i32) {
    let th = cx.th;
    let mut lines: Vec<(String, Style)> = Vec::new();
    match st {
        Status::Connecting(age) => {
            lines.push((
                format!("{} connecting{}  {}s", th.status_icon(st), th.g.ellipsis, age.as_secs()),
                th.fg(pal::ACCENT),
            ));
            if !h.error.is_empty() {
                for l in wrap(&format!("last error: {}", h.error), w as usize, 2, th.g.ellipsis) {
                    lines.push((l, th.fg(pal::FAINT)));
                }
            }
        }
        Status::Down(retry) => {
            let err = if h.error.is_empty() { "offline" } else { h.error.as_str() };
            for l in wrap(&format!("{} {err}", th.g.cross), w as usize, (ht - 1).max(1) as usize, th.g.ellipsis) {
                lines.push((l, th.bold(pal::RED)));
            }
            lines.push((
                format!("retry in {}s {} press r to retry now", retry.as_secs() + 1, th.g.dot),
                th.fg(pal::MUTED),
            ));
        }
        _ => lines.push(("waiting for data".into(), th.fg(pal::MUTED))),
    }
    lines.truncate(ht.max(0) as usize);
    let y0 = y + ((ht - lines.len() as i32) / 2).max(0);
    for (i, (t, s)) in lines.iter().enumerate() {
        let tw = width(t) as i32;
        text(buf, x + ((w - tw) / 2).max(0), y0 + i as i32, t, *s, w);
    }
}

fn history(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, ht: i32) {
    let th = cx.th;
    let mut graphs: Vec<(&str, &VecDeque<f32>, &Gradient)> = vec![("CPU", &h.cpu_hist, &th.heat)];
    if !h.frame.gpus.is_empty() {
        graphs.push(("GPU", &h.gpu_avg_hist, &th.heat));
    }
    if h.frame.gpus.is_empty() || w >= 110 {
        graphs.push(("MEM", &h.mem_hist, &th.cool));
    }
    let gap = 3;
    let mut gw = (w - gap * (graphs.len() as i32 - 1)) / graphs.len() as i32;
    if gw < 12 {
        graphs.truncate(1);
        gw = w;
    }
    for (i, (label, hist, grad)) in graphs.iter().enumerate() {
        let gx = x + i as i32 * (gw + gap);
        let cur = hist.back().copied().unwrap_or(0.0) as f64;
        let mut lx = text(buf, gx, y, label, th.bold(pal::ACCENT), 3);
        lx = text(buf, lx + 1, y, &format!("{cur:.0}%"), th.bold(grad.at(cur / 100.0)), 5);
        if *label == "GPU" {
            text(buf, lx + 1, y, "avg", th.fg(pal::FAINT), 3);
        }
        let span = format!("last {}", fmt_dur((gw as f64 * cx.s.interval) as u64));
        text_right(buf, gx + gw, y, &span, th.fg(pal::FAINT));
        graph(buf, th, gx, y + 1, gw, ht - 1, hist, grad);
    }
}

/// Compact card: one metrics line + a grid of GPU cells; GPU summary in the bottom border.
#[allow(clippy::too_many_arguments)]
pub fn compact(buf: &mut Buffer, cx: &Ctx, h: &HostState, x: i32, y: i32, w: i32, ht: i32, selected: bool) {
    let th = cx.th;
    let st = h.status(cx.now, cx.s.stale_after());
    let bst = border_style(th, selected);
    frame(buf, th, x, y, w, ht, bst);
    title(buf, cx, h, st, x, y, w, &right_text(h, st, false, th));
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
        text(buf, x + 2, bottom, &truncate(&summary, room as usize, th.g.ellipsis), th.fg(pal::MUTED), room);
        text_right(buf, x + w - 2, bottom, &rt, if idle > 0 { th.bold(pal::GREEN) } else { th.fg(pal::FAINT) });
    }
    let seg = (iw - 4) / 3;
    let b = seg - 9;
    let metrics =
        [("CPU", f.cpu.map(|c| c / 100.0), &th.heat), ("MEM", f.mem_frac(), &th.cool), ("SHM", f.shm_frac(), &th.cool)];
    for (i, (label, frac, grad)) in metrics.iter().enumerate() {
        let sx = ix + i as i32 * (seg + 2);
        text(buf, sx, top, label, th.bold(pal::ACCENT), 3);
        let px = if b >= 2 {
            bar(buf, th, sx + 4, top, b, *frac, grad);
            sx + 5 + b
        } else {
            sx + 4
        };
        let pst = frac.map(|fr| th.bold(grad.at(fr))).unwrap_or_else(|| th.fg(pal::FAINT));
        text(buf, px, top, &fmt_pct(*frac), pst, 4);
    }
    if f.gpus.is_empty() {
        if let Some(e) = &f.gpu_error {
            text(buf, ix, top + 1, &format!("{} {e}", th.g.warn), th.fg(pal::YELLOW), iw);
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
        compact_gpu(buf, cx, gx, gy, gw, g);
        if c > 0 {
            cell(buf, gx - 2, gy, th.g.vsep, th.fg(pal::BORDER));
        }
    }
}

fn compact_gpu(buf: &mut Buffer, cx: &Ctx, x: i32, y: i32, w: i32, g: &GpuStat) {
    let th = cx.th;
    let idle = g.is_idle(cx.s.idle_util, cx.s.idle_mem);
    text(buf, x, y, &format!("{:>2}", g.idx), if idle { th.bold(pal::GREEN) } else { th.fg(pal::MUTED) }, 2);
    if let Some(e) = &g.err {
        text(buf, x + 3, y, &format!("{} {e}", th.g.cross), th.fg(pal::RED), w - 3);
        return;
    }
    let uf = g.util.map(|u| u / 100.0);
    // GiB, one unit for every cell so the column reads at a glance: "0.0G", "9.3G", "74G"
    let used =
        g.mem_used.map(|u| u / 1024.0).map(|gb| if gb < 9.95 { format!("{gb:.1}G") } else { format!("{gb:.0}G") });
    let used = used.unwrap_or_else(|| "n/a".into());
    let rem = w - 15;
    let (ub, vb) = if rem >= 4 { (rem / 2, rem - rem / 2) } else { (0, 0) };
    let mut c = x + 3;
    bar(buf, th, c, y, ub, uf, &th.heat);
    c += ub;
    let ust = uf.map(|u| th.bold(th.heat.at(u))).unwrap_or_else(|| th.fg(pal::FAINT));
    text(buf, c, y, &format!(" {}", fmt_pct(uf)), ust, 5);
    c += 6;
    bar(buf, th, c, y, vb, g.mem_frac(), &th.cool);
    c += vb;
    text(buf, c, y, &format!(" {used:>5}"), th.fg(pal::FG), 6);
}
