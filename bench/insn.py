#!/usr/bin/env python3
"""只数指令、不掐时间的两种剧本（帮手三十三，2026-11-26）：机器忙的时候也比得了改前改后。

程序在 `perf stat -D -1 --control fifo:…` 底下起：起来时不数，量的那一段开头写 `enable`、结尾写 `disable`，关窗口时 perf 把这几段
合计的 `instructions:u`、`instructions:k` 写进 CSV。指令数基本不受别的程序抢核、降频的影响（量的那一段里程序自己等的时间不算）。

- `ctx`：一个会话先「垫到N」（`scene.Talk`，一步读一个大文件），闲下来以后只数接着的 `--steps` 步：每步只读一个一行的小文件
  （`小步k次`），每一步发一次请求、请求体约 N×4 字节。N 照 `--levels`（默认 20 万、50 万、88 万）各起一个新会话。交回每档每次请求
  的指令数和请求体的平均大小；相邻两档之差 ÷ 请求体之差就是每 MB 请求体的指令数（拼请求体、发送、TLS 这一路随上下文长的那一截）。
- `stream`：主会话前台流式 N 个 token（`流式N`，每秒 `--rate` 个），数从说那句话到屏幕静下来；N 照 `--tokens`。
- `child`：派 `--kids` 个子代理，每个一步：先流式 T 个 token 的思考和正文、读一行的小文件，再交一份 T 个 token 的报告（子代理的
  字没人看，界面不排版它）；T 照 `--tokens`。

每个程序每档 `--runs` 遍，几个程序交替。结果写成 JSON（`--json`），表打在标准错误上。

用法：insn.py ctx|stream|child <程序>... [--runs 2] [--json 文件]
"""

import argparse
import json
import os
import re
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_run  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/h33/runs")
TINY = re.compile(r"小步(\d+)次")


class Counted:
    """`perf stat` 的控制管道：`enable`、`disable` 写进去，等 perf 回 `ack`。"""

    def __init__(self, place):
        self.ctl, self.ack = os.path.join(place, "perf.ctl"), os.path.join(place, "perf.ack")
        self.csv = os.path.join(place, "perf.csv")
        os.mkfifo(self.ctl)
        os.mkfifo(self.ack)
        self.wfd = self.rfd = None

    def wrap(self, argv):
        # 设了 `H33_RECORD=<文件>` 的不数，改录 `perf record`（同样只录 enable 和 disable 之间的那一段），看花在哪。
        record = os.environ.get("H33_RECORD")
        if record:
            return ["perf", "record", "-F", "1999", *os.environ.get("H33_RECORD_G", "-g").split(), "-D", "-1", "--control", f"fifo:{self.ctl},{self.ack}",
                    "-o", record, "--", *argv]
        return ["perf", "stat", "-x,", "-o", self.csv, "-e", "instructions:u,instructions:k", "-D", "-1",
                "--control", f"fifo:{self.ctl},{self.ack}", "--", *argv]

    def send(self, word):
        if self.wfd is None:
            self.wfd = os.open(self.ctl, os.O_WRONLY)
            self.rfd = os.open(self.ack, os.O_RDONLY)
        os.write(self.wfd, word.encode() + b"\n")
        got = b""
        end = time.monotonic() + 10
        while b"ack" not in got:
            if time.monotonic() > end:
                raise TimeoutError(f"perf 没回 ack：{word}")
            got += os.read(self.rfd, 64)

    def counts(self):
        out = {}
        if os.environ.get("H33_RECORD"):
            return {"instructions:u": 0, "instructions:k": 0}
        with open(self.csv) as f:
            for line in f:
                parts = line.strip().split(",")
                if len(parts) > 2 and parts[0].isdigit():
                    out[parts[2]] = int(parts[0])
        return out


