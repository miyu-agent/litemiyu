#!/usr/bin/env python3
"""机器被压垮时还能不能用（帮手七十，2026-11-28）。

项目主人说的头号场景：电脑卡了的时候打开 agent 来修，它不能跟着卡——重压下能启动、能打字、能跑命令。只压 CPU 没意义，
要 CPU、内存、IO 一起压。这一份在用户级 systemd 的一个 scope 里造压力，被测程序也放进同一个 scope：

- 先 `systemd-run --user --scope --unit lm2press-… -p CPUQuota=… -p MemoryMax=… -p MemoryHigh=… -p MemorySwapMax=0 sleep infinity`
  建一个 scope（`sleep` 只是占着它），压力进程和被测程序起来时（`fork` 以后、`exec` 以前）把自己的进程号写进这个 scope 的
  `cgroup.procs`：同一个 cgroup，CPU 配额、内存上限一起算。
- 压力（`LEVELS`，同时最多 4 个进程，2026-11-28 定的限制：CPUQuota 不超过 200%、MemoryMax 不超过 2 GB、写盘合计不超过 2 GB）：
  一个 `yes` 死循环；一个 `dd if=/dev/zero of=/dev/null bs=<N>M` 占着 N MB 匿名内存、不停地写它（不许换出，内存上限一紧，内核只能
  回收文件页——被测程序的代码页、页缓存——一碰就重新从盘上读）；IO 是一个 `dd` 每次写 16 MB 再 `fsync`、歇一秒（整个脚本写满
  1.8 GB 就不写了），一个 `dd` 从一个 512 MB 的文件里随处读 32 MB（读进来的页算在这个 scope 的页缓存里，同程序的代码页抢地方）。
  文件都在 `--root` 下，用完删。另起一条线程每秒看全机负载，超过 16 当场停掉压力（那一档记成被打断）；每一档开始以前等全机负载降到
  12 以下。`--smoke 30` 只把最小一档的压力单独跑 30 秒，看全机负载有没有明显升高。
- 用户级的 systemd 管不了 IO：这台机器 `user@<用户编号>.service` 下放出来的控制器只有 `cpuset cpu memory pids`，`IOWeight`、
  `IOReadBandwidthMax` 这些写了也不生效，所以 IO 那一份照真的磁盘跑，不限速（压力本身已经尽量节制：写一批歇一秒）。
- 程序文件拷一份到 `--root` 下，每次起以前 `posix_fadvise(DONTNEED)` 把它从页缓存里丢掉：起的时候代码页一定从盘上读、记在这个
  scope 的账上（不然页早被别的 cgroup 缓存着，内存上限管不到它）。

量（每一档、每个程序、`--runs` 遍）：
1. 起：从 `fork` 到输入框画出来（`❯`），再打一个字到它画出来（「能打字」）。
2. 打字：连着打 100 个字，每个字从写进伪终端到它画出来的时间：中位数、p90、最慢。
3. 跑命令：说一句，假模型让它跑 `echo`，量从回车到最后那句回答画出来；另记程序收到命令结果到发出下一个请求用了多久（假模型那边看）。
4. 流式：1500 段、每段间隔 4 毫秒的回答，量画完最后一句要多久、两次画屏之间最长空了多久；回完以后 `/copy`，把复制出来的和送去的
   逐字比（掉没掉字）。
5. `Esc` 打断：每段 20 毫秒慢慢流，流了一秒按 `Esc`，量到假模型那边连接断开用了多久，再量输入框能不能打字。
6. 退出：`SIGTERM`、`SIGINT`（`kill` 发给程序本身）、关窗口（关掉伪终端的主端：内核给会话的头发 `SIGHUP`）各起一次，量从发出到
   进程没了用了多久，看终端还原了没有（回显、行编辑、退出备用屏、显示光标；关窗口的那一种伪终端没了，只看进程退没退），会话日志
   最后一行完整不完整。
7. 极小的内存上限（`--tight 8,6,4`，单位 MB，只有被测程序在 scope 里、不加别的压力）：能不能起来、说几轮、被不被杀
   （`memory.events` 的 `oom_kill`）；被杀了以后在不设上限的地方 `-c` 重开，核对日志都读得懂、最后一轮在不在；`--rescue`（应急模式，
   不写盘）同样的上限下再来一遍。

每一档量完记下 scope 的 `memory.events`、`memory.stat` 里的 `workingset_refault_file`（文件页被收走以后又读回来几次）、`memory.pressure`、
`cpu.stat` 的 `throttled_usec`。压力进程按进程号杀，scope 停掉，核对 cgroup 目录没了。

沙箱同 `scene.sandbox`；假模型只听本机回环。只用标准库。

用法：pressure.py <程序> [--pair /usr/bin/litemiyu] [--levels none,l1,l2,l3] [--runs 2] [--tight 8,6,4] [--json 文件]
"""

import argparse
import base64
import fcntl
import json
import os
import pty
import random
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import scene  # noqa: E402
import vt  # noqa: E402

CG_BASE = f"/sys/fs/cgroup/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service/app.slice"

