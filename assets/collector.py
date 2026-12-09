# cgtop remote collector -- streamed over SSH stdin and run from memory.
# MUST stay compatible with Python 2.7 and 3.x (no f-strings, no nonlocal, no :=).
# Protocol: one line per message, "@CT " + compact JSON (see src/protocol.rs).
import os, sys, time, json, threading, socket, re, subprocess
try:
    import ctypes
except Exception:
    ctypes = None

IV = max(0.2, float(os.environ.get("CT_INTERVAL") or 1))
MIB = 1048576


def emit(obj):
    try:
        sys.stdout.write("@CT " + json.dumps(obj, separators=(",", ":")) + "\n")
        sys.stdout.flush()
    except Exception:
        os._exit(0)


def watch_stdin():
    # The client keeps our stdin open for as long as it watches us.
    # EOF means it is gone: leave immediately, never linger on a server.
    # Lines are commands: P1 = process list wanted (renews a 15 s lease), P0 = done.
    buf = b""
    try:
        while True:
            d = os.read(0, 65536)
            if not d:
                break
            buf = (buf + d)[-4096:]
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                line = line.strip()
                if line == b"P1":
                    PROCS.renew()
                elif line == b"P0":
                    PROCS.stop()
    except Exception:
        pass
    os._exit(0)


def slurp(path):
    f = open(path)
    try:
        return f.read()
    finally:
        f.close()


def slurpb(path):
    f = open(path, "rb")
    try:
        return f.read()
    finally:
        f.close()


class Procs(object):
    """Per-process sampling, only while a client is looking: a lease the client
    renews with "P1" on our stdin; "P0" or 15 s without renewal ends it."""

    def __init__(self):
        self.until, self.prev, self.prev_t, self.users = 0.0, {}, None, {}
        try:
            self.clk, self.page = os.sysconf("SC_CLK_TCK"), os.sysconf("SC_PAGE_SIZE")
        except (ValueError, OSError, AttributeError):
            self.clk, self.page = 100, 4096

    def wanted(self):
        return time.time() < self.until

    def renew(self):
        self.until = time.time() + 15

    def stop(self):
        self.until, self.prev, self.prev_t = 0.0, {}, None

    def user(self, uid):
        u = self.users.get(uid)
        if u is None:
            try:
                import pwd
                u = pwd.getpwuid(uid).pw_name
            except Exception:
                u = str(uid)
            self.users[uid] = u
        return u

    def sample(self, gpu):
        """Top processes by CPU and by memory plus every GPU user (None on the
        first call: CPU %% needs two readings)."""
        now = time.time()
        dt = now - self.prev_t if self.prev_t else 0.0
        cur, rows = {}, []
        for name in os.listdir("/proc"):
            if not name.isdigit():
                continue
            try:
                st = slurpb("/proc/%s/stat" % name).decode("utf-8", "replace")
            except Exception:
                continue
            r = st.rfind(")")
            f = st[r + 2:].split()
            if r < 0 or len(f) < 22 or f[1] == "2" or name == "2":
                continue  # kernel threads are hidden, like htop's default
            key = name + ":" + f[19]  # pid + start time: immune to pid reuse
            ticks = int(f[11]) + int(f[12])
            cur[key] = ticks
            cpu = 0.0
            if dt > 0 and key in self.prev:
                cpu = round(100.0 * (ticks - self.prev[key]) / self.clk / dt, 1)
            rows.append((int(name), cpu, int(f[21]) * self.page, f[0], int(f[17]), st[st.find("(") + 1:r]))
        first = self.prev_t is None
        self.prev, self.prev_t = cur, now
        if first:
            return None
        keep = {}
        for x in sorted(rows, key=lambda x: -x[1])[:120] + sorted(rows, key=lambda x: -x[2])[:40]:
            keep[x[0]] = x
        for x in rows:
            if x[0] in gpu:
                keep[x[0]] = x
        out = []
        for pid in keep:
            x = keep[pid]
            try:
                uid = os.stat("/proc/%d" % pid).st_uid
                cmd = slurpb("/proc/%d/cmdline" % pid).replace(b"\0", b" ").strip()
            except Exception:
                continue  # it just exited
            cmd = cmd.decode("utf-8", "replace")[:400] if cmd else "[" + x[5] + "]"
            g = gpu.get(pid)
            out.append([pid, self.user(uid), x[1], x[2], x[3], x[4], g[0] if g else None,
                        g[1] if g else None, ",".join([str(i) for i in g[2]]) if g else "", cmd])
        return {"t": "p", "n": len(rows), "procs": out}