def spawn_counted(counted):
    """让下一个 `scene.Window` 在 perf 底下起（同 `scene.py` 的 `H32_PERF`：关窗口时先杀程序本身、等 perf 写完）。"""
    real = pty_run.spawn

    def spawn(argv, *a, **kw):
        pty_run.spawn = real
        return real(counted.wrap(argv), *a, **kw)

    pty_run.spawn = spawn


class Talk(scene.Talk):
    """多认一种说法：`小步k次`，k 步只读一行的小文件，再回一句。"""

    def answer(self, body, server, tags):
        if scene.CHILD not in body and scene.SUMMARY not in body:
            messages = json.loads(body).get("messages", [])
            at = scene.last_user(messages)
            said = scene.content_text(messages[at]) if messages else ""
            m = TINY.search(said)
            if m:
                k = int(m.group(1))
                steps = sum(1 for x in messages[at + 1:] if x.get("role") == "assistant")
                if steps < k:
                    return scene.Reply(scene.calls([(f"t{steps}", "read", {"file_path": os.path.join(self.project, "tiny.txt")})]),
                                       finish="tool_calls")
                tags.append(("tiny", k))
                return scene.Reply(scene.text(["小步走完了。"]))
        return super().answer(body, server, tags)


def open_session(place, binary, **talk_args):
    work, files, big = scene.project(place)
    talk = Talk(work, files, big, **talk_args)
    srv = scene.Server(place, talk)
    env = scene.sandbox(place, srv.url, srv.trusted)
    counted = Counted(place)
    spawn_counted(counted)
    w = scene.Window(binary, env, work, host=False)
    w.perf = True
    w.ready()
    w.say("你好")
    scene.wait_until(lambda: scene.tagged(srv, ("hello", 0)), 60, pump=[w])
    w.settle(1.0)
    return srv, talk, w, counted


def finish(w, srv, counted):
    w.close()
    srv.close()
    c = counted.counts()
    return c.get("instructions:u"), c.get("instructions:k")


def ctx(binary, level, steps):
    with tempfile.TemporaryDirectory(prefix="h33-ctx-", dir=ROOT) as place:
        srv, _talk, w, counted = open_session(place, binary)
        try:
            w.say(f"垫到{level}：一份一份读日志。")
            scene.wait_until(lambda: scene.tagged(srv, ("padded", level)), 1800, pump=[w])
            w.settle(1.0)
            mark = srv.count()
            counted.send("enable")
            w.say(f"小步{steps}次：只读小文件。")
            scene.wait_until(lambda: scene.tagged(srv, ("tiny", steps)), 1800, pump=[w])
            w.settle(1.0)
            counted.send("disable")
            with srv.lock:
                rows = srv.records[mark:]
        except BaseException:
            finish(w, srv, counted)
            raise
        user, kernel = finish(w, srv, counted)
        n = len(rows)
        return {"level": level, "requests": n, "body_mean": sum(r["size"] for r in rows) / n,
                "summaries": sum(1 for r in rows if r["summary"]),
                "user": user, "kernel": kernel, "user_per_req": user / n, "kernel_per_req": kernel / n}


def stream(binary, tokens, rate):
    with tempfile.TemporaryDirectory(prefix="h33-stream-", dir=ROOT) as place:
        srv, _talk, w, counted = open_session(place, binary, rate=rate)
        try:
            counted.send("enable")
            w.say(f"流式{tokens}：写一份长的说明。")
            scene.wait_until(lambda: scene.tagged(srv, ("stream", tokens)), 900, pump=[w])
            w.settle(0.5)
            counted.send("disable")
        except BaseException:
            finish(w, srv, counted)
            raise
        user, kernel = finish(w, srv, counted)
        return {"tokens": tokens, "user": user, "kernel": kernel, "user_per_token": user / tokens}


