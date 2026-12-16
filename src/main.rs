use anyhow::{Context, Result, anyhow, bail};
use cgtop::app::AppEvent;
use cgtop::app::{self, App, Sort};
use cgtop::data::config::{EXAMPLE_CONFIG, FileConfig, Settings, config_dir};
use cgtop::data::model::Conn;
use cgtop::data::spec::{self, HostSpec};
use cgtop::data::worker::{Sink, Workers};
use cgtop::data::{collector, demo};
use cgtop::ui::theme::{ColorMode, Look, Theme, detect_mode};
use cgtop::ui::{self, layout::ViewMode};
use cgtop::{logf, logx, snapshot, term};
use clap::Parser;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const AFTER_HELP: &str = "\
Host syntax:  [name=]target [extra ssh args]
  target is anything ssh accepts: an IP, user@host, host:port, an alias from
  ~/.ssh/config — or `local` for this machine without SSH.

Hosts are taken from (first match): the command line / -f / -S, $CGTOP_HOSTS,
`hosts` or `hosts_file` in ~/.config/cgtop/config.toml, ~/.config/cgtop/hosts.

Examples:
  cgtop 10.0.0.11 10.0.0.12        watch two servers
  cgtop -f ~/lab.hosts             hosts from a file
  cgtop -S 'gpu*'                  Host aliases from ~/.ssh/config
  cgtop --demo 40                  try the UI with 40 simulated servers
  cgtop --once --view rows         print a snapshot (scripts, reports)
  cgtop --example-config > ~/.config/cgtop/config.toml

SSH runs with BatchMode=yes (never prompts): use keys / ssh-agent, or an
open ControlMaster connection for hosts that need a password or 2FA.";

/// Live CPU, RAM, /dev/shm, GPU and VRAM of every server — all on one screen.
#[derive(Parser, Debug)]
#[command(name = "cgtop", version, after_help = AFTER_HELP)]
struct Cli {
    /// Servers to watch: [name=][user@]host[:port] | ssh-config alias | local
    #[arg(value_name = "HOST")]
    hosts: Vec<String>,
    /// Read servers from FILE (one per line, # comments)
    #[arg(short = 'f', long, value_name = "FILE")]
    file: Option<PathBuf>,
    /// Config file [default: ~/.config/cgtop/config.toml]
    #[arg(short = 'c', long, value_name = "FILE")]
    config: Option<PathBuf>,
    /// Add Host aliases from ~/.ssh/config (comma-separated globs, default all)
    #[arg(short = 'S', long = "ssh-config", value_name = "GLOB", num_args = 0..=1, default_missing_value = "*")]
    ssh_config: Option<String>,
    /// Sampling interval in seconds [default: 1]
    #[arg(short = 'n', long, value_name = "SEC")]
    interval: Option<f64>,
    /// Extra `ssh -o` option, repeatable (e.g. StrictHostKeyChecking=accept-new)
    #[arg(short = 'o', long = "ssh-option", value_name = "OPT")]
    ssh_option: Vec<String>,
    /// SSH connect timeout in seconds [default: 6]
    #[arg(long, value_name = "SEC")]
    connect_timeout: Option<u64>,
    /// Initial view [default: auto = most detail that fits every server]
    #[arg(long, value_parser = ["auto", "cards", "compact", "rows", "table", "tiles"])]
    view: Option<String>,
    /// Initial sort order [default: config]
    #[arg(long, value_parser = ["config", "name", "cpu", "gpu", "vram"])]
    sort: Option<String>,
    /// Colour mode [default: auto]
    #[arg(long, value_parser = ["auto", "truecolor", "256", "16", "none"])]
    color: Option<String>,
    /// Look: dark (default), light, or classic (the original rainbow gauges); [theme] in the
    /// config overrides any colour
    #[arg(long, value_parser = ["dark", "light", "classic"])]
    theme: Option<String>,
    /// ASCII-only glyphs (unusual fonts / terminals)
    #[arg(long)]
    ascii: bool,
    /// No mouse (keeps the terminal's own text selection)
    #[arg(long)]
    no_mouse: bool,
    /// Simulate N servers (default 6): try the UI without any server
    #[arg(long, value_name = "N", num_args = 0..=1, default_missing_value = "6")]
    demo: Option<usize>,
    /// Start in the details of the N-th server (1-based): its history and
    /// processes. With --once: print them
    #[arg(long, value_name = "N")]
    zoom: Option<usize>,
    /// Print one snapshot to stdout and exit
    #[arg(long)]
    once: bool,
    /// With --once: render at WIDTHxHEIGHT instead of the terminal width
    #[arg(long, value_name = "WxH", value_parser = parse_size)]
    size: Option<(u16, u16)>,
    /// With --once: seconds to wait for data at most
    #[arg(long, value_name = "SEC", default_value_t = 8.0)]
    wait: f64,
    /// Append diagnostics (connections, errors) to FILE
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,
    /// Print an example config file and exit
    #[arg(long)]
    example_config: bool,
    #[arg(long, hide = true)]
    force_sh: bool,
    #[arg(long, hide = true)]
    print_bootstrap: bool,
}

