//! One supervisor thread per host: runs `ssh host 'sh -s'`, feeds it the
//! collector, turns its output into events, and keeps the session alive.
//!
//! Reliability rules:
//! * every host is isolated (own thread, own process group, panics caught);
//! * back-off 1 → 30 s with jitter, reset after data / a long healthy session;
//! * watchdog: no response, or no data for `dead_after`, kills the session;
//!   SIGTERM is escalated to SIGKILL after 3 s (stopped / wedged processes);
//! * the collector's stdin is held open; closing it makes the remote side exit.

use crate::data::collector;
use crate::data::config::Settings;
use crate::data::protocol::{self, Hello, Msg};
use crate::data::spec::HostSpec;
use crate::logf;
use crate::util::Rng;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{self, AssertUnwindSafe};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum HostEvent {
    Connecting,
    Hello(Hello),
    Data(Box<protocol::Frame>),
    Down { error: String, retry_in: Duration },
    Procs(Box<protocol::ProcList>),
}

/// Where workers report.  Returns `false` once nobody listens any more (the
/// worker then shuts down).  The app decides how events travel (a channel, a
/// test vector…), so the data layer needs no UI or terminal types.
pub type Sink = Arc<dyn Fn(usize, HostEvent) -> bool + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctl {
    Reconnect,
    Shutdown,
    /// Process list wanted (lease renewed every 5 s) or not.
    Procs(bool),
}

pub struct Worker {
    pub ctl: Sender<Ctl>,
    pub pid: Arc<AtomicI32>,
    pub join: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct Workers(pub Vec<Worker>);

const BACKOFF: [f64; 6] = [1.0, 2.0, 4.0, 8.0, 15.0, 30.0];

/// A session that has not produced data yet is only recycled after this long:
/// some servers take a minute to log in (NFS home directories, heavy shell rc
/// files).  Dead links are still caught much sooner by ssh's keep-alives.
const SLOW_LOGIN_GRACE: u64 = 180;

impl Workers {
    pub fn spawn(specs: &[HostSpec], settings: &Arc<Settings>, sink: &Sink) -> Workers {
        let boot: Arc<[u8]> = collector::bootstrap(settings.interval, settings.force_sh).into();
        Workers(
            specs
                .iter()
                .enumerate()
                .map(|(id, spec)| {
                    let (ctl, ctl_rx) = mpsc::channel();
                    let pid = Arc::new(AtomicI32::new(0));
                    let (spec, settings, sink, pid2, boot) =
                        (spec.clone(), settings.clone(), sink.clone(), pid.clone(), boot.clone());
                    let join = thread::Builder::new()
                        .name(format!("ct-host-{id}"))
                        .spawn(move || supervise(id, &spec, &settings, &sink, &ctl_rx, &pid2, &boot))
                        .ok();
                    Worker { ctl, pid, join }
                })
                .collect(),
        )
    }

    pub fn set_procs(&self, id: usize, on: bool) {
        if let Some(w) = self.0.get(id) {
            let _ = w.ctl.send(Ctl::Procs(on));
        }
    }

    pub fn reconnect(&self, id: usize) {
        if let Some(w) = self.0.get(id) {
            let _ = w.ctl.send(Ctl::Reconnect);
        }
    }

