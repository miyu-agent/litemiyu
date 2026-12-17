"""照基准测试的场景量（`bigctx.py`、`overhead.py`、`reopen.py`、`stream.py`、`idle.py`、`cold.py`）共用的零件（帮手三十二，2026-11-26）。

- [`Server`]：本机 HTTPS 的假模型（同 `realuse.py`：现造的 CA，听 `fake_model.REMOTE`），回什么由调的一方给的 `policy(body, server)`
  定，交回 [`Reply`]。每个请求记下：请求头到的时刻（进 `do_POST`）、请求体收完的时刻、请求体多大、回完（最后一块写完、flush）的
  时刻。回答一小段一小段地流式送（分块传输，每段一个 SSE 事件），`gap` 是两段之间等几秒（流式输出的 CPU 那一项用）。
- [`sandbox`]：数据目录、家目录、`XDG_*` 都指到临时目录里（`fake_model.home` 再加 `XDG_CONFIG_HOME`、`XDG_DATA_HOME`、
  `XDG_CACHE_HOME`、`XDG_STATE_HOME`），缓存里有 `catalog.py` 造的模型目录，供应商是目录里那一家（窗口 1048576）。另写
  `[compaction] line = 95`、`prepare = false`：把上下文垫到 90 万 token 时不压缩（默认线是窗口的 85%，约 89 万），也不在后台提前压。
- [`memory`]：`realuse.memory` 的几类，另记 smaps 里 `Swap` 的合计（读数时核对没有被换出）和 `AnonHugePages`。
- [`Window`]：在伪终端里起一个程序（量内存的套 `systemd-run --user --scope -p MemorySwapMax=0`），说一句话、等回完。

被测的程序照给的路径原地起，不碰真的家目录、不连外网，只用假模型。
"""

import http.server
import json
import os
import random
import socket
import ssl
import threading
import time

import fake_model
import pty_run
import realuse

HOST = ["systemd-run", "--user", "--scope", "-q", "-p", "MemorySwapMax=0"]
PROMPT = "❯".encode()
SUMMARY = b"You summarize a conversation"
CHILD = b"You are a subagent, started by another session"
REPORT = b"<subagent-report"


class Reply:
    """一次回答：`events` 是 delta 的列表（`{"content": …}`、`{"reasoning_content": …}`、`{"tool_calls": […]}`），`finish` 是结束的
    原因，`gap` 是两段之间等几秒，`delay` 是回第一段以前等几秒（像模型在想），`tokens` 报的输出 token 数。"""

    def __init__(self, events, finish="stop", gap=0.0, delay=0.0, tokens=300):
        self.events, self.finish, self.gap, self.delay, self.tokens = events, finish, gap, delay, tokens


def text(parts):
    return [{"content": p} for p in parts]


