#!/usr/bin/env python3
"""照执行轨迹把函数里没走过的基本块拆出去：`tools/order.py` 调它，不单独用（2026-11-28 帮手六十二，照帮手五十七的实验做进来）。

**为什么。** 排函数是按函数排的：跑到的函数挨着排在代码段前面。但一个被跑到的函数里，大半是没走过的分支（出错、少见的情况），
和热的代码混在同一页里。2026-11-27 量到，常驻的代码页里真执行过的字节只有 35%～40%。

**做法。** LLVM 有 Propeller 用的那一套基本块分段：
- `-basic-block-address-map` 在程序里留一张表 `.llvm_bb_addr_map`：每个函数每个基本块的编号、起点、长度（[`bbmap`]）。它不改代码。
- `-basic-block-sections=<清单>` 照清单（[`write_list`] 写的 `v1` 格式：`f <函数名>`、`c <块的编号…>`）把每个函数里列出来的
  块留在原处、照列的先后排，没列的放进 `.text.split.<函数>`，符号是 `<函数>.cold`。清单里没有的函数整个不动。

`order.py` 第 1 遍就带着这两个参数（清单是只有 `v1` 一行的空清单，代码和不带时逐字节一样，见 `order.py` 开头第 1 步）。模拟器
录的轨迹本来就是一块一块的地址（每个翻译块的起点）：每个翻译块从起点延到第一条跳转、调用、返回（[`executed`]，模拟器的翻译块在
这些地方结束，中间顺着落进下一个基本块的，下一块也算执行过），落在哪些基本块上就算哪些块执行过。一个函数里执行过的块照原来的
先后排成一簇（入口那一块 0 号在最前），写成清单（[`write_list`]）。

**清单错了 LLVM 不报。** 块的编号、函数名对不上的，LLVM 照常编，只是拆得不准。所以带清单编出来以后要核对（[`verify`]）：清单里
的函数在程序的表里找得到几个；找得到的里面，入口那一段里的块是不是正好是清单列的那些。对上的太少就停下。

认跳转的那一处认两个架构（照程序的 ELF 头里的机器号挑，[`ARCHES`]）：x86_64（[`BRANCH`]，binutils 的 `objdump` 反汇编）和
aarch64（[`A64_BRANCH`]，工具链的 `llvm-objdump` 反汇编：在 x86_64 上交叉时 binutils 认不得 aarch64；2026-11-28 帮手七十一加的）。
别的架构不拆（`order.py` 的 `split_ok`）。两个架构认「进得去的冷块」的办法不一样（[`cold_blocks`]）：x86_64 的跳转表存绝对地址，
扫只读数据认得出；aarch64 的跳转表存相对的偏移，认不出，改认「没有哪条直接跳转、也不是顺着落进来的块」。

要装：工具链的 `llvm-readobj`（`rustup component add llvm-tools`，和 rustc 同一版 LLVM：`.llvm_bb_addr_map` 的格式随 LLVM 的
版本变，系统里装的别的版本的 LLVM 不一定认得）；x86_64 另要 binutils 的 `objdump`，aarch64 另要同一个组件里的 `llvm-objdump`。
"""

import bisect
import os
import re
import subprocess

