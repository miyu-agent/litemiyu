#!/usr/bin/env python3
"""macOS 的发行版照清单排函数（LM-48）。`cargo xtask dist` 在 macOS 上调它。

Linux 的发行版每次编的时候在模拟器里现录轨迹（`order.py`）；macOS 上没有那套工具，也没法在 CI 上现录（要一份连标准库
一起带执行计数的程序、再带页探针一轮轮补，见 `bench/macos/README.md`），所以录好的清单放在仓库里：`bench/macos-order.txt`，
一行一个函数，写的是解开以后的名字（`nm -C` 的写法，不带 crate 的哈希：哈希跟着版本号、工具链变，名字不变）。

2026-11-22 在一台 M1 上量的（`ps` 的 RSS，160×45 的伪终端）：照清单排过的比没排的，空闲 5.4 → 4.0 MB，发过一句话
11.3 → 8.6 MB，真连 HTTPS 第二次起 17.3 → 14.1 MB；程序的代码段在内存里的 6.1 → 3.15 MB（一页 16 kB，没排的时候跑过的
函数散在各处）。

两步：

    macos_order.py write <带符号的程序> <清单> <写到哪>
        照带符号的那一份的符号表，把清单里的名字换成这一份里的符号（同一个名字有几个的都算，清单里有、这一份里没有的
        跳过；局部符号的编号后缀对不上的照去掉后缀的名字认；清单里的公共片段 `OUTLINED_FUNCTION_<n>` 不认，照这一份的反汇编
        把每个函数调的片段跟在它后面），写成苹果链接器 `-order_file` 认的样子。对上的不到清单的一半就退出码 1：清单太旧了，要重录。
    macos_order.py check <照它重链过的带符号的程序> <上一步写的>
        核对排上了没有：清单里的符号是不是都挤在代码最前面。没排上的退出码 1。

重录完以后（`bench/macos/iterate.py`，2026-12-01 加）：

    macos_order.py names <带符号的程序> <录好的清单（符号）> <旧的清单（名字）> <写到哪>
        旧的清单原样在前（一行不改、先后不变，这一份里对不上的也留着），后面照录好的清单的先后接上旧清单里没有的名字
        （符号换成解开的名字，去掉重复的）。写出来的换掉 `bench/macos-order.txt`。

照真用清单重排（2026-12-08 帮手一百六十三，MC-1 用 Linux 上录的，MC-2 加上 Mac 上自己录的）：

    macos_order.py real <带符号的程序> <旧的清单（名字）> <写到哪>
        两种真用清单：`tools/profiles/macos/` 是在 Mac 上录的（解开的名字，见那个目录的 README），`tools/profiles/real/` 的几份
        （修饰过的名字）和 `tools/profiles/blocks/甲.txt` 里的函数名是 Linux 上录的，用系统的 `c++filt` 解开。都和这一份的
        `nm -C` 名字比（两边都去掉 LLVM 给局部符号加的 ` (.123)`、`.llvm.123` 后缀）。先后一层层接，后面的层里只放前面没放过的：
        Mac 起来（`Mac-起来`、`Mac-钥匙串-起来`）；Linux 起来（`HTTPS-起来`、`甲-起来`，再加旧清单前 700 个里哪份真用清单都没有、
        名字像 macOS 专有的）；Mac 说一句；Linux 说一句（`HTTPS-说一句`、`甲-说一句`、`头一次-说一句`）；Mac 走完（`Mac-走完`、
        `Mac-头一次-起来`）；Linux 走完（`HTTPS-走完`、`甲-走完`、块清单）；两个子进程（`Mac-钥匙串子进程`、`Mac-设置页子进程`）；
        旧清单余下的，照原来的先后。每放一个函数，紧跟着放它调的苹果链接器抽出来的公共片段（`OUTLINED_FUNCTION_<n>`，照 `otool -tV`
        的反汇编、头一次调到的先后，还没放过的）：这些片段没有源码里的名字、录不到，不跟着放就散在清单区外面。只在 Linux 上有的
        （musl、libc、`linux`、`futex` 那几支）这一份里对不上，自然跳过。写出来的换掉 `bench/macos-order.txt`。

注意去符号要在链接以后单做（`strip`）：让 cargo 照 profile 里的 `strip = true` 一步做完的话，链接器不照清单排
（2026-11-22 量到：那样编出来的和没排的一样）。

只用系统自带的 `nm`（苹果的 `nm -C` 认 Rust 的名字）。
"""

import os
import re
import subprocess
import sys

# 清单里的符号挤在最前面这么多字节以内算排上了：它们自己的大小合计，再让出这么多（夹在中间的对齐、合并的函数）。
SLACK = 256 * 1024
# 至少这么大比例的符号在最前面才算排上了。
PLACED = 0.95


# LLVM 给局部符号加的后缀（`nm -C` 印成 ` (.123)`，或者 `.llvm.123`）：编号跟着编法、代码变。
LOCAL_SUFFIX = re.compile(r"( \(\.\d+\)|\.llvm\.\d+)+$")
# 苹果链接器抽出来的公共片段的名字（清单里的、`nm -C` 印的）：编号每次链接都变。
OUTLINED = re.compile(r"_?OUTLINED_FUNCTION_\d+$")


