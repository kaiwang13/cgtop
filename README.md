# clustertop

**CPU · RAM · /dev/shm · GPU · VRAM of every server, live, on one screen.**
A single static binary that answers *"where is there room to run my job right
now?"* at a glance, whether you have 5 servers or 500.

![clustertop](docs/screenshot.png)

## Every server on one screen

The default `auto` view never hides a server behind scrolling. It walks a density
ladder and picks the most detailed layout in which **all** servers fit, and it
re-plans on every resize:

```
cards (1 GPU column) → cards (2 GPU columns) → compact cards
   → rows (1…k columns) → tiles (2 lines) → micro tiles (1 line)
```

![12, 40, 120 and 400 servers on the same 200×50 terminal](docs/one-screen.png)

*The same 200×50 terminal with 12, 40, 120 and 400 servers (simulated with `--demo`).*
Spare space is used rather than wasted: per-core strips and history graphs fill
cards with room to spare. Names are shortened in the middle (`node0123` →
`n…123`) so node numbers stay readable. Scrolling only happens when you force a
specific view, or beyond what the screen can physically hold (about 8 cells per
server).

## Install

| | |
|---|---|
| Debian / Ubuntu | `sudo apt install ./clustertop_1.0.0_amd64.deb` |
| any Linux (static binary) | `tar xzf clustertop-1.0.0-x86_64-unknown-linux-musl.tar.gz && cp clustertop-*/clustertop ~/.local/bin/` |
| from source | `cargo install --path .` (Rust ≥ 1.85) |

Requirements: password-less SSH to each server (`ssh <host> true` must work without
a prompt). On the servers you need only `sh`; Python and the NVIDIA driver are used
when present. Nothing is installed or written on the servers.

## Quick start

```bash
clustertop 10.0.0.11 10.0.0.12 10.0.0.13      # watch these servers
clustertop -f ~/lab.hosts                     # servers from a file
clustertop -S 'gpu*'                          # Host aliases from ~/.ssh/config
clustertop --demo 40                          # try it with 40 simulated servers
clustertop --once --view rows                 # one snapshot to stdout (scripts, cron, reports)
```

To make it permanent, list your servers once and just run `clustertop`:

```bash
mkdir -p ~/.config/clustertop
clustertop --example-config > ~/.config/clustertop/config.toml   # edit the hosts = [...] list
```

## Configuration

Precedence: built-in defaults < `~/.config/clustertop/config.toml` < command line.
See [`examples/config.toml`](examples/config.toml) for all keys (interval, ssh
options, view, sort, colours, idle-GPU thresholds).

Servers are taken from the first of these that is set: the command line (`HOST…`,
`-f`, `-S`), `$CLUSTERTOP_HOSTS`, `hosts = [...]` or `hosts_file` in `config.toml`,
or `~/.config/clustertop/hosts`. The entry syntax is
`[name =] [user@]host[:port] [extra ssh args]`. `local` watches this machine without
SSH. Hosts given by IP are titled with their real hostname.

## Reading the screen

