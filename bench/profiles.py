#!/usr/bin/env python3
"""出厂档案逐家对发行版（2026-11-27 帮手四十三）：`resources/models/profiles.toml` 里每一家（连同 opencode 那几家走另两种接口的
写法），用两个程序各跑同一个 `ask` 场景，比发给假模型的请求头、请求体、路径。

    profiles.py <新程序> [<发行版>]     # 发行版默认 /usr/bin/litemiyu

每一家：配置里只写那一家的编号、`base_url` 指着本机的明文假服务器、`key` 照环境变量；`ask` 说一句、`-c` 再说一句（第一句回一段
带 `reasoning_content` 的思考）；走 Anthropic、Responses 接口的，假服务器回 400（不重试），只比头一个请求。数据目录、家目录、
`XDG_*`、工作目录都在 `~/.cache/litemiyu-try/runs/` 下的临时目录里，两边的配置目录各放一份空的 `prompt.md`。比之前去掉每次
不同的值：临时目录、会话编号、时刻、`Host` 的端口、`Content-Length`；opencode 的会话头照会话编号算回来再比（同旧程序的算法）。
只用标准库，不连外网。
"""

import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import noclip  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
DONE = '{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":120,"completion_tokens":12}}'


def sse(*deltas):
    events = [json.dumps({"choices": [{"index": 0, "delta": d, "finish_reason": None}]}, ensure_ascii=False)
              for d in deltas]
    return "".join(f"data: {e}\n\n" for e in events + [DONE]) + "data: [DONE]\n\n"


class Fake:
    """本机的明文假服务器：POST 照先后回 `replies`（`int` 是报错的状态码），记下路径、头、体。"""

    def __init__(self, replies):
        self.replies, self.seen = list(replies), []
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):  # noqa: N802（标准库的名字）
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()

            def do_POST(self):  # noqa: N802
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                outer.seen.append((self.path, [(k.lower(), v) for k, v in self.headers.items()], body.decode()))
                reply = outer.replies.pop(0) if outer.replies else sse({"content": "（没有了）"})
                if isinstance(reply, int):
                    data = b'{"error":{"message":"bad"}}'
                    self.send_response(reply)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                    return
                data = reply.encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *_args):
                pass

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}/v1"
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def stop(self):
        self.httpd.shutdown()
        self.httpd.server_close()


def digest(seed):
    """同旧程序 `lm-kernel/src/models/headers.rs` 的 `digest`。"""
    hexs = seed.replace("-", "")
    ms = 1_767_225_600_000
    if len(seed) == 36 and len(hexs) == 32 and hexs[12] == "7":
        try:
            ms = int(hexs[:12], 16)
        except ValueError:
            pass
    return f"{(~(ms * 0x1000)) & 0xFFFFFFFFFFFF:012x}" + hashlib.sha256(seed.encode()).hexdigest()[:14]


def profiles(repo):
    """档案里有哪几家（只认 `[providers.<编号>]` 的表头）。"""
    text = open(os.path.join(repo, "resources", "models", "profiles.toml"), encoding="utf-8").read()
    return re.findall(r"^\[providers\.([A-Za-z0-9_-]+)\]", text, re.M)


def cases(repo):
    """每一家一个场景；opencode 那几家另走 Anthropic、Responses 的各一个。交回 (名字, 编号, 写的驱动)。"""
    out = []
    for p in profiles(repo):
        out.append((p, p, None))
        if p.startswith("opencode"):
            out += [(f"{p}-anthropic", p, "anthropic"), (f"{p}-responses", p, "openai-responses")]
    return out


def run(prog, provider, driver):
    root = tempfile.mkdtemp(prefix="lm2-profiles-", dir=ROOT)
    try:
        chat = driver in (None, "openai-chat") and provider not in ("anthropic", "openai")
        replies = [sse({"reasoning_content": "想"}, {"content": "一"}), sse({"content": "二"})] if chat else [400]
        fake = Fake(replies)
        data, home, work = (os.path.join(root, d) for d in ("litemiyu", "home", "work"))
        os.makedirs(os.path.join(data, "config"))
        os.makedirs(work)
        with open(os.path.join(root, ".git"), "w") as f:
            f.write("gitdir: /nonexistent/profiles\n")
        open(os.path.join(data, "config", "prompt.md"), "w").close()
        drv = f'driver = "{driver}"\n' if driver else ""
        with open(os.path.join(data, "config", "config.toml"), "w") as f:
            f.write(f'[providers.{provider}]\n{drv}base_url = "{fake.url}"\nkey = {{ env = "LITEMIYU_TEST_KEY" }}\n\n'
                    f'[providers.{provider}.models."m1"]\n\n[models]\nchat = "{provider}/m1"\n')
        env = {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "TZ": "UTC", "LITEMIYU_TEST_KEY": "sk-test",
               "LITEMIYU_CATALOG_UPDATE": "false", "LITEMIYU_HOME": data, "HOME": home,
               "XDG_RUNTIME_DIR": os.path.join(root, "run")}
        for key, sub in (("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"),
                         ("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state")):
            env[key] = os.path.join(home, sub)
            os.makedirs(env[key], exist_ok=True)
        os.makedirs(env["XDG_RUNTIME_DIR"], mode=0o700)
        noclip.env(env)
        codes = []
        for words in (["第一句"], ["-c", "第二句"])[: 2 if chat else 1]:
            p = subprocess.run([prog, "ask", *words], env=env, cwd=work, capture_output=True, timeout=60)
            codes.append(p.returncode)
        fake.stop()
        sessions = os.path.join(data, "data", "sessions")
        ids = sorted(os.listdir(sessions)) if os.path.isdir(sessions) else []
        return codes, [norm(seen, root, ids) for seen in fake.seen]
    finally:
        shutil.rmtree(root, ignore_errors=True)


def norm(seen, root, ids):
    path, heads, body = seen
    named = {digest(s): f"<摘要:{n}>" for n, s in enumerate(ids)}
    lines = [f"POST {path}"]
    for k, v in sorted(heads):
        if k in ("host", "content-length", "connection"):
            continue
        for d, name in named.items():
            v = v.replace(d, name)
        lines.append(f"{k}: {v}")
    body = body.replace(root, "<ROOT>")
    body = re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", "<ID>", body)
    body = re.sub(r'time=\\"[^"\\]*\\"', 'time=\\"<T>\\"', body)
    body = body.replace("2026.11.2", "<版本>")
    return "\n".join(lines) + "\n" + body


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    new = os.path.abspath(sys.argv[1])
    rel = sys.argv[2] if len(sys.argv) > 2 else "/usr/bin/litemiyu"
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    os.makedirs(ROOT, exist_ok=True)
    same = 0
    for name, provider, driver in cases(repo):
        a, b = run(new, provider, driver), run(rel, provider, driver)
        ok = a == b
        same += ok
        print(f"{name}: {'一样' if ok else '不一样'}（请求 新 {len(a[1])} / 发行版 {len(b[1])}，退出码 {a[0]} / {b[0]}）",
              flush=True)
        if not ok:
            import difflib
            for x, y in zip(b[1], a[1]):
                for line in difflib.unified_diff(x.splitlines(), y.splitlines(), "发行版", "新程序", lineterm="", n=0):
                    print("    " + line[:300])
    print(f"一共 {len(cases(repo))} 家，一样的 {same} 家")


if __name__ == "__main__":
    main()
