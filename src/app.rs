//! Application state, key handling and the interactive event loop.

use crate::data::config::Settings;
use crate::data::model::{Conn, HostState};
use crate::data::spec::HostSpec;
use crate::data::view;
use crate::data::worker::{HostEvent, Workers};
use crate::term::Tui;
use crate::ui::theme::Theme;
use crate::ui::{self, layout::Level, layout::ViewMode};
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Config,
    Name,
    Cpu,
    Gpu,
    Vram,
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Config, Sort::Name, Sort::Cpu, Sort::Gpu, Sort::Vram];

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.name() == s)
    }

    pub fn name(self) -> &'static str {
        match self {
            Sort::Config => "config",
            Sort::Name => "name",
            Sort::Cpu => "cpu",
            Sort::Gpu => "gpu",
            Sort::Vram => "vram",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|x| *x == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

pub use crate::data::view::ProcSort;

/// The detail view of one server: its card (history charts) and right below
/// it the htop-like process list.  Showing it starts the server's process
/// sampling; leaving it, or switching server, stops it.
#[derive(Clone, Debug)]
pub struct Detail {
    pub host: usize,
    /// selected row of the sorted process list
    pub sel: usize,
    /// the selection follows this process when the list re-sorts
    pub sel_pid: Option<u32>,
    pub offset: usize,
    /// visible process rows (set by the renderer; PgUp/PgDn step)
    pub page: usize,
}

/// Where the last frame drew what, in screen cells, so clicks find their target.
#[derive(Clone, Debug, Default)]
pub struct Hits {
    /// servers: (x, y, w, h, host id)
    pub hosts: Vec<(i32, i32, i32, i32, usize)>,
    /// footer hints that work as buttons: (x0, x1, y, key)
    pub keys: Vec<(i32, i32, i32, KeyCode)>,
    /// the process table of the detail view
    pub table: Option<TableHits>,
}

/// Geometry of the process table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableHits {
    /// row of the column header, and its sortable columns: (x0, x1, key)
    pub header_y: i32,
    pub sorts: Vec<(i32, i32, ProcSort)>,
    /// first screen row of the processes and how many rows show one
    pub top: i32,
    pub rows: i32,
}

/// Two clicks on the same server within this time open its details.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Everything the interactive loop reacts to.
#[derive(Debug)]
pub enum AppEvent {
    Host(usize, HostEvent),
    Input(Event),
    Signal(i32),
    /// The terminal took the last output: a frame held back can be drawn now.
    TermReady,
}

/// Navigation geometry of the last drawn layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct Nav {
    pub grid_cols: usize,
    /// > 0: column-major (rows level) — ←/→ jump a whole column.
    pub rows_per_col: usize,
    pub page: usize,
}

