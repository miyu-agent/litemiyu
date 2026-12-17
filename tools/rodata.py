#!/usr/bin/env python3
"""真读到的只读数据排到一起：量出空闲、说一句时读到了哪些只读的输入段，写成链接脚本。`tools/order.py` 调它，不单独用。

做法照旧 litemiyu 的 `bench/rodata.py`（`~/.cache/litemiyu-try/heap-02f0b081/bench/rodata.py`），换成这里的 `pty_run`。

**为什么。** 系统把程序文件按片映进内存：读到只读数据里的一页，同一片 64 kB 里的别的页也跟着进来（文件页的 fault-around）。
起来、说一句时读到的只读数据散在整段各处（界面的字、编进来的资源、各个库的表），2026-11-25 量到：空闲时只读数据在内存里的
有 544 kB（`.rodata` 一共 668 kB）。把读到的这些排在最前面、挨在一起，进内存的就只有那一截。

**量法**（[`read`]）：在 gdb 里起那份不去符号的程序（伪终端里，数据目录由调的一方给，在临时目录下），进 `main` 以后把只读数据
那几段整个设成不可读（在被调试的进程里调它自己的 `mprotect`）。之后每读到一次：

- 记下读的地址落在哪一个输入段（照链接地图 `-Map` 认），第一次读到的照先后记进清单；
- 放开这一页、只让这一条线程走一条指令、再关上；一页上的输入段都已经记过的，这一页就一直开着，不再拦。

屏幕上画出输入框（`❯`）以后再有 [`QUIET`] 秒没有读到新的输入段就停。说一句的那几次画出输入框以后敲那句话、回车，等回答画完
再照同样的办法等它闲下来；这几次一页连着拦 [`BUDGET`] 次都没有新的就放开这一页，页上还没记到的输入段另交一份、一起排（为什么
见 `BUDGET`）。内核替程序读的（系统调用直接拿只读数据里的地址，例如 `write` 一个字面量）这样拦不到：那次系统调用会报地址
不对。量到的清单只用来定排列，漏几个只是少排几个，程序本身不带这段逻辑。

**排法**（[`arrange`]、[`script`]）：空闲读到的照先后在最前，说一句新读到的、放开的页上一起排的、排在后面的那几次（在 herdr 的
窗格里起来闲着，2026-11-26 加的）新读到的、说一句才读到的大块依次在后，
放进一个新的输出段 `.rodata.hot`，插在 `.rodata` 前面（同一个只读的装载段）。链接脚本里写的是输入段的名字
（`.rodata..Lanon.<哈希>.<序号>` 这种），所以量的那一份和最后链的那一份参数要一字不差，名字才对得上；`order.py` 两遍用的是
同一串参数（链接脚本、清单不改编出来的代码，只改排法）。

要装 gdb。
"""

import fcntl
import json
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bench"))
import pty_run  # noqa: E402

# 画出输入框（说一句的：回答画完）以后，这么多秒没有读到新的输入段就停。
QUIET = 5.0
# 一次最多量这么久（被拦着走的程序慢几十倍）。
CAP = 600.0
# 说一句的那几次：一页连着拦这么多次都没读到新的输入段，就放开不再拦。页上有一块反复读的（查的表、格式串），每读一次拦一次，
# 说一句那一段二十多万次也走不完（旧 litemiyu 2026-11-22 量的）。放开以后这一页上才第一次读到的输入段认不出来，所以这一页上
# 还没记到的输入段整个另交一份（`read` 交回的第二样）：它们和反复读的那一块在同一页上，没排以前本来就跟着在内存里，一起排
# 过去不多占；漏排一个读到的才贵（它在没排的那一段里，读它一次带进来一片邻居）。
BUDGET = 1000
# 说一句时才读到的输入段，这么大以上的放在最后（[`arrange`]）。
BIG = 16 * 1024
# 少于这么多个输入段：没量成（程序没起来、gdb 拦不住），不照它排。
FEWEST = 50

# 系统的页有多大：`mprotect` 照它对齐，第一个装载段也照它对齐着映进来。x86_64 和 GitHub 的 arm64 机器（Ubuntu 的通用内核）都是
# 4 kB；有的 arm64 内核是 16 kB、64 kB，照系统报的走，不写死（2026-11-27 为在原生 arm64 上排函数改的）。
PAGE = os.sysconf("SC_PAGE_SIZE")

