//! Wire protocol: one line per message, `"@CT " + compact JSON`.
//!
//! ```text
//! {"t":"h", host, ncpu, model, kernel, arch, py}                       hello, once
//! {"t":"d", cpu, cores[], mem[total,used,swap_total,swap_used], shm[total,used],
//!  load[3], up, gpus[[i,util,mib_used,mib_total,temp,W,W_cap,fan,err]],
//!  gn[names], gb(backend) — only when changed, gerr}                   every interval
//! ```
//! Lines without the `@CT ` tag (login banners, .bashrc chatter) are ignored.
//! Fields are read leniently: a bad field degrades to "n/a", never drops a frame.

use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hello {
    pub host: String,
    pub ncpu: u32,
    pub model: String,
    pub kernel: String,
    pub arch: String,
    /// Python version of the collector ("" = POSIX-sh fallback, no process list).
    pub py: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuStat {
    pub idx: u32,
    pub util: Option<f64>,
    /// MiB
    pub mem_used: Option<f64>,
    /// MiB
    pub mem_total: Option<f64>,
    pub temp: Option<f64>,
    pub power: Option<f64>,
    pub power_cap: Option<f64>,
    pub fan: Option<f64>,
    pub err: Option<String>,
}

impl GpuStat {
    pub fn mem_frac(&self) -> Option<f64> {
        match (self.mem_used, self.mem_total) {
            (Some(u), Some(t)) if t > 0.0 => Some(u / t),
            _ => None,
        }
    }

    /// Idle = utilisation and VRAM use both under the thresholds (percent).
    pub fn is_idle(&self, util_pct: f64, mem_pct: f64) -> bool {
        self.err.is_none()
            && self.util.unwrap_or(0.0) < util_pct
            && self.mem_frac().is_some_and(|f| f * 100.0 < mem_pct)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// Busy percent over all cores.
    pub cpu: Option<f64>,
    /// Busy percent per core.
    pub cores: Vec<f64>,
    /// Bytes: total, used, swap total, swap used.
    pub mem: Option<[f64; 4]>,
    /// Bytes: /dev/shm total, used.
    pub shm: Option<[f64; 2]>,
    pub load: Option<[f64; 3]>,
    pub uptime: Option<u64>,
    pub gpus: Vec<GpuStat>,
    pub gpu_names: Option<Vec<String>>,
    pub gpu_backend: Option<String>,
    pub gpu_error: Option<String>,
}

impl Frame {
    pub fn mem_frac(&self) -> Option<f64> {
        self.mem.and_then(|m| (m[0] > 0.0).then(|| m[1] / m[0]))
    }

    pub fn shm_frac(&self) -> Option<f64> {
        self.shm.and_then(|s| (s[0] > 0.0).then(|| s[1] / s[0]))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Hello(Hello),
    Data(Box<Frame>),
    Procs(Box<ProcList>),
}

/// One process (`{"t":"p"}` rows: pid, user, cpu, rss, state, threads, vram, gpu%, gpus, cmd).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub user: String,
    /// % of one core (above 100 for multi-threaded processes, as in htop)
    pub cpu: f64,
    /// resident memory, bytes
    pub rss: f64,
    pub state: String,
    pub threads: u32,
    /// VRAM in MiB over all GPUs the process uses
    pub gpu_mem: Option<f64>,
    /// SM utilisation %, max over its GPUs
    pub gpu_util: Option<f64>,
    /// GPU indices, e.g. "0,3"
    pub gpus: String,
    pub cmd: String,
}

/// The busiest processes of a host (top by CPU and memory, plus every GPU user).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProcList {
    /// processes on the host (the list holds the interesting subset)
    pub total: usize,
    pub procs: Vec<Proc>,
    pub error: Option<String>,
}

const TAG: &[u8] = b"@CT ";

pub fn parse_line(line: &[u8]) -> Option<Msg> {
    let start = line.windows(TAG.len()).position(|w| w == TAG)? + TAG.len();
    let v: Value = serde_json::from_slice(&line[start..]).ok()?;
    match v.get("t")?.as_str()? {
        "h" => Some(Msg::Hello(Hello {
            host: s(&v, "host"),
            ncpu: v.get("ncpu").and_then(Value::as_u64).unwrap_or(0) as u32,
            model: s(&v, "model"),
            kernel: s(&v, "kernel"),
            arch: s(&v, "arch"),
            py: s(&v, "py"),
        })),
        "p" => Some(Msg::Procs(Box::new(ProcList {
            total: v.get("n").and_then(Value::as_u64).unwrap_or(0) as usize,
            procs: v
                .get("procs")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(proc_row).collect())
                .unwrap_or_default(),
            error: v.get("err").and_then(Value::as_str).map(str::to_string),
        }))),
        "d" => Some(Msg::Data(Box::new(Frame {
            cpu: f(v.get("cpu")),
            cores: v
                .get("cores")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| f(Some(x)).unwrap_or(0.0)).collect())
                .unwrap_or_default(),
            mem: arr::<4>(v.get("mem")),
            shm: arr::<2>(v.get("shm")),
            load: arr::<3>(v.get("load")),
            uptime: f(v.get("up")).map(|u| u.max(0.0) as u64),
            gpus: v
                .get("gpus")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(gpu).collect())
                .unwrap_or_default(),
            gpu_names: v
                .get("gn")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect()),
            gpu_backend: v.get("gn").and(v.get("gb")).and_then(Value::as_str).map(str::to_string),
            gpu_error: v.get("gerr").and_then(Value::as_str).filter(|e| !e.is_empty()).map(str::to_string),
        }))),
        _ => None,
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn f(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn arr<const N: usize>(v: Option<&Value>) -> Option<[f64; N]> {
    let a = v?.as_array()?;
    if a.len() < N {
        return None;
    }
    let mut out = [0.0; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = f(Some(x))?;
    }
    Some(out)
}

fn proc_row(v: &Value) -> Option<Proc> {
    let a = v.as_array()?;
    if a.len() < 10 {
        return None;
    }
    let st = |i: usize| a[i].as_str().map(str::to_string).unwrap_or_default();
    Some(Proc {
        pid: a[0].as_u64()? as u32,
        user: a[1].as_str().map(str::to_string).unwrap_or_else(|| a[1].to_string()),
        cpu: f(a.get(2)).unwrap_or(0.0),
        rss: f(a.get(3)).unwrap_or(0.0),
        state: st(4),
        threads: a[5].as_u64().unwrap_or(0) as u32,
        gpu_mem: f(a.get(6)),
        gpu_util: f(a.get(7)),
        gpus: st(8),
        cmd: st(9),
    })
}

fn gpu(v: &Value) -> Option<GpuStat> {
    let a = v.as_array()?;
    if a.len() < 8 {
        return None;
    }
    Some(GpuStat {
        idx: a[0].as_u64().unwrap_or(0) as u32,
        util: f(a.get(1)),
        mem_used: f(a.get(2)),
        mem_total: f(a.get(3)),
        temp: f(a.get(4)),
        power: f(a.get(5)),
        power_cap: f(a.get(6)),
        fan: f(a.get(7)),
        err: a.get(8).and_then(Value::as_str).map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_and_data() {
        let h = parse_line(br#"@CT {"t":"h","v":1,"host":"gpu01","ncpu":192,"model":"Xeon","kernel":"6.8"}"#);
        assert!(matches!(h, Some(Msg::Hello(ref x)) if x.host == "gpu01" && x.ncpu == 192));
        let line = br#"noise @CT {"t":"d","cpu":7.5,"cores":[1,99],"mem":[100,40,8,0],"shm":[10,7],"load":[1.5,1,0.5],"up":99,"gpus":[[0,87,71934,81559,49,412,700,null,null],[1,null,null,null,null,null,null,null,"GPU lost"]],"gn":["NVIDIA H100"],"gb":"nvml"}"#;
        let Some(Msg::Data(d)) = parse_line(line) else { panic!("data expected") };
        assert_eq!(d.cpu, Some(7.5));
        assert_eq!(d.cores, vec![1.0, 99.0]);
        assert_eq!(d.mem_frac(), Some(0.4));
        assert_eq!(d.shm_frac(), Some(0.7));
        assert_eq!(d.gpus.len(), 2);
        assert_eq!(d.gpus[0].util, Some(87.0));
        assert!(!d.gpus[0].is_idle(10.0, 5.0));
        assert_eq!(d.gpus[1].err.as_deref(), Some("GPU lost"));
        assert_eq!(d.gpu_backend.as_deref(), Some("nvml"));
    }

    #[test]
    fn process_lists() {
        let line = br#"@CT {"t":"p","n":633,"procs":[[45142,"alice",479.5,4939212800,"S",64,71000,97,"0,1","python train.py"],[1,"root",0.0,1.0,"S",1,null,null,"","/sbin/init"],["bad"]]}"#;
        let Some(Msg::Procs(p)) = parse_line(line) else { panic!("procs expected") };
        assert_eq!((p.total, p.procs.len()), (633, 2));
        assert_eq!(p.procs[0].gpus, "0,1");
        assert_eq!(p.procs[0].gpu_util, Some(97.0));
        assert_eq!(p.procs[1].gpu_mem, None);
        let Some(Msg::Procs(e)) = parse_line(br#"@CT {"t":"p","err":"boom"}"#) else { panic!() };
        assert_eq!(e.error.as_deref(), Some("boom"));
    }

    #[test]
    fn garbage_is_ignored() {
        assert_eq!(parse_line(b"Welcome to Ubuntu"), None);
        assert_eq!(parse_line(b"@CT {not json"), None);
        assert_eq!(parse_line(br#"@CT {"t":"zz"}"#), None);
        // a bad field degrades, the frame survives
        let Some(Msg::Data(d)) = parse_line(br#"@CT {"t":"d","cpu":"x","mem":[1,2],"gpus":[[0]]}"#) else { panic!() };
        assert_eq!((d.cpu, d.mem, d.gpus.len()), (None, None, 0));
    }

    #[test]
    fn idle_definition() {
        let g = GpuStat { util: Some(0.0), mem_used: Some(300.0), mem_total: Some(81559.0), ..Default::default() };
        assert!(g.is_idle(10.0, 5.0));
        let busy_mem = GpuStat { mem_used: Some(70000.0), ..g.clone() };
        assert!(!busy_mem.is_idle(10.0, 5.0));
    }
}