    /// Stop every session: polite SIGTERM, then SIGKILL after a grace period.
    pub fn shutdown(&mut self) {
        for w in &self.0 {
            let _ = w.ctl.send(Ctl::Shutdown);
            signal_group(w.pid.load(Ordering::SeqCst), libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline && self.0.iter().any(|w| w.join.as_ref().is_some_and(|j| !j.is_finished())) {
            thread::sleep(Duration::from_millis(20));
        }
        for w in &self.0 {
            signal_group(w.pid.load(Ordering::SeqCst), libc::SIGKILL);
        }
    }
}

fn signal_group(pid: i32, sig: i32) {
    if pid > 0 {
        // SAFETY: plain syscall; the child is its own session/process-group leader.
        unsafe {
            libc::killpg(pid, sig);
        }
    }
}

/// The ssh (or local sh) command line for a host.
pub fn argv(spec: &HostSpec, s: &Settings) -> Vec<String> {
    if spec.local {
        return vec!["sh".into(), "-s".into()];
    }
    let mut a: Vec<String> = ["ssh", "-T", "-x", "-a"].iter().map(|x| x.to_string()).collect();
    for o in [
        "BatchMode=yes".to_string(),
        format!("ConnectTimeout={}", s.connect_timeout),
        // tolerant: some servers take a minute to authenticate (NFS-backed home
        // directories) and send no keep-alive replies meanwhile; dead links in
        // established sessions are caught by our own data watchdog anyway
        "ServerAliveInterval=15".into(),
        "ServerAliveCountMax=8".into(),
        "ClearAllForwardings=yes".into(),
        "PermitLocalCommand=no".into(),
        "LogLevel=ERROR".into(),
    ]
    .into_iter()
    .chain(s.ssh_options.iter().cloned())
    {
        a.push("-o".into());
        a.push(o);
    }
    if let Some(u) = &spec.user {
        a.extend(["-l".into(), u.clone()]);
    }
    if let Some(p) = spec.port {
        a.extend(["-p".into(), p.to_string()]);
    }
    a.extend(spec.ssh_args.iter().cloned());
    a.push(spec.host.clone());
    a.push("sh -s".into());
    a
}

struct Outcome {
    error: String,
    healthy: bool,
    user_reconnect: bool,
    shutdown: bool,
}

fn supervise(id: usize, spec: &HostSpec, s: &Settings, sink: &Sink, ctl: &Receiver<Ctl>, pid: &AtomicI32, boot: &[u8]) {
    let mut fails: usize = 0;
    let mut procs_on = false; // survives reconnects
    let mut rng = Rng::new(Rng::seeded().next_u64() ^ id as u64);
    loop {
        let out = panic::catch_unwind(AssertUnwindSafe(|| session(id, spec, s, sink, ctl, pid, boot, &mut procs_on)))
            .unwrap_or_else(|p| {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|x| x.to_string()))
                    .unwrap_or_default();
                logf!("{}: internal error (recovered): {msg}", spec.name);
                signal_group(pid.swap(0, Ordering::SeqCst), libc::SIGKILL);
                Outcome {
                    error: format!("internal error: {msg}"),
                    healthy: false,
                    user_reconnect: false,
                    shutdown: false,
                }
            });
        if out.shutdown {
            break;
        }
        if out.user_reconnect {
            fails = 0;
            continue;
        }
        fails = if out.healthy { 1 } else { fails + 1 };
        let delay = Duration::from_secs_f64(BACKOFF[fails.min(BACKOFF.len()) - 1] * rng.range(0.85, 1.15));
        logf!("{}: down: {} (retry in {:.1}s)", spec.name, out.error, delay.as_secs_f64());
        if !sink(id, HostEvent::Down { error: out.error, retry_in: delay }) {
            break;
        }
        let until = Instant::now() + delay;
        loop {
            match ctl.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Ctl::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Ctl::Reconnect) => {
                    fails = 0;
                    break;
                }
                Ok(Ctl::Procs(on)) => procs_on = on,
                Err(RecvTimeoutError::Timeout) => break,
            }
        }
    }
}

/// Process-list lease command to the collector (`P1` renew / `P0` stop).
fn lease(stdin: &mut Option<ChildStdin>, on: bool) {
    if let Some(w) = stdin.as_mut() {
        let _ = w.write_all(if on { b"P1\n" } else { b"P0\n" }).and_then(|_| w.flush());
    }
}

