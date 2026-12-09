//! The shipped collector, run locally through the real bootstrap (`sh -s`).

use cgtop::data::collector;
use cgtop::data::protocol::{Msg, parse_line};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(force_sh: bool, gpu: bool, timeout: Duration) -> (Vec<Msg>, std::process::Child) {
    let mut child = Command::new("sh")
        .arg("-s")
        .env("CT_NOGPU", if gpu { "0" } else { "1" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("sh");
    child.stdin.as_mut().unwrap().write_all(&collector::bootstrap(0.5, force_sh)).unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let (mut msgs, deadline) = (Vec::new(), Instant::now() + timeout);
    while msgs.iter().filter(|m| matches!(m, Msg::Data(_))).count() < 2 && Instant::now() < deadline {
        let mut line = Vec::new();
        if out.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
            break;
        }
        msgs.extend(parse_line(&line));
    }
    (msgs, child)
}

fn check(msgs: &[Msg], per_core: bool) {
    let hello = msgs.iter().find_map(|m| if let Msg::Hello(h) = m { Some(h) } else { None }).expect("hello");
    assert!(hello.ncpu >= 1 && !hello.host.is_empty());
    let Some(Msg::Data(d)) = msgs.iter().rev().find(|m| matches!(m, Msg::Data(_))) else { panic!("no data") };
    assert!((0.0..=100.0).contains(&d.cpu.unwrap()));
    let m = d.mem.expect("mem");
    assert!(m[1] > 0.0 && m[1] <= m[0]);
    if let Some(s) = d.shm {
        assert!(s[1] <= s[0]);
    }
    assert!(d.load.is_some());
    if per_core {
        assert_eq!(d.cores.len(), hello.ncpu as usize);
    }
    for g in &d.gpus {
        assert!(g.err.is_some() || g.mem_total.is_some(), "{g:?}");
    }
}

#[test]
fn python_collector_reports_and_exits_on_eof() {
    let (msgs, mut child) = run(false, false, Duration::from_secs(20));
    check(&msgs, true);
    drop(child.stdin.take()); // the client goes away …
    let t = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "collector must exit on stdin EOF");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn shell_fallback_reports() {
    let (msgs, mut child) = run(true, false, Duration::from_secs(20));
    check(&msgs, false);
    let _ = child.kill();
    let _ = child.wait();
}

/// GPU path (NVML / nvidia-smi) with lenient timing: a busy driver may answer slowly.
#[test]
fn python_collector_reports_gpus_when_present() {
    let (msgs, mut child) = run(false, true, Duration::from_secs(60));
    check(&msgs, true);
    let _ = child.kill();
    let _ = child.wait();
}

/// Process list on demand: `P1` starts a lease (lists follow), `P0` ends it.
#[test]
fn process_list_lease() {
    let mut child = Command::new("sh")
        .arg("-s")
        .env("CT_NOGPU", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("sh");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&collector::bootstrap(0.5, false)).unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut next = || {
        let mut line = Vec::new();
        out.read_until(b'\n', &mut line).ok().filter(|&n| n > 0).and_then(|_| parse_line(&line))
    };
    // wait for data, then ask for processes
    let deadline = Instant::now() + Duration::from_secs(20);
    while !matches!(next(), Some(Msg::Data(_))) {
        assert!(Instant::now() < deadline, "no data");
    }
    stdin.write_all(b"P1\n").unwrap();
    let mut list = None;
    while list.is_none() && Instant::now() < deadline {
        if let Some(Msg::Procs(p)) = next() {
            list = Some(p);
        }
    }
    let list = list.expect("a process list after P1");
    assert!(list.error.is_none(), "{:?}", list.error);
    assert!(list.total >= list.procs.len() && !list.procs.is_empty());
    let me = std::process::id();
    let mine = list.procs.iter().find(|p| p.cmd.contains("CT_PAYLOAD")).expect("the collector lists itself");
    assert!(mine.pid != me && mine.rss > 0.0 && !mine.user.is_empty());
    // P0: no more lists (allow one already in flight)
    stdin.write_all(b"P0\n").unwrap();
    let (mut lists, mut frames) = (0, 0);
    while frames < 4 {
        match next() {
            Some(Msg::Procs(_)) => lists += 1,
            Some(Msg::Data(_)) => frames += 1,
            Some(_) => {}
            None => break,
        }
    }
    assert!(lists <= 1, "process lists kept coming after P0 ({lists})");
    let _ = child.kill();
    let _ = child.wait();
}
