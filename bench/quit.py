#!/usr/bin/env python3
"""收到 SIGTERM（还有 SIGHUP、SIGINT、按键退出）以后多久退出（帮手三十二，2026-11-27）。

在下面几种状态下给程序发信号，量从发信号到进程连同它起的所有子进程全都没了用多久（照会话号找：伪终端里起的程序是会话的头，
看门的 `/bin/sh` 在这个会话里；它起的命令、后台命令、MCP 服务各自起在新的会话里，照程序的子孙记下它们的会话号一起找，
[`session_procs`]；不用 `pgrep -f`）。30 秒还没退完的整组杀掉、记成「没退」。

状态（`STATES`）：
- `idle`：刚起来闲着；`talked`：说过三句闲着；
- `stream`：一轮正在流式出字（每秒 50 个 token，送到一半）；
- `fg`：一轮里前台命令在跑（`shell` 跑 `tail -f /dev/null`：对比用的旧发行版照 `no-sleep` 回绝前台的 `sleep`，CL-2 起本程序不再回绝，两边都跑得了 `tail`）；`bg`：后台命令在跑（`run_in_background` 的 `sleep 300`，这一轮已经答完）；
- `kids`：3 个子代理在干活（各做很多步，每步等 1 秒、慢慢地流式出字）；
- `ctx`：上下文垫到 50 万 token 闲着；
- `compact`：正在压缩（先说 10 句各约 4000 个字的话，再 `/compact`，假服务器的摘要 30 秒才回）；
- `ask`：`litemiyu ask` 跑到一半（正在流式出字）；
- `rescue`：应急模式（`--rescue`，地址、模型从环境变量给），说过一句闲着；
- `mcp`：配了一个标准输入输出的 MCP 服务、调过一次它的工具闲着。服务是 `sh -c 'sleep 300 & exec sh fake_mcp.sh'`：服务本身读到
  标准输入的结尾就退，它另起的 `sleep` 留在服务的进程组里（真的服务常这样带着子进程，例如经 `npx` 起的），看程序退出时有没有整组收掉。

退的办法（`WAYS`）：`TERM`、`HUP`、`INT`（`kill` 发给程序本身），`key`（全屏里输入框空着时按 Ctrl+D；`ask` 没有这一种）。

条件（`--conditions`）：
- `plain`：照常；
- `cpu`：程序起在一个核上（`taskset -c <核>`，它起的命令跟着在这个核上），发信号前 1 秒在同一个核上起 8 个忙循环（这个脚本自己起、
  自己收）；
- `disk`：发信号前 1 秒起 4 个进程在数据目录旁边不停地写 4 MB、`fsync`，再加一个不停 `sync` 的；
- `mem`：内存不够的近似（基准测试那边最高一档的样子：可用内存极少、在换页）。程序起在自己的 `systemd-run --user --scope` 里
  （`MemorySwapMax=0`），带到要量的状态以后，发信号前 1 秒把这个作用域的 `memory.high` 写成当时用量的一半：内核不停地回收它的页
  （代码页也被收走、一碰就重新读），程序大半时间卡在缺页和回收里。只动自己起的那个作用域。
`TERM`、`key` 四种条件都量，`HUP`、`INT` 只量 `plain`（`--all-conditions` 都量）。每一格新旧交替 `--runs` 遍。

退完以后核对：
- 没有留下进程（再等 1 秒，照会话号再找一遍）；
- 伪终端那一头读 termios：回显（`ECHO`）、行编辑（`ICANON`）开着没有（程序的原始模式退回去了没有）；输出里最后一次是退出备用屏
  （`ESC[?1049l`）还是进（`h`），光标最后是显示（`ESC[?25h`）还是藏（`l`）；
- 数据目录里每一份会话日志（`*.jsonl`，输入历史不算）最后一行是完整的（以换行结尾、读得懂的 JSON），中间没有读不懂的行；
- `TERM` 照常的第一遍另做：同一个数据目录、工作目录里起 `-c`，等输入框、说一句「你好」，回答出来了算能接着用；屏幕上的字（去掉控制码）
  存下来，看被打断的那一轮怎么显示。

沙箱照 `scene.sandbox`（数据目录、家目录、`XDG_*` 都在临时目录里），只连本机的 HTTPS 假模型。程序直接起，不套 systemd-run
（套了的话发信号的对象、会话号都不是程序本身）。不要求机器安静（`cpu`、`disk` 就是故意不安静）。

用法：quit.py <程序> [--pair /usr/bin/litemiyu] [--runs 3] [--states idle,stream,…] [--ways TERM,HUP,INT,key] [--json 文件]
"""

