#!/usr/bin/env python3
"""重新打开大会话（帮手三十二，2026-11-26；第 3 项）。

先照 `overhead.py` 的剧本（`走到N`：一步读一段大文件、两步读一行的小文件）给每个程序各造一个约 `--target` 个 token（默认 88 万）
的会话，闲着退掉（造会话是重活，开始前看 quiet.pid，有人在量就等）。然后在同一个数据目录、同一个工作目录里起 `litemiyu -c`，记：
- 到输入框（`❯`）画出来；
- 到看到历史：最后那一句回答（「走到了」）出现在屏幕上；
- 到能打字：看到历史以后敲一个字，到这个字显示出来。
都从起进程算起，毫秒。新旧交替各 `--runs` 次，取中位数和范围。量时间要机器安静：拿 quiet.pid。程序直接起，不套 systemd-run。

用法：reopen.py <程序> [--pair /usr/bin/litemiyu] [--runs 7] [--target 880000] [--json 文件]
"""

import argparse
import json
import os
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import overhead  # noqa: E402
import quiet  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
MARK = "走到了".encode()
KEY = "ㄓ".encode()


def reopen(binary, env, work):
    t0 = time.monotonic()
    w = scene.Window(binary, env, work, args=("-c",), host=False)
    try:
        seen = b""
        box = hist = None
        while hist is None:
            if time.monotonic() - t0 > 60:
                raise TimeoutError(f"一分钟没看到历史：{w.out[-300:]!r}")
            chunk = w.pump(0.002)
            seen = (seen + chunk)[-1 << 20:]
            now = time.monotonic()
            if box is None and scene.PROMPT in seen:
                box = now
            if MARK in seen:
                hist = now
        os.write(w.fd, KEY)
        w.wait_for(KEY, 30)
        echo = time.monotonic()
        return {"box_ms": (box - t0) * 1000 if box else None, "history_ms": (hist - t0) * 1000, "echo_ms": (echo - t0) * 1000}
    finally:
        w.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--pair")
    parser.add_argument("--runs", type=int, default=7)
    parser.add_argument("--target", type=int, default=880_000)
    parser.add_argument("--json")
    args = parser.parse_args()
    os.makedirs(ROOT, exist_ok=True)
    progs = [os.path.abspath(args.binary)] + ([os.path.abspath(args.pair)] if args.pair else [])
    places, made = [], []
    try:
        for prog in progs:
            quiet.wait_free()
            place = tempfile.mkdtemp(prefix="h32-reopen-", dir=ROOT)
            places.append(place)
            srv, _timed, w, env, work = overhead.walk(prog, place, args.target, 10_000, 2)
            w.close()
            made.append((prog, srv, env, work, max(r["size"] for r in srv.records)))
            print(f"  造好了 {prog}：最后一个请求体 {made[-1][4] // 1024} kB（约 {made[-1][4] // 4} token）", file=sys.stderr, flush=True)
        out = {"target": args.target, "made": [{"binary": scene.binary_info(p), "last_request": s} for p, _, _, _, s in made], "runs": []}
        for run in range(args.runs):
            for prog, _srv, env, work, _size in made:
                for attempt in range(4):
                    with quiet.Held() as held:
                        with quiet.Watch() as watch:
                            r = reopen(prog, env, work)
                    if not watch.spoiled:
                        break
                r.update(binary=prog, run=run, load_at_start=held.load, watch=watch.summary(), attempts=attempt + 1)
                out["runs"].append(r)
                print(f"  {os.path.basename(os.path.dirname(prog))}：输入框 {r['box_ms']:.0f} ms，看到历史 {r['history_ms']:.0f} ms，能打字 {r['echo_ms']:.0f} ms，负载 {held.load}",
                      file=sys.stderr, flush=True)
                if args.json:
                    with open(args.json, "w") as f:
                        json.dump(out, f, ensure_ascii=False, indent=1)
    finally:
        for _p, srv, *_ in made:
            srv.close()
        import shutil
        for place in places:
            shutil.rmtree(place, ignore_errors=True)


if __name__ == "__main__":
    main()
