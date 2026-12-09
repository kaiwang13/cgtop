//! Rendering: header, body (density ladder), footer, overlays.

pub mod card;
pub mod chrome;
pub mod detail;
pub mod draw;
pub mod layout;
pub mod procs;
pub mod rows;
pub mod theme;
pub mod tiles;

use crate::app::{App, Hits, Nav};
use card::Ctx;
use layout::Level;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::panic::{self, AssertUnwindSafe};
use std::time::Instant;

/// Body height a snapshot needs to show every host at full detail.
pub fn natural_height(app: &App, w: u16) -> u16 {
    if app.detail.is_some() {
        return (detail::natural_h(app, Instant::now()) + 2).min(u16::MAX as i32) as u16;
    }
    let order = app.ordered(Instant::now());
    let shapes: Vec<_> = order.iter().map(|&i| card::shape(&app.hosts[i])).collect();
    let p = plan(app, &shapes, w as i32, 100_000, false);
    (p.total_h.max(1) + 2).min(u16::MAX as i32) as u16
}

pub fn draw(app: &mut App, buf: &mut Buffer, area: Rect, now: Instant) {
    let (w, h) = (area.width as i32, area.height as i32);
    if w < 32 || h < 6 {
        // centred, with what it needs
        let th = &app.theme;
        let lines = [
            ("window too small".to_string(), th.bold(th.p.warn)),
            (format!("{w}×{h} · cgtop needs 32×6"), th.fg(th.p.muted)),
        ];
        let top = (h - lines.len() as i32) / 2;
        for (k, (msg, st)) in lines.iter().enumerate() {
            let msg = crate::util::truncate(msg, w.max(0) as usize, "…");
            let x = ((w - crate::util::width(&msg) as i32) / 2).max(0);
            draw::text(buf, x, top.max(0) + k as i32, &msg, *st, w);
        }
        app.hits = Hits::default();
        return;
    }
    let bh = h - 2;
    let order = app.ordered(now);
    if !order.contains(&app.sel) {
        app.sel = order.first().copied().unwrap_or(0);
    }
    let sel_pos = order.iter().position(|&i| i == app.sel).unwrap_or(0);

    // ── plan (mutates navigation / scroll state) ───────────────────────────
    let detail_note = app.detail.is_some().then(|| detail::prepare(app, w, bh, now));
    let plan = (app.detail.is_none() && !order.is_empty()).then(|| {
        let shapes: Vec<_> = order.iter().map(|&i| card::shape(&app.hosts[i])).collect();
        plan(app, &shapes, w, bh, true)
    });
    let mut note = app.note.clone();
    if let Some(p) = &plan {
        let rows_level = p.level == Level::Rows;
        let visible = if rows_level { bh - 1 } else { bh };
        app.level = p.level;
        app.nav = Nav {
            grid_cols: p.grid_cols.max(1),
            rows_per_col: p.rows_per_col,
            page: if p.rows_per_col > 0 { visible.max(1) as usize } else { p.grid_cols.max(1) * 2 },
        };
        if p.fits {
            app.offset = 0;
        } else if let Some(sp) = p.places.iter().find(|q| q.pos == sel_pos) {
            let y0 = if rows_level { sp.y - 1 } else { sp.y };
            if y0 < app.offset {
                app.offset = y0;
            } else if y0 + sp.h > app.offset + visible {
                app.offset = y0 + sp.h - visible;
            }
            let content = if rows_level { p.total_h - 1 } else { p.total_h };
            app.offset = app.offset.clamp(0, (content - visible).max(0));
            note = format!("scroll {}-{} of {}", app.offset + 1, (app.offset + visible).min(content), content);
        }
    }

    // ── draw (read-only from here) ─────────────────────────────────────────
    let hits = {
        let app: &App = app;
        let mut hits = Hits::default();
        let cx = Ctx { th: &app.theme, s: &app.settings, now };
        chrome::header(buf, app, now, w);
        let mut body = Buffer::empty(Rect::new(area.x, area.y + 1, area.width, bh as u16));
        let mut failed = false;
        if order.is_empty() {
            draw::text(&mut body, 2, 2, "no hosts", app.theme.fg(app.theme.p.muted), w);
        } else if app.detail.is_some() {
            failed |= guarded(|| hits.table = detail::render(&mut body, &cx, app, w, bh));
            let host = format!("host {}/{}", sel_pos + 1, order.len());
            note = match detail_note.filter(|n| !n.is_empty()) {
                Some(n) => format!("{n} {} {host}", app.theme.g.dot),
                None => host,
            };
        } else if let Some(p) = &plan {
            let names: Vec<_> = order.iter().map(|&i| &app.hosts[i]).collect();
            let maxg = names.iter().map(|h| h.ngpu()).max().unwrap_or(0);
            let col_w = p.headers.first().map(|c| c.w).unwrap_or(w);
            let fmt = rows::fmt_for(col_w, maxg, rows::name_width(&names));
            let off = app.offset;
            for hd in &p.headers {
                rows::header(&mut body, &cx, &fmt, hd.x, 1, hd.w);
                if hd.x > 0 {
                    for yy in 1..1 + bh {
                        draw::cell(&mut body, hd.x - 2, yy, app.theme.g.vsep, app.theme.fg(app.theme.p.border));
                    }
                }
            }
            for q in &p.places {
                let host = &app.hosts[order[q.pos]];
                let y = 1 + q.y - off;
                // body rows are 1..=bh; rows must not slide under their column header
                let off_screen = y > bh || y + q.h <= 1;
                let under_header = p.level == Level::Rows && y < 2;
                if off_screen || under_header {
                    continue;
                }
                let top = y.max(1);
                hits.hosts.push((q.x, top, q.w, (y + q.h).min(bh + 1) - top, order[q.pos]));
                let sel = q.pos == sel_pos && order.len() > 1;
                let ok = !guarded(|| match p.level {
                    Level::Cards => card::card(&mut body, &cx, host, q.x, y, q.w, q.h, sel, p.gpu_cols, false),
                    Level::Compact => card::compact(&mut body, &cx, host, q.x, y, q.w, q.h, sel),
                    Level::Rows => rows::row(&mut body, &cx, host, &fmt, q.x, y, q.w, sel),
                    Level::Tiles => tiles::tile(&mut body, &cx, host, q.x, y, q.w, sel),
                    Level::Micro => tiles::micro(&mut body, &cx, host, q.x, y, q.w, sel),
                });
                if !ok {
                    failed = true;
                    draw::text(
                        &mut body,
                        q.x + 1,
                        y.max(1),
                        "render error (see --log)",
                        app.theme.fg(app.theme.p.err),
                        q.w - 2,
                    );
                }
            }
        }
        buf.merge(&body);
        if failed {
            note = "internal render error: details in --log".into();
        }
        chrome::footer(buf, app, now, w, h - 1, &note, &mut hits.keys);
        if app.help {
            chrome::help(buf, app, w, h);
        }
        hits
    };
    app.hits = hits;
}

/// The layout: with gutters between cards in the modern looks (where they
/// cost no detail), edge to edge in classic.
fn plan(app: &App, shapes: &[layout::Shape], w: i32, h: i32, fill: bool) -> layout::Plan {
    if app.theme.tabs {
        layout::plan_spaced(shapes, w, h, app.view, fill)
    } else {
        layout::plan(shapes, w, h, app.view, fill)
    }
}

/// Run one host's drawing; a bug in it must not take the whole monitor down.
fn guarded(f: impl FnOnce()) -> bool {
    panic::catch_unwind(AssertUnwindSafe(f)).is_err()
}
