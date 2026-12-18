#!/usr/bin/env python3
"""龙芯（`loongarch64-unknown-linux-musl`）的发行版照清单排函数。清单在一台 LoongArch 的机器上（真的龙芯内核）录一次、放进仓库：
`bench/loongarch64-order.txt`，一行一个函数，写的是解开以后的名字（`llvm-nm -C` 的写法，不带 crate 的哈希：哈希跟着版本号、
工具链变，名字不变），同 macOS 的 `bench/macos-order.txt`。

**为什么不像 x86_64、aarch64 那样发版时现录。** 发版的机器里没有龙芯的；在 x86_64 上交叉排（`tools/order.py --target`，录轨迹
在 qemu 的用户态模拟器里跑）补不到第 3b 步「本机上直接跑」那一段，模拟的 CPU 和真芯片挑的实现也可能不一样。所以清单在真内核上录，
发版时在 x86_64 上交叉编、照清单排：`tools/order.py --target loongarch64-unknown-linux-musl --listed bench/loongarch64-order.txt`
（`cargo xtask dist` 自己这样调）。同一份源码、同一个工具链、同一份清单，排出来的程序每次一字不差。

四步：

    loongarch64_order.py record <带符号的程序> <写到哪> [--jobs N] [--turns N] [--native-turns N] [--only 段,段]
        在龙芯的机器上跑（要 python3、gdb、openssl，不要 cargo、qemu）。程序是 `order.py --listed` 编的、没排过的那一份
        （`target/order-loongarch64-unknown-linux-musl/listed-base/litemiyu`，带符号）。照 `tools/order.py` 第 2 步的那几段剧本
        （空闲、说一句、拟真剧本、ACP、MCP、shell、子代理、各功能开一次……）录「头一次跑到的函数」的先后，再照第 3b 步在 gdb 里
        补拟真剧本几十轮（[`order.SEEDS`]），写出这一份程序的符号清单。某一段没做成不会让整个 `record` 失败：那一段的名字和
        报错记下来，接着录后面的段；全部录完以后，把做成的那些段照原来的办法合成清单并正常写出。结束时印一行汇总，写做成了几段、
        没做成的是哪几段。「空闲」（`idle`）和「说一句」（`talk`）这两类最基本的段里各至少有一段做成就算成功（退出码 0），
        否则以退出码 1 失败。环境变量 `LM2_LOONG_SKIP` 是逗号隔开的段名（`tools/order.py` 的 `SEGMENTS` 的键）：写在里面的段
        直接跳过不录，算进没做成的名单并注明是跳过的。
    loongarch64_order.py names <带符号的程序> <录好的清单（符号）> <写到哪>
        符号换成解开的名字（去掉重复的），写出来的换掉 `bench/loongarch64-order.txt`。在 x86_64 上跑（用 `llvm-nm`）。
    loongarch64_order.py write <带符号的程序> <清单（名字）> <写到哪>
        照这一份程序的符号表把名字换回符号（同一个名字有几个的都放；局部符号的编号后缀对不上的照去掉后缀的名字认），写成
        `--symbol-ordering-file` 的样子。对上的不到一半就退出码 1：清单太旧了，要重录。`order.py --listed` 调它（[`translate`]）。
    loongarch64_order.py _trace -d exec,nochain -D <命名管道> <程序> [参数…]
        只给 `record` 用：冒充 `qemu-loongarch64`，让 `order.py` 那几段剧本原样跑在真内核上（见下面「怎么录」）。

**怎么录。** 真内核上没有 `qemu -d exec`。`record` 在临时目录里放一个名叫 `qemu-loongarch64` 的小脚本（排在 `PATH` 最前面），
`order.py` 每段剧本照旧起「模拟器 + 程序」，起来的其实是 `_trace`：它先起一个 gdb 挂到自己身上（Yama 的 `ptrace_scope` 是 1
的机器上先用 `PR_SET_PTRACER` 准它挂），gdb 停在 `exec` 上，再 `exec` 成程序（进程号不变：剧本照进程号发信号、收退出码，和
模拟器那一路一样）。gdb 给程序里每个函数的入口下一次性的断点，停一次就把那个地址照 qemu 轨迹的写法写进命名管道
（`Trace 0: 0 [0/<地址>/0/0]`，第一行是入口），`order.py` 的读法、换函数名、排先后一个字不改。记的是函数头一次被调，同第 3b 步；
从中间跳进去、不经入口的记不到。程序再起的子进程（工具起的命令、跳板）gdb 不跟，同模拟器那一路只录主进程。

**录不到的**：第 3c 步（拆冷块：`bbsplit.ARCHES` 不认龙芯的指令；LLVM 在龙芯上能拆，但热的那段里跳到冷块的是条件跳转，
`R_LARCH_B21` 只够 ±4 MB、`R_LARCH_B16` 只够 ±128 kB，整个程序上链不链得过要先验）、第 3d 步（走法）、第 3e 步（照场景的位图
重排，要 qemu 插件）、第 4 步（只读数据：龙芯的目标说明写死了 `--no-rosegment`，只读数据和代码在同一个段里，`rodata.py` 设成不可读
的那几页会连代码一起拦；它的清单是 `.rodata..Lanon.<哈希>.<序号>` 这类输入段名，代码一改就变，没法像函数名那样录一次放进仓库）。
"""

