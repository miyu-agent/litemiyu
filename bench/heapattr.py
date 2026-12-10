#!/usr/bin/env python3
"""把 heaptrack 的数据按本仓库的模块归账（线-主干 阶段 0a）。

先用 heaptrack_print 导出火焰图格式的栈（每行「根;…;叶 字节数」，`-t 0` 不缩短模板，名字里才有 crate 和模块）：

    heaptrack_print -f heap.zst -t 0 --flamegraph-cost-type leaked -F leaked.stacks   # 程序被杀那一刻还活着的
    heaptrack_print -f heap.zst -t 0 --flamegraph-cost-type peak -F peak.stacks       # 堆最高的那一刻

再：

    heapattr.py modules <栈文件> [--depth 3] [--top 25]        每条栈算到离分配最近的那一帧本仓库函数的模块头上
    heapattr.py callers <栈文件> <模块> [--chain 6] [--top 6]  经过这个模块的那些栈，从它往根数几层，照调用链合计

「本仓库」照 litemiyu 的 crate 名认：litemiyu、lm_engine、lm_kernel、lm_heap。
"""

import argparse
import collections
import re

OURS = re.compile(r"((?:litemiyu|lm_engine|lm_kernel|lm_heap)::[A-Za-z0-9_:]+)")


def path(frame):
    """一帧里本仓库的那一段路径，只留小写开头的段（去掉类型名、闭包）。没有的交回 None。"""
    m = OURS.search(frame)
    if not m:
        return None
    return "::".join(p for p in m.group(1).split("::") if p and p[0].islower())


def stacks(name):
    for line in open(name):
        stack, _, n = line.rstrip("\n").rpartition(" ")
        yield stack.split(";"), int(n)


def modules(args):
    by = collections.Counter()
    total = 0
    for frames, n in stacks(args.file):
        total += n
        if not n:
            continue
        key = None
        for f in reversed(frames):
            p = path(f)
            if p:
                key = "::".join(p.split("::")[: args.depth])
                break
        if key is None:
            first = next((f.strip()[:60] for f in frames if f.strip() and not f.startswith("0x")), "未解出")
            key = f"(不经本仓库：{first})"
        by[key] += n
    print(f"{args.file}：合计 {total / 1024:.0f} kB")
    for k, v in by.most_common(args.top):
        print(f"{v / 1024:8.0f} kB  {v * 100 / total:5.1f}%  {k}")


def callers(args):
    by = collections.Counter()
    total = 0
    for frames, n in stacks(args.file):
        if not n or args.module not in ";".join(frames):
            continue
        chain = []
        for f in reversed(frames):
            p = path(f)
            if p and (not chain or chain[-1] != p):
                chain.append(p)
        start = next((i for i, p in enumerate(chain) if args.module in p), 0)
        by[" ← ".join(chain[start : start + args.chain])] += n
        total += n
    print(f"经过 {args.module} 的：{total / 1024:.0f} kB")
    for k, v in by.most_common(args.top):
        print(f"{v / 1024:8.0f} kB  {k[:400]}")


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="what", required=True)
    m = sub.add_parser("modules")
    m.add_argument("file")
    m.add_argument("--depth", type=int, default=3)
    m.add_argument("--top", type=int, default=25)
    c = sub.add_parser("callers")
    c.add_argument("file")
    c.add_argument("module")
    c.add_argument("--chain", type=int, default=6)
    c.add_argument("--top", type=int, default=6)
    args = parser.parse_args()
    (modules if args.what == "modules" else callers)(args)


if __name__ == "__main__":
    main()
