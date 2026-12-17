#!/usr/bin/env python3
"""量 shell 集成（`litemiyu shellhook`，阶段 3 的 P17）里 LiteMiyu 自己那几个进程的内存（照 `mcp.py`）。

    shellhook.py <程序> [--runs 3]

shell 集成平时没有常驻的进程：说一句时脚本起 `shellhook say`（前台，管终端），它再起 `shellhook worker`（后台，拿着会话、跑一轮、
印回答），答完两个都退出（等后台命令、循环时后台的那个留下来，新主干还没有这两样：P2、P6）。所以量的是这几样：

- 起来闲着：在新的终端里打 `/model`，后台的进程开好选择框、等按键（还没开会话、没发请求），闲 2 秒，量它的 RSS；
- 说一句以后闲着：说「你好」，假模型回完那一句话、接着跑一条前台命令（`sleep`，[`HOLD`]），后台的进程印完回答、等着命令跑完
  （连过 HTTPS、流式收过回答、排过 Markdown），闲 2 秒，量它的 RSS（2026-12-14 CT-3d：原来是接着问一个问题、开着提问的抽屉
  等人答，CT-3 删了 `ask_user`）；
- 说一句「你好」：后台的进程从起来到退出的最高点（`VmHWM`，退出前最后读到的一次）和前台那个进程的 RSS。

量法同 `redlines.py` 的第 2 条：程序照给的路径原地起（套 `systemd-run --scope`，不许换出），数据目录、家目录、工作目录在
`~/.cache/litemiyu-try/runs/` 下的临时目录里，连本机的 HTTPS 假服务器（`fake_model.start_tls`），缓存里有模型目录。前台照脚本那样
起：`/bin/sh -c 'printf … | 程序 shellhook say --shell bash --shell-pid $$ --terminal <记号>'`。各量 `runs` 次取中位数。
"""

import argparse
import json
import os
import statistics
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import redlines  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")

# 说这句话的：假模型照常回 `fake_model.ANSWER`，接着跑一条前台命令 [`HOLD`]（后台的进程印完回答、等着命令跑完，量「说一句以后
# 闲着」；命令跑完，假模型照原样再回一句，这一轮了结）。名字沿用原来问问题那一种的。
ASKED = "你好"
HOLD = {"command": "sleep 8", "description": "等一会儿"}
_plain = fake_model._stream  # noqa: SLF001（借假模型的写法，只在这一种话上另回）


def _stream(request=b""):
    """[`ASKED`] 那一种：先说 `fake_model.ANSWER`，再调 `shell` 跑 [`HOLD`]；命令跑完的（最后一条是工具结果）和别的照假模型原样回。"""
    if not ASK[0] or not fake_model._last_said(request, ASKED):  # noqa: SLF001
        return _plain(request)
    events = [{"choices": [{"index": 0, "delta": {"role": "assistant", "content": piece}, "finish_reason": None}]}
              for piece in fake_model.ANSWER]
    events += fake_model._call("shell", HOLD)  # noqa: SLF001
    body = "".join(f"data: {json.dumps(event, ensure_ascii=False)}\n\n" for event in events)
    return (body + "data: [DONE]\n\n").encode()


ASK = [False]
fake_model._stream = _stream  # noqa: SLF001


def status(pid, key):
    """`/proc/<pid>/status` 里 `key` 那一格（kB）；进程不在了的是 `None`。"""
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith(key + ":"):
                    return int(line.split()[1])
    except OSError:
        return None
    return None


def children(pid):
    """`pid` 底下的全部进程（深度优先）。"""
    out, todo = [], [pid]
    while todo:
        at = todo.pop()
        try:
            for task in os.listdir(f"/proc/{at}/task"):
                with open(f"/proc/{at}/task/{task}/children") as f:
                    kids = [int(x) for x in f.read().split()]
                out += kids
                todo += kids
        except OSError:
            continue
    return out


def zombie(pid):
    """进程 `pid` 已经退出、还没收尸（或者不在了）。"""
    try:
        with open(f"/proc/{pid}/stat") as f:
            return f.read().rsplit(")", 1)[1].split()[0] == "Z"
    except OSError:
        return True


