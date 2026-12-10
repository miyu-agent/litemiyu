#!/usr/bin/env python3
"""量这一版的几条红线（下面列的那几条），排成一张表（每样三次取中位数，拟真剧本跑一次）。

    redlines.py <程序> [--skip-realuse] [--json 文件]

量法：程序照给的路径原地起，数据目录、工作目录在硬盘上的临时目录里（`realuse.py` 的 `--root`），连本机的 HTTPS
假服务器，缓存里有模型目录。量的几条：

- 1 空闲（刚打开、没说话）RSS；2 说一句「你好」以后闲下来 RSS；3 十个空闲窗口 PSS 合计；6 程序文件大小；
- 7～11 用 `realuse.py`（种子 1、80 轮），新程序和发行版（`--release`，默认 `/usr/bin/litemiyu`）交替各跑三次，取新程序
  的中位数：80 轮以后闲下来 RSS、全程最高（VmHWM，取最大）、匿名内存第 80 轮比第 1 轮多出的、真写到硬盘的字节；第 10 条是
  CPU 毫秒数的比例（新程序的中位数除以发行版的中位数）：这台机器的 CPU 频率在 2.0～5.1 GHz 之间变，毫秒数随机器忙闲差两成，
  同一时段交替量的比例才稳（2026-11-25 项目主人定）。

4（启动时间）只在机器闲时量的才作数，这里不量；5（打开一万轮的会话）要等程序会打开旧会话。
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fake_model  # noqa: E402
import measure  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402

HOST = ["systemd-run", "--user", "--scope", "-q", "-p", "MemorySwapMax=0"]
ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
LIMITS = {1: 512, 2: 2560, 3: 2048, 6: 4096, 7: 3072, 8: 4096, 9: 256, 10: 50, 11: 17920}
NAMES = {
    1: "空闲：刚打开、没说话（RSS）",
    2: "说一句以后闲下来（RSS）",
    3: "十个空闲窗口合计（PSS）",
    6: "程序文件",
    7: "拟真剧本 80 轮以后闲下来（RSS）",
    8: "运行中最高（VmHWM）",
    9: "匿名内存第 80 轮比第 1 轮多出",
    10: "拟真剧本 80 轮的 CPU，占发行版的",
    11: "拟真剧本 80 轮真写到硬盘",
}
UNITS = {10: "%"}


def start(binary, root, talk):
    """在 `root` 下摆数据目录、连 HTTPS 假服务器，起一个；`talk` 时说一句「你好」。交回 (pid, fd)。"""
    url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    pid, fd = pty_run.spawn([binary], env, host=HOST, cwd=work)
    out = pty_run.pump(fd, 1.5)
    if measure.PROMPT not in out:
        pty_run.kill(pid, fd)
        raise SystemExit(f"没画出输入框：{out[-300:]!r}")
    if talk:
        served = fake_model.served()
        os.write(fd, "你好".encode())
        pty_run.pump(fd, 0.3)
        os.write(fd, b"\r")
        for _ in range(100):
            pty_run.pump(fd, 0.1)
            if fake_model.served() > served:
                break
        pty_run.pump(fd, 3.0)
    else:
        pty_run.pump(fd, 2.0)
    return pid, fd


def one(binary, talk):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="lm2-redline-", dir=ROOT) as root:
        pid, fd = start(binary, root, talk)
        try:
            m = realuse.memory(realuse.target_pid(pid, os.path.basename(binary)), binary)
            return m["rss_kb"], m["hwm_kb"]
        finally:
            pty_run.kill(pid, fd)


def ten(binary):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="lm2-redline-", dir=ROOT) as root:
        started = []
        try:
            for i in range(10):
                started.append(start(binary, os.path.join(root, str(i)), False))
            total = 0
            for pid, _fd in started:
                total += realuse.memory(realuse.target_pid(pid, os.path.basename(binary)), binary)["pss_kb"]
            return total
        finally:
            for pid, fd in started:
                pty_run.kill(pid, fd)


def realuse_rows(binary):
    """拟真剧本 80 轮跑一次，交回第 1 轮、第 79、80 轮的那几行。`realuse.py` 交回的那一份写在这一次自己的临时目录里、读完删掉
    （2026-11-27 帮手六十：原来写在 `ROOT` 下一个固定名字的文件里，两份同时量的会互相盖掉）。"""
    os.makedirs(ROOT, exist_ok=True)
    here = os.path.dirname(os.path.abspath(__file__))
    with tempfile.TemporaryDirectory(prefix="lm2-redline-", dir=ROOT) as place:
        out = os.path.join(place, "realuse.json")
        subprocess.run([sys.executable, "-I", os.path.join(here, "realuse.py"), binary, "--turns", "80", "--every", "79",
                        "--settle", "2", "--json", out], check=True)
        with open(out) as f:
            return json.load(f)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("--skip-realuse", action="store_true")
    parser.add_argument("--release", default="/usr/bin/litemiyu", help="第 10 条拿来比的发行版（默认装好的 2026.11.2）")
    parser.add_argument("--json")
    args = parser.parse_args()
    binary = os.path.abspath(args.binary)
    got = {}
    idle = [one(binary, False) for _ in range(3)]
    talked = [one(binary, True) for _ in range(3)]
    got[1] = statistics.median(r for r, _ in idle)
    got[2] = statistics.median(r for r, _ in talked)
    got[3] = statistics.median(ten(binary) for _ in range(3))
    got[6] = os.path.getsize(binary) // 1024
    peak = max(h for _, h in idle + talked)
    if not args.skip_realuse:
        # 新程序和发行版交替各跑三次（第 10 条照比例判：同一时段、同样条件，CPU 的频率对两边一样）。
        mine, theirs = [], []
        for _ in range(3):
            mine.append(realuse_rows(binary))
            theirs.append(realuse_rows(os.path.abspath(args.release)))
        firsts, lasts = [r[0] for r in mine], [r[-1] for r in mine]
        got[7] = statistics.median(r["rss_kb"] for r in lasts)
        peak = max(peak, max(row["hwm_kb"] for rows in mine for row in rows))
        got[9] = statistics.median((b["heap_kb"] + b["anon_kb"]) - (a["heap_kb"] + a["anon_kb"]) for a, b in zip(firsts, lasts))
        ms_mine = statistics.median(r["cpu_ms"] for r in lasts)
        ms_theirs = statistics.median(r[-1]["cpu_ms"] for r in theirs)
        got[10] = 100.0 * ms_mine / ms_theirs
        print(f"第 10 条：新程序 {[r['cpu_ms'] for r in lasts]} ms，发行版 {[r[-1]['cpu_ms'] for r in theirs]} ms", file=sys.stderr)
        got[11] = statistics.median(r["disk_written_kb"] for r in lasts)
    got[8] = peak
    print(f"\n{'#':>2}  {'量什么':<28} {'量到':>10} {'上限':>10}  结果")
    failed = False
    for k in sorted(got):
        unit = UNITS.get(k, "kB")
        ok = got[k] <= LIMITS[k]
        failed |= not ok
        print(f"{k:>2}  {NAMES[k]:<28} {got[k]:>8.0f} {unit:<2}{LIMITS[k]:>8} {unit:<2} {'过' if ok else '超'}")
    if args.json:
        with open(args.json, "w") as f:
            json.dump({str(k): v for k, v in got.items()}, f, ensure_ascii=False, indent=1)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
