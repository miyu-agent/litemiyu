#!/usr/bin/env python3
"""流式输出的 CPU（帮手三十二，2026-11-26；第 4 项、第 7 项「每个输出 token」那一张）。

**front**（主会话在前台显示的流式，第 4 项）：假模型照每秒 `--rate` 个 token（默认 50）流式送一段 N 个 token 的 Markdown（标题、
几段话、列表、代码块、表格，`scene.markdown`；一个 token 是 1～5 个字的一段，一段一个 SSE 事件），N 照 `--tokens`（默认 1000、
2000、4000）。量程序这一段用掉的 CPU：说完那句话、请求进了假服务器时读一次 utime+stime（各线程合计，含退了的），回完、屏幕静下来
0.5 秒以后再读一次，相减。另记往终端写了多少字节。每个 token 的开销是不是跟着回答变长而变大：看 CPU ÷ N 在三档里涨不涨。

**child**（子代理的流式，它的窗口没人在看）：主会话派 `--kids` 个子代理，每个做 `--child-steps` 步，每步先流式送 T 个 token 的
思考和正文、再调一次 `read`（一行的小文件），最后交一份 T 个 token 的报告；每个子代理每秒 `--child-rate` 个 token。T 照
`--child-tokens`（默认 200、2000）各跑一遍，CPU 照「说派子代理那句话」到「回报都看完、屏幕静下来」量；每个输出 token 的 CPU
取两档之差 ÷ 两档的 token 数之差（扣掉两档一样的那一截：派、回报、主会话那几次调用）。

全屏的程序里「没在显示的会话」只有没切进去看的子代理：`/new`、切到别的会话会把原来那个停下（`lm2-ui/src/app/session.rs` 的
`new_session`），所以第三种（切走以后接着流式的会话）在这个程序里没有，child 量的就是它。

量 CPU 要机器安静：拿 quiet.pid，量的时候有人编译的作废重量。新旧交替（`--pair`），每档 `--runs` 遍。程序直接起，不套 systemd-run。

用法：stream.py <程序> [--pair /usr/bin/litemiyu] [--mode front|child|both] [--runs 3] [--json 文件]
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


class Marked:
    """收到请求时记下程序的 CPU（第一个请求进来的那一刻起量）。"""

    def __init__(self, talk):
        self.talk, self.pid, self.at = talk, None, []

    def __call__(self, body, server):
        if self.pid:
            self.at.append((time.monotonic(), scene.cpu_ms(self.pid)))
        return self.talk(body, server)


def session(place, binary, **talk_args):
    work, files, big = scene.project(place)
    marked = Marked(scene.Talk(work, files, big, **talk_args))
    srv = scene.Server(place, marked)
    env = scene.sandbox(place, srv.url, srv.trusted)
    w = scene.Window(binary, env, work, host=False)
    marked.pid = w.ready()
    w.say("你好")
    scene.wait_until(lambda: scene.tagged(srv, ("hello", 0)), 60, pump=[w])
    w.settle(1.0)
    return srv, marked, w


def front(binary, n, rate):
    with tempfile.TemporaryDirectory(prefix="h32-stream-", dir=ROOT) as place:
        srv, marked, w = session(place, binary, rate=rate)
        try:
            before = len(marked.at)
            written0 = w.total
            w.say(f"流式{n}：写一份长的说明。")
            scene.wait_until(lambda: len(marked.at) > before, 30, step=0.01, pump=[w])
            t0, c0 = marked.at[before]
            scene.wait_until(lambda: scene.tagged(srv, ("stream", n)), 600, pump=[w])
            w.settle(0.5)
            c1 = scene.cpu_ms(marked.pid)
            return {"tokens": n, "cpu_ms": c1 - c0, "seconds": time.monotonic() - t0, "tty_bytes": w.total - written0,
                    "ms_per_token": (c1 - c0) / n}
        finally:
            w.close()
            srv.close()


def child(binary, kids, steps, tokens, rate):
    with tempfile.TemporaryDirectory(prefix="h32-kids-", dir=ROOT) as place:
        srv, marked, w = session(place, binary, child_steps=steps, child_delay=0.0, child_tokens=tokens, child_lines=1)
        # 子代理每步只读一行：把大文件换成一行的小文件（工具几乎不花时间）。
        marked.talk.big = [os.path.join(marked.talk.project, "tiny.txt")]
        gap = 1.0 / rate
        inner = marked.talk.answer

        def paced(body, server, tags):
            reply = inner(body, server, tags)
            if scene.CHILD in body:
                reply.gap = gap
            return reply

        marked.talk.answer = paced
        try:
            c0 = scene.cpu_ms(marked.pid)
            mark = srv.count()
            written0 = w.total
            t0 = time.monotonic()
            w.say(f"派{kids}个子代理：各自去写一份说明。")
            scene.wait_until(lambda: srv.count(lambda r: r["tag"] and r["tag"][0] == "child") >= kids, 1800, pump=[w])
            # 回报都看完：5 秒没有新请求。
            last, count = time.monotonic(), srv.count()
            while time.monotonic() - last < 5:
                w.pump(0.2)
                if srv.count() != count:
                    count, last = srv.count(), time.monotonic()
            w.settle(0.5)
            c1 = scene.cpu_ms(marked.pid)
            with srv.lock:
                rows = srv.records[mark:]
            out = {"child": sum(r["out_tokens"] for r in rows if r["child"]), "main": sum(r["out_tokens"] for r in rows if not r["child"])}
            return {"child_tokens": tokens, "kids": kids, "steps": steps, "cpu_ms": c1 - c0, "seconds": time.monotonic() - t0,
                    "calls": {"child": sum(1 for r in rows if r["child"]), "main": sum(1 for r in rows if not r["child"])},
                    "out_tokens": out, "tty_bytes": w.total - written0}
        finally:
            w.close()
            srv.close()


def measured(fn, *a):
    """拿着 quiet.pid 量一次；有人编译的作废重量（至多 4 次）。"""
    for attempt in range(4):
        with quiet.Held() as held:
            with quiet.Watch(strict_end=fn is not child) as watch:
                r = fn(*a)
        r["load_at_start"], r["watch"], r["attempts"] = held.load, watch.summary(), attempt + 1
        if not watch.spoiled or os.environ.get("H32_TRIAL"):
            return r
        print(f"  中途有人编译（{watch.seen[:1]}），作废重量", file=sys.stderr, flush=True)
    return r


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--mode", default="both", choices=("front", "child", "both"))
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--tokens", default="1000,2000,4000")
    parser.add_argument("--rate", type=float, default=50.0)
    parser.add_argument("--kids", type=int, default=4)
    parser.add_argument("--child-steps", type=int, default=3)
    parser.add_argument("--child-tokens", default="200,2000")
    parser.add_argument("--child-rate", type=float, default=200.0)
    parser.add_argument("--json")
    args = parser.parse_args()
    os.makedirs(ROOT, exist_ok=True)
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    out = {"binaries": [scene.binary_info(p) for p in progs], "front": [], "child": []}
    for run in range(args.runs):
        if args.mode in ("front", "both"):
            for n in [int(x) for x in args.tokens.split(",")]:
                for prog in progs:
                    r = measured(front, prog, n, args.rate)
                    r.update(binary=prog, run=run)
                    out["front"].append(r)
                    print(f"  front {os.path.basename(os.path.dirname(prog))} {n}：CPU {r['cpu_ms']:.0f} ms，每 token {r['ms_per_token']:.3f} ms，"
                          f"写终端 {r['tty_bytes']} 字节，{r['seconds']:.1f} 秒，负载 {r['load_at_start']}", file=sys.stderr, flush=True)
                    if args.json:
                        json.dump(out, open(args.json, "w"), ensure_ascii=False, indent=1)
        if args.mode in ("child", "both"):
            for t in [int(x) for x in args.child_tokens.split(",")]:
                for prog in progs:
                    r = measured(child, prog, args.kids, args.child_steps, t, args.child_rate)
                    r.update(binary=prog, run=run)
                    out["child"].append(r)
                    print(f"  child {os.path.basename(os.path.dirname(prog))} T={t}：CPU {r['cpu_ms']:.0f} ms，调用 {r['calls']}，输出 {r['out_tokens']}，"
                          f"写终端 {r['tty_bytes']} 字节，{r['seconds']:.1f} 秒，负载 {r['load_at_start']}", file=sys.stderr, flush=True)
                    if args.json:
                        json.dump(out, open(args.json, "w"), ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
