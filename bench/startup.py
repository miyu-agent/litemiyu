#!/usr/bin/env python3
"""启动时间：从起进程到画出输入框、到敲的一个字显示出来（帮手三十二，2026-11-27；红线第 4 条的量法，新旧并排）。

同 `measure.startup`，只换了认「字显示出来」的办法：敲一个注音符号（`ㄓ`），等它出现在输出里。`measure.startup` 敲 `Zq`、
认输出里的 `q`：输入框空着时轮换的提示语里有带 `q` 的，会早认（基准测试那边就栽在认提示语上）。沙箱照 `scene.sandbox`
（数据目录、家目录、`XDG_*` 在临时目录里，供应商、模型目录的地址都在本机回环上），起来不说话、不连服务器。程序直接起，不套
systemd-run。新旧交替（一次新、一次旧），各 `--rounds` 次。量时间要机器安静：占着 quiet.pid（`quiet.py`），每一次前后读负载，
有别人占核、在编译、量尺在跑的那一次作废重量。

用法：startup.py <程序> [--pair /usr/bin/litemiyu] [--rounds 20] [--json 文件]
"""

import argparse
import json
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_run  # noqa: E402
import quiet  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
KEY = "ㄓ".encode()


def once(binary, env, work):
    start = time.perf_counter()
    pid, fd = pty_run.spawn([binary], env, cwd=work)
    out = b""
    box = echo = None
    try:
        while time.perf_counter() - start < 5.0:
            chunk = pty_run.pump(fd, 0.0005)
            if not chunk:
                continue
            out += chunk
            if box is None and scene.PROMPT in out:
                box = time.perf_counter() - start
                mark = len(out)
                os.write(fd, KEY)
            elif box is not None and KEY in out[mark:]:
                echo = time.perf_counter() - start
                break
    finally:
        pty_run.kill(pid, fd)
    return (box or 0) * 1000 or None, (echo or 0) * 1000 or None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--json")
    args = parser.parse_args()
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    os.makedirs(ROOT, exist_ok=True)
    out = {"binaries": [scene.binary_info(p) for p in progs], "rows": []}
    with tempfile.TemporaryDirectory(prefix="h32-startup-", dir=ROOT) as place:
        work = os.path.join(place, "work")
        os.makedirs(work)
        # 供应商地址指到本机一个没人听的端口：起来不说话，不连。
        env = scene.sandbox(place, "http://127.0.0.1:9/v1", None)
        for prog in progs:
            once(prog, env, work)  # 头一次起来写数据目录、读目录：不算。
        held = quiet.Held().__enter__()
        for i in range(args.rounds):
            for prog in progs:
                for attempt in range(5):
                    quiet.acquire()
                    with quiet.Watch() as watch:
                        box, echo = once(prog, env, work)
                    if not watch.spoiled:
                        break
                row = {"binary": prog, "round": i, "box_ms": box, "echo_ms": echo, "watch": watch.summary(), "attempts": attempt + 1}
                out["rows"].append(row)
                print(f"  {'新' if prog == progs[0] else '旧'} 第 {i} 次：输入框 {box:.2f} ms，能打字 {echo:.2f} ms，负载 {watch.loads[0]}→{watch.loads[-1]}",
                      file=sys.stderr, flush=True)
        for prog in progs:
            rs = [r for r in out["rows"] if r["binary"] == prog and r["echo_ms"]]
            xs = sorted(r["echo_ms"] for r in rs)
            bs = sorted(r["box_ms"] for r in rs)
            out.setdefault("summary", {})[prog] = {"n": len(xs), "echo_median": xs[len(xs) // 2], "echo_min": xs[0], "echo_max": xs[-1],
                                                   "box_median": bs[len(bs) // 2]}
        del held
    print(json.dumps(out.get("summary"), ensure_ascii=False), file=sys.stderr)
    if args.json:
        with open(args.json, "w") as f:
            json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