LINE = re.compile(r"^\s*([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)\s+\d+\s+(.*)$")
OUTPUTS = (".rodata", ".rodata.hot")

# gdb 里跑的那一段（gdb 自带的 Python）：要的东西都从环境变量拿。
INSIDE = r'''
import bisect, json, os, threading, time
import gdb
SECS = json.load(open(os.environ["RO_SECTIONS"]))
STARTS = [s[0] for s in SECS]
PAGE = int(os.environ["RO_PAGE"])
LO = min(s[0] for s in SECS) & ~(PAGE - 1)
HI = (max(s[0] + s[1] for s in SECS) + PAGE - 1) & ~(PAGE - 1)
QUIET, CAP, BUDGET = float(os.environ["RO_QUIET"]), float(os.environ["RO_CAP"]), int(os.environ["RO_BUDGET"])
READY, BINARY = os.environ["RO_READY"], os.environ["RO_BINARY"]
for command in ("set language c", "set pagination off", "set confirm off", "handle SIGSEGV stop print nopass",
                "set inferior-tty " + os.environ["RO_TTY"], "break main", "run"):
    gdb.execute(command)
gdb.execute("delete")
if os.environ.get("RO_SIGNALS"):
    # 走法那几件（`tools/walks.py`）：程序自己用的信号照常交给它，不停（停下来会被当成「不是读只读数据」、整次收场）。
    # `SIGINT` 留着：看门的线程到点用它打断。原来那八次不设，照旧。
    gdb.execute("handle SIGPIPE SIGCHLD SIGWINCH SIGALRM SIGUSR1 SIGUSR2 SIGTERM SIGHUP SIGTSTP SIGCONT SIGTTIN SIGTTOU SIGQUIT nostop noprint pass")
pid = gdb.selected_inferior().pid
base = None
for line in open(f"/proc/{pid}/maps"):
    fields = line.split()
    if len(fields) >= 6 and fields[5] == BINARY and int(fields[2], 16) == 0:
        base = int(fields[0].split("-")[0], 16) - int(os.environ["RO_FIRST"], 16)
        break
if base is None:
    raise gdb.GdbError("没找到程序装在哪")
MPROTECT = "((int(*)(unsigned long,unsigned long,int))mprotect)"
# 调 `mprotect` 的那一下被信号打断（OR-2，2026-12-17）：程序自己用的信号照常交给它（`RO_SIGNALS`），起的命令退出时的 `SIGCHLD`
# 可能正好在调 `mprotect` 时交到这条线程，程序的信号处理（`signal-hook` 往自己的管道写一个字节 `b"X"`，这个字节在只读数据里）
# 在调用当中跑，写的那一下回 EFAULT、停在下面的捕获点上。gdb 报「调的函数里停下了」，原来这一下报错就让 gdb 段整个退出、连带
# 杀掉程序（主线头 SU-1 以后那个字节所在的页不再被别的读顺带放开，才撞上）。现在接住：调用当中的停照平常的办法处理（读只读数据的
# 放开那一页、系统调用回 EFAULT 的放开缓冲区重做），只放这条线程走，直到信号处理做完、`mprotect` 回到 gdb 放的返回处（gdb 在那里
# 悄悄停下、把寄存器放回调用以前）；再照 `/proc/<pid>/maps` 核对页的保护，没改的重调，最多 `CUTS` 次。
CUTS = 3
# 一次被打断的调用当中最多处理这么多次停（信号处理只走几十条指令，碰到的页不多）。
INNER = 1000
def applied(page, length, flag):
    lo, hi, seen = base + page, base + page + length, []
    for line in open(f"/proc/{pid}/maps"):
        fields = line.split()
        start, end = (int(x, 16) for x in fields[0].split("-"))
        if start < hi and end > lo:
            seen.append(fields[1][0] == ("r" if flag else "-"))
    return bool(seen) and all(seen)
def spot():
    return int(gdb.parse_and_eval("$pc")), int(gdb.parse_and_eval("$sp"))
def finish(before):
    late = []
    for _ in range(INNER):
        if spot() == before:
            break
        address = fault()
        if address is not None:
            page = address & ~(PAGE - 1)
            if not LO <= page < HI:
                raise gdb.GdbError(f"调 mprotect 当中读到只读数据以外：{address:#x}")
            i = section(address)
            if i is not None and i not in hot:
                hot.add(i)
                order.append(i)
                state["new"] = time.time()
            protect(page, PAGE, 1)
            late.append(page)
        elif not kernel_read():
            pc = spot()[0] - base
            raise gdb.GdbError(f"调 mprotect 当中停在 {pc:#x}，不是认得的停")
        gdb.execute("continue")
    else:
        raise gdb.GdbError(f"调 mprotect 当中停了 {INNER} 次还没回来")
    for page in late:
        there = on_page(page)
        if page not in opened and not (there and all(k in hot for k in there)):
            protect(page, PAGE, 0)
def protect(page, length, flag):
    gdb.execute("set scheduler-locking on")
    for attempt in range(1, CUTS + 1):
        before = spot()
        try:
            got = int(gdb.parse_and_eval(f"{MPROTECT}({base + page},{length},{flag})"))
        except gdb.error as error:
            if "in a function called from GDB" not in str(error):
                raise
            state["cut"] = state.get("cut", 0) + 1
            stopped = spot()[0] - base
            finish(before)
            done = applied(page, length, flag)
            print(f"OR-2 接住：mprotect({page:#x}, {length}, {flag}) 第 {attempt} 次在调用当中停在 {stopped:#x}，处理完回到了"
                  f"调用处；页的保护{'改了' if done else '没改，补做'}", flush=True)
            if done:
                return
            continue
        if got != 0:
            raise gdb.GdbError("mprotect 没成")
        if attempt > 1:
            print(f"OR-2 补做成了：mprotect({page:#x}, {length}, {flag})", flush=True)
        return
    raise gdb.GdbError(f"mprotect 连着 {CUTS} 次被打断，页的保护也没改")
def on_page(page):
    i = bisect.bisect_right(STARTS, page) - 1
    found = [i] if i >= 0 and SECS[i][0] + SECS[i][1] > page else []
    j = i + 1
    while j < len(SECS) and SECS[j][0] < page + PAGE:
        found.append(j)
        j += 1
    return found
def section(address):
    i = bisect.bisect_right(STARTS, address) - 1
    return i if i >= 0 and address < SECS[i][0] + SECS[i][1] else None
def fault():
    try:
        if int(gdb.parse_and_eval("$_siginfo.si_signo")) != 11:
            return None
        return int(gdb.parse_and_eval("(unsigned long)$_siginfo._sifields._sigfault.si_addr")) - base
    except gdb.error:
        return None
hot, order, state = set(), [], {"stop": False, "new": time.time(), "why": ""}
repeats, opened = {}, set()
protect(LO, HI - LO, 0)
# 系统调用的参数指到不可读的页上（LG-1，2026-12-08）：内核替程序读这些页不会停下来让这里接住，系统调用直接回「地址不对」
# （EFAULT，-14）。主线头 PX-1 以后，`/config` 时敲会话门铃的那一下（`lm2-core/src/peers/listen.rs` 的 `send(&[1])`）交的一个字节
# 是 `.rodata` 里的常量，它所在的页这以后不再被别的读顺带放开：那一下回 EFAULT，`/config` 以后对话停住，走法每一步都等满超时（帮手一百五十五在本机复现、
# 二分到 PX-1、用这一处的办法核实）。照参数直接交缓冲区的几种系统调用在回来时接住 EFAULT：把缓冲区所在的页放开（算
# 「放开的页上没记到的」），照原样再做一遍这次系统调用。别的系统调用、别的架构（没有 `$orig_rax`）不管。
RETRY = {1: (6, 2), 18: (6, 2), 44: (6, 2), 14: (6, None)}  # 系统调用号 → (缓冲区在哪个参数, 长度在哪个参数或 None=8 字节)
REGS = {6: "$rsi", 2: "$rdx"}
# 别的架构上 `$orig_rax` 不是寄存器，gdb 把它当成没赋过值的便利变量（类型是 void），读它不报错；条件里拿它比较才报
# 「Invalid type combination in equality test」，量只读数据整个停下（2026-12-10 发版演练里 aarch64 那一份）。所以照类型认。
try:
    if gdb.parse_and_eval("$orig_rax").type.code == gdb.TYPE_CODE_VOID:
        raise gdb.error("没有 $orig_rax：不是 x86_64")
    gdb.execute("catch syscall write pwrite64 sendto rt_sigprocmask")
    gdb.execute("condition $bpnum $rax == -14")
except gdb.error:
    RETRY = {}
def kernel_read():
    if not RETRY:
        return False
    try:
        nr, rax = int(gdb.parse_and_eval("$orig_rax")), int(gdb.parse_and_eval("$rax"))
    except gdb.error:
        return False
    if nr not in RETRY or rax != -14:
        return False
    where, size = RETRY[nr]
    at = int(gdb.parse_and_eval(REGS[where])) - base
    length = int(gdb.parse_and_eval(REGS[size])) if size else 8
    for page in range(at & ~(PAGE - 1), at + max(length, 1), PAGE):
        if LO <= page < HI and page not in opened:
            protect(page, PAGE, 1)
            opened.add(page)
    gdb.execute("set $rax = $orig_rax")
    gdb.execute("set $pc = $pc - 2")
    state["retried"] = state.get("retried", 0) + 1
    return True
start = time.time()
def wake():
    # 只在程序自己跑着（`continue`）时打断：正在被调试的进程里调 `mprotect` 的那一下被打断的话，gdb 报「调用的函数里收到
    # 信号」、整次作废。这一段在 gdb 的主线程里跑，`running` 也是主线程写的，对得上。
    if state["running"]:
        gdb.execute("interrupt")
def watchdog():
    while not state["over"]:
        time.sleep(0.5)
        quiet = os.path.exists(READY) and time.time() - state["new"] > QUIET
        if state["stop"] or quiet or time.time() - start > CAP:
            if not state["stop"]:
                state["why"] = "quiet" if quiet else "cap"
            state["stop"] = True
            # 到点以后每半秒再叫一次：头一次叫的时候它可能正好不在 `continue` 里。
            gdb.post_event(wake)
state["running"], state["over"] = False, False
threading.Thread(target=watchdog, daemon=True).start()
traps = 0
while not state["stop"]:
    gdb.execute("set scheduler-locking off")
    try:
        state["running"] = True
        gdb.execute("continue")
    except gdb.error:
        state["why"] = state["why"] or "exited"
        break
    finally:
        state["running"] = False
    address = fault()
    if address is None and kernel_read():
        continue
    if address is None:
        state["why"] = state["why"] or "stopped"
        break
    held = []
    while address is not None:
        page = address & ~(PAGE - 1)
        if not LO <= page < HI:
            state["stop"], state["why"] = True, "outside"
            break
        traps += 1
        i = section(address)
        if i is not None and i not in hot:
            hot.add(i)
            order.append(i)
            state["new"] = time.time()
            repeats[page] = 0
        else:
            repeats[page] = repeats.get(page, 0) + 1
        protect(page, PAGE, 1)
        there = on_page(page)
        if BUDGET and repeats.get(page, 0) >= BUDGET:
            opened.add(page)
        elif not (there and all(k in hot for k in there)):
            held.append(page)
        gdb.execute("stepi")
        address = fault()
        if address is not None and (address & ~(PAGE - 1)) in held:
            address = None
    for page in held:
        protect(page, PAGE, 0)
state["over"] = True
rest = sorted({k for page in opened for k in on_page(page) if k not in hot})
# 先写别的名字、写完关上再改名：读的一头只会读到完整的一份（gdb 半路死掉的，那一头看到的是没有这个文件）。
with open(os.environ["RO_OUT"] + ".part", "w") as stream:
    json.dump({"order": [SECS[i][2] for i in order], "bytes": sum(SECS[i][1] for i in order), "traps": traps,
               "opened": len(opened), "retried": state.get("retried", 0), "cut": state.get("cut", 0), "rest": [SECS[k][2] for k in rest], "rest_bytes": sum(SECS[k][1] for k in rest),
               "seconds": round(time.time() - start, 1), "why": state["why"]}, stream)
os.replace(os.environ["RO_OUT"] + ".part", os.environ["RO_OUT"])
gdb.execute("kill")
'''


