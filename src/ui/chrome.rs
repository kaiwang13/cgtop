//! Header (cluster totals), footer (keys, view, notes) and the help overlay.

use super::draw::{cell, fill, frame, text, text_right, value};
use crate::app::App;
use crate::data::model::Status;
use crate::data::view::ClusterSummary;
use crate::ui::theme::{ColorMode, Rgb, Theme};
use crate::util::{fmt_pair, truncate, width};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use std::time::Instant;

/// A filled label ("pill"); reverse video when there are no colours.
fn pill(th: &Theme, bg: Rgb) -> Style {
    if th.mode == ColorMode::Mono {
        Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        th.bold(th.p.ink).bg(th.c(bg))
    }
}

pub fn header(buf: &mut Buffer, app: &App, now: Instant, w: i32) {
    let th = &app.theme;
    let p = |st: Style| th.on_panel(st);
    fill(buf, 0, 0, w, 1, " ", p(Style::new()));
    let clock = format!("{}  ", crate::logx::local_hms());
    let mut rx = w - width(&clock) as i32;
    text(buf, rx, 0, &clock, p(th.fg(th.p.muted)), w);
    if app.paused {
        rx -= 9;
        text(buf, rx, 0, " PAUSED ", pill(th, th.p.warn), 8);
    }
    let limit = rx - 1;
    let mut x = text(buf, 0, 0, " cgtop ", pill(th, th.p.accent), 12) + 1;
    let units = th.dims_units();
    // one header segment; with a unit style, "46" + "% avg" (unit muted)
    let mut seg = |buf: &mut Buffer, s: &str, st: Style, unit: Option<Style>| -> bool {
        if x + width(s) as i32 > limit {
            x = limit;
            return false;
        }
        x = match unit.filter(|_| units) {
            Some(u) => value(buf, th, x, 0, s, p(st), p(u), limit - x),
            None => text(buf, x, 0, s, p(st), limit - x),
        };
        true
    };
    let c = ClusterSummary::of(&app.hosts, &app.settings, now);
    seg(buf, &format!("{} {} up", th.g.up, c.up), th.bold(th.p.ok), None);
    if c.stale > 0 {
        seg(buf, &format!("  {} {} stale", th.g.stale, c.stale), th.bold(th.p.warn), None);
    }
    if c.connecting > 0 {
        let spin = th.status_icon(Status::Connecting(Default::default()));
        seg(buf, &format!("  {spin} {} connecting", c.connecting), th.fg(th.p.accent), None);
    }
    if c.down > 0 {
        seg(buf, &format!("  {} {} down", th.g.down, c.down), th.bold(th.p.err), None);
    }
    let sep = format!("  {} ", th.g.vsep);
    let muted = th.fg(th.p.muted);
    if c.gpus > 0 {
        let idle_style = if c.idle_gpus > 0 { th.bold(th.p.ok) } else { th.fg(th.p.faint) };
        let util = c.gpu_util / 100.0;
        let _ = seg(buf, &sep, th.fg(th.p.border), None)
            && seg(buf, "GPU ", muted, None)
            && seg(buf, &c.gpus.to_string(), th.bold(th.p.text), None)
            && seg(buf, &format!(" {} ", th.g.dot), muted, None)
            && seg(buf, &format!("{} idle", c.idle_gpus), idle_style, None)
            && seg(buf, &format!(" {} ", th.g.dot), muted, None)
            && seg(buf, &format!("{:.0}% avg", c.gpu_util), th.value(util, &th.heat), Some(th.unit(util, &th.heat)));
        if c.vram_total > 0.0 {
            let used = c.vram_used / c.vram_total;
            let vram = fmt_pair(c.vram_used, c.vram_total);
            let _ = seg(buf, &sep, th.fg(th.p.border), None)
                && seg(buf, "VRAM ", muted, None)
                && seg(buf, &vram, th.value(used, &th.cool), Some(th.unit(used, &th.cool)));
        }
    }
    if c.cores > 0 {
        let busy = c.cpu_busy / 100.0;
        let _ = seg(buf, &sep, th.fg(th.p.border), None)
            && seg(buf, "CPU ", muted, None)
            && seg(buf, &format!("{:.0}%", c.cpu_busy), th.value(busy, &th.heat), Some(th.unit(busy, &th.heat)))
            && seg(buf, &format!(" of {} cores", c.cores), muted, None);
    }
}

