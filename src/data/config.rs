//! Settings: built-in defaults < config file (TOML) < command line.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `~/.config/cgtop/config.toml` (every key optional).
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
    /// mouse: click, double-click, wheel (default on)
    pub mouse: Option<bool>,
    pub idle_gpu_util: Option<f64>,
    pub idle_gpu_mem: Option<f64>,
    pub theme: ThemeConfig,
}

impl FileConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// `[theme]` in config.toml: a preset plus optional overrides (colours as
/// `"#rrggbb"`).  Kept as plain values here; the UI turns it into a look.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    /// "dark" (default), "light" or "classic"
    pub preset: Option<String>,
    /// "solid" (one colour per gauge) or "gradient" (colour along the gauge)
    pub gauges: Option<String>,
    /// solid gauges: MEM/SHM/VRAM turn `warn` from this percentage …
    pub warn_at: Option<f64>,
    /// … and `err` from this one
    pub err_at: Option<f64>,
    /// glyph of gauge cells, e.g. "━", "▆" or "█"
    pub bar: Option<String>,
    /// card titles on tabs, keycap hints, spaced cards, scrollbars (classic: false)
    pub tabs: Option<bool>,
    /// "solid" (default), "dots" (braille) or "blocks" (the classic look)
    pub history: Option<String>,
    pub text: Option<String>,
    pub muted: Option<String>,
    pub faint: Option<String>,
    pub border: Option<String>,
    pub accent: Option<String>,
    pub label: Option<String>,
    pub ok: Option<String>,
    pub warn: Option<String>,
    pub err: Option<String>,
    pub gpu: Option<String>,
    pub vram: Option<String>,
    pub track: Option<String>,
    pub panel: Option<String>,
    pub note: Option<String>,
    pub tab: Option<String>,
    pub ink: Option<String>,
    pub sel_bg: Option<String>,
    pub sel_fg: Option<String>,
    /// gauge colours for load, low → high (one colour = uniform)
    pub load: Option<Vec<String>>,
    /// gauge colours for capacity, low → high
    pub capacity: Option<Vec<String>>,
    /// per-GPU curve colours
    pub series: Option<Vec<String>>,
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::data::spec::home().join(".config"))
        .join("cgtop")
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

pub const EXAMPLE_CONFIG: &str = r##"# cgtop configuration — save as ~/.config/cgtop/config.toml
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
# hosts_file = "~/.config/cgtop/hosts"

interval = 1.0            # seconds between samples
connect_timeout = 6       # seconds
ssh_options = []          # extra `ssh -o` options, e.g. ["StrictHostKeyChecking=accept-new"]

view = "auto"             # auto | cards | compact | rows | tiles
sort = "config"           # config | name | cpu | gpu | vram
color = "auto"            # auto | truecolor | 256 | 16 | none
ascii = false             # ASCII-only glyphs for unusual fonts
mouse = true              # click / double-click / wheel; false keeps the terminal's text selection

idle_gpu_util = 10.0      # a GPU is "idle" below this utilisation (%)
idle_gpu_mem = 5.0        # … and below this VRAM use (% of total)

# Look: a preset plus any overrides (colours as "#rrggbb").  Nothing else to change.
[theme]
preset = "dark"           # dark | light | classic (the original rainbow gauges)
# gauges = "solid"        # solid: one colour per gauge | gradient: colour along the gauge
# warn_at = 85            # solid gauges: MEM/SHM/VRAM turn amber from here (%) …
# err_at = 95             # … and red from here
# bar = "━"               # glyph of gauge cells, e.g. "▆" or "█"
# tabs = true             # card titles on tabs, keycap hints, spaced cards
# history = "solid"       # solid: areas and thin curves | dots: braille | blocks: classic
# accent = "#58a6ff"      # also: text muted faint border label ok warn err gpu vram track panel note tab ink sel_bg sel_fg
# load = ["#346ec8", "#79b8ff"]       # CPU/GPU gauges, low → high (one colour = uniform)
# capacity = ["#7a64cd", "#b496ff"]   # MEM/SHM/VRAM gauges
# series = ["#79b8ff", "#6ccc8c", "#e5ba5c", "#b998ff"]   # per-GPU curves
"##;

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
        assert!(toml::from_str::<FileConfig>("[theme]\ncolour = \"#ffffff\"").is_err());
    }

    #[test]
    fn theme_section_parses() {
        let c: FileConfig = toml::from_str(
            "[theme]\npreset = \"classic\"\ngauges = \"solid\"\nwarn_at = 80\nerr_at = 92.5\nbar = \"█\"\n\
             note = \"#8b949e\"\nload = [\"#58a6ff\"]",
        )
        .expect("theme must parse");
        let t = c.theme;
        assert_eq!((t.preset.as_deref(), t.gauges.as_deref()), (Some("classic"), Some("solid")));
        assert_eq!((t.warn_at, t.err_at), (Some(80.0), Some(92.5)), "integers are accepted as percentages");
        assert_eq!((t.bar.as_deref(), t.note.as_deref()), (Some("█"), Some("#8b949e")));
        assert_eq!(t.load, Some(vec!["#58a6ff".to_string()]));
    }
}