def sections(map_file):
    """链接地图里只读数据那几个输出段的输入段：[[地址, 大小, 名字], ...]，照地址。合并的那几种（`<internal>` 的常量池、
    C 的字串）也在里面，名字是它们的段名。"""
    inside, found = False, []
    with open(map_file, errors="replace") as lines:
        for raw in lines:
            match = LINE.match(raw)
            if not match:
                continue
            address, size, rest = int(match.group(1), 16), int(match.group(2), 16), match.group(3).rstrip()
            if rest.startswith(".") and ":(" not in rest and " " not in rest:
                inside = rest in OUTPUTS
            elif inside and size and ":(" in rest and rest.endswith(")"):
                found.append([address, size, rest[rest.index(":(") + 2 : -1]])
    found.sort()
    return found


def first_load(binary):
    """程序第一个装载段的虚地址（位置无关的是 0）。"""
    out = subprocess.run(["readelf", "-lW", binary], check=True, capture_output=True, text=True).stdout
    for line in out.splitlines():
        fields = line.split()
        if fields and fields[0] == "LOAD":
            return int(fields[2], 16)
    raise SystemExit(f"{binary} 里没有装载段")


def read(binary, map_file, env, cwd, work, said=None, until=None):
    """在 gdb 里起 `binary`（环境 `env`、工作目录 `cwd`），交回 (读到的输入段的名字照先后, 放开的页上没记到的输入段照地址, 说明)。
    `work` 是放 gdb 的脚本、结果的临时目录（调的一方建的，在 `~/.cache/litemiyu-try/runs/` 下）。

    `said`（字节）：画出输入框以后敲这句话、回车，等 `until(回车以后屏幕上来的字节)` 交回真（回答画完了）才算「起来了」，
    再照 `QUIET` 等它闲下来；这样的一次照 `BUDGET` 放开反复读的页，第二样就是那些页上没记到的。不给的不说话，画出输入框
    就算，一页都不放开（第二样是空的）。"""
    if shutil.which("gdb") is None:
        raise SystemExit("排只读数据要 gdb：没装")
    binary = os.path.realpath(binary)
    found = sections(map_file)
    if not found:
        raise SystemExit(f"链接地图 {map_file} 里没认出只读数据的输入段")
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", pty_run.ROWS, pty_run.COLS, *pty_run.pixels()))
    work = tempfile.mkdtemp(prefix="rodata-", dir=work)
    ready = os.path.join(work, "ready")
    out = os.path.join(work, "out.json")
    script = os.path.join(work, "inside.py")
    with open(os.path.join(work, "sections.json"), "w") as stream:
        json.dump(found, stream)
    with open(script, "w") as stream:
        stream.write(INSIDE)

    def drain():
        # 走到哪了：等输入框 → （要说话的）过一秒敲字 → 过 0.3 秒回车 → 等回答画完 → 起来了。伪终端一直读着，
        # 不然程序写满了会停在那里。
        seen, step, at = b"", "prompt", 0.0
        while True:
            try:
                ready_fds, _, _ = select.select([master], [], [], 0.05)
                chunk = os.read(master, 65536) if ready_fds else b""
                if chunk:
                    pty_run.answer(master, chunk)  # 照真终端回问颜色、键盘协议的几句（RL-2）
            except (OSError, ValueError):
                return
            if ready_fds and not chunk:
                return
            now = time.monotonic()
            try:
                if step == "prompt":
                    seen = (seen + chunk)[-65536:]
                    if "❯".encode() in seen:
                        if said is None:
                            open(ready, "w").close()
                            step = "done"
                        else:
                            step, at = "type", now + 1.0
                elif step == "type" and now >= at:
                    os.write(master, said)
                    step, at = "enter", now + 0.3
                elif step == "enter" and now >= at:
                    os.write(master, b"\r")
                    step, seen = "answer", b""
                elif step == "answer":
                    seen += chunk
                    if until is None or until(seen):
                        open(ready, "w").close()
                        step = "done"
            except OSError:
                return

    threading.Thread(target=drain, daemon=True).start()
    runtime = pty_run.runtime_dir()
    environ = pty_run.environment({"XDG_RUNTIME_DIR": runtime, **env})
    pty_run.steady(environ, binary)  # 放好「在这一种终端里用过」的样子（同 `pty_run.spawn`，RL-2）
    inside = dict(
        environ,
        RO_SECTIONS=os.path.join(work, "sections.json"),
        RO_OUT=out,
        RO_READY=ready,
        RO_BINARY=binary,
        RO_TTY=os.ttyname(slave),
        RO_FIRST=hex(first_load(binary) & ~(PAGE - 1)),
        RO_PAGE=str(PAGE),
        RO_QUIET=str(QUIET),
        RO_CAP=str(CAP),
        RO_BUDGET=str(BUDGET if said is not None else 0),
    )
    inside.setdefault("PATH", "/usr/bin:/bin")
    inside.setdefault("LANG", "C.UTF-8")
    try:
        done = subprocess.run(
            ["gdb", "-q", "-nx", "-batch", "-x", script, "--args", binary],
            env=inside,
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=CAP + 120,
            check=False,
        )
    finally:
        os.close(slave)
        os.close(master)
        shutil.rmtree(runtime, ignore_errors=True)
    if not os.path.exists(out):
        raise SystemExit(f"gdb 里没量成（gdb 退出码 {done.returncode}）：{done.stderr[-800:]}")
    with open(out) as stream:
        text = stream.read()
    try:
        result = json.loads(text)
    except ValueError as bad:
        # 改名以后不该再读到半份；真读到了，照实报出来（调的一方会再试），不带着坏的结果往下走。
        raise SystemExit(f"gdb 写的结果读不了（{bad}，{len(text)} 个字，开头 {text[:120]!r}，gdb 退出码 {done.returncode}）："
                         f"{done.stderr[-400:]}") from None
    shutil.rmtree(work, ignore_errors=True)
    if result["why"] != "quiet":
        raise SystemExit(f"量只读数据时没等到程序闲下来（{result['why']}）：{done.stderr[-400:]}")
    note = f"读到 {len(result['order'])} 个输入段、{result['bytes'] // 1024} kB，拦了 {result['traps']} 次，{result['seconds']} 秒"
    if result["opened"]:
        note += f"；放开 {result['opened']} 页，页上没记到的 {len(result['rest'])} 个、{result['rest_bytes'] // 1024} kB 一起排"
    return result["order"], result["rest"], note