LEVELS = {
    "none": {"cpu": None, "mem": None, "high": None, "spin": 0, "hog_mb": 0, "io": False},
    "l1": {"cpu": "200%", "mem": "64M", "high": "56M", "spin": 1, "hog_mb": 32, "io": True},
    "l2": {"cpu": "200%", "mem": "32M", "high": "28M", "spin": 1, "hog_mb": 14, "io": True},
    "l3": {"cpu": "200%", "mem": "16M", "high": "14M", "spin": 1, "hog_mb": 5, "io": True},
}
# 压力进程同时不超过 4 个（`yes` 一个、占内存的 `dd` 一个、写一个、读一个）；整个脚本写盘不超过这么多（读的那个文件 512 MB 也算在里面）。
WRITE_CAP = 1800 << 20
WRITE_CHUNK_MB = 16
LOAD_STOP = 24.0

TAG = re.compile(r"〔([a-z]+)#(\d+)〕")
ROUNDS = [30]


# ---------------------------------------------------------------- scope 和压力


class Scope:
    """一个用户级的 scope，`sleep infinity` 占着。`join` 交回给 `fork` 以后的子进程调的函数：把自己挪进来。"""

    def __init__(self, name, props):
        self.name = name
        self.unit = f"{name}.scope"
        argv = ["systemd-run", "--user", "--scope", "-q", "--unit", name]
        for k, v in props.items():
            if v is not None:
                argv += ["-p", f"{k}={v}"]
        argv += ["sleep", "infinity"]
        self.holder = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        # scope 落在哪个 slice 下照起它的那一方定（另一台测试机上排名额的脚本把活放在 `lm2.slice` 里）：照 systemd 报的 cgroup 找。
        end = time.monotonic() + 10
        self.path = None
        while self.path is None or not os.path.exists(os.path.join(self.path, "cgroup.procs")):
            if time.monotonic() > end:
                raise SystemExit(f"scope {self.unit} 没建起来")
            cg = subprocess.run(["systemctl", "--user", "show", "-p", "ControlGroup", "--value", self.unit],
                                capture_output=True, text=True).stdout.strip()
            self.path = "/sys/fs/cgroup" + cg if cg else None
            time.sleep(0.05)
        self.procs = os.path.join(self.path, "cgroup.procs")

    def join(self):
        with open(self.procs, "w") as f:
            f.write(str(os.getpid()))

    def read(self, name):
        try:
            with open(os.path.join(self.path, name)) as f:
                return f.read()
        except OSError:
            return ""

    def stats(self):
        events = dict(line.split() for line in self.read("memory.events").splitlines() if line)
        stat = dict(line.split() for line in self.read("memory.stat").splitlines() if line)
        cpu = dict(line.split() for line in self.read("cpu.stat").splitlines() if line)
        return {
            "oom_kill": int(events.get("oom_kill", 0)), "oom": int(events.get("oom", 0)), "high": int(events.get("high", 0)), "max": int(events.get("max", 0)),
            "refault_file": int(stat.get("workingset_refault_file", 0)), "pgmajfault": int(stat.get("pgmajfault", 0)),
            "throttled_ms": int(cpu.get("throttled_usec", 0)) // 1000, "pressure": self.read("memory.pressure").strip().replace("\n", " | "),
            "current_kb": int(self.read("memory.current") or 0) // 1024, "peak_kb": int(self.read("memory.peak") or 0) // 1024,
        }

    def pids(self):
        return [int(x) for x in self.read("cgroup.procs").split()]

    def close(self):
        """杀掉里面的进程（按进程号，都是这个脚本起的），停掉 scope，核对 cgroup 目录没了。交回留下的进程号。"""
        for pid in self.pids():
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        subprocess.run(["systemctl", "--user", "stop", self.unit], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            self.holder.wait(10)
        except subprocess.TimeoutExpired:
            self.holder.kill()
        end = time.monotonic() + 10
        while os.path.exists(self.path) and time.monotonic() < end:
            time.sleep(0.05)
        return self.pids() if os.path.exists(self.path) else []


class Pressure:
    """scope 里的压力，同时最多 4 个进程：`spin` 个 `yes`；一个 `dd if=/dev/zero of=/dev/null bs=<N>M`（占着 N MB 匿名内存、
    不停地写它，也吃 CPU）；IO 是一个写的 `dd`（每次 16 MB 再 `fsync`，歇一秒）和一个读的 `dd`（从 512 MB 的文件里随处读 32 MB）。
    写盘的总量照 [`WRITE_CAP`] 记着，到了不再写。全部按进程号记着，`stop` 杀掉。"""

    written = 0

    def __init__(self, scope, level, root):
        self.scope, self.level, self.root = scope, level, root
        self.procs = []
        self.stopping = False
        self.threads = []
        self.io_rounds = 0
        dn = subprocess.DEVNULL
        for _ in range(level["spin"]):
            self.procs.append(subprocess.Popen(["yes"], stdout=dn, stdin=dn, stderr=dn, preexec_fn=scope.join, start_new_session=True))
        if level["hog_mb"]:
            self.procs.append(subprocess.Popen(["dd", "if=/dev/zero", "of=/dev/null", f"bs={level['hog_mb']}M", "status=none"],
                                               stdout=dn, stdin=dn, stderr=dn, preexec_fn=scope.join, start_new_session=True))
        if level["io"]:
            self.read_file = os.path.join(root, "io-read.bin")
            self.write_file = os.path.join(root, "io-write.bin")
            if not os.path.exists(self.read_file):
                subprocess.run(["dd", "if=/dev/urandom", f"of={self.read_file}", "bs=1M", "count=512", "status=none"], check=True)
                Pressure.written += 512 << 20
            drop(self.read_file)
            for fn in (self.writer, self.reader):
                t = threading.Thread(target=fn, daemon=True)
                t.start()
                self.threads.append(t)
        time.sleep(1.0)

    def _run(self, argv):
        if self.stopping:
            return
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=self.scope.join, start_new_session=True)
        self.procs.append(p)
        p.wait()
        self.procs.remove(p)

    def writer(self):
        while not self.stopping and Pressure.written + (WRITE_CHUNK_MB << 20) <= WRITE_CAP:
            self._run(["dd", "if=/dev/zero", f"of={self.write_file}", "bs=1M", f"count={WRITE_CHUNK_MB}", "conv=fsync", "status=none"])
            Pressure.written += WRITE_CHUNK_MB << 20
            self.io_rounds += 1
            time.sleep(1.0)

    def reader(self):
        rng = random.Random(5)
        while not self.stopping:
            self._run(["dd", f"if={self.read_file}", "of=/dev/null", "bs=1M", "count=32", f"skip={rng.randint(0, 480)}", "status=none"])
            time.sleep(0.2)

    def stop(self):
        self.stopping = True
        for p in list(self.procs):
            try:
                p.kill()
            except OSError:
                pass
        for t in self.threads:
            t.join(15)
        for p in list(self.procs):
            try:
                p.wait(5)
            except (subprocess.TimeoutExpired, ValueError):
                pass
        if self.level["io"]:
            try:
                os.unlink(self.write_file)
            except OSError:
                pass