# 基本块的清单放在 `order.py` 编译目录里的这个名字下（`--reuse` 也照这个名字在借来的清单旁边找）；空的清单只有头一行。
LIST = "bbsections.txt"
EMPTY = "v1\n"
# 基本块的地址表所在的段（去符号时一起去掉）、拆出去的冷的部分的符号名的结尾。
SECTION = ".llvm_bb_addr_map"
COLD = ".cold"
# x86_64 上结束一个翻译块的指令（跳转、调用、返回、系统调用、陷入）：objdump 印的助记符。
BRANCH = re.compile(r"^(j\w+|call\w*|ret\w*|ud2|hlt|syscall|int3|lret|iret\w*)$")
INSTRUCTION = re.compile(r"^\s+([0-9a-f]+):\s+(\S+)(?:\s+([0-9a-f]+) <)?")
# x86_64 上顺着落不下去的（无条件的跳转、返回、陷入）：[`cold_blocks`] 认「顺着落进来的块」只在 aarch64 上用，x86_64 不用。
STOP = re.compile(r"^(jmp\w*|ret\w*|ud2|hlt|lret|iret\w*)$")
# aarch64 上结束一个翻译块的指令（`llvm-objdump` 印的助记符）：跳转、带条件的跳转、比较后跳、测位后跳、调用、返回、带指针认证的
# 几种、系统调用、陷入。直接跳转的目标印成 `0x<地址> <符号>`，前面可能有寄存器、立即数（`cbz w0, 0x…`、`tbz w0, #3, 0x…`）。
A64_BRANCH = re.compile(r"^(b|bl|br|blr|ret|b\.\w+|bc\.\w+|cbn?z|tbn?z|svc|hvc|smc|brk|udf|hlt|eret\w*|ret\w+|br\w+|blr\w+)$")
A64_STOP = re.compile(r"^(b|br|ret|ret\w+|br\w+|brk|udf|hlt|eret\w*)$")
A64_INSTRUCTION = re.compile(r"^\s+([0-9a-f]+):\s+(\S+)(?:\s+(?:\S+,\s*)*0x([0-9a-f]+) <)?")
# ELF 头里的机器号 → (反汇编用的程序, 认指令的那一行, 结束翻译块的, 顺着落不下去的)。
ARCHES = {
    0x3E: ("objdump", INSTRUCTION, BRANCH, STOP),
    0xB7: ("llvm-objdump", A64_INSTRUCTION, A64_BRANCH, A64_STOP),
}
# 一个翻译块最多认这么多条指令（模拟器的翻译块有上限；防一块落在没认出跳转的长串里一直往下延）。
LONGEST = 512
# 拆出去的不到这么多字节的函数不拆（[`write_list`]）：省下的不到一条缓存行，拆出去的那一小块却常常是照数据走的分支（路径长短、
# 终端宽窄），量的那一次走了、录的那一次没走，就为它带进一片 64 kB（2026-11-28 量到起来闲着时 `cells::tail_marked` 拆出去的 55 个
# 字节带进了冷的那一截的一片）。照 2026-11-28 那一遍：这样的函数 1135 个，一共 30 kB。
SMALLEST = 64
# 核对（[`verify`]）的门槛：清单里的函数在程序的表里找得到的、找得到的里入口那一段正好对上的，各要这么多成以上。
FOUND, EXACT = 0.9, 0.9


def llvm_tool(name):
    """工具链里 `llvm-tools` 组件带的程序（同 rustc 一版 LLVM）。"""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, capture_output=True, text=True).stdout.strip()
    verbose = subprocess.run(["rustc", "-vV"], check=True, capture_output=True, text=True).stdout
    host = next(line.split()[1] for line in verbose.splitlines() if line.startswith("host:"))
    path = os.path.join(sysroot, "lib", "rustlib", host, "bin", name)
    if not os.path.exists(path):
        raise SystemExit(f"工具链里没有 {name}：要装 llvm-tools 组件（rustup component add llvm-tools），"
                         "或者给 order.py 加 --no-split 不拆冷块")
    return path


def bbmap(binary):
    """程序里 `.llvm_bb_addr_map` 那张表：[(函数名, [[(块的编号, 起点, 终点)…] 每一段…])]，起点是程序里的地址。没拆的函数只有一段；
    拆过的，入口那一块（0 号）所在的是热的那一段，别的段是拆出去的。"""
    text = subprocess.run([llvm_tool("llvm-readobj"), "--bb-addr-map", binary], check=True,
                          capture_output=True, text=True).stdout
    functions, name, ranges, base, block = [], None, None, None, None
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("Name: "):
            if name is not None:
                functions.append((name, ranges))
            name, ranges = stripped[6:], []
        elif stripped.startswith("Base Address: "):
            base = int(stripped.split()[-1], 16)
            ranges.append([])
        elif stripped.startswith("ID: "):
            block = int(stripped[4:])
        elif stripped.startswith("Offset: ") and block is not None:
            offset = int(stripped.split()[-1], 16)
        elif stripped.startswith("Size: ") and block is not None:
            size = int(stripped.split()[-1], 16)
            ranges[-1].append((block, base + offset, base + offset + size))
            block = None
    if name is not None:
        functions.append((name, ranges))
    if not functions:
        raise SystemExit(f"{binary} 里没有 .llvm_bb_addr_map：编的时候没带 -basic-block-address-map")
    return functions


