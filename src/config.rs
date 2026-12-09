//! Settings: built-in defaults < config file (TOML) < command line.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `~/.config/clustertop/config.toml` (every key optional).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FileConfig {
    pub interval: Option<f64>,
    pub connect_timeout: Option<u64>,
    pub ssh_options: Vec<String>,
    pub hosts: Vec<String>,
    pub hosts_file: Option<String>,
    pub view: Option<String>,
    pub sort: Option<String>,
    pub color: Option<String>,
    pub ascii: Option<bool>,
    pub idle_gpu_util: Option<f64>,
    pub idle_gpu_mem: Option<f64>,
}

impl FileConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::spec::home().join(".config"))
        .join("clustertop")
}

/// Effective runtime settings shared by the workers and the UI.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Sampling interval in seconds.
    pub interval: f64,
    pub connect_timeout: u64,
    pub ssh_options: Vec<String>,
    /// Use the POSIX-sh collector even when python exists (testing).
    pub force_sh: bool,
    /// A GPU counts as idle below this utilisation (%)…
    pub idle_util: f64,
    /// …and below this VRAM use (% of total).
    pub idle_mem: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            interval: 1.0,
            connect_timeout: 6,
            ssh_options: vec![],
            force_sh: false,
            idle_util: 10.0,
            idle_mem: 5.0,
        }
    }
}

impl Settings {
    /// No data for this long: the host is shown as stale.
    pub fn stale_after(&self) -> Duration {
        Duration::from_secs_f64((3.5 * self.interval).max(5.0))
    }

    /// No data for this long: the session is killed and re-established.
    pub fn dead_after(&self) -> Duration {
        Duration::from_secs_f64((10.0 * self.interval).max(25.0))
    }

    pub fn interval(&self) -> Duration {
        Duration::from_secs_f64(self.interval)
    }
}

pub const EXAMPLE_CONFIG: &str = r#"# clustertop configuration — save as ~/.config/clustertop/config.toml
# Every key is optional; command-line flags override these values.

# Servers to watch.  Syntax per entry:  [name =] [user@]host[:port] [extra ssh args]
#   "local" watches this machine without ssh; IPs are titled with the real hostname.
hosts = [
  "10.0.0.11",
  "10.0.0.12",
  # "gpu-a = alice@gpu-a.internal:2222",
  # "gpu-b = gpu-b.internal -J bastion",
]
# …or keep the list in a plain file (one host per line, # comments):
# hosts_file = "~/.config/clustertop/hosts"

interval = 1.0            # seconds between samples
connect_timeout = 6       # seconds
ssh_options = []          # extra `ssh -o` options, e.g. ["StrictHostKeyChecking=accept-new"]

view = "auto"             # auto | cards | compact | rows | tiles
sort = "config"           # config | name | cpu | gpu | vram
color = "auto"            # auto | truecolor | 256 | 16 | none
ascii = false             # ASCII-only glyphs for unusual fonts

idle_gpu_util = 10.0      # a GPU is "idle" below this utilisation (%)
idle_gpu_mem = 5.0        # … and below this VRAM use (% of total)
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let c: FileConfig = toml::from_str(EXAMPLE_CONFIG).expect("example must parse");
        assert_eq!(c.hosts.len(), 2);
        assert_eq!(c.interval, Some(1.0));
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(toml::from_str::<FileConfig>("intervall = 2").is_err());
    }
}