def load1():
    with open("/proc/loadavg") as f:
        return float(f.read().split()[0])


class LoadGuard(threading.Thread):
    """每秒看一次全机 1 分钟负载，超过 [`LOAD_STOP`] 就置 `tripped`、杀掉压力（量到一半的那一项照实记成被打断）。"""

    def __init__(self, pressure):
        super().__init__(daemon=True)
        self.pressure, self.tripped, self.done, self.peak = pressure, None, False, 0.0

    def run(self):
        while not self.done:
            v = load1()
            self.peak = max(self.peak, v)
            if v > LOAD_STOP and self.pressure is not None and self.tripped is None:
                self.tripped = v
                self.pressure.stop()
            time.sleep(1.0)


def drop(path):
    """把这个文件从页缓存里丢掉（没人映射着的页才丢得掉）。"""
    fd = os.open(path, os.O_RDONLY)
    try:
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)


# ---------------------------------------------------------------- 假模型


class Policy:
    def __init__(self):
        self.lock = threading.Lock()
        self.started = 0
        self.sent = {}
        self.rng = random.Random(3)

    def __call__(self, body, server):
        with self.lock:
            self.started += 1
        rng = random.Random(len(body))
        if scene.SUMMARY in body or b"Write a detailed summary of the conversation above" in body:
            return scene.Reply(scene.text(["摘要。"]))
        data = json.loads(body)
        if "tools" not in data:
            r = scene.Reply(scene.text(["题"]))
            return r
        messages = data.get("messages", [])
        at = scene.last_user(messages)
        said = scene.content_text(messages[at]) if messages else ""
        steps = sum(1 for m in messages[at + 1:] if m.get("role") == "assistant")
        m = TAG.search(said)
        if not m:
            return scene.Reply(scene.text(["好的，", "这是本机假服务器的回答。"]))
        op, k = m.group(1), int(m.group(2))
        if op == "echo":
            if steps == 0:
                r = scene.Reply(scene.calls([(f"e{k}", "shell", {"command": f"echo echo-out-{k}", "description": "echo"})]), finish="tool_calls")
                r.tag = ("echo-call", k)
                return r
            r = scene.Reply(scene.text([f"echo 跑完了 {k} 号。"]))
            r.tag = ("echo-done", k)
            return r
        if op == "stream":
            pieces = scene.markdown(random.Random(k), 1500) + [f"\n\n流式 {k} 号写完了。"]
            with self.lock:
                self.sent[k] = "".join(pieces)
            r = scene.Reply(scene.text(pieces), gap=0.004)
            r.tag = ("stream", k)
            return r
        if op == "slow":
            pieces = scene.markdown(random.Random(k), 2000)
            r = scene.Reply(scene.text(pieces), gap=0.02)
            r.tag = ("slow", k)
            return r
        if op == "round":
            # 同 realuse 的一轮：先调工具再答。
            plan = realuse.Plan(1, k, self.project, self.files)
            if steps < len(plan.rounds):
                thinking, note, cs = plan.rounds[steps]
                ev = [{"reasoning_content": p} for p in realuse.pieces(thinking, rng)] + scene.text(realuse.pieces(note, rng))
                for i, call in enumerate(cs):
                    ev.append({"tool_calls": [{"index": i, "id": call["id"], "type": "function", "function": {"name": call["function"]["name"], "arguments": call["function"]["arguments"]}}]})
                return scene.Reply(ev, finish="tool_calls")
            r = scene.Reply(scene.text(realuse.pieces(plan.answer, rng)))
            r.tag = ("round", k)
            return r
        return scene.Reply(scene.text(["好的。"]))


class Server(scene.Server):
    """同 `scene.Server`，程序中途断开的那一次也记一条（`aborted`），记下断开的时刻。"""

    def __init__(self, place, policy):
        super().__init__(place, policy)
        handler = self.httpd.RequestHandlerClass
        outer = self
        plain = handler.do_POST

        def do_post(h):
            try:
                plain(h)
            except OSError as e:
                with outer.lock:
                    outer.records.append({"head": 0, "got": 0, "first": 0, "done": time.monotonic(), "size": 0, "finish": "aborted",
                                          "tag": ("aborted", repr(e)), "out_tokens": 0, "child": False, "summary": False})
                h.close_connection = True

        handler.do_POST = do_post