def machine(binary):
    """程序的 ELF 头里的机器号（`e_machine`）：[`ARCHES`] 里没有的停下。"""
    with open(binary, "rb") as elf:
        head = elf.read(20)
    number = int.from_bytes(head[18:20], "little")
    if number not in ARCHES:
        raise SystemExit(f"{binary}：机器号 {number:#x} 的程序不会拆冷块（只认 x86_64、aarch64）")
    return number


def _rows(binary):
    """反汇编成 [(起点, 助记符, 直接跳转、调用的目标或 None)]，照地址的先后；交回 (这些行, 这个架构的 [`ARCHES`] 那一项)。"""
    arch = ARCHES[machine(binary)]
    tool = arch[0] if arch[0] == "objdump" else llvm_tool(arch[0])
    listing = subprocess.run([tool, "-d", "--no-show-raw-insn", "-w", binary], check=True,
                             capture_output=True, text=True).stdout
    rows = []
    for line in listing.splitlines():
        found = arch[1].match(line)
        if found:
            target = found.group(3)
            rows.append((int(found.group(1), 16), found.group(2), int(target, 16) if target else None))
    rows.sort()
    return rows, arch


def instructions(binary, rows=None):
    """反汇编：(每条指令的起点, 每条的终点, 是不是结束翻译块的那种, 直接跳转、调用的目标或 None)，照地址的先后。"""
    rows, arch = rows or _rows(binary)
    branch = arch[2]
    starts = [row[0] for row in rows]
    ends = [rows[i + 1][0] if i + 1 < len(rows) else rows[i][0] + 1 for i in range(len(rows))]
    stops = [bool(branch.match(row[1])) for row in rows]
    targets = [row[2] if branch.match(row[1]) else None for row in rows]
    return starts, ends, stops, targets


def executed(blocks, code):
    """翻译块的起点（程序里的地址）→ 真执行过的 (起, 止) 区间：从起点延到第一条结束翻译块的指令（含）。"""
    starts, ends, stops, _targets = code
    spans = []
    for address in blocks:
        at = bisect.bisect_left(starts, address)
        if at >= len(starts) or starts[at] != address:
            continue
        last, count = at, 0
        while last < len(starts) - 1 and count < LONGEST and not stops[last]:
            last += 1
            count += 1
        spans.append((address, ends[last]))
    return spans


def archived(map_file):
    """链接地图里从归档（`.rlib`、`.a` 里的成员）链进来的函数名。整个程序一起 LTO 以后，程序自己、依赖、标准库的代码都在 LTO 生成
    的那一个目标文件里，清单在生成它的时候读；不进 LTO 的只有 `compiler_builtins`（它在自己编的时候就生成了代码），它照编它那一刻
    清单文件里是什么拆，和这一次的清单无关：cargo 只看参数，不看清单的内容，编过一次就不再编。所以它的函数不写进清单，拆不拆不随
    编译目录里留着什么变（2026-11-28 量到：同一份清单在新的编译目录里编，`compiler_builtins` 的 `u128_div_rem` 拆了，程序差 32 个
    字节）。"""
    found = set()
    with open(map_file, errors="replace") as f:
        for line in f:
            at = line.find(":(.text.")
            if at < 0 or not line[:at].endswith(")"):
                continue
            name = line[at + 8:].rstrip().rstrip(")")
            for prefix in ("hot.", "unlikely.", "startup.", "exit.", "split."):
                if name.startswith(prefix):
                    name = name[len(prefix):]
                    break
            found.add(name)
    return found


