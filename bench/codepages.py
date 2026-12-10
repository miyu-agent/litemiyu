#!/usr/bin/env python3
"""常驻页逐页记下来（帮手六十七，2026-11-30）：红线第 8 条的代码页为什么一遍一个样，第 1 条空闲时是哪几类页。

    codepages.py realuse <程序> [--runs 6] [--json 文件]   拟真剧本 80 轮（`realuse.py`，每一轮都停下量），每一轮记下程序
                                                          文件里常驻的页（读 /proc/<pid>/pagemap）、RSS、VmHWM
    codepages.py realuse <程序>… --turns 20 --prime-cache         只跑 20 轮；每一遍起来以前把程序文件的页缓存换成小块（同 tools/selfcheck.py）
    codepages.py idle <程序>… [--runs 3] [--json 文件]      照红线第 1 条的起法（`redlines.start`）起来闲着，记 smaps 里每一类
                                                          的 RSS 和程序文件里常驻的页

记下来的页是「这一页在这个进程里映着、在内存里」（pagemap 的第 63 位），以页号（虚地址 / 4096）记，照装载段分「代码」「只读」；
对到符号、清单上另用 `tools/` 外面的脚本做（要同一次链接留下的不去符号的那一份）。只读 /proc，不改被量的程序；内存的单元
照 `realuse.py`、`redlines.py` 的起法禁 swap。
"""

import argparse
import ctypes
import json
import mmap
import os
import struct
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_run  # noqa: E402
import realuse  # noqa: E402
import redlines  # noqa: E402

PAGE = 4096


def resident(pid, binary):
    """程序文件映进来的每一段里常驻的页：{"code": [页号…], "rodata": [页号…]}。"""
    exe = os.path.realpath(binary)
    found = {"code": [], "rodata": [], "code_off": []}
    spans = []
    with open(f"/proc/{pid}/maps") as maps:
        for line in maps:
            fields = line.split()
            if len(fields) >= 6 and fields[5] == exe:
                lo, hi = (int(x, 16) for x in fields[0].split("-"))
                spans.append((lo, hi, "code" if "x" in fields[1] else "rodata", int(fields[2], 16)))
    with open(f"/proc/{pid}/pagemap", "rb") as pm:
        for lo, hi, kind, offset in spans:
            pm.seek(lo // PAGE * 8)
            raw = pm.read((hi - lo) // PAGE * 8)
            for i, (entry,) in enumerate(struct.iter_unpack("<Q", raw)):
                if entry >> 63 & 1:
                    found[kind].append(lo // PAGE + i)
                    if kind == "code":
                        # 这一页在程序文件里的偏移（位置无关的程序每次装在不同的地方，偏移不变；tools/selfcheck.py 照它认清单区）。
                        found["code_off"].append(offset + i * PAGE)
    return found


def drop_cache(path):
    """刷盘、丢掉 `path` 的页缓存（`posix_fadvise(DONTNEED)`，不要 root；有别的进程映着的页丢不掉），交回丢完以后还在页缓存里的 kB（`mincore`）。"""
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
        return cached_kb(fd)
    finally:
        os.close(fd)


def prime_cache(path):
    """把 `path` 的页缓存换成一页一页的小块（`--prime-cache`、`tools/selfcheck.py` 的量法）：先丢掉（[`drop_cache`]），再关掉预读
    （`POSIX_FADV_RANDOM`）一页一页地读回来。程序缺页时系统一次映进来的是页缓存里的一整块：`cp` 写出来的、丢了以后被整份顺着
    读过的是大块（另一台测试机上 256 kB 上下），`strip` 写出来的、这样读回来的是一页一页的，缺页时照 `fault_around_bytes`（64 kB）
    映。同一份程序换了页缓存的样子，清单区外面常驻的代码页能差三倍（2026-11-30 帮手九十八量的），这样量出来的只看程序的排法。
    交回 (丢完剩下的 kB, 读回来以后在页缓存里的 kB)。"""
    left = drop_cache(path)
    fd = os.open(path, os.O_RDONLY)
    try:
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_RANDOM)
        size = os.fstat(fd).st_size
        for at in range(0, size, PAGE):
            os.pread(fd, 1, at)
        return left, cached_kb(fd)
    finally:
        os.close(fd)


def cached_kb(fd):
    """`fd` 这个文件还有多少在页缓存里（kB，`mincore`）；读不了的交回 `None`。"""
    size = os.fstat(fd).st_size
    pages = (size + PAGE - 1) // PAGE
    libc = ctypes.CDLL(None, use_errno=True)
    libc.mmap.restype = ctypes.c_void_p
    libc.mmap.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_long)
    libc.munmap.argtypes = (ctypes.c_void_p, ctypes.c_size_t)
    libc.mincore.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_ubyte))
    address = libc.mmap(None, size, mmap.PROT_READ, mmap.MAP_SHARED, fd, 0)
    if address in (None, ctypes.c_void_p(-1).value):
        return None
    try:
        vec = (ctypes.c_ubyte * pages)()
        if libc.mincore(address, size, vec) != 0:
            return None
        return sum(v & 1 for v in vec) * PAGE // 1024
    finally:
        libc.munmap(address, size)