def functions(binary):
    """程序里的函数：[(地址, 符号, 解开的名字)]，照地址排。"""
    def listing(*flags):
        out = subprocess.run(["nm", "-n", *flags, binary], check=True, capture_output=True, text=True).stdout
        rows = []
        for line in out.splitlines():
            fields = line.split(None, 2)
            if len(fields) == 3 and fields[1] in "tT":
                rows.append((int(fields[0], 16), fields[2]))
        return rows

    raw, nice = listing(), listing("-C")
    if [a for a, _ in raw] != [a for a, _ in nice]:
        raise SystemExit("nm 和 nm -C 列出来的对不上")
    return [(address, symbol, name) for (address, symbol), (_, name) in zip(raw, nice)]


def write(binary, listed, out):
    # 局部符号的后缀（` (.1089)`、`.llvm.123`）每编一次都可能变（改了别处的代码，同一个函数的编号就换了）：照原名对不上的，
    # 再照去掉后缀的名字对（MC-4，2026-12-08：只改了读钥匙串那几个文件，清单里 48 个带编号的热函数照原名全对不上，被挤到清单区
    # 外面，起来时代码常驻多了 650 kB）。去掉后缀以后同名的几个都放（同上面「同一个名字有几个的都算」）。
    #
    # 苹果链接器抽出来的公共片段（`OUTLINED_FUNCTION_<n>`）的编号每次链接都重排，清单里记下的编号换一次代码就指到别的片段上
    # （MC-4 量到：只改了读钥匙串那几个文件，照 MC-3 的清单排出来的起来时代码常驻 944 → 1424 kB）。所以清单里的片段名字不用，
    # 每放一个函数，照这一份的反汇编把它调的片段紧跟着放（同 `real` 的做法）。
    by_name, by_plain, nice = {}, {}, {}
    for _, symbol, name in functions(binary):
        by_name.setdefault(name, []).append(symbol)
        by_plain.setdefault(LOCAL_SUFFIX.sub("", name), []).append(symbol)
        nice[symbol] = name
    calls = outlined_calls(binary, nice)
    with open(listed) as lines:
        names = [line.rstrip("\n") for line in lines if line.strip() and not OUTLINED.match(line)]
    order, found, placed = [], 0, set()

    def place(symbols):
        symbols = [s for s in symbols if s not in placed]
        placed.update(symbols)
        order.extend(symbols)

    for name in names:
        symbols = by_name.get(name) or by_plain.get(LOCAL_SUFFIX.sub("", name)) or []
        if symbols:
            found += 1
            place(symbols)
            for callee in calls.get(LOCAL_SUFFIX.sub("", name), []):
                place(by_name.get(callee, []))
    with open(out, "w") as stream:
        stream.write("\n".join(order) + "\n")
    print(f"清单 {len(names)} 个名字，这一份里对上 {found} 个，写出 {len(order)} 个符号")
    if found * 2 < len(names):
        raise SystemExit("清单里的名字对上的不到一半：清单太旧了，照 bench/macos/README.md 重录")


def check(binary, order):
    with open(order) as lines:
        wanted = {line.strip() for line in lines if line.strip()}
    rows = functions(binary)
    sizes = {}
    for index, (address, symbol, _) in enumerate(rows):
        sizes[symbol] = (rows[index + 1][0] - address) if index + 1 < len(rows) else 0
    there = [symbol for _, symbol, _ in rows if symbol in wanted]
    if not there:
        raise SystemExit("清单里的符号这一份里一个都没有")
    front = rows[0][0] + sum(sizes[symbol] for symbol in there) + SLACK
    placed = sum(1 for address, symbol, _ in rows if symbol in wanted and address < front)
    print(f"清单里的 {len(there)} 个符号，排在最前面 {(front - rows[0][0]) // 1024} kB 以内的 {placed} 个")
    if placed < len(there) * PLACED:
        raise SystemExit("没排上：链接器没照清单排（是不是让 cargo 顺手去了符号）")


def names(binary, recorded, old, out):
    nice = {symbol: name for _, symbol, name in functions(binary)}
    with open(old) as lines:
        kept = [line.rstrip("\n") for line in lines if line.strip()]
    have = set(kept)
    added = []
    with open(recorded) as lines:
        for line in lines:
            name = nice.get(line.strip())
            if name and name not in have:
                have.add(name)
                added.append(name)
    with open(out, "w") as stream:
        stream.write("\n".join(kept + added) + "\n")
    print(f"旧的清单 {len(kept)} 个名字原样在前，接上 {len(added)} 个，一共 {len(kept) + len(added)} 个")


# 真用清单（`real`）：仓库的根、起来那一截里认 macOS 专有的看旧清单的前多少个、局部符号的后缀、像 macOS 专有的名字、
# 苹果链接器抽出来的公共片段（反汇编里 `b`/`bl` 到它的那一行）。
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REAL_START = 700
MAC_ONLY = re.compile(r"macos|darwin|apple|keychain|security_framework|core_foundation|CoreFoundation|kqueue|mach_|::mach::"
                      r"|Sec[A-Z]|CF[A-Z]|osascript|pbpaste|pbcopy|clipboard::image::mac|__litemiyu_keychain|tls::keychain", re.I)