PROCS = Procs()


def readint(path, div=1):
    try:
        return int(slurp(path).strip()) // div
    except Exception:
        return None


def cpu_times():
    out = []
    for line in slurp("/proc/stat").splitlines():
        if not line.startswith("cpu"):
            break
        f = line.split()
        v = ([int(x) for x in f[1:9]] + [0] * 8)[:8]
        out.append((f[0], sum(v), v[3] + v[4]))
    return out


def busy(a, b):
    dt = b[1] - a[1]
    if dt <= 0:
        return 0.0
    return max(0.0, min(100.0, 100.0 * (dt - (b[2] - a[2])) / dt))


def mem():
    m = {}
    for line in slurp("/proc/meminfo").splitlines():
        k, _, v = line.partition(":")
        try:
            m[k] = int(v.split()[0]) * 1024
        except (ValueError, IndexError):
            pass
    t = m.get("MemTotal", 0)
    a = m.get("MemAvailable")
    if a is None:
        a = m.get("MemFree", 0) + m.get("Buffers", 0) + m.get("Cached", 0)
    st = m.get("SwapTotal", 0)
    return [t, max(0, t - a), st, max(0, st - m.get("SwapFree", 0))]


def shm():
    try:
        s = os.statvfs("/dev/shm")
        return [s.f_blocks * s.f_frsize, (s.f_blocks - s.f_bfree) * s.f_frsize]
    except Exception:
        return None


def cpu_model():
    try:
        for line in slurp("/proc/cpuinfo").splitlines():
            k, _, v = line.partition(":")
            if k.strip() in ("model name", "Model", "Hardware", "cpu model"):
                return v.strip()
    except Exception:
        pass
    return ""


def num(x):
    try:
        return float(x)
    except (TypeError, ValueError):
        return None


def inum(x):
    x = num(x)
    return None if x is None else int(round(x))


