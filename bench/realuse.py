#!/usr/bin/env python3
"""拟真剧本：照真实用法跑一段长对话，每隔几轮闲下来量一次内存（线-主干 阶段 0a，红线 7 的尺子）。

旧的量尺只量「新窗口说一句你好」，量不到项目主人那个开了六个半小时的窗口。这一份尽量像真用：

- 连 HTTPS 的假服务器（`fake_model.certificates` 现造的 CA），缓存里有模型目录（`catalog.py` 造的那一份，6.7 MB），
  供应商是目录里认得的那一家（底栏查得到窗口和价格）。
- 每一轮你说一段话（几十到几百字）；模型先想（`reasoning_content`），再调 1～4 回工具，每回 1～3 个并排的调用，
  最后写一段带标题、列表、代码块、表格的回答。回答和思考都一小段一小段地流式送（分块传输，每块一个 SSE 事件）。
- 工具是真跑的：工作目录是临时目录里造的一个小项目（几十个源文件，几 kB 到几十 kB），`view` 读文件、`shell` 跑
  `grep`/`ls`/`wc`/`sed`、在 `shell` 里经 `litemiyu tool apply_patch` 改掉文件里的一行、在 `shell` 里用 `cat > 文件 <<'EOF'` 写新文件
  （2026-12-14 CT-3d：原来是原生的 `read`、`edit`、`write`，CT-3 删了；随机数照原来的次序取，剧本的别处不变）。
- 用量照请求体的字节数除以 4 报（`--token-scale` 可以放大，用来让压缩早一点发生）。压缩的摘要请求回一段摘要。

程序照给的路径原地起（项目主人 2026-11-24 定：真用的人不会把程序放进 tmpfs；发行版就量 `/usr/bin/litemiyu`）。
原地起时代码页和别的开着的窗口共用，所以每一类记 RSS，PSS 只记合计。`--tmpfs` 照 litemiyu 旧量尺的做法拷进 /tmp 再起，
只为对照：整个文件都在页缓存里，缺页时周围一起映进来，代码那一类会多出一两 MB。
160×45 的伪终端；数据目录、家目录、工作目录都在临时目录里（默认建在硬盘上的 `~/.cache/litemiyu-try/runs/` 下，日志真的落盘），
不碰真的家目录、不连外网。进程套 `systemd-run --user --scope`，不许换出（MemorySwapMax=0）。

每个量点：闲 `--settle` 秒，读 `/proc/<pid>/smaps`，印 RSS、PSS 和几类的 RSS（代码、只读和数据、堆、别的匿名、栈），连同
请求体最大多大、压缩了几次。

`--heaptrack <输出前缀>`：在 heaptrack 底下跑（程序要是动态链接 glibc 的、带符号的那一份），跑完最后一个量点以后杀掉
程序，交给 heaptrack 收尾；这时还没放掉的就是那一刻活着的堆，`heaptrack_print` 照「leaked」那一栏看。

用法：realuse.py <程序> [--tmpfs] [--turns 80] [--every 10] [--settle 2] [--seed 1] [--token-scale 1] [--heaptrack 前缀] [--json 文件]
"""

import argparse
import http.server
import json
import os
import random
import re
import shutil
import signal
import ssl
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import catalog as fake_catalog  # noqa: E402
import fake_model  # noqa: E402
import measure  # noqa: E402
import pty_run  # noqa: E402