# ---------------------------------------------------------------- 伪终端里的程序


class Prog:
    """在伪终端里起程序（`fork` 以后先挪进 `scope`）。边读边喂给屏幕模拟器，记每一块输出到的时刻。"""

    def __init__(self, binary, env, cwd, scope=None, args=()):
        self.binary = binary
        self.runtime = pty_run.runtime_dir()
        environ = pty_run.environment({"XDG_RUNTIME_DIR": self.runtime, **env})
        argv = [binary, *args]
        self.t_fork = time.monotonic()
        pid, fd = pty.fork()
        if pid == 0:
            try:
                if scope:
                    scope.join()
                os.chdir(cwd)
                os.execvpe(argv[0], argv, environ)
            finally:
                os._exit(127)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 45, 160, 0, 0))
        self.pid, self.fd = pid, fd
        self.scr = vt.Screen(45, 160)
        self.raw = bytearray()
        self.chunks = []  # (时刻, 字节数)
        self.closed = False
        self.exit_status = None
        self.marks = {}

    def pump(self, seconds):
        end = time.monotonic() + seconds
        got = b""
        while True:
            left = end - time.monotonic()
            if left <= 0:
                return got
            try:
                ready = select.select([self.fd], [], [], min(left, 0.01))[0]
            except (OSError, ValueError):
                return got
            if not ready:
                continue
            try:
                chunk = os.read(self.fd, 65536)
            except OSError:
                self.closed = True
                return got
            if not chunk:
                self.closed = True
                return got
            now = time.monotonic()
            self.chunks.append((now, len(chunk)))
            for mark in (b"\x1b[?1049h", b"\x1b[?1049l", b"\x1b[?25l", b"\x1b[?25h"):
                if mark in chunk:
                    self.marks[mark] = len(self.raw) + chunk.rfind(mark)
            self.raw += chunk
            self.scr.feed(chunk)
            got += chunk

    def screen(self):
        return self.scr.text()

    def alive(self):
        if self.exit_status is not None:
            return False
        try:
            pid, st = os.waitpid(self.pid, os.WNOHANG)
        except ChildProcessError:
            return False
        if pid:
            self.exit_status = st
            return False
        return True

    def wait_screen(self, pred, timeout):
        """等屏幕满足 `pred`，交回用了几秒；超时、程序没了交回 None。"""
        t0 = time.monotonic()
        while True:
            if pred(self.screen()):
                return time.monotonic() - t0
            if time.monotonic() - t0 > timeout or not self.alive():
                return None
            self.pump(0.002)

    def wait_raw(self, needle, start, timeout):
        t0 = time.monotonic()
        while True:
            if bytes(self.raw[start:]).find(needle) >= 0:
                return time.monotonic() - t0
            if time.monotonic() - t0 > timeout or not self.alive():
                return None
            self.pump(0.001)

    def send(self, data):
        os.write(self.fd, data)

    def scene(self, srv, why):
        """等超时了抓现场：每条线程的状态、`wchan`，假模型收到几个、回完几个（`ptrace_scope` 是 1，gdb 挂不上）。"""
        out = {"why": why, "threads": [], "requests_done": len(srv.records), "last_tags": [str(r["tag"]) for r in srv.records[-3:]]}
        try:
            for tid in sorted(os.listdir(f"/proc/{self.pid}/task"), key=int):
                with open(f"/proc/{self.pid}/task/{tid}/stat") as f:
                    st = f.read()
                with open(f"/proc/{self.pid}/task/{tid}/wchan") as f:
                    wchan = f.read().strip()
                out["threads"].append(f"{tid} {st[st.index('(') + 1:st.rindex(')')]} {st.rsplit(')', 1)[1].split()[0]} {wchan}")
        except OSError as e:
            out["error"] = repr(e)
        return out

    def kill(self):
        try:
            os.kill(self.pid, signal.SIGKILL)
        except OSError:
            pass
        end = time.monotonic() + 10
        while self.alive() and time.monotonic() < end:
            self.pump(0.05)
        if not self.closed:
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.closed = True
        shutil.rmtree(self.runtime, ignore_errors=True)


def input_line(screen):
    for line in reversed(screen.splitlines()):
        if "❯" in line and "│" in line:
            return line
    return ""


def pct(xs, p):
    xs = sorted(xs)
    if not xs:
        return None
    return xs[min(len(xs) - 1, int(round(p / 100 * (len(xs) - 1))))]


# ---------------------------------------------------------------- 一次：起来、打字、跑命令、流式、打断


