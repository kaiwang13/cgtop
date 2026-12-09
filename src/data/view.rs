//! View-model: display-ready facts derived from the data model — texts,
//! fractions, classifications, totals and orderings.
//!
//! This is the contract between data and presentation.  Nothing here knows about
//! colours, glyphs or geometry: the UI decides how these facts *look*, so a
//! restyle never touches this file, and a change in how data is interpreted
//! (what counts as idle, how VRAM is written…) never touches the renderers.

use crate::data::config::Settings;
use crate::data::model::{HostState, Status};
use crate::data::protocol::{GpuStat, Proc, ProcList};
use crate::util::{MIB, fmt_dur, fmt_pair, fmt_size};
use std::time::Instant;

/// GPU models of a host with their counts, in first-seen order:
/// `[("H100 80GB HBM3", 8)]` (vendor prefixes dropped).
pub fn gpu_models(names: &[String]) -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for n in names {
        let n = n.trim_start_matches("NVIDIA ").trim_start_matches("AMD ").replace("GeForce ", "");
        let n = if n.trim().is_empty() { "GPU".to_string() } else { n.trim().to_string() };
        match counts.iter_mut().find(|c| c.0 == n) {
            Some(c) => c.1 += 1,
            None => counts.push((n, 1)),
        }
    }
    counts
}

