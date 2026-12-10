#!/usr/bin/env python3
"""长剧本：像真人那样在一个窗口里用很久，每 10 轮记一次占用（帮手七十，2026-11-28）。

`realuse.py`（红线 7～11 的尺子）是固定的 80 轮，每轮只有读、跑命令、改、写。真用的人杂得多。这一份在一个进程里连着做几百轮，
次序照种子打乱（同一个种子同一份程序走出同一串操作，能重放），中间夹着：

- 派子代理（一次并排三四个，子会话各自读文件、跑 `grep`，报回来叫醒主会话）；
- 后台命令：跑完的、被模型用 `jobs stop` 打断的、`watch` 着一行一行叫醒的；
- MCP 的工具（`fake_mcp.sh`）；`ask_user` 提问（选项带预览，按 ↓ 回车答；不带选项的在「其他」里写字再 `Ctrl+V` 贴一张图）；
- 读图片（`read` 一张几百 kB 的 PNG）、几 MB 的工具输出（`cat` 一个大文件）、几万 token 的流式回答、几百 kB 的粘贴、输入框里贴图；
- `/model` 换模型（另一个模型的窗口设得小，换过去以后几轮就自动压缩）、`/compact`、`/undo` 再 `/restore`、`/files`、
  `/new` 开一个会话说一轮再 `/sessions` 切回来、`/config` 开了关、改窗口大小、鼠标滚轮翻到很早以前再翻回来、点开很多步骤再收起、
  `/copy`（OSC 52）、`Ctrl+Z`（伪终端里没有作业控制，挂起当场回来）、`Ctrl+G` 外部编辑器（替身是一句 `printf`）、回答中途 `Esc` 打断。

每做完一步核对：程序还活着；该画出来的字画出来了（这一轮最后那句「第 k 轮做完了。」在屏幕上）；输入框能打字（打两个字等它出现、
再删掉，记下用了多久）；隔几步把窗口缩一列再放回去逼它整屏重画，和重画前逐行比（画错的地方会对不上）。哪一步崩了、卡住了、
画错了，记进 `findings`，带着种子和第几步：`--seed S --until N` 能照原样走到那一步。

量：每 10 轮闲下来读一次 RSS、PSS、匿名、`VmHWM`、线程数、打开的描述符数、子进程数（其中僵尸）、数据目录的大小、累计的 CPU、
累计写盘；另起一条线程每 2 毫秒读一次 `statm`，记下最高的那一下在哪一步（`VmHWM` 会漏一闪而过的峰：它准，但不知道是哪一步）。
每一步前后各读一次匿名内存，按操作的种类汇总「这一步让匿名涨了多少」、十步以后还剩多少。全部做完闲下来，`strace -f` 采 60 秒，
数每条线程醒了几次。

只用标准库。假模型只连本机回环（`scene.Server`，HTTPS，听 127.0.0.2）；数据目录、家目录、工作目录都在 `--root` 下的临时目录里，
程序套 `systemd-run --user --scope -p MemorySwapMax=0`，不连外网。

用法：
    long.py <程序> [--turns 300] [--seed 1] [--json 输出] [--until N] [--skip op,op] [--strace 60] [--keep]
    long.py <程序> --ops round,agents,ask,...   只按给的次序做这几步（调试用）

`--turns` 数的是「说话的轮数」（每一步要么说一轮、要么是不说话的界面操作）；界面操作照轮数按比例插进去。
"""

import argparse
import base64
import fcntl
import json
import os
import random
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import scene  # noqa: E402
import vt  # noqa: E402

FORK = b"Write a detailed summary of the conversation above"
TAG = re.compile(r"〔([a-z_]+)#(\d+)〕")
JOB = re.compile(r"\b(j\d+)\b")
SMALL = "small"  # 另一个模型：窗口小，换过去以后几轮就自动压缩
SMALL_WINDOW = 160000
DONE_MARK = "▣"


def end_line(k):
    return f"第 {k} 轮做完了。"


def last_tag(text):
    """一句话里最后一个 `〔op#k〕`。压缩以后摘要那一块和后面挨着的你说的话并成一条（`lm2-core/src/turn/body.rs`），摘要里带着压掉的
    那一截最后一个标记：新说的那句的标记在它后面，取最后一个（同 `realuse.py` 取 `found[-1]`；帮手一百二十，2026-12-01：原来取
    第一个，第 13 轮被认成第 12 轮、又答了一遍第 12 轮，等不到第 13 轮答完）。"""
    found = list(TAG.finditer(text))
    return found[-1] if found else None


# ---------------------------------------------------------------- 造文件


def png(path, side, seed):
    """一张 side×side 的 RGB 噪点 PNG（压不小，几百 kB）。"""
    rng = random.Random(seed)
    rows = b"".join(b"\x00" + bytes(rng.getrandbits(8) for _ in range(side * 3)) for _ in range(side))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    head = struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows, 1)) + chunk(b"IEND", b""))


def big_text(path, megabytes, seed):
    rng = random.Random(seed)
    with open(path, "w") as f:
        n = 0
        i = 0
        while n < megabytes * 1024 * 1024:
            line = f"{i:07d} " + " ".join(rng.choice(realuse.WORDS) for _ in range(12)) + "\n"
            f.write(line)
            n += len(line)
            i += 1


def fakes(place, shot):
    """假的剪贴板命令（`wl-paste` 交一张图，别的一律失败）、假的编辑器。交回 PATH 前面要加的目录。"""
    d = os.path.join(place, "fakebin")
    os.makedirs(d)
    shutil.copyfile(shot, os.path.join(d, "data"))
    with open(os.path.join(d, "types"), "w") as f:
        f.write("image/png\n")

    def script(name, body):
        p = os.path.join(d, name)
        with open(p, "w") as f:
            f.write(f'#!/bin/sh\nhere=$(dirname "$0")\n{body}\n')
        os.chmod(p, 0o755)

    script("wl-paste", 'case "$*" in *--list-types*) cat "$here/types" ;; *) cat "$here/data" ;; esac')
    for name in ("wl-copy", "xclip", "xsel", "pbcopy", "pbpaste", "osascript", "xdg-open"):
        script(name, "cat >/dev/null 2>&1; exit 1")
    # 外部编辑器：把 $EDITOR_TEXT 文件里的字写进程序给的文件（每次换一句，由剧本写好）。
    script("fake-editor", 'cat "$here/editor-text" > "$1"')
    return d


# ---------------------------------------------------------------- 假模型


