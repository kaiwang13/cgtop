//! Rows level: one line per host, in one or more columns, with column headers.
//! All rows of a column share one `RowFmt` so the fields line up.

use super::card::Ctx;
use super::draw::{bar, cell, fill, level, text, value};
use crate::data::model::{HostState, Status};
use crate::util::{fmt_pair, fmt_pct, truncate, truncate_middle, width};
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowFmt {
    pub nw: i32,
    /// Bar cells per metric (0 = numbers only).
    pub b: i32,
    /// Cells per GPU in the strips (1 or 2).
    pub per: i32,
    pub maxg: i32,
    pub gpu: bool,
    pub idle: bool,
    pub vstrip: bool,
    pub vtext: bool,
}

impl RowFmt {
    fn metric_w(&self) -> i32 {
        if self.b > 0 { self.b + 5 } else { 4 }
    }

    pub fn width(&self) -> i32 {
        let mut w = 3 + self.nw + 2 + 3 * (self.metric_w() + 2);
        if self.gpu {
            w += self.maxg * self.per + if self.idle { 7 } else { 0 } + 2;
            if self.vstrip {
                w += self.maxg * self.per + 1;
            }
            if self.vtext {
                w += 9;
            }
        }
        w
    }

    /// x offsets (relative to the row start) of CPU, MEM, SHM, GPU and VRAM.
    fn cols(&self) -> [i32; 5] {
        let m = self.metric_w() + 2;
        let cpu = 3 + self.nw + 2;
        let gpu = cpu + 3 * m;
        [cpu, cpu + m, cpu + 2 * m, gpu, gpu + self.maxg * self.per + if self.idle { 7 } else { 0 } + 2]
    }
}

/// The richest row format that fits in `w` cells.
pub fn fmt_for(w: i32, maxg: usize, name_w: usize) -> RowFmt {
    let maxg = maxg as i32;
    let gpu = maxg > 0;
    let nw = (name_w as i32).clamp(6, 18);
    let tiers =
        [(2, true, true, true, 8), (1, true, true, true, 4), (1, true, false, true, 0), (1, false, false, false, 0)];
    for (per, idle, vstrip, vtext, bmin) in tiers {
        let mut f = RowFmt { nw, b: 0, per, maxg, gpu, idle: idle && gpu, vstrip: vstrip && gpu, vtext: vtext && gpu };
        let base = f.width();
        if bmin > 0 {
            let b = ((w - base) / 3 - 1).min(28);
            if b >= bmin {
                f.b = b;
                return f;
            }
        } else if base <= w {
            return f;
        }
    }
    let mut f = RowFmt { nw, b: 0, per: 1, maxg, gpu, idle: false, vstrip: false, vtext: false };
    while f.width() > w && f.nw > 4 {
        f.nw -= 1;
    }
    if f.width() > w {
        f.gpu = false;
    }
    f
}