import argparse
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import termios
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
STATES = ("idle", "talked", "stream", "fg", "bg", "kids", "ctx", "compact", "ask", "rescue", "mcp")
WAYS = ("TERM", "HUP", "INT", "key")
SIGNALS = {"TERM": signal.SIGTERM, "HUP": signal.SIGHUP, "INT": signal.SIGINT}
LIMIT = 30.0
CORE = os.cpu_count() - 1
FG = "跑前台命令"
BG = "跑后台命令"
REOPEN = "重开以后接着说"
TASK = b"Write a detailed summary of the conversation above"
ANSI = re.compile(rb"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][0-9A-B]|\x1b[=>78DEHMc]")


class Talk(scene.Talk):
    """`scene.Talk` 再认两句话：「跑前台命令」调一次 `shell` 跑 `tail -f /dev/null`；「跑后台命令」放到后台跑 `sleep 300`、拿到结果回一句。
    摘要请求等 `summary_delay` 秒才回（压缩跑着的那一段要够长）。"""

    summary_delay = 30.0
    kids_seen = 0

    def answer(self, body, server, tags):
        # 摘要请求：旧程序换了系统提示（`You summarize a conversation`），新程序照原来的前缀、最后一句是摘要的指令。
        if scene.SUMMARY in body or TASK in body:
            tags.append(("summary", 0))
            return scene.Reply(scene.text(["摘要：", "前面说了几句。"]), delay=self.summary_delay)
        if scene.CHILD in body:
            Talk.kids_seen += 1
            return super().answer(body, server, tags)
        messages = json.loads(body).get("messages", [])
        at = scene.last_user(messages)
        said = scene.content_text(messages[at]) if messages else ""
        steps = sum(1 for m in messages[at + 1:] if m.get("role") == "assistant")
        # 重开以后说的那一句：被打断的那一轮的话会和它并成一条 user（照发行版），里面还带着「流式6000」这些，先认它。
        if REOPEN in said and steps == 0:
            tags.append(("reopened", 0))
            return scene.Reply(scene.text(["好的，", "这是本机假服务器的回答。"]))
        if fake_model.MCP_CALL in said:
            if steps == 0:
                tags.append(("call", "mcp"))
                # CT-3 起 MCP 的工具只经命令调（`fake_model.MCP_RUN`，2026-12-14 CT-3d）。
                return scene.Reply(scene.calls([("call_m", "shell", {"command": fake_model.MCP_RUN, "description": "MCP"})]), finish="tool_calls")
            tags.append(("done", "mcp"))
            return scene.Reply(scene.text(["好了。"]))
        for word, background in ((FG, False), (BG, True)):
            if word in said:
                if steps == 0:
                    tags.append(("call", word))
                    # 前台跑一条一直不结束的 `tail -f /dev/null`：对比用的旧发行版照 `no-sleep` 回绝前台的 `sleep`（CL-2 起本程序不再回绝）。
                    args = {"command": "sleep 300" if background else "tail -f /dev/null", "description": "wait"}
                    if background:
                        args["run_in_background"] = True
                    return scene.Reply(scene.calls([("call_q", "shell", args)]), finish="tool_calls")
                tags.append(("done", word))
                return scene.Reply(scene.text(["好了。"]))
        return super().answer(body, server, tags)


class Window(scene.Window):
    """`scene.Window` 只留最后 256 kB 输出；这里边读边记最后一次进出备用屏、藏显光标是哪一个（长的会话输出多过 256 kB）。"""

    marks = {b"\x1b[?1049h": "alt", b"\x1b[?1049l": "main", b"\x1b[?25l": "hide", b"\x1b[?25h": "show"}

    def pump(self, seconds):
        chunk = super().pump(seconds)
        if chunk:
            seen = getattr(self, "_carry", b"") + chunk
            for mark, what in self.marks.items():
                at = seen.rfind(mark)
                if at >= 0:
                    key = "screen" if what in ("alt", "main") else "cursor"
                    pos = self.total - len(seen) + at
                    if pos >= getattr(self, f"_{key}_at", -1):
                        setattr(self, f"_{key}_at", pos)
                        setattr(self, f"_{key}", what)
            self._carry = seen[-8:]
        return chunk