class Policy:
    """照最后一条用户的话里的 `〔op#k〕` 回。没有标记的（后台命令了结、监视出行、子代理回报这些叫醒）回一句「收到。」。"""

    def __init__(self, seed, project, files, paths):
        self.seed, self.project, self.files, self.paths = seed, project, files, paths
        self.plans = {}
        self.lock = threading.Lock()
        self.started = 0
        self.children = {}
        self.agents = {}
        self.wakes = 0
        self.summaries = 0
        self.slow_gap = 0.02
        self.finished = set()

    def plan(self, k):
        with self.lock:
            if k not in self.plans:
                self.plans[k] = realuse.Plan(self.seed, k, self.project, self.files)
            return self.plans[k]

    dump = None

    def __call__(self, body, server):
        with self.lock:
            self.started += 1
            n = self.started
        if self.dump:
            with open(os.path.join(self.dump, f"request-{n:04d}.json"), "wb") as f:
                f.write(body)
        try:
            reply = self.answer(body)
        except Exception as e:  # noqa: BLE001  假模型自己的错：照一句话回，记下来
            reply = scene.Reply(scene.text([f"假模型出错：{e!r}"]))
            reply.tag = ("error", repr(e))
        return reply

    def final(self, k, words, rng, gap=0.0):
        r = scene.Reply(scene.text(realuse.pieces(words + "\n\n" + end_line(k), rng)), gap=gap)
        r.tag = ("done", k)
        return r

    def answer(self, body):
        rng = random.Random(len(body))
        # 摘要请求有两种（`lm2-core/src/turn/compact.rs`）：fork 式照平常的开头和工具编、摘要的指令接在最后（[`FORK`]）；隔离式
        # 换掉系统提示（`scene.SUMMARY`）。
        if scene.SUMMARY in body or FORK in body:
            with self.lock:
                self.summaries += 1
            # 摘要里带上压掉的那一截最后一句话的标记（同 realuse：自动压缩可能把这一轮开头那句也压掉，之后照摘要认是哪一步）。
            tags = TAG.findall(body.decode("utf-8", "replace"))
            said = f"〔{tags[-1][0]}#{tags[-1][1]}〕" if tags else ""
            r = scene.Reply(scene.text(realuse.pieces("摘要：" + said + realuse.chinese(rng, 1500), rng)))
            r.tag = ("summary", self.summaries)
            return r
        data = json.loads(body)
        messages = data.get("messages", [])
        if "tools" not in data:
            r = scene.Reply(scene.text(["题"]))
            r.tag = ("aside", 0)
            return r
        at = scene.last_user(messages)
        said = scene.content_text(messages[at]) if messages else ""
        steps = sum(1 for m in messages[at + 1:] if m.get("role") == "assistant")
        if scene.CHILD in body:
            m = scene.TASK.search(said)
            k = int(m.group(1)) if m else -1
            if steps < 2:
                path = rng.choice(self.paths["logs"])
                grep = f"grep -rn {rng.choice(realuse.WORDS)} src | head -n 40"
                r = scene.Reply(scene.calls([(f"c{k}_{steps}a{rng.randint(0, 1 << 30)}", "read", {"file_path": path, "offset": 1 + rng.randint(0, 1000), "limit": 300}),
                                             (f"c{k}_{steps}b{rng.randint(0, 1 << 30)}", "shell", {"command": grep, "description": "找"})]),
                                finish="tool_calls", delay=0.1)
                return r
            with self.lock:
                self.children[k] = self.children.get(k, 0) + 1
            r = scene.Reply(scene.text(realuse.pieces("报告：" + realuse.chinese(rng, 200), rng)), delay=0.1)
            r.tag = ("child", k)
            return r
        m = last_tag(said)
        if not m:
            # 一轮中间插进来的叫醒（`jobs stop` 停掉的命令「结束了」那一条排在工具结果后面）：往前找最近一句带标记的话，那一步还没
            # 答完的照它接着走。
            for j in range(at - 1, -1, -1):
                if messages[j].get("role") != "user":
                    continue
                mm = last_tag(scene.content_text(messages[j]))
                if mm:
                    with self.lock:
                        open_ = int(mm.group(2)) not in self.finished
                    if open_:
                        m, at = mm, j
                        steps = sum(1 for x in messages[j + 1:] if x.get("role") == "assistant")
                    break
        if not m:
            with self.lock:
                self.wakes += 1
            r = scene.Reply(scene.text(["收到", "。"]))
            r.tag = ("wake", self.wakes)
            return r
        op, k = m.group(1), int(m.group(2))
        r = getattr(self, "op_" + op, self.op_round)(k, steps, messages, rng)
        if getattr(r, "tag", None) == ("done", k):
            with self.lock:
                self.finished.add(k)
        return r

    def tool(self, items):
        return scene.Reply(scene.calls(items), finish="tool_calls")

    def op_round(self, k, steps, messages, rng):
        plan = self.plan(k)
        if steps < len(plan.rounds):
            thinking, note, cs = plan.rounds[steps]
            ev = [{"reasoning_content": p} for p in realuse.pieces(thinking, rng)]
            ev += scene.text(realuse.pieces(note, rng))
            for i, call in enumerate(cs):
                head = {"index": i, "id": call["id"], "type": "function", "function": {"name": call["function"]["name"], "arguments": ""}}
                ev.append({"tool_calls": [head]})
                for p in realuse.pieces(call["function"]["arguments"], rng):
                    ev.append({"tool_calls": [{"index": i, "function": {"arguments": p}}]})
            return scene.Reply(ev, finish="tool_calls")
        ev = [{"reasoning_content": p} for p in realuse.pieces(plan.thinking, rng)]
        r = scene.Reply(ev + scene.text(realuse.pieces(plan.answer.replace(f"第 {k} 轮做完了。", end_line(k)), rng)))
        r.tag = ("done", k)
        return r

    def op_big(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"b{k}", "shell", {"command": f"cat {self.paths['big']}", "description": "大输出"})])
        return self.final(k, "看完了这份大输出。", rng)

    def op_readbig(self, k, steps, messages, rng):
        if steps == 0:
            picks = rng.sample(self.paths["logs"], 3)
            return self.tool([(f"rb{k}_{i}", "read", {"file_path": p}) for i, p in enumerate(picks)])
        return self.final(k, "三个日志读完了。", rng)

    def op_longans(self, k, steps, messages, rng):
        pieces = scene.markdown(random.Random(self.seed * 31 + k), 30000)
        r = scene.Reply(scene.text(pieces + ["\n\n" + end_line(k)]), tokens=30000)
        r.tag = ("done", k)
        return r

    def op_agents(self, k, steps, messages, rng):
        if steps == 0:
            n = 3 + (k % 2)
            with self.lock:
                self.agents[k] = n
            return self.tool([(f"s{k}_{i}", "subagent", {"description": f"子任务{k}-{i}", "prompt": f"子任务{k}-{i}：读一读日志，找出和 {rng.choice(realuse.WORDS)} 有关的行，写一份报告。"}) for i in range(n)])
        return self.final(k, "派出去了。", rng)

    def op_bgdone(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"bg{k}", "shell", {"command": f"sleep 1; echo bgdone-{k}", "description": "后台跑一下", "run_in_background": True})])
        return self.final(k, "放到后台了。", rng)

    def op_bgkill(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"bk{k}", "shell", {"command": "sleep 600", "description": "跑很久的", "run_in_background": True})])
        if steps == 1:
            text = scene.content_text(messages[-1]) if messages else ""
            m = JOB.search(text)
            return self.tool([(f"bks{k}", "jobs", {"action": "stop", "id": m.group(1) if m else "j1"})])
        return self.final(k, "停掉了。", rng)

    def op_watch(self, k, steps, messages, rng):
        if steps == 0:
            cmd = f"for i in 1 2 3; do echo w{k}-$i; sleep 0.5; done"
            return self.tool([(f"wt{k}", "shell", {"command": cmd, "description": f"盯{k}", "watch": True})])
        return self.final(k, "盯着了。", rng)

    def op_mcp(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"m{k}", fake_model.MCP_TOOL, {"text": f"mcp-{k}"})])
        return self.final(k, "MCP 回来了。", rng)

    def op_ask(self, k, steps, messages, rng):
        if steps == 0:
            q = {"questions": [{"question": f"第{k}题用哪种布局？", "header": "布局", "options": [
                {"label": "网格", "preview": "+--+--+\n|  |  |\n+--+--+"},
                {"label": "列表", "preview": "- one\n- two\n- three"},
                {"label": "卡片", "description": "一张一张"}]}]}
            return self.tool([(f"a{k}", "ask_user", q)])
        return self.final(k, "照你选的做。", rng)

    def op_askimg(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"ai{k}", "ask_user", {"questions": [{"question": f"第{k}题哪里不对？"}]})])
        return self.final(k, "看到图了。", rng)

    def op_image(self, k, steps, messages, rng):
        if steps == 0:
            return self.tool([(f"im{k}", "read", {"file_path": self.paths["image"]})])
        return self.final(k, "看了这张图。", rng)

    def op_slow(self, k, steps, messages, rng):
        # 慢慢地流：中途被 Esc 打断。
        pieces = scene.markdown(random.Random(k), 3000)
        r = scene.Reply(scene.text(pieces + [end_line(k)]), gap=self.slow_gap)
        r.tag = ("done", k)
        return r



class Server(scene.Server):
    """同 `scene.Server`，另外：程序中途断开（Esc 打断）的那一次也记一条（`finish` 写 `aborted`），在回的请求数才对得上。"""

    def __init__(self, place, policy):
        super().__init__(place, policy)
        handler = self.httpd.RequestHandlerClass
        outer = self
        plain = handler.do_POST

        def do_post(h):
            n = len(outer.records)
            try:
                plain(h)
            except (BrokenPipeError, ConnectionResetError, OSError) as e:
                with outer.lock:
                    outer.records.append({"head": 0, "got": 0, "first": 0, "done": time.monotonic(), "size": 0, "finish": "aborted",
                                          "tag": ("aborted", repr(e)), "out_tokens": 0, "child": False, "summary": False})
                h.close_connection = True

        handler.do_POST = do_post