fn parse_size(s: &str) -> Result<(u16, u16), String> {
    let (w, h) = s.split_once(['x', 'X']).ok_or("expected WIDTHxHEIGHT, e.g. 160x45")?;
    let w: u16 = w.parse().map_err(|_| "bad width")?;
    let h: u16 = h.parse().map_err(|_| "bad height")?;
    if w < 20 || h < 5 {
        return Err("size too small (min 20x5)".into());
    }
    Ok((w, h))
}

fn main() -> ExitCode {
    term::install_panic_hook();
    let cli = Cli::parse();
    match std::panic::catch_unwind(|| run(cli)) {
        Ok(Ok(code)) => code,
        Ok(Err(e)) => {
            logf!("exit: {e:#}");
            // a terminal that stopped reading would block the message forever
            if term::restore() {
                eprintln!("cgtop: {e:#}");
            }
            ExitCode::from(1)
        }
        Err(_) => {
            let msg = term::PANIC_MSG.lock().ok().and_then(|m| m.clone()).unwrap_or_default();
            if term::restore() {
                eprintln!("cgtop: internal error — please report it.\n{msg}");
            }
            ExitCode::from(101)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    if cli.example_config {
        print!("{EXAMPLE_CONFIG}");
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(p) = &cli.log {
        logx::init(p).with_context(|| format!("cannot open log file {}", p.display()))?;
    }
    let cfg_path = cli.config.clone().or_else(|| Some(config_dir().join("config.toml")).filter(|p| p.exists()));
    let fc = match &cfg_path {
        Some(p) => FileConfig::load(p).map_err(|e| anyhow!(e))?,
        None => FileConfig::default(),
    };
    let interval = cli.interval.or(fc.interval).unwrap_or(1.0);
    if !(0.2..=3600.0).contains(&interval) {
        bail!("interval must be between 0.2 and 3600 seconds");
    }
    let settings = Arc::new(Settings {
        interval,
        connect_timeout: cli.connect_timeout.or(fc.connect_timeout).unwrap_or(6).clamp(1, 300),
        ssh_options: fc.ssh_options.iter().chain(&cli.ssh_option).cloned().collect(),
        force_sh: cli.force_sh,
        idle_util: fc.idle_gpu_util.unwrap_or(10.0),
        idle_mem: fc.idle_gpu_mem.unwrap_or(5.0),
    });
    if cli.print_bootstrap {
        std::io::stdout().write_all(&collector::bootstrap(settings.interval, settings.force_sh))?;
        return Ok(ExitCode::SUCCESS);
    }
    let view_s = cli.view.clone().or(fc.view.clone()).unwrap_or_else(|| "auto".into());
    let view = ViewMode::parse(&view_s).ok_or_else(|| anyhow!("unknown view {view_s:?}"))?;
    let sort_s = cli.sort.clone().or(fc.sort.clone()).unwrap_or_else(|| "config".into());
    let sort = Sort::parse(&sort_s).ok_or_else(|| anyhow!("unknown sort {sort_s:?}"))?;
    let color = cli.color.clone().or(fc.color.clone()).unwrap_or_else(|| "auto".into());
    let mode = if cli.once && color == "auto" && !std::io::stdout().is_terminal() {
        ColorMode::Mono
    } else {
        detect_mode(&color)
    };
    let mut tc = fc.theme.clone();
    if let Some(preset) = &cli.theme {
        tc.preset = Some(preset.clone());
    }
    let look = Look::from_config(&tc).map_err(|e| anyhow!("[theme] in config: {e}"))?;
    let theme = Theme::with(mode, cli.ascii || fc.ascii.unwrap_or(false), look);
    if !cli.once && !(std::io::stdin().is_terminal() && std::io::stdout().is_terminal()) {
        bail!("needs an interactive terminal (use --once for a one-shot snapshot)");
    }

    let (specs, note) = match cli.demo {
        Some(n) => (demo::specs(n.clamp(1, 5000)), String::new()),
        None => resolve_hosts(&cli, &fc)?,
    };
    logf!("start: {} hosts, interval {}s, view {}", specs.len(), settings.interval, view.name());
    let (tx, rx) = mpsc::channel::<AppEvent>();
    let sink: Sink = {
        let tx = tx.clone();
        Arc::new(move |id, ev| tx.send(AppEvent::Host(id, ev)).is_ok())
    };
    let workers = if cli.demo.is_some() {
        demo::spawn(&specs, &settings, &sink)
    } else {
        Workers::spawn(&specs, &settings, &sink)
    };
    drop(sink);
    let mut app = App::new(specs, settings, theme, view, sort, note);
    if let Some(n) = cli.zoom.filter(|&n| n >= 1) {
        app.open_detail((n - 1).min(app.hosts.len().saturating_sub(1)));
    }
    if cli.once {
        drop(tx);
        return run_once(app, rx, workers, cli.wait, cli.size);
    }
    spawn_input(tx.clone());
    spawn_signals(tx.clone())?;
    let wake = move || {
        let _ = tx.send(AppEvent::TermReady);
    };
    app::run_tui(app, rx, workers, !cli.no_mouse && fc.mouse.unwrap_or(true), wake)?;
    Ok(ExitCode::SUCCESS)
}

fn resolve_hosts(cli: &Cli, fc: &FileConfig) -> Result<(Vec<HostSpec>, String)> {
    let parse = |s: &str| spec::parse(s).map_err(|e| anyhow!(e));
    let load = |p: &std::path::Path| spec::load_hosts_file(p).map_err(|e| anyhow!(e));
    let mut specs = Vec::new();
    if let Some(f) = &cli.file {
        specs.extend(load(f)?);
    }
    if let Some(globs) = &cli.ssh_config {
        for alias in spec::ssh_config_aliases(globs) {
            specs.push(parse(&alias)?);
        }
    }
    for h in &cli.hosts {
        specs.push(parse(h)?);
    }
    if specs.is_empty() {
        if let Some(p) = std::env::var_os("CGTOP_HOSTS").filter(|v| !v.is_empty()) {
            specs = load(std::path::Path::new(&p))?;
        } else if !fc.hosts.is_empty() {
            specs = fc.hosts.iter().map(|h| parse(h)).collect::<Result<_>>()?;
        } else if let Some(hf) = &fc.hosts_file {
            specs = load(std::path::Path::new(&spec::expand_tilde(hf)))?;
        } else if config_dir().join("hosts").exists() {
            specs = load(&config_dir().join("hosts"))?;
        }
    }
    let mut note = String::new();
    if specs.is_empty() {
        specs.push(HostSpec::local(None));
        note = "no servers configured: showing this machine (see --help)".into();
    }
    spec::resolve_addresses(&mut specs);
    Ok((specs, note))
}

/// Keys and mouse go to the app; a terminal that went away counts as SIGHUP.
fn spawn_input(tx: mpsc::Sender<AppEvent>) {
    let gone = tx.clone();
    cgtop::input::spawn(
        move |ev| tx.send(AppEvent::Input(ev)).is_ok(),
        move || {
            let _ = gone.send(AppEvent::Signal(libc::SIGHUP));
        },
    );
}

fn spawn_signals(tx: mpsc::Sender<AppEvent>) -> Result<()> {
    use signal_hook::consts::{SIGCONT, SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGWINCH};
    let mut signals = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP, SIGINT, SIGQUIT, SIGCONT, SIGWINCH])?;
    std::thread::Builder::new().name("ct-signals".into()).spawn(move || {
        for sig in signals.forever() {
            let ev = if sig == SIGWINCH {
                let (w, h) = ratatui::crossterm::terminal::size().unwrap_or_default();
                AppEvent::Input(ratatui::crossterm::event::Event::Resize(w, h))
            } else {
                AppEvent::Signal(sig)
            };
            if tx.send(ev).is_err() {
                break;
            }
        }
    })?;
    Ok(())
}

fn run_once(
    mut app: App,
    rx: Receiver<AppEvent>,
    mut workers: Workers,
    wait: f64,
    size: Option<(u16, u16)>,
) -> Result<ExitCode> {
    let deadline = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
    for (id, on) in app.procs_ctl.drain(..) {
        workers.set_procs(id, on);
    }
    loop {
        let procs_ready = app.detail.as_ref().is_none_or(|d| {
            let h = &app.hosts[d.host];
            h.procs.is_some()
                || matches!(h.conn, Conn::Down { .. })
                || (!h.hello.host.is_empty() && h.hello.py.is_empty())
        });
        let settled = procs_ready && app.hosts.iter().all(|h| h.seen || matches!(h.conn, Conn::Down { .. }));
        if settled || Instant::now() >= deadline {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(ev) => {
                app.handle(ev, Instant::now());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for ev in rx.try_iter() {
        app.handle(ev, Instant::now());
    }
    let (w, h) = match size {
        Some(s) => s,
        None => {
            let w = ratatui::crossterm::terminal::size()
                .map(|s| s.0)
                .ok()
                .or_else(|| std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()))
                .unwrap_or(120)
                .max(40);
            (w, ui::natural_height(&app, w))
        }
    };
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    ui::draw(&mut app, &mut buf, area, Instant::now());
    let out = if app.theme.mode == ColorMode::Mono { snapshot::plain(&buf) } else { snapshot::ansi(&buf) };
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(out.as_bytes())?;
    stdout.flush()?;
    workers.shutdown();
    Ok(ExitCode::SUCCESS)
}
