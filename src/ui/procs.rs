//! htop-like process list of one server: the busiest processes by CPU, memory
//! and GPU (per-process VRAM and SM utilisation from NVML), sorted, scrollable.

use super::card::{self, Ctx};
use super::draw::{fill, text, text_right};
use super::layout;
use crate::app::{App, ProcSort};
use crate::data::model::{HostState, Status};
use crate::data::protocol::Proc;
use crate::data::view::ProcCells;
use crate::ui::theme::{ColorMode, Theme};
use crate::util::{fmt_dur, truncate, width};
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};

#[derive(Clone, Copy)]
struct Col {
    name: &'static str,
    w: i32,
    right: bool,
    /// dropped first on narrow terminals: higher = less important (0 = always)
    prio: u8,
    sort: Option<ProcSort>,
}

const COLS: [Col; 10] = [
    Col { name: "PID", w: 7, right: true, prio: 0, sort: Some(ProcSort::Pid) },
    Col { name: "USER", w: 9, right: false, prio: 1, sort: None },
    Col { name: "S", w: 1, right: false, prio: 5, sort: None },
    Col { name: "THR", w: 4, right: true, prio: 6, sort: None },
    Col { name: "CPU%", w: 6, right: true, prio: 0, sort: Some(ProcSort::Cpu) },
    Col { name: "MEM%", w: 5, right: true, prio: 4, sort: None },
    Col { name: "RSS", w: 6, right: true, prio: 2, sort: Some(ProcSort::Mem) },
    Col { name: "GPU", w: 7, right: false, prio: 3, sort: None },
    Col { name: "GPU%", w: 5, right: true, prio: 1, sort: Some(ProcSort::Gpu) },
    Col { name: "VRAM", w: 6, right: true, prio: 1, sort: Some(ProcSort::Vram) },
];

/// Columns that fit in `w`, keeping at least 20 cells for the command.
fn columns(w: i32) -> Vec<Col> {
    let mut cols = COLS.to_vec();
    while cols.iter().map(|c| c.w + 1).sum::<i32>() + 20 > w {
        let Some(i) = (0..cols.len()).filter(|&i| cols[i].prio > 0).max_by_key(|&i| cols[i].prio) else { break };
        cols.remove(i);
    }
    cols
}

/// Height of the server summary above the table.
fn header_h(h: &HostState, w: i32, bh: i32) -> i32 {
    layout::compact_h(&card::shape(h), w).clamp(3, (bh / 3).max(3))
}

/// Before drawing: keep the selection on its process, keep it on screen.
/// Returns the footer note.
pub fn prepare(app: &mut App, w: i32, bh: i32) -> String {
    let Some(v) = app.procs.clone() else { return String::new() };
    let (sel, sel_pid, offset, vis, note) = {
        let host = &app.hosts[v.host];
        let vis = (bh - header_h(host, w, bh) - 1).max(1) as usize;
        let order = app.sorted_procs(v.host, v.sort);
        let n = order.len();
        let Some(list) = host.procs.as_ref() else {
            return format!("process list of {} {} Esc back", host.titles().0, app.theme.g.dot);
        };
        let pid_at = |i: usize| order.get(i).map(|&k| list.procs[k].pid);
        let mut sel = v.sel.min(n.saturating_sub(1));
        if let Some(pid) = v.sel_pid {
            if let Some(i) = (0..n).find(|&i| pid_at(i) == Some(pid)) {
                sel = i;
            }
        }
        let mut offset = v.offset.min(n.saturating_sub(vis));
        if sel < offset {
            offset = sel;
        } else if sel >= offset + vis {
            offset = sel + 1 - vis;
        }
        let age = host.procs_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let fresh = if age >= 3 { format!(" {} updated {} ago", app.theme.g.dot, fmt_dur(age)) } else { String::new() };
        let note = format!(
            "{} of {} processes {} sorted by {}{}",
            list.procs.len(),
            list.total,
            app.theme.g.dot,
            v.sort.name(),
            fresh
        );
        (sel, pid_at(sel), offset, vis, note)
    };
    if let Some(pv) = app.procs.as_mut() {
        (pv.sel, pv.sel_pid, pv.offset, pv.page) = (sel, sel_pid, offset, vis);
    }
    note
}

