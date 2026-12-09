//! Application state, key handling and the interactive event loop.

use crate::config::Settings;
use crate::model::{Conn, HostState};
use crate::spec::HostSpec;
use crate::term::Tui;
use crate::theme::Theme;
use crate::ui::{self, layout::Level, layout::ViewMode};
use crate::worker::{AppEvent, Workers};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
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

/// Process-list sort keys (largest first; PID ascending).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcSort {
    Cpu,
    Mem,
    Gpu,
    Vram,
    Pid,
}

impl ProcSort {
    pub const ALL: [ProcSort; 5] = [ProcSort::Cpu, ProcSort::Mem, ProcSort::Gpu, ProcSort::Vram, ProcSort::Pid];

    pub fn name(self) -> &'static str {
        match self {
            ProcSort::Cpu => "cpu",
            ProcSort::Mem => "mem",
            ProcSort::Gpu => "gpu",
            ProcSort::Vram => "vram",
            ProcSort::Pid => "pid",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|x| *x == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// The htop-like process list of one server.
#[derive(Clone, Debug)]
pub struct ProcView {
    pub host: usize,
    pub sort: ProcSort,
    /// selected row in the sorted list
    pub sel: usize,
    /// the selection follows this process when the list re-sorts
    pub sel_pid: Option<u32>,
    pub offset: usize,
    /// visible rows (set by the renderer; PgUp/PgDn step)
    pub page: usize,
    pub opened: Instant,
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
    pub zoom: bool,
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
    /// Open process list (htop-like view of one server).
    pub procs: Option<ProcView>,
    /// Process-list leases to start / stop: (host id, wanted).
    pub procs_ctl: Vec<(usize, bool)>,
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
            zoom: false,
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
            procs: None,
            procs_ctl: Vec::new(),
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
            AppEvent::Input(_) => Dirty::None,
            AppEvent::Signal(sig) if sig == libc::SIGCONT => {
                self.redraw = true;
                Dirty::Input
            }
            AppEvent::Signal(_) => {
                self.quit = true;
                Dirty::Input
            }
        }
    }

    /// Show the process list of `host` (stops the lease of the previous one).
    pub fn open_procs(&mut self, host: usize) {
        if host >= self.hosts.len() || self.procs.as_ref().is_some_and(|v| v.host == host) {
            return;
        }
        let sort = self.procs.as_ref().map_or(ProcSort::Cpu, |v| v.sort);
        self.close_procs();
        self.procs = Some(ProcView { host, sort, sel: 0, sel_pid: None, offset: 0, page: 10, opened: Instant::now() });
        self.procs_ctl.push((host, true));
        self.sel = host;
    }

    pub fn close_procs(&mut self) {
        if let Some(v) = self.procs.take() {
            self.procs_ctl.push((v.host, false));
        }
    }

    /// Row order (indices into the host's process list) for a sort key.
    pub fn sorted_procs(&self, host: usize, sort: ProcSort) -> Vec<usize> {
        let Some(list) = self.hosts.get(host).and_then(|h| h.procs.as_ref()) else {
            return Vec::new();
        };
        let p = &list.procs;
        let key = |i: usize| -> f64 {
            match sort {
                ProcSort::Cpu => p[i].cpu,
                ProcSort::Mem => p[i].rss,
                ProcSort::Gpu => p[i].gpu_util.unwrap_or(-1.0),
                ProcSort::Vram => p[i].gpu_mem.unwrap_or(-1.0),
                ProcSort::Pid => -(p[i].pid as f64),
            }
        };
        let mut idx: Vec<usize> = (0..p.len()).collect();
        idx.sort_by(|&a, &b| key(b).total_cmp(&key(a)).then(p[a].pid.cmp(&p[b].pid)));
        idx
    }

    fn proc_key(&mut self, code: KeyCode, now: Instant) {
        let Some((host, sort)) = self.procs.as_ref().map(|v| (v.host, v.sort)) else { return };
        match code {
            KeyCode::Esc | KeyCode::Char('t') | KeyCode::Char('T') => self.close_procs(),
            KeyCode::Char('?') | KeyCode::F(1) => self.help = true,
            KeyCode::Char('p') | KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Char('s') => {
                let next = sort.next();
                if let Some(v) = self.procs.as_mut() {
                    v.sort = next;
                }
                self.flash(format!("processes sorted by {}", next.name()));
            }
            KeyCode::Char('r') => {
                self.reconnect.push(host);
                self.flash("reconnecting");
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Right | KeyCode::Char('l') => {
                let order = self.ordered(now);
                if let Some(i) = order.iter().position(|&x| x == host) {
                    let back = matches!(code, KeyCode::Left | KeyCode::Char('h'));
                    let j = if back { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < order.len()) };
                    if let Some(j) = j {
                        self.open_procs(order[j]);
                    }
                }
            }
            nav => {
                let n = self.sorted_procs(host, sort).len() as i64;
                let Some(v) = self.procs.as_mut() else { return };
                let step = match nav {
                    KeyCode::Up | KeyCode::Char('k') => -1,
                    KeyCode::Down | KeyCode::Char('j') => 1,
                    KeyCode::PageUp => -(v.page.max(1) as i64),
                    KeyCode::PageDown => v.page.max(1) as i64,
                    KeyCode::Home => -n,
                    KeyCode::End => n,
                    _ => return,
                };
                v.sel = (v.sel as i64 + step).clamp(0, (n - 1).max(0)) as usize;
                v.sel_pid = None; // the renderer pins the newly selected process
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
            _ if self.procs.is_some() => self.proc_key(k.code, now),
            KeyCode::Char('t') | KeyCode::Char('T') => self.open_procs(self.sel),
            KeyCode::Char('?') | KeyCode::F(1) => self.help = true,
            KeyCode::Esc => self.zoom = false,
            KeyCode::Enter | KeyCode::Char('z') => self.zoom = !self.zoom && !self.hosts.is_empty(),
            KeyCode::Char('v') => {
                self.view = self.view.next();
                self.offset = 0;
                self.zoom = false;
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
        let (row, col) = if self.zoom {
            (1, 1)
        } else if self.nav.rows_per_col > 0 {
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
/// `min(interval/2, 0.5 s)`, otherwise once a second (8×/s while connecting).
pub fn run_tui(mut app: App, rx: Receiver<AppEvent>, mut workers: Workers) -> anyhow::Result<()> {
    let mut tui = Tui::enter()?;
    let result = (|| -> anyhow::Result<()> {
        let mut last = Instant::now() - Duration::from_secs(10);
        let mut dirty = Dirty::Input;
        let gap = Duration::from_secs_f64((app.settings.interval / 2.0).min(0.5));
        loop {
            let now = Instant::now();
            let period = if app.any_connecting() { Duration::from_millis(125) } else { Duration::from_secs(1) };
            let since = now - last;
            if dirty == Dirty::Input || since >= period || (dirty == Dirty::Data && since >= gap) {
                if std::mem::take(&mut app.redraw) {
                    tui.clear()?;
                }
                tui.draw(|buf, area| ui::draw(&mut app, buf, area, now))?;
                last = now;
                dirty = Dirty::None;
            }
            let due = if dirty == Dirty::Data { gap } else { period };
            let wait = due.saturating_sub(last.elapsed()).clamp(Duration::from_millis(5), Duration::from_millis(500));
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
