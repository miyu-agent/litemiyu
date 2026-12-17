"""照真模型的节奏回答的假模型（2026-12-01 帮手一百一十九）：排函数录「真模型节奏的出字」那一段（`tools/walks.py`）、自检（`tools/selfcheck.py`）
都用它。

**为什么。** 别的假模型（`fake_model.py`、`realuse.py`）一口气把整段回答写完，或者等两秒再一次回完；真模型是一秒三十段上下、一段一个
SSE 事件、一段两百字节上下地流，开头先停两秒多。程序在两种节奏下走的路不一样（每一段到了画一帧、思考和正文交替、折行和 Markdown
排到一半），排函数只照假模型的节奏录的话，真用时说一轮就从清单外面带进几百 kB 代码（2026-12-01 帮手一百一十四量过）。

**节奏和内容都是照固定的种子现生成的**，不用录下来的真模型输出（那是真模型的回答，不进仓库）。统计照研究时录的三段（说一句、调一次
工具、长回答）定（[`FIRST`]、[`gap`]、[`burst`]、[`piece`]）：

- 头一个字节以前停 [`FIRST`] 秒（录到的是 1.1～2.4 秒）；
- 之后一段一段地写：两段之间多半隔 18～42 毫秒（中位数 30），一成隔得很近（1～8 毫秒），偶尔停 0.3～2.6 秒；平均一秒三十段上下；
- 一段多半是一个 SSE 事件，一成上下是两到六个挨着的事件；一个事件两百字节上下（信封照 OpenAI 的 `chat.completion.chunk` 写全，
  一个 delta 一到八个字，平均五个上下）；
- 先想（`reasoning_content`）再说（`content`），说的是带标题、列表、编号、引用、句中加粗、行内代码（带尖括号和斜杠的路径）、链接、\n  代码块（Rust、C）、表格、分隔线的中文 Markdown（[`markdown`]、[`inline`]）。

几种回答（[`Server`] 照用户那句话里的标记挑，同 `h114` 原型的 `scen.py`）：

- `〔S3〕`：一轮问答，想一百多字、说一百多字（[`short`]）；
- `〔S4〕`：一轮带工具，`view` 看一个文件、经命令（`tool apply_patch`）改一行、`shell` 跑一条 `grep`，再说一句（[`tool`]；
  2026-12-14 CT-3d 以前是 `read`、`edit` 两件原生工具，CT-3 删了）；
- `〔S5〕`：等模型：30 秒什么都不回（连响应头都不回），再照 `〔S3〕` 回；
- `〔S6〕`：一段长回答，想七千字上下、说两千多字，五十秒上下（[`long`]）；
- 真实用法那一路（`tools/realwalk.py`，2026-12-07 RL-2）另用的几种：`〔RM〕` 说一段带标题、列表、代码块、表格的 Markdown（几百字，
  这四样一定都有，RL-3）；
  `〔RT〕` 先 `tool list` 看有哪些命令，再在前台跑一条 `tool agent` 派一个子代理、等它报回（任务带 `〔S3〕`），再说一句（CT-3d，
  替掉原来调一次 `ask_user` 问一道题的 `〔RA〕`，CT-3 删了提问）；`〔RB〕` 起一条后台命令（`shell` 的 `run_in_background`）再说一句；
  `〔RG〕` 在后台跑一条 `tool agent` 派一个子代理（它的任务带 `〔S3〕`，照一轮问答回），主会话再说一句；`〔RC〕` 经命令调一次配置里
  假 MCP 服务的工具（`tool bench.echo`，RL-3）。CT-3 起除了 `shell`、`view`、`schedule_wakeup` 都只经命令调。
另外 `GET /api.json` 回模型目录（RL-3）。

只用标准库；HTTPS（`fake_model.certificates` 现造的 CA），听 `fake_model.REMOTE`，只连本机回环。
"""

import http.server
import json
import os
import random
import ssl
import threading
import time

import fake_model
import realuse

MODEL = "deepseek-v4.1-flash"
# 头一个字节以前停多久（秒）：(最少, 最多)。
FIRST = (1.8, 2.6)
# 等模型那一种（`〔S5〕`）先停多久。
WAIT = 30.0
# 次序定了种子（[`Handler`] 里 `TAGS.index`）：`RT` 占着原来 `RA` 的位置。
TAGS = ("S6", "S5", "S4", "RM", "RT", "RB", "RG", "RC", "S3")


def gap(rng):
    """两段之间隔几秒。"""
    roll = rng.random()
    if roll < 0.003:
        return rng.uniform(0.3, 2.6)
    if roll < 0.11:
        return rng.uniform(0.001, 0.008)
    return rng.triangular(0.018, 0.042, 0.031)