import argparse
import ctypes
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
TRIPLE = "loongarch64-unknown-linux-musl"
LISTED = os.path.join(HERE, "loongarch64-order.txt")

# LLVM 给局部符号加的后缀（`llvm-nm -C` 印成 `.llvm.123`，或者 ` (.123)`）：编号跟着编法、代码变。
LOCAL_SUFFIX = re.compile(r"( \(\.\d+\)|\.llvm\.\d+)+$")

PR_SET_PTRACER = 0x59616D61

# gdb 里跑的那一段：等 `exec`，下断点，停一次写一行。环境变量：TR_PIPE（命名管道）、TR_TODO（[地址…] 的 JSON）、TR_READY。
INSIDE = r'''
import json, os
import gdb
for command in ("set pagination off", "set confirm off", "set breakpoint always-inserted on",
                "set detach-on-fork on", "set follow-fork-mode parent", "set follow-exec-mode same", "catch exec"):
    gdb.execute(command)
gdb.execute("handle SIGPIPE SIGCHLD SIGWINCH SIGALRM SIGUSR1 SIGUSR2 SIGTERM SIGHUP SIGINT SIGQUIT SIGTSTP SIGCONT "
            "SIGTTIN SIGTTOU SIGPROF SIGURG SIGIO nostop noprint pass")
open(os.environ["TR_READY"], "w").close()
try:
    gdb.execute("continue")
    gdb.execute("delete")
    todo = set(json.load(open(os.environ["TR_TODO"])))
    pc = int(gdb.parse_and_eval("$pc"))
    out = open(os.environ["TR_PIPE"], "w", buffering=1)
    out.write(f"Trace 0: 0 [0/{pc:x}/0/0]\n")
    for address in todo:
        gdb.Breakpoint(f"*{address:#x}", internal=True, temporary=True)
    while True:
        gdb.execute("continue")
        pc = int(gdb.parse_and_eval("$pc"))
        if pc in todo:
            todo.discard(pc)
            out.write(f"Trace 0: 0 [0/{pc:x}/0/0]\n")
except gdb.error:
    pass
'''


def nm():
    """解名字用的 nm：有 `llvm-nm` 用它（发版的机器上、`names`、`write` 都用它，两头解出来的一样），没有的用 binutils 的 `nm`。"""
    return shutil.which("llvm-nm") or "nm"