def child(binary, tokens, kids):
    with tempfile.TemporaryDirectory(prefix="h33-kids-", dir=ROOT) as place:
        srv, talk, w, counted = open_session(place, binary, child_steps=1, child_delay=0.0, child_tokens=tokens,
                                             child_lines=1, child_rate=400.0)
        talk.big = [os.path.join(talk.project, "tiny.txt")]
        try:
            mark = srv.count()
            counted.send("enable")
            w.say(f"派{kids}个子代理：各自去写一份说明。")
            scene.wait_until(lambda: srv.count(lambda r: r["tag"] and r["tag"][0] == "child") >= kids, 1800, pump=[w])
            scene.wait_until(lambda: scene.tagged(srv, ("report", 0)), 600, pump=[w])
            last, count = time.monotonic(), srv.count()
            while time.monotonic() - last < 3:
                w.pump(0.2)
                if srv.count() != count:
                    count, last = srv.count(), time.monotonic()
            w.settle(0.5)
            counted.send("disable")
            with srv.lock:
                rows = srv.records[mark:]
        except BaseException:
            finish(w, srv, counted)
            raise
        user, kernel = finish(w, srv, counted)
        out = sum(r["out_tokens"] for r in rows if r["child"])
        return {"tokens": tokens, "kids": kids, "child_out_tokens": out, "calls": len(rows), "user": user, "kernel": kernel,
                "user_per_child_token": user / max(out, 1)}


def yield_to_quiet():
    """约定的 `quiet.pid` 在、里面的进程活着、1 分钟负载低于 3：有人在安静地量，等它量完（至多 3 小时）。"""
    path = os.path.expanduser("~/.cache/litemiyu-try/quiet.pid")
    end = time.monotonic() + 3 * 3600
    while time.monotonic() < end:
        try:
            with open(path) as f:
                pid = int(f.read().split()[0])
            os.kill(pid, 0)
        except (OSError, ValueError, IndexError):
            return
        if os.getloadavg()[0] >= 3:
            return
        print("  有人在安静地量，等一分钟", file=sys.stderr, flush=True)
        time.sleep(60)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=("ctx", "stream", "child"))
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--runs", type=int, default=2)
    parser.add_argument("--levels", default="200000,500000,880000")
    parser.add_argument("--steps", type=int, default=20)
    parser.add_argument("--tokens", default="1000,2000,4000")
    parser.add_argument("--rate", type=float, default=100.0)
    parser.add_argument("--kids", type=int, default=2)
    parser.add_argument("--json")
    args = parser.parse_args()
    os.makedirs(ROOT, exist_ok=True)
    progs = [os.path.abspath(b) for b in args.binaries]
    points = [int(x) for x in (args.levels if args.mode == "ctx" else args.tokens).split(",")]
    out = {"mode": args.mode, "args": vars(args), "binaries": {p: scene.binary_info(p) for p in progs}, "rows": []}
    for run in range(args.runs):
        for point in points:
            for prog in progs:
                yield_to_quiet()
                if args.mode == "ctx":
                    r = ctx(prog, point, args.steps)
                    msg = f"{r['level']}：{r['requests']} 次，请求体 {r['body_mean'] / 1e6:.2f} MB，每次 用户态 {r['user_per_req'] / 1e6:.2f} M 内核态 {r['kernel_per_req'] / 1e6:.2f} M"
                elif args.mode == "stream":
                    r = stream(prog, point, args.rate)
                    msg = f"{point} token：用户态 {r['user'] / 1e6:.1f} M（每 token {r['user_per_token'] / 1e3:.1f} k），内核态 {r['kernel'] / 1e6:.1f} M"
                else:
                    r = child(prog, point, args.kids)
                    msg = f"子代理 {point} token×{args.kids}：送了 {r['child_out_tokens']} 段，用户态 {r['user'] / 1e6:.1f} M（每段 {r['user_per_child_token'] / 1e3:.1f} k），内核态 {r['kernel'] / 1e6:.1f} M"
                r.update(binary=prog, run=run, load=os.getloadavg()[0])
                out["rows"].append(r)
                print(f"  [{run}] {prog}：{msg}", file=sys.stderr, flush=True)
                if args.json:
                    with open(args.json, "w") as f:
                        json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