pub struct App {
    pub hosts: Vec<HostState>,
    pub settings: Arc<Settings>,
    pub theme: Theme,
    pub view: ViewMode,
    pub sort: Sort,
    /// Selected host id (index into `hosts`).
    pub sel: usize,
    pub help: bool,
    pub paused: bool,
    pub offset: i32,
    pub nav: Nav,
    pub level: Level,
    pub flash: Option<(String, Instant)>,
    pub note: String,
    pub quit: bool,
    pub suspend: bool,
    pub redraw: bool,
    pub reconnect: Vec<usize>,
    /// Detail view of one server (card + process list), if shown.
    pub detail: Option<Detail>,
    /// Process-list order; kept when switching servers.
    pub proc_sort: ProcSort,
    /// Process list in the opposite of its key's natural order.
    pub proc_rev: bool,
    /// Process-list leases to start / stop: (host id, wanted).
    pub procs_ctl: Vec<(usize, bool)>,
    /// Clickable regions of the last frame.
    pub hits: Hits,
    /// Last click on a server (for double-clicks).
    last_click: Option<(Instant, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dirty {
    None,
    Data,
    Input,
}

impl App {
    pub fn new(
        specs: Vec<HostSpec>,
        settings: Arc<Settings>,
        theme: Theme,
        view: ViewMode,
        sort: Sort,
        note: String,
    ) -> Self {
        let now = Instant::now();
        App {
            hosts: specs.into_iter().map(|s| HostState::new(s, now)).collect(),
            settings,
            theme,
            view,
            sort,
            sel: 0,
            help: false,
            paused: false,
            offset: 0,
            nav: Nav { grid_cols: 1, rows_per_col: 0, page: 1 },
            level: Level::Cards,
            flash: None,
            note,
            quit: false,
            suspend: false,
            redraw: false,
            reconnect: Vec::new(),
            detail: None,
            proc_sort: ProcSort::Cpu,
            proc_rev: false,
            procs_ctl: Vec::new(),
            hits: Hits::default(),
            last_click: None,
        }
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), Instant::now() + Duration::from_millis(2500)));
    }

    pub fn flash_text(&self, now: Instant) -> Option<&str> {
        self.flash.as_ref().filter(|(_, until)| now < *until).map(|(m, _)| m.as_str())
    }

    pub fn any_connecting(&self) -> bool {
        self.hosts.iter().any(|h| matches!(h.conn, Conn::Connecting { .. }))
    }

    /// Host ids in display order.
    pub fn ordered(&self, now: Instant) -> Vec<usize> {
        let mut ids: Vec<usize> = (0..self.hosts.len()).collect();
        match self.sort {
            Sort::Config => return ids,
            Sort::Name => {
                ids.sort_by_cached_key(|&i| self.hosts[i].titles().0.to_lowercase());
                return ids;
            }
            _ => {}
        }
        // live hosts first (stable sort keeps config order among equals)
        let stale = self.settings.stale_after();
        let keys: Vec<(bool, f64)> = self
            .hosts
            .iter()
            .map(|h| {
                let dead = !(h.seen && h.status(now, stale).is_live());
                let k = match self.sort {
                    Sort::Cpu => -h.frame.cpu.unwrap_or(0.0),
                    Sort::Gpu => -(h.idle_gpus(&self.settings) as f64) * 1000.0 + h.gpu_util_avg().unwrap_or(100.0),
                    _ => {
                        let (u, t) = h.vram();
                        u - t
                    }
                };
                (dead, k)
            })
            .collect();
        ids.sort_by(|&a, &b| keys[a].0.cmp(&keys[b].0).then(keys[a].1.total_cmp(&keys[b].1)));
        ids
    }

    pub fn handle(&mut self, ev: AppEvent, now: Instant) -> Dirty {
        match ev {
            AppEvent::Host(id, he) => {
                if let Some(h) = self.hosts.get_mut(id) {
                    h.apply(he, now, self.paused);
                }
                Dirty::Data
            }
            AppEvent::Input(Event::Key(k)) => {
                self.on_key(k, now);
                Dirty::Input
            }
            AppEvent::Input(Event::Resize(..)) => Dirty::Input,
            AppEvent::Input(Event::Mouse(m)) => self.on_mouse(m, now),
            AppEvent::Input(_) => Dirty::None,
            AppEvent::Signal(sig) if sig == libc::SIGCONT => {
                self.redraw = true;
                Dirty::Input
            }
            AppEvent::Signal(_) => {
                self.quit = true;
                Dirty::Input
            }
            AppEvent::TermReady => Dirty::None,
        }
    }

    /// Show the details of `host`: its card and process list.  The process
    /// sampling lease moves over from the server shown before.
    pub fn open_detail(&mut self, host: usize) {
        if host >= self.hosts.len() || self.detail.as_ref().is_some_and(|d| d.host == host) {
            return;
        }
        self.close_detail();
        self.detail = Some(Detail { host, sel: 0, sel_pid: None, offset: 0, page: 10 });
        self.procs_ctl.push((host, true));
        self.sel = host;
    }

    pub fn close_detail(&mut self) {
        if let Some(d) = self.detail.take() {
            self.procs_ctl.push((d.host, false));
        }
    }

    /// Row order (indices into the host's process list) in the current sort.
    pub fn sorted_procs(&self, host: usize) -> Vec<usize> {
        let list = self.hosts.get(host).and_then(|h| h.procs.as_ref());
        list.map(|l| view::sort_procs(l, self.proc_sort, self.proc_rev)).unwrap_or_default()
    }

    /// Sort the processes by `sort`; choosing the current key again reverses it.
    pub fn sort_procs_by(&mut self, sort: ProcSort) {
        if sort == self.proc_sort {
            self.proc_rev = !self.proc_rev;
        } else {
            (self.proc_sort, self.proc_rev) = (sort, false);
        }
        self.flash_sort();
    }

    /// After a sort change: show the top of the list (data refreshes keep
    /// following the selected process instead), and say how it is sorted.
    fn flash_sort(&mut self) {
        if let Some(d) = self.detail.as_mut() {
            (d.sel, d.sel_pid, d.offset) = (0, None, 0);
        }
        let way = if self.proc_sort.descending() != self.proc_rev { "descending" } else { "ascending" };
        self.flash(format!("processes by {}, {way}", self.proc_sort.name()));
    }

    /// Clicks select (a double-click opens a server's details; in the process
    /// table a header sorts, a row selects); the wheel scrolls; footer hints
    /// are buttons.
    pub fn on_mouse(&mut self, m: MouseEvent, now: Instant) -> Dirty {
        let (x, y) = (m.column as i32, m.row as i32);
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(x, y, now),
            MouseEventKind::ScrollDown => self.wheel(KeyCode::Down, now),
            MouseEventKind::ScrollUp => self.wheel(KeyCode::Up, now),
            _ => return Dirty::None,
        }
        Dirty::Input
    }

    fn click(&mut self, x: i32, y: i32, now: Instant) {
        if self.help {
            self.help = false;
            return;
        }
        let button = self.hits.keys.iter().find(|&&(x0, x1, ky, _)| ky == y && (x0..x1).contains(&x));
        if let Some(&(.., code)) = button {
            return self.on_key(KeyEvent::from(code), now);
        }
        if let Some(t) = &self.hits.table {
            let sort = (y == t.header_y).then(|| t.sorts.iter().find(|s| (s.0..s.1).contains(&x)).map(|s| s.2));
            let row = (t.top..t.top + t.rows).contains(&y).then(|| (y - t.top) as usize);
            if let Some(Some(sort)) = sort {
                self.sort_procs_by(sort);
            } else if let (Some(row), Some(d)) = (row, self.detail.as_mut()) {
                d.sel = d.offset + row;
                d.sel_pid = None; // the renderer pins the newly selected process
            }
            return;
        }
        let at = |&&(hx, hy, hw, hh, _): &&(i32, i32, i32, i32, usize)| {
            (hx..hx + hw).contains(&x) && (hy..hy + hh).contains(&y)
        };
        let Some(&(.., id)) = self.hits.hosts.iter().find(at) else { return };
        let double = self.last_click.is_some_and(|(t, h)| h == id && now.saturating_duration_since(t) <= DOUBLE_CLICK);
        self.sel = id;
        if double {
            self.last_click = None;
            self.open_detail(id);
        } else {
            self.last_click = Some((now, id));
        }
    }

    /// The wheel moves the selection: three processes in the details, one
    /// server in the overview.
    fn wheel(&mut self, code: KeyCode, now: Instant) {
        if self.help {
            return;
        }
        if self.detail.is_some() {
            for _ in 0..3 {
                self.detail_key(code, now);
            }
        } else {
            self.navigate(code, now);
        }
    }

    fn detail_key(&mut self, code: KeyCode, now: Instant) {
        let Some(host) = self.detail.as_ref().map(|d| d.host) else { return };
        match code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('z') => self.close_detail(),
            KeyCode::Char('?') | KeyCode::F(1) => self.help = true,
            KeyCode::Char('p') | KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Char('s') => {
                (self.proc_sort, self.proc_rev) = (self.proc_sort.next(), false);
                self.flash_sort();
            }
            KeyCode::Char('i') | KeyCode::Char('I') => {
                self.proc_rev = !self.proc_rev;
                self.flash_sort();
            }
            KeyCode::Char('r') => {
                self.reconnect.push(host);
                self.flash(format!("reconnecting {}", self.hosts[host].titles().0));
            }
            KeyCode::Left
            | KeyCode::Char('h')
            | KeyCode::BackTab
            | KeyCode::Right
            | KeyCode::Char('l')
            | KeyCode::Tab => {
                let order = self.ordered(now);
                if let Some(i) = order.iter().position(|&x| x == host) {
                    let back = matches!(code, KeyCode::Left | KeyCode::Char('h') | KeyCode::BackTab);
                    let j = if back { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < order.len()) };
                    if let Some(j) = j {
                        self.open_detail(order[j]);
                    }
                }
            }
            nav => {
                let n = self.sorted_procs(host).len() as i64;
                let Some(d) = self.detail.as_mut() else { return };
                let step = match nav {
                    KeyCode::Up | KeyCode::Char('k') => -1,
                    KeyCode::Down | KeyCode::Char('j') => 1,
                    KeyCode::PageUp => -(d.page.max(1) as i64),
                    KeyCode::PageDown => d.page.max(1) as i64,
                    KeyCode::Home => -n,
                    KeyCode::End => n,
                    _ => return,
                };
                d.sel = (d.sel as i64 + step).clamp(0, (n - 1).max(0)) as usize;
                d.sel_pid = None; // the renderer pins the newly selected process
            }
        }
    }

    pub fn on_key(&mut self, k: KeyEvent, now: Instant) {
        if k.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('z') if ctrl => self.suspend = true,
            KeyCode::Char('l') if ctrl => self.redraw = true,
            KeyCode::Char('q') | KeyCode::Char('Q') => self.quit = true,
            _ if self.help => self.help = false, // any other key closes the help
            _ if self.detail.is_some() => self.detail_key(k.code, now),
            KeyCode::Char('?') | KeyCode::F(1) => self.help = true,
            KeyCode::Enter | KeyCode::Char('z') => self.open_detail(self.sel),
            KeyCode::Char('v') => {
                self.view = self.view.next();
                self.offset = 0;
                self.flash(format!("view: {}", self.view.name()));
            }
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                self.flash(format!("sort: {}", self.sort.name()));
            }
            KeyCode::Char('p') | KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Char('r') => {
                let down: Vec<usize> =
                    (0..self.hosts.len()).filter(|&i| matches!(self.hosts[i].conn, Conn::Down { .. })).collect();
                let targets = if down.is_empty() { vec![self.sel] } else { down };
                let msg = match targets.as_slice() {
                    [one] => format!("reconnecting {}", self.hosts.get(*one).map(|h| h.titles().0).unwrap_or_default()),
                    many => format!("reconnecting {} hosts", many.len()),
                };
                self.reconnect.extend(targets);
                self.flash(msg);
            }
            code => self.navigate(code, now),
        }
    }

    fn navigate(&mut self, code: KeyCode, now: Instant) {
        let order = self.ordered(now);
        let n = order.len() as i64;
        if n == 0 {
            return;
        }
        let i = order.iter().position(|&x| x == self.sel).unwrap_or(0) as i64;
        let (row, col) = if self.nav.rows_per_col > 0 {
            (1, self.nav.rows_per_col as i64)
        } else {
            (self.nav.grid_cols.max(1) as i64, 1)
        };
        let step = match code {
            KeyCode::Left | KeyCode::Char('h') => -col,
            KeyCode::Right | KeyCode::Char('l') => col,
            KeyCode::Up | KeyCode::Char('k') => -row,
            KeyCode::Down | KeyCode::Char('j') => row,
            KeyCode::Tab => 1,
            KeyCode::BackTab => -1,
            KeyCode::Home => -n,
            KeyCode::End => n,
            KeyCode::PageUp => -(self.nav.page.max(1) as i64),
            KeyCode::PageDown => self.nav.page.max(1) as i64,
            _ => return,
        };
        self.sel = order[(i + step).clamp(0, n - 1) as usize];
    }
}