/// `"Intel(R) Xeon(R) Platinum 8468"` → `"Xeon Platinum 8468"`.
pub fn short_cpu(model: &str) -> String {
    let mut s = model.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    if let Some(i) = s.find('@') {
        s.truncate(i);
    }
    s.split_whitespace()
        .filter(|w| !matches!(*w, "Intel" | "AMD" | "CPU" | "Processor") && !w.ends_with("-Core"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Short state of a host: `"up 28d"`, `"no data for 12s"`, `"connecting"`, `"offline"`.
pub fn status_text(h: &HostState, st: Status) -> String {
    match st {
        Status::Up => h.frame.uptime.map(|u| format!("up {}", fmt_dur(u))).unwrap_or_default(),
        Status::Stale(age) => format!("no data for {}s", age.as_secs()),
        Status::Connecting(_) => "connecting".into(),
        Status::Down(_) => "offline".into(),
    }
}

/// Machine facts for detailed views: CPU model, kernel.
pub fn host_facts(h: &HostState) -> Vec<String> {
    [short_cpu(&h.hello.model), h.hello.kernel.clone()].into_iter().filter(|s| !s.is_empty()).collect()
}

/// Right-hand texts of the CPU row, longest first (the UI shows the longest that
/// fits).  `sep` joins phrases: `"192 cores · load 14.7"`.
pub fn cpu_details(h: &HostState, sep: &str) -> Vec<String> {
    let ncpu = h.ncpu();
    match h.frame.load {
        Some(l) => vec![
            format!("{ncpu} cores {sep} load {:.1}", l[0]),
            format!("{ncpu}c load {:.0}", l[0]),
            format!("{ncpu}c"),
        ],
        None => vec![format!("{ncpu} cores"), format!("{ncpu}c")],
    }
}

/// Right-hand texts of the MEM row, longest first (swap only when it is in use).
pub fn mem_details(h: &HostState) -> Vec<String> {
    let f = &h.frame;
    let mut out = vec![f.mem.map(|m| fmt_pair(m[1], m[0])).unwrap_or_else(|| "n/a".into())];
    if let Some(m) = f.mem.filter(|m| m[2] > 0.0 && m[3] > 64.0 * MIB) {
        out.insert(0, format!("{} swap {}", out[0], fmt_size(m[3])));
    }
    out
}

/// Right-hand text of the SHM row.
pub fn shm_details(h: &HostState) -> Vec<String> {
    vec![h.frame.shm.map(|s| fmt_pair(s[1], s[0])).unwrap_or_else(|| "n/a".into())]
}

/// `"70.2/79.6G"`.
pub fn vram_text(g: &GpuStat) -> String {
    match (g.mem_used, g.mem_total) {
        (Some(u), Some(t)) if t > 0.0 => fmt_pair(u * MIB, t * MIB),
        _ => "n/a".into(),
    }
}

/// VRAM in use, one unit for every GPU so a column reads at a glance: `"0.0G"`, `"9.3G"`, `"74G"`.
pub fn vram_used_short(g: &GpuStat) -> String {
    match g.mem_used.map(|u| u / 1024.0) {
        Some(gb) if gb < 9.95 => format!("{gb:.1}G"),
        Some(gb) => format!("{gb:.0}G"),
        None => "n/a".into(),
    }
}

/// Cluster totals for the header.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClusterSummary {
    pub up: usize,
    pub stale: usize,
    pub connecting: usize,
    pub down: usize,
    /// GPUs on hosts that report data
    pub gpus: usize,
    pub idle_gpus: usize,
    /// mean GPU utilisation, %
    pub gpu_util: f64,
    /// bytes
    pub vram_used: f64,
    pub vram_total: f64,
    pub cores: usize,
    /// busy share of all cores, %
    pub cpu_busy: f64,
}

impl ClusterSummary {
    pub fn of(hosts: &[HostState], s: &Settings, now: Instant) -> Self {
        let stale = s.stale_after();
        let mut c = ClusterSummary::default();
        let mut util_sum = 0.0;
        let mut busy_sum = 0.0;
        for h in hosts {
            let st = h.status(now, stale);
            match st {
                Status::Up => c.up += 1,
                Status::Stale(_) => c.stale += 1,
                Status::Connecting(_) => c.connecting += 1,
                Status::Down(_) => c.down += 1,
            }
            if !(h.seen && st.is_live()) {
                continue;
            }
            c.gpus += h.frame.gpus.len();
            c.idle_gpus += h.idle_gpus(s);
            util_sum += h.frame.gpus.iter().map(|g| g.util.unwrap_or(0.0)).sum::<f64>();
            let (u, t) = h.vram();
            c.vram_used += u;
            c.vram_total += t;
            c.cores += h.ncpu();
            busy_sum += h.frame.cpu.unwrap_or(0.0) * h.ncpu() as f64;
        }
        if c.gpus > 0 {
            c.gpu_util = util_sum / c.gpus as f64;
        }
        if c.cores > 0 {
            c.cpu_busy = busy_sum / c.cores as f64;
        }
        c
    }
}

/// Process-list sort keys, one per column.  Usage sorts largest first, names
/// A→Z, PID, GPU index and state ascending; `reverse` flips that.  Processes
/// without a value (no GPU, no VRAM) stay last either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcSort {
    Pid,
    User,
    State,
    Threads,
    Cpu,
    Mem,
    GpuId,
    Gpu,
    Vram,
    Command,
}

impl ProcSort {
    pub const ALL: [ProcSort; 10] = [
        ProcSort::Pid,
        ProcSort::User,
        ProcSort::State,
        ProcSort::Threads,
        ProcSort::Cpu,
        ProcSort::Mem,
        ProcSort::GpuId,
        ProcSort::Gpu,
        ProcSort::Vram,
        ProcSort::Command,
    ];
    /// What `s` cycles through; every column sorts with a click.
    pub const CYCLE: [ProcSort; 5] = [ProcSort::Cpu, ProcSort::Mem, ProcSort::Gpu, ProcSort::Vram, ProcSort::Pid];

    pub fn name(self) -> &'static str {
        match self {
            ProcSort::Pid => "pid",
            ProcSort::User => "user",
            ProcSort::State => "state",
            ProcSort::Threads => "threads",
            ProcSort::Cpu => "cpu",
            ProcSort::Mem => "mem",
            ProcSort::GpuId => "gpu-id",
            ProcSort::Gpu => "gpu",
            ProcSort::Vram => "vram",
            ProcSort::Command => "command",
        }
    }

    /// Natural order: largest first for usage, ascending otherwise.
    pub fn descending(self) -> bool {
        matches!(self, ProcSort::Threads | ProcSort::Cpu | ProcSort::Mem | ProcSort::Gpu | ProcSort::Vram)
    }

    /// Next key of the `s` cycle (from any key).
    pub fn next(self) -> Self {
        match Self::CYCLE.iter().position(|x| *x == self) {
            Some(i) => Self::CYCLE[(i + 1) % Self::CYCLE.len()],
            None => Self::CYCLE[0],
        }
    }
}

/// "R" running first, then uninterruptible, zombie, stopped, sleeping, idle.
fn state_rank(s: &str) -> u8 {
    match s {
        "R" => 0,
        "D" => 1,
        "Z" => 2,
        "T" | "t" => 3,
        "S" => 4,
        "I" => 5,
        _ => 6,
    }
}

