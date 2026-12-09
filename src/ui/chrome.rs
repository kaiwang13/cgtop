//! Header (cluster totals), footer (keys, view, notes) and the help overlay.

use super::draw::{bar, cell, fill, frame, text};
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
    let mut seg = |buf: &mut Buffer, s: &str, st: Style| -> bool {
        if x + width(s) as i32 <= limit {
            x = text(buf, x, 0, s, p(st), limit - x);
            true
        } else {
            x = limit;
            false
        }
    };
    let c = ClusterSummary::of(&app.hosts, &app.settings, now);
    seg(buf, &format!("{} {} up", th.g.up, c.up), th.bold(th.p.ok));
    if c.stale > 0 {
        seg(buf, &format!("  {} {} stale", th.g.stale, c.stale), th.bold(th.p.warn));
    }
    if c.connecting > 0 {
        let spin = th.status_icon(Status::Connecting(Default::default()));
        seg(buf, &format!("  {spin} {} connecting", c.connecting), th.fg(th.p.accent));
    }
    if c.down > 0 {
        seg(buf, &format!("  {} {} down", th.g.down, c.down), th.bold(th.p.err));
    }
    let sep = format!("  {} ", th.g.vsep);
    if c.gpus > 0 {
        let idle_style = if c.idle_gpus > 0 { th.bold(th.p.ok) } else { th.fg(th.p.faint) };
        let _ = seg(buf, &sep, th.fg(th.p.border))
            && seg(buf, "GPU ", th.fg(th.p.muted))
            && seg(buf, &c.gpus.to_string(), th.bold(th.p.text))
            && seg(buf, &format!(" {} ", th.g.dot), th.fg(th.p.muted))
            && seg(buf, &format!("{} idle", c.idle_gpus), idle_style)
            && seg(buf, &format!(" {} ", th.g.dot), th.fg(th.p.muted))
            && seg(buf, &format!("{:.0}% avg", c.gpu_util), th.value(c.gpu_util / 100.0, &th.heat));
        if c.vram_total > 0.0 {
            let _ = seg(buf, &sep, th.fg(th.p.border))
                && seg(buf, "VRAM ", th.fg(th.p.muted))
                && seg(buf, &fmt_pair(c.vram_used, c.vram_total), th.value(c.vram_used / c.vram_total, &th.cool));
        }
    }
    if c.cores > 0 {
        let _ = seg(buf, &sep, th.fg(th.p.border))
            && seg(buf, "CPU ", th.fg(th.p.muted))
            && seg(buf, &format!("{:.0}%", c.cpu_busy), th.value(c.cpu_busy / 100.0, &th.heat))
            && seg(buf, &format!(" of {} cores", c.cores), th.fg(th.p.muted));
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
    for (k, d, code) in items {
        if x + width(k) as i32 + 1 + width(&d) as i32 > limit {
            break;
        }
        let x0 = x;
        x = text(buf, x, y, k, p(th.bold(th.p.accent)), limit - x);
        x = text(buf, x + 1, y, &d, p(th.fg(th.p.muted)), limit - x);
        if let Some(code) = code {
            buttons.push((x0, x, y, code));
        }
        x += 2;
    }
}

const KEYS: [(&str, &str); 12] = [
    ("q  Ctrl-C", "quit"),
    ("arrows  hjkl", "move the selection"),
    ("PgUp PgDn Home End", "jump"),
    ("mouse", "click: select, or sort by a column · double-click: details · wheel"),
    ("Enter  z", "details of the selected server: history, processes below"),
    ("  ↑↓  PgUp PgDn", "  in details: move through the processes"),
    ("  s  i  ←→  Esc", "  in details: sort cpu/mem/gpu/vram/pid · invert · server · back"),
    ("v", "view: auto / cards / compact / rows / tiles"),
    ("s", "sort servers: config / name / cpu / gpu (idle 1st) / vram (free 1st)"),
    ("p  Space", "pause / resume the display"),
    ("r", "reconnect offline servers now (else the selected one)"),
    ("Ctrl-Z  Ctrl-L", "suspend to the shell / redraw"),
];

pub fn help(buf: &mut Buffer, app: &App, w: i32, h: i32) {
    let th = &app.theme;
    let bw = (w - 4).min(82);
    let bh = (h - 2).min(KEYS.len() as i32 + 12);
    let (bx, by) = ((w - bw) / 2, ((h - bh) / 2).max(1));
    let panel = th.on_panel(th.fg(th.p.text));
    fill(buf, bx, by, bw, bh, " ", panel);
    frame(buf, th, bx, by, bw, bh, th.on_panel(th.bold(th.p.accent)));
    let title = format!(" cgtop {}  help ", env!("CARGO_PKG_VERSION"));
    text(buf, bx + 3, by, &title, th.on_panel(th.bold(th.p.accent)), bw - 6);
    let mut y = by + 2;
    let bottom = by + bh - 1;
    let heading = |buf: &mut Buffer, y: i32, s: &str| {
        text(buf, bx + 3, y, s, th.on_panel(th.bold(th.p.faint)), bw - 6);
    };
    heading(buf, y, "KEYS");
    y += 1;
    for (k, d) in KEYS {
        if y >= bottom {
            return;
        }
        text(buf, bx + 3, y, k, th.on_panel(th.bold(th.p.accent)), 21);
        text(buf, bx + 25, y, &truncate(d, (bw - 28).max(0) as usize, th.g.ellipsis), panel, bw - 28);
        y += 1;
    }
    y += 1;
    if y < bottom {
        heading(buf, y, "LEGEND");
        y += 1;
    }
    for (label, desc, m) in th.legend() {
        if y >= bottom {
            return;
        }
        for i in 0..14 {
            cell(buf, bx + 3 + i, y, &th.bar, th.on_panel(th.fg(m.at(i as f64 / 13.0))));
        }
        text(buf, bx + 18, y, label, th.on_panel(th.bold(th.p.accent)), 16);
        text(
            buf,
            bx + 35,
            y,
            &truncate(&desc, (bw - 38).max(0) as usize, th.g.ellipsis),
            th.on_panel(th.fg(th.p.muted)),
            bw - 38,
        );
        y += 1;
    }
    let s = &app.settings;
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
        ("all servers".to_string(), "auto view always fits every server on this screen".to_string(), th.p.text),
    ];
    for (k, d, col) in rest {
        if y >= bottom {
            return;
        }
        text(buf, bx + 3, y, &k, th.on_panel(th.bold(col)), 21);
        text(
            buf,
            bx + 25,
            y,
            &truncate(&d, (bw - 28).max(0) as usize, th.g.ellipsis),
            th.on_panel(th.fg(th.p.muted)),
            bw - 28,
        );
        y += 1;
    }
    let _ = bar;
}
