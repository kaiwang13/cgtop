//! htop-like process table of one server, right below its card in the detail
//! view: the busiest processes by CPU and memory plus every GPU user (with
//! per-process VRAM and SM utilisation from NVML), sorted and scrollable.

use super::card::Ctx;
use super::draw::{fill, scrollbar, text, text_right, value_right};
use crate::app::{App, ProcSort, TableHits};
use crate::data::model::Status;
use crate::data::protocol::Proc;
use crate::data::view::ProcCells;
use crate::ui::theme::Theme;
use crate::util::{fmt_dur, truncate};
use ratatui::buffer::Buffer;
use ratatui::style::Style;

#[derive(Clone, Copy)]
struct Col {
    name: &'static str,
    w: i32,
    right: bool,
    /// dropped first on narrow terminals: higher = less important (0 = always)
    prio: u8,
    /// what a click on the header sorts by
    sort: ProcSort,
}

const COLS: [Col; 10] = [
    Col { name: "PID", w: 7, right: true, prio: 0, sort: ProcSort::Pid },
    Col { name: "USER", w: 9, right: false, prio: 1, sort: ProcSort::User },
    Col { name: "S", w: 1, right: false, prio: 5, sort: ProcSort::State },
    Col { name: "THR", w: 4, right: true, prio: 6, sort: ProcSort::Threads },
    Col { name: "CPU%", w: 6, right: true, prio: 0, sort: ProcSort::Cpu },
    Col { name: "MEM%", w: 5, right: true, prio: 4, sort: ProcSort::Mem },
    Col { name: "RSS", w: 6, right: true, prio: 2, sort: ProcSort::Mem },
    Col { name: "GPU", w: 7, right: false, prio: 3, sort: ProcSort::GpuId },
    Col { name: "GPU%", w: 5, right: true, prio: 1, sort: ProcSort::Gpu },
    Col { name: "VRAM", w: 6, right: true, prio: 1, sort: ProcSort::Vram },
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

/// Before drawing: keep the selection on its process and within the `vis`
/// visible rows.  Returns the footer note ("120 of 812 processes").
pub fn prepare(app: &mut App, vis: usize) -> String {
    let Some(d) = app.detail.clone() else { return String::new() };
    let (sel, sel_pid, offset, note) = {
        let host = &app.hosts[d.host];
        let Some(list) = host.procs.as_ref() else { return String::new() };
        let order = app.sorted_procs(d.host);
        let n = order.len();
        let pid_at = |i: usize| order.get(i).map(|&k| list.procs[k].pid);
        let mut sel = d.sel.min(n.saturating_sub(1));
        if let Some(pid) = d.sel_pid {
            if let Some(i) = (0..n).find(|&i| pid_at(i) == Some(pid)) {
                sel = i;
            }
        }
        let mut offset = d.offset.min(n.saturating_sub(vis));
        if sel < offset {
            offset = sel;
        } else if sel >= offset + vis {
            offset = sel + 1 - vis;
        }
        let age = host.procs_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let fresh = if age >= 3 { format!(" {} updated {} ago", app.theme.g.dot, fmt_dur(age)) } else { String::new() };
        (sel, pid_at(sel), offset, format!("{} of {} processes{fresh}", list.procs.len(), list.total))
    };
    if let Some(dv) = app.detail.as_mut() {
        (dv.sel, dv.sel_pid, dv.offset, dv.page) = (sel, sel_pid, offset, vis);
    }
    note
}

/// The table in rows `y .. y + ht`: column header, then one row per process.
/// Returns where it put the header columns and the rows (for mouse clicks).
pub fn table(buf: &mut Buffer, cx: &Ctx, app: &App, y: i32, w: i32, ht: i32) -> Option<TableHits> {
    let Some(d) = &app.detail else { return None };
    if ht < 1 {
        return None;
    }
    let th = cx.th;
    let host = &app.hosts[d.host];
    let cols = columns(w);
    fill(buf, 0, y, w, 1, " ", th.on_panel(Style::new()));
    let mut x = 0;
    let mut hits = TableHits { header_y: y, sorts: Vec::new(), top: y + 1, rows: 0 };
    // ▼ largest (or last) first, ▲ ascending
    let arrow = if app.proc_sort.descending() != app.proc_rev { th.g.desc } else { th.g.asc };
    for c in &cols {
        hits.sorts.push((x, x + c.w + 1, c.sort));
        let active = c.sort == app.proc_sort;
        let label = if active { format!("{}{arrow}", c.name) } else { c.name.into() };
        let st = th.on_panel(if active { th.bold(th.p.accent) } else { th.bold(th.p.muted) });
        if c.right {
            text_right(buf, x + c.w, y, &label, st);
        } else {
            text(buf, x, y, &label, st, c.w + 1);
        }
        x += c.w + 1;
    }
    let cmd_active = app.proc_sort == ProcSort::Command;
    let cmd_label = if cmd_active { format!("COMMAND{arrow}") } else { "COMMAND".into() };
    text(buf, x, y, &cmd_label, th.on_panel(th.bold(if cmd_active { th.p.accent } else { th.p.muted })), w - x);
    hits.sorts.push((x, w, ProcSort::Command));
    let cmd_x = x;

    let st = host.status(cx.now, cx.s.stale_after());
    let msg_y = y + if ht >= 3 { 2 } else { 1 };
    let empty = |buf: &mut Buffer, msg: &str, style: Style| {
        if ht >= 2 {
            text(buf, 2, msg_y, &truncate(msg, (w - 4).max(0) as usize, th.g.ellipsis), style, w - 4);
        }
    };
    if matches!(st, Status::Down(_) | Status::Connecting(_)) && host.procs.is_none() {
        empty(buf, "waiting for the server to come back…", th.fg(th.p.muted));
        return Some(hits);
    }
    let Some(list) = host.procs.as_ref() else {
        if !host.hello.host.is_empty() && host.hello.py.is_empty() {
            let msg = "the process list needs python on this server (it runs the POSIX-sh collector)";
            empty(buf, msg, th.fg(th.p.warn));
            return Some(hits);
        }
        let msg = format!(
            "{} collecting the process list{}",
            th.status_icon(Status::Connecting(Default::default())),
            th.g.ellipsis
        );
        empty(buf, &msg, th.fg(th.p.accent));
        return Some(hits);
    };
    if let Some(e) = &list.error {
        empty(buf, &format!("process list error: {e}"), th.fg(th.p.err));
        return Some(hits);
    }
    let mem_total = host.frame.mem.map(|m| m[0]).unwrap_or(0.0);
    let vis = (ht - 1) as usize;
    let order = app.sorted_procs(d.host);
    // modern looks: a slim scrollbar in the last column when the list is longer
    let bar = th.tabs && order.len() > vis;
    let rw = if bar { w - 1 } else { w };
    for (row, &k) in order.iter().skip(d.offset).take(vis).enumerate() {
        let selected = d.offset + row == d.sel;
        proc_row(buf, th, &list.procs[k], &cols, cmd_x, y + 1 + row as i32, rw, selected, mem_total);
        hits.rows = row as i32 + 1;
    }
    if bar {
        scrollbar(buf, th, w - 1, y + 1, vis as i32, d.offset, vis, order.len());
    }
    Some(hits)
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
    let sel_style = th.selected();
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
                let st =
                    if v.cpu_pct < 0.05 { th.fg(th.p.faint) } else { th.cell_value(v.cpu_pct / 100.0, &th.heat, true) };
                (v.cpu.clone(), st)
            }
            "MEM%" => {
                let st = if v.mem_pct < 0.05 {
                    th.fg(th.p.faint)
                } else {
                    th.cell_value(v.mem_pct / 100.0, &th.cool, false)
                };
                (v.mem.clone(), st)
            }
            "RSS" => (v.rss.clone(), th.fg(th.p.text)),
            "GPU" => (truncate(&v.gpus, c.w as usize, th.g.ellipsis), th.bold(th.p.gpu)),
            "GPU%" => match &v.gpu_util {
                Some((t, u)) => (t.clone(), th.cell_value(u / 100.0, &th.heat, true)),
                None => ("-".into(), th.fg(th.p.faint)),
            },
            "VRAM" => match &v.vram {
                Some(t) => (t.clone(), th.bold(th.p.vram)),
                None => ("-".into(), th.fg(th.p.faint)),
            },
            _ => (String::new(), Style::new()),
        };
        if c.right && !sel && matches!(c.name, "RSS" | "VRAM") {
            value_right(buf, th, x + c.w, y, &s, st, th.fg(th.p.muted)); // "13" + "G"
        } else if c.right {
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