# ---------------------------------------------------------------- 程序那一边


class Stuck(Exception):
    pass


class Died(Exception):
    pass


def proc_children(pid):
    """`pid` 的全部子孙：[(pid, 状态, 名字)]。"""
    out, todo = [], [pid]
    while todo:
        p = todo.pop()
        try:
            for tid in os.listdir(f"/proc/{p}/task"):
                with open(f"/proc/{p}/task/{tid}/children") as f:
                    for c in f.read().split():
                        c = int(c)
                        try:
                            with open(f"/proc/{c}/stat") as s:
                                st = s.read()
                            name = st[st.index("(") + 1:st.rindex(")")]
                            state = st.rsplit(")", 1)[1].split()[0]
                        except OSError:
                            continue
                        out.append((c, state, name))
                        todo.append(c)
        except OSError:
            continue
    return out


def dir_kb(root):
    total = 0
    for base, _dirs, files in os.walk(root):
        for f in files:
            try:
                total += os.lstat(os.path.join(base, f)).st_blocks * 512
            except OSError:
                pass
    return total // 1024


def rollup(pid):
    out = {}
    with open(f"/proc/{pid}/smaps_rollup") as f:
        for line in f:
            parts = line.split()
            if len(parts) >= 2 and parts[0].endswith(":") and parts[1].isdigit():
                out[parts[0][:-1]] = int(parts[1])
    return out


def status(pid):
    out = {}
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            k, _, v = line.partition(":")
            out[k] = v.strip()
    return out


def snapshot(pid, data_root):
    r = rollup(pid)
    st = status(pid)
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    cpu_ms = (int(fields[11]) + int(fields[12])) * 1000 // os.sysconf("SC_CLK_TCK")
    io = {}
    with open(f"/proc/{pid}/io") as f:
        for line in f:
            k, v = line.split(":")
            io[k] = int(v)
    kids = proc_children(pid)
    return {
        "rss_kb": r.get("Rss"), "pss_kb": r.get("Pss"), "anon_kb": r.get("Anonymous"), "swap_kb": r.get("Swap"),
        "hwm_kb": int(st["VmHWM"].split()[0]), "threads": int(st["Threads"]),
        "fds": len(os.listdir(f"/proc/{pid}/fd")),
        "children": len(kids), "zombies": sum(1 for c in kids if c[1] == "Z"), "kids": [f"{c[2]}:{c[1]}" for c in kids][:20],
        "data_kb": dir_kb(data_root), "cpu_ms": cpu_ms, "write_bytes_kb": io["write_bytes"] // 1024, "wchar_kb": io["wchar"] // 1024,
    }


class Sampler(threading.Thread):
    """每 `period` 秒读一次 `statm` 的常驻页数，记最高的一下和那时在做哪一步。"""

    def __init__(self, pid, period=0.002):
        super().__init__(daemon=True)
        self.pid, self.period = pid, period
        self.label = "起来"
        self.peak = (0, None, 0.0)
        self.per_label = {}
        self.samples = 0
        self.stop = False
        self.page_kb = os.sysconf("SC_PAGE_SIZE") // 1024

    def run(self):
        path = f"/proc/{self.pid}/statm"
        try:
            fd = os.open(path, os.O_RDONLY)
        except OSError:
            return
        while not self.stop:
            try:
                rss = int(os.pread(fd, 128, 0).split()[1]) * self.page_kb
            except (OSError, ValueError, IndexError):
                break
            self.samples += 1
            label = self.label
            if rss > self.peak[0]:
                self.peak = (rss, label, time.time())
            if rss > self.per_label.get(label, 0):
                self.per_label[label] = rss
            time.sleep(self.period)
        os.close(fd)


