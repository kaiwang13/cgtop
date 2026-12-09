//! The detail view of one server: its card (GPU table, per-core strips,
//! history charts) on top and its htop-like process table right below.

use super::card::{self, Ctx};
use super::{layout, procs};
use crate::app::{App, TableHits};
use crate::data::model::{HostState, Status};
use ratatui::buffer::Buffer;
use std::time::Instant;

/// The process table keeps at least this many rows (column header + 5).
const TABLE_MIN: i32 = 6;
/// Card rows beyond its GPU table when there is room: a per-core strip and a
/// 10-row history chart (legend + 9 rows of curves).
const HISTORY: i32 = 11;
/// Most process rows a `--once` snapshot prints.
const ONCE_ROWS: i32 = 60;

/// How the detail view shares the body height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split {
    /// rows of the server card; the process table gets the rest
    pub card: i32,
    /// GPU columns of the full card; 0 = compact card (short terminals)
    pub gc: usize,
}

/// Rows the table could fill: its header plus every listed process, or a
/// short message while there is no list yet.
fn table_want(h: &HostState) -> i32 {
    h.procs.as_ref().map_or(3, |l| l.procs.len() as i32 + 1).max(3)
}

fn shows_data(h: &HostState, st: Status) -> bool {
    h.seen && !matches!(st, Status::Down(_) | Status::Connecting(_))
}

/// Share `bh` rows between the card and a table that could use `want` rows.
/// The card shows its whole GPU table whenever the table keeps `TABLE_MIN`
/// rows, and history while the table keeps 2/5 of the screen.
pub fn split(h: &HostState, st: Status, w: i32, bh: i32, want: i32) -> Split {
    let shape = card::shape(h);
    let fits = |gc| layout::card_h(&shape, gc) + TABLE_MIN <= bh;
    let gc = if fits(1) || w < layout::card_min_w(2) { 1 } else { 2 };
    if !fits(gc) {
        let card = layout::compact_h(&shape, w).min(bh - TABLE_MIN).max(3).min(bh);
        return Split { card, gc: 0 };
    }
    let base = layout::card_h(&shape, gc);
    if !shows_data(h, st) {
        return Split { card: base.min(7), gc }; // the card holds only a status message
    }
    let keep = want.min(TABLE_MIN.max(bh * 2 / 5));
    let mut extra = HISTORY.min(bh - keep - base).max(0);
    if extra < 4 {
        // too few rows for a chart (legend + 3): one per-core strip at most, so no row stays blank
        extra = extra.min(i32::from(!h.frame.cores.is_empty()));
    }
    Split { card: base + extra, gc }
}

fn split_now(app: &App, h: &HostState, w: i32, bh: i32, now: Instant) -> Split {
    split(h, h.status(now, app.settings.stale_after()), w, bh, table_want(h))
}

/// Before drawing: fit the process selection to the rows the table gets.
/// Returns the footer note.
pub fn prepare(app: &mut App, w: i32, bh: i32, now: Instant) -> String {
    let Some(d) = &app.detail else { return String::new() };
    let s = split_now(app, &app.hosts[d.host], w, bh, now);
    procs::prepare(app, (bh - s.card - 1).max(1) as usize)
}

/// Draw the card and the table; returns the table's geometry for clicks.
pub fn render(buf: &mut Buffer, cx: &Ctx, app: &App, w: i32, bh: i32) -> Option<TableHits> {
    let Some(d) = &app.detail else { return None };
    let h = &app.hosts[d.host];
    let s = split_now(app, h, w, bh, cx.now);
    if s.gc == 0 {
        card::compact(buf, cx, h, 0, 1, w, s.card, false);
    } else {
        card::card(buf, cx, h, 0, 1, w, s.card, false, s.gc, true);
    }
    procs::table(buf, cx, app, 1 + s.card, w, bh - s.card)
}

/// Body height of a `--once` snapshot: the full card and up to 60 processes.
pub fn natural_h(app: &App, now: Instant) -> i32 {
    let Some(d) = &app.detail else { return 0 };
    let h = &app.hosts[d.host];
    let base = layout::card_h(&card::shape(h), 1);
    let card = if shows_data(h, h.status(now, app.settings.stale_after())) { base + HISTORY } else { base.min(7) };
    card + table_want(h).min(ONCE_ROWS + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::demo::{self, Sim};
    use crate::data::worker::HostEvent;

    fn gpu_server() -> HostState {
        let now = Instant::now();
        let spec = demo::specs(1).remove(0);
        let mut sim = (0..64)
            .map(Sim::new)
            .find_map(|mut s| (!s.down && s.frame().gpus.len() == 8).then_some(s))
            .expect("an 8-GPU sim");
        let mut h = HostState::new(spec, now);
        h.apply(HostEvent::Hello(sim.hello("gpu01")), now, false);
        for _ in 0..5 {
            h.apply(HostEvent::Data(Box::new(sim.frame())), now, false);
        }
        h.apply(HostEvent::Procs(Box::new(sim.procs())), now, false);
        h
    }

    #[test]
    fn card_on_top_processes_below() {
        let h = gpu_server();
        let want = table_want(&h);
        assert!(want > 40, "the demo lists many processes");
        let base1 = layout::card_h(&card::shape(&h), 1);
        for w in [40, 60, 100, 160, 250] {
            for bh in 4..90 {
                let s = split(&h, Status::Up, w, bh, want);
                assert!(s.card >= 3 && s.card <= bh, "{w}x{bh}: {s:?}");
                if s.gc == 0 {
                    continue;
                }
                let base = layout::card_h(&card::shape(&h), s.gc);
                let extra = s.card - base;
                assert!(bh - s.card >= TABLE_MIN, "table squeezed at {w}x{bh}: {s:?}");
                assert!(extra <= 1 || (4..=HISTORY).contains(&extra), "blank card rows at {w}x{bh}: {s:?}");
                if bh >= base1 + TABLE_MIN {
                    assert_eq!(s.gc, 1, "one GPU column whenever it fits ({w}x{bh})");
                }
                if bh >= 45 {
                    assert_eq!(extra, HISTORY, "history charts on a tall screen ({w}x{bh})");
                    assert!(bh - s.card >= bh * 2 / 5, "processes keep 2/5 of the screen ({w}x{bh})");
                }
            }
        }
        // short terminals: a compact card keeps the table usable
        assert_eq!(split(&h, Status::Up, 100, 12, want).gc, 0);
        // wide and short: two GPU columns before giving up on the full card
        assert_eq!(split(&h, Status::Up, 160, 17, want).gc, 2);
    }

    #[test]
    fn once_snapshot_shows_everything() {
        let h = gpu_server();
        let base = layout::card_h(&card::shape(&h), 1);
        let want = table_want(&h).min(ONCE_ROWS + 1);
        let bh = base + HISTORY + want;
        let s = split(&h, Status::Up, 160, bh, table_want(&h));
        assert_eq!(s, Split { card: base + HISTORY, gc: 1 });
        assert_eq!(bh - s.card, want);
        // offline: only the status message, no blank history area
        let down = split(&h, Status::Down(Default::default()), 160, 50, want);
        assert_eq!(down.card, 7);
    }
}