/// Row order (indices into `list.procs`): by `sort`, flipped by `reverse`;
/// ties go to the busier process, then the lower PID.
pub fn sort_procs(list: &ProcList, sort: ProcSort, reverse: bool) -> Vec<usize> {
    use std::cmp::Ordering;
    let p = &list.procs;
    let desc = sort.descending() != reverse;
    let dir = |o: Ordering| if desc { o.reverse() } else { o };
    let tie = |a: usize, b: usize| p[b].cpu.total_cmp(&p[a].cpu).then(p[a].pid.cmp(&p[b].pid));
    let mut idx: Vec<usize> = (0..p.len()).collect();
    if matches!(sort, ProcSort::User | ProcSort::Command) {
        let text: Vec<String> = p
            .iter()
            .map(|q| if sort == ProcSort::User { q.user.to_lowercase() } else { q.cmd.to_lowercase() })
            .collect();
        idx.sort_by(|&a, &b| dir(text[a].cmp(&text[b])).then_with(|| tie(a, b)));
        return idx;
    }
    let key: Vec<Option<f64>> = p
        .iter()
        .map(|q| match sort {
            ProcSort::Pid => Some(q.pid as f64),
            ProcSort::State => Some(state_rank(&q.state) as f64),
            ProcSort::Threads => Some(q.threads as f64),
            ProcSort::Cpu => Some(q.cpu),
            ProcSort::Mem => Some(q.rss),
            ProcSort::GpuId => q.gpus.split(',').filter_map(|g| g.trim().parse::<u32>().ok()).min().map(f64::from),
            ProcSort::Gpu => q.gpu_util,
            ProcSort::Vram => q.gpu_mem.filter(|m| *m > 0.0),
            ProcSort::User | ProcSort::Command => None,
        })
        .collect();
    idx.sort_by(|&a, &b| {
        let o = match (key[a], key[b]) {
            (Some(x), Some(y)) => dir(x.total_cmp(&y)),
            (Some(_), None) => Ordering::Less, // values before blanks, in both directions
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        o.then_with(|| tie(a, b))
    });
    idx
}

/// `"0,1,2,3,6"` → `"0-3,6"`.
pub fn gpu_list(s: &str) -> String {
    let mut v: Vec<u32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    v.sort_unstable();
    v.dedup();
    let mut out = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let mut j = i;
        while j + 1 < v.len() && v[j + 1] == v[j] + 1 {
            j += 1;
        }
        out.push(match j - i {
            0 => v[i].to_string(),
            1 => format!("{},{}", v[i], v[j]),
            _ => format!("{}-{}", v[i], v[j]),
        });
        i = j + 1;
    }
    out.join(",")
}

/// Texts of one process-table row, plus the values the UI colours by.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcCells {
    pub pid: String,
    pub user: String,
    pub state: String,
    pub threads: String,
    pub cpu: String,
    /// CPU in % of one core
    pub cpu_pct: f64,
    pub mem: String,
    /// share of the host's RAM, %
    pub mem_pct: f64,
    pub rss: String,
    pub gpus: String,
    /// (text, %) when the process uses a GPU
    pub gpu_util: Option<(String, f64)>,
    pub vram: Option<String>,
    pub cmd: String,
}