OUTLINED_CALL = re.compile(r"\tbl?\t(_OUTLINED_FUNCTION_\d+)$")


def demangled(path, blocks=False):
    """一份 Linux 上录的真用清单解开的名字（照原来的先后、去掉重复的）。块清单只取 `f ` 开头那几行的函数名。"""
    with open(path) as lines:
        if blocks:
            raw = [line[2:].strip() for line in lines if line.startswith("f ")]
        else:
            raw = [line.strip() for line in lines if line.strip() and not line.startswith("#")]
    out = subprocess.run(["c++filt"], input="\n".join(raw) + "\n", check=True, capture_output=True, text=True).stdout
    return list(dict.fromkeys(line for line in out.splitlines() if line))


def recorded_on_mac(path):
    """一份 Mac 上录的真用清单（已经是解开的名字，`#` 开头的是说明）。"""
    with open(path) as lines:
        return [line.rstrip("\n") for line in lines if line.strip() and not line.startswith("#")]


def outlined_calls(binary, nice):
    """{解开的名字（去掉后缀）: [它调的公共片段的解开的名字…]}，照反汇编里头一次调到的先后。"""
    out = subprocess.run(["otool", "-tV", binary], check=True, capture_output=True, text=True).stdout
    calls, current = {}, None
    for line in out.splitlines():
        if line.endswith(":") and not line.startswith(("0", "(")):
            current = nice.get(line[:-1])
            continue
        found = OUTLINED_CALL.search(line)
        callee = nice.get(found.group(1)) if found and current else None
        if callee:
            listed = calls.setdefault(LOCAL_SUFFIX.sub("", current), [])
            if callee not in listed:
                listed.append(callee)
    return calls


def real(binary, old, out):
    def plain(name):
        return LOCAL_SUFFIX.sub("", name)

    here, nice = {}, {}
    for _, symbol, name in functions(binary):
        here.setdefault(plain(name), []).append(name)
        nice[symbol] = name
    calls = outlined_calls(binary, nice)
    profiles = os.path.join(ROOT, "tools", "profiles")

    def linux(*names):
        return [n for name in names for n in demangled(os.path.join(profiles, "real", name + ".txt"))]

    def mac(*names):
        return [n for name in names for n in recorded_on_mac(os.path.join(profiles, "macos", name + ".txt"))]

    with open(old) as lines:
        kept = [line.rstrip("\n") for line in lines if line.strip()]
    every = set()
    for name in os.listdir(os.path.join(profiles, "real")):
        if name.endswith(".txt"):
            every |= {plain(n) for n in demangled(os.path.join(profiles, "real", name))}
    for name in os.listdir(os.path.join(profiles, "macos")):
        if name.endswith(".txt"):
            every |= {plain(n) for n in recorded_on_mac(os.path.join(profiles, "macos", name))}
    block_names = demangled(os.path.join(profiles, "blocks", "甲.txt"), blocks=True)
    every |= {plain(n) for n in block_names}
    layers = [
        ("Mac 起来", mac("Mac-起来", "Mac-钥匙串-起来")),
        ("Linux 起来", linux("HTTPS-起来", "甲-起来")
         + [n for n in kept[:REAL_START] if plain(n) not in every and MAC_ONLY.search(n)]),
        ("Mac 说一句", mac("Mac-说一句")),
        ("Linux 说一句", linux("HTTPS-说一句", "甲-说一句", "头一次-说一句")),
        ("Mac 走完", mac("Mac-走完", "Mac-头一次-起来")),
        ("Linux 走完", linux("HTTPS-走完", "甲-走完") + block_names),
        ("子进程", mac("Mac-钥匙串子进程", "Mac-设置页子进程")),
        ("旧清单余下", kept),
    ]
    seen, written = set(), []

    def place(key):
        seen.add(key)
        written.extend(here[key])

    for tag, group in layers:
        placed = following = 0
        for name in group:
            key = plain(name)
            if key in seen or key not in here:
                continue
            place(key)
            placed += 1
            for callee in calls.get(key, []):
                if plain(callee) not in seen and plain(callee) in here:
                    place(plain(callee))
                    following += 1
        print(f"{tag}：{len(group)} 个名字，放了 {placed} 个，跟着放的公共片段 {following} 个")
    written = list(dict.fromkeys(written))
    with open(out, "w") as stream:
        stream.write("\n".join(written) + "\n")
    print(f"写出 {len(written)} 个名字")


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "real":
        real(*sys.argv[2:])
    elif len(sys.argv) == 6 and sys.argv[1] == "names":
        names(*sys.argv[2:])
    elif len(sys.argv) == 5 and sys.argv[1] == "write":
        write(sys.argv[2], sys.argv[3], sys.argv[4])
    elif len(sys.argv) == 4 and sys.argv[1] == "check":
        check(sys.argv[2], sys.argv[3])
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