# 真用时录下的块级清单（LG-1，2026-12-08 帮手一百五十五）：`tools/profiles/blocks/<谁>.txt`，每个函数三行：`f <修饰过的名字>`、
# `c <执行到的块的编号…>`、`n <录的那一份程序里这个函数有几个块> <最大的编号>`。录法：记录版（qemu 插件，只记执行过的指令地址）
# 在排好的成品上跑，照成品不去符号的那一份的 `.llvm_bb_addr_map` 把地址归到块（成品拆过冷块，块的编号还是原来的）。为什么要它：
# 项目主人真用 180 秒执行到的代码里有 19 kB 落在拆出去的冷的部分（136 个函数），在 16 kB 一段的切段下（VS-1）光为这些就多碰 38 段
# （他一共碰 133 段）；第 2 步的轨迹是实验室走的路，盖不住真用时走的分支。
BLOCK_PROFILES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "profiles", "blocks")


# 去掉名字修饰、再去掉 crate 的那一截哈希（`lm2_ui[8722f9876b82d145]::…` → `lm2_ui::…`）以后的名字：换源码以后 crate 的哈希会变
# （依赖、编译参数一变，`-C metadata` 就变，整个 crate 的修饰名跟着变；2026-12-08 主线 `661058a` 上照修饰名认，REC-1、REC-2 那几份
# 清单七成的名字认不出），真用时录下的清单照这个认（LG-1）。
HASH = re.compile(r"\[[0-9a-f]{16}\]")


def plain_names(names):
    """[修饰过的名字…] → [去掉修饰、去掉 crate 哈希的名字…]（同样的先后）。用 binutils 的 `c++filt`（认 Rust 的 v0 修饰）。"""
    names = list(names)
    if not names:
        return []
    # 名字后面的 `.cold`（拆出去的冷的部分）、`.<数>`（LTO 复制出来的局部函数）`c++filt` 会去掉，留着它们另接回去，不然几个并成一个。
    bases, tails = [], []
    for n in names:
        cut = n.find(".", 2) if n.startswith("_R") else -1
        bases.append(n if cut < 0 else n[:cut])
        tails.append("" if cut < 0 else n[cut:])
    out = subprocess.run(["c++filt"], input="\n".join(bases) + "\n", check=True, capture_output=True, text=True).stdout.split("\n")
    return [HASH.sub("", s) + tail for s, tail in zip(out[:len(names)], tails)]


def translate(wanted, present):
    """`wanted`（别的一份程序里录的修饰名）照去掉哈希的名字对到 `present`（这一份程序里的修饰名）上：交回 {录的名字: 这一份里的名字}。
    名字本来就一样的直接用；去掉哈希以后这一份里有几个同名的（不同 crate 里的同一条路径），不认。"""
    present = list(dict.fromkeys(present))
    have = set(present)
    out = {n: n for n in wanted if n in have}
    rest = [n for n in dict.fromkeys(wanted) if n not in have]
    if rest:
        by_plain = {}
        for name, plain in zip(present, plain_names(present)):
            by_plain.setdefault(plain, []).append(name)
        for name, plain in zip(rest, plain_names(rest)):
            got = by_plain.get(plain)
            if got and len(got) == 1:
                out[name] = got[0]
    return out