def script(names):
    """照 `names` 的先后把这些输入段放进 `.rodata.hot`、插在 `.rodata` 前面的链接脚本。空的清单交回只有注释的一份。"""
    if not names:
        return "/* tools/rodata.py：还没量，只读数据照链接器默认的排 */\n"
    lines = ["/* tools/rodata.py 量出来的：空闲、说一句时读到的只读输入段，照 arrange 的先后。 */", "SECTIONS", "{",
             "  .rodata.hot : {"]
    patterns = []
    for name in names:
        pattern = pattern_of(name)
        if pattern not in patterns:
            patterns.append(pattern)
    lines += [f"    *({pattern})" for pattern in patterns]
    lines += ["  }", "}", "INSERT BEFORE .rodata;", ""]
    return "\n".join(lines)


# 并起来的字面量（`.rodata.str1.1` 这一种）：C 写的那几份（musl、libunwind）编的时候每个函数的字面量各成一段
# （`.rodata.<函数>.str1.1`），Rust 的是 `.rodata.str1.1`，链接器把同一种的并成一段，地图里只写第一段的名字。第一遍链接时
# 它们并在 `.rodata.str1.1` 那一段里，量到的是这个名字；照这个名字写进链接脚本只挪得动 Rust 的那些，C 的留在原处又并成一段
# （地图里叫 `.rodata._Unwind_Resume_or_Rethrow.str1.1`）。起来时就读它们（2026-11-25 量到：`fstatat` 的空串、
# `clock_gettime` 找 vDSO 的名字），碰一下就把只读数据最后那 64 kB 一片带进内存。所以同一种整个挪过去（C 的两种一共 8 kB 上下）。
MERGED = re.compile(r"^\.rodata\.(?:.+\.)?str1\.(\d+)$")