def run_realuse(binary, runs, turns=80, root=None):
    out = []
    original = realuse.memory
    for _ in range(runs):
        seen = []

        def memory(pid, path, seen=seen):
            m = original(pid, path)
            seen.append({"rss_kb": m["rss_kb"], "hwm_kb": m["hwm_kb"], "parts_kb": m["parts_kb"], "pages": resident(pid, path)})
            return m

        realuse.memory = memory
        os.makedirs(root or redlines.ROOT, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="lm2-codepages-", dir=root or redlines.ROOT) as place:
            sys.argv = ["realuse.py", binary, "--turns", str(turns), "--every", "1", "--settle", "1",
                        "--root", place, "--json", os.path.join(place, "rows.json")]
            realuse.main()
        realuse.memory = original
        for n, row in enumerate(seen, 1):
            row["turn"] = n
        out.append(seen)
    return out


def run_idle(binary, runs):
    out = []
    os.makedirs(redlines.ROOT, exist_ok=True)
    for _ in range(runs):
        with tempfile.TemporaryDirectory(prefix="lm2-codepages-", dir=redlines.ROOT) as root:
            pid, fd = redlines.start(binary, root, False)
            try:
                prog = realuse.target_pid(pid, os.path.basename(binary))
                m = realuse.memory(prog, binary)
                out.append({"rss_kb": m["rss_kb"], "parts_kb": m["parts_kb"], "pages": resident(prog, binary)})
            finally:
                pty_run.kill(pid, fd)
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("mode", choices=["realuse", "idle"])
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--runs", type=int, default=0)
    parser.add_argument("--turns", type=int, default=80, help="realuse：拟真剧本跑几轮（默认 80）")
    parser.add_argument("--drop-cache", action="store_true",
                        help="每一遍起来以前刷盘、丢掉程序文件的页缓存：程序自己缺页时读进来")
    parser.add_argument("--prime-cache", action="store_true",
                        help="每一遍起来以前把程序文件的页缓存换成一页一页的小块（prime_cache，tools/selfcheck.py 的量法）")
    parser.add_argument("--json", required=True)
    args = parser.parse_args()
    got = {os.path.abspath(b): [] for b in args.binaries}
    # 几份程序交替：一份一遍，轮着来（同一时段的负载对每一份一样）。
    for n in range(args.runs or (6 if args.mode == "realuse" else 3)):
        for binary in got:
            with open("/proc/loadavg") as f:
                print(f"{binary} 第 {n + 1} 遍，负载 {' '.join(f.read().split()[:3])}", file=sys.stderr, flush=True)
            if args.prime_cache:
                left, back = prime_cache(binary)
                print(f"  页缓存：丢完剩 {left} kB，读回来 {back} kB", file=sys.stderr, flush=True)
            elif args.drop_cache:
                drop_cache(binary)
            got[binary] += run_realuse(binary, 1, args.turns) if args.mode == "realuse" else run_idle(binary, 1)
    with open(args.json, "w") as f:
        json.dump(got, f)


if __name__ == "__main__":
    main()
