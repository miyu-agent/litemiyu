#!/usr/bin/env python3
"""大上下文、多会话的内存，和多会话加子代理时程序自己用掉的 CPU（帮手三十二，2026-11-26；第 1、7 项）。

照基准测试的场景（最多 5 个主会话加 19 个子代理同时干活、最长的会话垫到约 90 万 token），在本机造一个可重复的剧本。假模型、
工作目录、沙箱见 `scene.py`（连本机 HTTPS 假服务器，缓存里有模型目录，窗口 1048576，压缩线调到 95%、不提前压）。

**single**（单个会话垫三档）：一个窗口，说「垫到N」让假模型反复 `read` 大文件，把上下文（请求体字节 ÷ 4）垫到 20 万、50 万、
90 万 token；每档垫完闲 `--settle` 秒量 RSS、PSS、几类（`realuse.memory` 的分法）、smaps 的 Swap；再把 `VmHWM` 清零
（`clear_refs`），跑一轮 `realuse.py` 那样的回合（想、调 1～4 回工具、写回答），量这一轮里的最高（`VmHWM`）和之后闲下来的。

**multi**（5 个窗口、19 个子代理）：5 个进程，各连自己的假服务器。先各自垫到 90、50、30、20、10 万 token，然后前四个各派
5、5、5、4 个子代理（程序自己的 `subagent` 工具），第五个接着跑拟真的回合。子代理每步照每秒 `--child-rate` 个 token（默认 100）回一段约 `--child-tokens` 个 token 的
思考和正文、再调一次 `read`（读一段大文件）和一次 `grep`，做 `--child-steps` 步、最后交一份报告；每次回答以前等
`--child-delay` 秒（像模型在想）。忙的那一段里：
- 每 0.5 秒量一次全部进程的 PSS 合计（子代理在同一个进程里；另起的子进程只有工具跑的命令，不算），取中位数和最高；
- 程序自己的 CPU：各进程 `/proc/<pid>/stat` 的 utime+stime（含所有线程，含已经退了的），工具起的命令记在 cutime+cstime，
  单独记、不算进程序的；
- 每次模型调用、每个输出 token 平均多少 CPU（合计 ÷ 调用数、÷ 输出的 token 数；输出 token 照假模型送的段数数）；
- 打字的延迟：每 2 秒往第一个窗口（最大的会话，它的子代理在跑）敲一个字（每次一个不同的注音符号），记从写进伪终端到
  这个字出现在它的输出里用了多少毫秒。
`--quiet`：量 CPU、打字前拿 quiet.pid（`quiet.py`），忙的那一段里有人编译的作废重来。

新程序和发行版交替：`--pair <发行版>` 时照 新、旧、新、旧 跑 `--runs` 遍。结果写成 JSON（`--json`）。

用法：bigctx.py <程序> [--pair /usr/bin/litemiyu] [--mode single|multi|both] [--runs 1] [--quiet] [--json 文件]
"""

import argparse
import json
import os
import select
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import quiet  # noqa: E402
import realuse  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
TIERS = (200_000, 500_000, 900_000)
PADS = (900_000, 500_000, 300_000, 200_000, 100_000)
SPAWNS = (5, 5, 5, 4, 0)
KEYS = "ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦㄧㄨㄩ"


def say_and_wait(w, srv, line, tag, timeout=900):
    w.say(line)
    scene.wait_until(lambda: scene.tagged(srv, tag), timeout, pump=[w])
    w.settle(0.5)


