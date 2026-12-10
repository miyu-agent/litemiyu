#!/usr/bin/env python3
"""排函数补一段在本机上直接跑的（不经模拟器）：`tools/order.py` 的第 2b 步调它，不单独用。

**为什么。** 模拟器里录的轨迹和本机上跑的不全一样：模拟出来的 CPU 和这台机器的不一样，ring、标准库照 CPU 有什么指令挑实现
（AES、ChaCha20、SHA 的几种写法），本机挑的那几个函数模拟器里一个都跑不到；模拟器又慢，拟真剧本只录得了几轮，几十轮以后才走到的
路（读回、压缩的计划、打开日志的几处）也录不到。这些函数散在清单以外的代码里，每碰一处带进 64 kB 一片邻居：2026-11-25 量到
拟真剧本 80 轮以后清单以外的代码页有 676 kB，分在 11 片里（录 3 轮、录 20 轮都一样）。

**做法。** 在 gdb 里起第 1 步那一份不去符号的程序（伪终端里，`realuse.py` 的假模型和小项目），进 `main` 以后给清单以外的
每一个函数的入口下一个一次性的断点（停一次就删掉，`breakpoint always-inserted`：不在每次停下时把几千个断点拔了再插）。程序在
本机上直接跑，照拟真剧本说 `turns` 轮；每停一次记下是哪个函数、照先后。跑完以后清单接上这些函数（排在模拟器录的后面，不影响
前面的先后）。程序真跑的那一截全是本机的速度，只有每个函数头一次被调时停一下。

记的是函数头一次被调，同模拟器那一段记「头一次跑到」一样；从中间跳进去、不经入口的（几乎只有手写的汇编）记不到。断点也可以下在
函数中间（`order.py` 拆冷块时给拆出去的冷的部分里进得去的块下，`tools/bbsplit.py`）。

**每一次停下记在哪一截**（[`PHASES`]，2026-11-28 帮手六十二）：起来、画出输入框、闲 [`IDLE`] 秒是第 0 截，说第 1 轮那一句起是
第 1 截，说第 2 轮起是第 2 截。`order.py` 把第 0 截碰到的接在模拟器录的「空闲」那几个函数后面，第 1 截碰到的接在「说一句」后面，
别的照旧接在全屏那几段后面：本机上起来、说第一句时才走的路（模拟器模拟的 CPU 不一样、拆冷块以后有的分支只在本机上走）要和
空闲、说一句的那一截挨在一起，不然一起来就多带进一片 64 kB。

**交叉时在模拟器里代替**（[`emulated`]，2026-11-28 帮手七十一）：在 x86_64 上交叉排 aarch64 的，程序跑不了原生的，gdb 里起不来。
同一段剧本改在模拟器里跑（`qemu-<架构> -d in_asm`：模拟器每翻译一块就印出这一块的每条指令的地址，一块只翻译一次，比录轨迹的
`-d exec,nochain` 少几个数量级的字），断点换成「这个地址有没有被翻译过」：清单以外的函数入口、冷的部分里的块，头一次出现的照先后
记下、记在哪一截。这样补到的是「模拟器里拟真剧本 80 轮才走到的路」，补不到「这台机器的 CPU 才挑的实现」（模拟器模拟的 CPU 和真的
ARM 芯片有什么指令不一样）；那一样只有在原生的 arm64 机器上排才有。
"""

import json
import os
import pty
import random
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time

import fcntl
import termios

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bench"))
import pty_run  # noqa: E402
import realuse  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rodata  # noqa: E402

# 停下来以后最多等多久收尾（秒）：gdb 写结果、杀掉程序。
CLOSE = 120.0

INSIDE = r'''
import json, os, threading, time
import gdb
TODO = json.load(open(os.environ["SW_TODO"]))
STOP, BINARY = os.environ["SW_STOP"], os.environ["SW_BINARY"]
PHASE = os.environ["SW_PHASE"]
for command in ("set language c", "set pagination off", "set confirm off", "set breakpoint always-inserted on",
                "set inferior-tty " + os.environ["SW_TTY"], "break main", "run"):
    gdb.execute(command)
gdb.execute("delete")
# 程序自己用的信号照常交给它，不停（`SIGINT` 是这边打断用的，留着）。
gdb.execute("handle SIGPIPE SIGCHLD SIGWINCH SIGALRM SIGUSR1 SIGUSR2 SIGTERM SIGHUP SIGTSTP SIGCONT SIGTTIN SIGTTOU nostop noprint pass")
pid = gdb.selected_inferior().pid
base = None
for line in open(f"/proc/{pid}/maps"):
    fields = line.split()
    if len(fields) >= 6 and fields[5] == BINARY and int(fields[2], 16) == 0:
        base = int(fields[0].split("-")[0], 16) - int(os.environ["SW_FIRST"], 16)
        break
if base is None:
    raise gdb.GdbError("没找到程序装在哪")
names = {}
for address, name in TODO:
    names.setdefault(address, name)
for address in names:
    gdb.Breakpoint(f"*{base + address:#x}", internal=True, temporary=True)
open(os.environ["SW_READY"], "w").close()
state = {"running": False, "over": False, "why": ""}
def wake():
    if state["running"]:
        gdb.execute("interrupt")
def watchdog():
    while not state["over"]:
        time.sleep(0.5)
        if os.path.exists(STOP):
            gdb.post_event(wake)
threading.Thread(target=watchdog, daemon=True).start()
hit, phases = [], []
def phase():
    for n in (2, 1):
        if os.path.exists(f"{PHASE}-{n}"):
            return n
    return 0
while not os.path.exists(STOP):
    try:
        state["running"] = True
        gdb.execute("continue")
    except gdb.error:
        state["why"] = "exited"
        break
    finally:
        state["running"] = False
    try:
        pc = int(gdb.parse_and_eval("$pc")) - base
    except gdb.error:
        state["why"] = "exited"
        break
    if pc in names:
        hit.append(names.pop(pc))
        phases.append(phase())
state["over"] = True
with open(os.environ["SW_OUT"] + ".part", "w") as stream:
    json.dump({"hit": hit, "phases": phases, "why": state["why"] or "stopped"}, stream)
os.replace(os.environ["SW_OUT"] + ".part", os.environ["SW_OUT"])
gdb.execute("kill")
'''