def functions(binary, tool=None):
    """程序里的函数：[(地址, 符号, 解开的名字)]，照地址排。"""
    tool = tool or nm()

    def listing(*flags):
        out = subprocess.run([tool, "--defined-only", "--numeric-sort", *flags, binary],
                             check=True, capture_output=True, text=True).stdout
        rows = []
        for line in out.splitlines():
            fields = line.split(None, 2)
            if len(fields) == 3 and fields[1] in "tTwW":
                rows.append((int(fields[0], 16), fields[2]))
        return rows

    raw, nice = listing(), listing("-C")
    if [a for a, _ in raw] != [a for a, _ in nice]:
        raise SystemExit(f"{tool} 和 {tool} -C 列出来的对不上")
    return [(address, symbol, name) for (address, symbol), (_, name) in zip(raw, nice)]


def read_lines(path):
    with open(path) as lines:
        return [line.rstrip("\n") for line in lines if line.strip()]


def translate(binary, listed, tool=None):
    """清单里的名字换成 `binary` 的符号，交回 (符号的清单, 说明)。对上的不到一半当场报错。"""
    by_name, by_plain = {}, {}
    for _, symbol, name in functions(binary, tool):
        by_name.setdefault(name, []).append(symbol)
        by_plain.setdefault(LOCAL_SUFFIX.sub("", name), []).append(symbol)
    names = read_lines(listed)
    order, placed, found = [], set(), 0
    for name in names:
        symbols = by_name.get(name) or by_plain.get(LOCAL_SUFFIX.sub("", name)) or []
        if symbols:
            found += 1
        for symbol in symbols:
            if symbol not in placed:
                placed.add(symbol)
                order.append(symbol)
    note = f"清单 {len(names)} 个名字，这一份里对上 {found} 个，写出 {len(order)} 个符号"
    if found * 2 < len(names):
        raise SystemExit(f"{note}：对上的不到一半，清单太旧了，照 bench/loongarch64_order.py 开头重录")
    return order, note


def write(binary, listed, out):
    order, note = translate(binary, listed)
    with open(out, "w") as stream:
        stream.write("\n".join(order) + "\n")
    print(note)


def names(binary, recorded, out):
    nice = {symbol: name for _, symbol, name in functions(binary)}
    wanted = read_lines(recorded)
    missing = [symbol for symbol in wanted if symbol not in nice]
    if missing:
        raise SystemExit(f"录好的清单里 {len(missing)} 个符号这一份程序里没有（例如 {missing[0]}）：不是照这一份录的")
    written = list(dict.fromkeys(nice[symbol] for symbol in wanted))
    with open(out, "w") as stream:
        stream.write("\n".join(written) + "\n")
    print(f"{len(wanted)} 个符号，解开、去掉重复的以后 {len(written)} 个名字")


def trace(argv):
    """`_trace -d exec,nochain -D <管道> <程序> [参数…]`（开头「怎么录」）：挂上 gdb，再 `exec` 成程序。"""
    if argv[:2] != ["-d", "exec,nochain"] or argv[2] != "-D":
        raise SystemExit(f"_trace 只认 qemu 录轨迹的那几个参数：{argv}")
    pipe, program, rest = argv[3], argv[4], argv[5:]
    work = tempfile.mkdtemp(prefix="trace-", dir=os.environ["TR_ROOT"])
    script, ready = os.path.join(work, "inside.py"), os.path.join(work, "ready")
    with open(script, "w") as f:
        f.write(INSIDE)
    env = dict(os.environ, TR_PIPE=pipe, TR_READY=ready)
    with open(os.path.join(work, "gdb.log"), "w") as log:
        gdb = subprocess.Popen(["gdb", "-q", "-nx", "-batch", "-x", script, "-p", str(os.getpid())],
                               env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                               start_new_session=True)
    ctypes.CDLL(None, use_errno=True).prctl(PR_SET_PTRACER, gdb.pid, 0, 0, 0)
    end = time.monotonic() + 600
    while not os.path.exists(ready):
        if gdb.poll() is not None or time.monotonic() > end:
            with open(os.path.join(work, "gdb.log")) as f:
                raise SystemExit(f"gdb 没挂上：{f.read()[-800:]}")
        time.sleep(0.05)
    os.execv(program, [program, *rest])