class Driver:
    def __init__(self, binary, place, policy, server, env, work, log):
        self.binary, self.place, self.policy, self.server, self.env, self.work = binary, place, policy, server, env, work
        self.log = log
        self.rows, self.cols = 45, 160
        self.w = scene.Window(binary, env, work)
        self.scr = vt.Screen(self.rows, self.cols)
        self.raw_tail = b""
        self.raw_total = 0
        self.findings = []
        self.step = 0
        self.label = ""
        self.typing = []
        self.captures = []

    # ---- 读屏

    def pump(self, seconds):
        chunk = self.w.pump(seconds)
        if chunk:
            self.scr.feed(chunk)
            self.raw_tail = (self.raw_tail + chunk)[-(4 << 20):]
            self.raw_total += len(chunk)
        return chunk

    def since(self, mark):
        """`mark`（`raw_total` 的一个值）以后读到的输出（多带 64 字节，免得切在转义中间）。"""
        return self.raw_tail[-min(len(self.raw_tail), self.raw_total - mark + 64):]

    def screen(self):
        return self.scr.text()

    def alive(self):
        pid = self.w.prog
        try:
            with open(f"/proc/{pid}/stat") as f:
                return f.read().rsplit(")", 1)[1].split()[0] not in ("Z", "X")
        except OSError:
            return False

    def wait(self, pred, timeout, what):
        end = time.monotonic() + timeout
        while True:
            if pred(self.screen()):
                return
            if not self.alive():
                raise Died(what)
            if time.monotonic() > end:
                raise Stuck(what)
            self.pump(0.002)

    def settle(self, quiet=0.4, timeout=60.0):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if not self.pump(quiet):
                return
        raise Stuck("屏幕一直没静下来")

    def inflight(self):
        return self.policy.started - len(self.server.records)

    def idle(self, timeout=180.0, calm=1.0):
        """假模型那边没有在回的请求、连着 `calm` 秒没有新请求，屏幕也静下来。"""
        end = time.monotonic() + timeout
        last = (self.policy.started, time.monotonic())
        while time.monotonic() < end:
            self.pump(0.05)
            now = self.policy.started
            if now != last[0] or self.inflight() > 0:
                last = (now, time.monotonic())
                continue
            if time.monotonic() - last[1] >= calm:
                self.settle()
                return
            if not self.alive():
                raise Died("等闲下来")
        raise Stuck(f"等闲下来：还有 {self.inflight()} 个请求在回")

    def send(self, data):
        os.write(self.w.fd, data)

    def type(self, text):
        self.send(text.encode())

    def done(self, k):
        return any(r["tag"] == ("done", k) for r in self.server.records)

    def capture(self, why):
        """一轮超过 60 秒没答完：抓现场。每条线程的状态和 `wchan`（另一台测试机上 `ptrace_scope` 是 1，gdb 挂不上兄弟进程，
        只能读这些）、假模型那边收到几个、回完几个、最后一个回完是几秒以前，`ss -tnp` 里这个进程的连接。"""
        pid = self.w.prog
        threads = []
        for tid in sorted(os.listdir(f"/proc/{pid}/task"), key=int):
            try:
                with open(f"/proc/{pid}/task/{tid}/stat") as f:
                    st = f.read()
                with open(f"/proc/{pid}/task/{tid}/wchan") as f:
                    wchan = f.read().strip()
                name = st[st.index("(") + 1:st.rindex(")")]
                threads.append(f"{tid} {name} {st.rsplit(')', 1)[1].split()[0]} {wchan}")
            except OSError:
                continue
        try:
            ss = subprocess.run(["ss", "-tnpi"], capture_output=True, text=True, timeout=10).stdout
            ss = "\n".join(l for l in ss.splitlines() if f"pid={pid}," in l)[:1500]
        except (OSError, subprocess.TimeoutExpired) as e:
            ss = repr(e)
        recs = self.server.records
        last = max((r["done"] for r in recs), default=None)
        info = {"why": why, "threads": threads, "requests_started": self.policy.started, "requests_done": len(recs),
                "last_done_ago_s": None if last is None else round(time.monotonic() - last, 1),
                "last_tags": [str(r["tag"]) for r in recs[-4:]], "ss": ss}
        self.captures.append(info)
        print(f"  !! 现场：{json.dumps(info, ensure_ascii=False)[:1500]}", file=sys.stderr, flush=True)
        return info

    def wait_done(self, k, timeout=300.0):
        end = time.monotonic() + timeout
        t0 = time.monotonic()
        caught = False
        while not self.done(k):
            if not caught and time.monotonic() - t0 > 60:
                caught = True
                self.capture(f"第 {k} 轮 60 秒没答完")
            if not self.alive():
                raise Died(f"等第 {k} 轮答完")
            if time.monotonic() > end:
                raise Stuck(f"等第 {k} 轮答完")
            self.pump(0.05)

    def at_bottom(self):
        self.send(b"\x1b[1;5F")  # Ctrl+End
        self.settle(0.3)

    def input_box_line(self, scr=None):
        scr = scr or self.screen()
        for line in reversed(scr.splitlines()):
            if "❯" in line and "│" in line:
                return line
        return None

    def probe_input(self, what=""):
        """打两个字，等它画在输入框里，再删掉；交回从按下到画出来的秒数。输入框不在的（开着整屏的页）报错。"""
        mark = "zq"
        t0 = time.monotonic()
        self.type(mark)
        try:
            self.wait(lambda s: any("❯ " + mark in l for l in s.splitlines()), 20, f"输入框打字{what}")
        finally:
            took = time.monotonic() - t0
        self.send(b"\x7f\x7f")
        self.wait(lambda s: not any("❯ " + mark in l for l in s.splitlines()), 20, "删掉打的字")
        self.typing.append(took)
        return took

    def say(self, op, k, text=""):
        line = f"〔{op}#{k}〕" + (text or realuse.chinese(random.Random(k * 7), random.Random(k).randint(20, 160)))
        self.type(line)
        self.pump(0.1)
        self.send(b"\r")

    def finding(self, severity, what, detail=""):
        scr = self.screen()
        item = {"severity": severity, "step": self.step, "op": self.label, "what": what, "detail": detail,
                "screen_tail": "\n".join(l.rstrip() for l in scr.splitlines()[-14:])}
        self.findings.append(item)
        print(f"  !! [{severity}] 第 {self.step} 步 {self.label}：{what} {detail}", file=sys.stderr, flush=True)

    def resize(self, rows, cols):
        self.rows, self.cols = rows, cols
        fcntl.ioctl(self.w.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self.scr = vt.Screen(rows, cols)

    def typed(self, scr=None):
        """输入框里打着的字（没打字时那一格画的是轮换的提示，前面多空一格：`❯  /jump …`）；没有输入框、没打字的交回 `None`。"""
        line = self.input_box_line(scr)
        m = re.search(r"❯ (\S.*?)\s*│", line) if line else None
        return m.group(1) if m else None

    def recover(self):
        """出错以后回到能打字的样子：Esc 两下、Ctrl+End，清掉输入框。清输入框用 `Ctrl+C`（框里有字时是清空，「按键」`Ctrl+C`）：
        原来发的 `Ctrl+U` 程序不认（Miyu 终端的输入框也不认），框里剩的字留到下一步，下一步打的 `/copy` 接在后面当一句话发了出去
        （帮手一百二十，2026-12-01）。"""
        for _ in range(3):
            self.send(b"\x1b")
            self.pump(0.3)
        self.pump(0.3)
        self.send(b"\x1b[1;5F")
        self.settle(0.4, 30)
        if self.typed() is not None:
            self.send(b"\x03")
            self.wait(lambda s: self.typed(s) is None, 20, "Ctrl+C 清掉输入框里剩的字")
        self.settle(0.4, 30)


VOLATILE = re.compile(r"▣ \d\d:\d\d|\d+(\.\d+)?s|[⠁-⣿]|\d\d:\d\d")


def stable(screen):
    """逐行比的时候去掉会自己变的：输入框里轮换的提示、时刻、计时、转圈。"""
    out = []
    for line in screen.splitlines():
        if "❯" in line and "│" in line:
            line = "<输入框>"
        out.append(VOLATILE.sub("#", line.rstrip()))
    return out


def transcript_rows(screen):
    """正文那几行（[`stable`] 洗过）：输入框上沿以上、再空出贴着它的四行（放提示、「跳转到底部」、弹出的框）。"""
    lines = stable(screen)
    top = max((i for i, l in enumerate(lines) if "╭" in l and "╮" in l), default=len(lines))
    return lines[:max(0, top - 4)]


# ---------------------------------------------------------------- 每一种操作


class Script:
    def __init__(self, d, rng, args, is_release):
        self.d, self.rng, self.args = d, rng, args
        self.k = 0
        self.main_name = "长剧本主会话"
        self.last_done = None
        self.on_small = False
        self.disabled = set(args.skip.split(",")) if args.skip else set()
        self.is_release = is_release
        self.interrupts = []
        self.side = 0
        self.compacts = []

    @property
    def last_done(self):
        return self._last_done

    @last_done.setter
    def last_done(self, k):
        # 换了最近答完的一轮：那以后还没有压缩、打断过（`latest_turn`）。
        self._last_done = k
        self.after_done = None

    def next_k(self):
        self.k += 1
        return self.k

    def talk(self, op, text="", timeout=300.0, check_end=True):
        d = self.d
        k = self.next_k()
        d.say(op, k, text)
        d.wait_done(k, timeout)
        d.idle()
        if check_end:
            self.check_end(k)
        self.last_done = k
        return k

    def latest_turn(self):
        """主会话最近的一轮是什么开的：`said`（第 `last_done` 轮，人说的话）、`wake`（那以后有叫醒的一回：后台命令了结、子代理
        报回来、盯着的命令出行）、`compact`（那以后 `/compact` 单开了一轮）、`other`（那以后有一轮没答完就被打断）。"""
        if self.after_done:
            return self.after_done
        recs = self.d.server.records
        at = max((i for i, r in enumerate(recs) if r["tag"] == ("done", self.last_done)), default=None)
        if at is not None and any(r["tag"] and r["tag"][0] == "wake" for r in recs[at + 1:]):
            return "wake"
        return "said"

    def check_end(self, k):
        d = self.d
        scr = d.screen()
        if end_line(k) not in scr:
            d.at_bottom()
            scr = d.screen()
            if end_line(k) not in scr:
                d.finding("中", "这一轮答完了，屏幕上没有最后那句", end_line(k))

    # 说话的
    def op_round(self):
        return self.talk("round")

    def op_big(self):
        return self.talk("big")

    def op_readbig(self):
        return self.talk("readbig")

    def op_longans(self):
        return self.talk("longans", timeout=600)

    def op_mcp(self):
        return self.talk("mcp")

    def op_image(self):
        return self.talk("image")

    def op_bgdone(self):
        d = self.d
        before = len(d.server.records)
        k = self.talk("bgdone")
        # 后台命令了结会叫醒她一回（回一句「收到。」）。
        end = time.monotonic() + 20
        while time.monotonic() < end and not any(r["tag"] and r["tag"][0] == "wake" for r in d.server.records[before:]):
            d.pump(0.1)
        d.idle()
        # 叫醒的那一回是最近的一轮：这时 `/undo` 撤的是它，不是第 k 轮（`latest_turn`、`op_undo`）。
        return k

    def op_bgkill(self):
        return self.talk("bgkill")

    def op_watch(self):
        k = self.talk("watch")
        d = self.d
        t0 = time.monotonic()
        while time.monotonic() - t0 < 4:
            d.pump(0.1)
        d.idle()
        return k

    def op_agents(self):
        d = self.d
        k = self.next_k()
        d.say("agents", k)
        d.wait_done(k)
        end = time.monotonic() + 240
        while d.policy.children.get(k, 0) < d.policy.agents.get(k, 99):
            if time.monotonic() > end:
                raise Stuck(f"等子代理回报：{d.policy.children.get(k, 0)}/{d.policy.agents.get(k)}")
            if not d.alive():
                raise Died("等子代理")
            d.pump(0.1)
        d.idle()
        self.last_done = k
        return k

    def op_ask(self):
        d = self.d
        k = self.next_k()
        d.say("ask", k)
        d.wait(lambda s: f"第{k}题用哪种布局？" in s, 60, "提问的抽屉")
        d.wait(lambda s: "+--+--+" in s, 20, "选中第一项时画预览")
        d.send(b"\x1b[B")
        d.wait(lambda s: "- three" in s, 20, "换到第二项预览跟着换")
        d.send(b"\r")
        d.wait_done(k)
        d.idle()
        self.check_end(k)
        self.last_done = k
        return k

    def op_askimg(self):
        d = self.d
        k = self.next_k()
        d.say("askimg", k)
        d.wait(lambda s: f"第{k}题哪里不对？" in s, 60, "提问的抽屉（不带选项）")
        d.send(b"\r")
        d.wait(lambda s: "Enter 保存" in s, 20, "进了「其他」的编辑")
        d.type("看这张 ")
        d.send(b"\x16")
        d.wait(lambda s: "[图片 1]" in s, 30, "Ctrl+V 把图收进写字的地方")
        d.send(b"\r")
        d.wait_done(k)
        d.idle()
        self.check_end(k)
        self.last_done = k
        return k

    def op_paste(self):
        d = self.d
        k = self.next_k()
        size = self.rng.choice((50, 200, 600)) * 1024
        rng = random.Random(k)
        lines = []
        n = 0
        while n < size:
            line = f"{len(lines):06d} " + " ".join(rng.choice(realuse.WORDS) for _ in range(10)) + " 中文的一段字。"
            lines.append(line)
            n += len(line.encode()) + 1
        body = "\n".join(lines)
        d.type(f"〔round#{k}〕看看这一大段：")
        d.send(b"\x1b[200~" + body.encode() + b"\x1b[201~")
        d.settle(0.5, 120)
        d.send(b"\r")
        d.wait_done(k)
        d.idle()
        self.check_end(k)
        self.last_done = k
        return k

    def op_pasteimg(self):
        d = self.d
        k = self.next_k()
        d.type(f"〔round#{k}〕看看这张截图 ")
        d.send(b"\x16")
        # 等图片块出现在输入框里（读剪贴板在一条小线程上，`lm2-ui/src/app/clip_wait.rs`）。原来整屏找「[图片」：右边栏里列着的
        # 前几轮发过的话（「〔round#24〕看看这张截图 [图片 1]」）也算，没等收进来就回车，发出去的那句没带图，图后来落进空了的输入框
        # （帮手一百二十，2026-12-01）。
        d.wait(lambda s: "截图 [图片" in (d.typed(s) or ""), 30, "输入框 Ctrl+V 收图")
        d.send(b"\r")
        d.wait_done(k)
        d.idle()
        self.check_end(k)
        self.last_done = k
        return k

    def op_editor(self):
        d = self.d
        k = self.next_k()
        with open(os.path.join(d.env["_FAKEBIN"], "editor-text"), "w") as f:
            f.write(f"〔round#{k}〕编辑器里写的话：" + realuse.chinese(random.Random(k), 60))
        d.send(b"\x07")
        d.wait(lambda s: f"〔round#{k}〕编辑器里写的话" in s, 30, "编辑器写的字放回输入框")
        d.send(b"\r")
        d.wait_done(k)
        d.idle()
        self.check_end(k)
        self.last_done = k
        return k

    def op_interrupt(self):
        """慢慢流的回答，流了一秒按 Esc：量从按下到假模型那边的连接断开（程序不再收）用了多久。"""
        d = self.d
        k = self.next_k()
        before = d.policy.started
        d.say("slow", k)
        end = time.monotonic() + 60
        while d.policy.started == before and time.monotonic() < end:
            d.pump(0.05)
        d.pump(1.0)
        t0 = time.monotonic()
        d.send(b"\x1b")
        d.pump(0.05)
        d.send(b"\x1b")  # 回答时 Esc 按两下才打断（帮助里写的「Esc Esc」）
        end = time.monotonic() + 30
        while d.inflight() > 0 and time.monotonic() < end:
            d.pump(0.01)
        took = time.monotonic() - t0
        if d.inflight() > 0:
            d.finding("中", "Esc 打断以后 30 秒假模型那边的请求还没断")
        self.interrupts.append(took)
        d.idle()
        if self.d.done(k):
            self.last_done = k
        elif self.last_done is not None:
            self.after_done = "other"
        d.send(b"\x15")
        d.settle()
        return took

    # 不说话的
    def op_model(self):
        d = self.d
        target = "deepseek-flash" if self.on_small else SMALL
        d.type("/model")
        d.send(b"\r")
        d.wait(lambda s: "─ 模型" in s, 20, "/model 的窗")
        d.type(target)
        d.pump(0.3)
        # 筛出来的可能不止一个（目录里还有 deepseek-v4-flash）：等光标停在名字正好是它的那一行。
        d.wait(lambda s: any(re.search(r"❯ " + re.escape(target) + r"\s", l) for l in s.splitlines()), 20, "筛出来、光标在它上面")
        d.send(b"\r")
        d.wait(lambda s: "─ 模型" not in s, 20, "窗关了")
        d.wait(lambda s: any(target in l for l in s.splitlines()[-3:]), 20, "底栏换了模型")
        self.on_small = not self.on_small

    def op_compact(self):
        """`/compact`：等到假模型收到摘要请求、屏幕写「上下文已压缩」，或者写「没有可压缩的内容」。"""
        d = self.d
        before = d.policy.summaries
        mark = d.raw_total
        d.type("/compact")
        d.pump(0.2)
        d.send(b"\r")
        end = time.monotonic() + 60
        seen = None
        while time.monotonic() < end:
            d.pump(0.1)
            tail = d.since(mark).decode("utf-8", "replace")
            if "没有可压缩的内容" in tail:
                seen = "nothing"
                break
            if "上下文已压缩" in tail:
                seen = "done"
                break
        self.compacts.append({"step": d.step, "seen": seen, "summary_requests": d.policy.summaries - before})
        if seen is None:
            d.finding("中", "/compact 以后 60 秒屏幕上既没写压缩完、也没写没有可压缩的", f"摘要请求 {d.policy.summaries - before} 个")
        elif seen == "done" and d.policy.summaries == before:
            d.finding("中", "/compact 写了「上下文已压缩」，假模型却没收到摘要请求")
        if seen == "done" and self.last_done is not None:
            self.after_done = "compact"
        d.idle()

    def op_undo(self):
        d = self.d
        if self.last_done is None:
            return
        k = self.last_done
        latest = self.latest_turn()
        d.at_bottom()
        shown = end_line(k) in d.screen()
        d.type("/undo")
        d.send(b"\r")
        d.wait(lambda s: "已撤回" in s, 30, "/undo 画撤销那一行")
        d.settle()
        scr = d.screen()
        if latest == "wake":
            # 第 k 轮以后有叫醒的那一回（放到后台的命令了结、子代理报回来、盯着的命令出了行）：最近的一轮是叫醒的那一回，撤的是它
            # （帮手九十六，2026-11-30，原来只认放到后台的；帮手一百二十，2026-12-01 加上子代理、盯着的）。第 k 轮还在；叫醒那一回
            # 不是人说的话开的，撤销说明不写哪一句、输入框里不放回哪一句（剧本里人说的话都带〔标记〕）。叫醒的那几回多的，第 k 轮
            # 的最后一句本来就可能翻出了屏幕：撤之前在屏幕上的才要求它还在。
            undo_line = next((l for l in scr.splitlines() if "已撤回" in l), "")
            box = d.input_box_line(scr) or ""
            if shown and end_line(k) not in scr:
                d.finding("低", "撤回叫醒的那一回，第 k 轮也不见了", end_line(k))
            if "〔" in undo_line or "〔" in box:
                d.finding("中", "撤回叫醒的那一回，撤销说明或输入框里写着别的轮里人说的话", f"{undo_line.strip()[:80]} | {box.strip()[:80]}")
        elif latest == "compact":
            # 第 k 轮以后 `/compact` 压过：手动压缩单开一轮（`lm2-ui/src/core/engine/session/undo.rs` 的 `earlier`，同旧程序），撤的是
            # 压缩那一轮，第 k 轮还在，撤销说明下面写「已撤回压缩」（帮手一百二十，2026-12-01）。
            if "已撤回压缩" not in scr:
                d.finding("低", "/compact 以后 /undo，撤销说明下面没写撤回了压缩")
            if shown and end_line(k) not in scr:
                d.finding("低", "撤回压缩那一轮，第 k 轮也不见了", end_line(k))
        elif latest == "said" and end_line(k) in scr:
            d.finding("低", "撤回以后那一轮的最后一句还在屏幕上", end_line(k))
        d.type("/restore")
        d.send(b"\r")
        d.wait(lambda s: "已撤回" not in s, 30, "/restore 去掉撤销那一行")
        d.at_bottom()
        if shown:
            d.wait(lambda s: end_line(k) in s, 20, "/restore 以后那一轮回来了")

    def op_files(self):
        d = self.d
        d.type("/files")
        d.send(b"\r")
        d.wait(lambda s: "文件修改" in s and d.input_box_line(s) is None or "没有" in s and "修改" in s, 20, "/files 开整屏的页")
        d.settle()
        for _ in range(3):
            d.send(b"\x1b[B")
            d.pump(0.1)
        d.send(b"\x1b")
        d.wait(lambda s: d.input_box_line(s) is not None, 20, "Esc 回会话")

    def op_config(self):
        d = self.d
        d.type("/config")
        d.send(b"\r")
        d.wait(lambda s: "Enter 进入" in s, 20, "/config 主菜单")
        d.send(b"\r")
        d.wait(lambda s: "◉ 通用" in s, 20, "通用页")
        for _ in range(4):
            d.send(b"\x1b[B")
            d.pump(0.1)
        d.send(b"\x1b")
        d.pump(0.3)
        for _ in range(3):
            if d.input_box_line() is not None:
                break
            d.send(b"\x1b")
            d.pump(0.4)
        d.wait(lambda s: d.input_box_line(s) is not None, 20, "关了设置回会话")

    def op_sessions(self):
        """`/new` 开一个会话，说一轮、起个名字，`/sessions` 筛出主会话切回去：输入框的边框上写着主会话的名字、它最后一轮画出来。"""
        d = self.d
        self.side += 1
        main_after = self.after_done  # 主会话第 main_k 轮以后压过、打断过的，切回来照旧
        d.type("/new")
        d.send(b"\r")
        d.settle()
        k = self.talk("round")
        name = f"长剧本旁会话{self.side}"
        d.type(f"/rename {name}")
        d.send(b"\r")
        d.wait(lambda s: any(name in l and "╮" in l for l in s.splitlines()), 20, "新会话改了名（输入框边框）")
        d.type("/sessions")
        d.send(b"\r")
        d.wait(lambda s: "会话" in s and d.input_box_line(s) is None or "未打开" in s, 20, "/sessions 的列表")
        d.settle()
        d.type("长剧本主")
        d.pump(0.5)
        d.send(b"\r")
        d.wait(lambda s: any(self.main_name in l and "╮" in l for l in s.splitlines()), 30, "切回主会话（输入框边框写着主会话）")
        d.settle(0.5)
        if self.main_k is not None:
            d.at_bottom()
            d.wait(lambda s: end_line(self.main_k) in s, 30, f"切回主会话，画出它最后一轮（第 {self.main_k} 轮）")
        self.last_done = self.main_k
        self.after_done = main_after

    def op_resize(self):
        d = self.d
        rows = self.rng.randint(20, 60)
        cols = self.rng.randint(70, 220)
        d.resize(rows, cols)
        d.settle(0.5)
        if d.input_box_line() is None:
            d.finding("中", f"改成 {cols}×{rows} 以后输入框没画出来")
        if self.rng.random() < 0.5:
            d.resize(45, 160)
            d.settle(0.5)

    def op_scroll(self):
        """鼠标滚轮往上翻 `notches` 格（一半的时候再翻回来），按 Ctrl+End：回到的底和翻之前一样。翻之前就不在屏幕上的最后一句不要求
        它在（帮手一百二十，2026-12-01：派子代理那一步以后子代理报回来叫醒了好几回「收到。」，窗口矮的时候第 k 轮的最后一句早被
        顶出屏幕，原来照它报「不在屏幕上」）；另外逐行比翻之前、之后的正文（输入框上面贴着的四行放提示、弹出的框，不比）。"""
        d = self.d
        d.at_bottom()
        before = d.screen()
        shown = self.last_done is not None and end_line(self.last_done) in before
        notches = self.rng.choice((20, 60, 200, 600))
        for i in range(notches):
            d.send(b"\x1b[<64;40;10M")
            if i % 10 == 9:
                d.pump(0.02)
        d.settle(0.3)
        if self.rng.random() < 0.5:
            for i in range(notches):
                d.send(b"\x1b[<65;40;10M")
                if i % 10 == 9:
                    d.pump(0.02)
        d.at_bottom()
        after = d.screen()
        if shown and end_line(self.last_done) not in after:
            still = "跳转到底部" in after
            d.finding("中", "翻上去再按 Ctrl+End，最后一轮的最后一句不在屏幕上", f"{end_line(self.last_done)}；往上 {notches} 格；屏幕上还写着「跳转到底部」：{still}")
        else:
            a, b = transcript_rows(before), transcript_rows(after)
            diff = [i for i in range(min(len(a), len(b))) if a[i] != b[i]]
            if diff or len(a) != len(b):
                show = "\n".join(f"前 {i:2d}|{a[i][:120]}\n后 {i:2d}|{b[i][:120]}" for i in diff[:4])
                d.finding("中", f"翻上去再按 Ctrl+End，回到的底和翻之前不一样（{len(diff)} 行）", f"往上 {notches} 格\n{show}")

    def op_expand(self):
        d = self.d
        clicked = 0
        for page in range(4):
            lines = d.screen().splitlines()
            rows = [i for i, l in enumerate(lines) if ("Used " in l or "使用了" in l) and " tool" in l or (" · " in l and "thought" in l)]
            for r in rows[:4]:
                d.send(f"\x1b[<0;12;{r + 1}M\x1b[<0;12;{r + 1}m".encode())
                d.pump(0.15)
                clicked += 1
            for _ in range(15):
                d.send(b"\x1b[<64;40;10M")
            d.pump(0.2)
        d.settle()
        d.at_bottom()
        return clicked

    def op_copy(self):
        d = self.d
        if self.last_done is None:
            return
        mark = d.raw_total
        d.type("/copy")
        d.send(b"\r")
        end = time.monotonic() + 10
        got = None
        while time.monotonic() < end:
            d.pump(0.1)
            tail = d.since(mark)
            i = tail.rfind(b"\x1b]52;c;")
            if i >= 0:
                j = tail.find(b"\x07", i)
                if j > 0:
                    got = base64.b64decode(tail[i + 7:j]).decode("utf-8", "replace")
                    break
        if got is None:
            d.finding("低", "/copy 以后 10 秒没写 OSC 52")
        elif end_line(self.last_done) not in got and "做完了" not in got and "收到" not in got:
            d.finding("低", "/copy 复制的不是上一轮的回答", got[-80:])
        d.settle()

    def op_suspend(self):
        d = self.d
        d.type("ab")
        d.wait(lambda s: any("❯ ab" in l for l in s.splitlines()), 10, "打的字")
        d.send(b"\x1a")
        d.pump(0.5)
        try:
            os.kill(d.w.prog, signal.SIGCONT)
        except OSError:
            pass
        d.wait(lambda s: any("❯ ab" in l for l in s.splitlines()), 20, "挂起回来以后整屏重画、字还在")
        d.send(b"\x7f\x7f")
        d.settle()

    def op_redraw(self):
        """缩一列再放回去，逼它整屏重画，和重画前逐行比。"""
        d = self.d
        d.settle(0.5)
        # 前一步（`/copy`）弹的提示框停 2 秒、到点自己收掉：等它收掉再比，不然重画前后比的是框在不在（帮手九十六，2026-11-30：
        # 第 136 步「差 3 行」就是这样；框在时整屏重画画不画它、收掉以后画得对不对，端到端测试 `toast_redraw.rs` 管）。
        end = time.monotonic() + 5
        while "已复制" in d.screen() and time.monotonic() < end:
            d.pump(0.1)
        d.settle(0.5)
        before = stable(d.screen())
        rows, cols = d.rows, d.cols
        d.resize(rows, cols - 1)
        d.settle(0.4)
        d.resize(rows, cols)
        d.settle(0.5)
        after = stable(d.screen())
        diff = [i for i in range(min(len(before), len(after))) if before[i] != after[i]]
        if diff:
            show = "\n".join(f"前 {i:2d}|{before[i][:120]}\n后 {i:2d}|{after[i][:120]}" for i in diff[:4])
            d.finding("中", f"一步一步画出来的和整屏重画的不一样（{len(diff)} 行）", show)

    # 下面三步只在 `--ops` 里点名时做，不在混合剧本的权重里（[`TALK_OPS`]、[`UI_OPS`] 不变，同一个种子走出的还是原来那一串）。
    # 2026-12-01 帮手一百一十九照帮手一百一十四的原型加的：排函数录「翻和会话」「打字和编辑」两段走法用（`tools/walks.py`）。
    def op_pgkeys(self):
        """PageUp 翻六页、Ctrl+Home 跳到顶，PageDown 翻六页、Ctrl+End 回到底。"""
        d = self.d
        for _ in range(6):
            d.send(b"\x1b[5~")
            d.pump(0.3)
        d.send(b"\x1b[1;5H")
        d.pump(0.5)
        for _ in range(6):
            d.send(b"\x1b[6~")
            d.pump(0.3)
        d.send(b"\x1b[1;5F")
        d.pump(0.5)
        d.settle()
        d.at_bottom()

    def op_preset(self):
        """`/preset` 开框、上下挪一格、Esc 关上（关不上的再按几次 Esc，等输入框回来）。"""
        d = self.d
        d.type("/preset")
        d.send(b"\r")
        d.pump(1.5)
        d.send(b"\x1b[B")
        d.pump(0.3)
        d.send(b"\x1b[A")
        d.pump(0.3)
        d.send(b"\x1b")
        d.pump(0.8)
        for _ in range(3):
            if d.input_box_line() is not None:
                break
            d.send(b"\x1b")
            d.pump(0.5)
        d.wait(lambda s: d.input_box_line(s) is not None, 20, "关了 /preset 回会话")
        d.settle()

    def op_history(self):
        """输入框里 ↑↑↓↓ 翻输入历史（翻回来是空的输入框）。"""
        d = self.d
        for key in (b"\x1b[A", b"\x1b[A", b"\x1b[B", b"\x1b[B"):
            d.send(key)
            d.pump(0.4)
        d.settle()


# 每一种的权重（说话的、不说话的）。
TALK_OPS = {"round": 60, "agents": 4, "bgdone": 3, "bgkill": 2, "watch": 2, "mcp": 3, "ask": 2, "askimg": 2, "image": 2,
            "big": 2, "readbig": 3, "longans": 1, "paste": 2, "pasteimg": 2, "editor": 2, "interrupt": 2, "sessions": 2}
UI_OPS = {"model": 2, "compact": 1, "undo": 3, "files": 2, "config": 2, "resize": 3, "scroll": 4, "expand": 3, "copy": 2,
          "suspend": 2, "redraw": 3}
UI_PER_TALK = 0.45


def plan_ops(seed, turns, skip):
    rng = random.Random(seed)
    talk = [(k, w) for k, w in TALK_OPS.items() if k not in skip]
    ui = [(k, w) for k, w in UI_OPS.items() if k not in skip]
    out = []
    n = 0
    while n < turns:
        if rng.random() < UI_PER_TALK / (1 + UI_PER_TALK):
            out.append(rng.choices([k for k, _ in ui], [w for _, w in ui])[0])
        else:
            out.append(rng.choices([k for k, _ in talk], [w for _, w in talk])[0])
            n += 1
    return out


def death(d, env):
    """程序没了：退出状态、数据目录里的崩溃记录、屏幕最后几行、输出最后一截。"""
    st = None
    try:
        pid, raw = os.waitpid(d.w.pid, os.WNOHANG)
        if pid:
            st = f"退出码 {os.waitstatus_to_exitcode(raw)}"
    except ChildProcessError:
        st = "已收尸"
    crash = []
    for top, _dirs, names in os.walk(env["LITEMIYU_HOME"]):
        for name in names:
            if "crash" in name:
                with open(os.path.join(top, name), errors="replace") as f:
                    crash.append(f"{name}: {f.read()[-1500:]}")
    tail = d.raw_tail[-600:].decode("utf-8", "replace")
    return json.dumps({"status": st, "crash": crash, "raw_tail": tail}, ensure_ascii=False)


def anon(pid):
    try:
        return rollup(pid).get("Anonymous")
    except OSError:
        return None


def run(binary, args, place):
    rng = random.Random(args.seed)
    work, files, logs = scene.project(place, args.seed)
    paths = {"logs": logs, "big": os.path.join(work, "big3m.txt"), "image": os.path.join(work, "shot.png")}
    big_text(paths["big"], 3, args.seed)
    png(paths["image"], 300, args.seed)
    clip = os.path.join(place, "clip.png")
    png(clip, 120, args.seed + 1)
    policy = Policy(args.seed, work, files, paths)
    if args.dump:
        os.makedirs(args.dump, exist_ok=True)
        policy.dump = args.dump
    server = Server(place, policy)
    extra = (f'\n[providers.deepseek.models."{SMALL}"]\nwindow = {SMALL_WINDOW}\n'
             '\n[tui]\nkeys = "arrows"\n')
    env = scene.sandbox(place, server.url, server.trusted, extra=extra)
    fake_model.add_mcp(env["LITEMIYU_HOME"])
    fb = fakes(place, clip)
    env["PATH"] = fb + ":" + os.environ.get("PATH", "/usr/bin:/bin")
    env["WAYLAND_DISPLAY"] = "wayland-long-test"
    env["LANG"] = "zh_CN.UTF-8"  # 剧本认的是中文界面的字：语言钉死，不靠机器
    env["LC_ALL"] = "zh_CN.UTF-8"
    env["VISUAL"] = os.path.join(fb, "fake-editor")
    env["EDITOR"] = env["VISUAL"]
    d = Driver(binary, place, policy, server, env, work, None)
    env["_FAKEBIN"] = fb
    d.env = env
    release = os.path.realpath(binary).startswith("/usr/")
    s = Script(d, rng, args, release)
    s.main_k = None
    ops = args.ops.split(",") if args.ops else plan_ops(args.seed, args.turns, s.disabled)
    if args.until:
        ops = ops[: args.until]
    prog = d.w.ready()
    t_start = time.monotonic()
    d.settle()
    sampler = Sampler(prog)
    sampler.start()
    rows = []
    per_op = {}
    events = []
    talks = 0
    failed_ops = {}
    data_root = env["LITEMIYU_HOME"]

    def record(tag):
        snap = snapshot(prog, data_root)
        snap.update(step=d.step, talks=talks, tag=tag, t=round(time.monotonic() - t_start, 1), requests=policy.started,
                    summaries=policy.summaries, peak_2ms_kb=sampler.peak[0], largest_request_kb=max((r["size"] for r in server.records), default=0) // 1024)
        rows.append(snap)
        print(f"[{tag}] 第 {d.step} 步 / {talks} 轮 t={snap['t']}s RSS {snap['rss_kb']} PSS {snap['pss_kb']} 匿名 {snap['anon_kb']} HWM {snap['hwm_kb']} "
              f"2ms峰 {sampler.peak[0]}({sampler.peak[1]}) 线程 {snap['threads']} fd {snap['fds']} 子进程 {snap['children']}(僵尸 {snap['zombies']}) "
              f"数据 {snap['data_kb']} kB CPU {snap['cpu_ms']} ms 写盘 {snap['write_bytes_kb']} kB 请求 {policy.started} 压缩 {policy.summaries}",
              file=sys.stderr, flush=True)

    # 第一轮：给主会话起个名字，切会话时好认。
    d.step = 0
    d.label = "开头"
    sampler.label = "开头"
    try:
        s.talk("round")
    except Died as e:
        d.finding("高", "程序退出了", f"{e}；{death(d, env)}")
        d.w.close()
        server.close()
        return {"binary": {"path": os.path.realpath(binary), "bytes": os.path.getsize(binary)}, "crashed": f"第 1 轮：{e}",
                "findings": d.findings, "rows": rows, "events": [], "per_op": {}, "peak_2ms": {"kb": sampler.peak[0], "at": sampler.peak[1], "samples": sampler.samples, "per_label_top": []},
                "requests": policy.started, "summaries": policy.summaries, "failed_ops": {}, "typing_ms": [], "interrupt_ms": [], "compacts": [], "idle": None, "captures": d.captures, "seed": args.seed, "turns": args.turns, "ops": ops, "wakes": policy.wakes}
    talks += 1
    s.main_k = s.last_done
    d.type(f"/rename {s.main_name}")
    d.send(b"\r")
    d.settle()
    record("开头")
    crashed = None
    for i, op in enumerate(ops, 1):
        d.step = i
        d.label = op
        sampler.label = f"{i}:{op}"
        if op in failed_ops and failed_ops[op] >= 3:
            continue
        a0 = anon(prog)
        t0 = time.monotonic()
        ok = True
        try:
            getattr(s, "op_" + op)()
            if op in TALK_OPS and op != "sessions":
                s.main_k = s.last_done
            if op not in ("files", "config"):
                d.probe_input(f"（{op} 以后）")
        except Died as e:
            crashed = f"第 {i} 步 {op}：{e}"
            d.finding("高", "程序退出了", f"{e}；{death(d, env)}")
            break
        except Stuck as e:
            ok = False
            failed_ops[op] = failed_ops.get(op, 0) + 1
            d.finding("中" if not s.is_release else "对照", "卡住或者没画出来", str(e))
            try:
                d.recover()
                d.idle(60)
            except (Stuck, Died) as e2:
                d.finding("高", "出错以后回不到能打字的样子", str(e2))
                if not d.alive():
                    crashed = f"第 {i} 步 {op}：恢复时退出"
                    break
        took = time.monotonic() - t0
        a1 = anon(prog)
        if op in TALK_OPS:
            talks += 1
        events.append({"step": i, "op": op, "ok": ok, "secs": round(took, 2), "anon_before": a0, "anon_after": a1, "talks": talks})
        st = per_op.setdefault(op, {"n": 0, "secs": 0.0, "grow_kb": 0, "max_grow_kb": 0})
        st["n"] += 1
        st["secs"] += took
        if a0 is not None and a1 is not None:
            st["grow_kb"] += a1 - a0
            st["max_grow_kb"] = max(st["max_grow_kb"], a1 - a0)
        if op in TALK_OPS and talks % args.every == 0:
            d.idle()
            time.sleep(args.settle)
            d.pump(0.1)
            record(f"{talks} 轮")
    if crashed is None:
        d.label = "最后闲下来"
        sampler.label = "最后闲下来"
        d.idle()
        time.sleep(3)
        record("最后")
    sampler.stop = True
    idle = None
    if crashed is None and args.strace:
        idle = strace_idle(prog, args.strace, place)
    # 十步以后还剩多少：每一步的涨幅，和十步以后的匿名比
    for j, e in enumerate(events):
        later = events[j + 10]["anon_after"] if j + 10 < len(events) else None
        e["anon_10_later"] = later
    result = {
        "binary": {"path": os.path.realpath(binary), "bytes": os.path.getsize(binary)},
        "seed": args.seed, "turns": args.turns, "ops": ops, "rows": rows, "events": events, "per_op": per_op,
        "peak_2ms": {"kb": sampler.peak[0], "at": sampler.peak[1], "samples": sampler.samples, "per_label_top": sorted(sampler.per_label.items(), key=lambda x: -x[1])[:15]},
        "findings": d.findings, "captures": d.captures, "crashed": crashed, "idle": idle, "failed_ops": failed_ops,
        "typing_ms": sorted(round(x * 1000, 1) for x in d.typing),
        "interrupt_ms": [round(x * 1000) for x in s.interrupts],
        "compacts": s.compacts,
        "requests": policy.started, "summaries": policy.summaries, "wakes": policy.wakes,
    }
    d.w.close()
    server.close()
    return result


def switches(pid):
    """{线程号: (名字, 自愿切换次数)}。"""
    out = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/status") as f:
                st = f.read()
        except OSError:
            continue
        name = next(l.split("\t", 1)[1] for l in st.splitlines() if l.startswith("Name:"))
        vol = int(next(l.split()[1] for l in st.splitlines() if l.startswith("voluntary_ctxt_switches")))
        out[int(tid)] = (name, vol)
    return out


def strace_idle(pid, seconds, place):
    """闲着的时候 `strace -f` 采 `seconds` 秒：每条线程醒了几次、做了哪些系统调用。"""
    out = os.path.join(place, "idle.strace")
    before = switches(pid)
    try:
        done = subprocess.run(["timeout", "-s", "INT", str(seconds), "strace", "-f", "-tt", "-qq", "-o", out, "-p", str(pid)],
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=seconds + 30)
        err = done.stderr.decode("utf-8", "replace")[-400:]
    except (OSError, subprocess.TimeoutExpired) as e:
        err = repr(e)
    after = switches(pid)
    # 不靠 ptrace 的那一份：这 `seconds` 秒里每条线程自愿让出 CPU 几次（醒过来一次、再睡下就是一次）。
    woke = {f"{after[t][0]}({t})": after[t][1] - before.get(t, (None, after[t][1]))[1] for t in after}
    names = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/comm") as f:
                names[int(tid)] = f.read().strip()
        except OSError:
            pass
    per = {}
    calls = {}
    lines = []
    try:
        with open(out) as f:
            for line in f:
                parts = line.split(None, 2)
                if len(parts) < 3 or not parts[0].isdigit():
                    continue
                tid = int(parts[0])
                name = re.match(r"[a-z_0-9<]+", parts[2])
                call = name.group(0) if name else "?"
                if call.startswith("<"):
                    continue  # resumed
                per.setdefault(tid, 0)
                per[tid] += 1
                calls.setdefault(f"{names.get(tid, tid)}:{call}", 0)
                calls[f"{names.get(tid, tid)}:{call}"] += 1
                if len(lines) < 400:
                    lines.append(line.rstrip()[:200])
    except OSError:
        pass
    return {"seconds": seconds, "strace_stderr": err, "voluntary_switches": woke, "per_thread": {f"{names.get(t, '?')}({t})": n for t, n in per.items()}, "calls": calls, "first_lines": lines}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("binary")
    p.add_argument("--turns", type=int, default=300)
    p.add_argument("--every", type=int, default=10)
    p.add_argument("--settle", type=float, default=2.0)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--until", type=int, help="只走到第几步（重放）")
    p.add_argument("--ops", help="只按给的次序做这几步，逗号分开")
    p.add_argument("--skip", default="", help="不做的几种，逗号分开（发行版没有的功能）")
    p.add_argument("--strace", type=int, default=60)
    p.add_argument("--json")
    p.add_argument("--keep", action="store_true")
    p.add_argument("--dump", help="每个请求体原样存进这个目录")
    p.add_argument("--root", default=os.path.expanduser("~/.cache/litemiyu-try/runs"))
    args = p.parse_args()
    os.makedirs(args.root, exist_ok=True)
    place = tempfile.mkdtemp(prefix="lm2-long-", dir=args.root)
    try:
        result = run(os.path.abspath(args.binary), args, place)
    finally:
        if args.keep:
            print(f"留着：{place}", file=sys.stderr)
        else:
            shutil.rmtree(place, ignore_errors=True)
    if args.json:
        with open(args.json, "w") as f:
            json.dump(result, f, ensure_ascii=False, indent=1)
    print(json.dumps({k: result[k] for k in ("crashed", "peak_2ms", "failed_ops", "requests", "summaries")}, ensure_ascii=False)[:2000], file=sys.stderr)
    print(f"毛病 {len(result['findings'])} 条", file=sys.stderr)


if __name__ == "__main__":
    main()