pub fn header(buf: &mut Buffer, cx: &Ctx, f: &RowFmt, x: i32, y: i32, w: i32) {
    let th = cx.th;
    // modern looks: the column titles sit on a band, like the process table's
    let hs = if th.tabs {
        fill(buf, x, y, w, 1, " ", th.on_panel(Style::new()));
        th.on_panel(th.bold(th.p.muted))
    } else {
        th.bold(th.p.faint)
    };
    let [c_cpu, c_mem, c_shm, c_gpu, c_vram] = f.cols();
    text(buf, x + 3, y, "HOST", hs, f.nw);
    text(buf, x + c_cpu, y, "CPU", hs, w - c_cpu);
    text(buf, x + c_mem, y, "MEM", hs, w - c_mem);
    text(buf, x + c_shm, y, if f.metric_w() >= 9 { "/dev/shm" } else { "SHM" }, hs, w - c_shm);
    if f.gpu {
        text(buf, x + c_gpu, y, if f.maxg * f.per >= 8 { "GPU util" } else { "GPU" }, hs, w - c_gpu);
        if f.vstrip || f.vtext {
            text(buf, x + c_vram, y, "VRAM", hs, w - c_vram);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn row(buf: &mut Buffer, cx: &Ctx, h: &HostState, f: &RowFmt, x: i32, y: i32, w: i32, selected: bool) {
    let th = cx.th;
    let st = h.status(cx.now, cx.s.stale_after());
    if selected {
        cell(buf, x, y, th.g.sel, th.bold(th.p.accent));
    }
    text(buf, x + 1, y, th.status_icon(st), th.bold(th.status_rgb(st)), 1);
    let name = h.titles().0;
    let nst = if selected { th.bold(th.p.accent) } else { th.bold(th.p.text) };
    text(buf, x + 3, y, &truncate_middle(&name, f.nw as usize, th.g.ellipsis), nst, f.nw);
    let [c_cpu, c_mem, c_shm, c_gpu, c_vram] = f.cols();
    let room = |c: i32| w - c;
    if !h.seen || matches!(st, Status::Down(_) | Status::Connecting(_)) {
        let (msg, sty) = match st {
            Status::Connecting(age) => (format!("connecting{} {}s", th.g.ellipsis, age.as_secs()), th.fg(th.p.accent)),
            Status::Down(retry) => (
                format!(
                    "{} {}  {} retry in {}s",
                    th.g.cross,
                    if h.error.is_empty() { "offline" } else { &h.error },
                    th.g.dot,
                    retry.as_secs() + 1
                ),
                th.fg(th.p.err),
            ),
            _ => ("waiting for data".into(), th.fg(th.p.muted)),
        };
        text(buf, x + c_cpu, y, &truncate(&msg, room(c_cpu).max(0) as usize, th.g.ellipsis), sty, room(c_cpu));
        return;
    }
    let fr = &h.frame;
    for (c, frac, grad) in [
        (c_cpu, fr.cpu.map(|v| v / 100.0), &th.heat),
        (c_mem, fr.mem_frac(), &th.cool),
        (c_shm, fr.shm_frac(), &th.cool),
    ] {
        if f.b > 0 {
            bar(buf, th, x + c, y, f.b, frac, grad);
        }
        let px = if f.b > 0 { x + c + f.b + 1 } else { x + c };
        let pst = frac.map(|v| th.value(v, grad)).unwrap_or_else(|| th.fg(th.p.faint));
        let ust = frac.map(|v| th.unit(v, grad)).unwrap_or(pst);
        value(buf, th, px, y, &fmt_pct(frac), pst, ust, 4);
    }
    if !f.gpu {
        return;
    }
    if fr.gpus.is_empty() {
        let (msg, sty) = match &fr.gpu_error {
            Some(e) => (format!("{} {e}", th.g.warn), th.fg(th.p.warn)),
            None => ("no GPU".to_string(), th.fg(th.p.faint)),
        };
        text(buf, x + c_gpu, y, &truncate(&msg, room(c_gpu).max(0) as usize, th.g.ellipsis), sty, room(c_gpu));
        return;
    }
    for (k, g) in fr.gpus.iter().take(f.maxg as usize).enumerate() {
        let gx = x + c_gpu + k as i32 * f.per;
        let vx = x + c_vram + k as i32 * f.per;
        if g.err.is_some() {
            cell(buf, gx, y, th.g.cross, th.bold(th.p.err));
            continue;
        }
        let (gl, gs) = level(th, g.util.unwrap_or(0.0) / 100.0, &th.heat);
        let gs = if g.is_idle(cx.s.idle_util, cx.s.idle_mem) { gs.add_modifier(Modifier::BOLD) } else { gs };
        cell(buf, gx, y, gl, gs);
        if f.vstrip {
            let (vl, vs) = level(th, g.mem_frac().unwrap_or(0.0), &th.cool);
            cell(buf, vx, y, vl, vs);
        }
    }
    if f.idle {
        let idle = h.idle_gpus(cx.s);
        let ist = if idle > 0 { th.bold(th.p.ok) } else { th.fg(th.p.faint) };
        text(buf, x + c_gpu + f.maxg * f.per + 1, y, &format!("{idle} idle"), ist, 6);
    }
    if f.vtext {
        let (u, t) = h.vram();
        let vx = x + c_vram + if f.vstrip { f.maxg * f.per + 1 } else { 0 };
        value(buf, th, vx, y, &fmt_pair(u, t), th.fg(th.p.text), th.fg(th.p.muted), (x + w - vx).min(9));
    }
}

/// Widest primary name among the hosts (for the name column).
pub fn name_width(hosts: &[&HostState]) -> usize {
    hosts.iter().map(|h| width(&h.titles().0)).max().unwrap_or(6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_shrink_gracefully() {
        let wide = fmt_for(160, 8, 9);
        assert!(wide.b >= 8 && wide.per == 2 && wide.vstrip && wide.vtext);
        assert!(wide.width() <= 160);
        let mid = fmt_for(70, 8, 9);
        assert!(mid.width() <= 70, "{mid:?}");
        let narrow = fmt_for(34, 8, 9);
        assert!(narrow.width() <= 34 || !narrow.gpu, "{narrow:?}");
        for w in 20..200 {
            let f = fmt_for(w, 8, 12);
            assert!(f.width() <= w || f.nw == 4, "w={w} {f:?}");
        }
    }
}
