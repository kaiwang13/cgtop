# Changelog

## 1.1.0

- Renamed to **cgtop** (CPU + GPU top): binary `cgtop`, config `~/.config/cgtop/`,
  `$CGTOP_HOSTS`, Debian package `cgtop`.
- Per-GPU history: every GPU row shows a utilisation and a VRAM sparkline (≈ 1 min,
  time-bucketed so it never jitters); spare card space and the server details show
  nvtop-style braille charts with one curve per GPU.
- Server details (`Enter`, `--zoom N`): the server's card with history charts and,
  right below it, an htop-like process list: sorted (CPU, memory, GPU%, VRAM, PID),
  scrollable, with per-process GPU indices, SM utilisation and VRAM from NVML.
  Processes are sampled only while the details are open (a lease renewed over the
  session's stdin).
- Slow logins tolerated (servers that take ~1 min to authenticate now connect
  instead of retrying forever); clearer messages for silent ssh failures.
- GPU rows of a card share one column layout (fixes a 1-cell misalignment).
- Data and presentation separated: `src/data/` (collection, protocol, model, and a
  view-model of display-ready facts) vs `src/ui/` (theme, layout, renderers).
- Themes: `--theme dark|light` and a `[theme]` config section to override any colour,
  gauge gradient, per-GPU series colour or the bar glyph, with no code changes.

## 1.0.0

First release of the Rust implementation.

- Every server on one screen: the auto view walks a density ladder (cards → 2-column
  GPU cards → compact cards → multi-column rows → tiles → micro tiles) and picks the
  most detailed layout in which *all* servers fit.
- Agentless collection over the system `ssh` (keys, agent, `~/.ssh/config`,
  ProxyJump, ControlMaster): one persistent session per server; an in-memory
  collector (Python 2.7/3.x with NVML, or POSIX `sh`) that exits with the session.
- Metrics: CPU (total, per core, load), RAM (+swap), `/dev/shm`, GPU utilisation,
  VRAM, temperature, power; NVIDIA (NVML / nvidia-smi) and AMD (sysfs).
- Reliability: per-host isolation, reconnect with back-off, data watchdog with
  SIGKILL escalation, panic isolation (per host and per rendered card), terminal
  always restored (quit, error, panic, signals, Ctrl-Z).
- Zoom view, help overlay, sorting (idle GPUs / free VRAM first), pause, manual
  reconnect, colour modes (truecolor / 256 / 16 / none), ASCII mode.
- `--once` snapshots for scripts, `--demo` simulator, `--log` diagnostics, TOML config.
- Static musl binary (~1.7 MB), `.deb` and tarball packaging.
