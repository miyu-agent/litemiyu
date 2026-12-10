"""成批地比文件工具的结果：新程序对发行版（帮手四十一，2026-11-27；发版前跑一遍）。只用标准库，不连外网。

用法：

    python3 -I bench/toolcmp.py --new target/release/litemiyu --old /usr/bin/litemiyu --out <输出目录> \\
        [--mode ask|tui|both] [--tmp <临时目录>] [组名…]

- 表在 [`GROUPS`]：一组是同一份样本文件（[`fixture`]）上依次的几次工具调用（一格一次）。本机的假模型（127.0.0.1，明文 HTTP）一个
  请求交一次调用，最后说一句 `done`；所以第 k+1 个请求里带着第 k 格的结果。格子可以带 `before`：交这一格的调用以前，在服务器那一边
  先改沙箱里的文件（演「模型读过以后别人改了」）。
- `ask` 模式：两个程序各跑一遍 `ask --yes`，比每一格回给模型的工具结果（OpenAI Chat 的 `role: tool` 的 `content`，连同紧跟着
  的 `user` 消息：图片挪在那里；另两种接口照各自的写法取那一段），再比整份最后一次请求、退出码、标准输出、标准错误、工作目录里
  文件的样子（每一组一格「整组」）。
- `tui` 模式：两个程序各在 120 列、400 行的伪终端里起全屏界面，说一句 `go`，等答完，比屏幕上每一步的样子（[`vt.py`] 还原的字，
  不比颜色）：照「● 工具名」那一行切成一格一格。
- 去掉每次不同的值以后逐字节比：临时目录、会话编号、时刻、用时。
- 两边沙箱的配置目录里各放一份空的 `prompt.md`（新主干出厂不带提示词，发行版没有它时带一句人格）。

输出：`<输出目录>/<模式>/<组>.new.txt`、`.old.txt`、`.diff`（不一样时），`summary.txt`（每组几格、几格不一样）。退出码：都一样
是 0，有不一样的是 1。

被测的程序照给的路径起；`HOME`、`XDG_*`、数据目录、工作目录都在临时目录里（默认 `~/.cache/litemiyu-toolcmp/`，不放 `/tmp`，
也不能落在哪个 git 仓库里：临时目录的根上放一个指向不存在处的 `.git`）。链接、FIFO、没权限的文件只在工作目录里造。
"""

import argparse
import base64
import difflib
import fcntl
import hashlib
import http.server
import json
import os
import pty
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
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vt  # noqa: E402
import noclip  # noqa: E402


def j(o):
    return json.dumps(o, ensure_ascii=False, separators=(",", ":"))


# ---------------------------------------------------------------- 假模型：三种接口的回答

def chat_call(cid, name, args):
    delta = {"role": "assistant", "tool_calls": [{"index": 0, "id": cid, "type": "function",
                                                   "function": {"name": name, "arguments": args}}]}
    ev = [j({"choices": [{"index": 0, "delta": delta, "finish_reason": None}]}),
          '{"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],'
          '"usage":{"prompt_tokens":150,"completion_tokens":20,"total_tokens":170}}']
    return "".join(f"data: {e}\n\n" for e in ev) + "data: [DONE]\n\n"


def chat_text(text):
    ev = [j({"choices": [{"index": 0, "delta": {"content": text}, "finish_reason": None}]}),
          '{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],'
          '"usage":{"prompt_tokens":120,"completion_tokens":12,"total_tokens":132}}']
    return "".join(f"data: {e}\n\n" for e in ev) + "data: [DONE]\n\n"


def sse(name, data):
    return f"event: {name}\ndata: {j(data)}\n\n"


def anthropic_msg(n, blocks, stop):
    usage = {"input_tokens": 100, "output_tokens": 1}
    out = [sse("message_start", {"type": "message_start", "message": {"id": f"msg_{n}", "type": "message", "role": "assistant",
                                                                     "model": "m1", "content": [], "usage": usage}})]
    for i, (kind, a, b) in enumerate(blocks):
        if kind == "text":
            out.append(sse("content_block_start", {"type": "content_block_start", "index": i,
                                                   "content_block": {"type": "text", "text": ""}}))
            out.append(sse("content_block_delta", {"type": "content_block_delta", "index": i,
                                                   "delta": {"type": "text_delta", "text": a}}))
        else:
            out.append(sse("content_block_start", {"type": "content_block_start", "index": i,
                                                   "content_block": {"type": "tool_use", "id": a, "name": b[0], "input": {}}}))
            out.append(sse("content_block_delta", {"type": "content_block_delta", "index": i,
                                                   "delta": {"type": "input_json_delta", "partial_json": b[1]}}))
        out.append(sse("content_block_stop", {"type": "content_block_stop", "index": i}))
    out.append(sse("message_delta", {"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None},
                                     "usage": {"output_tokens": 20}}))
    out.append(sse("message_stop", {"type": "message_stop"}))
    return "".join(out)


def responses_msg(n, item):
    out = [sse("response.created", {"type": "response.created", "response": {"id": f"resp_{n}", "status": "in_progress",
                                                                           "output": []}})]
    out.append(sse("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": item}))
    out.append(sse("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item}))
    usage = {"input_tokens": 100, "output_tokens": 20, "total_tokens": 120}
    out.append(sse("response.completed", {"type": "response.completed",
                                          "response": {"id": f"resp_{n}", "status": "completed", "output": [item],
                                                       "usage": usage}}))
    return "".join(out)


def reply(driver, n, step):
    """第 `n` 个请求的回答：`step` 是 (编号, 工具名, 参数原文) 或者 `None`（说 `done`）。"""
    if driver == "openai-chat":
        return chat_text("done") if step is None else chat_call(*step)
    if driver == "anthropic":
        if step is None:
            return anthropic_msg(n, [("text", "done", None)], "end_turn")
        return anthropic_msg(n, [("tool", step[0], (step[1], step[2]))], "tool_use")
    if step is None:
        item = {"type": "message", "id": f"msg_{n}", "role": "assistant", "status": "completed",
                "content": [{"type": "output_text", "text": "done", "annotations": []}]}
    else:
        item = {"type": "function_call", "id": f"fc_{n}", "call_id": step[0], "name": step[1], "arguments": step[2],
                "status": "completed"}
    return responses_msg(n, item)


class Server:
    """假模型：第 k 个 POST 先跑第 k 格的 `before`，再交第 k 格的调用；格子交完了说 `done`。原样记下每个请求体。"""

    def __init__(self, driver, cells, ctx):
        self.bodies = []
        outer = self

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):  # noqa: N802
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()

            def do_POST(self):  # noqa: N802
                body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                k = len(outer.bodies)
                outer.bodies.append(body.decode("utf-8", "replace"))
                step = None
                if k < len(cells):
                    cell = cells[k]
                    if cell.before:
                        cell.before(ctx)
                    step = None if cell.name == "<turn>" else (cell.cid, cell.name, cell.raw_args(ctx))
                data = reply(driver, k + 1, step).encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Connection", "close")
                self.end_headers()
                try:
                    self.wfile.write(data)
                    self.wfile.flush()
                except OSError:
                    pass
                self.close_connection = True

            def log_message(self, *a):
                pass

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}/v1"
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()


# ---------------------------------------------------------------- 沙箱和样本文件

