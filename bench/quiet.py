"""量时间、量 CPU 的脚本共用的「机器安静」约定（帮手三十二，2026-11-26）。

约定的文件是 `~/.cache/litemiyu-try/quiet.pid`：谁要安静地量，等到这个文件不存在（或者里面的 pid 已经死了），把自己的 pid
写进去，整批量完（脚本退出）才删；一次最多占 90 分钟，再久放掉 15 分钟再占。机器不安静（1 分钟负载不低于 1.5，或者有别的进程
占着一个核以上，不只是编译）时不占着文件空等，闲下来再占；占着以后再等：没有别的 cargo、rustc、qemu 在跑（照命令行认，同 `ps -eo pid,args | grep -E
'[c]argo|[r]ustc|[q]emu'`，另加别的帮手的 `redlines.py`、`realuse.py`、`order.py`、`quit.py`、`toolcmp.py`；照程序本身认，
包着它们的 shell、经 `ssh` 交给别的机器跑的不算），1 分钟负载低于 [`LOAD`]；不满足的占着等。

[`Watch`] 在量的那一段里每秒看一次：中途冒出 cargo、rustc、qemu 的，这一轮记成作废（调的一方重量），连同每秒的负载一起交回。

用法：

    with quiet.Held() as held:          # 占着文件等到安静（出来不放，脚本退出才删）
        with quiet.Watch() as w:        # 量一轮
            ...
        if w.spoiled: 重量这一轮
"""

import atexit
import os
import re
import signal
import sys
import threading
import time

PIDFILE = os.path.expanduser("~/.cache/litemiyu-try/quiet.pid")
LOAD = 1.5
# 编译、模拟器，和别的帮手的量尺、排函数（它们在量的时候不能撞上；2026-11-27 加了后五个）。
BUSY = re.compile(rb"cargo|rustc|qemu|redlines\.py|realuse\.py|order\.py|quit\.py|toolcmp\.py")


def load1():
    with open("/proc/loadavg") as f:
        return float(f.read().split()[0])


def busy():
    """在跑的 cargo、rustc、qemu 和别的帮手的量尺（照命令行认），交回 [(pid, 命令行的头 120 个字)]。自己、自己的子孙进程不算
    （自己起的 `redlines.py` 底下的 `realuse.py`），自己的父进程一串也不算（`run` 这一类包着它的脚本）。"""
    mine = {os.getpid()} | descendants(os.getpid()) | ancestors(os.getpid())
    found = []
    for name in os.listdir("/proc"):
        if not name.isdigit() or int(name) in mine:
            continue
        try:
            with open(f"/proc/{name}/cmdline", "rb") as f:
                cmd = f.read().replace(b"\0", b" ")
        except OSError:
            continue
        # 照真在跑的程序认：程序本身是 cargo、rustc、qemu，或者是 python 在跑那几个脚本。包着它们的 shell（命令行里只是写着这些
        # 名字，有的是一直在等的循环）不算：它们真起了的子进程照样认得出。经 ssh 交给别的机器跑的也不算。
        args = cmd.split(b" ")
        prog = os.path.basename(args[0])
        real = (prog in (b"cargo", b"rustc", b"clippy-driver") or prog.startswith(b"qemu")
                or (prog.startswith(b"python") and BUSY.search(cmd) is not None))
        if real:
            found.append((int(name), cmd[:120].decode("utf-8", "replace")))
    return found


