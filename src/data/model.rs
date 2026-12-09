//! What the UI knows about each host.

use crate::data::config::Settings;
use crate::data::protocol::{Frame, Hello};
use crate::data::spec::HostSpec;
use crate::data::worker::HostEvent;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const HIST: usize = 600;

#[derive(Debug, Clone)]
pub enum Conn {
    Connecting { since: Instant },
    Up,
    Down { error: String, retry_at: Instant },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Up,
    /// No data for the given time.
    Stale(Duration),
    /// Connecting for the given time.
    Connecting(Duration),
    /// Next retry in the given time.
    Down(Duration),
}

impl Status {
    pub fn is_live(self) -> bool {
        matches!(self, Status::Up | Status::Stale(_))
    }
}

#[derive(Debug, Clone)]
pub struct HostState {
    pub spec: HostSpec,
    pub conn: Conn,
    pub last_data: Option<Instant>,
    /// Received at least one data frame (ever).
    pub seen: bool,
    pub hello: Hello,
    pub frame: Frame,
    pub gpu_names: Vec<String>,
    pub gpu_backend: String,
    pub error: String,
    pub cpu_hist: VecDeque<f32>,
    pub mem_hist: VecDeque<f32>,
    pub gpu_avg_hist: VecDeque<f32>,
    pub gpu_hist: Vec<VecDeque<f32>>,
    /// VRAM use (%) history per GPU.
    pub gpu_mem_hist: Vec<VecDeque<f32>>,
    /// Data frames recorded so far (aligns history buckets).
    pub samples: u64,
    /// Latest process list (only while someone looks at it).
    pub procs: Option<crate::data::protocol::ProcList>,
    pub procs_at: Option<Instant>,
}

fn push(h: &mut VecDeque<f32>, v: f64) {
    if h.len() >= HIST {
        h.pop_front();
    }
    h.push_back(v as f32);
}

impl HostState {
    pub fn new(spec: HostSpec, now: Instant) -> Self {
        HostState {
            spec,
            conn: Conn::Connecting { since: now },
            last_data: None,
            seen: false,
            hello: Hello::default(),
            frame: Frame::default(),
            gpu_names: vec![],
            gpu_backend: String::new(),
            error: String::new(),
            cpu_hist: VecDeque::new(),
            mem_hist: VecDeque::new(),
            gpu_avg_hist: VecDeque::new(),
            gpu_hist: vec![],
            gpu_mem_hist: vec![],
            samples: 0,
            procs: None,
            procs_at: None,
        }
    }

    pub fn apply(&mut self, ev: HostEvent, now: Instant, paused: bool) {
        match ev {
            HostEvent::Connecting => self.conn = Conn::Connecting { since: now },
            HostEvent::Hello(h) => self.hello = h,
            HostEvent::Procs(p) => {
                if !paused {
                    self.procs = Some(*p);
                    self.procs_at = Some(now);
                }
            }
            HostEvent::Down { error, retry_in } => {
                self.error = error.clone();
                self.conn = Conn::Down { error, retry_at: now + retry_in };
            }
            HostEvent::Data(f) => {
                self.last_data = Some(now);
                self.conn = Conn::Up;
                self.seen = true;
                self.error.clear();
                if paused {
                    return;
                }
                if let Some(names) = &f.gpu_names {
                    self.gpu_names = names.clone();
                    self.gpu_backend = f.gpu_backend.clone().unwrap_or_default();
                }
                push(&mut self.cpu_hist, f.cpu.unwrap_or(0.0));
                push(&mut self.mem_hist, f.mem_frac().unwrap_or(0.0) * 100.0);
                self.gpu_hist.resize_with(f.gpus.len(), VecDeque::new);
                for (g, h) in f.gpus.iter().zip(self.gpu_hist.iter_mut()) {
                    push(h, g.util.unwrap_or(0.0));
                }
                self.gpu_mem_hist.resize_with(f.gpus.len(), VecDeque::new);
                for (g, h) in f.gpus.iter().zip(self.gpu_mem_hist.iter_mut()) {
                    push(h, g.mem_frac().unwrap_or(0.0) * 100.0);
                }
                self.samples += 1;
                if !f.gpus.is_empty() {
                    let avg = f.gpus.iter().map(|g| g.util.unwrap_or(0.0)).sum::<f64>() / f.gpus.len() as f64;
                    push(&mut self.gpu_avg_hist, avg);
                }
                self.frame = *f;
            }
        }
    }

