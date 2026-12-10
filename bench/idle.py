#!/usr/bin/env python3
"""空闲零唤醒（帮手三十二，2026-11-26；第 5 项）。

窗口打开闲着 `--seconds` 秒（默认 60）：进程所有线程的上下文切换次数（`/proc/<pid>/task/*/status` 的 voluntary、nonvoluntary）
增加了多少、CPU 时间（utime+stime；另记各线程 `schedstat` 的在 CPU 上的纳秒）增加了多少、往终端写了多少字节。两种空闲：
- `fresh`：刚起来、画出输入框以后；
- `talked`：说一句「你好」、回完以后（会话线程、连接都起了）。
开始数以前先等屏幕连着 `--settle` 秒没有输出。各线程分开记，哪条线程醒了、醒了几次一眼看得出。

量要机器安静：拿 quiet.pid。新旧交替（`--pair`），每种 `--runs` 遍。程序直接起，不套 systemd-run。

用法：idle.py <程序> [--pair /usr/bin/litemiyu] [--runs 3] [--seconds 60] [--json 文件]
"""

import argparse
import json
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import quiet  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")


def one(binary, talked, seconds, settle):
    with tempfile.TemporaryDirectory(prefix="h32-idle-", dir=ROOT) as place:
        work, files, big = scene.project(place)
        srv = scene.Server(place, scene.Talk(work, files, big))
        env = scene.sandbox(place, srv.url, srv.trusted)
        w = scene.Window(binary, env, work, host=False)
        try:
            pid = w.ready()
            if talked:
                w.say("你好")
                scene.wait_until(lambda: scene.tagged(srv, ("hello", 0)), 60, pump=[w])
            w.settle(settle, timeout=120)
            a, c0, b0 = scene.switches(pid), scene.cpu_ms(pid), w.total
            w.pump(seconds)
            b, c1, b1 = scene.switches(pid), scene.cpu_ms(pid), w.total
            threads = []
            for tid in sorted(set(a) | set(b)):
                na, va, ia, sa = a.get(tid, ("", 0, 0, 0))
                nb, vb, ib, sb = b.get(tid, (na, va, ia, sa))
                threads.append({"tid": tid, "name": nb or na, "voluntary": vb - va, "nonvoluntary": ib - ia,
                                "cpu_ns": sb - sa, "new": tid not in a, "gone": tid not in b})
            vol = sum(t["voluntary"] for t in threads)
            inv = sum(t["nonvoluntary"] for t in threads)
            return {"binary": scene.binary_info(binary), "talked": talked, "seconds": seconds, "voluntary": vol, "nonvoluntary": inv,
                    "cpu_ms": c1 - c0, "cpu_ns_threads": sum(t["cpu_ns"] for t in threads), "tty_bytes": b1 - b0,
                    "threads": threads, "tail": w.out[-300:].decode("utf-8", "replace") if b1 > b0 else ""}
        finally:
            w.close()
            srv.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--seconds", type=float, default=60.0)
    parser.add_argument("--settle", type=float, default=3.0)
    parser.add_argument("--json")
    args = parser.parse_args()
    os.makedirs(ROOT, exist_ok=True)
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    out = {"runs": []}
    for run in range(args.runs):
        for talked in (False, True):
            for prog in progs:
                for attempt in range(4):
                    with quiet.Held() as held:
                        with quiet.Watch() as watch:
                            r = one(prog, talked, args.seconds, args.settle)
                    if not watch.spoiled:
                        break
                r.update(run=run, load_at_start=held.load, watch=watch.summary(), attempts=attempt + 1)
                out["runs"].append(r)
                woke = [f"{t['name']}({t['tid']}) {t['voluntary']}+{t['nonvoluntary']}" for t in r["threads"] if t["voluntary"] or t["nonvoluntary"]]
                print(f"  {os.path.basename(os.path.dirname(prog))} {'说过一句' if talked else '刚起来'}：切换 {r['voluntary']}+{r['nonvoluntary']}，"
                      f"CPU {r['cpu_ms']:.0f} ms（线程合计 {r['cpu_ns_threads'] / 1e6:.2f} ms），写终端 {r['tty_bytes']} 字节；醒的线程 {woke}；负载 {held.load}",
                      file=sys.stderr, flush=True)
                if args.json:
                    with open(args.json, "w") as f:
                        json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
