//! Header (cluster totals), footer (keys, view, notes) and the help overlay.

use super::draw::{bar, cell, fill, frame, text};
use crate::app::App;
use crate::model::Status;
use crate::theme::{ColorMode, Rgb, Theme, pal};
use crate::util::{fmt_pair, truncate, width};
use ratatui::buffer::Buffer;
use ratatui::style::{Modifier, Style};
use std::time::Instant;

/// A filled label ("pill"); reverse video when there are no colours.
fn pill(th: &Theme, bg: Rgb) -> Style {
    if th.mode == ColorMode::Mono {
        Style::new().add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        th.bold(pal::INK).bg(th.c(bg))
    }
}

pub fn header(buf: &mut Buffer, app: &App, now: Instant, w: i32) {
    let th = &app.theme;
    let p = |st: Style| th.on_panel(st);
    fill(buf, 0, 0, w, 1, " ", p(Style::new()));
    let clock = format!("{}  ", crate::logx::local_hms());
    let mut rx = w - width(&clock) as i32;
    text(buf, rx, 0, &clock, p(th.fg(pal::MUTED)), w);
    if app.paused {
        rx -= 9;
        text(buf, rx, 0, " PAUSED ", pill(th, pal::YELLOW), 8);
    }
    let limit = rx - 1;
    let mut x = text(buf, 0, 0, " cgtop ", pill(th, pal::ACCENT), 12) + 1;
    let mut seg = |buf: &mut Buffer, s: &str, st: Style| -> bool {
        if x + width(s) as i32 <= limit {
            x = text(buf, x, 0, s, p(st), limit - x);
            true
        } else {
            x = limit;
            false
        }
    };
    let stale = app.settings.stale_after();
    let mut counts = [0usize; 4];
    for h in &app.hosts {
        counts[match h.status(now, stale) {
            Status::Up => 0,
            Status::Stale(_) => 1,
            Status::Connecting(_) => 2,
            Status::Down(_) => 3,
        }] += 1;
    }
    seg(buf, &format!("{} {} up", th.g.up, counts[0]), th.bold(pal::GREEN));
    if counts[1] > 0 {
        seg(buf, &format!("  {} {} stale", th.g.stale, counts[1]), th.bold(pal::YELLOW));
    }
    if counts[2] > 0 {
        seg(
            buf,
            &format!("  {} {} connecting", th.status_icon(Status::Connecting(Default::default())), counts[2]),
            th.fg(pal::ACCENT),
        );
    }
    if counts[3] > 0 {
        seg(buf, &format!("  {} {} down", th.g.down, counts[3]), th.bold(pal::RED));
    }
    let live: Vec<_> = app.hosts.iter().filter(|h| h.seen && h.status(now, stale).is_live()).collect();
    let sep = format!("  {} ", th.g.vsep);
    let ngpu: usize = live.iter().map(|h| h.frame.gpus.len()).sum();
    if ngpu > 0 {
        let idle: usize = live.iter().map(|h| h.idle_gpus(&app.settings)).sum();
        let util =
            live.iter().flat_map(|h| h.frame.gpus.iter()).map(|g| g.util.unwrap_or(0.0)).sum::<f64>() / ngpu as f64;
        let _ = seg(buf, &sep, th.fg(pal::BORDER))
            && seg(buf, "GPU ", th.fg(pal::MUTED))
            && seg(buf, &ngpu.to_string(), th.bold(pal::FG))
            && seg(buf, &format!(" {} ", th.g.dot), th.fg(pal::MUTED))
            && seg(buf, &format!("{idle} idle"), if idle > 0 { th.bold(pal::GREEN) } else { th.fg(pal::FAINT) })
            && seg(buf, &format!(" {} ", th.g.dot), th.fg(pal::MUTED))
            && seg(buf, &format!("{util:.0}% avg"), th.bold(th.heat.at(util / 100.0)));
        let (vu, vt) = live.iter().fold((0.0, 0.0), |a, h| {
            let v = h.vram();
            (a.0 + v.0, a.1 + v.1)
        });
        if vt > 0.0 {
            let _ = seg(buf, &sep, th.fg(pal::BORDER))
                && seg(buf, "VRAM ", th.fg(pal::MUTED))
                && seg(buf, &fmt_pair(vu, vt), th.bold(th.cool.at(vu / vt)));
        }
    }
    let cores: usize = live.iter().map(|h| h.ncpu()).sum();
    if cores > 0 {
        let busy = live.iter().map(|h| h.frame.cpu.unwrap_or(0.0) * h.ncpu() as f64).sum::<f64>() / cores as f64;
        let _ = seg(buf, &sep, th.fg(pal::BORDER))
            && seg(buf, "CPU ", th.fg(pal::MUTED))
            && seg(buf, &format!("{busy:.0}%"), th.bold(th.heat.at(busy / 100.0)))
            && seg(buf, &format!(" of {cores} cores"), th.fg(pal::MUTED));
    }
}

