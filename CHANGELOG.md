# Changelog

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