class Ctx:
    """一次运行的沙箱：`root` 下面数据目录、家目录、工作目录、`XDG_*`。"""

    def __init__(self, tmp):
        self.root = tempfile.mkdtemp(prefix="t-", dir=tmp)
        self.data = os.path.join(self.root, "lm")
        self.home = os.path.join(self.root, "home")
        self.work = os.path.join(self.root, "work")
        for d in (self.data, self.home, self.work, os.path.join(self.data, "config")):
            os.makedirs(d, exist_ok=True)
        with open(os.path.join(self.root, ".git"), "w") as f:
            f.write("gitdir: /nonexistent/toolcmp\n")
        with open(os.path.join(self.data, "config", "prompt.md"), "w"):
            pass

    def path(self, rel):
        return os.path.join(self.work, rel)

    def env(self):
        return noclip.env(self.bare_env())

    def bare_env(self):
        run = os.path.join(self.root, "run")
        os.makedirs(run, mode=0o700, exist_ok=True)
        x = os.path.join(self.root, "xdg")
        return {
            "PATH": os.path.join(self.root, "fakebin") + ":/usr/bin:/bin", "LANG": "zh_CN.UTF-8", "TERM": "xterm-256color", "TZ": "UTC",
            "LITEMIYU_TEST_KEY": "sk-test", "LITEMIYU_CATALOG_UPDATE": "false", "LITEMIYU_HOME": self.data,
            "HOME": self.home, "SHELL": "/bin/sh", "XDG_RUNTIME_DIR": run,
            "XDG_CONFIG_HOME": os.path.join(x, "config"), "XDG_DATA_HOME": os.path.join(x, "data"),
            "XDG_CACHE_HOME": os.path.join(x, "cache"), "XDG_STATE_HOME": os.path.join(x, "state"),
        }

    def drop(self):
        for dp, dn, _ in os.walk(self.root):
            for d in dn:
                try:
                    os.chmod(os.path.join(dp, d), 0o755)
                except OSError:
                    pass
        shutil.rmtree(self.root, ignore_errors=True)


def png(w, h, extra=b""):
    raw = b"".join(b"\x00" + b"\x10\x20\x30" * w for _ in range(min(h, 4)))

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"") + extra)


def jpeg(w, h):
    sof = b"\xff\xc0\x00\x11\x08" + struct.pack(">HH", h, w) + b"\x03\x01\x22\x00\x02\x11\x01\x03\x11\x01"
    return b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00" + sof + b"\xff\xd9"


def gif(w, h):
    return b"GIF89a" + struct.pack("<HH", w, h) + b"\x00\x00\x00;"


def webp(w, h):
    body = b"VP8X" + struct.pack("<I", 10) + b"\x00\x00\x00\x00" + (w - 1).to_bytes(3, "little") + (h - 1).to_bytes(3, "little")
    return b"RIFF" + struct.pack("<I", len(body) + 4) + b"WEBP" + body


