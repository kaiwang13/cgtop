# Changelog

## 1.1.0

- Renamed to **cgtop** (CPU + GPU top): binary `cgtop`, config `~/.config/cgtop/`,
  `$CGTOP_HOSTS`, Debian package `cgtop`.
- Per-GPU history: every GPU row shows a utilisation and a VRAM sparkline (≈ 1 min,
  time-bucketed so it never jitters); spare card space and the server details show
  nvtop-style charts with one curve per GPU.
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
- New default look: neutral greys and one accent; solid gauges where blue is load
  (brighter = busier) and violet is memory, turning amber from 85 % and red from
  95 %; faded history so current values stand out; calmer selection and notes.
  `--theme light` for light terminals, `--theme classic` for the 1.0 colours
  (unchanged). `[theme]` in config.toml overrides any colour, the gauge style, the
  alert thresholds or the gauge glyph.
- Refined frames: card titles on tabs (the selected server's in the accent
  colour), inset section rules, a quiet selection frame.
- History in solid shapes: block sparklines that fade with age, area charts with
  a crisp top edge over a fill fading to the baseline, and one thin, continuous
  box-drawing curve per GPU.  Curves that meet join at junctions (┬ ┴ ├ ┤ ┼)
  instead of cutting each other, and a line changes row only when its value
  really moves, so jitter does not draw combs.  `history = "dots"` draws braille
  instead; `history = "blocks"` and `tabs = false` give the classic forms.
- Mouse: click to select a server or a process, double-click for a server's
  details, wheel to scroll;
  footer key hints are buttons.  Only clicks and the wheel are reported;
  `--no-mouse` / `mouse = false`.
- Process sorting: a click on any column header sorts by it (memory, GPU%, VRAM,
  GPU, user, command, state, threads, PID), a second click reverses it; ▼/▲ marks
  the direction; `i` inverts from the keyboard.  Processes without a value stay
  last, and a sort change shows the top of the list.
- Visual polish: bright numbers with muted units; keycap key hints; one-column
  gutters between cards wherever they cost no detail; a scrollbar for long process
  lists; a sectioned help that fits (two columns on wide terminals); short GPU
  charts show the GPUs' average instead of tangled curves; rounded time spans;
  a centred message when the window is too small.
- The demo simulates steady GPU load with periodic dips, like real training jobs.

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