def profile_blocks(functions, directory=BLOCK_PROFILES):
    """[`BLOCK_PROFILES`] 里的块级清单对到这一份程序（[`bbmap`] 的 `functions`）上：交回 ({函数的下标: 块的编号}, 说明)。只认名字
    一样、块的个数和最大的编号都一样的函数（源码改过的函数编号不一定还对得上，对不上的不用，LLVM 照错的编号拆不报错）。"""
    index, shape = {}, {}
    for k, (name, ranges) in enumerate(functions):
        if name not in index:
            ids = [b for blocks_ in ranges for b, _lo, _hi in blocks_]
            index[name] = k
            shape[name] = (len(ids), max(ids) if ids else -1)
    got, note = {}, []
    if not os.path.isdir(directory):
        return got, "没有块级的真用清单"
    for f in sorted(os.listdir(directory)):
        if not f.endswith(".txt"):
            continue
        with open(os.path.join(directory, f)) as lines:
            recorded = [line[2:].strip() for line in lines if line.startswith("f ")]
        here = translate(recorded, list(index))
        name = ids = None
        used = changed = missing = 0
        with open(os.path.join(directory, f)) as lines:
            for line in lines:
                if line.startswith("f "):
                    name = here.get(line[2:].strip(), line[2:].strip())
                elif line.startswith("c ") and name:
                    ids = {int(x) for x in line[2:].split()}
                elif line.startswith("n ") and name and ids is not None:
                    count, top = (int(x) for x in line[2:].split())
                    if name not in index:
                        missing += 1
                    elif shape[name] != (count, top):
                        changed += 1
                    else:
                        got.setdefault(index[name], set()).update(ids)
                        used += 1
                    name = ids = None
        note.append(f"{f[:-4]} 用上 {used} 个函数，块对不上的 {changed} 个、认不出名字的 {missing} 个")
    return got, "块级的真用清单：" + "；".join(note)


def write_list(binary, blocks, path, map_file):
    """照 `blocks`（执行过的翻译块的起点，程序里的地址）写基本块分段的清单到 `path`，交回说明。`binary` 是带
    `.llvm_bb_addr_map`、没拆过的那一份（第 1 遍），`map_file` 是同一次链接的链接地图（认哪些函数不在 LTO 里，[`archived`]）。
    块级的真用清单（[`BLOCK_PROFILES`]）里执行到的块也算执行过（LG-1）。"""
    functions = bbmap(binary)
    outside = archived(map_file)
    spans = executed(sorted(set(blocks)), instructions(binary))
    every = sorted((lo, hi, index, block) for index, (_name, ranges) in enumerate(functions)
                   for blocks_ in ranges for block, lo, hi in blocks_ if hi > lo)
    lows = [entry[0] for entry in every]
    hot = {}
    for start, end in spans:
        at = max(bisect.bisect_right(lows, start) - 1, 0)
        while at < len(every) and every[at][0] < end:
            lo, hi, index, block = every[at]
            if hi > start:
                hot.setdefault(index, set()).add(block)
            at += 1
    real, real_note = profile_blocks(functions)
    for index, ids in real.items():
        hot.setdefault(index, set()).update(ids)
    lines, seen, skipped, small, kept = ["v1"], set(), 0, 0, 0
    counted = {"functions": 0, "blocks": 0, "hot_blocks": 0, "hot_bytes": 0, "cold_bytes": 0}
    for index, (name, ranges) in enumerate(functions):
        # 同名的（不同 crate 里的局部函数）LLVM 照名字认不出是哪一个，只写第一个。
        if index not in hot or name in seen:
            continue
        seen.add(name)
        if name in outside:
            skipped += 1
            continue
        ids = hot[index] | {0}
        cold = sum(hi - lo for blocks_ in ranges for block, lo, hi in blocks_ if block not in ids)
        if 0 < cold < SMALLEST:
            small += 1
            kept += cold
            continue
        layout = sorted((lo, block) for blocks_ in ranges for block, lo, _hi in blocks_)
        cluster = [0] + [block for _lo, block in layout if block in ids and block != 0]
        lines += [f"f {name}", "c " + " ".join(map(str, cluster))]
        counted["functions"] += 1
        counted["hot_blocks"] += len(cluster)
        for blocks_ in ranges:
            for block, lo, hi in blocks_:
                counted["blocks"] += 1
                counted["hot_bytes" if block in ids else "cold_bytes"] += hi - lo
    with open(path, "w") as out:
        out.write("\n".join(lines) + "\n")
    return (f"基本块清单：{counted['functions']} 个函数，{counted['blocks']} 个块里执行过的 {counted['hot_blocks']} 个；"
            f"这些函数里执行过的块 {counted['hot_bytes'] // 1024} kB 留在原处，没执行过的 {counted['cold_bytes'] // 1024} kB 拆出去；"
            f"不在 LTO 里、不写进清单的 {skipped} 个；没执行过的不到 {SMALLEST} 个字节、不拆的 {small} 个（{kept // 1024} kB）；{real_note}")


