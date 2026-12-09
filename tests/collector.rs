//! The shipped collector, run locally through the real bootstrap (`sh -s`).

use clustertop::collector;
use clustertop::protocol::{Msg, parse_line};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(force_sh: bool) -> (Vec<Msg>, std::process::Child) {
    let mut child = Command::new("sh")
        .arg("-s")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("sh");
    child.stdin.as_mut().unwrap().write_all(&collector::bootstrap(0.5, force_sh)).unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let (mut msgs, deadline) = (Vec::new(), Instant::now() + Duration::from_secs(20));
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
    let (msgs, mut child) = run(false);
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
    let (msgs, mut child) = run(true);
    check(&msgs, false);
    let _ = child.kill();
    let _ = child.wait();
}