def ancestors(pid):
    """`pid` 的父进程一直到 1。"""
    out = set()
    while pid > 1:
        try:
            with open(f"/proc/{pid}/stat") as f:
                pid = int(f.read().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            break
        out.add(pid)
    return out


def descendants(root):
    """`root` 的所有子孙进程。"""
    kids = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat") as f:
                ppid = int(f.read().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            continue
        kids.setdefault(ppid, []).append(int(name))
    out, todo = set(), [root]
    while todo:
        p = todo.pop()
        for c in kids.get(p, []):
            if c not in out:
                out.add(c)
                todo.append(c)
    return out


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _holder():
    try:
        with open(PIDFILE) as f:
            return int(f.read().strip() or 0)
    except (OSError, ValueError):
        return None


def _take():
    """文件不在、或者里面的 pid 死了，写进自己的 pid：成了交回 True。"""
    holder = _holder()
    if holder is not None and holder != os.getpid() and _alive(holder):
        return False
    if holder is not None and holder != os.getpid():
        try:
            os.remove(PIDFILE)
        except FileNotFoundError:
            pass
    try:
        fd = os.open(PIDFILE, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        return False
    with os.fdopen(fd, "w") as f:
        f.write(f"{os.getpid()}\n")
    return True


def release():
    """文件里是自己的 pid 才删。"""
    _held_since[0] = None
    if _holder() == os.getpid():
        try:
            os.remove(PIDFILE)
        except FileNotFoundError:
            pass


def _on_signal(signum, _frame):
    release()
    sys.exit(128 + signum)


atexit.register(release)
for _sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
    signal.signal(_sig, _on_signal)


HOLD_MAX = 90 * 60
BREAK = 15 * 60
_held_since = [None]


def holding():
    """文件是自己占着的，或者是包着自己的脚本（父进程一串里的）占着的（一批量好几项，外面那一层一直占着）。"""
    holder = _holder()
    if holder is not None and holder != os.getpid() and holder in ancestors(os.getpid()):
        if _held_since[0] is None:
            _held_since[0] = time.monotonic()
        return True
    return _held_since[0] is not None and holder == os.getpid()


def hogs(exclude=(), threshold=1.0, seconds=1.0):
    """这一段时间里占到 `threshold` 个核以上的进程（不只是 cargo、rustc、qemu：2026-11-26 晚上主人自己开的程序占着五六个核，
    照命令行查不出来）。`exclude` 里的 pid 和自己不算。交回 [(pid, 占了几个核, 命令行的头 80 个字)]。"""
    def ticks():
        out = {}
        for name in os.listdir("/proc"):
            if not name.isdigit():
                continue
            try:
                with open(f"/proc/{name}/stat") as f:
                    fields = f.read().rsplit(")", 1)[1].split()
                out[int(name)] = int(fields[11]) + int(fields[12])
            except (OSError, IndexError, ValueError):
                continue
        return out

    skip = set(exclude) | {os.getpid()}
    a = ticks()
    time.sleep(seconds)
    b = ticks()
    hz = os.sysconf("SC_CLK_TCK")
    found = []
    for pid, t in b.items():
        cores = (t - a.get(pid, t)) / hz / seconds
        if cores > threshold and pid not in skip:
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as f:
                    cmd = f.read().replace(b"\0", b" ")[:80].decode("utf-8", "replace")
            except OSError:
                cmd = "?"
            found.append((pid, round(cores, 1), cmd))
    return found


def acquire(timeout=8 * 3600, log=sys.stderr):
    """要安静地量：先**不占文件**等到机器真的闲（1 分钟负载低于 [`LOAD`]、没有别的进程占到一个核以上；机器不安静时占着也
    安静不下来，还挡着别人量内存，2026-11-26 晚上改的），再占住 quiet.pid（被活着的别人占着的先等它消失），占着等 cargo、rustc、
    qemu 收完、再核一遍负载，交回这时的负载。占了以后一直占到这个脚本退出（`atexit`、信号里删）；占过 [`HOLD_MAX`]（90 分钟）的，
    放掉 [`BREAK`]（15 分钟）再占。等的时候每分钟看一次。"""
    if os.environ.get("H32_TRIAL"):
        # 只为试跑剧本：不等、不拿文件（这样量出来的数不作数）。
        return load1()
    end = time.monotonic() + timeout
    said = 0.0
    while time.monotonic() < end:
        if holding() and time.monotonic() - _held_since[0] > HOLD_MAX:
            print("[quiet] 占了 90 分钟，放掉 15 分钟", file=log, flush=True)
            release()
            time.sleep(BREAK)
        load = load1()
        others = busy()
        if others:
            # 别的帮手在量、有人在编译：占着文件等它们收完（它们开下一件重活以前看得到有人在等），2026-11-27 改。
            if not holding() and _take():
                _held_since[0] = time.monotonic()
            why = f"占着 quiet.pid 等：在跑 {others[0][1][:60]}" if holding() else f"quiet.pid 被 {_holder()} 占着"
        else:
            heavy = hogs() if load < LOAD else []
            if load < LOAD and not heavy:
                if holding() or _take():
                    if not holding():
                        _held_since[0] = time.monotonic()
                    load = load1()
                    if load < LOAD and not hogs() and not busy():
                        return load
                why = f"quiet.pid 被 {_holder()} 占着" if not holding() else "刚占上又不安静了"
            else:
                # 不是编译、不是量尺，是别的程序占着核（主人在用电脑）：不占着文件空等。
                if holding():
                    release()
                why = f"负载 {load:.2f}" + (f"，占核的：{heavy[0]}" if heavy else "")
        if time.monotonic() - said > 600:
            print(f"[quiet] 等机器安静（不占文件）：{why}", file=log, flush=True)
            said = time.monotonic()
        time.sleep(60)
    raise SystemExit("[quiet] 等了太久，机器一直不安静")


def wait_free(timeout=6 * 3600, log=sys.stderr):
    """重活（编译、垫大上下文）开始以前：等到没有人占着 quiet.pid（不拿它）。"""
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        holder = _holder()
        if holder is None or holder == os.getpid() or not _alive(holder):
            return
        time.sleep(10)
    raise SystemExit("[quiet] 别人一直在量")


class Held:
    """`with Held():` 占着 quiet.pid 等到机器安静（[`acquire`]）。出来时不放：整批量完、脚本退出时才删（`atexit`）。"""

    def __enter__(self):
        self.load = acquire()
        return self

    def __exit__(self, *_exc):
        return False


class Watch(threading.Thread):
    """量一轮时每秒看一次有没有 cargo、rustc、qemu 冒出来、负载多少。`spoiled`：中途有人编译了（这一轮作废）。"""

    def __init__(self, every=1.0, mine=(), strict_end=True):
        super().__init__(daemon=True)
        # 量完以后再读一次负载，不低于 [`LOAD`] 的这一轮不算（轻的几项）。自己就把负载抬高的（多会话剧本、走到 88 万 token）
        # 给 False：只看量的过程中有没有别人占核。
        self.strict_end = strict_end
        self.every = every
        # 自己起的进程（被测的程序、它起的命令、假服务器在这个进程里）：占核不算别人。调的一方在量的过程中可以往里加。
        self.mine = set(mine)
        self.loads = []
        self.seen = []
        self.stop = threading.Event()

    def run(self):
        while not self.stop.is_set():
            self.loads.append(load1())
            found = busy()
            if found:
                self.seen.extend(found[:2])
            # 别人的进程占到一个核以上（不只是编译）：这一轮作废。自己的子孙进程不算。
            for pid, cores, cmd in hogs(exclude=self.mine | descendants(os.getpid()), seconds=self.every):
                self.seen.append((pid, f"占 {cores} 核：{cmd}"))

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *_exc):
        self.stop.set()
        self.join()
        self.loads.append(load1())
        return False

    @property
    def spoiled(self):
        return bool(self.seen) or (self.strict_end and self.loads[-1] >= LOAD)

    def summary(self):
        return {"load_min": min(self.loads), "load_max": max(self.loads), "load_first": self.loads[0], "load_last": self.loads[-1],
                "strict_end": self.strict_end, "spoiled": self.spoiled, "seen": [c for _, c in self.seen[:3]]}
