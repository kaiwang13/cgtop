//! End-to-end test against real servers (opt-in, needs password-less SSH):
//!
//! ```text
//! CGTOP_TEST_HOSTS="10.0.0.11 10.0.0.12" cargo test --release --test live -- --ignored
//! ```
//! Runs the real binary once and requires every listed server to report in.

use std::process::Command;

#[test]
#[ignore = "needs CGTOP_TEST_HOSTS and password-less SSH to those servers"]
fn every_listed_server_reports() {
    let list = std::env::var("CGTOP_TEST_HOSTS").expect("set CGTOP_TEST_HOSTS=\"host1 host2 …\"");
    let hosts: Vec<&str> = list.split_whitespace().collect();
    assert!(!hosts.is_empty(), "CGTOP_TEST_HOSTS is empty");
    let size = format!("160x{}", hosts.len() + 4);
    let out = Command::new(env!("CARGO_BIN_EXE_cgtop"))
        .args(["--once", "--view", "rows", "--color", "none", "--wait", "20", "--size", &size])
        .args(&hosts)
        .output()
        .expect("run cgtop");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "exit {:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    assert!(text.contains(&format!(" {} up", hosts.len())), "not every server is up:\n{text}");
    for bad in ["✗", "down", "stale", "connecting"] {
        assert!(!text.contains(bad), "found {bad:?}:\n{text}");
    }
    println!("{text}");
}

#[test]
#[ignore = "needs CGTOP_TEST_HOSTS and password-less SSH to those servers"]
fn process_list_of_first_server() {
    let list = std::env::var("CGTOP_TEST_HOSTS").expect("set CGTOP_TEST_HOSTS=\"host1 host2 …\"");
    let host = list.split_whitespace().next().expect("at least one host");
    let out = Command::new(env!("CARGO_BIN_EXE_cgtop"))
        .args(["--once", "--procs", "1", "--color", "none", "--wait", "60", "--size", "160x30", host])
        .output()
        .expect("run cgtop");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "exit {:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("COMMAND") && text.contains("processes"), "no process table:\n{text}");
    let rows = text.lines().filter(|l| l.split_whitespace().next().is_some_and(|w| w.parse::<u32>().is_ok())).count();
    assert!(rows >= 5, "expected process rows:\n{text}");
    println!("{text}");
}