def burst(rng):
    """这一段里挨着几个事件。"""
    return 1 if rng.random() < 0.9 else rng.randint(2, 6)


def piece(rng):
    """一个 delta 几个字。"""
    return rng.choice((1, 2, 3, 4, 5, 5, 6, 6, 7, 8))


def chunk(serial, delta, finish=None, usage=None):
    """一个 SSE 事件（OpenAI 的 `chat.completion.chunk`，信封写全：真模型的一段两百字节上下大半是信封）。"""
    body = {"id": f"chatcmpl-pace-{serial}", "object": "chat.completion.chunk", "created": 1796000000, "model": MODEL,
            "choices": [{"index": 0, "finish_reason": finish, "delta": delta}]}
    if usage:
        body["usage"] = usage
    return f"data: {json.dumps(body, ensure_ascii=False)}\n\n".encode()


def inline(rng, n):
    """一段带行内写法的中文：句中加粗、行内代码（带尖括号、斜杠的路径，`/proc/<pid>/maps` 这样）、链接、文件位置、`$` 和全角标点，
    同真模型的回答里常见的那几样。"""
    word = rng.choice(realuse.WORDS)
    bits = [
        f"**{realuse.chinese(rng, rng.randint(2, 4))[:-1]}**{realuse.chinese(rng, rng.randint(4, 12))[:-1]}",
        f"`/proc/<pid>/{word}`", f"`{word}_{rng.randint(0, 99)}()`", f"`src/{word}.rs:{rng.randint(1, 400)}`",
        f"[{realuse.chinese(rng, 4)[:-1]}](https://example.com/{word}/{rng.randint(1, 99)})", f"`r--`",
        f"*{realuse.chinese(rng, 3)[:-1]}*", f"${rng.randint(1, 99)}.{rng.randint(10, 99)}", f"`{word} <{word}>`",
    ]
    out = []
    for _ in range(max(1, n // 20)):
        out.append(realuse.chinese(rng, rng.randint(8, 30))[:-1] + rng.choice(bits))
    return "，".join(out) + "。"


C_LINES = ("#include <stdio.h>", "#include <sys/mman.h>", "int g_init = 42;                 // .data",
           'const char *msg = "hello";       // 字面量在 .rodata', "static int counter;              // .bss")


def markdown(rng, chars):
    """一段 `chars` 个字上下的中文 Markdown：标题、段落（句中加粗、行内代码、链接、路径）、列表、编号、引用、代码块（Rust、C）、
    表格（格子里有行内代码、斜杠）、分隔线轮着来。"""
    parts = [f"## {realuse.chinese(rng, rng.randint(4, 10))[:-1]}", inline(rng, rng.randint(60, 160))]
    total = 0
    while total < chars:
        kind = rng.randrange(9)
        if kind == 0:
            block = inline(rng, rng.randint(80, 240))
        elif kind == 1:
            block = "\n".join(f"- **{rng.choice(realuse.WORDS)}**：{inline(rng, rng.randint(10, 50))}"
                              for _ in range(rng.randint(2, 5)))
        elif kind == 2:
            block = "\n".join(f"{i}. {realuse.chinese(rng, rng.randint(8, 30))}" for i in range(1, rng.randint(3, 6)))
        elif kind == 3:
            block = "> " + inline(rng, rng.randint(20, 80))
        elif kind == 4:
            lines = "\n".join(f"    let {rng.choice(realuse.WORDS)} = {rng.choice(realuse.WORDS)}({rng.randint(0, 99)}); // {realuse.chinese(rng, 6)}"
                              for _ in range(rng.randint(3, 12)))
            block = f"```rust\nfn {rng.choice(realuse.WORDS)}() {{\n{lines}\n}}\n```"
        elif kind == 5:
            body = "\n".join(rng.choice(C_LINES) for _ in range(rng.randint(3, 8)))
            block = f"```c\n{body}\nint main(void) {{\n    printf(\"%p\\n\", (void *)&g_init);\n    return 0;\n}}\n```"
        elif kind == 6:
            rows = "\n".join(f"| `{rng.choice(realuse.WORDS)}` | `r-x`；{realuse.chinese(rng, 4)[:-1]} | {rng.randint(1, 9999)} | "
                             f"{realuse.chinese(rng, rng.randint(4, 16))[:-1]}/`{rng.choice(realuse.WORDS)}` |"
                             for _ in range(rng.randint(2, 6)))
            block = f"| 名字 | 权限 | 数 | 说明 |\n|---|---|---:|---|\n{rows}"
        elif kind == 7:
            block = "---"
        else:
            block = f"### {realuse.chinese(rng, rng.randint(3, 8))[:-1]}\n\n" + inline(rng, rng.randint(30, 120))
        parts.append(block)
        total += len(block)
    return "\n\n".join(parts)


def stream(rng, serial, thinking, saying, calls=(), finish="stop"):
    """照节奏切好的一次回答：[(离开始几秒, 要写的字节)]。`calls` 是 [(编号, 工具名, 参数)]，参数一段十几个字地送。"""
    deltas = [{"role": "assistant", "content": ""}]
    for field, text in (("reasoning_content", thinking), ("content", saying)):
        at = 0
        while at < len(text):
            step = piece(rng)
            deltas.append({field: text[at:at + step]})
            at += step
    for index, (cid, name, args) in enumerate(calls):
        deltas.append({"tool_calls": [{"index": index, "id": cid, "type": "function", "function": {"name": name, "arguments": ""}}]})
        text = json.dumps(args, ensure_ascii=False)
        for at in range(0, len(text), 12):
            deltas.append({"tool_calls": [{"index": index, "function": {"arguments": text[at:at + 12]}}]})
    out, now, i = [], rng.uniform(*FIRST), 0
    while i < len(deltas):
        n = burst(rng)
        out.append((now, b"".join(chunk(serial, d) for d in deltas[i:i + n])))
        i += n
        now += gap(rng)
    words = len(thinking) + len(saying)
    usage = {"prompt_tokens": 600, "completion_tokens": words, "total_tokens": 600 + words}
    out.append((now, chunk(serial, {}, finish, usage) + b"data: [DONE]\n\n"))
    return out


def short(rng, serial):
    """一轮问答：想一百多字、说一百多字（录到的那一段想 151 字、说 165 字）。"""
    return stream(rng, serial, realuse.chinese(rng, rng.randint(120, 180)), inline(rng, rng.randint(140, 190)))


def long(rng, serial):
    """一段长回答：想七千字上下、说两千多字的 Markdown（录到的那一段想 7263 字、说 2256 字，50 秒、1607 段）。"""
    return stream(rng, serial, realuse.chinese(rng, rng.randint(6500, 7500)), markdown(rng, rng.randint(2000, 2500)))


def tool(rng, serial, cid, name, args):
    """一回工具调用：先说一句，再调用（录到的那一段 7 段）。"""
    return stream(rng, serial, "", realuse.chinese(rng, rng.randint(6, 14)), [(cid, name, args)], "tool_calls")


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):  # noqa: N802
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        owner = self.server.owner
        with owner.lock:
            owner.requests += 1
            serial = owner.requests
        messages = json.loads(body).get("messages", [])
        last = max((i for i, m in enumerate(messages) if m.get("role") == "user"), default=0)
        said = json.dumps(messages[last].get("content"), ensure_ascii=False) if messages else ""
        step = sum(1 for m in messages[last + 1:] if m.get("role") == "assistant")
        tag = next((t for t in TAGS if f"〔{t}〕" in said), "S3")
        # 同一种、同一步每次一样（固定的种子），换一种、换一步换一份。
        rng = random.Random(owner.seed * 1000003 + TAGS.index(tag) * 101 + step)
        final = True
        if tag == "S4" and step < 3:
            final = False
            if step == 0:
                events = tool(rng, serial, "call_read", "view", {"path": os.path.join(owner.project, "src", "main.rs")})
            elif step == 1:
                path = os.path.join(owner.project, "src", "main.rs")
                with open(path) as f:
                    old, new = ("// marker 1", "// changed 1") if "// marker 1" in f.read() else ("// changed 1", "// marker 1")
                patch = f"*** Begin Patch\n*** Update File: {path}\n@@\n-{old}\n+{new}\n*** End Patch"
                events = tool(rng, serial, "call_edit", "shell", {"command": fake_model.patch_command(patch), "description": "改一行"})
            else:
                events = tool(rng, serial, "call_shell", "shell", {"command": "grep -rn fn src | head -n 40", "description": "列出函数"})
        elif tag == "RT" and step < 2:
            final = False
            if step == 0:
                events = tool(rng, serial, "call_list", "shell", {"command": fake_model.tool_command("list"), "description": "有哪些命令"})
            else:
                events = tool(rng, serial, "call_agent", "shell", {
                    "command": fake_model.tool_command("agent", "--description", "看一眼", "〔S3〕请看一眼再说一句"), "description": "看一眼"})
        elif tag in ("RB", "RG", "RC") and step < 1:
            final = False
            if tag == "RC":
                events = tool(rng, serial, "call_mcp", "shell", {"command": fake_model.tool_command("bench.echo", "--text", "你好"),
                                                                 "description": "MCP"})
            elif tag == "RB":
                events = tool(rng, serial, "call_bg", "shell", {"command": "sleep 300", "description": "后台等着",
                                                                "run_in_background": True})
            else:
                events = tool(rng, serial, "call_agent", "shell", {
                    "command": fake_model.tool_command("agent", "--description", "查一下", "〔S3〕请看一眼再说一句"), "description": "查一下",
                    "run_in_background": True})
        elif tag == "RM":
            # 一段长一点的回答（RL-3）：真模型常回的那几样都有，标题、列表、代码块、表格各一处，再接一段照 [`markdown`] 轮着来的。
            fixed = ("## 小结\n\n" + inline(rng, 80) + "\n\n- " + inline(rng, 20) + "\n- " + inline(rng, 20) + "\n\n"
                     "```rust\nfn main() {\n    let x = 1;\n    println!(\"{x}\");\n}\n```\n\n"
                     "| 项 | 值 | 说明 |\n|---|---:|---|\n| `a/b` | 1 | " + inline(rng, 8) + " |\n| `c` | 22 | "
                     + inline(rng, 8) + " |\n\n")
            events = stream(rng, serial, realuse.chinese(rng, 200), fixed + markdown(rng, rng.randint(400, 600)))
        elif tag == "S6":
            events = long(rng, serial)
        else:
            events = short(rng, serial)
        if tag == "S5":
            time.sleep(WAIT)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        self.wfile.flush()
        start = time.monotonic()
        for at, data in events:
            wait = at - (time.monotonic() - start)
            if wait > 0:
                time.sleep(wait)
            self.wfile.write(f"{len(data):x}\r\n".encode() + data + b"\r\n")
            self.wfile.flush()
        self.wfile.write(b"0\r\n\r\n")
        self.wfile.flush()
        if final:
            with owner.lock:
                owner.finished.append(tag)

    def do_GET(self):  # noqa: N802
        """模型目录（RL-3）：`/api.json` 回 `fake_model.generated()` 那一份，同真用的人从网上取目录（也走 HTTPS）。"""
        body = fake_model.generated().encode() if self.path.endswith("/api.json") else b"{}"
        self.send_response(200 if self.path.endswith("/api.json") else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        """不往终端打每个请求。"""


class Server:
    """本机 HTTPS 的假模型，照 [`Handler`] 回。`finished` 是回完的每一轮（标记），`requests` 是收到几个请求。"""

    def __init__(self, certs, project, seed=1):
        self.project, self.seed = project, seed
        self.lock = threading.Lock()
        self.finished = []
        self.requests = 0
        cert, key, self.trusted = fake_model.certificates(certs)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        context.set_alpn_protocols(["http/1.1"])
        self.httpd = http.server.ThreadingHTTPServer((fake_model.REMOTE, 0), Handler)
        self.httpd.daemon_threads = True
        self.httpd.socket = context.wrap_socket(self.httpd.socket, server_side=True)
        self.httpd.owner = self
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.url = f"https://{fake_model.REMOTE}:{self.httpd.server_address[1]}/v1"

    def close(self):
        self.httpd.shutdown()


def project(root, seed=1):
    """工作目录：`src/main.rs`（`〔S4〕` 读它、改它开头那一行），三百行。交回目录。"""
    work = os.path.join(root, "work")
    os.makedirs(os.path.join(work, "src"), exist_ok=True)
    rng = random.Random(seed)
    with open(os.path.join(work, "src", "main.rs"), "w") as f:
        f.write("// marker 1\n" + "\n".join(f"fn f{i}() {{ let x = {i}; }} // {realuse.words(rng, 6)}" for i in range(300)) + "\n")
    return work


def say(server, fd, pump, tag, timeout=600.0):
    """说一句带 `〔tag〕` 的话、回车，等这一轮回完、屏幕静下来（半秒没有新的输出）。`pump(fd, 秒)` 读伪终端（交回读到的）。"""
    before = len(server.finished)
    os.write(fd, (f"〔{tag}〕" + realuse.chinese(random.Random(len(tag)), 40)).encode())
    pump(fd, 0.3)
    os.write(fd, b"\r")
    end = time.monotonic() + timeout
    while True:
        chunk = pump(fd, 0.5 if len(server.finished) > before else 0.1)
        if len(server.finished) > before and not chunk:
            return
        if time.monotonic() > end:
            raise SystemExit(f"〔{tag}〕等了 {timeout:.0f} 秒没回完")