# 画出输入框以后、说第 1 轮以前闲几秒（第 0 截，见开头「每一次停下记在哪一截」）：同量尺第 1 条起来以后闲的那一会儿。
IDLE = 3.0


def sweep(binary, todo, place, root, turns, seed=1, wait=600.0, phases=False):
    """在 gdb 里起 `binary`，给 `todo`（[(地址, 名字)]，地址是程序里的、没加装载的起点）里每个地址下一次性的断点，照
    拟真剧本说 `turns` 轮，交回 (头一次停下的名字照先后, 说明)；`phases` 是真的另交回每一次停下在哪一截（开头「每一次停下记在
    哪一截」）。`place(名字, url, trusted)` 交回 (环境, 工作目录)（同 `order.py` 的 `place`）。`root` 是放 gdb 的脚本、结果的临时目录。"""
    if shutil.which("gdb") is None:
        raise SystemExit("本机那一段要 gdb：没装")
    work = tempfile.mkdtemp(prefix="sweep-", dir=root)
    out, stop, ready = (os.path.join(work, n) for n in ("out.json", "stop", "ready"))
    script = os.path.join(work, "inside.py")
    with open(os.path.join(work, "todo.json"), "w") as f:
        json.dump(todo, f)
    with open(script, "w") as f:
        f.write(INSIDE)
    server, url, trusted = realuse.serve_tls(os.path.join(work, "certs"))
    started = time.monotonic()
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", pty_run.ROWS, pty_run.COLS, *pty_run.pixels()))
    runtime = pty_run.runtime_dir()
    try:
        env, cwd = place("sweep", url, trusted)
        realuse.Model.seed, realuse.Model.project = seed, cwd
        realuse.Model.files = realuse.make_project(cwd, random.Random(seed))
        realuse.Model.finished = set()
        environ = pty_run.environment({"XDG_RUNTIME_DIR": runtime, **env})
        pty_run.steady(environ, binary)  # 放好「在这一种终端里用过」的样子（同 `pty_run.spawn`，RL-2）
        inside = dict(environ,
                      SW_TODO=os.path.join(work, "todo.json"), SW_STOP=stop, SW_READY=ready, SW_OUT=out,
                      SW_PHASE=os.path.join(work, "phase"),
                      SW_BINARY=os.path.realpath(binary), SW_TTY=os.ttyname(slave),
                      SW_FIRST=hex(rodata.first_load(binary) & ~(rodata.PAGE - 1)))
        with open(os.path.join(work, "gdb.log"), "w") as log:
            gdb = subprocess.Popen(["gdb", "-q", "-nx", "-batch", "-x", script, "--args", os.path.realpath(binary)],
                                   env=inside, cwd=cwd, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        try:
            # 下断点、程序画出输入框。伪终端一直读着，不然程序写满了停住。
            end = time.monotonic() + wait
            seen = b""
            while not (os.path.exists(ready) and realuse.measure.PROMPT in seen):
                if time.monotonic() > end or gdb.poll() is not None:
                    raise SystemExit(f"gdb 里没画出输入框：{_tail(work)}")
                seen = (seen + pty_run.pump(master, 0.2))[-65536:]
            end = time.monotonic() + IDLE
            while time.monotonic() < end:
                pty_run.pump(master, 0.2)
            for n in range(1, turns + 1):
                if n <= 2:
                    open(os.path.join(work, f"phase-{n}"), "w").close()
                line = f"第{n}轮：" + realuse.chinese(random.Random(seed * 7 + n), random.Random(n).randint(20, 200))
                realuse.say(master, line, n, timeout=wait)
            pty_run.pump(master, 2.0)
            open(stop, "w").close()
            end = time.monotonic() + CLOSE
            while gdb.poll() is None and time.monotonic() < end:
                pty_run.pump(master, 0.2)
        finally:
            if gdb.poll() is None:
                gdb.kill()
            gdb.wait()
    finally:
        server.shutdown()
        os.close(slave)
        os.close(master)
        shutil.rmtree(runtime, ignore_errors=True)
    if not os.path.exists(out):
        raise SystemExit(f"本机那一段没量成：{_tail(work)}")
    with open(out) as f:
        result = json.load(f)
    # 程序活到这边叫停（OR-1c）：半路自己没了的（`exited`）录到的不全，不照常往下排。
    if result["why"] != "stopped":
        raise SystemExit(f"本机那一段的程序在剧本走完以前自己没了（{result['why']}）：{_tail(work)}")
    shutil.rmtree(work, ignore_errors=True)
    note = f"拟真剧本 {turns} 轮，清单以外 {len(todo)} 个断点里停下 {len(result['hit'])} 次，{time.monotonic() - started:.0f} 秒"
    if phases:
        return result["hit"], note, result["phases"]
    return result["hit"], note


def _tail(work):
    try:
        with open(os.path.join(work, "gdb.log")) as f:
            return f.read()[-800:]
    except OSError:
        return "（没有 gdb 的输出）"


# 模拟器翻译一块时印的每条指令（`-d in_asm`）：`0x<地址>:  <机器码>  <助记符>…`。
IN_ASM = re.compile(rb"^0x([0-9a-f]+):", re.MULTILINE)


def emulated(binary, todo, place, root, turns, qemu, seed=1, wait=600.0, phases=False):
    """同 [`sweep`]，在模拟器里跑（开头「交叉时在模拟器里代替」）：`qemu` 是这个架构的用户态模拟器。`todo` 里的地址头一次被翻译时
    记下，交回的同 [`sweep`]。"""
    if shutil.which(qemu) is None:
        raise SystemExit(f"模拟器里补那一段要 {qemu}：没装")
    work = tempfile.mkdtemp(prefix="emulated-", dir=root)
    pipe = os.path.join(work, "in_asm.fifo")
    os.mkfifo(pipe)
    names = {}
    for address, name in todo:
        names.setdefault(address, name)
    with open(binary, "rb") as elf:
        head = elf.read(32)
    start_at = int.from_bytes(head[24:32], "little")
    state = {"phase": 0, "base": None}
    hit, stops = [], []
    lock = threading.Lock()

    def read():
        tail = b""
        with open(pipe, "rb") as stream:
            while True:
                chunk = stream.read(1 << 20)
                if not chunk:
                    break
                text = tail + chunk
                cut = text.rfind(b"\n") + 1
                text, tail = text[:cut], text[cut:]
                for found in IN_ASM.finditer(text):
                    address = int(found.group(1), 16)
                    with lock:
                        if state["base"] is None:
                            # 头一块是程序的入口（同 `order.py` 的 `first_touch`）。
                            state["base"] = address - start_at
                        name = names.pop(address - state["base"], None)
                        if name is not None:
                            hit.append(name)
                            stops.append(state["phase"])

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    server, url, trusted = realuse.serve_tls(os.path.join(work, "certs"))
    started = time.monotonic()
    pid = fd = None
    try:
        env, cwd = place("emulated", url, trusted)
        realuse.Model.seed, realuse.Model.project = seed, cwd
        realuse.Model.files = realuse.make_project(cwd, random.Random(seed))
        realuse.Model.finished = set()
        pid, fd = pty_run.spawn([qemu, "-d", "in_asm", "-D", pipe, os.path.realpath(binary)], env, cwd=cwd)
        end = time.monotonic() + wait
        seen = b""
        while realuse.measure.PROMPT not in seen:
            if time.monotonic() > end:
                raise SystemExit("模拟器里没画出输入框")
            seen = (seen + pty_run.pump(fd, 0.2))[-65536:]
        end = time.monotonic() + IDLE
        while time.monotonic() < end:
            pty_run.pump(fd, 0.2)
        for n in range(1, turns + 1):
            if n <= 2:
                with lock:
                    state["phase"] = n
            line = f"第{n}轮：" + realuse.chinese(random.Random(seed * 7 + n), random.Random(n).randint(20, 200))
            realuse.say(fd, line, n, timeout=wait)
        pty_run.pump(fd, 2.0)
        # 程序活到这里（OR-1c）：半路自己没了的录到的不全。
        import walks  # noqa: PLC0415  （只这一处用；walks 引的东西多）
        status = walks.exit_status(pid)
        if status is not None:
            raise SystemExit(f"模拟器里补那一段的程序在剧本走完以前自己退了（{status}）")
    finally:
        if pid is not None:
            pty_run.kill(pid, fd)
        else:
            # 模拟器没起来：打开一下写端，读的一方才读得到结尾。
            os.close(os.open(pipe, os.O_RDWR))
        reader.join(CLOSE)
        server.shutdown()
    shutil.rmtree(work, ignore_errors=True)
    note = (f"模拟器里（{qemu}）拟真剧本 {turns} 轮，清单以外 {len(todo)} 个地址里头一次翻译到 {len(hit)} 个，"
            f"{time.monotonic() - started:.0f} 秒")
    if phases:
        return hit, note, stops
    return hit, note