def single(binary, settle, seed=1):
    os.makedirs(ROOT, exist_ok=True)
    out = {"binary": scene.binary_info(binary), "tiers": []}
    # 垫大上下文是重活：有人在安静地量就等。
    quiet.wait_free()
    with tempfile.TemporaryDirectory(prefix="h32-bigctx-", dir=ROOT) as place:
        work, files, big = scene.project(place, seed)
        srv = scene.Server(place, scene.Talk(work, files, big, seed=seed))
        env = scene.sandbox(place, srv.url, srv.trusted)
        w = scene.Window(binary, env, work)
        try:
            pid = w.ready()
            say_and_wait(w, srv, "你好", ("hello", 0))
            for n, tier in enumerate(TIERS, 1):
                say_and_wait(w, srv, f"垫到{tier}：把 logs 下的日志一份一份读一遍。", ("padded", tier))
                w.pump(settle)
                idle = scene.memory(pid, binary)
                scene.reset_peak(pid)
                say_and_wait(w, srv, f"第{n}轮：" + realuse.chinese(__import__("random").Random(n), 120), ("round", n))
                w.pump(settle)
                after = scene.memory(pid, binary)
                row = {"tier": tier, "largest_request": max(r["size"] for r in srv.records), "requests": srv.count(),
                       "summaries": srv.count(lambda r: r["summary"]), "idle": idle, "round_peak_kb": after["hwm_kb"], "after_round": after}
                out["tiers"].append(row)
                p = idle["parts_kb"]
                print(f"  {os.path.basename(os.path.dirname(binary)) or binary} 档 {tier}：请求体 {row['largest_request'] // 1024} kB，闲 RSS {idle['rss_kb']} PSS {idle['pss_kb']}"
                      f"（代码 {p['code']} 只读 {p['rodata']} 堆 {p['heap']} 匿名 {p['anon']} 栈 {p['stack']}，Swap {idle['swap_kb']}），"
                      f"一轮里最高 {row['round_peak_kb']}，压缩 {row['summaries']}", file=sys.stderr, flush=True)
        finally:
            w.close()
            srv.close()
    return out


def tree(root_pid, name):
    """`root_pid` 底下所有名字是 `name` 的进程。"""
    found, todo = [], [root_pid]
    while todo:
        pid = todo.pop()
        try:
            with open(f"/proc/{pid}/comm") as f:
                if f.read().strip() == name:
                    found.append(pid)
            with open(f"/proc/{pid}/task/{pid}/children") as f:
                todo += [int(x) for x in f.read().split()]
        except (FileNotFoundError, ProcessLookupError):
            continue
    return found


def pss_swap(pid):
    pss = swap = 0
    try:
        with open(f"/proc/{pid}/smaps_rollup") as f:
            for line in f:
                if line.startswith("Pss:"):
                    pss = int(line.split()[1])
                elif line.startswith("Swap:"):
                    swap = int(line.split()[1])
    except (FileNotFoundError, ProcessLookupError):
        pass
    return pss, swap


def cpu_all(pid):
    """(自己的 utime+stime, 收了尸的子进程的 cutime+cstime)，毫秒。"""
    with open(f"/proc/{pid}/stat") as f:
        fields = f.read().rsplit(")", 1)[1].split()
    tick = 1000 / os.sysconf("SC_CLK_TCK")
    return (int(fields[11]) + int(fields[12])) * tick, (int(fields[13]) + int(fields[14])) * tick


def pump_all(windows, seconds, keys=None):
    """一起读几个窗口的输出 `seconds` 秒（select 等，不轮着睡）。`keys` 是打字的记录：等的那一个字出现在它的窗口里就记下时刻。"""
    end = time.monotonic() + seconds
    fds = {w.fd: w for w in windows}
    while True:
        left = end - time.monotonic()
        if left <= 0:
            return
        ready, _, _ = select.select(list(fds), [], [], min(left, 0.01))
        now = time.monotonic()
        for fd in ready:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                chunk = b""
            w = fds[fd]
            w.out = (w.out + chunk)[-262144:]
            w.total += len(chunk)
            if keys and keys.get("pending") and keys["pending"]["window"] is w:
                k = keys["pending"]
                k["seen"] = (k["seen"] + chunk)[-65536:]
                if k["char"] in k["seen"]:
                    keys["done"].append((now - k["sent"]) * 1000)
                    keys["pending"] = None
                    # 删掉它：框里一直只有这一个字，下一回同一个字不会被框里留着的认成已经出现。
                    os.write(fd, b"\x7f")


def say_among(windows, w, line, keys):
    """同 `Window.say`，但等回车的那 0.2 秒里照样读所有窗口（不然别的窗口这 0.2 秒没人读，打字的延迟被量具白加 200 毫秒：
    试跑时量到过整 200 毫秒的几个键）。"""
    os.write(w.fd, line.encode())
    pump_all(windows, 0.2, keys)
    os.write(w.fd, b"\r")


def press(w, keys, k, now):
    """每 2 秒敲一个字；上一个还没出现在屏幕上的先等它（至多 10 秒，过了记成丢了）。交回 (下一个字的序号, 下一次敲的时刻)。"""
    pending = keys["pending"]
    if pending:
        if now - pending["sent"] < 10:
            return k, now + 0.05
        keys["lost"] += 1
    ch = KEYS[k % len(KEYS)].encode()
    os.write(w.fd, ch)
    keys["pending"] = {"window": w, "char": ch, "sent": time.monotonic(), "seen": b""}
    return k + 1, now + 2.0


