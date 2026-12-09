//! End-to-end test against real servers (opt-in, needs password-less SSH):
//!
//! ```text
//! CLUSTERTOP_TEST_HOSTS="10.0.0.11 10.0.0.12" cargo test --release --test live -- --ignored
//! ```
//! Runs the real binary once and requires every listed server to report in.

use std::process::Command;

#[test]
#[ignore = "needs CLUSTERTOP_TEST_HOSTS and password-less SSH to those servers"]
fn every_listed_server_reports() {
    let list = std::env::var("CLUSTERTOP_TEST_HOSTS").expect("set CLUSTERTOP_TEST_HOSTS=\"host1 host2 …\"");
    let hosts: Vec<&str> = list.split_whitespace().collect();
    assert!(!hosts.is_empty(), "CLUSTERTOP_TEST_HOSTS is empty");
    let size = format!("160x{}", hosts.len() + 4);
    let out = Command::new(env!("CARGO_BIN_EXE_clustertop"))
        .args(["--once", "--view", "rows", "--color", "none", "--wait", "20", "--size", &size])
        .args(&hosts)
        .output()
        .expect("run clustertop");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "exit {:?}: {}", out.status, String::from_utf8_lossy(&out.stderr));
    assert!(text.contains(&format!(" {} up", hosts.len())), "not every server is up:\n{text}");
    for bad in ["✗", "down", "stale", "connecting"] {
        assert!(!text.contains(bad), "found {bad:?}:\n{text}");
    }
    println!("{text}");
}