/// Key hints (clickable: their spans go to `buttons`) and the note or message.
pub fn footer(
    buf: &mut Buffer,
    app: &App,
    now: Instant,
    w: i32,
    y: i32,
    note: &str,
    buttons: &mut Vec<(i32, i32, i32, KeyCode)>,
) {
    let th = &app.theme;
    let p = |st: Style| th.on_panel(st);
    fill(buf, 0, y, w, 1, " ", p(Style::new()));
    let msg = app.flash_text(now).unwrap_or(note);
    let msg = truncate(msg, (w / 2).max(0) as usize, th.g.ellipsis);
    let mw = if msg.is_empty() { 0 } else { width(&msg) as i32 + 2 };
    if mw > 0 {
        text(buf, w - mw, y, &format!("{msg} "), p(th.fg(th.p.note)), mw);
    }
    let view = if app.view == super::layout::ViewMode::Auto {
        format!("auto{}{}", th.g.dot, app.level.name())
    } else {
        app.view.name().to_string()
    };
    let (ud, lr) = if th.ascii { ("j/k", "h/l") } else { ("↑↓", "←→") };
    let pause = if app.paused { "resume" } else { "pause" };
    let key = |c: char| Some(KeyCode::Char(c));
    let items: Vec<(&str, String, Option<KeyCode>)> = if app.detail.is_some() {
        vec![
            ("q", "quit".into(), key('q')),
            ("esc", "back".into(), Some(KeyCode::Esc)),
            (ud, "scroll".into(), None),
            ("s", format!("sort:{}", app.proc_sort.name()), key('s')),
            (lr, "server".into(), None),
            ("p", pause.into(), key('p')),
            ("?", "help".into(), key('?')),
        ]
    } else {
        vec![
            ("q", "quit".into(), key('q')),
            (th.g.arrows, "select".into(), None),
            ("enter", "details".into(), Some(KeyCode::Enter)),
            ("v", format!("view:{view}"), key('v')),
            ("s", format!("sort:{}", app.sort.name()), key('s')),
            ("p", pause.into(), key('p')),
            ("r", "reconnect".into(), key('r')),
            ("?", "help".into(), key('?')),
        ]
    };
    let (mut x, limit) = (1, w - mw - 1);
    let caps = th.tabs && th.panel().is_some();
    for (k, d, code) in items {
        let kw = width(k) as i32 + if caps { 2 } else { 0 };
        if x + kw + 1 + width(&d) as i32 > limit {
            break;
        }
        let x0 = x;
        x = if caps {
            text(buf, x, y, &format!(" {k} "), th.bold(th.p.accent).bg(th.c(th.p.tab)), limit - x)
        } else {
            text(buf, x, y, k, p(th.bold(th.p.accent)), limit - x)
        };
        x = text(buf, x + 1, y, &d, p(th.fg(th.p.muted)), limit - x);
        if let Some(code) = code {
            buttons.push((x0, x, y, code));
        }
        x += 2;
    }
}

type Keys = &'static [(&'static str, &'static str)];

const OVERVIEW: Keys = &[
    ("←↑↓→  hjkl", "move the selection; PgUp PgDn Home End jump"),
    ("Enter  z", "a server's details: history and processes"),
    ("v", "view: auto · cards · compact · rows · tiles"),
    ("s", "sort servers: config · name · cpu · gpu · vram"),
    ("p  Space", "pause / resume the display"),
    ("r", "reconnect offline servers (else the selected one)"),
    ("q  Ctrl-C", "quit · Ctrl-Z suspend · Ctrl-L redraw"),
];
const DETAILS: Keys = &[
    ("↑↓  PgUp PgDn", "move through the processes"),
    ("s  i", "sort cpu → mem → gpu → vram → pid · invert"),
    ("←→", "previous / next server"),
    ("Esc  Enter", "back to the overview"),
];
const MOUSE: Keys = &[
    ("click", "select a server or process · a header sorts"),
    ("click again", "reverse that sort"),
    ("double-click", "a server's details"),
    ("wheel", "scroll · the footer's key hints are buttons"),
];

/// Arrows spelled out in ASCII mode.
fn key_text(th: &Theme, k: &str) -> String {
    if !th.ascii {
        return k.to_string();
    }
    k.replace("←↑↓→", "arrows").replace("↑↓", "up/down").replace("←→", "left/right").replace('→', ">")
}