def multi(binary, args):
    os.makedirs(ROOT, exist_ok=True)
    name = os.path.basename(binary)
    with tempfile.TemporaryDirectory(prefix="h32-multi-", dir=ROOT) as place:
        servers, windows, talks = [], [], []
        for i in range(5):
            sub = os.path.join(place, str(i))
            os.makedirs(sub)
            work, files, big = scene.project(sub, args.seed + i)
            talk = scene.Talk(work, files, big, window=i, seed=args.seed + i, child_steps=args.child_steps,
                              child_delay=args.child_delay, child_lines=args.child_lines, child_tokens=args.child_tokens,
                              child_rate=args.child_rate)
            srv = scene.Server(sub, talk)
            env = scene.sandbox(sub, srv.url, srv.trusted)
            servers.append(srv)
            talks.append(talk)
            windows.append(scene.Window(binary, env, work))
        try:
            for w in windows:
                w.ready()
            # 垫：5 个一起垫（重活，开始前看 quiet.pid，有人在量就等）。
            quiet.wait_free()
            for i, w in enumerate(windows):
                w.say(f"垫到{PADS[i]}：把 logs 下的日志一份一份读一遍。")
            scene.wait_until(lambda: all(scene.tagged(s, ("padded", PADS[i])) for i, s in enumerate(servers)), 1800, pump=windows)
            pump_all(windows, 3.0)
            padded = [scene.memory(w.prog, binary) for w in windows]
            print(f"  {name} 垫好了：RSS {[m['rss_kb'] for m in padded]}，PSS 合计 {sum(m['pss_kb'] for m in padded)}", file=sys.stderr, flush=True)
            # 忙的那一段：量 CPU、打字，要机器安静。
            held = quiet.Held() if args.quiet else None
            if held:
                held.__enter__()
            try:
                watch = quiet.Watch(strict_end=False)
                watch.start()
                for s in servers:
                    with s.lock:
                        s.mark = len(s.records)
                cpu0 = [cpu_all(w.prog) for w in windows]
                t0 = time.monotonic()
                for i, w in enumerate(windows):
                    if SPAWNS[i]:
                        w.say(f"派{SPAWNS[i]}个子代理：各自去查一份日志。")
                    else:
                        w.say("第1轮：" + realuse.chinese(__import__("random").Random(1), 120))
                round_no = 1
                samples = []
                keys = {"pending": None, "done": [], "lost": 0}
                next_sample = next_key = time.monotonic()
                k = 0
                need = sum(SPAWNS)

                def finished():
                    kids = sum(s.count(lambda r: r["tag"] and r["tag"][0] == "child") for s in servers)
                    return kids >= need

                while not finished():
                    if time.monotonic() - t0 > 1800:
                        raise TimeoutError("子代理半小时没做完")
                    pump_all(windows, 0.05, keys)
                    now = time.monotonic()
                    if now >= next_sample:
                        total = swap = 0
                        for w in windows:
                            for pid in tree(w.pid, name):
                                p, s = pss_swap(pid)
                                total += p
                                swap += s
                        samples.append((now - t0, total, swap))
                        next_sample = now + 0.5
                    if now >= next_key:
                        k, next_key = press(windows[0], keys, k, now)
                    # 第五个窗口一轮做完接着下一轮。
                    if scene.tagged(servers[4], ("round", round_no)):
                        round_no += 1
                        say_among(windows, windows[4], f"第{round_no}轮：" + realuse.chinese(__import__("random").Random(round_no), 120), keys)
                # 子代理都报完了：第五个窗口不再开新的一轮，等主会话把回报看完、第五个窗口这一轮做完（5 秒没有新请求）。
                last = time.monotonic()
                count = sum(s.count() for s in servers)
                while time.monotonic() - last < 5:
                    pump_all(windows, 0.05, keys)
                    now = time.monotonic()
                    if now >= next_key:
                        k, next_key = press(windows[0], keys, k, now)
                    c = sum(s.count() for s in servers)
                    if c != count:
                        count, last = c, time.monotonic()
                if keys["pending"]:
                    pump_all(windows, 1.0, keys)
                t1 = time.monotonic()
                cpu1 = [cpu_all(w.prog) for w in windows]
                watch.stop.set()
                watch.join()
            finally:
                if held:
                    held.__exit__(None, None, None)
            pump_all(windows, 3.0)
            after = [scene.memory(w.prog, binary) for w in windows]
            calls = {"main": 0, "child": 0}
            out_tokens = {"main": 0, "child": 0}
            for s in servers:
                with s.lock:
                    rows = s.records[s.mark:]
                for r in rows:
                    who = "child" if r["child"] else "main"
                    calls[who] += 1
                    out_tokens[who] += r.get("out_tokens", 0)
            prog_ms = sum(b[0] - a[0] for a, b in zip(cpu0, cpu1))
            tool_ms = sum(b[1] - a[1] for a, b in zip(cpu0, cpu1))
            pss = [s[1] for s in samples]
            result = {
                "binary": scene.binary_info(binary), "busy_s": t1 - t0, "watch": watch.summary(),
                "padded_rss_kb": [m["rss_kb"] for m in padded], "padded_pss_sum_kb": sum(m["pss_kb"] for m in padded),
                "pss_sum_median_kb": scene.median(pss), "pss_samples": [(round(t, 1), p) for t, p, _ in samples], "pss_sum_max_kb": max(pss), "swap_max_kb": max(s[2] for s in samples),
                "samples": len(samples), "after_pss_sum_kb": sum(m["pss_kb"] for m in after),
                "after_parts_kb": [m["parts_kb"] for m in after],
                "cpu_prog_ms": prog_ms, "cpu_prog_each_ms": [b[0] - a[0] for a, b in zip(cpu0, cpu1)], "cpu_tools_ms": tool_ms,
                "calls": calls, "out_tokens": out_tokens, "rounds_window5": round_no,
                "ms_per_call": prog_ms / max(1, calls["main"] + calls["child"]),
                "ms_per_out_token": prog_ms / max(1, out_tokens["main"] + out_tokens["child"]),
                "keys": {"n": len(keys["done"]), "lost": keys["lost"], "median_ms": scene.median(keys["done"]),
                         "p99_ms": scene.pct(keys["done"], 99), "max_ms": max(keys["done"]) if keys["done"] else None,
                         "all_ms": [round(x, 3) for x in keys["done"]]},
                "largest_request": max(max(r["size"] for r in s.records) for s in servers),
            }
            print(f"  {name} 忙了 {result['busy_s']:.0f} 秒：PSS 合计中位 {result['pss_sum_median_kb']} 最高 {result['pss_sum_max_kb']}，"
                  f"程序 CPU {prog_ms:.0f} ms（各窗口 {result['cpu_prog_each_ms']}），工具 {tool_ms:.0f} ms，调用 {calls}，输出 token {out_tokens}，"
                  f"每次调用 {result['ms_per_call']:.1f} ms，每个输出 token {result['ms_per_out_token']:.3f} ms；打字 {result['keys']}；负载 {result['watch']}",
                  file=sys.stderr, flush=True)
            return result
        finally:
            for w in windows:
                w.close()
            for s in servers:
                s.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair", help="交替量的另一个程序（发行版）")
    parser.add_argument("--mode", default="both", choices=("single", "multi", "both"))
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--settle", type=float, default=3.0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--child-steps", type=int, default=6)
    parser.add_argument("--child-delay", type=float, default=0.5)
    parser.add_argument("--child-lines", type=int, default=300)
    parser.add_argument("--child-tokens", type=int, default=2000)
    parser.add_argument("--child-rate", type=float, default=100.0, help="子代理每秒送几个 token")
    parser.add_argument("--quiet", action="store_true", help="忙的那一段拿 quiet.pid、看有没有人编译")
    parser.add_argument("--pad-scale", type=float, default=1.0, help="垫的几档乘这个数（只为试跑剧本）")
    parser.add_argument("--json")
    args = parser.parse_args()
    global PADS, TIERS
    PADS = tuple(int(x * args.pad_scale) for x in PADS)
    TIERS = tuple(int(x * args.pad_scale) for x in TIERS)
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    result = {"runs": []}
    for run in range(args.runs):
        for prog in progs:
            row = {"binary": prog, "run": run}
            if args.mode in ("single", "both"):
                row["single"] = single(prog, args.settle, args.seed)
            if args.mode in ("multi", "both"):
                for attempt in range(3):
                    m = multi(prog, args)
                    if not m["watch"]["spoiled"] or not args.quiet:
                        break
                    print(f"  中途有人编译（{m['watch']['seen']}），这一遍作废重来", file=sys.stderr, flush=True)
                m["attempts"] = attempt + 1
                row["multi"] = m
            result["runs"].append(row)
            if args.json:
                with open(args.json, "w") as f:
                    json.dump(result, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