/// Interactive loop: render on input immediately, on data at most every
/// `min(interval/2, 0.5 s)`, otherwise once a second (8×/s while connecting) —
/// whenever the terminal is ready for a frame; until then events keep being
/// handled and the next frame shows the state of that moment.  `wake` must
/// deliver an `AppEvent::TermReady` (it is called when the terminal took a
/// frame or answered for one).
pub fn run_tui(
    mut app: App,
    rx: Receiver<AppEvent>,
    mut workers: Workers,
    mouse: bool,
    wake: impl Fn() + Send + 'static,
) -> anyhow::Result<()> {
    let mut tui = Tui::enter(mouse, wake)?;
    let result = (|| -> anyhow::Result<()> {
        let mut last = Instant::now() - Duration::from_secs(10);
        let mut dirty = Dirty::Input;
        let gap = Duration::from_secs_f64((app.settings.interval / 2.0).min(0.5));
        loop {
            let now = Instant::now();
            let period = if app.any_connecting() { Duration::from_millis(125) } else { Duration::from_secs(1) };
            let since = now - last;
            let mut held = false;
            if dirty == Dirty::Input || since >= period || (dirty == Dirty::Data && since >= gap) {
                if std::mem::take(&mut app.redraw) {
                    tui.clear();
                }
                if tui.draw(|buf, area| ui::draw(&mut app, buf, area, now))? {
                    last = now;
                    dirty = Dirty::None;
                } else {
                    // the terminal is still taking the previous frame (slow, or not
                    // reading at all): keep handling events; TermReady brings us back
                    held = true;
                    dirty = dirty.max(Dirty::Data);
                }
            }
            let due = if dirty == Dirty::Data { gap } else { period };
            let wait = if held {
                Duration::from_millis(500)
            } else {
                due.saturating_sub(last.elapsed()).clamp(Duration::from_millis(5), Duration::from_millis(500))
            };
            match rx.recv_timeout(wait) {
                Ok(ev) => {
                    dirty = dirty.max(app.handle(ev, Instant::now()));
                    for ev in rx.try_iter().take(10_000) {
                        dirty = dirty.max(app.handle(ev, Instant::now()));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            for id in app.reconnect.drain(..) {
                workers.reconnect(id);
            }
            for (id, on) in app.procs_ctl.drain(..) {
                workers.set_procs(id, on);
            }
            if app.quit {
                break;
            }
            if std::mem::take(&mut app.suspend) {
                tui.suspend()?;
                dirty = Dirty::Input;
            }
        }
        Ok(())
    })();
    drop(tui); // restore the terminal first: the user gets the shell back at once
    workers.shutdown();
    result
}