def session_one(binary, env, work, scope, srv, policy, kseq, timeout):
    out = {}
    drop(binary)
    p = Prog(binary, env, work, scope)
    try:
        t = p.wait_screen(lambda s: "❯" in s, timeout)
        out["start_s"] = None if t is None else round(time.monotonic() - p.t_fork, 4)
        if t is None:
            out["start_fail"] = "没画出输入框" if p.alive() else f"退出了（{p.exit_status}）"
            return out
        # 能打字：打一个字等它画出来
        t0 = time.monotonic()
        p.send(b"x")
        t = p.wait_screen(lambda s: "❯ x" in input_line(s), timeout)
        out["first_key_s"] = None if t is None else round(time.monotonic() - t0, 4)
        out["start_to_typing_s"] = None if t is None else round(time.monotonic() - p.t_fork, 4)
        p.send(b"\x7f")
        p.wait_screen(lambda s: "❯ x" not in input_line(s), timeout)
        p.pump(0.3)
        # 打 100 个字
        lat = []
        typed = ""
        for i in range(100):
            if i and i % 25 == 0:
                # 每 25 个字清一次输入框（一行放得下，不折行），清的那一下不计时。
                p.send(b"\x15")
                p.wait_screen(lambda s: typed[-5:] not in input_line(s), timeout)
                typed = ""
            c = "abcdefghijklmnopqrstuvwxyz"[i % 26]
            typed += c
            want = typed[-12:]
            t0 = time.monotonic()
            p.send(c.encode())
            t = p.wait_screen(lambda s: input_line(s).rstrip(" │").rstrip().endswith(want) or want in input_line(s), timeout)
            if t is None:
                out["typing_fail"] = f"第 {i + 1} 个字 {timeout} 秒没画出来"
                break
            lat.append(time.monotonic() - t0)
        out["typing_ms"] = {"n": len(lat), "median": round(pct(lat, 50) * 1000, 2) if lat else None, "p90": round(pct(lat, 90) * 1000, 2) if lat else None,
                            "max": round(max(lat) * 1000, 2) if lat else None}
        p.send(b"\x15")
        p.wait_screen(lambda s: typed[-5:] not in input_line(s), timeout)
        p.pump(0.3)
        # 跑命令
        k = next(kseq)
        line = f"〔echo#{k}〕跑一下 echo"
        p.send(line.encode())
        p.wait_screen(lambda s: "echo#" in s, timeout)
        n0 = len(srv.records)
        t0 = time.monotonic()
        p.send(b"\r")
        t = p.wait_screen(lambda s: f"echo 跑完了 {k} 号。" in s, timeout)
        out["echo_s"] = None if t is None else round(time.monotonic() - t0, 4)
        if t is None and p.alive():
            out["echo_stuck"] = p.scene(srv, f"echo {timeout} 秒没画出来")
        recs = [r for r in srv.records[n0:]]
        call = next((r for r in recs if r["tag"] == ("echo-call", k)), None)
        done = next((r for r in recs if r["tag"] == ("echo-done", k)), None)
        if call and done:
            out["echo_tool_to_next_request_s"] = round(done["head"] - call["done"], 4)
            out["echo_enter_to_first_request_s"] = round(call["head"] - t0, 4)
        p.pump(0.5)
        # 流式
        k = next(kseq)
        p.send(f"〔stream#{k}〕写一段长的".encode())
        p.wait_screen(lambda s: "stream#" in s, timeout)
        n0 = len(srv.records)
        c0 = len(p.chunks)
        t0 = time.monotonic()
        p.send(b"\r")
        # 画完：假模型送完以后，屏幕连着 0.3 秒没有新输出，最后一块输出到的时刻（最后那句要在屏幕上：照屏幕认，另记）。
        end = time.monotonic() + timeout
        rec = None
        while time.monotonic() < end and rec is None:
            p.pump(0.01)
            rec = next((r for r in srv.records[n0:] if r["tag"] == ("stream", k)), None)
        while time.monotonic() < end and p.pump(0.3):
            pass
        last = p.chunks[-1][0] if p.chunks else None
        st = {"drawn_s": None if rec is None or last is None else round(last - t0, 3),
              "end_visible": f"流式 {k} 号写完了" in p.screen().replace(" ", "") or f"流式{k}号写完了" in p.screen().replace(" ", "")}
        if rec is None and p.alive():
            out["stream_stuck"] = p.scene(srv, f"流式 {timeout} 秒假模型没送完")
        if rec:
            st["server_send_s"] = round(rec["done"] - rec["first"], 3)
            st["drawn_after_sent_s"] = None if last is None else round(last - rec["done"], 3)
            times = [c[0] for c in p.chunks[c0:] if rec["first"] <= c[0] <= rec["done"] + 0.5]
            gaps = [b - a for a, b in zip(times, times[1:])]
            st["frames"] = len(times)
            st["max_gap_ms"] = round(max(gaps) * 1000, 1) if gaps else None
            st["p99_gap_ms"] = round(pct(gaps, 99) * 1000, 1) if gaps else None
        p.pump(0.5)
        # 掉没掉字：/copy 复制上一轮的回答，和送去的比
        mark = len(p.raw)
        p.send(b"/copy")
        p.pump(0.2)
        p.send(b"\r")
        got = None
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            p.pump(0.05)
            tail = bytes(p.raw[mark:])
            i = tail.rfind(b"\x1b]52;c;")
            j = tail.find(b"\x07", i) if i >= 0 else -1
            if j > 0:
                got = base64.b64decode(tail[i + 7:j]).decode("utf-8", "replace")
                break
        sent = policy.sent.get(k)
        if got is None:
            st["copy"] = "没复制出来"
        else:
            st["copy_equal"] = got.strip() == (sent or "").strip()
            if not st["copy_equal"]:
                a, b = got.strip(), (sent or "").strip()
                i = next((i for i in range(min(len(a), len(b))) if a[i] != b[i]), min(len(a), len(b)))
                st["copy_diff"] = {"got_len": len(a), "sent_len": len(b), "at": i, "got": a[max(0, i - 30):i + 30], "sent": b[max(0, i - 30):i + 30]}
        out["stream"] = st
        p.pump(0.5)
        # Esc 打断
        k = next(kseq)
        p.send(f"〔slow#{k}〕慢慢写".encode())
        p.wait_screen(lambda s: "slow#" in s, timeout)
        started = policy.started
        p.send(b"\r")
        end = time.monotonic() + timeout
        while policy.started == started and time.monotonic() < end:
            p.pump(0.01)
        p.pump(1.0)
        n0 = len(srv.records)
        t0 = time.monotonic()
        p.send(b"\x1b")
        p.pump(0.03)
        p.send(b"\x1b")  # 回答时 Esc 按两下才打断（帮助里的「Esc Esc」）；计时从头一下算
        end = time.monotonic() + timeout
        cut = None
        while time.monotonic() < end:
            p.pump(0.002)
            r = next((r for r in srv.records[n0:] if r["tag"] and r["tag"][0] in ("aborted", "slow")), None)
            if r:
                cut = (r["done"] - t0) if r["tag"][0] == "aborted" else None
                break
        out["esc_cut_s"] = None if cut is None else round(cut, 4)
        p.pump(0.3)
        t0 = time.monotonic()
        p.send(b"q")
        t = p.wait_screen(lambda s: "❯ q" in input_line(s), timeout)
        out["esc_then_type_s"] = None if t is None else round(time.monotonic() - t0, 4)
        p.send(b"\x7f")
        p.pump(0.3)
        # 连着说 `rounds` 轮（带工具调用），记每一轮从回车到最后那句画出来的秒数；一轮超过 60 秒没完的当场抓现场、记下屏幕。
        times = []
        for _ in range(ROUNDS[0]):
            if not p.alive():
                break
            k = next(kseq)
            p.send(f"〔round#{k}〕第{k}轮：看看项目".encode())
            p.pump(0.2)
            t0 = time.monotonic()
            p.send(b"\r")
            want = f"第 {k} 轮做完了。"
            t = p.wait_screen(lambda s: want in s, 60)
            if t is None and p.alive():
                out.setdefault("round_stuck", []).append(p.scene(srv, f"第 {k} 轮 60 秒没画完"))
                out["round_stuck"][-1]["screen"] = [l.rstrip() for l in p.screen().splitlines()[-12:]]
                t = p.wait_screen(lambda s: want in s, 300)
            times.append(None if t is None else round(time.monotonic() - t0, 3))
            p.pump(0.2)
        if times:
            done = [x for x in times if x is not None]
            out["rounds"] = {"n": len(times), "unfinished": len(times) - len(done), "median_s": pct(done, 50) if done else None,
                             "max_s": max(done) if done else None, "over_60s": sum(1 for x in done if x > 60)}
        out["alive_at_end"] = p.alive()
        if not p.alive():
            out["exit_status"] = p.exit_status
        return out
    finally:
        p.kill()