#[allow(clippy::too_many_arguments)]
fn session(
    id: usize,
    spec: &HostSpec,
    s: &Settings,
    sink: &Sink,
    ctl: &Receiver<Ctl>,
    pid: &AtomicI32,
    boot: &[u8],
    procs_on: &mut bool,
) -> Outcome {
    let failed = |error: String| Outcome { error, healthy: false, user_reconnect: false, shutdown: false };
    if !sink(id, HostEvent::Connecting) {
        return Outcome { shutdown: true, ..failed(String::new()) };
    }
    let started = Instant::now();
    let args = argv(spec, s);
    let mut cmd = Command::new(&args[0]);
    cmd.args(&args[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // SAFETY: setsid() is async-signal-safe.  Own session: no controlling tty
    // (ssh can never prompt) and one killpg() reaps ProxyCommand helpers too.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child: Child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return failed(format!("cannot run {}: {e}", args[0])),
    };
    let child_pid = child.id() as i32;
    pid.store(child_pid, Ordering::SeqCst);
    logf!("{}: connecting (pid {child_pid}): {}", spec.name, args.join(" "));

    // Hold stdin for the whole session: EOF tells the collector to exit.
    let mut stdin = child.stdin.take();
    if let Some(w) = stdin.as_mut() {
        let _ = w.write_all(boot).and_then(|_| w.flush());
    }
    let (ltx, lrx) = mpsc::channel::<Option<Vec<u8>>>();
    if let Some(out) = child.stdout.take() {
        let _ = thread::Builder::new().name(format!("ct-out-{id}")).spawn(move || {
            let mut r = BufReader::with_capacity(64 * 1024, out);
            loop {
                let mut line = Vec::with_capacity(4096);
                match r.by_ref().take(1 << 20).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => {
                        let _ = ltx.send(None);
                        break;
                    }
                    Ok(_) => {
                        if ltx.send(Some(line)).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }
    let errs = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let mut err_reader = None;
    if let Some(err) = child.stderr.take() {
        let errs = errs.clone();
        err_reader = thread::Builder::new()
            .name(format!("ct-err-{id}"))
            .spawn(move || {
                for line in BufReader::new(err).split(b'\n').map_while(Result::ok) {
                    let line = String::from_utf8_lossy(&line).trim().to_string();
                    if !line.is_empty() {
                        if let Ok(mut q) = errs.lock() {
                            if q.len() >= 6 {
                                q.pop_front();
                            }
                            q.push_back(line);
                        }
                    }
                }
            })
            .ok();
    }

    let mut last_data: Option<Instant> = None;
    let mut kill_at: Option<Instant> = None;
    let mut reason: Option<String> = None;
    let (mut user_reconnect, mut shutdown) = (false, false);
    let mut last_p1: Option<Instant> = None;
    let request_kill = |kill_at: &mut Option<Instant>| {
        if kill_at.is_none() {
            *kill_at = Some(Instant::now());
            signal_group(child_pid, libc::SIGTERM);
        }
    };
    loop {
        match ctl.try_recv() {
            Ok(Ctl::Shutdown) | Err(TryRecvError::Disconnected) => {
                shutdown = true;
                signal_group(child_pid, libc::SIGTERM);
                break;
            }
            Ok(Ctl::Procs(on)) => {
                *procs_on = on;
                if !on {
                    lease(&mut stdin, false);
                    last_p1 = None;
                }
            }
            Ok(Ctl::Reconnect) => {
                user_reconnect = true;
                reason.get_or_insert_with(|| "reconnecting".into());
                request_kill(&mut kill_at);
            }
            Err(TryRecvError::Empty) => {}
        }
        match lrx.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(line)) => match protocol::parse_line(&line) {
                Some(Msg::Hello(h)) => {
                    let _ = sink(id, HostEvent::Hello(h));
                }
                Some(Msg::Procs(p)) => {
                    let _ = sink(id, HostEvent::Procs(p));
                }
                Some(Msg::Data(d)) => {
                    if last_data.is_none() {
                        logf!("{}: up after {:.2}s", spec.name, started.elapsed().as_secs_f64());
                    }
                    last_data = Some(Instant::now());
                    if !sink(id, HostEvent::Data(d)) {
                        shutdown = true;
                        signal_group(child_pid, libc::SIGTERM);
                        break;
                    }
                }
                None => {}
            },
            Ok(None) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // renew the process-list lease once the collector is surely running
        if *procs_on && last_data.is_some() && last_p1.is_none_or(|t| t.elapsed() >= Duration::from_secs(5)) {
            lease(&mut stdin, true);
            last_p1 = Some(Instant::now());
        }
        let now = Instant::now();
        match kill_at {
            None => {
                let why = match last_data {
                    None if now - started > Duration::from_secs(s.connect_timeout + SLOW_LOGIN_GRACE) => {
                        Some("no response from collector".to_string())
                    }
                    Some(t) if now - t > s.dead_after() => Some(format!("no data for {}s", (now - t).as_secs())),
                    _ => None,
                };
                if let Some(w) = why {
                    reason.get_or_insert(w);
                    request_kill(&mut kill_at);
                }
            }
            Some(t) if now - t > Duration::from_secs(3) => {
                signal_group(child_pid, libc::SIGKILL); // ignored SIGTERM: stopped or wedged
                if now - t > Duration::from_secs(6) {
                    break; // a grandchild holds the pipe; stop waiting for EOF
                }
            }
            Some(_) => {}
        }
    }
    drop(stdin);
    let status = reap(&mut child, Duration::from_millis(if shutdown { 1000 } else { 2000 }));
    pid.store(0, Ordering::SeqCst);
    // ssh prints its error and exits at once: let the reader drain it (bounded wait —
    // a ControlPersist master may keep the pipe open)
    let until = Instant::now() + Duration::from_millis(500);
    while err_reader.as_ref().is_some_and(|j| !j.is_finished()) && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    let lines: Vec<String> = errs.lock().map(|q| q.iter().cloned().collect()).unwrap_or_default();
    let (code, signal) = (status.and_then(|s| s.code()), status.and_then(|s| s.signal()));
    Outcome {
        error: reason.unwrap_or_else(|| summarize_error(&lines, code, signal, &spec.host)),
        healthy: last_data.is_some() && started.elapsed() > Duration::from_secs(60),
        user_reconnect,
        shutdown,
    }
}

/// Wait for the child; SIGKILL its group after `grace`.
fn reap(child: &mut Child, grace: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some(st),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                signal_group(child.id() as i32, libc::SIGKILL);
                let _ = child.kill();
                return child.wait().ok();
            }
            Err(_) => return None,
        }
    }
}

const HINTS: [(&str, &str); 14] = [
    ("Host key verification failed", "unknown host key: run `ssh {t}` once to trust it"),
    ("REMOTE HOST IDENTIFICATION HAS CHANGED", "host key CHANGED: check ~/.ssh/known_hosts"),
    ("Permission denied", "ssh auth failed: key not accepted (try ssh-copy-id {t})"),
    ("Could not resolve hostname", "cannot resolve host name"),
    ("Connection refused", "connection refused (sshd down?)"),
    ("Connection timed out", "connection timed out"),
    ("Operation timed out", "connection timed out"),
    ("No route to host", "no route to host"),
    ("Network is unreachable", "network unreachable"),
    ("Too many authentication failures", "too many auth failures (ssh agent offers too many keys?)"),
    ("Connection reset", "connection reset by peer"),
    ("Timeout, server", "server stopped responding (keepalive timeout)"),
    ("timed out", "connection timed out (server not answering: slow login or network)"),
    ("Broken pipe", "connection lost (broken pipe)"),
];

/// Turn ssh's stderr (and how it ended) into one actionable sentence.
pub fn summarize_error(lines: &[String], code: Option<i32>, signal: Option<i32>, target: &str) -> String {
    let text = lines.join(" | ");
    for (needle, hint) in HINTS {
        if text.contains(needle) {
            return hint.replace("{t}", target);
        }
    }
    if let Some(last) = lines.last() {
        return last.chars().take(300).collect();
    }
    if let Some(sig) = signal {
        return format!("connection lost (ssh killed by signal {sig})");
    }
    match code {
        None => "connection closed".into(),
        Some(127) => "remote `sh` not found".into(),
        Some(255) => "ssh gave up: no reply from the server (slow login or network)".into(),
        Some(c) => format!("session ended (exit {c})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints() {
        let s = |l: &str| summarize_error(&[l.to_string()], Some(255), None, "h1");
        assert!(s("Host key verification failed.").contains("ssh h1"));
        assert!(s("alice@h1: Permission denied (publickey).").contains("auth failed"));
        assert!(s("ssh: Could not resolve hostname x: Name or service not known").contains("resolve"));
        assert!(s("ssh: connect to host h1 port 22: Connection refused").contains("refused"));
        assert_eq!(summarize_error(&[], Some(3), None, "x"), "session ended (exit 3)");
        assert!(summarize_error(&[], None, Some(9), "x").contains("signal 9"));
        assert!(summarize_error(&[], Some(255), None, "x").contains("no reply"));
        assert!(s("Connection to h1 port 22 timed out").contains("timed out"));
    }

    #[test]
    fn ssh_command_is_hardened() {
        let spec = crate::data::spec::parse("u@h:2200").unwrap();
        let a = argv(&spec, &Settings::default());
        assert_eq!(a[0], "ssh");
        for must in ["BatchMode=yes", "ClearAllForwardings=yes", "ServerAliveInterval=15"] {
            assert!(a.iter().any(|x| x == must), "{must}");
        }
        assert_eq!(&a[a.len() - 2..], ["h", "sh -s"]);
        assert_eq!(argv(&crate::data::spec::parse("local").unwrap(), &Settings::default()), ["sh", "-s"]);
    }
}