pub fn footer(buf: &mut Buffer, app: &App, now: Instant, w: i32, y: i32, note: &str) {
    let th = &app.theme;
    let p = |st: Style| th.on_panel(st);
    fill(buf, 0, y, w, 1, " ", p(Style::new()));
    let msg = app.flash_text(now).unwrap_or(note);
    let msg = truncate(msg, (w / 2).max(0) as usize, th.g.ellipsis);
    let mw = if msg.is_empty() { 0 } else { width(&msg) as i32 + 2 };
    if mw > 0 {
        text(buf, w - mw, y, &format!("{msg} "), p(th.fg(pal::YELLOW)), mw);
    }
    let view = if app.view == super::layout::ViewMode::Auto {
        format!("auto{}{}", th.g.dot, app.level.name())
    } else {
        app.view.name().to_string()
    };
    let (ud, lr) = if th.ascii { ("j/k", "h/l") } else { ("↑↓", "←→") };
    let items: Vec<(&str, String)> = match &app.procs {
        Some(v) => vec![
            ("q", "quit".into()),
            (ud, "select".into()),
            ("s", format!("sort:{}", v.sort.name())),
            (lr, "server".into()),
            ("esc", "back".into()),
            ("p", if app.paused { "resume".into() } else { "pause".into() }),
            ("?", "help".into()),
        ],
        None => vec![
            ("q", "quit".into()),
            (th.g.arrows, "select".into()),
            ("enter", if app.zoom { "back".into() } else { "zoom".into() }),
            ("v", format!("view:{view}")),
            ("s", format!("sort:{}", app.sort.name())),
            ("p", if app.paused { "resume".into() } else { "pause".into() }),
            ("t", "processes".into()),
            ("r", "reconnect".into()),
            ("?", "help".into()),
        ],
    };
    let (mut x, limit) = (1, w - mw - 1);
    for (k, d) in items {
        if x + width(k) as i32 + 1 + width(&d) as i32 > limit {
            break;
        }
        x = text(buf, x, y, k, p(th.bold(pal::ACCENT)), limit - x);
        x = text(buf, x + 1, y, &d, p(th.fg(pal::MUTED)), limit - x) + 2;
    }
}

const KEYS: [(&str, &str); 12] = [
    ("q  Ctrl-C", "quit"),
    ("arrows  hjkl", "move the selection (switches host while zoomed)"),
    ("Enter  z", "zoom into the selected server / back"),
    ("Esc", "close help / leave zoom"),
    ("t", "process list of the selected server (htop-like, scrollable)"),
    ("  s  ←→  Esc", "  in the list: sort cpu/mem/gpu/vram/pid · server · back"),
    ("v", "view: auto / cards / compact / rows / tiles"),
    ("s", "sort: config / name / cpu / gpu (idle 1st) / vram (free 1st)"),
    ("p  Space", "pause / resume the display"),
    ("r", "reconnect offline servers now (else the selected one)"),
    ("Ctrl-Z  Ctrl-L", "suspend to the shell / redraw"),
    ("PgUp PgDn Home End", "jump"),
];

pub fn help(buf: &mut Buffer, app: &App, w: i32, h: i32) {
    let th = &app.theme;
    let bw = (w - 4).min(82);
    let bh = (h - 2).min(KEYS.len() as i32 + 12);
    let (bx, by) = ((w - bw) / 2, ((h - bh) / 2).max(1));
    let panel = th.on_panel(th.fg(pal::FG));
    fill(buf, bx, by, bw, bh, " ", panel);
    frame(buf, th, bx, by, bw, bh, th.on_panel(th.bold(pal::ACCENT)));
    let title = format!(" cgtop {}  help ", env!("CARGO_PKG_VERSION"));
    text(buf, bx + 3, by, &title, th.on_panel(th.bold(pal::ACCENT)), bw - 6);
    let mut y = by + 2;
    let bottom = by + bh - 1;
    let heading = |buf: &mut Buffer, y: i32, s: &str| {
        text(buf, bx + 3, y, s, th.on_panel(th.bold(pal::FAINT)), bw - 6);
    };
    heading(buf, y, "KEYS");
    y += 1;
    for (k, d) in KEYS {
        if y >= bottom {
            return;
        }
        text(buf, bx + 3, y, k, th.on_panel(th.bold(pal::ACCENT)), 21);
        text(buf, bx + 25, y, &truncate(d, (bw - 28).max(0) as usize, th.g.ellipsis), panel, bw - 28);
        y += 1;
    }
    y += 1;
    if y < bottom {
        heading(buf, y, "LEGEND");
        y += 1;
    }
    for (label, desc, grad) in [
        ("CPU  GPU", "load: teal > green > amber > red", Some(&th.heat)),
        ("MEM  SHM  VRAM", "capacity: blue > purple > red", Some(&th.cool)),
    ] {
        if y >= bottom {
            return;
        }
        if let Some(g) = grad {
            for i in 0..14 {
                cell(buf, bx + 3 + i, y, th.g.bar, th.on_panel(th.fg(g.at(i as f64 / 13.0))));
            }
        }
        text(buf, bx + 18, y, label, th.on_panel(th.bold(pal::ACCENT)), 16);
        text(
            buf,
            bx + 35,
            y,
            &truncate(desc, (bw - 38).max(0) as usize, th.g.ellipsis),
            th.on_panel(th.fg(pal::MUTED)),
            bw - 38,
        );
        y += 1;
    }
    let s = &app.settings;
    let rest = [
        (
            "green GPU index".to_string(),
            format!("idle GPU: util < {:.0}% and VRAM < {:.0}%", s.idle_util, s.idle_mem),
            pal::GREEN,
        ),
        (
            format!("{} {} {} {}", th.g.up, th.g.stale, th.g.spin[0], th.g.down),
            "up / stale / connecting / offline".to_string(),
            pal::FG,
        ),
        ("all servers".to_string(), "auto view always fits every server on this screen".to_string(), pal::FG),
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
            th.on_panel(th.fg(pal::MUTED)),
            bw - 28,
        );
        y += 1;
    }
    let _ = bar;
}