# 程序的会话号 → 照它找到过的会话号（它自己的，连同它的子孙各自起的）。
_SESSIONS = {}


def session_procs(sid):
    """会话号是 `sid` 的（程序是会话的头，`sid` 就是它的进程号），连同程序的子孙另起的会话里的、还没变成僵尸的进程：[(pid, 名字)]。

    2026-11-27 起（TF-2）工具起的命令、MCP 服务各自起在新的会话里（`setsid`），光照程序的会话号找不到后台命令、服务带的子进程
    （2026-12-14 CT-3d 跑出来的：`bg`、`mcp` 两种等不到 `sleep`）。所以每次都从程序往下找一遍子孙，记下它们的会话号；程序退了以后
    子孙被别的进程收养，会话号不变，照记下的接着找。"""
    procs = []
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat") as f:
                head, rest = f.read().rsplit(")", 1)
            fields = rest.split()
            procs.append((int(name), int(fields[1]), int(fields[3]), fields[0], head.split("(", 1)[1]))
        except (OSError, ValueError, IndexError):
            continue
    known = _SESSIONS.setdefault(sid, {sid})
    family, grew = {sid}, True
    while grew:
        grew = False
        for pid, ppid, _sid, _state, _name in procs:
            if ppid in family and pid not in family:
                family.add(pid)
                grew = True
    known.update(s for pid, _ppid, s, _state, _name in procs if pid in family)
    return [(pid, name) for pid, _ppid, s, state, name in procs if s in known and state != "Z"]


def tags_of(srv):
    return list(srv.state.get("tags", []))


def until(cond, w, timeout, what):
    end = time.monotonic() + timeout
    while not cond():
        if time.monotonic() > end:
            raise TimeoutError(f"等 {what} 超时：{w.out[-300:]!r}")
        w.pump(0.02)


def prepare(state, w, srv, sid):
    """把程序带到 `state`（全屏的几种；`ask` 在起的时候就给了话）。"""
    if state in ("idle", "rescue"):
        if state == "rescue":
            w.say("你好")
            until(lambda: scene.tagged(srv, ("hello", 0)), w, 60, "应急模式回一句")
        w.settle(0.5)
    elif state == "talked":
        for i in range(3):
            w.say(f"你好，第{i}句")
            until(lambda: srv.count(lambda r: r["tag"] == ("hello", 0)) >= i + 1, w, 60, "回答")
        w.settle(0.5)
    elif state == "stream":
        w.say("流式6000：写一份长的说明。")
        until(lambda: ("stream", 6000) in tags_of(srv), w, 60, "流式开始")
        w.pump(2.0)
    elif state in ("fg", "bg"):
        w.say(FG if state == "fg" else BG)
        name = "tail" if state == "fg" else "sleep"
        until(lambda: any(n == name for _, n in session_procs(sid)), w, 60, f"{name} 起来")
        if state == "bg":
            until(lambda: scene.tagged(srv, ("done", BG)), w, 60, "后台命令那一轮答完")
            w.settle(0.5)
        else:
            w.pump(0.5)
    elif state == "kids":
        Talk.kids_seen = 0
        w.say("派3个子代理：各自去查一份日志。")
        until(lambda: Talk.kids_seen >= 6, w, 120, "子代理都在干活")
        w.pump(1.0)
    elif state == "mcp":
        w.say(fake_model.MCP_CALL)
        until(lambda: scene.tagged(srv, ("done", "mcp")), w, 60, "MCP 调完")
        until(lambda: any(n == "sleep" for _, n in session_procs(sid)), w, 30, "MCP 服务带的 sleep")
        w.settle(0.5)
    elif state == "ctx":
        w.say("垫到500000：把 logs 下的日志一份一份读一遍。")
        until(lambda: scene.tagged(srv, ("padded", 500000)), w, 600, "垫到 50 万")
        w.settle(0.5)
    elif state == "compact":
        # 太短的没有可压的（尾巴至多留 1.6 万 token）：先说 10 句长的（每句约 4000 个字，回一句短话）。
        import random
        for n in range(10):
            # 照粘贴送（一个字一个字地敲，旧程序 4000 个字要敲好几分钟）。
            os.write(w.fd, b"\x1b[200~" + (f"长话{n}：" + realuse.chinese(random.Random(n), 4000)).encode() + b"\x1b[201~")
            w.pump(0.3)
            os.write(w.fd, b"\r")
            until(lambda: srv.count(lambda r: r["tag"] == ("hello", 0)) >= n + 1, w, 120, "回一句")
        w.settle(0.3)
        w.say("/compact")
        until(lambda: ("summary", 0) in tags_of(srv), w, 60, "摘要请求")
        w.pump(1.0)


