#!/usr/bin/env python3
"""量 `litemiyu acp` 的内存（阶段 3，ACP 甲）：像编辑器那样从标准输入发 JSON-RPC，量三个时刻的 RSS，每个三次取中位数。

    acp.py <程序> [--runs 3] [--settle 2]

量法同 `redlines.py` 的第 1、2 条：程序照给的路径原地起（套 `systemd-run --scope`，不许换出），数据目录、家目录、工作目录在
`~/.cache/litemiyu-try/runs/` 下的临时目录里，连本机的 HTTPS 假服务器，缓存里有模型目录（`catalog.py` 造的那一份）。

- 起来：握过手（`initialize`）、闲 `settle` 秒；
- 开了会话：`session/new` 回了、闲 `settle` 秒；
- 说一句：`session/prompt`「你好」答完了（回了 `end_turn`）、闲 `settle` 秒（和全屏的第 2 条对照）。
"""

import argparse
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402

HOST = ["systemd-run", "--user", "--scope", "-q", "-p", "MemorySwapMax=0"]
ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")


class Editor:
    """当编辑器的那一头：一行一条写进标准输入，另一条线程读标准输出。"""

    def __init__(self, binary, env, cwd):
        # 同 `pty_run.spawn`：被测程序从空环境起，拿量尺新建的运行时目录；套的 `systemd-run` 拿宿主连 systemd 要的那两样。
        self.runtime = pty_run.runtime_dir()
        environ = pty_run.environment({"XDG_RUNTIME_DIR": self.runtime, **env})
        outer = [f"{key}={os.environ[key]}" for key in pty_run.HOST if key in os.environ]
        inner = ["env", "-u", "DBUS_SESSION_BUS_ADDRESS", f"XDG_RUNTIME_DIR={self.runtime}"]
        argv = ["env", *outer, *HOST, *inner, binary, "acp"]
        self.proc = subprocess.Popen(argv, env=environ, cwd=cwd, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.lines = []
        self.cond = threading.Condition()
        self.next = 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.proc.stdout:
            with self.cond:
                self.lines.append(json.loads(line))
                self.cond.notify_all()

    def request(self, method, params, timeout=60.0):
        """发一个请求，等到它的回答（路上的通知不管）。"""
        self.next += 1
        rid = self.next
        self.proc.stdin.write((json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}) + "\n").encode())
        self.proc.stdin.flush()
        end = time.monotonic() + timeout
        with self.cond:
            while True:
                for msg in self.lines:
                    if msg.get("id") == rid and "method" not in msg:
                        return msg
                left = end - time.monotonic()
                if left <= 0:
                    raise SystemExit(f"等不到 {method} 的回答")
                self.cond.wait(left)

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(30)
        except subprocess.TimeoutExpired:
            self.proc.kill()
        shutil.rmtree(self.runtime, ignore_errors=True)


def once(binary, settle):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="lm2-acp-", dir=ROOT) as root:
        url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
        env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
        work = os.path.join(root, "work")
        os.makedirs(work, exist_ok=True)
        editor = Editor(binary, env, work)
        try:
            pid = None
            for _ in range(100):
                pid = realuse.target_pid(editor.proc.pid, os.path.basename(binary)[:15])
                if pid:
                    break
                time.sleep(0.02)
            got = {}
            editor.request("initialize", {"protocolVersion": 1, "clientCapabilities": {}})
            time.sleep(settle)
            got["起来"] = realuse.memory(pid, binary)
            made = editor.request("session/new", {"cwd": work, "mcpServers": []})
            session = made["result"]["sessionId"]
            time.sleep(settle)
            got["开了会话"] = realuse.memory(pid, binary)
            done = editor.request("session/prompt", {"sessionId": session, "prompt": [{"type": "text", "text": "你好"}]})
            if done.get("result", {}).get("stopReason") != "end_turn":
                raise SystemExit(f"这一句没答完：{done}")
            time.sleep(settle)
            got["说一句"] = realuse.memory(pid, binary)
            return got
        finally:
            editor.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--settle", type=float, default=2.0)
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    runs = [once(binary, args.settle) for _ in range(args.runs)]
    print(f"{'时刻':<8} {'RSS':>6} {'代码':>6} {'只读数据':>8} {'堆和匿名':>8} {'最高':>6}  (kB，{args.runs} 次的中位数；RSS 各次)")
    for when in runs[0]:
        med = lambda f: statistics.median(f(r[when]) for r in runs)  # noqa: E731
        each = [r[when]["rss_kb"] for r in runs]
        part = lambda m, *ks: sum(m["parts_kb"][k] for k in ks)  # noqa: E731
        print(f"{when:<8} {med(lambda m: m['rss_kb']):>6.0f} {med(lambda m: part(m, 'code')):>6.0f} "
              f"{med(lambda m: part(m, 'rodata')):>8.0f} {med(lambda m: part(m, 'heap', 'anon')):>8.0f} "
              f"{med(lambda m: m['hwm_kb']):>6.0f}  {each}")


if __name__ == "__main__":
    main()