class Nvml(object):
    name = "nvml"

    def __init__(self):
        if ctypes is None:
            raise LookupError("no ctypes")
        lib = None
        for n in ("libnvidia-ml.so.1", "libnvidia-ml.so",
                  "/usr/lib/x86_64-linux-gnu/libnvidia-ml.so.1", "/usr/lib64/libnvidia-ml.so.1",
                  "/usr/lib/aarch64-linux-gnu/libnvidia-ml.so.1", "/usr/lib/wsl/lib/libnvidia-ml.so.1"):
            try:
                lib = ctypes.CDLL(n)
                break
            except OSError:
                pass
        if lib is None:
            raise LookupError("libnvidia-ml not found")
        self.lib = lib
        try:
            lib.nvmlErrorString.restype = ctypes.c_char_p
        except AttributeError:
            pass
        self.call(getattr(lib, "nvmlInit_v2", None) or lib.nvmlInit, "init")
        count_fn = getattr(lib, "nvmlDeviceGetCount_v2", None) or lib.nvmlDeviceGetCount
        handle_fn = getattr(lib, "nvmlDeviceGetHandleByIndex_v2", None) or lib.nvmlDeviceGetHandleByIndex
        self.mem2_fn = getattr(lib, "nvmlDeviceGetMemoryInfo_v2", None)

        class Util(ctypes.Structure):
            _fields_ = [("gpu", ctypes.c_uint), ("memory", ctypes.c_uint)]

        class Mem1(ctypes.Structure):
            _fields_ = [("total", ctypes.c_ulonglong), ("free", ctypes.c_ulonglong),
                        ("used", ctypes.c_ulonglong)]

        class Mem2(ctypes.Structure):
            _fields_ = [("version", ctypes.c_uint), ("total", ctypes.c_ulonglong),
                        ("reserved", ctypes.c_ulonglong), ("free", ctypes.c_ulonglong),
                        ("used", ctypes.c_ulonglong)]

        self.Util, self.Mem1, self.Mem2 = Util, Mem1, Mem2
        self.mem2_ver = ctypes.sizeof(Mem2) | (2 << 24)

        class PInfo(ctypes.Structure):  # nvmlProcessInfo_t as used by _v2 / _v3
            _fields_ = [("pid", ctypes.c_uint), ("usedGpuMemory", ctypes.c_ulonglong),
                        ("gpuInstanceId", ctypes.c_uint), ("computeInstanceId", ctypes.c_uint)]

        class PInfo1(ctypes.Structure):  # the original, pre-_v2 layout
            _fields_ = [("pid", ctypes.c_uint), ("usedGpuMemory", ctypes.c_ulonglong)]

        class PUtil(ctypes.Structure):  # nvmlProcessUtilizationSample_t
            _fields_ = [("pid", ctypes.c_uint), ("timeStamp", ctypes.c_ulonglong), ("smUtil", ctypes.c_uint),
                        ("memUtil", ctypes.c_uint), ("encUtil", ctypes.c_uint), ("decUtil", ctypes.c_uint)]

        self.PUtil = PUtil
        f = (getattr(lib, "nvmlDeviceGetComputeRunningProcesses_v3", None)
             or getattr(lib, "nvmlDeviceGetComputeRunningProcesses_v2", None))
        self.plist_fn, self.PInfo = (f, PInfo) if f else (getattr(lib, "nvmlDeviceGetComputeRunningProcesses", None), PInfo1)
        self.putil_fn = getattr(lib, "nvmlDeviceGetProcessUtilization", None)
        n = ctypes.c_uint(0)
        self.call(count_fn, "device count", ctypes.byref(n))
        self.handles, self.names = [], []
        self.skip, self.caps, self.cap_at = set(), {}, 0.0
        for i in range(n.value):
            h = ctypes.c_void_p()
            if handle_fn(ctypes.c_uint(i), ctypes.byref(h)) != 0:
                h = None
            self.handles.append(h)
            self.names.append(self.dev_name(h))

    def err(self, rc):
        try:
            s = self.lib.nvmlErrorString(rc)
            return s.decode("utf-8", "replace") if isinstance(s, bytes) else str(s)
        except Exception:
            return "error %d" % rc

    def call(self, fn, what, *args):
        rc = fn(*args)
        if rc != 0:
            raise RuntimeError("NVML %s: %s" % (what, self.err(rc)))

    def dev_name(self, h):
        if h is None:
            return "GPU (unavailable)"
        buf = ctypes.create_string_buffer(96)
        if self.lib.nvmlDeviceGetName(h, buf, ctypes.c_uint(96)) != 0:
            return "NVIDIA GPU"
        v = buf.value
        return v.decode("utf-8", "replace") if isinstance(v, bytes) else v

    def sample(self):
        lib, by, out, skip = self.lib, ctypes.byref, [], self.skip
        u, m1, m2, x = self.Util(), self.Mem1(), self.Mem2(), ctypes.c_uint()
        refresh_cap = time.time() >= self.cap_at
        if refresh_cap:  # the enforced power limit rarely changes: once a minute is plenty
            self.cap_at = time.time() + 60
        for i, h in enumerate(self.handles):
            r = [i, None, None, None, None, None, None, None, None]
            out.append(r)
            if h is None:
                r[8] = "unavailable"
                continue
            rc = lib.nvmlDeviceGetUtilizationRates(h, by(u)) if (i, 1) not in skip else 3
            if rc == 0:
                r[1] = u.gpu
            elif rc == 15:  # NVML_ERROR_GPU_IS_LOST
                r[8] = "GPU lost (fell off the bus?)"
                continue
            elif rc == 3:  # NOT_SUPPORTED (e.g. MIG): never ask again
                skip.add((i, 1))
            ok = False
            if self.mem2_fn is not None:
                m2.version = self.mem2_ver
                if self.mem2_fn(h, by(m2)) == 0:
                    r[2], r[3], ok = int(m2.used // MIB), int(m2.total // MIB), True
                else:
                    self.mem2_fn = None
            if not ok and lib.nvmlDeviceGetMemoryInfo(h, by(m1)) == 0:
                r[2], r[3] = int(m1.used // MIB), int(m1.total // MIB)
            for k, call in ((4, lambda: lib.nvmlDeviceGetTemperature(h, 0, by(x))),
                            (5, lambda: lib.nvmlDeviceGetPowerUsage(h, by(x))),
                            (7, lambda: lib.nvmlDeviceGetFanSpeed(h, by(x)))):
                if (i, k) in skip:
                    continue
                rc = call()
                if rc == 0:
                    r[k] = int(round(x.value / 1000.0)) if k == 5 else x.value
                elif rc == 3:  # NOT_SUPPORTED: e.g. no fan on passively cooled GPUs
                    skip.add((i, k))
            if refresh_cap:
                self.caps[i] = int(round(x.value / 1000.0)) \
                    if lib.nvmlDeviceGetEnforcedPowerLimit(h, by(x)) == 0 else None
            r[6] = self.caps.get(i)
        return out


def _nvml_procs(self):
    """{pid: [VRAM MiB, SM util % or None, [gpu indices]]} for compute processes."""
    by, out = ctypes.byref, {}
    since = ctypes.c_ulonglong(int((time.time() - max(3 * IV, 3.0)) * 1e6))
    for i, h in enumerate(self.handles):
        if h is None:
            continue
        if self.plist_fn is not None:
            n = ctypes.c_uint(0)
            if self.plist_fn(h, by(n), None) == 7 and n.value:  # NVML_ERROR_INSUFFICIENT_SIZE
                cap = n.value + 8
                arr, n.value = (self.PInfo * cap)(), cap
                if self.plist_fn(h, by(n), arr) == 0:
                    for p in arr[:min(n.value, cap)]:
                        e = out.setdefault(int(p.pid), [0, None, []])
                        if p.usedGpuMemory < (1 << 63):  # else NVML_VALUE_NOT_AVAILABLE
                            e[0] += int(p.usedGpuMemory // MIB)
                        if i not in e[2]:
                            e[2].append(i)
        if self.putil_fn is not None:
            n = ctypes.c_uint(0)
            if self.putil_fn(h, None, by(n), since) == 7 and n.value:
                arr = (self.PUtil * n.value)()
                if self.putil_fn(h, arr, by(n), since) == 0:
                    for p in arr[:n.value]:
                        e = out.setdefault(int(p.pid), [0, None, []])
                        e[1] = max(e[1] or 0, int(p.smUtil))
                        if i not in e[2]:
                            e[2].append(i)
    # guard against an unexpected struct layout: keep only pids that exist
    return dict((p, v) for p, v in out.items() if p > 0 and os.path.exists("/proc/%d" % p))


Nvml.procs = _nvml_procs


class Smi(object):
    name = "nvidia-smi"
    Q = "index,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,fan.speed"

    def __init__(self):
        self.exe = None
        for d in os.environ.get("PATH", "").split(os.pathsep) + ["/usr/bin", "/usr/local/bin"]:
            p = os.path.join(d or ".", "nvidia-smi")
            if os.path.isfile(p) and os.access(p, os.X_OK):
                self.exe = p
                break
        if not self.exe:
            raise LookupError("nvidia-smi not found")
        self.names = []
        self.sample()

    def sample(self):
        p = subprocess.Popen([self.exe, "--query-gpu=" + self.Q, "--format=csv,noheader,nounits"],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        text = p.communicate()[0].decode("utf-8", "replace")
        if p.returncode != 0:
            raise RuntimeError((text.strip().splitlines() or ["nvidia-smi failed"])[-1])
        out, names = [], []
        for line in text.splitlines():
            f = [s.strip() for s in line.split(",")]
            if len(f) < 9:
                continue
            v = f[-7:]
            names.append(",".join(f[1:-7]).strip())
            out.append([len(out), inum(v[0]), inum(v[1]), inum(v[2]), inum(v[3]),
                        inum(v[4]), inum(v[5]), inum(v[6]), None])
        self.names = names
        return out


class Amd(object):
    name = "amdgpu"

    def __init__(self):
        base, cards = "/sys/class/drm", []
        try:
            entries = os.listdir(base)
        except OSError:
            entries = []
        for e in entries:
            mt = re.match(r"card(\d+)$", e)
            d = os.path.join(base, e, "device")
            if mt and os.path.exists(os.path.join(d, "gpu_busy_percent")):
                cards.append((int(mt.group(1)), d))
        if not cards:
            raise LookupError("no amdgpu")
        self.devs = [d for _, d in sorted(cards)]
        self.hw, self.names = [], []
        for d in self.devs:
            hw = None
            try:
                hs = sorted(os.listdir(os.path.join(d, "hwmon")))
                if hs:
                    hw = os.path.join(d, "hwmon", hs[0])
            except OSError:
                pass
            self.hw.append(hw)
            try:
                self.names.append(slurp(os.path.join(d, "product_name")).strip() or "AMD GPU")
            except Exception:
                self.names.append("AMD GPU")

    def sample(self):
        out = []
        for i, d in enumerate(self.devs):
            hw = self.hw[i]
            temp = pw = cap = None
            if hw:
                temp = readint(os.path.join(hw, "temp1_input"), 1000)
                pw = readint(os.path.join(hw, "power1_average"), 1000000)
                if pw is None:
                    pw = readint(os.path.join(hw, "power1_input"), 1000000)
                cap = readint(os.path.join(hw, "power1_cap"), 1000000)
            out.append([i, readint(os.path.join(d, "gpu_busy_percent")),
                        readint(os.path.join(d, "mem_info_vram_used"), MIB),
                        readint(os.path.join(d, "mem_info_vram_total"), MIB),
                        temp, pw, cap, None, None])
        return out


class Gpus(threading.Thread):
    """Samples GPUs in its own thread: a wedged driver can never stall CPU/RAM data."""

    def __init__(self):
        threading.Thread.__init__(self)
        self.daemon = True
        self.rows, self.names, self.err, self.backend = [], [], None, ""
        self.proc_gpu = {}
        self.ready = False
        self.busy_since = None

    def setup(self):
        found, errs = [], []
        try:
            found.append(Nvml())
        except LookupError:
            try:
                found.append(Smi())
            except LookupError:
                pass
            except Exception as e:
                errs.append(str(e))
        except Exception as e:
            errs.append(str(e))
        try:
            found.append(Amd())
        except Exception:
            pass
        self.backend = "+".join([b.name for b in found])
        return found, errs

    def run(self):
        backends, retry = None, 0.0
        while True:
            t0 = time.time()
            self.busy_since = t0
            if backends is None and t0 >= retry:
                backends, errs = self.setup()
                self.err = "; ".join(errs) or None
                if not backends:
                    backends, retry = None, t0 + 30
                    self.rows, self.names = [], []
            if backends:
                try:
                    rows, names = [], []
                    for b in backends:
                        for r in b.sample():
                            r[0] = len(rows)
                            rows.append(r)
                        names.extend(b.names)
                    self.rows, self.names, self.err = rows, names, None
                    if PROCS.wanted():
                        pg = {}
                        for b in backends:
                            if hasattr(b, "procs"):
                                try:
                                    pg.update(b.procs())
                                except Exception:
                                    pass
                        self.proc_gpu = pg
                    elif self.proc_gpu:
                        self.proc_gpu = {}
                except Exception as e:
                    self.rows, self.err = [], str(e) or e.__class__.__name__
                    backends, retry = None, t0 + 10
            self.busy_since = None
            self.ready = True
            time.sleep(max(0.05, IV - (time.time() - t0)))


def main():
    t = threading.Thread(target=watch_stdin)
    t.daemon = True
    t.start()
    g = Gpus()
    if os.environ.get("CT_NOGPU") == "1":
        g.ready = True
    else:
        g.start()
    un = os.uname()
    prev = cpu_times()
    emit({"t": "h", "v": 1, "host": socket.gethostname(), "ncpu": max(1, len(prev) - 1),
          "model": cpu_model(), "kernel": un[2], "arch": un[4], "py": sys.version.split()[0]})
    time.sleep(min(0.25, IV))
    end = time.time() + 1.5
    while not g.ready and time.time() < end:
        time.sleep(0.05)
    sent, nxt = None, time.time() + IV
    while True:
        cur = cpu_times()
        pm = dict((c[0], c) for c in prev)
        f = {"t": "d", "ts": round(time.time(), 2), "cpu": round(busy(prev[0], cur[0]), 1),
             "cores": [int(round(busy(pm[c[0]], c))) if c[0] in pm else 0 for c in cur[1:]]}
        prev = cur
        try:
            f["mem"] = mem()
        except Exception:
            pass
        f["shm"] = shm()
        try:
            f["load"] = [float(x) for x in slurp("/proc/loadavg").split()[:3]]
            f["up"] = int(float(slurp("/proc/uptime").split()[0]))
        except Exception:
            pass
        f["gpus"] = g.rows
        names = g.names
        if names != sent:
            f["gn"], f["gb"], sent = names, g.backend, names
        b = g.busy_since
        if b is not None and time.time() - b > max(6.0, 3 * IV):
            f["gerr"] = "GPU query hung for %ds (driver busy or wedged)" % (time.time() - b)
        elif g.err:
            f["gerr"] = g.err
        emit(f)
        if PROCS.wanted():
            try:
                p = PROCS.sample(g.proc_gpu)
                if p is not None:
                    emit(p)
            except Exception as e:
                emit({"t": "p", "err": str(e) or e.__class__.__name__})
        elif PROCS.prev_t is not None:
            PROCS.stop()  # lease expired: drop the baseline
        now = time.time()
        if nxt < now - IV or nxt > now + IV:  # overran, or the wall clock jumped
            nxt = now + IV
        time.sleep(max(0.0, nxt - now))
        nxt += IV


try:
    main()
except KeyboardInterrupt:
    pass