def pressure(kind, place):
    """发信号前起的「不安静」：`cpu` 是同一个核上 8 个忙循环，`disk` 是 4 个不停写、`fsync` 的和一个不停 `sync` 的。交回进程。"""
    procs = []
    if kind == "cpu":
        code = f"import os\nos.sched_setaffinity(0, {{{CORE}}})\nwhile True: pass\n"
        procs = [subprocess.Popen([sys.executable, "-I", "-c", code]) for _ in range(8)]
    elif kind == "disk":
        d = os.path.join(place, "slow")
        os.makedirs(d, exist_ok=True)
        code = ("import os,sys\nb=os.urandom(4<<20)\np=sys.argv[1]\n"
                "while True:\n f=os.open(p,os.O_WRONLY|os.O_CREAT|os.O_TRUNC,0o600)\n"
                " [os.write(f,b) for _ in range(16)]\n os.fsync(f)\n os.close(f)\n")
        procs = [subprocess.Popen([sys.executable, "-I", "-c", code, os.path.join(d, f"w{i}")]) for i in range(4)]
        procs.append(subprocess.Popen(["sh", "-c", "while :; do sync; done"]))
    return procs


def squeeze(pid):
    """`mem`：把程序所在的作用域（`/proc/<pid>/cgroup` 那一行）的 `memory.high` 写成现在用量的一半，交回写了多少。"""
    with open(f"/proc/{pid}/cgroup") as f:
        path = f.read().strip().split("::", 1)[1]
    group = "/sys/fs/cgroup" + path
    if not group.endswith(".scope"):
        raise RuntimeError(f"程序不在自己的作用域里：{group}")
    with open(os.path.join(group, "memory.current")) as f:
        now = int(f.read())
    high = max(now // 2, 1 << 20)
    with open(os.path.join(group, "memory.high"), "w") as f:
        f.write(str(high))
    return high


def stop_pressure(procs):
    for p in procs:
        p.kill()
    for p in procs:
        p.wait()


def logs(data):
    """数据目录里的会话日志（`*.jsonl`，输入历史不算）：每一份的行数、读不懂的行数、最后一行完整不完整。"""
    out = []
    for top, _dirs, names in os.walk(data):
        for name in names:
            if not name.endswith(".jsonl") or name == "history.jsonl":
                continue
            path = os.path.join(top, name)
            with open(path, "rb") as f:
                raw = f.read()
            lines = raw.split(b"\n")
            tail_ok = raw.endswith(b"\n") or not raw
            bad = 0
            for line in lines[:-1] if raw.endswith(b"\n") else lines:
                if not line:
                    continue
                try:
                    json.loads(line)
                except ValueError:
                    bad += 1
            out.append({"file": os.path.relpath(path, data), "lines": raw.count(b"\n"), "bad": bad, "tail_ok": tail_ok})
    return out


def terminal(fd, w):
    """伪终端的 termios 和输出里最后一次的备用屏、光标（[`Window`] 边读边记的）。"""
    try:
        lflag = termios.tcgetattr(fd)[3]
        echo, canon = bool(lflag & termios.ECHO), bool(lflag & termios.ICANON)
    except termios.error:
        echo = canon = None
    return {"echo": echo, "icanon": canon, "alt_screen_left": getattr(w, "_screen", "main") == "main",
            "cursor_shown": getattr(w, "_cursor", "show") == "show"}


def reopen(binary, env, work):
    """同一个数据目录里起 `-c`，说一句，交回 (能接着用, 屏幕上的字)。"""
    w = scene.Window(binary, env, work, args=("-c",), host=False)
    try:
        w.ready(30)
        w.settle(1.0)
        before = w.out
        w.say(REOPEN)
        ok = True
        try:
            w.wait_for("这是本机假服务器的回答".encode(), 30)
        except TimeoutError:
            ok = False
        text = ANSI.sub(b"", before).decode("utf-8", "replace")
        text = re.sub(r"\s+", " ", text)
        return ok, text[-1500:]
    finally:
        w.close()


def one(binary, state, way, cond, check_reopen):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="h32-quit-", dir=ROOT) as place:
        work, files, big = scene.project(place)
        talk = Talk(work, files, big, child_steps=60, child_delay=1.0, child_tokens=100, child_rate=50)
        srv = scene.Server(place, talk)
        # 程序被杀时假服务器那一头写不出去，不往终端印每一次的调用栈。
        srv.httpd.handle_error = lambda *_a: None
        env = scene.sandbox(place, srv.url, srv.trusted)
        args = []
        if state == "mcp":
            with open(os.path.join(place, "data", "config", "config.toml"), "a") as f:
                words = ["/bin/sh", "-c", f"sleep 300 & exec /bin/sh {fake_model.FAKE_MCP}"]
                f.write(f"\n[mcp.bench]\ncommand = {json.dumps(words)}\n")
        if state == "rescue":
            args = ["--rescue"]
            env.update(LITEMIYU_RESCUE_BASE_URL=srv.url, LITEMIYU_RESCUE_MODEL="deepseek-flash", LITEMIYU_RESCUE_API_KEY="sk-bench")
        if state == "ask":
            args = ["ask", "流式3000：写一份长的说明。"]
        argv_binary = binary
        w = None
        pressure_procs = []
        try:
            if cond == "mem":
                wrapper = os.path.join(place, "bin", os.path.basename(binary))
                os.makedirs(os.path.dirname(wrapper))
                with open(wrapper, "w") as f:
                    # systemd-run 要宿主的运行时目录、会话总线才连得上用户的 systemd；程序本身照旧拿沙箱的（同 `pty_run.spawn` 的 `host`）。
                    host = " ".join(f"{k}={os.environ[k]}" for k in pty_run.HOST if k in os.environ)
                    f.write("#!/bin/sh\ninner=$XDG_RUNTIME_DIR\n"
                            f"exec env {host} systemd-run --user --scope -q -p MemorySwapMax=0 "
                            f"env -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR=\"$inner\" {binary} \"$@\"\n")
                os.chmod(wrapper, 0o755)
                argv_binary = wrapper
            if cond == "cpu":
                # 程序起在最后一个核上：Window 照 `binary` 起，套一层 taskset（exec 换掉，进程号不变）。
                wrapper = os.path.join(place, "bin", os.path.basename(binary))
                os.makedirs(os.path.dirname(wrapper))
                with open(wrapper, "w") as f:
                    f.write(f"#!/bin/sh\nexec taskset -c {CORE} {binary} \"$@\"\n")
                os.chmod(wrapper, 0o755)
                argv_binary = wrapper
            w = Window(argv_binary, env, work, args=args, host=False)
            pid = w.pid
            if state == "ask":
                until(lambda: ("stream", 3000) in tags_of(srv), w, 60, "ask 流式开始")
                w.pump(2.0)
            else:
                w.wait_for(scene.PROMPT, 30)
                prepare(state, w, srv, pid)
            before = session_procs(pid)
            pressure_procs = pressure(cond, place)
            squeezed = squeeze(pid) if cond == "mem" else None
            if pressure_procs or squeezed:
                w.pump(1.0)
            t0 = time.monotonic()
            if way == "key":
                os.write(w.fd, b"\x04")
            else:
                os.kill(pid, SIGNALS[way])
            main_gone = all_gone = None
            status = None
            while time.monotonic() - t0 < LIMIT:
                w.pump(0.002)
                if main_gone is None:
                    got, st = os.waitpid(pid, os.WNOHANG)
                    if got:
                        main_gone = time.monotonic() - t0
                        status = st
                if main_gone is not None and not session_procs(pid):
                    all_gone = time.monotonic() - t0
                    break
            stop_pressure(pressure_procs)
            pressure_procs = []
            left_at_limit = session_procs(pid)
            if left_at_limit or main_gone is None:
                for p, _ in left_at_limit:
                    try:
                        os.kill(p, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                if main_gone is None:
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    os.waitpid(pid, 0)
            w.pump(0.3)
            time.sleep(1.0)
            leftover = session_procs(pid)
            row = {"state": state, "way": way, "cond": cond, "binary": binary, "memory_high": squeezed,
                   "main_ms": None if main_gone is None else main_gone * 1000,
                   "all_ms": None if all_gone is None else all_gone * 1000,
                   "exit_status": status, "exit_signal": os.WTERMSIG(status) if status is not None and os.WIFSIGNALED(status) else None,
                   "exit_code": os.WEXITSTATUS(status) if status is not None and os.WIFEXITED(status) else None,
                   "before": [n for _, n in before], "left_at_limit": [n for _, n in left_at_limit],
                   "leftover": [n for _, n in leftover], "terminal": terminal(w.fd, w),
                   "logs": logs(os.path.join(place, "data"))}
            shutil.rmtree(pty_run._RUNTIMES.pop(pid, ""), ignore_errors=True)
            os.close(w.fd)
            w = None
            # 重开：刚起来闲着的没有会话（`-c` 照实说没有会话），应急模式不落盘，`ask` 的另说。
            if check_reopen and state not in ("ask", "rescue", "idle"):
                try:
                    ok, text = reopen(binary, env, work)
                except TimeoutError as e:
                    ok, text = False, repr(e)[:500]
                row["reopen_ok"], row["reopen_screen"] = ok, text
            return row
        finally:
            stop_pressure(pressure_procs)
            if w is not None:
                for p, _ in session_procs(w.pid):
                    try:
                        os.kill(p, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                w.close()
            srv.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--states", default=",".join(STATES))
    parser.add_argument("--ways", default=",".join(WAYS))
    parser.add_argument("--conditions", default="plain,cpu,disk,mem")
    parser.add_argument("--all-conditions", action="store_true", help="HUP、INT、按键也在 cpu、disk 下量")
    parser.add_argument("--json")
    args = parser.parse_args()
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    out = {"binaries": [scene.binary_info(p) for p in progs], "rows": []}
    conds = args.conditions.split(",")
    for state in args.states.split(","):
        for way in args.ways.split(","):
            if way == "key" and state == "ask":
                continue
            for cond in conds:
                if way not in ("TERM", "key") and cond != "plain" and not args.all_conditions:
                    continue
                for run in range(args.runs):
                    for prog in progs:
                        try:
                            row = one(prog, state, way, cond, check_reopen=(way == "TERM" and cond == "plain" and run == 0))
                        except Exception as e:  # noqa: BLE001（一格出错照实记下，接着量别的）
                            row = {"state": state, "way": way, "cond": cond, "binary": prog, "error": repr(e)[:500]}
                        row["run"] = run
                        out["rows"].append(row)
                        t = row.get("terminal", {})
                        print(f"  {state:8s} {way:4s} {cond:5s} {'新' if prog == progs[0] else '旧'}：程序 {row.get('main_ms')} ms，全部 {row.get('all_ms')} ms，"
                              f"退出 {row.get('exit_code')}/{row.get('exit_signal')}，剩下 {row.get('leftover')}，回显 {t.get('echo')}，备用屏退了 {t.get('alt_screen_left')}，"
                              f"光标 {t.get('cursor_shown')}，日志 {[(l['lines'], l['bad'], l['tail_ok']) for l in row.get('logs', [])]}"
                              f"{'，重开 ' + str(row.get('reopen_ok')) if 'reopen_ok' in row else ''}{'，出错 ' + row['error'] if 'error' in row else ''}",
                              file=sys.stderr, flush=True)
                        if args.json:
                            with open(args.json, "w") as f:
                                json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
