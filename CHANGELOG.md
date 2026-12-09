# Changelog

## 1.0.0 (2026-12-09)

First stable release.

**Every server on one screen**
- The auto view walks a density ladder (cards → 2-column GPU cards → compact cards
  → multi-column rows → tiles → micro tiles) and picks the most detailed layout in
  which *all* servers fit; it re-plans on every resize.
- Metrics: CPU (total, per core, load), RAM (+swap), `/dev/shm`, GPU utilisation,
  VRAM, temperature and power; NVIDIA (NVML / nvidia-smi) and AMD (sysfs).
- Per-GPU history: every GPU row has a utilisation and a VRAM sparkline; cards with
  room to spare add nvtop-style charts with one continuous curve per GPU.

**Server details and processes**
- `Enter` (or `--zoom N`) opens a server's details: its card with history charts
  and, right below it, an htop-like process list with per-process GPU indices, SM
  utilisation and VRAM from NVML.  Processes are sampled only while a server's
  details are open (a lease renewed over the SSH session).
- Every column header sorts the list (memory, GPU%, VRAM, GPU, user, command, …);
  a second click reverses it.  `s` cycles the main sort keys and `i` inverts.

**Keyboard and mouse**
- Click selects, double-click opens details, the wheel scrolls, and the footer's
  key hints are buttons.  Only clicks and the wheel are reported; `--no-mouse`
  keeps the terminal's own text selection.

**Look**
- Colour only where it means something: blue is load (brighter = busier), violet
  is memory and turns amber from 85 % and red from 95 %; green marks idle GPUs.
- Solid history: sparklines fading with age, area charts with a crisp top edge,
  and thin curves that join where they cross.
- Presets `dark` (default), `light` and `classic` (the original rainbow gauges);
  `[theme]` in `config.toml` overrides any colour, the gauge style, the alert
  thresholds, the glyphs and the history style.  Colour modes truecolor, 256, 16
  and none, and an ASCII mode.

**Agentless and reliable**
- Collection over the system `ssh` (keys, agent, `~/.ssh/config`, ProxyJump,
  ControlMaster): one persistent session per server and an in-memory collector
  (Python 2.7/3.x with NVML, or POSIX `sh`) that exits with the session.  Nothing
  is installed on the servers.
- Per-host isolation, reconnect with back-off, a data watchdog with SIGKILL
  escalation, tolerance for slow logins, actionable error messages, and a terminal
  that is always restored (quit, error, panic, signals, Ctrl-Z).

**Tooling**
- `--once` snapshots for scripts, `--demo` simulator, `--log` diagnostics, TOML
  configuration.
- A static musl binary (about 2 MB), `.deb` and tarball packages.