def pattern_of(name):
    """链接脚本里收这个输入段的写法：并起来的字面量照同一种整个收（[`MERGED`]），别的照名字。"""
    match = MERGED.match(name)
    return f".rodata.str1.{match.group(1)} .rodata.*.str1.{match.group(1)}" if match else name


# 内核替程序读的只读数据（[`read`] 拦不到，那次系统调用只报地址不对）：musl 的 `block.c` 里两个信号的掩码，起线程、起子进程时
# 直接交给 `rt_sigprocmask`（2026-11-25 拿 strace 查到空闲时只有 `app_mask` 一处）。不排的话它在只读数据的最后面，起来时一次
# 系统调用就把那 64 kB 一片带进内存。照名字放在最前面。
KERNEL = (".rodata.app_mask", ".rodata.all_mask")


def arrange(idle, talked, rests, sizes, later=(), walks=()):
    """最后的排法：内核替程序读的几个（[`KERNEL`]）和空闲那几次读到的照先后在最前（空闲时在内存里的就是这一截）；说一句那几次新读到的接在后面；再后面是说一句时
    放开的页上没记到的（`read` 交回的第二样）；说一句时才读到的大块（一个输入段 ≥ `BIG`，例如椭圆曲线预先算好的表：一百多 kB，
    一次握手只碰其中几页）放最后，没碰到的那些页挨着没排的那一段、不夹在中间。放开的页上没记到的大块不排（它只有一角在那一页
    上）。`sizes` 是名字 → 字节（同名的几个输入段合计：链接脚本照名字收，同名的一起过来）。交回 (名字照先后, 说明)。

    `later` 是排在后面的那几次（`tools/order.py` 里在 herdr 的窗格里起来闲着的两次，2026-11-26 帮手二十九加的；同 `order.py`
    的 `LATER`）：它们新读到的小块接在放开的页上那一截后面、大块前面，前面几截的先后和位置不受它们影响；新读到的大块同样放最后。

    `walks` 是走法那几件（`tools/walks.py` 的 `RODATA_WALKS`，2026-12-01 帮手一百一十九加的）各自 (读到的, 放开的页上没记到的)，
    照排的先后：新读到的小块、放开的页上没记到的小块、新读到的大块依次接在上面整个一截的最后，前面的先后和位置一个不变。"""
    first = merge([list(KERNEL)] + list(idle))
    seen = set(first)
    small, big = [], []
    for name in merge(talked):
        if name not in seen:
            seen.add(name)
            (big if sizes.get(name, 0) >= BIG else small).append(name)
    filled = []
    for name in merge(rests):
        if name not in seen and sizes.get(name, 0) < BIG:
            seen.add(name)
            filled.append(name)
    tail = []
    for name in merge(later):
        if name not in seen:
            seen.add(name)
            (big if sizes.get(name, 0) >= BIG else tail).append(name)
    big.sort(key=lambda name: sizes.get(name, 0))
    walked, walk_filled, walk_big = [], [], []
    for names, rest in walks:
        for name in merge([names]):
            if name not in seen:
                seen.add(name)
                (walk_big if sizes.get(name, 0) >= BIG else walked).append(name)
        for name in merge([rest]):
            if name not in seen and sizes.get(name, 0) < BIG:
                seen.add(name)
                walk_filled.append(name)
    walk_big.sort(key=lambda name: sizes.get(name, 0))

    def kb(names):
        return sum(sizes.get(name, 0) for name in names) // 1024

    note = (
        f"空闲读到的 {len(first)} 个、{kb(first)} kB；说一句新读到的 {len(small)} 个、{kb(small)} kB；"
        f"放开的页上一起排的 {len(filled)} 个、{kb(filled)} kB；排在后面的几次新读到的 {len(tail)} 个、{kb(tail)} kB；"
        f"说一句才读到的大块 {len(big)} 个、{kb(big)} kB 放最后"
    )
    if walks:
        note += (f"；再往后是走法新读到的 {len(walked)} 个、{kb(walked)} kB，它们放开的页上一起排的 {len(walk_filled)} 个、"
                 f"{kb(walk_filled)} kB，走法才读到的大块 {len(walk_big)} 个、{kb(walk_big)} kB")
    return first + small + filled + tail + big + walked + walk_filled + walk_big, note


def sizes(map_file):
    """名字 → 字节：只读数据的输入段照名字合计。"""
    total = {}
    for _, size, name in sections(map_file):
        total[name] = total.get(name, 0) + size
    return total


def merge(runs):
    """几次量到的清单接起来：前面的先后不受后面的影响，后面只添新读到的。"""
    seen, merged = set(), []
    for names in runs:
        for name in names:
            if name not in seen:
                seen.add(name)
                merged.append(name)
    return merged