PDF = (b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n"
       b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n")


def fixture(ctx):
    def put(name, data, mode=None):
        p = ctx.path(name)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(data if isinstance(data, bytes) else data.encode())
        if mode is not None:
            os.chmod(p, mode)
    put("a.txt", "line1\nline2\nline3\n")
    put("big.txt", "".join(f"row {n}\n" for n in range(1, 3001)))
    put("wide.txt", "".join(f"{n:05d} " + "w" * 120 + "\n" for n in range(1, 801)))
    put("long.txt", "x" * 5000 + "\n" + "中" * 2500 + "\n")
    put("crlf.txt", "one\r\ntwo\r\nthree\r\n")
    put("mixed.txt", "a\r\nb\nc\r\n")
    put("cr.txt", "a\rb\rc\n")
    put("nonl.txt", "no newline")
    put("bom.txt", b"\xef\xbb\xbfwith bom\nsecond\n")
    put("bomcrlf.txt", b"\xef\xbb\xbfbom crlf\r\nnext\r\n")
    put("u16le.txt", "\ufeffhello utf16\nzweite\n".encode("utf-16-le"))
    put("u16be.txt", "\ufeffbig endian\n".encode("utf-16-be"))
    put("gbk.txt", "中文编码\n第二行\n".encode("gbk"))
    put("latin1.txt", b"caf\xe9\n")
    put("nul.txt", b"text then\x00nul\n")
    put("bin.dat", b"\x00\x01\x02binary\x00\xff" * 20)
    put("empty.txt", "")
    put("blank.txt", "\n")
    put("img.png", png(3, 2))
    put("img.jpg", jpeg(640, 480))
    put("img.gif", gif(10, 20))
    put("img.webp", webp(30, 40))
    put("bad.png", b"\x89PNG\r\n\x1a\n\x00\x00")
    put("big.png", png(4, 4, b"\x00" * (5 * 1024 * 1024)))
    put("wide.png", png(9000, 1))
    put("tall.jpg", jpeg(10, 8001))
    put("edge.png", png(8000, 8000))
    put("fake.png", "not really a png\n")
    put("doc.pdf", PDF)
    put("dir/one.txt", "1\n")
    put("sub/AGENTS.md", "Sub project rule.\n")
    put("sub/x.txt", "in sub\n")
    put("tabs.txt", "a\tb\n")
    put("dir/two.txt", "2\n")
    os.makedirs(ctx.path("dir/sub"), exist_ok=True)
    os.makedirs(ctx.path("emptydir"), exist_ok=True)
    for n in range(2100):
        put(f"bigdir/f{n:04d}.txt", "")
    put("code.py", "def f():\n    if True:\n        return 1\n    return 2\n")
    put("tabs.py", "def g():\n\tif x:\n\t\treturn 1\n")
    put("quotes.txt", "say \u201chello\u201d \u2014 now  \nend\n")
    put("dup.txt", "same\nsame\nother\n")
    put("unicode.txt", "中文，emoji 😀\n")
    put("README.md", "# readme\n")
    put("Notes.txt", "notes\n")
    put("config.json", "{}\n")
    put("ro.txt", "read only\n", 0o444)
    put("noperm.txt", "secret\n", 0o000)
    put("script.sh", "#!/bin/sh\necho hi\n", 0o755)
    os.symlink("a.txt", ctx.path("link.txt"))
    os.symlink("nowhere.txt", ctx.path("dangling.txt"))
    os.symlink("dir", ctx.path("linkdir"))
    os.mkfifo(ctx.path("fifo"))
    bindir = os.path.join(ctx.root, "fakebin")
    os.makedirs(bindir, exist_ok=True)
    with open(os.path.join(bindir, "firefox"), "w") as f:
        f.write("#!/bin/sh\necho fake firefox \"$@\"\n")
    os.chmod(os.path.join(bindir, "firefox"), 0o755)
    os.makedirs(ctx.path("locked"), exist_ok=True)
    put("locked/in.txt", "x\n")
    os.chmod(ctx.path("locked"), 0o000)


# ---------------------------------------------------------------- 表

class Cell:
    def __init__(self, name, args, before=None, note="", differs=None):
        self.name, self.args, self.before, self.note = name, args, before, note
        # 记过的不同：和发行版不一样是有意的（写明为什么、哪种模式）。这样的格子不一样不算数，一样了反而算（说好不同却一样了，
        # 要么改动没起作用，要么该把这一条去掉）。`differs` 是 {模式: 理由}。
        self.differs = differs or {}
        self.cid = ""

    def raw_args(self, ctx):
        if isinstance(self.args, str):
            return self.args
        text = j(self.args)
        return text.replace("<WORK>", ctx.work).replace("<DATA>", ctx.data).replace("<HOME>", ctx.home)

    def label(self):
        a = self.args if isinstance(self.args, str) else j(self.args)
        return f"{self.name} {a[:150]}" + (f"  # {self.note}" if self.note else "")


def R(path=None, **more):
    args = dict(more)
    if path is not None:
        args = {"file_path": path, **more}
    return Cell("read", args)


def W(path, content, **more):
    return Cell("write", {"file_path": path, "content": content, **more})


def E(path, *edits, **more):
    return Cell("edit", {"file_path": path, "edits": [{"old_string": o, "new_string": n, **k} for o, n, k in edits],
                         **more})


def e(old, new, **k):
    return (old, new, k)


def S(command):
    return Cell("shell", {"command": command, "description": "Step"})


def touch(rel, text):
    def go(ctx):
        with open(ctx.path(rel), "a") as f:
            f.write(text)
    return go


def replace_blobs(ctx):
    """把 blob 目录里每一份换成别的内容（演 blob 被换掉）。"""
    for dp, _, fn in os.walk(ctx.data):
        if os.path.basename(os.path.dirname(dp)) == "blobs" or "/blobs/" in dp + "/":
            for f in fn:
                if len(f) == 64:
                    with open(os.path.join(dp, f), "wb") as out:
                        out.write(png(1, 1))


def link_blobs(ctx):
    """把 blob 目录里每一份换成指向工作目录里一张图的链接。"""
    for dp, _, fn in os.walk(ctx.data):
        if "/blobs/" in dp + "/":
            for f in fn:
                if len(f) == 64:
                    p = os.path.join(dp, f)
                    os.remove(p)
                    os.symlink(ctx.path("img.png"), p)


def TURN():
    """回合到这里结束（假模型说 `done`），下一格由下一次 `ask -c` 接着交：核对重开会话以后的样子。"""
    return Cell("<turn>", {})


def listed(ctx):
    """等假 MCP 服务列完工具（它的缓存 `cache/mcp/fake.json` 写下来）再回第一句话，最多 10 秒。两边都是开会话时在后台起服务、
    不等它（旧程序 `Servers::warm`），进程活得短的在列完以前就退了、下一次照样没有它的工具（2026-11-27 实测：发行版 4 次里
    2 次列上、新程序 0 次）；这里让假模型等一等，两边都照列上了的比。"""
    cache = os.path.join(ctx.data, "cache", "mcp", "fake.json")
    for _ in range(200):
        if os.path.exists(cache):
            return
        time.sleep(0.05)


def M(kind):
    """调假 MCP 服务 `fake` 的 `show`，交回 `kind` 那一种内容（[`MCP_SERVER`]）。"""
    return Cell("mcp__fake__show", {"kind": kind})


MCP_SERVER = r'''
import base64, json, struct, sys, zlib
def png(w, h, extra=b""):
    raw = b"".join(b"\x00" + b"\x10\x20\x30" * w for _ in range(min(h, 4)))
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"") + extra)
b64 = lambda b: base64.b64encode(b).decode()
IMG = {"type": "image", "data": b64(png(2, 3)), "mimeType": "image/png"}
KINDS = {
    "text": [{"type": "text", "text": "hello"}],
    "two-texts": [{"type": "text", "text": "one"}, {"type": "text", "text": "two\n"}, {"type": "text", "text": "three"}],
    "image": [IMG],
    "text-image": [{"type": "text", "text": "look:"}, IMG],
    "two-images": [IMG, {"type": "image", "data": b64(png(5, 6)), "mimeType": "image/png"}],
    "bad-image": [{"type": "image", "data": "!!notbase64", "mimeType": "image/png"}],
    "not-image": [{"type": "image", "data": b64(b"BM" + b"\x00" * 40), "mimeType": "image/bmp"}],
    "wide-image": [{"type": "image", "data": b64(png(9000, 1)), "mimeType": "image/png"}],
    "audio": [{"type": "audio", "data": b64(b"RIFF" + b"\x00" * 60), "mimeType": "audio/wav"}],
    "link": [{"type": "resource_link", "uri": "file:///x/readme.md", "name": "readme"}],
    "link-bare": [{"type": "resource_link", "uri": "file:///x/readme.md"}],
    "resource-text": [{"type": "resource", "resource": {"uri": "file:///a.txt", "mimeType": "text/plain", "text": "inside"}}],
    "resource-blob": [{"type": "resource", "resource": {"uri": "file:///a.bin", "blob": b64(b"\x00\x01\x02\x03")}}],
    "resource-bare": [{"type": "resource", "resource": {"uri": "file:///nothing"}}],
    "unknown": [{"type": "weird", "x": 1}],
    "empty": [],
}
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None:
        continue
    if method == "initialize":
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}
    elif method == "tools/list":
        res = {"tools": [{"name": "show", "description": "Shows a kind of content.", "annotations": {"readOnlyHint": True},
                          "inputSchema": {"type": "object", "properties": {"kind": {"type": "string"}}, "required": ["kind"]}}]}
    elif method == "tools/call":
        kind = msg["params"]["arguments"].get("kind", "")
        if kind == "structured":
            res = {"content": [], "structuredContent": {"b": 2, "a": [1, "x"]}}
        elif kind == "error":
            res = {"content": [{"type": "text", "text": "it broke"}], "isError": True}
        elif kind == "error-image":
            res = {"content": [IMG], "isError": True}
        else:
            res = {"content": KINDS.get(kind, [])}
    else:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "Method not found"}}) + "\n")
        sys.stdout.flush()
        continue
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}) + "\n")
    sys.stdout.flush()
'''


def with_differs(cell, differs):
    cell.differs = differs
    return cell


def with_before(cell, before, note=""):
    cell.before, cell.note = before, note
    return cell


# 记过的不同（2026-11-27 帮手五十三，见下面的 `shapes` 组）。
FIXED = "发行版报 Bad arguments，新程序把写成字的布尔还原了（帮手五十三，有意的）"
SHOWN = "发行版照非标准写法画不出差异、标题里没有文件名，新程序画得出（帮手五十三，有意的）"
SHIFT = "发行版屏幕上少了几步的标题，切格错了位（帮手五十三）"
MISSING = "没有一处可改时说清缺的是哪一格、收到了哪几格（帮手六十，有意的）"
WORDED = "空的旧串、两处重叠、没有相近的行这几句补上了事实（帮手六十第二批，有意的）"
UNREAD = "这个会话里没读过的已有文件 write 不再整份覆盖，交回「先读」那一句（帮手八十五，审计丁 1 选乙，有意的）"


def unread(cell):
    """这一格 `write` 盖的是这个会话里没读过的已有文件：新程序不写（[`UNREAD`]）。"""
    return with_differs(cell, {"ask": UNREAD, "tui": UNREAD})


GROUPS = {
    "read-text": [
        R("a.txt"), R("a.txt", offset=2, limit=1), R("a.txt", offset=3), R("a.txt", offset=4), R("a.txt", offset=99),
        R("a.txt", offset=0, limit=0), R("a.txt", offset=-3, limit=-1), R("a.txt", offset="2", limit="1"),
        R("a.txt", offset=1.5), R("a.txt", limit=5000),
        R("big.txt"), R("big.txt", offset=2990), R("big.txt", offset=2001, limit=3),
        R("wide.txt"), R("wide.txt", offset=700),
        R("long.txt"), R("crlf.txt"), R("mixed.txt"), R("cr.txt"), R("nonl.txt"), R("bom.txt"), R("bomcrlf.txt"),
        R("u16le.txt"), R("u16be.txt"), R("gbk.txt"), R("latin1.txt"), R("nul.txt"), R("bin.dat"),
        R("empty.txt"), R("empty.txt", offset=2), R("blank.txt"), R("unicode.txt"), R("script.sh"),
    ],
    "read-paths": [
        R("dir"), R("dir/"), R("emptydir"), R("bigdir"), R("bigdir", offset=2001), R("bigdir", offset=5000),
        R("bigdir", offset=10, limit=3), R("linkdir"), R("."), R("link.txt"), R("dangling.txt"),
        R("missing.txt"), R("a.tx"), R("A.txt"), R("readme.md"), R("Notes.md"), R("dir/one.tx"), R("nodir/x.txt"),
        R("config.jso"), R("<WORK>/a.txt"), R("<WORK>/missing.txt"), R("./a.txt"), R("dir/../a.txt"),
        R("fifo"), R("/dev/null"), R("noperm.txt"), R("locked/in.txt"), R("ro.txt"),
        R("<DATA>/config/prompt.md"), R("~/nothing-here.txt"), R("~"),
        R(), Cell("read", {"file_path": 3}), Cell("read", "not json"), Cell("read", "[1,2]"),
        Cell("read", {"path": "a.txt"}, differs={"ask": SHOWN, "tui": SHOWN}), Cell("read", {"filePath": "a.txt"}, differs={"ask": SHOWN, "tui": SHOWN}), R(""),
    ],
    "read-media": [
        R("img.png"), R("img.jpg"), R("img.gif"), R("img.webp"), R("bad.png"), R("big.png"), R("wide.png"),
        R("tall.jpg"), R("edge.png"), R("fake.png"), R("doc.pdf"), R("img.png", offset=5, limit=1),
    ],
    "write": [
        W("new.txt", "fresh\n"), W("deep/er/new.txt", "deep\n"), unread(W("a.txt", "overwritten without reading\n")),
        R("dup.txt"), W("dup.txt", "after read\n"),
        R("nonl.txt"), with_before(W("nonl.txt", "after someone else\n"), touch("nonl.txt", " changed"), "读过以后被改了"),
        R("code.py"), W("code.py", "first\n"), W("code.py", "second\n"),
        W("dir", "x"), W("emptydir", "x"), W("fifo", "x"), W("/dev/null", "x"), W("empty2.txt", ""),
        # 照原来的编码、BOM、换行写的那几格：先读一遍再盖（帮手八十五以后没读过的不写，不读就验不到这一层；2026-11-30 帮手九十四补）。
        R("crlf.txt"), W("crlf.txt", "x\ny\n"), R("bom.txt"), W("bom.txt", "new bom body\n"),
        R("bomcrlf.txt"), W("bomcrlf.txt", "p\nq\n"), R("u16le.txt"), W("u16le.txt", "neu\n"),
        R("u16be.txt"), W("u16be.txt", "neu\n"), R("gbk.txt"), W("gbk.txt", "替换\n"), R("mixed.txt"), W("mixed.txt", "m\nn\n"),
        # 下面这些盖的都是没读过的已有文件（`link.txt` 指着上面没写成的 `a.txt`；`ro.txt` 发行版报写不进，新程序先报没读过）。
        W("<DATA>/config/evil.txt", "x"), unread(W("bin.dat", "now text\n")),
        unread(W("link.txt", "via link\n")), W("dangling.txt", "made\n"),
        unread(W("ro.txt", "x\n")), W("locked/new.txt", "x\n"), unread(W("script.sh", "#!/bin/sh\necho bye\n")),
        W("~/home-file.txt", "home\n"), W("<WORK>/abs.txt", "abs\n"),
        Cell("write", {"file_path": "nocontent.txt"}), Cell("write", {"content": "no path"}, differs={"tui": SHIFT}),
        Cell("write", {"path": "alias.txt", "content": "alias\n"}, differs={"ask": SHOWN}), W("tabs\tname.txt", "t\n"),
    ],
    "edit": [
        E("a.txt", e("line2", "LINE2")), R("dup.txt"), E("dup.txt", e("same", "SAME")),
        E("dup.txt", e("same", "SAME", replace_all=True)), E("a.txt", e("lin3", "x")), with_differs(E("a.txt", e("", "x")), {"ask": WORDED, "tui": WORDED}),
        E("a.txt", e("line1", "line1")), E("a.txt", e("line9", "x")), E("a.txt", e("LINE2\nline3", "both")),
        R("code.py"),
        E("code.py", e("if True:\n    return 1", "if False:\n    return 3")),
        E("code.py", e("if False:\n        return 3", "if None:\n        return 4")),
        E("tabs.py", e("if x:\n\treturn 1", "if y:\n\treturn 2")),
        E("quotes.txt", e('say "hello" - now', "said")),
        E("bin.dat", e("binary", "text")), E("gbk.txt", e("x", "y")), E("latin1.txt", e("caf", "tea")),
        E("nope.txt", e("a", "b")), E("a.tx", e("a", "b")),
        R("nonl.txt"), with_before(E("nonl.txt", e("no newline", "edited")), touch("nonl.txt", " more"), "读过以后被改了"),
        E("crlf.txt", e("one\ntwo", "uno\ndos")), E("bomcrlf.txt", e("next", "after")), E("u16le.txt", e("zweite", "second")),
        E("mixed.txt", e("b\nc", "B\nC")),
        E("unicode.txt", e("中文", "汉字"), e("emoji", "表情")),
        *[with_differs(c, {"ask": WORDED, "tui": WORDED})
          for c in (E("unicode.txt", e("汉字", "A"), e("汉字", "B")), E("unicode.txt", e("汉字", "A"), e("字，", "B")))],
        E("dir", e("a", "b")), E("fifo", e("a", "b")), with_differs(E("a.txt"), {"ask": MISSING, "tui": MISSING}),
        Cell("edit", {"file_path": "a.txt", "edits": []}, differs={"ask": MISSING, "tui": MISSING}),
        Cell("edit", {"file_path": "a.txt", "old_string": "LINE2", "new_string": "two"}, differs={"ask": WORDED, "tui": WORDED}),
        Cell("edit", {"file_path": "a.txt", "edits": {"old_string": "two", "new_string": "II"}},
             differs={"ask": WORDED, "tui": WORDED}),
        Cell("edit", {"path": "a.txt", "edits": [{"oldString": "II", "newString": "2", "replaceAll": True}]}, differs={"ask": SHOWN, "tui": SHOWN}),
        *[with_differs(c, {"tui": SHIFT}) for c in (
            E("empty.txt", e("x", "y")), E("ro.txt", e("read", "write")), E("<DATA>/config/prompt.md", e("a", "b")),
            E("big.txt", e("row 1500\n", "ROW 1500\n")), E("link.txt", e("both", "linked")))],
    ],
    "seen": [
        R("a.txt"), TURN(), with_before(W("a.txt", "x\n"), touch("a.txt", "more\n"), "上一轮读过、这一轮以前被改了"),
        R("dup.txt"), S("printf 'z\\n' >> dup.txt"), E("dup.txt", e("other", "OTHER")),
        R("code.py"), TURN(), E("code.py", e("return 2", "return 9")), with_before(E("code.py", e("return 9", "return 8")),
                                                                                 touch("code.py", "# x\n"), "改过以后又被别人改了"),
        R("crlf.txt"), with_before(W("crlf.txt", "a\nb\n"), touch("crlf.txt", "x"), "读过以后被改了"),
        W("fresh.txt", "1\n"), with_before(E("fresh.txt", e("1", "2")), touch("fresh.txt", "3\n"), "写过以后被改了"),
        R("big.txt", offset=10, limit=2), with_before(E("big.txt", e("row 5\n", "ROW 5\n")), touch("big.txt", "x"), "只读了一段"),
        # 全屏：没读过就盖的 `dir/one.txt` 那一步标题里不再有 `+1 -0`，切格时这一格「界面」那一行取到的是它（帮手八十五）。
        R("bin.dat"), with_differs(with_before(W("bin.dat", "t\n"), touch("bin.dat", "x"), "二进制的也算看过"),
                                   {"tui": UNREAD + "；切格错位，取到的是 dir/one.txt 那一步的标题"}),
        R("big.png"), with_before(W("big.png", "t\n"), touch("big.png", "x"), "太大的图也算看过"),
        R("dir"), unread(W("dir/one.txt", "x\n")),
    ],
    "blob": [
        R("img.png"), with_before(R("a.txt"), replace_blobs, "blob 被换了内容"), R("a.txt"),
    ],
    "blob-link": [
        R("img.jpg"), with_before(R("a.txt"), link_blobs, "blob 被换成链接"), R("a.txt"),
    ],
    # 头两个回合只说一句：MCP 服务在后台起、列工具，记进缓存；第三次 `ask` 才调得到它的工具（两个程序都是这样）。
    "mcp": [with_before(TURN(), listed, "等服务列完"), TURN()] + [M(k) for k in ("text", "two-texts", "image", "text-image", "two-images", "bad-image", "not-image", "wide-image",
                           "audio", "link", "link-bare", "resource-text", "resource-blob", "resource-bare", "unknown",
                           "empty", "structured", "error", "error-image")] + [R("img.gif"), R("a.txt")],
}

# 帮手四十二的 `bench/tool_results.py`（2026-11-27 并进这一份）的另三组：`shell`、后台命令、别的几件工具。照 (工具名, 参数) 写，
# `shell` 没写 `description` 的补一个（旧程序缺了照参数不对拒），写了 `_no_title` 的故意不补。
H42 = {
    "shell": [
        ("shell", {"command": "echo hello"}),
        ("shell", {"command": "echo no title", "_no_title": True}),
        ("shell", {"command": "echo out; echo err >&2; exit 3"}),
        ("shell", {"command": "true"}),
        ("shell", {"command": "seq 1 40000"}),
        ("shell", {"command": "head -c 200000 /dev/zero | tr '\\0' 'y'"}),
        ("shell", {"command": "printf 'a\\r\\nb\\rc\\n'"}),
        ("shell", {"command": "printf '\\033[31mred\\033[0m\\n'"}),
        ("shell", {"command": "kill -9 $$"}),
        ("shell", {"command": "read x; echo got:$x"}),
        ("shell", {"command": "[[ 1 == 1 ]] && echo bashism; echo \"$0\"; set -o | grep -E '^posix'"}),
        ("shell", {"command": "env | grep -E '^(LITEMIYU|GIT_|PAGER|NO_COLOR|TERM|LANG|HOME|SHELL|PATH)' | sed 's|=.*/tmp/|=<T>/|' | sort"}),
        ("shell", {"command": "pwd"}),
        ("shell", {"command": "cd sub && pwd"}),
        ("shell", {"command": "pwd"}),
        ("shell", {"command": "sleep 5"}),
        ("shell", {"command": "sleep 5 && echo late"}),
        ("shell", {"command": "sleep 3; echo slow", "timeout": 1000}),
        ("shell", {"command": "echo bg", "run_in_background": True, "description": "Background echo"}),
        ("shell", {"command": "for i in 1 2; do echo w$i; sleep 0.2; done", "watch": True}),
        ("shell", {"command": "firefox --screenshot shot.png"}),
        ("shell", {"command": ""}),
        ("shell", {}),
        ("shell", {"command": "echo t", "timeout": 0}),
        ("shell", {"command": "echo t", "timeout": 999999999}),
        ("shell", {"command": "echo t", "timeout": "abc"}),
        ("shell", {"command": "printf '\\xff\\xfe bad utf8\\n'"}),
        ("shell", {"command": "exit 0"}),
    ],
    "jobs": [
        ("jobs", {"action": "list"}),
        ("jobs", {"action": "output", "id": "j9"}),
        ("jobs", {"action": "stop", "id": "j9"}),
        ("jobs", {}),
        ("shell", {"command": "echo first; sleep 30", "run_in_background": True, "description": "Long one"}),
        ("jobs", {"action": "list"}),
        ("shell", {"command": "sleep 0.5"}),
        ("jobs", {"action": "output", "id": "j1"}),
        ("jobs", {"action": "output", "id": "j1", "offset": 5}),
        ("jobs", {"action": "stop", "id": "j1"}),
        ("jobs", {"action": "list"}),
        ("jobs", {"action": "output", "id": "j1"}),
        ("shell", {"command": "true", "run_in_background": True}),
        ("shell", {"command": "sleep 0.5"}),
        ("jobs", {"action": "output", "id": "j2"}),
        ("jobs", {"action": "bogus"}),
    ],
    "misc": [
        ("session_usage", {}),
        ("sessions", {}),
        ("sessions", {"limit": 1, "offset": 5}),
        ("history", {}),
        ("history", {"query": "hello"}),
        ("history", {"from": 1, "to": 2}),
        ("history", {"by": "tool", "limit": 1}),
        ("history", {"since": "2020-01-01 00:00", "until": "2020-01-02"}),
        ("history", {"since": "garbage"}),
        ("history", {"session": "00000000-0000-0000-0000-000000000000"}),
        ("send_message", {"to": "j7", "message": "hi"}),
        ("send_message", {"to": "parent", "message": "hi"}),
        ("send_message", {"to": "00000000-0000-0000-0000-000000000000", "message": "hi"}),
        ("send_message", {"to": "j1"}),
        ("schedule_wakeup", {"delay_seconds": 60, "prompt": "go", "reason": "r"}),
        ("ask_user", {"questions": [{"question": "Pick?", "options": [{"label": "A"}, {"label": "B"}]}]}),
        ("ask_user", {}),
        ("subagent", {}),
    ],
}


def _pair(name, args):
    if name == "shell" and isinstance(args, dict) and "description" not in args and not args.get("_no_title"):
        args = dict(args, description="Step")
    if isinstance(args, dict):
        args = {k: v for k, v in args.items() if k != "_no_title"}
    return Cell(name, args)


GROUPS.update({g: [_pair(n, a) for n, a in pairs] for g, pairs in H42.items()})

# 记过的不同（2026-11-28 帮手六十九，项目主人定的三件）：甲，前台 `sleep` 的门槛从 2 秒放宽到 30 秒；乙，`jobs` 多了 `wait` 参数。
SLEPT = "前台 sleep 的门槛从 2 秒放宽到 30 秒，这一条照常执行（帮手六十九甲，项目主人定，有意的）"
TALLY = "这一组里有三条不再被拒（其中一条改成到时限被停），全屏里头一格带着的汇总行出错数少两个（帮手六十九甲，有意的）"
WAITS = "工具说明里 jobs 多了 wait 参数，估出的上下文跟着多（帮手六十九乙，项目主人定，有意的）"
for _c in GROUPS["shell"]:
    _cmd = _c.args.get("command") if isinstance(_c.args, dict) else None
    if _cmd in ("sleep 5", "sleep 5 && echo late", "sleep 3; echo slow"):
        _c.differs.update({"ask": SLEPT, "tui": SLEPT})
    elif _cmd == "echo hello":
        _c.differs.update({"tui": TALLY})
for _c in GROUPS["misc"]:
    if _c.name == "session_usage" or (_c.name == "history" and _c.args in ({}, {"by": "tool", "limit": 1})):
        _c.differs.update({"ask": WAITS, "tui": WAITS})
# 子目录里的项目说明接在读、写、改那一次的结果后面（帮手四十二的 read、write、edit 组的最后一格）。
GROUPS["below"] = [R("sub/x.txt"), W("sub/y.txt", "sub write\n"), E("sub/x.txt", e("in sub", "IN SUB")), R("tabs.txt")]

# 参数种类不对时 serde 那一句的写法和位置（2026-11-27 并成一套以后补的一组：数组、对象报在括号前面，字里的引号照模板转义，
# `edits` 读不懂的报在整个对象的末尾）。
GROUPS["args"] = [
    Cell("read", {"file_path": ["a"]}), Cell("read", {"file_path": {"a": 1}}), Cell("shell", {"command": ["a"], "description": "T"}),
    Cell("read", {"file_path": "a.txt", "offset": -2.5}), Cell("read", {"file_path": "a.txt", "limit": "x"}),
    Cell("shell", {"command": "echo t", "description": "T", "timeout": -1}),
    Cell("shell", {"command": "echo t", "description": "T", "timeout": "5", "watch": "no"}),
    Cell("edit", {"file_path": "a.txt", "edits": [{"old_string": "a", "new_string": "b", "replace_all": "yes"}]}),
    Cell("shell", {"command": "echo t", "description": "T", "timeout": 3.0}),
    Cell("shell", {"command": "echo t", "description": 'say "hi"', "timeout": "soon"}),
]

# 工具认的别的写法（2026-11-27 帮手五十三）：别名、`edit` 顶层写一处的、`edits` 写成一个对象的、写成字的布尔。新程序在工具跑以前
# 把它们规整成标准写法再照参数格式修正：写成字的布尔在哪个位置都还原（发行版只还原 `edits` 数组里标准名下的那一格）；全屏界面照规整
# 过的参数画标题的 `+N -N`、点开的差异、侧边栏的「文件修改」。发给模型的调用参数两边一样，都是模型写的原文。
GROUPS["shapes"] = [
    # 每一格改自己的那一行（k1…k9），前面的成没成不牵连后面的。
    W("s.txt", "".join(f"k{i}\n" for i in range(1, 10)) + "k9\n"),
    Cell("edit", {"file_path": "s.txt", "edits": [{"old_string": "k1", "new_string": "K1", "replace_all": "true"}]}),
    Cell("edit", {"file_path": "s.txt", "old_string": "k9", "new_string": "K9", "replace_all": "true"},
         differs={"ask": FIXED, "tui": FIXED}),
    Cell("edit", {"file_path": "s.txt", "edits": [{"old_string": "k2", "new_string": "K2"}], "replace_all": "true"},
         differs={"ask": FIXED, "tui": FIXED}),
    Cell("edit", {"file_path": "s.txt", "edits": {"old_string": "k3", "new_string": "K3", "replace_all": "True"}},
         differs={"ask": FIXED, "tui": FIXED}),
    Cell("edit", {"file_path": "s.txt", "edits": [{"old_string": "k4", "new_string": "K4", "replaceAll": " false "}]},
         differs={"ask": FIXED, "tui": FIXED}),
    Cell("edit", {"file_path": "s.txt", "old_string": "k5", "new_string": "K5"}, differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("edit", {"file_path": "s.txt", "edits": {"old_string": "k6", "new_string": "K6"}}, differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("edit", {"path": "s.txt", "edits": [{"oldText": "k7", "newText": "K7"}]}, differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("edit", {"filePath": "s.txt", "edits": [{"oldString": "k8", "newString": "K8", "replaceAll": True}]},
         differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("write", {"path": "w1.txt", "content": "one\ntwo\n"}, differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("write", {"filePath": "w2.txt", "content": "x\n"}, differs={"ask": SHOWN, "tui": SHOWN}),
    Cell("read", {"path": "w1.txt", "offset": "2"}, differs={"ask": SHOWN, "tui": SHOWN}),
    # 读不懂的照旧报错（两边一样）：同一格标准名、别名都写了，还原不了的字，缺字段。
    # 全屏：发行版前面几步的标题里没有文件名（没有「 · 」），切格时那几行不算，后面几格对不上位置；结果的字两边一样。
    Cell("edit", {"file_path": "s.txt", "old_string": "K1", "new_string": "x", "replace_all": "yes"}, differs={"tui": SHIFT}),
    Cell("edit", {"file_path": "s.txt", "edits": [{"old_string": "K1", "oldText": "K1", "new_string": "x"}]},
         differs={"tui": SHIFT}),
    Cell("edit", {"path": "s.txt", "edits": {"old_string": "K1"}}, differs={"tui": SHIFT}),
    Cell("read", {"file_path": "s.txt"}, differs={"ask": FIXED, "tui": FIXED}),
]

# 整组记过的不同（`整组`、`整屏`、`最后一次请求` 这几格：里面带着上面那几格的结果）。
GROUP_DIFFERS = {"shapes": {"ask": {"整组": FIXED, "最后一次请求": FIXED}, "tui": {"整屏": FIXED}},
                 # 这三组里有别名的那几格：`ask` 标准错误上那一行带上了文件名（整组那一格里带着）。
                 "read-paths": {"ask": {"整组": SHOWN}},
                 # 这两组里有没读过就盖的格子（帮手八十五）：整组、最后一次请求、整屏里都带着那几格的结果和没写成的文件。
                 "write": {"ask": {"整组": SHOWN + "；" + UNREAD, "最后一次请求": UNREAD}, "tui": {"整屏": UNREAD}},
                 "seen": {"ask": {"整组": UNREAD, "最后一次请求": UNREAD}, "tui": {"整屏": UNREAD}},
                 # 最后一次请求里带着上面两格（`edits` 是空的）的结果（帮手六十）。
                 "edit": {"ask": {"整组": SHOWN, "最后一次请求": MISSING}}}

# 要配假 MCP 服务的几组。
MCP_GROUPS = {"mcp"}


def number(groups):
    for g, cells in groups.items():
        for k, c in enumerate(cells):
            c.cid = f"c{k + 1:03d}"


number(GROUPS)


# ---------------------------------------------------------------- 跑

def config(url, driver, sees, mcp=None):
    inputs = 'inputs = ["text", "image"]' if sees else 'inputs = ["text"]'
    text = (f'[providers.fake]\ndriver = "{driver}"\nbase_url = "{url}"\nkey = {{ env = "LITEMIYU_TEST_KEY" }}\n\n'
            f'[providers.fake.models."m1"]\nwindow = 400000\n{inputs}\n\n[models]\nchat = "fake/m1"\n\n'
            '[tui]\nkeys = "arrows"\n'
            # 只开 `read` 的预设（`--preset ro`）：没选它的时候什么都不变。
            '\n[presets.ro]\nunlisted = "off"\n\n[presets.ro.features]\nread = true\n')
    if mcp:
        text += f'\n[mcp.fake]\ncommand = ["/usr/bin/python3", "-I", {json.dumps(mcp)}]\n'
    return text


def setup(ctx, server, group, driver, sees):
    mcp = None
    if group in MCP_GROUPS:
        mcp = os.path.join(ctx.root, "mcp_server.py")
        with open(mcp, "w") as f:
            f.write(MCP_SERVER)
    with open(os.path.join(ctx.data, "config", "config.toml"), "w") as f:
        f.write(config(server.url, driver, sees, mcp))


def norm(text, ctx):
    text = text.replace(ctx.work, "<WORK>").replace(ctx.data, "<DATA>").replace(ctx.home, "<HOME>")
    text = text.replace(ctx.root, "<ROOT>")
    text = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", "<ID>", text)
    text = re.sub(r'(time=\\?")[^"\\]*(\\?")', r"\1<T>\2", text)
    text = re.sub(r"\b20\d\d-\d\d-\d\d[ T]\d\d:\d\d(:\d\d)?\b", "<DATETIME>", text)
    text = re.sub(r"(Mon|Tue|Wed|Thu|Fri|Sat|Sun) 20\d\d-\d\d-\d\d \d\d:\d\d–\d\d:\d\d", "<SLOT>", text)
    text = re.sub(r"\b\d+(\.\d+)? ?(ms|s|秒|毫秒)\b", "<DUR>", text)
    text = re.sub(r"\b\d\d:\d\d(:\d\d)?\b", "<HH:MM>", text)
    return text


def tree(ctx):
    out = []
    for dp, dn, fn in os.walk(ctx.work):
        dn.sort()
        if os.path.basename(dp) == "bigdir":
            continue
        for f in sorted(fn + [d for d in dn if os.path.islink(os.path.join(dp, d))]):
            p = os.path.join(dp, f)
            rel = os.path.relpath(p, ctx.work)
            mode = oct(os.lstat(p).st_mode & 0o777)
            if os.path.islink(p):
                out.append(f"{rel} -> {os.readlink(p)}")
            elif os.path.isfile(p):
                try:
                    with open(p, "rb") as fh:
                        digest = hashlib.sha256(fh.read()).hexdigest()[:12]
                except OSError:
                    digest = "(unreadable)"
                out.append(f"{rel} {mode} {digest}")
            elif not os.path.isdir(p):
                out.append(f"{rel} {mode} (special)")
    return out


def results_chat(body):
    msgs = json.loads(body)["messages"]
    out, at = {}, None
    for m in msgs:
        if m.get("role") == "tool":
            at = m.get("tool_call_id")
            out[at] = [j(m.get("content"))]
        elif m.get("role") == "user" and at is not None:
            out[at].append("user: " + j(m.get("content")))
            at = None
        else:
            at = None
    return out


def results_anthropic(body):
    out = {}
    for m in json.loads(body)["messages"]:
        if m.get("role") != "user" or not isinstance(m.get("content"), list):
            continue
        for b in m["content"]:
            if b.get("type") == "tool_result":
                out[b["tool_use_id"]] = [j({k: v for k, v in b.items() if k != "tool_use_id"})]
    return out


def results_responses(body):
    out = {}
    for item in json.loads(body)["input"]:
        if item.get("type") == "function_call_output":
            out[item["call_id"]] = [j(item.get("output"))]
    return out


RESULTS = {"openai-chat": results_chat, "anthropic": results_anthropic, "openai-responses": results_responses}


def short_images(text):
    """base64 的图写成长度和摘要，免得一格好几 MB。"""
    return re.sub(r"(base64,|\"data\":\")([A-Za-z0-9+/=]{64,})",
                  lambda m: f"{m.group(1)}<{len(m.group(2))} 字 {hashlib.sha256(m.group(2).encode()).hexdigest()[:12]}>",
                  text)


# 另加的 `ask` 参数（`--mode ask` 才用）：`{url}` 换成假模型的地址。`--rescue` 跑应急模式，`--preset` 跑带预设的。
EXTRA = []


def run_ask(prog, group, cells, tmp, driver, sees):
    ctx = Ctx(tmp)
    fixture(ctx)
    server = Server(driver, cells, ctx)
    setup(ctx, server, group, driver, sees)
    code, out, err = [], "", ""
    for turn in range(1 + sum(1 for c in cells if c.name == "<turn>")):
        more = ["-c"] if turn else []
        try:
            extra = [a.replace("{url}", server.url) for a in EXTRA] if not turn else []
            p = subprocess.run([prog, "ask", "--yes", "--max-steps", "500", *more, *extra, "go"], env=ctx.env(), cwd=ctx.work,
                               capture_output=True, timeout=300)
            code.append(p.returncode)
            out += p.stdout.decode("utf-8", "replace")
            err += p.stderr.decode("utf-8", "replace")
        except subprocess.TimeoutExpired as ex:
            code.append("timeout")
            err += repr(ex)
    server.stop()
    bodies = [short_images(norm(b, ctx)) for b in server.bodies]
    files = tree(ctx)
    ctx.drop()
    cellsout = {}
    last = bodies[-1] if bodies else "{}"
    try:
        found = RESULTS[driver](last)
    except (ValueError, KeyError):
        found = {}
    # `ask` 在标准错误上一步一行（「→ 读取 a.txt · 3 行」，接着的几行缩进的也算这一步）：照先后分给每一格。
    steps, cur = [], None
    for line in norm(err, ctx).split("\n"):
        if line[:2] in ("→ ", "← ", "! ", "$ ", "· ", "⚙ "):
            cur = None if line.startswith("· ") else [line]
            if cur is not None:
                steps.append(cur)
        elif cur is not None:
            cur.append(line)
    steps = [s[:max(i for i, x in enumerate(s) if x.strip() or i == 0) + 1] for s in steps]
    real = [c for c in cells if c.name != "<turn>"]
    for k, c in enumerate(real):
        shown = "\n".join(steps[k]) if k < len(steps) else "（标准错误里没有这一步）"
        cellsout[c.cid] = "\n".join(found.get(c.cid, ["（最后一次请求里没有这一格的结果）"]) + ["界面：" + shown])
    whole = "\n".join([f"退出码 {code}", f"请求 {len(bodies)} 次", "--- 标准输出", norm(out, ctx), "--- 标准错误",
                       norm(err, ctx), "--- 工作目录", *files])
    cellsout["整组"] = whole
    cellsout["最后一次请求"] = last
    return cellsout


def run_tui(prog, group, cells, tmp, driver, sees, rows=400, cols=120):
    ctx = Ctx(tmp)
    fixture(ctx)
    server = Server(driver, cells, ctx)
    setup(ctx, server, group, driver, sees)
    screen = vt.Screen(rows, cols)
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(ctx.work)
        os.execve(prog, [prog], ctx.env())
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def pump(secs):
        end = time.time() + secs
        while True:
            r, _, _ = select.select([fd], [], [], max(0.0, min(end - time.time(), 0.05)))
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    chunk = b""
                if not chunk:
                    return False
                screen.feed(chunk)
                answers(chunk)
            if time.time() >= end:
                return True

    def answers(chunk):
        # 问光标位置、问颜色的照一个普通终端答。
        if b"\x1b[6n" in chunk:
            os.write(fd, b"\x1b[1;1R")
        if b"\x1b]11;?" in chunk:
            os.write(fd, b"\x1b]11;rgb:0000/0000/0000\x1b\\")
        if b"\x1b]10;?" in chunk:
            os.write(fd, b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\")
        if b"\x1b[c" in chunk:
            os.write(fd, b"\x1b[?62;22c")

    def wait(cond, secs):
        end = time.time() + secs
        while time.time() < end:
            if cond():
                return True
            if not pump(0.1):
                return False
        return False

    ok = wait(lambda: "❯" in screen.text(), 20)
    # 每一轮说一句 `go`，等到这一轮的最后一个请求（下一格是 `<turn>` 的那一个，或者全部交完以后的那一个）。
    ends = [k for k, c in enumerate(cells) if c.name == "<turn>"] + [len(cells)]
    for end in ends if ok else []:
        os.write(fd, b"go")
        pump(0.3)
        os.write(fd, b"\r")
        # 等到这一轮的最后一个请求；20 秒没有新的请求（出错停下了）就不等了。
        last = [len(server.bodies), time.time()]

        def moved():
            if len(server.bodies) != last[0]:
                last[:] = [len(server.bodies), time.time()]
            return len(server.bodies) > end or time.time() - last[1] > 20
        wait(moved, 300)
        pump(1.5)
    # 收起来的「Used N tools」一行一行点开（从下往上点，点开的不再点），看每一步的样子。
    clicked = 0
    while ok:
        rows = [i for i, line in enumerate(screen.text().split("\n")) if re.match(r"^\s*(Used|用了) ", line)]
        if len(rows) <= clicked:
            break
        y = rows[len(rows) - 1 - clicked] + 1
        os.write(fd, f"\x1b[<0;11;{y}M\x1b[<0;11;{y}m".encode())
        clicked += 1
        pump(1.5)
    text = norm(screen.text(), ctx)
    try:
        os.write(fd, b"\x04")
        pump(1.0)
    except OSError:
        pass
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    try:
        os.waitpid(pid, 0)
    except ChildProcessError:
        pass
    try:
        os.close(fd)
    except OSError:
        pass
    server.stop()
    bodies = [short_images(norm(b, ctx)) for b in server.bodies]
    ctx.drop()
    # 屏幕上每一步的样子，连同最后一次请求里给模型的那一格结果（同 `ask` 模式）。
    shown = split_steps(text, cells)
    try:
        found = RESULTS[driver](bodies[-1]) if bodies else {}
    except (ValueError, KeyError):
        found = {}
    for c in cells:
        if c.name != "<turn>":
            got = "\n".join(found.get(c.cid, ["（最后一次请求里没有这一格的结果）"]))
            shown[c.cid] = got + "\n界面：" + shown.get(c.cid, "")
    return shown


def split_steps(text, cells):
    """屏幕切成一步一格：点开的「Used N tools」下面每一步一行（`<符号> 读取 · a.txt · 3 行`），照先后分给每一格；右边的侧边栏
    切掉（照正文那一栏的宽度）。"""
    cells = [c for c in cells if c.name != "<turn>"]
    lines = [re.sub(r"\s*│[^│]*$", "", line[:84]).rstrip() for line in text.split("\n")]
    steps = [line.strip() for line in lines
             if re.match(r"^\s{2,}\S", line) and " · " in line and not re.match(r"^\s*(Used|用了|▣) ", line.strip() + " ")
             and not line.strip().startswith(("Used ", "▣", "m1 "))]
    out = {}
    for k, c in enumerate(cells):
        out[c.cid] = steps[k] if k < len(steps) else "（屏幕上没找到这一步）"
    out["整屏"] = text.rstrip()
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--new", required=True)
    ap.add_argument("--old", default="/usr/bin/litemiyu")
    ap.add_argument("--out", required=True)
    ap.add_argument("--mode", default="ask", choices=["ask", "tui", "both"])
    ap.add_argument("--tmp", default=os.path.expanduser("~/.cache/litemiyu-toolcmp"))
    ap.add_argument("--driver", default="openai-chat", choices=list(RESULTS))
    ap.add_argument("--blind", action="store_true", help="模型看不了图（配置里 inputs 只写 text）")
    ap.add_argument("--rescue", action="store_true", help="应急模式（`ask --rescue`，什么都不写盘）")
    ap.add_argument("--preset", help="新会话用这个预设（`ask --preset`）")
    ap.add_argument("groups", nargs="*")
    a = ap.parse_args()
    if a.rescue:
        EXTRA.extend(["--rescue", "--base-url", "{url}", "--model", "m1", "--api", a.driver])
    if a.preset:
        EXTRA.extend(["--preset", a.preset])
    a.new, a.old = os.path.abspath(a.new), os.path.abspath(a.old)
    os.makedirs(a.tmp, exist_ok=True)
    modes = ["ask", "tui"] if a.mode == "both" else [a.mode]
    total = differ = 0
    lines = []
    for mode in modes:
        out = os.path.join(a.out, mode)
        os.makedirs(out, exist_ok=True)
        for g, cells in GROUPS.items():
            if a.groups and g not in a.groups:
                continue
            runner = run_ask if mode == "ask" else run_tui
            got = {tag: runner(prog, g, cells, a.tmp, a.driver, not a.blind) for tag, prog in (("new", a.new), ("old", a.old))}
            keys = [c.cid for c in cells if c.name != "<turn>"] + [k for k in got["old"] if not k.startswith("c")]
            label = {c.cid: c.label() for c in cells}
            differs = {c.cid: c.differs[mode] for c in cells if mode in c.differs}
            differs.update(GROUP_DIFFERS.get(g, {}).get(mode, {}))
            bad = []
            noted = []
            for tag in ("new", "old"):
                with open(os.path.join(out, f"{g}.{tag}.txt"), "w") as f:
                    for k in keys:
                        f.write(f"=== {k} {label.get(k, '')}\n{got[tag].get(k, '')}\n")
            diff = []
            for k in keys:
                same = got["new"].get(k) == got["old"].get(k)
                if k in differs:
                    if same:
                        bad.append(k)
                        diff.append(f"=== {k} {label.get(k, '')}\n（记过不同、这回却一样：{differs[k]}）")
                    else:
                        noted.append(k)
                        diff.append(f"=== {k} {label.get(k, '')}\n（记过的不同：{differs[k]}）")
                        diff.extend(difflib.unified_diff((got["old"].get(k) or "").split("\n"),
                                                         (got["new"].get(k) or "").split("\n"),
                                                         "发行版", "新程序", lineterm="", n=2))
                    continue
                if not same:
                    bad.append(k)
                    diff.append(f"=== {k} {label.get(k, '')}")
                    diff.extend(difflib.unified_diff((got["old"].get(k) or "").split("\n"),
                                                     (got["new"].get(k) or "").split("\n"),
                                                     "发行版", "新程序", lineterm="", n=2))
            path = os.path.join(out, f"{g}.diff")
            if diff:
                with open(path, "w") as f:
                    f.write("\n".join(diff) + "\n")
            elif os.path.exists(path):
                os.remove(path)
            n = len([k for k in keys if k.startswith("c")])
            nb = len([k for k in bad if k.startswith("c")])
            total += n
            differ += nb
            line = (f"{mode} {g}: {n} 格，{nb} 格不一样" + (f"（另有 {', '.join(k for k in bad if not k.startswith('c'))}）"
                                                       if any(not k.startswith("c") for k in bad) else "")
                    + (f"：{' '.join(k for k in bad if k.startswith('c'))}" if nb else "")
                    + (f"；记过的不同 {len(noted)} 格：{' '.join(noted)}" if noted else ""))
            print(line, flush=True)
            lines.append(line)
    lines.append(f"合计 {total} 格，{differ} 格不一样")
    print(lines[-1])
    with open(os.path.join(a.out, "summary.txt"), "w") as f:
        f.write(f"driver={a.driver} blind={a.blind}\n" + "\n".join(lines) + "\n")
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
