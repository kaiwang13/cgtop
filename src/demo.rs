//! `--demo N`: realistic simulated hosts, delivered through the same event
//! channel as real workers — try the UI anywhere, take screenshots, test layouts.

use crate::config::Settings;
use crate::protocol::{Frame, GpuStat, Hello};
use crate::spec::HostSpec;
use crate::util::{GIB, Rng};
use crate::worker::{AppEvent, Ctl, HostEvent, Worker, Workers};
use std::sync::Arc;
use std::sync::atomic::AtomicI32;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

const GPUS: [(&str, f64, f64); 4] = [
    ("NVIDIA H100 80GB HBM3", 81559.0, 700.0),
    ("NVIDIA A100-SXM4-80GB", 81920.0, 400.0),
    ("NVIDIA GeForce RTX 4090", 24564.0, 450.0),
    ("NVIDIA L40S", 46068.0, 350.0),
];

pub fn specs(n: usize) -> Vec<HostSpec> {
    (0..n)
        .map(|i| HostSpec {
            name: format!("gpu{:02}", i + 1),
            host: format!("10.0.{}.{}", i / 250, 11 + i % 250),
            user: None,
            port: None,
            ssh_args: vec![],
            local: false,
            explicit: true,
            addr: format!("10.0.{}.{}", i / 250, 11 + i % 250),
        })
        .collect()
}

/// Deterministic simulated host (seeded by its index).
pub struct Sim {
    rng: Rng,
    pub down: bool,
    ncpu: usize,
    mem_total: f64,
    gpu: (&'static str, f64, f64),
    target: Vec<f64>,
    util: Vec<f64>,
    vram: Vec<f64>,
    cpu_target: f64,
    cpu: f64,
    mem_f: f64,
    shm_f: f64,
    up0: u64,
    t: u64,
}

impl Sim {
    pub fn new(i: usize) -> Self {
        let mut r = Rng::new(1000 + i as u64);
        let ncpu = r.pick(&[64usize, 96, 128, 192]);
        let mem_total = r.pick(&[512.0, 1024.0, 2048.0]) * GIB;
        let gpu = if i < 3 { GPUS[0] } else { GPUS[(r.next_u64() % 4) as usize] };
        let ng = if i < 3 { 8 } else { r.pick(&[0usize, 4, 8, 8]) };
        let target: Vec<f64> = (0..ng).map(|_| r.pick(&[0.0, 0.0, 40.0, 85.0, 97.0, 100.0])).collect();
        let vram = target.iter().map(|&t| if t == 0.0 { 0.004 } else { r.range(0.35, 0.96) }).collect();
        let cpu_target = r.range(5.0, 60.0);
        Sim {
            down: i == 3,
            ncpu,
            mem_total,
            gpu,
            util: target.clone(),
            target,
            vram,
            cpu_target,
            cpu: cpu_target,
            mem_f: r.range(0.1, 0.8),
            shm_f: r.range(0.0, 0.7),
            up0: (r.range(3600.0, 120.0 * 86400.0)) as u64,
            t: 0,
            rng: r,
        }
    }

    pub fn hello(&self, name: &str) -> Hello {
        Hello {
            host: name.to_string(),
            ncpu: self.ncpu as u32,
            model: if self.ncpu % 3 == 0 {
                "Intel(R) Xeon(R) Platinum 8468"
            } else {
                "AMD EPYC 9654 96-Core Processor"
            }
            .into(),
            kernel: "6.8.0-49-generic".into(),
            arch: "x86_64".into(),
        }
    }