def run_each(order, tasks, binary, root, settle, turns, jobs):
    """一件一件地做 `tasks`（[`order.run_tasks`]）：每件单独收结果，没做成的那件只记下它的报错，不连累别的件，接着做后面的。
    交回 ({活: 结果}, {活: 报错})；同时最多做 `jobs` 件（大于 1 时每件各起一个进程，同 `order.run_tasks`）。"""
    results, errors = {}, {}

    def collect(task):
        try:
            return task, order.run_tasks([task], binary, None, root, settle, turns, jobs), None
        except (SystemExit, Exception) as exc:
            return task, None, str(exc) or type(exc).__name__

    if jobs <= 1:
        collected = map(collect, tasks)
    else:
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            collected = list(pool.map(collect, tasks))
    for task, out, error in collected:
        if error is None:
            results.update(out)
        else:
            errors[task] = error
    return results, errors


def record(args):
    """开头「四步」的 `record`。"""
    sys.path.insert(0, os.path.join(ROOT, "tools"))
    import order  # noqa: PLC0415

    binary = os.path.realpath(args.binary)
    order.configure(TRIPLE)
    if order.CROSS:
        raise SystemExit("record 要在龙芯的机器上跑（这台是 " + os.uname().machine + "）")
    for tool in ("gdb", "openssl", "nm", "readelf"):
        if shutil.which(tool) is None:
            raise SystemExit(f"要装 {tool}")
    started = time.monotonic()
    table = order.symbols(binary)
    os.makedirs(order.RUNS, exist_ok=True)
    root = tempfile.mkdtemp(prefix="lm2-loong-", dir=order.RUNS)
    low, high = order.text_range(binary)
    todo = os.path.join(root, "todo.json")
    with open(todo, "w") as f:
        json.dump(sorted({address for address, _ in table if low <= address < high}), f)
    # 剧本起程序时环境变量只留几样（`pty_run.PASSED`），断点表、临时目录写在小脚本里。
    shim = os.path.join(root, "bin")
    os.makedirs(shim)
    with open(os.path.join(shim, order.QEMU), "w") as f:
        f.write(f"#!/bin/sh\nTR_TODO='{todo}' TR_ROOT='{root}' exec {sys.executable} -I {os.path.abspath(__file__)} _trace \"$@\"\n")
    os.chmod(os.path.join(shim, order.QEMU), 0o755)
    os.environ["PATH"] = shim + os.pathsep + os.environ["PATH"]
    # 挂着 gdb，「开始了」那一轮要几十秒：后台命令睡 3 秒的话赶在这一轮说完之前结束，回报并进这一轮，录不到叫醒新一轮那一路
    # （[`fake_model.BACKGROUND_COMMAND`]）。
    os.environ.setdefault("LM2_BACKGROUND_SECONDS", "120")
    keys = order.segment_keys(args.turns, False)
    if args.only:
        keys = [k for k in keys if k in args.only.split(",")]
    skip = {k.strip() for k in os.environ.get("LM2_LOONG_SKIP", "").split(",") if k.strip()}
    skipped = [k for k in keys if k in skip]
    wanted = [k for k in keys if k not in skip]
    for k in skipped:
        print(f"{k}：跳过（LM2_LOONG_SKIP）", flush=True)
    results, errors = run_each(order, [f"trace:{k}" for k in wanted], binary, root, args.settle, args.turns, args.jobs)
    start_at = order.entry(binary)
    runs = []
    for k in wanted:
        task = f"trace:{k}"
        if task not in results:
            continue
        bad = None
        for name, addresses in results[task]:
            if not addresses:
                bad = f"{name}：没录到地址"
                break
            if (int(addresses[0], 16) - start_at) % 4096:
                bad = f"{name}：第一块 {addresses[0]} 不是程序的入口（起点没对齐到页）"
                break
        if bad is None:
            runs.extend((name, addresses) for name, addresses in results[task])
        else:
            errors[task] = bad
            del results[task]
    for k in keys:
        task = f"trace:{k}"
        if task in errors:
            print(f"{k} 没做成：{errors[task]}", flush=True)
    done = [k for k in keys if f"trace:{k}" in results]
    missed = [(k, "跳过") if k in skip else (k, "没做成")
              for k in keys if k in skip or f"trace:{k}" in errors]
    if runs:
        listed, added = order.first_touch(runs, table, binary)
        print("各段新添：" + "、".join(f"{name} {count}" for name, count in added)
              + f"，一共 {len(listed)} 个函数，{time.monotonic() - started:.0f} 秒", flush=True)
        if args.native_turns:
            plan_todo, plan = order.native_plan(binary, table, listed, added)
            tasks = []
            for seed, _most in order.SEEDS:
                here = os.path.join(root, "native", f"native-{seed}")
                os.makedirs(here, exist_ok=True)
                with open(os.path.join(here, "todo.json"), "w") as out:
                    json.dump(plan_todo, out)
                tasks.append(f"native:{seed}")
            native, native_errors = run_each(order, tasks, binary, os.path.join(root, "native"), args.settle,
                                             args.native_turns, args.jobs)
            for task in tasks:
                if task in native_errors:
                    print(f"{task} 没做成：{native_errors[task]}", flush=True)
            if native:
                listed, _parts, note = order.native_merge(plan, [native[t] for t in tasks if t in native])
                print(f"第 3b 步：{note}，{time.monotonic() - started:.0f} 秒", flush=True)
            else:
                print(f"第 3b 步：一遍也没做成，清单照前面做成的段写，{time.monotonic() - started:.0f} 秒", flush=True)
        with open(args.out, "w") as stream:
            stream.write("\n".join(listed) + "\n")
        shutil.rmtree(root, ignore_errors=True)
        print(f"{args.out}：{len(listed)} 个函数，一共 {time.monotonic() - started:.0f} 秒")
    else:
        listed = []
        shutil.rmtree(root, ignore_errors=True)
    failed = "、".join(f"{k}（{why}）" for k, why in missed) if missed else "无"
    basic = "idle" in done and "talk" in done
    if not basic:
        print("最基本的「空闲」（idle）和「说一句」（talk）没有各做成一段，算失败", flush=True)
    print(f"录成 {len(done)} 段，没做成 {len(missed)} 段：{failed}", flush=True)
    if not basic:
        raise SystemExit(1)