SUMMARY = b"You summarize a conversation"
# 一轮的开头写「第 N 轮：」（压缩以后这一句可能只剩在摘要里）。
ROUND = re.compile(r"第(\d+)轮：")
WORDS = (
    "session buffer render timeline provider request stream decode token cursor viewport history compact "
    "config model tool result output error retry parse field value index offset window layout theme style "
    "input editor paste block image file path line column width height frame thread channel lock state"
).split()
CJK = "的一是在不了有和人这中大为上个国我以要他时来用们生到作地于出就分对成会可主发年动同工也能下过子说产种面而方后多定行学法所民得经十三之进着等部度家电力里如水化高自二理起小物现实加量都两体制机当使点从业本去把性好应开它合还因由其些然前外天政四日那社义事平形相全表间样与关各重新线内数正心反你明看原又么利比或但质气第向道命此变条只没结解问意建月公无系军很情者最立代想已通并提直题党程展五果料象员革位入常文总次品式活设及管特件长求老头基资边流路级少图山统接知较将组见计别她手角期根论运农指几九区强放决西被干做必战先回则任取据处队南给色光门即保治北造百规热领七海口东导器压志世金增争济阶油思术极交受联什认六共权收证改清己美再采转更单风切打白教速花带安场身车例真务具万每目至达走积示议声报斗完类八离华名确才科张信马节话米整空元况今集温传土许步群广石记需段研界拉林律叫且究观越织装影算低持音众书布复容儿须际商非验连断深难近矿千周委素技备半办青省列习响约支般史感劳便团往酸历市克何除消构府称太准精值号率族维划选标写存候毛亲快效斯院查江型眼王按格养易置派层片始却专状育厂京识适属圆包火住调满县局照参红细引听该铁价严"


def words(rng, n):
    return " ".join(rng.choice(WORDS) for _ in range(n))


def chinese(rng, n):
    """n 个字的一段中文（照常用字随手拼，带标点）。"""
    out = []
    for i in range(n):
        out.append(rng.choice(CJK))
        if i % rng.randint(8, 20) == 0 and i:
            out.append("，" if rng.random() < 0.7 else "。")
    return "".join(out) + "。"


# ---------------------------------------------------------------- 工作目录：造一个小项目


def make_project(root, rng):
    """造一个小项目：src 下几十个 .rs、docs 下几份 .md、一个 README。每个源文件里有若干行 `// marker <名>-<k>`，
    `edit` 照它改（每一行只改一次，改完换成 `// changed`）。交回相对路径的清单。"""
    files = []
    for d in ("src", "src/net", "src/ui", "src/store", "docs", "tests"):
        os.makedirs(os.path.join(root, d), exist_ok=True)
    for i in range(48):
        sub = rng.choice(("src", "src/net", "src/ui", "src/store", "tests"))
        name = f"{sub}/{rng.choice(WORDS)}_{i}.rs"
        lines = []
        for k in range(rng.randint(40, 900)):
            if k % 37 == 5:
                lines.append(f"// marker {i}-{k}")
            elif k % 11 == 0:
                lines.append(f"pub fn {rng.choice(WORDS)}_{k}(input: &str) -> Result<usize, Error> {{")
            elif k % 11 == 10:
                lines.append("}")
            else:
                lines.append("    " + f"let {rng.choice(WORDS)} = {rng.choice(WORDS)}.{rng.choice(WORDS)}({rng.randint(0, 999)}); // {words(rng, rng.randint(0, 8))}")
        with open(os.path.join(root, name), "w") as f:
            f.write("\n".join(lines) + "\n")
        files.append(name)
    for i in range(6):
        name = f"docs/{rng.choice(WORDS)}-{i}.md"
        with open(os.path.join(root, name), "w") as f:
            f.write(f"# {words(rng, 3)}\n\n" + "\n\n".join(chinese(rng, rng.randint(80, 400)) for _ in range(rng.randint(5, 30))) + "\n")
        files.append(name)
    with open(os.path.join(root, "README.md"), "w") as f:
        f.write("# demo\n\n" + chinese(rng, 600) + "\n")
    files.append("README.md")
    return files


# ---------------------------------------------------------------- 假模型：每一轮的剧本