pub fn help(buf: &mut Buffer, app: &App, w: i32, h: i32) {
    let th = &app.theme;
    let s = &app.settings;
    // two columns of sections where the terminal is wide, else one
    let two = w >= 146;
    let colw = if two { 66 } else { (w - 8).clamp(20, 74) };
    let kw = 16.min(colw / 3);
    let left: [(&str, Keys); 2] = [("OVERVIEW", OVERVIEW), ("SERVER DETAILS", DETAILS)];
    let tall = |secs: &[(&str, Keys)]| secs.iter().map(|(_, k)| 2 + k.len() as i32).sum::<i32>() - 1;
    let legend_h = 1 + 5;
    let right_h = tall(&[("MOUSE", MOUSE)]) + 1 + legend_h;
    let content = if two { tall(&left).max(right_h) } else { tall(&left) + 1 + right_h };
    let bw = if two { 2 * colw + 7 } else { colw + 4 };
    let bh = (content + 4).min(h - 2);
    let (bx, by) = ((w - bw) / 2, ((h - bh) / 2).max(1));
    let panel = th.on_panel(th.fg(th.p.text));
    fill(buf, bx, by, bw, bh, " ", panel);
    frame(buf, th, bx, by, bw, bh, th.on_panel(th.bold(th.p.accent)));
    let title = format!(" cgtop {}  help ", env!("CARGO_PKG_VERSION"));
    text(buf, bx + 3, by, &title, th.on_panel(th.bold(th.p.accent)), bw - 6);
    let bottom = by + bh - 1;
    text_right(buf, bx + bw - 3, bottom, " any key or click closes ", th.on_panel(th.fg(th.p.faint)));
    let heading = |buf: &mut Buffer, x: i32, y: i32, s: &str| {
        if y < bottom {
            text(buf, x, y, s, th.on_panel(th.bold(th.p.faint)), colw);
        }
    };
    let keys = |buf: &mut Buffer, x: i32, mut y: i32, title: &str, list: Keys| -> i32 {
        heading(buf, x, y, title);
        y += 1;
        for (k, d) in list {
            if y < bottom {
                text(buf, x, y, &key_text(th, k), th.on_panel(th.bold(th.p.accent)), kw - 1);
                let room = (colw - kw).max(0);
                text(buf, x + kw, y, &truncate(&key_text(th, d), room as usize, th.g.ellipsis), panel, room);
            }
            y += 1;
        }
        y + 1
    };
    let (mut x, mut y) = (bx + 2, by + 2);
    for (title, list) in left {
        y = keys(buf, x, y, title, list);
    }
    if two {
        (x, y) = (bx + 2 + colw + 3, by + 2);
    }
    y = keys(buf, x, y, "MOUSE", MOUSE);
    heading(buf, x, y, "LEGEND");
    y += 1;
    let desc_x = x + 28;
    let room = (colw - 28).max(0);
    for (label, desc, m) in th.legend() {
        if y >= bottom {
            return;
        }
        for i in 0..10 {
            cell(buf, x + i, y, &th.bar, th.on_panel(th.fg(m.at(i as f64 / 9.0))));
        }
        text(buf, x + 11, y, label, th.on_panel(th.bold(th.p.accent)), 15);
        text(buf, desc_x, y, &truncate(&desc, room as usize, th.g.ellipsis), th.on_panel(th.fg(th.p.muted)), room);
        y += 1;
    }
    let rest = [
        (
            "green GPU index".to_string(),
            format!("idle GPU: util < {:.0}% and VRAM < {:.0}%", s.idle_util, s.idle_mem),
            th.p.ok,
        ),
        (
            format!("{} {} {} {}", th.g.up, th.g.stale, th.g.spin[0], th.g.down),
            "up / stale / connecting / offline".to_string(),
            th.p.text,
        ),
        ("all servers".to_string(), "the auto view fits every server".to_string(), th.p.text),
    ];
    for (k, d, col) in rest {
        if y >= bottom {
            return;
        }
        text(buf, x, y, &k, th.on_panel(th.bold(col)), 25);
        text(buf, desc_x, y, &truncate(&d, room as usize, th.g.ellipsis), th.on_panel(th.fg(th.p.muted)), room);
        y += 1;
    }
}