def read_list(path):
    """读清单：{函数名: [块的编号…]}。"""
    listed, name = {}, None
    with open(path) as f:
        for line in f:
            if line.startswith("f "):
                name = line[2:].strip()
            elif line.startswith("c ") and name is not None:
                listed[name] = [int(n) for n in line[2:].split()]
    return listed


def last_ids(binary):
    """没拆过的那一份（第 1 遍）里每个函数最大的块编号：{函数名: 编号}。[`verify`] 用它认出拆的时候 LLVM 新加的块。"""
    found = {}
    for name, ranges in bbmap(binary):
        found.setdefault(name, max((block for blocks in ranges for block, _lo, _hi in blocks), default=0))
    return found


def verify(binary, path, strict=True, original=None):
    """带清单编出来的 `binary` 真照清单拆了：清单里的函数在程序的表里找得到的要有 [`FOUND`] 成，找得到的里入口那一段的块
    正好是清单列的那些（多出来的块拆出去了）的要有 [`EXACT`] 成；不够的停下（清单错了 LLVM 不报，见开头）。交回说明。
    `strict` 是假的（`--reuse` 借来的清单，只能看趋势）只说不停。

    `original` 是没拆过的那一份的 [`last_ids`]：入口那一段里编号比原来最大的还大的块是拆的时候 LLVM 新加的，不算多出来的。
    aarch64 上有（2026-11-28 帮手七十一量到 2293 个函数里 1374 个）：带条件的跳转、比较后跳只够得着 ±1 MB、±32 kB，热的那一段
    要跳进拆到远处的冷的部分时，LLVM 在热的那一段里另加一个只有一条远跳的块（编号接在原来的后面）；x86_64 上的条件跳转够得着
    ±2 GB，不加。"""
    listed = read_list(path)
    if not listed:
        return "基本块清单是空的：没拆"
    functions = {}
    for name, ranges in bbmap(binary):
        functions.setdefault(name, ranges)
    found = exact = split = added = 0
    for name, cluster in listed.items():
        ranges = functions.get(name)
        if ranges is None:
            continue
        found += 1
        entry = next((blocks for blocks in ranges if any(block == 0 for block, _lo, _hi in blocks)), None)
        top = (original or {}).get(name)
        got = {block for block, _lo, _hi in entry or ()}
        added_here = {block for block in got if top is not None and block > top}
        if entry is not None and got - added_here == set(cluster):
            exact += 1
            added += len(added_here)
        if len(ranges) > 1:
            split += 1
    # 清单里没有却拆了的：照别的清单编的（编译目录里留着的 `compiler_builtins`，见 [`archived`]），程序不再只随这一份清单定。
    stray = sorted(name for name, ranges in functions.items() if len(ranges) > 1 and name not in listed)
    note = (f"核对拆分：清单里 {len(listed)} 个函数，程序里找得到 {found} 个，其中入口那一段正好是清单列的块的 {exact} 个，"
            f"拆出了冷的部分的 {split} 个；清单里没有却拆了的 {len(stray)} 个"
            + (f"；入口那一段里 LLVM 新加的块 {added} 个" if original is not None else ""))
    if strict and (found < FOUND * len(listed) or exact < EXACT * found):
        raise SystemExit(f"{note}：对上的太少，清单没照它拆（函数名、块的编号对不上？），不出这一份")
    if strict and stray:
        raise SystemExit(f"{note}（{'、'.join(stray[:3])}）：编译目录里留着照别的清单编的代码，删掉编译目录再排")
    return note