class Plan:
    """第 n 轮的剧本：几回工具调用、每回调什么，最后的回答。照 (seed, n) 定，同一轮每次一样。"""

    def __init__(self, seed, n, project, files):
        rng = random.Random(seed * 100003 + n)
        self.n = n
        self.rounds = []
        for r in range(rng.choice((1, 1, 2, 2, 3, 4))):
            calls = []
            for c in range(rng.choice((1, 1, 1, 2, 3))):
                calls.append(self.call(rng, project, files, f"call_{n}_{r}_{c}"))
            note = chinese(rng, rng.randint(0, 60)) if rng.random() < 0.6 else ""
            self.rounds.append((chinese(rng, rng.randint(40, 400)), note, calls))
        self.thinking = chinese(rng, rng.randint(100, 900))
        self.answer = answer(rng, n)

    @staticmethod
    def call(rng, project, files, cid):
        kind = rng.choices(("read", "shell", "edit", "write"), (45, 30, 15, 10))[0]
        path = rng.choice(files)
        if kind == "read":
            args = {"file_path": os.path.join(project, path)}
            if rng.random() < 0.3:
                args.update(offset=rng.randint(1, 200), limit=rng.choice((50, 100, 200)))
        elif kind == "shell":
            cmd = rng.choice(
                (
                    f"grep -rn {rng.choice(WORDS)} src | head -n {rng.choice((20, 80, 200))}",
                    "ls -la src src/net src/ui src/store",
                    "wc -l src/*.rs src/*/*.rs",
                    f"sed -n '1,{rng.choice((60, 150, 300))}p' {path}",
                    f"grep -c fn {path}",
                    "find . -name '*.rs' | sort",
                )
            )
            args = {"command": cmd, "description": words(rng, 4)}
        elif kind == "edit":
            target = os.path.join(project, rng.choice([f for f in files if f.endswith(".rs")]))
            with open(target) as f:
                marks = [line for line in f.read().splitlines() if line.startswith("// marker ")]
            if not marks:
                return Plan.call(rng, project, files, cid)
            old = rng.choice(marks)
            new = old.replace("// marker", "// changed") + " " + words(rng, rng.randint(2, 12))
            patch = f"*** Begin Patch\n*** Update File: {target}\n@@\n-{old}\n+{new}\n*** End Patch"
            args = {"command": f"\"$LITEMIYU_BIN\" tool apply_patch <<'PATCH'\n{patch}\nPATCH", "description": "改一行"}
        else:
            name = f"src/new_{cid}.rs"
            body = "\n".join(f"// {words(rng, rng.randint(3, 14))}" for _ in range(rng.randint(20, 160)))
            args = {"command": f"cat > {os.path.join(project, name)} <<'EOF'\n{body}\nEOF", "description": "写新文件"}
        name = {"read": "view", "edit": "shell", "write": "shell"}.get(kind, kind)
        return {"id": cid, "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}


def answer(rng, n):
    """最后的回答：标题、几段话、列表、代码块、表格，末尾一句认得出的「第 n 轮做完了。」。"""
    parts = [f"## {chinese(rng, rng.randint(4, 10))[:-1]}", chinese(rng, rng.randint(60, 300))]
    for _ in range(rng.randint(1, 3)):
        kind = rng.random()
        if kind < 0.35:
            parts.append("\n".join(f"- **{rng.choice(WORDS)}**：{chinese(rng, rng.randint(10, 60))}" for _ in range(rng.randint(2, 6))))
        elif kind < 0.65:
            code = "\n".join(f"    let {rng.choice(WORDS)} = {rng.choice(WORDS)}({rng.randint(0, 99)});" for _ in range(rng.randint(3, 25)))
            parts.append(f"```rust\nfn {rng.choice(WORDS)}() {{\n{code}\n}}\n```")
        elif kind < 0.85:
            rows = "\n".join(f"| {rng.choice(WORDS)} | {rng.randint(1, 9999)} | {chinese(rng, rng.randint(4, 20))} |" for _ in range(rng.randint(2, 8)))
            parts.append(f"| 名字 | 数 | 说明 |\n|---|---:|---|\n{rows}")
        else:
            parts.append(chinese(rng, rng.randint(80, 400)))
    parts.append(f"第 {n} 轮做完了。")
    return "\n\n".join(parts)


def pieces(text, rng):
    """切成一小段一小段（4～14 个字符），像模型一个个 token 地送。"""
    out, i = [], 0
    while i < len(text):
        step = rng.randint(4, 14)
        out.append(text[i : i + step])
        i += step
    return out


class Model(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    seed = 1
    project = ""
    files = []
    token_scale = 1.0
    largest = 0
    summaries = 0
    requests = 0
    finished = set()
    dump = None
    lock = threading.Lock()

    def do_POST(self):  # noqa: N802
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        cls = type(self)
        with cls.lock:
            cls.largest = max(cls.largest, len(body))
            cls.requests += 1
        if cls.dump:
            with open(os.path.join(cls.dump, f"request-{cls.requests:04d}.json"), "wb") as f:
                f.write(body)
        rng = random.Random(len(body))
        events = []
        if SUMMARY in body:
            with cls.lock:
                cls.summaries += 1
            # 摘要里带上压掉的那一截最后说到第几轮（压缩可能把这一轮开头那句也压掉，之后照摘要认是第几轮）。
            rounds = ROUND.findall(body.decode("utf-8", "replace"))
            said = f"第{rounds[-1]}轮：" if rounds else ""
            events = [{"content": p} for p in pieces("摘要：" + said + chinese(rng, 1500), rng)]
            finish = "stop"
        else:
            messages = json.loads(body).get("messages", [])
            last_user = max((i for i, m in enumerate(messages) if m.get("role") == "user"), default=0)
            text = json.dumps(messages[last_user].get("content"), ensure_ascii=False) if messages else ""
            found = ROUND.findall(text)
            n = int(found[-1]) if found else 0
            plan = Plan(cls.seed, n, cls.project, cls.files)
            step = sum(1 for m in messages[last_user + 1 :] if m.get("role") == "assistant")
            if step < len(plan.rounds):
                thinking, note, calls = plan.rounds[step]
                events = [{"reasoning_content": p} for p in pieces(thinking, rng)]
                events += [{"content": p} for p in pieces(note, rng)]
                for i, call in enumerate(calls):
                    args = call["function"]["arguments"]
                    head = {"index": i, "id": call["id"], "type": "function", "function": {"name": call["function"]["name"], "arguments": ""}}
                    events.append({"tool_calls": [head]})
                    for p in pieces(args, rng):
                        events.append({"tool_calls": [{"index": i, "function": {"arguments": p}}]})
                finish = "tool_calls"
            else:
                events = [{"reasoning_content": p} for p in pieces(plan.thinking, rng)]
                events += [{"content": p} for p in pieces(plan.answer, rng)]
                finish = "stop"
        prompt = int(len(body) / 4 * cls.token_scale)
        usage = {"prompt_tokens": prompt, "completion_tokens": 300, "total_tokens": prompt + 300, "prompt_cache_hit_tokens": prompt * 9 // 10}
        stream = [{"choices": [{"index": 0, "delta": d, "finish_reason": None}]} for d in events]
        stream.append({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}], "usage": usage})
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        lines = [f"data: {json.dumps(e, ensure_ascii=False)}\n\n".encode() for e in stream] + [b"data: [DONE]\n\n"]
        for i, data in enumerate(lines):
            self.wfile.write(f"{len(data):x}\r\n".encode() + data + b"\r\n")
            if i % 16 == 15:
                self.wfile.flush()
                time.sleep(0.001)
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()
        if finish == "stop" and SUMMARY not in body:
            with cls.lock:
                cls.finished.add(n)

    def log_message(self, *_args):
        """不往终端打每个请求。"""


def serve_tls(certs):
    cert, key, trusted = fake_model.certificates(certs)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    context.set_alpn_protocols(["http/1.1"])
    server = http.server.ThreadingHTTPServer((fake_model.REMOTE, 0), Model)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f"https://{fake_model.REMOTE}:{server.server_address[1]}/v1", trusted


# ---------------------------------------------------------------- 跑

# 程序套的那一层：禁换出（量内存的单元都这样）。`tools/selfcheck.py` 在没有用户的 systemd 会话的机器上（CI）换成空的、直接起。
HOST = ["systemd-run", "--user", "--scope", "-q", "-p", "MemorySwapMax=0"]


def memory(pid, binary):
    """读 smaps，照 `measure.memory` 的分法分几类，每一类记 RSS（btop 看的是它；原地起时代码页和别的窗口共用，PSS 只算一半），
    合计另记 PSS。单位 kB。"""
    exe = os.path.realpath(binary)
    rss = {"code": 0, "rodata": 0, "libs": 0, "heap": 0, "anon": 0, "stack": 0}
    pss = 0
    lazy = 0
    kind = None
    with open(f"/proc/{pid}/smaps") as smaps:
        for line in smaps:
            fields = line.split()
            if "-" in fields[0] and ":" not in fields[0] and len(fields) >= 5:
                perms = fields[1]
                name = fields[5] if len(fields) > 5 else ""
                if name == exe:
                    kind = "code" if "x" in perms else "rodata"
                elif name == "[heap]":
                    kind = "heap"
                elif name.startswith("[stack"):
                    kind = "stack"
                elif name.startswith("/") or name.startswith("[v"):
                    kind = "libs"
                else:
                    kind = "anon"
            elif fields[0] == "Rss:":
                rss[kind] += int(fields[1])
            elif fields[0] == "Pss:":
                pss += int(fields[1])
            elif fields[0] == "LazyFree:":
                lazy += int(fields[1])
    # LazyFree：分配器用 MADV_FREE 还掉、系统还没收走的页，照旧算在 RSS 里。VmHWM：起来以后 RSS 最高到过多少。
    with open(f"/proc/{pid}/status") as status:
        hwm = next(int(line.split()[1]) for line in status if line.startswith("VmHWM:"))
    # CPU：起来以后用户态加内核态一共花了多少毫秒（/proc/<pid>/stat 第 14、15 格，单位是时钟滴答）。
    with open(f"/proc/{pid}/stat") as stat:
        fields = stat.read().rsplit(")", 1)[1].split()
    cpu_ms = (int(fields[11]) + int(fields[12])) * 1000 // os.sysconf("SC_CLK_TCK")
    # 读写：rchar/wchar 是经 read/write 一类调用读写的字节（不管来自页缓存还是磁盘），read_bytes/write_bytes 是真落到块设备上的。
    io = {}
    with open(f"/proc/{pid}/io") as f:
        for line in f:
            k, v = line.split(":")
            io[k] = int(v) // 1024
    return {"hwm_kb": hwm, "cpu_ms": cpu_ms, "io_kb": io, "rss_kb": sum(rss.values()), "pss_kb": pss, "lazyfree_kb": lazy, "parts_kb": rss, "threads": len(os.listdir(f"/proc/{pid}/task"))}


def dump_maps(pid, path):
    """最后一个量点：每一块匿名映射的 RSS，认出哪几块是哪条线程的栈（照 `/proc/<pid>/task/<tid>/syscall` 里的栈指针）。"""
    stacks = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            with open(f"/proc/{pid}/task/{tid}/comm") as f:
                name = f.read().strip()
            with open(f"/proc/{pid}/task/{tid}/syscall") as f:
                parts = f.read().split()
            stacks[int(parts[-2], 16)] = f"{name}（{tid}）"
        except (OSError, ValueError, IndexError):
            continue
    rows, cur = [], None
    with open(f"/proc/{pid}/smaps") as f:
        for line in f:
            fields = line.split()
            if "-" in fields[0] and ":" not in fields[0]:
                lo, hi = (int(x, 16) for x in fields[0].split("-"))
                name = fields[5] if len(fields) > 5 else ""
                cur = [lo, hi, name, 0]
                rows.append(cur)
            elif fields[0] == "Rss:":
                cur[3] = int(fields[1])
    with open(path, "w") as out:
        total = 0
        for lo, hi, name, rss in rows:
            if name.startswith("/") or name.startswith("[v") or rss == 0:
                continue
            who = next((t for sp, t in stacks.items() if lo <= sp < hi), "")
            total += rss
            out.write(f"{rss:7d} kB  映射 {(hi - lo) // 1024:7d} kB  {name or '匿名'}  {who}\n")
        out.write(f"合计 {total} kB，线程 {len(stacks)} 条：{sorted(stacks.values())}\n")


def target_pid(root_pid, name):
    """`root_pid` 自己或者它底下第一个名字是 `name` 的进程（套了 systemd-run、heaptrack 时程序在底下）。"""
    todo = [root_pid]
    while todo:
        pid = todo.pop(0)
        try:
            with open(f"/proc/{pid}/comm") as f:
                if f.read().strip() == name:
                    return pid
            with open(f"/proc/{pid}/task/{pid}/children") as f:
                todo += [int(x) for x in f.read().split()]
        except FileNotFoundError:
            continue
    return None


def say(fd, text, n, timeout=300.0, quiet=0.5):
    """敲一段话、回车，等第 `n` 轮最后那段回答从假服务器送完（不从屏幕上认字：程序慢的时候一句话分几帧画，中间夹着
    控制码），再等屏幕静下来 `quiet` 秒（没有新的输出）。交回最后一截输出。"""
    os.write(fd, text.encode())
    pty_run.pump(fd, 0.2)
    os.write(fd, b"\r")
    end = time.monotonic() + timeout
    out = b""
    while True:
        with Model.lock:
            done = n in Model.finished
        chunk = pty_run.pump(fd, quiet if done else 0.1)
        out = (out + chunk)[-65536:]
        if done and not chunk:
            return out
        if time.monotonic() > end:
            raise SystemExit(f"第 {n} 轮等了 {timeout:.0f} 秒没完：最后一截输出 {out[-600:]!r}")


def run(binary, args, place):
    rng = random.Random(args.seed)
    project = os.path.join(place, "work")
    os.makedirs(project)
    Model.seed, Model.project, Model.files = args.seed, project, make_project(project, rng)
    Model.token_scale = args.token_scale
    if args.dump:
        os.makedirs(args.dump, exist_ok=True)
        Model.dump = args.dump
    server, url, trusted = serve_tls(os.path.join(place, "certs"))
    env = fake_model.home(os.path.join(place, "data"), url, trusted, fake_model.generated())
    argv = [binary]
    host = HOST
    counted = os.path.join(place, "perf.csv")
    if args.heaptrack:
        argv = ["heaptrack", "-o", os.path.abspath(args.heaptrack), binary]
    elif args.count:
        # 数执行了多少条指令（不随 CPU 的频率变；毫秒数在 powersave 下能差一倍）。连同跑工具起的子进程一起数。
        argv = ["perf", "stat", "-x,", "-o", counted, "-e", "instructions:u,instructions:k", "--", binary]
    pid, fd = pty_run.spawn(argv, env, host=host, cwd=project)
    rows = []
    try:
        out = pty_run.pump(fd, 3.0 if args.heaptrack else 1.0)
        if measure.PROMPT not in out:
            raise SystemExit(f"没画出输入框：{out[-400:]!r}")
        prog = target_pid(pid, "litemiyu")
        for n in range(1, args.turns + 1):
            line = f"第{n}轮：" + chinese(random.Random(args.seed * 7 + n), random.Random(n).randint(20, 200))
            say(fd, line, n)
            if n % args.every == 0 or n == args.turns or n == 1:
                pty_run.pump(fd, args.settle)
                m = memory(prog, binary)
                p = m["parts_kb"]
                row = {
                    "turn": n,
                    "rss_kb": m["rss_kb"],
                    "pss_kb": m["pss_kb"],
                    "code_kb": p["code"],
                    "rodata_kb": p["rodata"],
                    "heap_kb": p["heap"],
                    "anon_kb": p["anon"],
                    "stack_kb": p["stack"],
                    "libs_kb": p["libs"],
                    "threads": m["threads"],
                    "lazyfree_kb": m["lazyfree_kb"],
                    "hwm_kb": m["hwm_kb"],
                    "cpu_ms": m["cpu_ms"],
                    "read_kb": m["io_kb"]["rchar"],
                    "written_kb": m["io_kb"]["wchar"],
                    "disk_read_kb": m["io_kb"]["read_bytes"],
                    "disk_written_kb": m["io_kb"]["write_bytes"],
                    "largest_request_kb": Model.largest // 1024,
                    "requests": Model.requests,
                    "summaries": Model.summaries,
                }
                rows.append(row)
                if args.maps:
                    dump_maps(prog, f"{args.maps}.{n}")
                print(
                    f"第 {n:3d} 轮：CPU {row['cpu_ms']:6d} ms  读 {row['read_kb']:7d} kB  写 {row['written_kb']:6d} kB  RSS {row['rss_kb']:6d}  最高到过 {row['hwm_kb']:6d}  PSS {row['pss_kb']:6d}  代码 {row['code_kb']:5d}  只读和数据 {row['rodata_kb']:4d}  "
                    f"堆 {row['heap_kb']:5d}  别的匿名 {row['anon_kb']:5d}  栈 {row['stack_kb']:3d}  库 {row['libs_kb']:5d}  线程 {row['threads']}  LazyFree {row['lazyfree_kb']:5d}  "
                    f"请求 {row['requests']:4d}  最大请求体 {row['largest_request_kb']:5d} kB  压缩 {row['summaries']}",
                    file=sys.stderr,
                    flush=True,
                )
        if args.count:
            # 杀掉程序本身，perf 看到它退了，写完计数再退。
            os.kill(prog, signal.SIGKILL)
            pty_run.pump(fd, 10.0)
            counts = {}
            with open(counted) as f:
                for line in f:
                    parts = line.strip().split(",")
                    if len(parts) > 2 and parts[0].isdigit():
                        counts[parts[2]] = int(parts[0])
            rows[-1]["instructions_user"] = counts.get("instructions:u")
            rows[-1]["instructions_kernel"] = counts.get("instructions:k")
            print(f"指令：用户态 {counts.get('instructions:u')}，内核态 {counts.get('instructions:k')}", file=sys.stderr, flush=True)
        if args.heaptrack:
            # 杀掉程序本身（不是 heaptrack 的外壳），heaptrack 读到管道断了自己收尾、写完文件再退。
            os.kill(prog, signal.SIGKILL)
            pty_run.pump(fd, 120.0)
        return rows
    finally:
        pty_run.kill(pid, fd)
        server.shutdown()


class _Kept:
    """`--keep`：同 `TemporaryDirectory` 一样用，但用完不删。"""

    def __init__(self, path):
        self.path = path

    def __enter__(self):
        return self.path

    def __exit__(self, *_exc):
        return False


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--turns", type=int, default=80)
    parser.add_argument("--every", type=int, default=10)
    parser.add_argument("--settle", type=float, default=2.0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--token-scale", type=float, default=1.0)
    parser.add_argument("--heaptrack")
    parser.add_argument("--maps", help="每个量点把每块匿名映射的 RSS、哪条线程的栈写进 <这个名字>.<轮数>")
    parser.add_argument("--count", action="store_true", help="套 perf stat 数执行了多少条指令（用户态、内核态），记在最后一行")
    parser.add_argument("--json")
    parser.add_argument("--dump", help="把每个请求体原样存进这个目录（request-0001.json …）")
    parser.add_argument("--keep", action="store_true", help="跑完不删临时目录（看日志写了什么）")
    parser.add_argument("--root", default=os.path.expanduser("~/.cache/litemiyu-try/runs"), help="在这下面建临时目录（要在硬盘上）")
    parser.add_argument("--tmpfs", action="store_true", help="拷进 tmpfs 再起（只为和 litemiyu 旧量尺的数对照）")
    args = parser.parse_args()
    if args.tmpfs and not measure.tmpfs():
        raise SystemExit("/tmp 不是 tmpfs")
    # 数据目录、工作目录放在硬盘上（真用的人的数据目录在硬盘上，日志要真的落盘）；--tmpfs 时照旧量尺放进 /tmp。
    base = "/tmp" if args.tmpfs else args.root
    os.makedirs(base, exist_ok=True)
    context = _Kept(tempfile.mkdtemp(prefix="lm2-realuse-", dir=base)) if args.keep else tempfile.TemporaryDirectory(prefix="lm2-realuse-", dir=base)
    with context as place:
        if args.keep:
            print(f"留着临时目录：{place}", file=sys.stderr)
        binary = os.path.abspath(args.binary)
        if args.tmpfs:
            binary = os.path.join(place, "litemiyu")
            shutil.copyfile(os.path.abspath(args.binary), binary)
            os.chmod(binary, 0o755)
        rows = run(binary, args, place)
    if args.json:
        with open(args.json, "w") as f:
            json.dump(rows, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