def session_logs(data):
    out = []
    for top, _dirs, names in os.walk(data):
        for name in names:
            if not name.endswith(".jsonl") or name == "history.jsonl":
                continue
            path = os.path.join(top, name)
            with open(path, "rb") as f:
                raw = f.read()
            bad = 0
            lines = raw.split(b"\n")
            for line in (lines[:-1] if raw.endswith(b"\n") else lines):
                if line:
                    try:
                        json.loads(line)
                    except ValueError:
                        bad += 1
            out.append({"file": os.path.relpath(path, data), "lines": raw.count(b"\n"), "bad": bad, "tail_ok": raw.endswith(b"\n") or not raw, "bytes": len(raw)})
    return out


def exit_one(binary, env, work, scope, way, timeout):
    """起来、说一句，再照 `way` 退：量从发出到进程没了的秒数、终端还原了没有。"""
    drop(binary)
    p = Prog(binary, env, work, scope)
    res = {"way": way}
    try:
        if p.wait_screen(lambda s: "❯" in s, timeout) is None:
            res["fail"] = "没起来"
            return res
        p.send("你好".encode())
        p.pump(0.2)
        p.send(b"\r")
        p.wait_screen(lambda s: "这是本机假服务器的回答" in s, timeout)
        p.pump(0.5)
        t0 = time.monotonic()
        if way == "TERM":
            os.kill(p.pid, signal.SIGTERM)
        elif way == "INT":
            os.kill(p.pid, signal.SIGINT)
        elif way == "HUP":
            os.close(p.fd)
            p.closed = True
        elif way == "key":
            p.send(b"\x04")
        end = time.monotonic() + max(timeout, 30)
        while time.monotonic() < end:
            if not p.alive():
                break
            if not p.closed:
                p.pump(0.002)
            else:
                time.sleep(0.002)
        took = time.monotonic() - t0
        res["exited"] = not p.alive()
        res["secs"] = round(took, 4)
        res["status"] = p.exit_status
        if not p.closed:
            p.pump(0.2)
            try:
                lflag = termios.tcgetattr(p.fd)[3]
                res["echo"] = bool(lflag & termios.ECHO)
                res["icanon"] = bool(lflag & termios.ICANON)
            except termios.error as e:
                res["termios"] = repr(e)
            alt_in, alt_out = p.marks.get(b"\x1b[?1049h", -1), p.marks.get(b"\x1b[?1049l", -1)
            res["left_alt_screen"] = alt_out > alt_in
            res["cursor_shown"] = p.marks.get(b"\x1b[?25h", -1) > p.marks.get(b"\x1b[?25l", -1)
        return res
    finally:
        p.kill()


