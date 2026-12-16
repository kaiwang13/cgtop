# cgtop

**CPU + GPU top for a whole cluster: CPU · RAM · /dev/shm · GPU · VRAM of every
server, live, on one screen.** It answers *"where is there room to run my job
right now?"* and *"who is using it?"* at a glance, whether you have 5 servers or 500.

![cgtop](docs/screenshot.png)

* Every server stays on one screen; the layout adapts to the window.
* Every GPU row has its own **utilisation and VRAM history**: a one-minute
  sparkline per card. Cards with room to spare, and a server's details, add
  nvtop-style charts with one curve per GPU.
* **Enter** opens a server's details: its card with history charts and, right
  below it, an htop-like **process list** of who uses CPU, RAM and which GPUs
  (with per-process GPU% and VRAM), sorted from highest usage down and scrollable.
* Keyboard or mouse: click to select, double-click for details, scroll with the wheel.
* It is agentless and a single static binary: nothing is installed on the servers.

## Every server on one screen

The default `auto` view never hides a server behind scrolling. It walks a density
ladder, picks the most detailed layout in which **all** servers fit, and re-plans
on every resize:

```
cards (1 GPU column) → cards (2 GPU columns) → compact cards
   → rows (1…k columns) → tiles (2 lines) → micro tiles (1 line)
```

![12, 40, 120 and 400 servers on the same 200×50 terminal](docs/one-screen.png)

*The same 200×50 terminal with 12, 40, 120 and 400 servers (simulated with `--demo`).*
Spare space is used, not wasted: it holds per-core strips and per-GPU history
charts. Names are shortened in the middle (`node0123` → `n…123`) so node numbers
stay readable. Scrolling only happens when you force a specific view, or beyond
what the screen can physically hold (about 8 cells per server).

## Server details: history, and who is using the CPU and the GPUs

Select a server and press **Enter**. Its card, with history charts, stays on top,
and the processes using the server are listed right below:

![server details](docs/details.png)

* The list shows the busiest processes by CPU and by memory, plus **every process
  using a GPU**: which GPUs it uses (`0-3`), its SM utilisation (GPU%) and its VRAM,
  read from NVML. It is sorted from highest usage down.
* **Click any column header to sort by it** (memory, GPU%, VRAM, GPU, user,
  command, …) and click it again to reverse the order; ▼/▲ in the header shows
  the direction. Processes without a value (no GPU, no VRAM) stay at the bottom
  either way. From the keyboard, `s` cycles CPU → memory → GPU% → VRAM → PID and
  `i` inverts.
* `↑↓` / `PgUp` `PgDn` / `Home` `End` scroll. The selection follows its process as
  the list re-sorts. `←→` switch to the neighbouring server; `Esc` goes back.
* On a short terminal the card gives up its charts first, so at least five
  processes stay visible.
* Processes are only sampled while a server's details are open. The client holds
  a lease that it renews every 5 s, and the server stops sampling when the lease
  ends, so servers you are not inspecting pay nothing for this feature.
* `cgtop --once --zoom 2` prints the 2nd server's details and processes, which is
  handy in scripts.

## Install