def cold_blocks(binary, listed_names=(), every=False):
    """拆出去的冷的部分里每个基本块的起点：[(地址, `<函数>.cold`)]，给本机那一段下断点用（`tools/sweep.py` 只在函数的入口下断点，
    冷的部分是从热的部分跳进来的，跳到的多半不是它的第一个字节）。`listed_names` 里的冷的部分已经排过了，不交回。

    只交回进得去的块：冷的部分里的第一块、热的部分（或者别的函数）直接跳进来的块、只读数据里存着它的地址的块（跳转表）。
    别的块只从同一段冷的部分里的块走进去，进这一段时已经停过一次、整段排上了。`every` 是真的（位置无关的程序：跳转表存的是
    相对的偏移，[`table_targets`] 认不出；`order.py` 交叉时在模拟器里认，块多少不费事）交回每一块。

    aarch64（2026-11-28 帮手七十一）：跳转表存的是相对的偏移（不是位置无关的程序也一样），扫只读数据认不出；改认「可能是跳转表跳进来
    的块」：没有哪条直接跳转、调用以它为目标，前一条指令又是顺着落不下去的（[`A64_STOP`]），这样的块只有经间接跳转才进得去，
    都交回。这比 x86_64 多交回一些（同一段冷的部分里经跳转表互相跳的块也算进去），少不了。"""
    rows = _rows(binary)
    starts, _ends, _stops, targets = instructions(binary, rows)
    x86 = rows[1][0] == "objdump"
    if not x86:
        stop = rows[1][3]
        # 前一条指令顺着落不下去的块的起点（没有直接跳转以它为目标的这种只有间接跳转进得去）。
        after_stop = {rows[0][i + 1][0] for i in range(len(rows[0]) - 1) if stop.match(rows[0][i][1])}
    # 同一个基本块的起点只下一个断点（[`bbmap`] 里同名的函数各列一遍）。
    sources = {}
    for at, target in enumerate(targets):
        if target is not None:
            sources.setdefault(target, []).append(starts[at])
    tables = table_targets(binary) if x86 else set()
    found = []
    skip = set(listed_names)
    for name, ranges in bbmap(binary):
        symbol = name + COLD
        if len(ranges) < 2 or symbol in skip:
            continue
        for blocks in ranges:
            if any(block == 0 for block, _lo, _hi in blocks) or not blocks:
                continue
            low = min(lo for _b, lo, _hi in blocks)
            high = max(hi for _b, _lo, hi in blocks)
            for _block, lo, _hi in sorted(blocks, key=lambda b: b[1]):
                outside = any(not low <= source < high for source in sources.get(lo, ()))
                indirect = not x86 and lo not in sources and lo in after_stop
                if every or lo == low or outside or lo in tables or indirect:
                    found.append((lo, symbol))
    return list(dict(found).items())


def table_targets(binary):
    """只读数据里 8 个字节对齐存着的、落在代码段里的值（跳转表里的绝对地址：不是位置无关的程序，跳转表存的是绝对地址）。"""
    listing = subprocess.run(["readelf", "-SW", binary], check=True, capture_output=True, text=True).stdout
    text = data = None
    for line in listing.splitlines():
        fields = line.replace("[ ", "[").split()
        if len(fields) > 5 and fields[1] == ".text":
            text = (int(fields[3], 16), int(fields[3], 16) + int(fields[5], 16))
    found = set()
    with open(binary, "rb") as elf:
        for line in listing.splitlines():
            fields = line.replace("[ ", "[").split()
            if len(fields) > 5 and fields[1].startswith(".rodata") and fields[2] == "PROGBITS":
                elf.seek(int(fields[4], 16))
                data = elf.read(int(fields[5], 16))
                offset = (-int(fields[3], 16)) % 8
                for at in range(offset, len(data) - 7, 8):
                    value = int.from_bytes(data[at:at + 8], "little")
                    if text and text[0] <= value < text[1]:
                        found.add(value)
    return found