# ---------------------------------------------------------------- 极小的内存上限


def tight_one(binary, env, work, scope, srv, kseq, rounds, timeout, rescue=False):
    drop(binary)
    args = ("--rescue",) if rescue else ()
    p = Prog(binary, env, work, scope, args)
    res = {"rescue": rescue, "rounds_done": 0}
    t_all = time.monotonic()
    try:
        t = p.wait_screen(lambda s: "❯" in s, timeout)
        res["start_s"] = None if t is None else round(time.monotonic() - p.t_fork, 3)
        if t is None:
            res["fail"] = "没画出输入框" if p.alive() else f"起的时候退出了（{p.exit_status}）"
            return res
        times = []
        for _ in range(rounds):
            k = next(kseq)
            p.send(f"〔round#{k}〕第{k}轮：看看项目".encode())
            p.pump(0.2)
            t0 = time.monotonic()
            p.send(b"\r")
            want = f"第 {k} 轮做完了。"
            t = p.wait_screen(lambda s: want in s, timeout)
            if t is None:
                res["fail"] = f"第 {res['rounds_done'] + 1} 轮" + ("没答完" if p.alive() else f"时退出了（状态 {p.exit_status}）")
                if p.alive():
                    res["stuck"] = p.scene(srv, res["fail"])
                break
            times.append(round(time.monotonic() - t0, 3))
            res["rounds_done"] += 1
            p.pump(0.3)
        res["round_s"] = times
        # 打字
        if p.alive():
            lat = []
            for c in "hello":
                t0 = time.monotonic()
                p.send(c.encode())
                if p.wait_screen(lambda s, c=c: c in input_line(s), timeout) is None:
                    break
                lat.append(round((time.monotonic() - t0) * 1000, 1))
            res["typing_ms"] = lat
        res["alive"] = p.alive()
        res["exit_status"] = p.exit_status
        return res
    finally:
        res["wall_s"] = round(time.monotonic() - t_all, 2)
        p.kill()


def reopen_check(binary, env, work, timeout=60):
    """不设上限，`-c` 重开：画得出来吗，最后那一轮在不在。"""
    p = Prog(binary, env, work, None, ("-c",))
    try:
        if p.wait_screen(lambda s: "❯" in s, timeout) is None:
            return {"reopened": False, "status": p.exit_status}
        p.pump(1.0)
        found = re.findall(r"第 (\d+) 轮做完了。", p.screen())
        return {"reopened": True, "last_round_on_screen": int(found[-1]) if found else None}
    finally:
        p.kill()


# ---------------------------------------------------------------- 主体


def prepare(place, binary_src, label):
    os.makedirs(place, exist_ok=True)
    binary = os.path.join(place, f"litemiyu-{label}")
    shutil.copyfile(binary_src, binary)
    os.chmod(binary, 0o755)
    return binary


def sandbox(place, policy):
    work = os.path.join(place, "work")
    os.makedirs(work, exist_ok=True)
    files = realuse.make_project(work, random.Random(1))
    policy.project, policy.files = work, files
    srv = Server(place, policy)
    env = scene.sandbox(place, srv.url, srv.trusted)
    env.update(LANG="zh_CN.UTF-8", LC_ALL="zh_CN.UTF-8")  # 认的是中文界面的字：语言钉死
    env.update(LITEMIYU_RESCUE_BASE_URL=srv.url, LITEMIYU_RESCUE_MODEL="deepseek-flash", LITEMIYU_RESCUE_API_KEY="sk-bench")
    return work, srv, env


def wait_calm(limit=16.0, most=1800):
    """开一档以前等全机 1 分钟负载降到 `limit` 以下（别的会话在编译时排着等，最多等 `most` 秒）。"""
    end = time.monotonic() + most
    while load1() >= limit and time.monotonic() < end:
        time.sleep(5)


def smoke(place, seconds):
    """最小的一档（l1）的压力单独跑 `seconds` 秒，不起被测程序：前后的全机负载、scope 的用量。"""
    scope = Scope(f"lm2press-smoke-{os.getpid()}", {"CPUQuota": "200%", "MemoryMax": "64M", "MemoryHigh": "56M", "MemorySwapMax": "0"})
    before = load1()
    pres = Pressure(scope, LEVELS["l1"], place)
    guard = LoadGuard(pres)
    guard.start()
    time.sleep(seconds)
    guard.done = True
    stats = scope.stats()
    pres.stop()
    left = scope.close()
    return {"load_before": before, "load_after": load1(), "load_peak": guard.peak, "tripped": guard.tripped, "scope": stats,
            "leftover": left, "written_mb": Pressure.written >> 20}