pub fn render(buf: &mut Buffer, cx: &Ctx, app: &App, w: i32, bh: i32) {
    let Some(v) = &app.procs else { return };
    let th = cx.th;
    let host = &app.hosts[v.host];
    let ch = header_h(host, w, bh);
    card::compact(buf, cx, host, 0, 1, w, ch, true);
    let y0 = 1 + ch;
    let cols = columns(w);
    fill(buf, 0, y0, w, 1, " ", th.on_panel(Style::new()));
    let mut x = 0;
    for c in &cols {
        let active = c.sort == Some(v.sort);
        let label = if active { format!("{}{}", c.name, if th.ascii { "v" } else { "▼" }) } else { c.name.into() };
        let st = th.on_panel(if active { th.bold(th.p.accent) } else { th.bold(th.p.muted) });
        if c.right {
            text_right(buf, x + c.w, y0, &label, st);
        } else {
            text(buf, x, y0, &label, st, c.w + 1);
        }
        x += c.w + 1;
    }
    text(buf, x, y0, "COMMAND", th.on_panel(th.bold(th.p.muted)), w - x);
    let cmd_x = x;

    let st = host.status(cx.now, cx.s.stale_after());
    let empty = |buf: &mut Buffer, msg: &str, style: Style| {
        text(buf, 2, y0 + 2, &truncate(msg, (w - 4).max(0) as usize, th.g.ellipsis), style, w - 4);
    };
    if matches!(st, Status::Down(_) | Status::Connecting(_)) && host.procs.is_none() {
        return empty(buf, "waiting for the server to come back…", th.fg(th.p.muted));
    }
    let Some(list) = host.procs.as_ref() else {
        if !host.hello.host.is_empty() && host.hello.py.is_empty() {
            return empty(
                buf,
                "the process list needs python on this server (it runs the POSIX-sh collector)",
                th.fg(th.p.warn),
            );
        }
        let msg = format!(
            "{} collecting the process list{}",
            th.status_icon(Status::Connecting(Default::default())),
            th.g.ellipsis
        );
        return empty(buf, &msg, th.fg(th.p.accent));
    };
    if let Some(e) = &list.error {
        return empty(buf, &format!("process list error: {e}"), th.fg(th.p.err));
    }
    let mem_total = host.frame.mem.map(|m| m[0]).unwrap_or(0.0);
    let vis = (bh - ch - 1).max(0) as usize;
    let order = app.sorted_procs(v.host, v.sort);
    for (row, &k) in order.iter().skip(v.offset).take(vis).enumerate() {
        let selected = v.offset + row == v.sel;
        proc_row(buf, th, &list.procs[k], &cols, cmd_x, y0 + 1 + row as i32, w, selected, mem_total);
    }
}

#[allow(clippy::too_many_arguments)]
fn proc_row(
    buf: &mut Buffer,
    th: &Theme,
    p: &Proc,
    cols: &[Col],
    cmd_x: i32,
    y: i32,
    w: i32,
    sel: bool,
    mem_total: f64,
) {
    let sel_style = if th.mode == ColorMode::Mono {
        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        th.bold(th.p.ink).bg(th.c(th.p.accent))
    };
    if sel {
        fill(buf, 0, y, w, 1, " ", sel_style);
    }
    let pick = |st: Style| if sel { sel_style } else { st };
    let v = ProcCells::of(p, mem_total);
    let mut x = 0;
    for c in cols {
        let (s, st) = match c.name {
            "PID" => (v.pid.clone(), th.fg(th.p.muted)),
            "USER" => (truncate(&v.user, c.w as usize, th.g.ellipsis), th.fg(th.p.text)),
            "S" => {
                let col = match v.state.as_str() {
                    "R" => th.bold(th.p.ok),
                    "D" | "Z" => th.bold(th.p.err),
                    "T" | "t" => th.fg(th.p.warn),
                    _ => th.fg(th.p.faint),
                };
                (v.state.clone(), col)
            }
            "THR" => (v.threads.clone(), th.fg(th.p.muted)),
            "CPU%" => {
                let st = if v.cpu_pct < 0.05 { th.fg(th.p.faint) } else { th.bold(th.heat.at(v.cpu_pct / 100.0)) };
                (v.cpu.clone(), st)
            }
            "MEM%" => {
                let st = if v.mem_pct < 0.05 { th.fg(th.p.faint) } else { th.fg(th.cool.at(v.mem_pct / 100.0)) };
                (v.mem.clone(), st)
            }
            "RSS" => (v.rss.clone(), th.fg(th.p.text)),
            "GPU" => (truncate(&v.gpus, c.w as usize, th.g.ellipsis), th.bold(th.p.ok)),
            "GPU%" => match &v.gpu_util {
                Some((t, u)) => (t.clone(), th.bold(th.heat.at(u / 100.0))),
                None => ("-".into(), th.fg(th.p.faint)),
            },
            "VRAM" => match &v.vram {
                Some(t) => (t.clone(), th.bold(th.p.vram)),
                None => ("-".into(), th.fg(th.p.faint)),
            },
            _ => (String::new(), Style::new()),
        };
        if c.right {
            text_right(buf, x + c.w, y, &s, pick(st));
        } else {
            text(buf, x, y, &s, pick(st), c.w);
        }
        x += c.w + 1;
    }
    // command: program name bold, arguments plain; kernel-ish "[name]" faint
    let room = (w - cmd_x).max(0);
    let cmd = truncate(&p.cmd, room as usize, th.g.ellipsis);
    if cmd.starts_with('[') {
        text(buf, cmd_x, y, &cmd, pick(th.fg(th.p.faint)), room);
        return;
    }
    let (prog, args) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
    let (dir, base) = prog.rsplit_once('/').map(|(d, b)| (format!("{d}/"), b)).unwrap_or((String::new(), prog));
    let mut cx = text(buf, cmd_x, y, &dir, pick(th.fg(th.p.muted)), room);
    cx = text(buf, cx, y, base, pick(th.bold(th.p.text)), room - (cx - cmd_x));
    if !args.is_empty() {
        text(buf, cx, y, &format!(" {args}"), pick(th.fg(th.p.text)), room - (cx - cmd_x));
    }
    let _ = width;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_terminals_drop_minor_columns() {
        let wide: Vec<_> = columns(200).iter().map(|c| c.name).collect();
        assert_eq!(wide.len(), 10);
        let narrow: Vec<_> = columns(70).iter().map(|c| c.name).collect();
        assert!(narrow.contains(&"PID") && narrow.contains(&"CPU%") && !narrow.contains(&"THR"));
        assert!(columns(70).iter().map(|c| c.w + 1).sum::<i32>() + 20 <= 70);
    }
}