    pub fn status(&self, now: Instant, stale_after: Duration) -> Status {
        match &self.conn {
            Conn::Up => {
                let age = self.last_data.map(|t| now.saturating_duration_since(t)).unwrap_or_default();
                if age > stale_after { Status::Stale(age) } else { Status::Up }
            }
            Conn::Connecting { since } => Status::Connecting(now.saturating_duration_since(*since)),
            Conn::Down { retry_at, .. } => Status::Down(retry_at.saturating_duration_since(now)),
        }
    }

    /// `(primary, secondary)` labels.  Hosts given by IP show their real hostname.
    pub fn titles(&self) -> (String, String) {
        let s = &self.spec;
        if s.local {
            return (s.name.clone(), "local".into());
        }
        let hn = self.hello.host.split('.').next().unwrap_or("").to_string();
        if !s.explicit && s.is_ip() && !hn.is_empty() {
            return (hn, s.addr.clone());
        }
        let second = if s.addr != s.name { s.addr.clone() } else { String::new() };
        (s.name.clone(), second)
    }

    pub fn ngpu(&self) -> usize {
        self.frame.gpus.len().max(self.gpu_names.len())
    }

    pub fn ncpu(&self) -> usize {
        if self.hello.ncpu > 0 { self.hello.ncpu as usize } else { self.frame.cores.len().max(1) }
    }

    pub fn idle_gpus(&self, s: &Settings) -> usize {
        self.frame.gpus.iter().filter(|g| g.is_idle(s.idle_util, s.idle_mem)).count()
    }

    pub fn gpu_util_avg(&self) -> Option<f64> {
        let g = &self.frame.gpus;
        (!g.is_empty()).then(|| g.iter().map(|x| x.util.unwrap_or(0.0)).sum::<f64>() / g.len() as f64)
    }

    /// (used, total) VRAM in bytes.
    pub fn vram(&self) -> (f64, f64) {
        self.frame.gpus.iter().fold((0.0, 0.0), |(u, t), g| {
            (u + g.mem_used.unwrap_or(0.0) * crate::util::MIB, t + g.mem_total.unwrap_or(0.0) * crate::util::MIB)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::protocol::GpuStat;

    #[test]
    fn lifecycle_and_titles() {
        let t0 = Instant::now();
        let mut h = HostState::new(crate::data::spec::parse("10.0.0.12").unwrap(), t0);
        assert!(matches!(h.status(t0, Duration::from_secs(5)), Status::Connecting(_)));
        h.apply(HostEvent::Hello(Hello { host: "gpu02.lab".into(), ncpu: 192, ..Default::default() }), t0, false);
        let f = Frame {
            cpu: Some(50.0),
            gpus: vec![GpuStat { util: Some(80.0), mem_used: Some(1.0), mem_total: Some(10.0), ..Default::default() }],
            ..Default::default()
        };
        h.apply(HostEvent::Data(Box::new(f)), t0, false);
        assert_eq!(h.status(t0, Duration::from_secs(5)), Status::Up);
        assert_eq!(h.titles(), ("gpu02".to_string(), "10.0.0.12".to_string()));
        assert!(matches!(h.status(t0 + Duration::from_secs(9), Duration::from_secs(5)), Status::Stale(_)));
        assert_eq!((h.cpu_hist.len(), h.gpu_hist.len(), h.ngpu()), (1, 1, 1));
        h.apply(HostEvent::Down { error: "boom".into(), retry_in: Duration::from_secs(4) }, t0, false);
        assert!(matches!(h.status(t0, Duration::from_secs(5)), Status::Down(_)));
        assert!(h.seen, "metrics are kept while down");
    }
}