def counter():
    n = 100
    while True:
        n += 1
        yield n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary")
    ap.add_argument("--pair")
    ap.add_argument("--levels", default="none,l1,l2,l3")
    ap.add_argument("--runs", type=int, default=2)
    ap.add_argument("--exits", default="TERM,INT,HUP")
    ap.add_argument("--tight", default="")
    ap.add_argument("--tight-rounds", type=int, default=5)
    ap.add_argument("--timeout", type=float, default=60.0)
    ap.add_argument("--rounds", type=int, default=30, help="每一档在量完各项以后再连着说几轮（记每一轮用时，盯长时间不动）")
    ap.add_argument("--smoke", type=int, default=0, help="只把最小一档的压力单独跑这么多秒，看全机负载")
    ap.add_argument("--json")
    ap.add_argument("--root", default=os.path.expanduser("~/.cache/litemiyu-try/runs"))
    args = ap.parse_args()
    os.makedirs(args.root, exist_ok=True)
    place = tempfile.mkdtemp(prefix="lm2-press-", dir=args.root)
    bins = {"new": prepare(place, os.path.abspath(args.binary), "new")}
    if args.pair:
        bins["release"] = prepare(place, os.path.abspath(args.pair), "release")
    result = {"written_mb": 0, "binaries": {k: {"src": os.path.realpath(v2), "bytes": os.path.getsize(v2)} for k, v2 in
                           (("new", args.binary), ("release", args.pair)) if v2},
              "levels": {}, "tight": {}, "leftover": []}

    def save():
        result["written_mb"] = Pressure.written >> 20
        if args.json:
            with open(args.json, "w") as f:
                json.dump(result, f, ensure_ascii=False, indent=1)

    kseq = counter()
    ROUNDS[0] = args.rounds
    if args.smoke:
        try:
            r = smoke(place, args.smoke)
        finally:
            shutil.rmtree(place, ignore_errors=True)
        print(json.dumps(r, ensure_ascii=False), file=sys.stderr)
        return
    try:
        for level_name in [x for x in args.levels.split(",") if x]:
            level = LEVELS[level_name]
            result["levels"][level_name] = {}
            for run in range(args.runs):
                for label, binary in bins.items():
                    sub = os.path.join(place, f"{level_name}-{label}-{run}")
                    policy = Policy()
                    work, srv, env = sandbox(sub, policy)
                    props = {"CPUQuota": level["cpu"], "MemoryMax": level["mem"], "MemoryHigh": level["high"], "MemorySwapMax": "0"}
                    scope = Scope(f"lm2press-{level_name}-{label}-{run}-{os.getpid()}", props)
                    pres = None
                    guard = None
                    wait_calm()
                    entry = {"run": run, "load_before": load1()}
                    try:
                        pres = Pressure(scope, level, place)
                        guard = LoadGuard(pres if level["spin"] or level["io"] or level["hog_mb"] else None)
                        guard.start()
                        entry["session"] = session_one(binary, env, work, scope, srv, policy, kseq, args.timeout)
                        entry["exits"] = [exit_one(binary, env, work, scope, way, args.timeout) for way in args.exits.split(",") if way]
                        entry["logs"] = session_logs(env["LITEMIYU_HOME"])
                        entry["logs_bad"] = sum(x["bad"] for x in entry["logs"]) + sum(1 for x in entry["logs"] if not x["tail_ok"])
                    finally:
                        if guard:
                            guard.done = True
                            entry["load_peak"] = guard.peak
                            entry["load_tripped"] = guard.tripped
                        entry["scope"] = scope.stats()
                        if pres:
                            pres.stop()
                            entry["io_rounds"] = pres.io_rounds
                        left = scope.close()
                        if left:
                            result["leftover"].append({"scope": scope.unit, "pids": left})
                        srv.close()
                    entry["load_after"] = open("/proc/loadavg").read().split()[0]
                    result["levels"][level_name].setdefault(label, []).append(entry)
                    print(f"[{level_name} {label} 第 {run + 1} 遍] {json.dumps(entry.get('session'), ensure_ascii=False)[:900]}", file=sys.stderr, flush=True)
                    print(f"    退出 {json.dumps(entry.get('exits'), ensure_ascii=False)[:600]}  scope {json.dumps(entry['scope'], ensure_ascii=False)[:400]}", file=sys.stderr, flush=True)
                    save()
        for mb in [int(x) for x in args.tight.split(",") if x]:
            result["tight"][str(mb)] = {}
            for label, binary in bins.items():
                for rescue in (False, True):
                    sub = os.path.join(place, f"tight{mb}-{label}-{'rescue' if rescue else 'plain'}")
                    policy = Policy()
                    work, srv, env = sandbox(sub, policy)
                    scope = Scope(f"lm2press-t{mb}-{label}-{int(rescue)}-{os.getpid()}", {"MemoryMax": f"{mb}M", "MemorySwapMax": "0"})
                    try:
                        res = tight_one(binary, env, work, scope, srv, kseq, args.tight_rounds, args.timeout, rescue)
                    finally:
                        res["scope"] = scope.stats()
                        left = scope.close()
                        if left:
                            result["leftover"].append({"scope": scope.unit, "pids": left})
                    if not rescue:
                        res["logs"] = session_logs(env["LITEMIYU_HOME"])
                        res["logs_bad"] = sum(x["bad"] for x in res["logs"]) + sum(1 for x in res["logs"] if not x["tail_ok"])
                        if res["logs"]:
                            res["reopen"] = reopen_check(binary, env, work)
                    else:
                        res["data_files"] = sum(len(f) for _t, _d, f in os.walk(env["LITEMIYU_HOME"]))
                    srv.close()
                    result["tight"][str(mb)].setdefault(label, []).append(res)
                    print(f"[{mb} MB {label} {'rescue' if rescue else ''}] {json.dumps(res, ensure_ascii=False)[:900]}", file=sys.stderr, flush=True)
                    save()
    finally:
        save()
        shutil.rmtree(place, ignore_errors=True)
    if result["leftover"]:
        print(f"留下了进程：{result['leftover']}", file=sys.stderr)


if __name__ == "__main__":
    main()