Download the package or tarball from the [latest release](https://github.com/kaiwang13/cgtop/releases/latest).

| | |
|---|---|
| Debian / Ubuntu | `sudo apt install ./cgtop_1.0.0_amd64.deb` |
| any Linux (static binary) | `tar xzf cgtop-1.0.0-x86_64-unknown-linux-musl.tar.gz && cp cgtop-*/cgtop ~/.local/bin/` |
| from source | `cargo install --git https://github.com/kaiwang13/cgtop` (Rust ≥ 1.85) |

Requirements: password-less SSH to each server (`ssh <host> true` must work without
a prompt). On the servers you need only `sh`. Python and the NVIDIA driver are used
when present, and the process list needs Python. Nothing is installed or written
on the servers.

## Quick start

```bash
cgtop 10.0.0.11 10.0.0.12 10.0.0.13      # watch these servers
cgtop -f ~/lab.hosts                     # servers from a file
cgtop -S 'gpu*'                          # Host aliases from ~/.ssh/config
cgtop --demo 40                          # try it with 40 simulated servers
cgtop --zoom 2                           # start in the 2nd server's details
cgtop --once --view rows                 # one snapshot to stdout (scripts, cron, reports)
```

To make it permanent, list your servers once and then just run `cgtop`:

```bash
mkdir -p ~/.config/cgtop
cgtop --example-config > ~/.config/cgtop/config.toml   # edit the hosts = [...] list
```

## Configuration

Precedence: built-in defaults < `~/.config/cgtop/config.toml` < command line.
See [`examples/config.toml`](examples/config.toml) for all keys: interval, ssh
options, view, sort, colours and the idle-GPU thresholds.

Servers are taken from the first of these that is set:

1. the command line (`HOST…`, `-f`, `-S`)
2. `$CGTOP_HOSTS`
3. `hosts = [...]` or `hosts_file` in `config.toml`
4. `~/.config/cgtop/hosts`

The entry syntax is `[name =] [user@]host[:port] [extra ssh args]`. `local` watches
this machine without SSH. Hosts given by IP are titled with their real hostname.

## Customising the look

The default look uses colour only where it means something:

* **Blue is load** (CPU, GPU utilisation): one colour, brighter = busier. A fully
  busy GPU is normal, so it never turns red.
* **Violet is memory** (RAM, `/dev/shm`, VRAM). It turns **amber from 85 %** and
  **red from 95 %**, when jobs are about to run out.
* Green marks idle GPUs and healthy servers; amber and red mark stale or offline
  servers and errors. Everything else is neutral grey.
* History is drawn in solid shapes: sparklines that fade with age (the newest end
  is the strongest), area charts with a crisp top edge, and one thin, continuous
  curve per GPU: curves join where they cross, and small jitter never makes a line
  flicker between two rows.
* Card titles sit on tabs; the selected server's tab is blue.
* Numbers are bright and their units muted (`62`%, `69.1`/79.6G); the footer's
  key hints are keycaps (and buttons); cards get a gutter wherever it costs no
  detail, and long process lists a scrollbar.

`--theme light` adapts it to light terminals, and `--theme classic` brings back the
original rainbow gauges. In `config.toml` you can pick a preset and override any colour,
the gauge style or the alert thresholds. All of these are optional:

```toml
[theme]
preset = "dark"                   # dark (default) | light | classic
gauges = "solid"                  # solid: one colour per gauge | gradient: colour along it
warn_at = 85                      # memory gauges turn amber from here (%) …
err_at = 95                       # … and red from here
bar = "█"                         # glyph of gauge cells (default "▆")
tabs = true                       # tabs, keycaps, spaced cards, scrollbars (classic: false)
history = "solid"                 # solid (default) | dots: braille | blocks: classic
accent = "#ff9e64"                # any role: text muted faint border accent label ok warn err
                                  #   gpu vram track panel note ink sel_bg sel_fg
load = ["#2ac3de"]                # CPU/GPU gauges, low → high (one colour = uniform)
capacity = ["#9d7cd8", "#c0a7ff"] # MEM/SHM/VRAM gauges
series = ["#7aa2f7", "#9ece6a"]   # per-GPU curve colours (cycled)
```

Every colour on screen comes from one of these roles, so a new house style is
either a config file or a new preset in `src/ui/theme.rs`. Neither touches data
collection or interpretation.

## Reading the screen

| element | meaning |
|---|---|
| `CPU` | Busy share of all cores. The strip under the bar shows each core. The right side shows cores and 1-min load. |
| `MEM` | Used = total − *available* (page cache doesn't count). Swap is shown when in use. |
| `SHM` | `/dev/shm` (tmpfs) used / size. This memory is held until the files are deleted. |
| GPU row | index · utilisation bar, % and **history** · VRAM bar, used/total and **history** · temperature · power |
| `util 1m` / `vram 1m` | how much time the history covers (two samples per cell, each the mean of a few) |
| GPU charts | one curve per GPU, colours match the `0 1 2 …` legend (short charts: the GPUs' average) |
| colours | blue = load (CPU, GPU; brighter = busier) · violet = memory (MEM, SHM, VRAM), amber from 85 %, red from 95 % · history is faded |
| green GPU index | Idle GPU (util < 10 % and VRAM < 5 %, configurable). Counted per server and in the header. |
| status | `●` up · `◐` stale (no data for 5 s) · spinner = connecting · `✗` offline, with the reason and a retry countdown |

**Keys:**

| key | action |
|---|---|
| `q`, `Ctrl-C` | quit |
| arrows, `hjkl` | move the selection |
| `Enter` | details of the selected server: history, processes below (`Esc` to go back) |
| `v` | view: auto, cards, compact, rows, tiles |
| `s` | sort servers: config, name, cpu, gpu (idle first), vram (free first); in details: sort the processes (`i` inverts) |
| `p` | pause the display |
| `r` | reconnect now |
| `Ctrl-Z` | suspend |
| `Ctrl-L` | redraw |
| `?` | help and legend |

**Mouse:** click a server to select it and double-click it for its details. In
the details, click a column header to sort by it (again to reverse) and a process to select it. The wheel
scrolls, and the key hints in the footer are buttons. Most terminals still select
text with Shift held; `--no-mouse` (or `mouse = false`) turns the mouse off.

## How it works

```
cgtop ──┬─ ssh host1 'sh -s' ◄─ bootstrap ─► collector (in memory) ─┐  "@CT {json}" per interval
        │         stdin: P1/P0 process-list lease ──────────────────►│  + process lists on demand
        └─ ssh hostN 'sh -s' … ─────────────────────────────────────┘
```

* **Transport.** cgtop runs the system `ssh` with `BatchMode=yes` (it never prompts),
  `ClearAllForwardings`, and its own process group. Your `~/.ssh/config`, agent,
  ProxyJump and ControlMaster all apply. Host-key checking follows your SSH settings;
  cgtop never weakens it.
* **Collector.** About 20 KB is streamed over the session's stdin and run from
  memory. It reads `/proc`, `statvfs(/dev/shm)`, and the GPUs via NVML (ctypes), with
  fallbacks to `nvidia-smi` and AMD sysfs. It works with Python 2.7/3.x, or with a
  POSIX `sh` fallback (no process list). It exits as soon as its stdin closes, so
  nothing lingers on the servers.
* **UI.** ratatui renders only the cells that changed, inside synchronized-update
  frames (no flicker).

### Reliability

* Each server runs in its own thread and process group, with panics caught: one broken
  server never stalls the others. Rendering is guarded per card as well.
* Reconnect uses jittered back-off (1 → 30 s). A data watchdog marks a server stale
  after 5 s and reconnects after 25 s without data; if `ssh` ignores SIGTERM, it gets
  SIGKILL after 3 s.
* **Slow logins are tolerated.** Some servers take up to a minute to authenticate,
  for example when sshd reads `authorized_keys` from a stalled NFS home. cgtop's
  keep-alive tolerance and start-up grace (3 min) let such servers connect instead
  of retrying forever, and the card says that the login is slow.
* GPU sampling runs in its own thread on the server, so a hung driver shows a warning
  while CPU and RAM keep flowing.
* Errors are actionable: unknown host key, auth failure, DNS, refused, no route, timeout.
* The terminal is always restored: on quit, error, panic, SIGTERM/SIGHUP, and Ctrl-Z/`fg`.
* **A slow terminal never falls behind.** A frame goes out only once the terminal has
  processed the previous one, so a busy VS Code or Cursor window, or a slow link, always
  gets the current state, never a backlog of old frames. A terminal that stops reading
  (its window asleep or disconnected) never blocks cgtop: keys and quitting keep
  working and memory stays flat.

### Footprint (measured: 5 servers × 8 H100, 1 s interval)

| | |
|---|---|
| cgtop process | ≈ 0.5 % of one core (also with a server's details open) |
| per server | 0.3–0.7 % of one core and ≈ 30 MB RSS, plus a few % of one core while its details are open |
| binary | ≈ 1.8 MB, static (musl), no runtime dependencies |

## Troubleshooting

* **`unknown host key`**: run `ssh <host>` once, or pass `-o StrictHostKeyChecking=accept-new`.
* **`ssh auth failed`**: install your key with `ssh-copy-id <host>`.
* **Stuck on "connecting… login is slow"**: the server takes long to log you in, so
  check its NFS mounts or shell start-up files. cgtop keeps waiting for up to 3 minutes.
* **Password or 2FA servers**: keep an authenticated ControlMaster connection open
  (`ControlMaster auto`, `ControlPath ~/.ssh/cm-%r@%h:%p`, `ControlPersist 4h` in
  `~/.ssh/config`, then log in once). cgtop reuses it.
* **Process list says "needs python"**: that server has no Python, so the POSIX-sh
  collector runs and it has no per-process data.
* **Odd glyphs**: use `--ascii`. **Strange colours**: use `--color 256`.
* **Support logs**: run with `--log /tmp/cgtop.log` to record connections and errors.

## Development

```bash
cargo test                                   # unit + integration (layouts, collector, leases, rendering)
CGTOP_TEST_HOSTS="10.0.0.11 10.0.0.12" cargo test --release --test live -- --ignored   # real servers
cargo clippy --all-targets -- -D warnings
MAINTAINER="Name <email>" packaging/build-release.sh   # dist/: tarball, .deb, SHA256SUMS
```

### Architecture: data and presentation are separate

```
 data (what is true)                         presentation (how it looks)
 ──────────────────────────────────────      ─────────────────────────────────────
 src/data/spec, config    what to watch      src/ui/theme    Palette (roles → colours),
 src/data/worker, demo    sessions, leases                   gauge style, presets, glyphs
 src/data/protocol        wire format        src/ui/layout   density ladder (geometry)
 src/data/model           host state,        src/ui/draw     bars, sparklines, charts
                          history            src/ui/card, rows, tiles, detail, procs, chrome
 src/data/view   ───────► display-ready facts: texts, fractions, idle/status,
                          cluster totals, process cells & ordering
 assets/collector.py, bootstrap.sh  remote side (keep Python 2.7-compatible)
 src/app.rs   interaction state (selection, views, details) + event loop
```

The UI depends on `data::view` and `data::model`, and nothing in `src/data/`
depends on the UI. To change the style, edit a preset or the `[theme]` config
(colours) or the renderers (arrangement); data code stays untouched. To check a
restyle, render every view to ANSI files and compare or `cat` them:
`CGTOP_SNAPSHOTS=/tmp/snaps cargo test --release --test render -- --ignored`
(`CGTOP_THEME=light` renders another preset; the README images come from the
same run).

CI (`.github/workflows/ci.yml`) runs fmt, clippy, tests and packaging.

## License

cgtop is licensed under either of

* Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
* MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.  Unless you explicitly state otherwise, any contribution
intentionally submitted for inclusion in cgtop by you, as defined in the
Apache-2.0 license, shall be dual licensed as above, without any additional terms
or conditions.