def main():
    if sys.argv[1:2] == ["_trace"]:
        trace(sys.argv[2:])
        return
    parser = argparse.ArgumentParser(description="龙芯的发行版照清单排函数（开头「四步」）")
    sub = parser.add_subparsers(dest="command", required=True)
    rec = sub.add_parser("record")
    rec.add_argument("binary")
    rec.add_argument("out")
    rec.add_argument("--jobs", type=int, default=3, help="几段同时录（默认 3）")
    rec.add_argument("--turns", type=int, default=3, help="拟真剧本那一段跑几轮（默认 3，同 order.py）")
    rec.add_argument("--settle", type=float, default=3.0, help="每段最后闲几秒（默认 3，同 order.py）")
    rec.add_argument("--native-turns", type=int, default=80, help="第 3b 步拟真剧本跑几轮（默认 80，0 是不跑）")
    rec.add_argument("--only", help="只录这几段（逗号分开，`order.SEGMENTS` 的键），试的时候用")
    for name, extra in (("names", "recorded"), ("write", "listed")):
        one = sub.add_parser(name)
        one.add_argument("binary")
        one.add_argument(extra)
        one.add_argument("out")
    args = parser.parse_args()
    if args.command == "record":
        record(args)
    elif args.command == "names":
        names(args.binary, args.recorded, args.out)
    else:
        write(args.binary, args.listed, args.out)


if __name__ == "__main__":
    main()