def args_of(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            return f.read().replace(b"\0", b" ").decode("utf-8", "replace")
    except OSError:
        return ""


def find(root_pid, word):
    """`root_pid` 底下命令行里带着 `shellhook <word>` 的那个进程；没有的是 `None`。"""
    for pid in children(root_pid):
        if f"shellhook {word} " in args_of(pid) and not args_of(pid).startswith("/bin/sh"):
            return pid
    return None


def one(binary, kind):
    """量一次，交回 {名字: kB}。"""
    os.makedirs(ROOT, exist_ok=True)
    # 删临时目录以前等后台的进程退出（下面 `finally`）；它退出前还会写这个终端的记录（`state/shellhook/`），撞上了照样删干净。
    with tempfile.TemporaryDirectory(prefix="lm2-shellhook-", dir=ROOT, ignore_cleanup_errors=True) as root:
        url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
        env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
        work = os.path.join(root, "work")
        os.makedirs(work, exist_ok=True)
        said = {"闲着": "/model", "说一句以后": ASKED, "说一句": ASKED}[kind]
        ASK[0] = kind == "说一句以后"
        env = {**env, "MESSAGE": said, "PROGRAM": binary}
        script = (f'printf \'%s\' "$MESSAGE" | "$PROGRAM" shellhook say --shell bash --shell-pid $$ '
                  f"--terminal {os.getpid()}-{kind.encode().hex()}")
        served = fake_model.served()
        pid, fd = pty_run.spawn(["/bin/sh", "-c", script], env, host=redlines.HOST, cwd=work)
        try:
            front = worker = None
            end = time.monotonic() + 30
            while (front is None or worker is None) and time.monotonic() < end:
                pty_run.pump(fd, 0.01)
                front, worker = front or find(pid, "say"), worker or find(pid, "worker")
            if worker is None:
                raise SystemExit(f"{kind}：后台的进程没起来")
            if kind == "说一句":
                # 退出前最后读到的那一次 VmHWM（读得越勤越准，程序退出前那一小段长不了多少）。
                peak = front_rss = 0
                while True:
                    got = status(worker, "VmHWM")
                    front_rss = status(front, "VmRSS") or front_rss
                    if got is None or zombie(worker):
                        break
                    peak = got
                    pty_run.pump(fd, 0.002)
                if fake_model.served() <= served:
                    raise SystemExit("说一句：假模型没收到请求")
                return {"后台最高（VmHWM）": peak, "前台（RSS）": front_rss}
            # 闲着、说一句以后：等画好（选择框是圆角框；说一句以后等回答的最后一句），再闲 2 秒（[`HOLD`] 的命令还在跑）。
            seen = b""
            end = time.monotonic() + 30
            want = fake_model.ANSWER[-1].encode() if kind == "说一句以后" else "╰".encode()
            while want not in seen and time.monotonic() < end:
                seen += pty_run.pump(fd, 0.1)
            if want not in seen:
                raise SystemExit(f"{kind}：没画出来：{seen[-300:]!r}")
            pty_run.pump(fd, 2.0)
            got = realuse.memory(worker, binary)
            parts = got["parts_kb"]
            return {"后台（RSS）": got["rss_kb"], "后台堆和匿名": parts["heap"] + parts["anon"],
                    "后台代码页": parts["code"], "前台（RSS）": status(front, "VmRSS") or 0,
                    "线程": len(os.listdir(f"/proc/{worker}/task"))}
        finally:
            pty_run.kill(pid, fd)
            # 前台的进程没了以后，后台的进程看到控制线关了自己收场（2026-11-26 帮手二十四：不等它的话，它收场时写的终端记录
            # 和删临时目录撞上，`说一句以后` 那一种三次里报过两次「目录不是空的」）。最多等 5 秒。
            end = time.monotonic() + 5
            while worker is not None and not zombie(worker) and time.monotonic() < end:
                time.sleep(0.05)


def main():
    parser = argparse.ArgumentParser(description="量 shell 集成里 LiteMiyu 自己那几个进程的内存")
    parser.add_argument("binary")
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    for kind in ("闲着", "说一句以后", "说一句"):
        got = [one(binary, kind) for _ in range(args.runs)]
        parts = []
        for key in got[0]:
            values = [g[key] for g in got]
            parts.append(f"{key} {statistics.median(values):.0f}（{values}）")
        print(f"{kind}：" + "，".join(parts), flush=True)


if __name__ == "__main__":
    main()