    pub fn frame(&mut self) -> Frame {
        let r = &mut self.rng;
        self.t += 1;
        if r.f64() < 0.02 {
            self.cpu_target = r.range(3.0, 95.0);
        }
        self.cpu = (self.cpu + (self.cpu_target - self.cpu) * 0.2 + r.range(-5.0, 5.0)).clamp(0.0, 100.0);
        let cores: Vec<f64> = (0..self.ncpu).map(|_| r.gauss(self.cpu, 22.0).clamp(0.0, 100.0).round()).collect();
        self.mem_f = (self.mem_f + r.range(-0.004, 0.004)).clamp(0.02, 0.98);
        self.shm_f = (self.shm_f + r.range(-0.003, 0.003)).clamp(0.0, 0.95);
        let (gname, mib, watts) = self.gpu;
        let mut gpus = Vec::with_capacity(self.target.len());
        for k in 0..self.target.len() {
            if r.f64() < 0.004 {
                self.target[k] = r.pick(&[0.0, 60.0, 95.0, 100.0]);
                self.vram[k] = if self.target[k] == 0.0 { 0.004 } else { r.range(0.3, 0.97) };
            }
            let noise = if self.target[k] > 0.0 { r.range(-12.0, 12.0) } else { 0.0 };
            let u = (self.util[k] + (self.target[k] - self.util[k]) * 0.3 + noise).clamp(0.0, 100.0);
            self.util[k] = u;
            gpus.push(GpuStat {
                idx: k as u32,
                util: Some(u.round()),
                mem_used: Some((mib * self.vram[k]).round()),
                mem_total: Some(mib),
                temp: Some((32.0 + u * 0.38 + r.range(-1.0, 1.0)).round()),
                power: Some((60.0 + (watts - 60.0) * u / 100.0 * r.range(0.85, 1.0)).round()),
                power_cap: Some(watts),
                fan: None,
                err: None,
            });
        }
        let cpu = cores.iter().sum::<f64>() / cores.len() as f64;
        let n = self.ncpu as f64;
        Frame {
            cpu: Some(cpu),
            mem: Some([self.mem_total, self.mem_total * self.mem_f, 8.0 * GIB, 0.0]),
            shm: Some([self.mem_total / 2.0, self.mem_total / 2.0 * self.shm_f]),
            load: Some([cpu * n / 100.0, cpu * n / 110.0, cpu * n / 120.0]),
            uptime: Some(self.up0 + self.t),
            gpu_names: Some(vec![gname.to_string(); gpus.len()]),
            gpu_backend: Some("demo".into()),
            gpus,
            cores,
            gpu_error: None,
        }
    }
}

/// Start one simulator thread per host.
pub fn spawn(specs: &[HostSpec], settings: &Arc<Settings>, tx: &Sender<AppEvent>) -> Workers {
    Workers(
        specs
            .iter()
            .enumerate()
            .map(|(id, spec)| {
                let (ctl, rx) = mpsc::channel();
                let (tx, name, iv) = (tx.clone(), spec.name.clone(), settings.interval());
                let addr = spec.addr.clone();
                let join = std::thread::Builder::new()
                    .name(format!("ct-demo-{id}"))
                    .spawn(move || {
                        let mut sim = Sim::new(id);
                        let send = |ev| tx.send(AppEvent::Host(id, ev)).is_ok();
                        if sim.down {
                            loop {
                                let error = format!("ssh: connect to host {addr} port 22: Connection timed out");
                                let error = crate::worker::summarize_error(&[error], Some(255), None, &addr);
                                if !send(HostEvent::Down { error, retry_in: Duration::from_secs(15) }) {
                                    return;
                                }
                                match rx.recv_timeout(Duration::from_secs(15)) {
                                    Ok(Ctl::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                                    _ => {}
                                }
                            }
                        }
                        let _ = send(HostEvent::Connecting);
                        let wait = Duration::from_millis(300 + (id as u64 * 137) % 900);
                        if matches!(rx.recv_timeout(wait), Ok(Ctl::Shutdown) | Err(RecvTimeoutError::Disconnected)) {
                            return;
                        }
                        let _ = send(HostEvent::Hello(sim.hello(&name)));
                        for _ in 0..crate::model::HIST / 2 {
                            if !send(HostEvent::Data(Box::new(sim.frame()))) {
                                return;
                            }
                        }
                        loop {
                            match rx.recv_timeout(iv) {
                                Ok(Ctl::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                                _ => {
                                    if !send(HostEvent::Data(Box::new(sim.frame()))) {
                                        return;
                                    }
                                }
                            }
                        }
                    })
                    .ok();
                Worker { ctl, pid: Arc::new(AtomicI32::new(0)), join }
            })
            .collect(),
    )
}
