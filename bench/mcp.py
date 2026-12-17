#!/usr/bin/env python3
"""量配了一个标准输入输出的 MCP 服务以后全屏界面的 RSS（照帮手十八的 `h18/compare/mcp_rss.py` 搬进来）。

    mcp.py <程序> [--runs 3]

量法同 `redlines.py` 的第 2 条：程序照给的路径原地起（套 `systemd-run --scope`，不许换出），数据目录、家目录、工作目录在
`~/.cache/litemiyu-try/runs/` 下的临时目录里，连本机的 HTTPS 假服务器，缓存里有模型目录。三种各量 `runs` 次取中位数：

- 没配：同第 2 条，说一句「你好」以后闲下来；
- 配了：配置里加一个 `[mcp.bench]`（`fake_mcp.sh`），说一句「你好」以后闲下来（第一个回合读配置，服务在后台起一次、列工具）；
- 调一次：配了，说一句「你好」，再说 `fake_model.MCP_CALL`（假模型回一次 `shell` 调用，跑 `tool bench.echo`，经命令调
  `mcp__bench__echo`；2026-12-14 CT-3d 以前是原生的调用，CT-3 起 MCP 的工具只经命令调），回完闲下来。核对服务真的收到了调用。
"""

import argparse
import os
import statistics
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import redlines  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")


def say(fd, text, requests=1):
    """说一句，等假服务器收到 `requests` 个新的请求，再闲 3 秒（同 `redlines.start`）。"""
    served = fake_model.served()
    os.write(fd, text.encode())
    pty_run.pump(fd, 0.3)
    os.write(fd, b"\r")
    for _ in range(200):
        pty_run.pump(fd, 0.1)
        if fake_model.served() >= served + requests:
            break
    pty_run.pump(fd, 3.0)


def one(binary, kind):
    """量一次：交回 (RSS kB, 线程数)。"""
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="lm2-mcp-", dir=ROOT) as root:
        url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
        data = os.path.join(root, "data")
        env = fake_model.home(data, url, trusted, fake_model.generated())
        seen = os.path.join(root, "seen")
        if kind != "没配":
            fake_model.add_mcp(data, seen)
        work = os.path.join(root, "work")
        os.makedirs(work, exist_ok=True)
        pid, fd = pty_run.spawn([binary], env, host=redlines.HOST, cwd=work)
        try:
            pty_run.pump(fd, 1.5)
            say(fd, "你好")
            if kind == "调一次":
                say(fd, fake_model.MCP_CALL, requests=2)
                called = os.path.exists(seen) and '"tools/call"' in open(seen).read()
                if not called:
                    raise SystemExit("假 MCP 服务没收到调用")
            target = realuse.target_pid(pid, os.path.basename(binary))
            rss = realuse.memory(target, binary)["rss_kb"]
            return rss, len(os.listdir(f"/proc/{target}/task"))
        finally:
            pty_run.kill(pid, fd)


def main():
    parser = argparse.ArgumentParser(description="量配了 MCP 服务以后的 RSS")
    parser.add_argument("binary")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    for kind in ("没配", "配了", "调一次"):
        got = [one(binary, kind) for _ in range(args.runs)]
        rss = [r[0] for r in got]
        print(f"{kind}：RSS {statistics.median(rss):.0f} kB（{rss}），线程 {[r[1] for r in got]}", flush=True)


if __name__ == "__main__":
    main()