def calls(items):
    """并排的几个调用：[(编号, 工具名, 参数)]，参数一口气给完（不切段）。"""
    out = []
    for i, (cid, name, args) in enumerate(items):
        out.append({"tool_calls": [{"index": i, "id": cid, "type": "function",
                                    "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]})
    return out


class Server:
    """本机 HTTPS 的假模型。`policy(body, server)` 交回 [`Reply`]；`records` 是每个请求的计时。"""

    def __init__(self, place, policy):
        self.policy = policy
        self.records = []
        self.lock = threading.Lock()
        self.state = {}
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def setup(self):
                super().setup()
                # 不开的话最后那一小块等对面的延迟确认，每个回答白多 40 毫秒（试跑时两个程序都量到 41 ms，是量具的毛病）。
                self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)

            def do_POST(self):  # noqa: N802
                head = time.monotonic()
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                got = time.monotonic()
                reply = outer.policy(body, outer)
                prompt = len(body) // 4
                usage = {"prompt_tokens": prompt, "completion_tokens": reply.tokens, "total_tokens": prompt + reply.tokens,
                         "prompt_cache_hit_tokens": prompt * 9 // 10}
                stream = [{"choices": [{"index": 0, "delta": d, "finish_reason": None}]} for d in reply.events]
                stream.append({"choices": [{"index": 0, "delta": {}, "finish_reason": reply.finish}], "usage": usage})
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Transfer-Encoding", "chunked")
                self.end_headers()
                if reply.delay:
                    self.wfile.flush()
                    time.sleep(reply.delay)
                first = time.monotonic()
                lines = [f"data: {json.dumps(e, ensure_ascii=False)}\n\n".encode() for e in stream] + [b"data: [DONE]\n\n"]
                if reply.gap:
                    for data in lines:
                        self.wfile.write(f"{len(data):x}\r\n".encode() + data + b"\r\n")
                        self.wfile.flush()
                        time.sleep(reply.gap)
                    self.wfile.write(b"0\r\n\r\n")
                else:
                    self.wfile.write(b"".join(f"{len(d):x}\r\n".encode() + d + b"\r\n" for d in lines) + b"0\r\n\r\n")
                self.wfile.flush()
                done = time.monotonic()
                with outer.lock:
                    outer.records.append({"head": head, "got": got, "first": first, "done": done, "size": len(body),
                                          "finish": reply.finish, "tag": getattr(reply, "tag", None), "out_tokens": sum(1 for d in reply.events if "content" in d or "reasoning_content" in d), "child": CHILD in body, "summary": SUMMARY in body})

            def log_message(self, *_args):
                pass

        cert, key, self.trusted = fake_model.certificates(os.path.join(place, "certs"))
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        context.set_alpn_protocols(["http/1.1"])
        self.httpd = http.server.ThreadingHTTPServer((fake_model.REMOTE, 0), Handler)
        self.httpd.daemon_threads = True
        self.httpd.socket = context.wrap_socket(self.httpd.socket, server_side=True)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.url = f"https://{fake_model.REMOTE}:{self.httpd.server_address[1]}/v1"

    def count(self, pred=lambda r: True):
        with self.lock:
            return sum(1 for r in self.records if pred(r))

    def close(self):
        self.httpd.shutdown()


COMPACTION = "\n[compaction]\nline = 95\nprepare = false\n"


def sandbox(root, url, trusted, extra=COMPACTION):
    """在 `root` 下摆数据目录（`fake_model.home`，缓存里有目录）、家目录，`XDG_*` 也指到家目录里。交回给程序的环境变量。"""
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    with open(os.path.join(root, "data", "config", "config.toml"), "a") as f:
        f.write(extra)
    home = env["HOME"]
    for key, sub in (("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"),
                     ("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state")):
        os.makedirs(os.path.join(home, sub), exist_ok=True)
        env[key] = os.path.join(home, sub)
    return env


def smaps_extra(pid):
    """smaps 里 `Swap`、`AnonHugePages` 的合计（kB）。"""
    swap = huge = 0
    with open(f"/proc/{pid}/smaps") as f:
        for line in f:
            if line.startswith("Swap:"):
                swap += int(line.split()[1])
            elif line.startswith("AnonHugePages:"):
                huge += int(line.split()[1])
    return swap, huge


def memory(pid, binary):
    """`realuse.memory` 的几类，加上 `swap_kb`、`thp_kb`、`anon_total_kb`（堆加别的匿名加栈）。"""
    m = realuse.memory(pid, binary)
    swap, huge = smaps_extra(pid)
    p = m["parts_kb"]
    m.update(swap_kb=swap, thp_kb=huge, anon_total_kb=p["heap"] + p["anon"] + p["stack"])
    return m


def reset_peak(pid):
    """把 `VmHWM` 清成现在的 RSS（写 5 进 `/proc/<pid>/clear_refs`），之后读到的是这以后的最高。"""
    with open(f"/proc/{pid}/clear_refs", "w") as f:
        f.write("5")


def cpu_ms(pid):
    """进程起来以后用户态加内核态一共花了多少毫秒（`/proc/<pid>/stat` 第 14、15 格，含已经退了的线程）。"""
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) * 1000 / os.sysconf("SC_CLK_TCK")


def faults(pid):
    """(小缺页, 主缺页)：`/proc/<pid>/stat` 第 10、12 格。"""
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    return int(fields[7]), int(fields[9])


def switches(pid):
    """每条线程的 (名字, 自愿切换, 非自愿切换, 在 CPU 上的纳秒)：`/proc/<pid>/task/*/status`、`schedstat`。"""
    out = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                st = f.read()
            with open(f"/proc/{pid}/task/{tid}/schedstat") as f:
                ns = int(f.read().split()[0])
        except OSError:
            continue
        name = next(line.split("\t", 1)[1] for line in st.splitlines() if line.startswith("Name:"))
        vol = int(next(line.split()[1] for line in st.splitlines() if line.startswith("voluntary_ctxt_switches")))
        inv = int(next(line.split()[1] for line in st.splitlines() if line.startswith("nonvoluntary_ctxt_switches")))
        out[int(tid)] = (name, vol, inv, ns)
    return out


class Window:
    """伪终端里起的一个程序。`host`：量内存的套 systemd-run（不许换出），量时间的不套（直接起）。"""

    def __init__(self, binary, env, cwd, args=(), host=True):
        binary = os.path.abspath(binary)
        self.binary = binary
        self.started = time.monotonic()
        argv = [binary, *args]
        # 设了 `H32_PERF=<输出前缀>` 的（只为看 CPU 花在哪，`perf` 那几遍用；量数的几遍不设）：程序在 `perf record` 底下起（所有线程，
        # 连后起的），关窗口时先杀程序本身，等 perf 写完再收尾。
        prefix = os.environ.get("H32_PERF")
        self.perf = bool(prefix)
        if prefix:
            n = len([x for x in os.listdir(os.path.dirname(prefix)) if x.startswith(os.path.basename(prefix) + ".")])
            argv = ["perf", "record", *os.environ.get("H32_PERF_ARGS", "-F 2999").split(), "-o", f"{prefix}.{n}.data", "--", *argv]
        self.pid, self.fd = pty_run.spawn(argv, env, host=HOST if host else (), cwd=cwd)
        self.out = b""
        self.total = 0
        self.prog = None

    def pump(self, seconds):
        chunk = pty_run.pump(self.fd, seconds)
        self.out = (self.out + chunk)[-262144:]
        self.total += len(chunk)
        return chunk

    def wait_for(self, needle, timeout=30.0):
        """读到 `needle` 为止（从调用这一刻起读到的里面找），交回用了几秒。"""
        start = time.monotonic()
        seen = b""
        while needle not in seen:
            if time.monotonic() - start > timeout:
                raise TimeoutError(f"等了 {timeout:.0f} 秒没看到 {needle!r}：{seen[-400:]!r}")
            chunk = self.pump(0.001)
            seen = (seen + chunk)[-262144:]
        return time.monotonic() - start

    def ready(self, timeout=30.0):
        self.wait_for(PROMPT, timeout)
        self.prog = realuse.target_pid(self.pid, os.path.basename(self.binary))
        return self.prog

    def say(self, line):
        os.write(self.fd, line.encode())
        self.pump(0.2)
        os.write(self.fd, b"\r")

    def settle(self, quiet=0.5, timeout=60.0):
        """读到连着 `quiet` 秒没有新输出为止。"""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if not self.pump(quiet):
                return
        raise TimeoutError("屏幕一直没静下来")

    def close(self):
        if self.perf and self.prog:
            import signal
            os.kill(self.prog, signal.SIGKILL)
            end = time.monotonic() + 120
            while time.monotonic() < end and os.waitpid(self.pid, os.WNOHANG) == (0, 0):
                self.pump(0.2)
            import shutil
            shutil.rmtree(pty_run._RUNTIMES.pop(self.pid, ""), ignore_errors=True)
            os.close(self.fd)
            return
        pty_run.kill(self.pid, self.fd)


def wait_until(cond, timeout, step=0.1, pump=()):
    """等 `cond()` 为真；等的时候读这几个窗口的输出（不读的话伪终端写满了程序会卡住）。"""
    end = time.monotonic() + timeout
    while not cond():
        if time.monotonic() > end:
            raise TimeoutError("等超时")
        if pump:
            for w in pump:
                w.pump(step / max(len(pump), 1))
        else:
            time.sleep(step)


def big_files(root, count=40, lines=2000, width=100, seed=7):
    """`count` 个大文件（每个 `lines` 行，每行约 `width` 个 ASCII 字），垫上下文用；内容各不相同。交回路径。"""
    os.makedirs(root, exist_ok=True)
    rng = random.Random(seed)
    out = []
    for i in range(count):
        path = os.path.join(root, f"big_{i:02d}.log")
        with open(path, "w") as f:
            for k in range(lines):
                head = f"{i:02d}:{k:04d} "
                body = " ".join(rng.choice(realuse.WORDS) for _ in range(width // 6))
                f.write((head + body)[:width].ljust(width - 1) + "\n")
        out.append(path)
    return out


def median(xs):
    xs = sorted(xs)
    if not xs:
        return None
    n = len(xs)
    return xs[n // 2] if n % 2 else (xs[n // 2 - 1] + xs[n // 2]) / 2


def pct(xs, p):
    xs = sorted(xs)
    if not xs:
        return None
    k = min(len(xs) - 1, max(0, int(round(p / 100 * (len(xs) - 1)))))
    return xs[k]


def binary_info(path):
    path = os.path.abspath(path)
    return {"path": path, "bytes": os.path.getsize(path)}


# ---------------------------------------------------------------- 照用户说的话回（几个脚本共用的一份剧本）

import re  # noqa: E402

# 派子代理的那条后台命令结束的回报（CT-3 起子代理经后台的 `tool agent` 派）：标题是 `派k个子代理` 交代的「子任务<窗口>-<i>」。
# 报告长的，回报里只留命令输出的最后一截，`<subagent-report` 那一行可能截掉了，所以照标题认。
AGENT_ENDED = re.compile(r'<command-ended [^>]*title="子任务\d+-\d+"')

PAD = re.compile(r"垫到(\d+)")
WALK = re.compile(r"走到(\d+)")
STREAM = re.compile(r"流式(\d+)")
SPAWN = re.compile(r"派(\d+)个子代理")
TASK = re.compile(r"子任务(\d+)-(\d+)")


def last_user(messages):
    return max((i for i, m in enumerate(messages) if m.get("role") == "user"), default=0)


def content_text(message):
    c = message.get("content")
    return c if isinstance(c, str) else json.dumps(c, ensure_ascii=False)


def markdown(rng, tokens):
    """像真的回答的 Markdown（标题、几段话、列表、代码块、表格，照 `realuse.answer` 的样子），切成 `tokens` 段（每段 1～5 个字）。"""
    pieces = []
    while len(pieces) < tokens:
        block = realuse.answer(rng, rng.randint(1, 999)) + "\n\n"
        i = 0
        while i < len(block) and len(pieces) < tokens:
            step = rng.randint(1, 5)
            pieces.append(block[i:i + step])
            i += step
    return pieces


class Talk:
    """照最后一条用户的话回：

    - `垫到N`：上下文（请求体字节数 ÷ 4）不到 N 个 token 的，调一次 `view` 看一个大文件（读到差不多正好够的行数），够了回
      「垫好了」。
    - `走到N`：一步读一段大文件（约 `grow` 个 token），接着 `tiny` 步只读一个一行的小文件，到 N 为止回「走到了」：自身开销那一项
      每一步的工具都几乎不花时间。
    - `第n轮：`：照 `realuse.Plan` 那一轮（想、调 1～4 回工具、写一段回答）。
    - `流式N`：一段 N 个 token 的 Markdown，每 `1/rate` 秒一段。
    - `派k个子代理`：一步并排 k 条放到后台的 `shell` 命令，各跑一次 `tool agent`（标题、交代写「子任务<窗口>-<i>」），拿到结果
      回「派出去了」；后台命令跑完、带着回报（`<subagent-report`，长的报告这一行会被截掉，另照命令结束的回报里的标题认，
      [`AGENT_ENDED`]）叫醒的回「看到回报了」（2026-12-14 CT-3d：原来是原生的
      `subagent` 调用，CT-3 起子代理只经命令派）。
    - 子会话（系统提示带 `CHILD`）：照交代做 `child_steps` 步，每步 `view` 一段大文件、跑一条 `grep`，每步回以前等 `child_delay` 秒，
      最后回一句报告。
    - 别的（「你好」这类）：回一句话。
    回过的每一次记在 `server.state["tags"]` 里（(种类, 数)），等的一方照它认。"""

    def __init__(self, project, files, big, window=0, seed=1, grow=10000, tiny=None, rate=50.0,
                 child_steps=8, child_delay=0.6, child_lines=500, child_tokens=0, child_rate=0.0):
        self.project, self.files, self.big = project, files, big
        self.window, self.seed, self.grow = window, seed, grow
        self.tiny = tiny
        self.rate = rate
        self.child_steps, self.child_delay, self.child_lines = child_steps, child_delay, child_lines
        self.child_tokens = child_tokens
        self.child_gap = 1.0 / child_rate if child_rate else 0.0
        self.cursor = 0
        self.lock = threading.Lock()

    def next_big(self):
        with self.lock:
            path = self.big[self.cursor % len(self.big)]
            self.cursor += 1
            return path, self.cursor

    def __call__(self, body, server):
        tags = server.state.setdefault("tags", [])
        before = len(tags)
        reply = self.answer(body, server, tags)
        reply.tag = tags[-1] if len(tags) > before else None
        return reply

    def answer(self, body, server, tags):
        if SUMMARY in body:
            tags.append(("summary", 0))
            rng = random.Random(len(body))
            return Reply(text(realuse.pieces("摘要：" + realuse.chinese(rng, 1500), rng)))
        messages = json.loads(body).get("messages", [])
        at = last_user(messages)
        said = content_text(messages[at]) if messages else ""
        steps = sum(1 for m in messages[at + 1:] if m.get("role") == "assistant")
        tokens = len(body) // 4
        rng = random.Random(len(body))
        if CHILD in body:
            m = TASK.search(said)
            if steps < self.child_steps:
                path, k = self.next_big()
                grep = f"grep -rn {rng.choice(realuse.WORDS)} src | head -n 40"
                said_ev = []
                if self.child_tokens:
                    pieces = markdown(rng, self.child_tokens)
                    third = len(pieces) // 3
                    said_ev = [{"reasoning_content": p} for p in pieces[:third]] + text(pieces[third:])
                read = {"path": path} if self.child_lines <= 1 else {"path": path, "offset": 1 + (k * 97) % 1000, "limit": self.child_lines}
                return Reply(said_ev + calls([(f"c{k}a", "view", read),
                                    (f"c{k}b", "shell", {"command": grep, "description": "find"})]),
                             finish="tool_calls", delay=self.child_delay, gap=self.child_gap)
            tags.append(("child", m.group(0) if m else ""))
            report = text(markdown(rng, self.child_tokens)) if self.child_tokens else text(realuse.pieces("报告：" + realuse.chinese(rng, 200), rng))
            return Reply(report, delay=self.child_delay, gap=self.child_gap)
        if REPORT in said.encode() or AGENT_ENDED.search(said):
            tags.append(("report", 0))
            return Reply(text(["看到", "回报了。"]))
        m = PAD.search(said)
        if m:
            target = int(m.group(1))
            if tokens < target:
                path, k = self.next_big()
                need = (target - tokens) * 4
                lines = max(1, min(2000, need // 110 + 1))
                args = {"path": path} if lines >= 2000 else {"path": path, "offset": 1, "limit": lines}
                return Reply(calls([(f"p{k}", "view", args)]), finish="tool_calls")
            tags.append(("padded", target))
            return Reply(text(["垫好了", f"，{tokens} 个 token。"]))
        m = WALK.search(said)
        if m:
            target = int(m.group(1))
            if tokens < target:
                path, k = self.next_big()
                if self.tiny and steps % (self.tiny + 1) != 0:
                    return Reply(calls([(f"w{k}", "view", {"path": os.path.join(self.project, "tiny.txt")})]),
                                 finish="tool_calls")
                lines = max(1, min(2000, self.grow * 4 // 110))
                return Reply(calls([(f"w{k}", "view", {"path": path, "offset": 1, "limit": lines})]), finish="tool_calls")
            tags.append(("walked", target))
            return Reply(text(["走到了", f"，{tokens} 个 token。"]))
        m = STREAM.search(said)
        if m:
            n = int(m.group(1))
            tags.append(("stream", n))
            return Reply(text(markdown(random.Random(self.seed * 31 + n), n)), gap=1.0 / self.rate, tokens=n)
        m = SPAWN.search(said)
        if m:
            k = int(m.group(1))
            if steps == 0:
                orders = [(f"s{self.window}_{i}", "shell",
                           {"command": fake_model.tool_command(
                               "agent", "--description", f"子任务{self.window}-{i}",
                               f"子任务{self.window}-{i}：读一读项目里的日志，找出和 {rng.choice(realuse.WORDS)} 有关的行，写一份报告。"),
                            "description": f"子任务{self.window}-{i}", "run_in_background": True})
                          for i in range(k)]
                return Reply(calls(orders), finish="tool_calls")
            tags.append(("spawned", k))
            return Reply(text(["派出去了。"]))
        m = realuse.ROUND.search(said)
        if m:
            n = int(m.group(1))
            plan = realuse.Plan(self.seed, n, self.project, self.files)
            if steps < len(plan.rounds):
                thinking, note, cs = plan.rounds[steps]
                ev = [{"reasoning_content": p} for p in realuse.pieces(thinking, rng)]
                ev += text(realuse.pieces(note, rng))
                for i, call in enumerate(cs):
                    head = {"index": i, "id": call["id"], "type": "function", "function": {"name": call["function"]["name"], "arguments": ""}}
                    ev.append({"tool_calls": [head]})
                    for p in realuse.pieces(call["function"]["arguments"], rng):
                        ev.append({"tool_calls": [{"index": i, "function": {"arguments": p}}]})
                return Reply(ev, finish="tool_calls")
            tags.append(("round", n))
            ev = [{"reasoning_content": p} for p in realuse.pieces(plan.thinking, rng)]
            return Reply(ev + text(realuse.pieces(plan.answer, rng)))
        tags.append(("hello", 0))
        return Reply(text(["好的，", "这是本机假服务器的回答。"]))


def tagged(server, tag):
    """`server` 回过 `tag` 这一次、并且已经回完（记进了 `records`）。"""
    return server.count(lambda r: r["tag"] == tag) > 0


def project(place, seed=1):
    """工作目录：`realuse.make_project` 的小项目、`logs/` 下 40 个 200 kB 的大文件、一个一行的 `tiny.txt`。交回 (目录, 小项目的文件, 大文件)。"""
    work = os.path.join(place, "work")
    os.makedirs(work)
    files = realuse.make_project(work, random.Random(seed))
    big = big_files(os.path.join(work, "logs"))
    with open(os.path.join(work, "tiny.txt"), "w") as f:
        f.write("ok\n")
    return work, files, big