| element | meaning |
|---|---|
| `CPU` | Busy share of all cores. The strip under the bar shows each core. The right side shows cores and 1-min load. |
| `MEM` | Used = total − *available* (page cache doesn't count). Swap is shown when in use. |
| `SHM` | `/dev/shm` (tmpfs) used / size. This memory is held until the files are deleted. |
| GPU row | index · utilisation · VRAM bar · used/total · temperature · power |
| colours | load (CPU, GPU): teal → green → amber → red · capacity (MEM, SHM, VRAM): blue → purple → red |
| green GPU index | Idle GPU (util < 10 % and VRAM < 5 %, configurable). Counted per server and in the header. |
| status | `●` up · `◐` stale (no data for 5 s) · spinner = connecting · `✗` offline, with the reason and a retry countdown |

**Keys:**

| key | action |
|---|---|
| `q`, `Ctrl-C` | quit |
| arrows, `hjkl` | move the selection |
| `Enter` | zoom into a server (`Esc` to go back) |
| `v` | view: auto, cards, compact, rows, tiles |
| `s` | sort: config, name, cpu, gpu (idle first), vram (free first) |
| `p` | pause the display |
| `r` | reconnect now |
| `Ctrl-Z` | suspend |
| `Ctrl-L` | redraw |
| `?` | help and legend |

## How it works

```
clustertop ──┬─ ssh host1 'sh -s' ◄─ bootstrap ─► collector (in memory) ─┐
 (one thread │                                                           ├─ "@CT {json}"
  per host)  └─ ssh hostN 'sh -s' ◄─ bootstrap ─► collector (in memory) ─┘   once per interval
```

* **Transport.** The system `ssh` runs with `BatchMode=yes` (it never prompts),
  keep-alives, `ClearAllForwardings`, and its own process group. Your
  `~/.ssh/config`, agent, ProxyJump and ControlMaster all apply. Host-key checking
  follows your SSH settings; clustertop never weakens it.
* **Collector.** About 15 KB is streamed over the session's stdin and run from memory:
  `/proc/stat`, `/proc/meminfo`, `statvfs(/dev/shm)`, and GPUs via NVML (ctypes), with
  fallbacks to `nvidia-smi` and AMD sysfs. It works with Python 2.7/3.x, or with a POSIX
  `sh` fallback when there is no Python. It exits as soon as its stdin closes, so
  nothing lingers on the servers.
* **UI.** ratatui renders only the cells that changed, inside synchronized-update
  frames (no flicker).

### Reliability

* Each server runs in its own thread and process group, with panics caught: one broken
  server never stalls the others. Rendering is guarded per card as well.
* Reconnect with jittered back-off (1 → 30 s). SSH keep-alives detect dead links in
  about 15 s. The data watchdog marks a server stale after 5 s and reconnects after 25 s;
  if `ssh` ignores SIGTERM (stopped or wedged), it gets SIGKILL after 3 s.
* GPU sampling runs in its own thread on the server, so a hung driver shows a warning
  while CPU and RAM keep flowing.
* Errors are actionable: unknown host key, auth failure, DNS, refused, no route, timeout.
* The terminal is always restored: on quit, error, panic, SIGTERM/SIGHUP, and Ctrl-Z/`fg`.
  No reliance on terminal queries that some multiplexers never answer.
* Login banners and `.bashrc` output are ignored. Only tagged protocol lines are parsed,
  and fields are read leniently.

### Footprint (measured: 5 servers × 8 H100, 1 s interval)

| | |
|---|---|
| clustertop process | ≈ 0.5 % of one core |
| per server | 0.3–0.7 % of one core, ≈ 30 MB RSS, one SSH session |
| binary | 1.7 MB, static (musl), no runtime dependencies |

## Troubleshooting

* **`unknown host key`**: run `ssh <host>` once, or pass `-o StrictHostKeyChecking=accept-new`.
* **`ssh auth failed`**: install your key with `ssh-copy-id <host>`.
* **Password or 2FA servers**: keep an authenticated ControlMaster connection open
  (`ControlMaster auto`, `ControlPath ~/.ssh/cm-%r@%h:%p`, `ControlPersist 4h` in
  `~/.ssh/config`, then log in once). clustertop reuses it.
* **Odd glyphs**: use `--ascii`. **Strange colours**: use `--color 256`.
* **Support logs**: run with `--log /tmp/clustertop.log` to record connections and errors.

## Development

```bash
cargo test                                   # unit + integration (layouts, collector, rendering)
CLUSTERTOP_TEST_HOSTS="10.0.0.11 10.0.0.12" cargo test --release --test live -- --ignored   # real servers
cargo clippy --all-targets -- -D warnings
MAINTAINER="Name <email>" packaging/build-release.sh   # dist/: tarball, .deb, SHA256SUMS
```

| path | role |
|---|---|
| `src/worker.rs` | SSH sessions, reconnect, watchdog |
| `src/protocol.rs` | wire format |
| `assets/collector.py`, `assets/bootstrap.sh` | remote side (keep Python 2.7-compatible) |
| `src/ui/layout.rs` | the density ladder (the one-screen guarantee) |
| `src/ui/*.rs` | rendering |

CI (`.github/workflows/ci.yml`) runs fmt, clippy, tests and packaging.

> **License:** not yet chosen. Add a `LICENSE` file (and the `license` field in
> `Cargo.toml`) before distributing.