impl ProcCells {
    pub fn of(p: &Proc, mem_total: f64) -> Self {
        let mem_pct = if mem_total > 0.0 { p.rss / mem_total * 100.0 } else { 0.0 };
        ProcCells {
            pid: p.pid.to_string(),
            user: p.user.clone(),
            state: p.state.clone(),
            threads: p.threads.to_string(),
            cpu: if p.cpu >= 999.5 { format!("{:.0}", p.cpu) } else { format!("{:.1}", p.cpu) },
            cpu_pct: p.cpu,
            mem: format!("{mem_pct:.1}"),
            mem_pct,
            rss: fmt_size(p.rss),
            gpus: gpu_list(&p.gpus),
            gpu_util: p.gpu_util.map(|u| (format!("{u:.0}"), u)),
            vram: p.gpu_mem.filter(|&m| m > 0.0).map(|m| fmt_size(m * MIB)),
            cmd: p.cmd.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        assert_eq!(short_cpu("Intel(R) Xeon(R) Platinum 8468"), "Xeon Platinum 8468");
        assert_eq!(short_cpu("AMD EPYC 9654 96-Core Processor"), "EPYC 9654");
        let names = vec!["NVIDIA H100 80GB HBM3".to_string(); 8];
        assert_eq!(gpu_models(&names), vec![("H100 80GB HBM3".to_string(), 8)]);
        let g = GpuStat { mem_used: Some(300.0), mem_total: Some(81559.0), ..Default::default() };
        assert_eq!((vram_text(&g), vram_used_short(&g)), ("0.3/79.6G".to_string(), "0.3G".to_string()));
    }

    #[test]
    fn gpu_lists_compress() {
        assert_eq!(gpu_list("0,1,2,3,4,5,6,7"), "0-7");
        assert_eq!(gpu_list("0,2,3,4"), "0,2-4");
        assert_eq!(gpu_list("3"), "3");
        assert_eq!(gpu_list("1,0"), "0,1");
        assert_eq!(gpu_list(""), "");
    }

    #[test]
    fn every_column_sorts_both_ways() {
        let p = |pid: u32, user: &str, state: &str, threads: u32, gpus: &str, vram: Option<f64>, cmd: &str| Proc {
            pid,
            user: user.into(),
            state: state.into(),
            threads,
            gpus: gpus.into(),
            gpu_mem: vram,
            cmd: cmd.into(),
            ..Default::default()
        };
        let list = ProcList {
            total: 4,
            procs: vec![
                p(10, "erin", "S", 4, "", None, "/usr/bin/sshd -D"),
                p(11, "Bob", "R", 60, "3", Some(4096.0), "python train.py"),
                p(12, "alice", "D", 8, "0,1", Some(81920.0), "rsync -a"),
                p(13, "bob", "S", 1, "", Some(0.0), "bash"),
            ],
            error: None,
        };
        let s = |k, rev| sort_procs(&list, k, rev);
        assert_eq!(s(ProcSort::User, false), vec![2, 1, 3, 0], "A→Z, case-insensitive");
        assert_eq!(s(ProcSort::User, true), vec![0, 1, 3, 2]);
        assert_eq!(s(ProcSort::Command, false), vec![0, 3, 1, 2]);
        assert_eq!(s(ProcSort::State, false), vec![1, 2, 0, 3], "running first");
        assert_eq!(s(ProcSort::Threads, false), vec![1, 2, 0, 3]);
        assert_eq!(s(ProcSort::GpuId, false), vec![2, 1, 0, 3], "by device, GPU-less last");
        assert_eq!(s(ProcSort::GpuId, true), vec![1, 2, 0, 3]);
        assert_eq!(s(ProcSort::Vram, false), vec![2, 1, 0, 3], "zero VRAM counts as none");
        assert_eq!(s(ProcSort::Vram, true), vec![1, 2, 0, 3], "blanks stay last reversed");
        assert!(ProcSort::Mem.descending() && !ProcSort::User.descending());
        assert_eq!((ProcSort::User.next(), ProcSort::Vram.next()), (ProcSort::Cpu, ProcSort::Pid));
    }

    #[test]
    fn process_cells_and_order() {
        let p = |pid, cpu: f64, rss: f64, gpu: Option<f64>| Proc {
            pid,
            cpu,
            rss,
            gpu_util: gpu,
            gpus: if gpu.is_some() { "1,0".into() } else { String::new() },
            ..Default::default()
        };
        let list = ProcList {
            total: 3,
            procs: vec![p(5, 10.0, 1e9, None), p(7, 1520.0, 3e9, Some(99.0)), p(9, 10.0, 2e9, None)],
            error: None,
        };
        assert_eq!(sort_procs(&list, ProcSort::Cpu, false), vec![1, 0, 2], "ties by pid");
        assert_eq!(sort_procs(&list, ProcSort::Mem, false), vec![1, 2, 0]);
        assert_eq!(sort_procs(&list, ProcSort::Mem, true), vec![0, 2, 1]);
        assert_eq!(sort_procs(&list, ProcSort::Pid, false), vec![0, 1, 2]);
        assert_eq!(sort_procs(&list, ProcSort::Pid, true), vec![2, 1, 0]);
        // processes without a GPU stay last, whichever the direction
        assert_eq!(sort_procs(&list, ProcSort::Gpu, false)[0], 1);
        assert_eq!(sort_procs(&list, ProcSort::Gpu, true)[0], 1);
        let c = ProcCells::of(&list.procs[1], 12e9);
        assert_eq!((c.cpu.as_str(), c.mem.as_str(), c.gpus.as_str()), ("1520", "25.0", "0,1"));
        assert_eq!(c.gpu_util, Some(("99".to_string(), 99.0)));
    }
}
