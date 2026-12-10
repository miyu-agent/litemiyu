#!/usr/bin/env python3
"""每轮的自身开销、每次调用的 CPU（帮手三十二，2026-11-26；第 2 项、第 7 项「按上下文三档」那一张）。

自身开销照基准测试那份数据的定义：程序收完假模型的回答，到发出下一个请求之间的时间，不含工具运行的时间。剧本（`scene.Talk`
的「走到N」）：一个会话，一步读一段大文件（上下文涨约 `--grow` 个 token），接着 `--tiny` 步只读一个一行的小文件；读的都在页缓存里，
工具几乎不花时间（`read` 在程序里办，不起子进程）。一直走到 `--target` 个 token（默认 88 万，同时给第 3 项留一个大会话）。

在假服务器那一头打时间戳（`scene.Server`）：每个回答最后一块写完、flush 的时刻 `done`；下一个请求进 `do_POST`（请求头到）的
时刻 `head`、请求体收完的时刻 `got`。记两种：
- 到请求头：`head[i+1] − done[i]`；
- 到请求体收完：`got[i+1] − done[i]`（新程序边读日志边发，请求头先到、请求体后到；旧程序先拼好再发。这一种两边可比）。
请求体在假服务器里由 Python 读，3.5 MB 的读要几毫秒，两边一样算进去。
每次调用的 CPU：假服务器收完每个请求体时读一次程序的 utime+stime，相邻两次之差（10 毫秒一格，取很多次的平均）。
按下一个请求的上下文（请求体字节 ÷ 4）分三档：20 万以下、20 万到 50 万、50 万以上，给中位数、P90、P99、最大和样本数。

量时间要机器安静：拿 quiet.pid（`quiet.py`），跑的时候有人编译的这一遍作废重量。新旧交替（`--pair`）。
程序直接起，不套 systemd-run（量时间）。

用法：overhead.py <程序> [--pair /usr/bin/litemiyu] [--runs 2] [--target 880000] [--json 文件]
"""

import argparse
import json
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import quiet  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
BANDS = (("20 万以下", 0, 200_000), ("20 万到 50 万", 200_000, 500_000), ("50 万以上", 500_000, 1 << 60))


class Timed:
    """包一层 `scene.Talk`：收完每个请求体时记下程序的 CPU。"""

    def __init__(self, talk):
        self.talk = talk
        self.pid = None
        self.cpu = []

    def __call__(self, body, server):
        if self.pid:
            self.cpu.append(scene.cpu_ms(self.pid))
        return self.talk(body, server)


def walk(binary, place, target, grow, tiny, host=False):
    """在 `place` 里起一个会话走到 `target`，交回 (服务器, 计时的包装, 窗口)；窗口不关（调的一方关）。"""
    work, files, big = scene.project(place)
    timed = Timed(scene.Talk(work, files, big, grow=grow, tiny=tiny))
    srv = scene.Server(place, timed)
    env = scene.sandbox(place, srv.url, srv.trusted)
    w = scene.Window(binary, env, work, host=host)
    timed.pid = w.ready()
    w.say("你好")
    scene.wait_until(lambda: scene.tagged(srv, ("hello", 0)), 60, pump=[w])
    w.settle(0.5)
    srv.mark = srv.count()
    w.say(f"走到{target}：一份一份读日志。")
    scene.wait_until(lambda: scene.tagged(srv, ("walked", target)), 3600, pump=[w])
    w.settle(0.5)
    return srv, timed, w, env, work


def bands(rows, key):
    out = {}
    for label, lo, hi in BANDS:
        xs = [r[key] for r in rows if lo <= r["tokens"] < hi]
        out[label] = {"n": len(xs), "median": scene.median(xs), "p90": scene.pct(xs, 90), "p99": scene.pct(xs, 99),
                      "max": max(xs) if xs else None, "mean": sum(xs) / len(xs) if xs else None}
    return out


def one(binary, target, grow, tiny):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="h32-overhead-", dir=ROOT) as place:
        with quiet.Watch(strict_end=False) as watch:
            srv, timed, w, _env, _work = walk(binary, place, target, grow, tiny)
        try:
            recs = srv.records[srv.mark:]
            cpu = timed.cpu[srv.mark:]
            rows = []
            for i in range(len(recs) - 1):
                a, b = recs[i], recs[i + 1]
                rows.append({"tokens": b["size"] // 4, "head_ms": (b["head"] - a["done"]) * 1000,
                             "got_ms": (b["got"] - a["done"]) * 1000, "size": b["size"],
                             "cpu_ms": cpu[i + 1] - cpu[i] if i + 1 < len(cpu) else None})
            rows = [r for r in rows if r["cpu_ms"] is not None]
            result = {"binary": scene.binary_info(binary), "watch": watch.summary(), "requests": len(recs),
                      "largest": max(r["size"] for r in recs), "summaries": srv.count(lambda r: r["summary"]),
                      "head": bands(rows, "head_ms"), "got": bands(rows, "got_ms"), "cpu": bands(rows, "cpu_ms"), "rows": rows}
            g, c = result["got"], result["cpu"]
            print(f"  {binary}：{len(rows)} 个样本，最大请求体 {result['largest'] // 1024} kB，压缩 {result['summaries']}，负载 {watch.summary()}", file=sys.stderr)
            for label, *_ in BANDS:
                if not g[label]["n"]:
                    continue
                print(f"    {label}：到请求体收完 中位 {g[label]['median']:.1f} P90 {g[label]['p90']:.1f} P99 {g[label]['p99']:.1f} 最大 {g[label]['max']:.1f} ms（{g[label]['n']}）；到请求头 中位 {result['head'][label]['median']:.1f}；"
                      f"每次调用 CPU 平均 {c[label]['mean']:.1f} ms", file=sys.stderr, flush=True)
            return result
        finally:
            w.close()
            srv.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--runs", type=int, default=2)
    parser.add_argument("--target", type=int, default=880_000)
    parser.add_argument("--grow", type=int, default=10_000)
    parser.add_argument("--tiny", type=int, default=2)
    parser.add_argument("--no-quiet", action="store_true", help="只为试跑剧本：不等机器安静（数不作数）")
    parser.add_argument("--json")
    args = parser.parse_args()
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    out = {"runs": []}
    for run in range(args.runs):
        for prog in progs:
            for attempt in range(4):
                if args.no_quiet:
                    r = one(prog, args.target, args.grow, args.tiny)
                    r["load_at_start"] = quiet.load1()
                    break
                with quiet.Held() as held:
                    r = one(prog, args.target, args.grow, args.tiny)
                r["load_at_start"] = held.load
                if not r["watch"]["spoiled"]:
                    break
                print(f"  中途有人编译（{r['watch']['seen']}），作废重量", file=sys.stderr, flush=True)
            r["attempts"] = attempt + 1
            out["runs"].append(r)
            if args.json:
                with open(args.json, "w") as f:
                    json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
