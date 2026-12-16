# Changelog

## 1.0.1 (2026-12-16)

**Fixed: lag and freezes in VS Code and Cursor**
- Frames are paced by the terminal: each ends with a status query, and the next one
  goes out only once the terminal has answered, i.e. processed the previous one.  A
  terminal that falls behind gets the current state instead of working through a
  backlog of old frames first (VS Code and Cursor buffer up to 100,000 characters:
  10–18 s behind in tests with a slow client, now 0–1.5 s).
- A terminal that stops reading (window asleep, client disconnected) no longer blocks
  cgtop: output has a thread of its own, keys, signals and quitting keep working, and
  memory stays flat.  Before, server data piled up (about 1.3 GB a day with five
  servers) and cgtop ignored `q`, SIGHUP and SIGTERM until the terminal read again,
  even after its tab was closed.
- Gauge ends and sparkline fades blend in eighths, so long sessions draw from a fixed
  set of colours; GPU-rendered terminals keep a small glyph cache instead of one that
  grows all day.
- cgtop reads keyboard and mouse input itself, to see the terminal's answers; keys and
  clicks work as before.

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
