"""读页探针（`pagetrace.c`）写出来的记录，对到符号上（2026-12-01 帮手一百三十一从 `tracerun.py` 拆出来，`walkrun.py` 也用）。只用标准库，
Mac 自带的 Python 3.9 也能跑。

记录：头 3 个 u64（代码段的虚拟地址、页大小、记了几次），之后每次 4 个 u64（页、pc、地址、时刻的纳秒）。一个目录里可以有几份
（`<进程号>.bin`：程序自己起的子进程各写各的），合在一起算。
"""
import bisect
import collections
import os
import struct
import subprocess


def load(paths):
    """几份记录合起来：交回 (页大小, [(页, pc, 地址, 秒)…]，照时刻排)。"""
    page, hits = None, []
    for path in paths:
        with open(path, "rb") as f:
            raw = f.read()
        if len(raw) < 24:
            continue
        _base, page, n = struct.unpack("<QQQ", raw[:24])
        for i in range(n):
            pg, pc, addr, ns = struct.unpack("<QQQQ", raw[24 + i * 32: 56 + i * 32])
            hits.append((pg, pc, addr, ns / 1e9))
    hits.sort(key=lambda h: h[3])
    return page or 16384, hits


def records(directory):
    """目录里的几份记录（`*.bin`）。"""
    return sorted(os.path.join(directory, n) for n in os.listdir(directory) if n.endswith(".bin"))


class Symbols:
    """带符号的程序里的 __TEXT 各节和函数（`otool -l`、`nm -n`）。"""

    def __init__(self, binary):
        self.secs = []
        for block in subprocess.run(["otool", "-l", binary], capture_output=True, text=True).stdout.split("Section\n")[1:]:
            f = dict(l.split(None, 1) for l in block.strip().splitlines()[:8] if len(l.split(None, 1)) == 2)
            if f.get("segname", "").strip() == "__TEXT":
                self.secs.append((int(f["addr"], 16), int(f["size"], 16), f["sectname"].strip()))
        rows = [l.split() for l in subprocess.run(["nm", "-n", binary], capture_output=True, text=True).stdout.splitlines()]
        self.rows = [(int(r[0], 16), r[2]) for r in rows if len(r) == 3 and r[1] in "tTsS"]
        self.starts = [a for a, _ in self.rows]

    def sym(self, a):
        k = bisect.bisect_right(self.starts, a) - 1
        return self.rows[k][1] if k >= 0 else "?"

    def sec(self, a):
        return next((name for s, z, name in self.secs if s <= a < s + z), "(头)")


def classify(syms, page, hits, listed, label=lambda t: ""):
    """交回 (每一页照第一次碰到的那一下分的类 Counter, 碰过的页数, 去重以后的行 [(页, 类, 名字, 谁碰的, 段落)…])。
    `label(秒)` 照时刻交回那一刻在哪一段；同一个 (页, 名字) 只留第一次（最早的段落）。"""
    kinds, first, seen, rows = collections.Counter(), set(), set(), []
    for pg, pc, addr, at in hits:
        executing = pc // page == addr // page
        where = syms.sec(addr)
        name = syms.sym(addr)
        kind = ("执行" if executing else "读") + " " + where + ("" if where != "__text" else ("（清单里的函数）" if name in listed else "（清单外的函数）"))
        if pg not in first:
            first.add(pg)
            kinds[kind] += 1
        if (pg, kind, name) in seen:
            continue
        seen.add((pg, kind, name))
        rows.append((pg, kind, name, syms.sym(pc), label(at)))
    return kinds, len(first), rows


def write(result, rows):
    """一行一个：页、类、名字、`<- 谁碰的`、段落（`iterate.sh` 取第 3 格）。照页排。"""
    with open(result, "w") as dump:
        for pg, kind, name, who, label in sorted(rows):
            dump.write(f"{pg}\t{kind}\t{name}\t<- {who}\t{label}\n")
