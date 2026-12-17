#!/usr/bin/env python3
"""排函数补录的几种走法（2026-12-01 帮手一百一十九，照帮手一百一十四的原型做进来）：`tools/order.py` 的第 3d 步、第 4 步调它，不单独用。

**为什么。** `order.py` 原来录的走法是空闲、说一句（假模型等两秒一次回完）、拟真剧本和各种功能的几段。真用时走的路比这些杂：输入框里
退格、按词挪、翻输入历史；真模型一秒三十段地出字；翻页、切会话；各个功能混着用。这些路上的函数散在清单外面，每碰一处带进 64 kB
一片：研究时（2026-12-01 帮手一百一十四）照真模型的节奏说过一轮，常驻的代码里有 640 kB 是这样连带进来的，敲一个
键再删掉就多带进 320 kB，混着用 300 轮多 1.4 MB。

**录法**（同 `tools/sweep.py` 的本机那一段）：在 gdb 里起第 2 遍那一份不去符号的程序，给打头的全屏那几段以外的每个函数的入口和
拆出去的冷的部分里进得去的块下一次性的断点，程序在本机上原速跑；驱动照旧是 `bench/` 里现成的（`long.py --ops`、`pty_run.py`），
只把起程序的那一处（`pty_run.spawn`、`pty_run.kill`）换成「在 gdb 里起」（[`Recorder`]）。每停一次往这一件自己的记录里写一行
（时刻、进程号、名字），驱动在每一小段开头写一行段落标记（[`Recorder.mark`]），排的时候照标记分层（[`LAYERS`]）。

不经伪终端起的（`ask` 的标准输出是管道、shell 集成后台进程的标准错误是控制线）用启动脚本代替程序（[`Recorder.launcher`]）：
脚本分出的子进程先停住自己，gdb 接上去以后放它 `exec` 成程序，标准输入、输出、错误原样是调的一方给的，起来那一截也录得到。
shell 集成的后台进程平时是前台进程照自己的路径起的、经不了启动脚本；这里照前台起它的样子（同样的参数、标准错误是控制线）
直接起它，经启动脚本，前台的那几格消息由这边发（同 `order.py` 的 `shell_say`），所以后台进程起来的那一截也录到了。

**走法**（[`WALKS`]，每一件新起一个进程、新的数据目录，互不相干，交给 `order.py` 的 `run_tasks` 几件同时录）：

- `everyday`：英文用户平常的起法（[`walk_everyday`]）：数据照 XDG 的四个目录放（不设 `LITEMIYU_HOME`），走完开头设置（Vim 键位、
  Nerd 图标、界面语言跟系统）、密钥在 `secrets.toml`，上次存下的终端配色、输入历史、一个旧会话都在，供应商走本机的 HTTP 明文；
  起来不等画完就打字，再照真模型的节奏说两轮（一轮问答、一轮带工具），用英文打字；
- `typing`：打字和编辑（`bench/editing.py`）：起来闲 3 秒，打中英文两百字上下并编辑，斜杠命令的列表，照真模型的节奏说一句，
  翻输入历史；
- `stream`：照真模型的节奏出字（`bench/pace.py`）：闲着敲一个键再删掉、一轮问答两遍、一轮带工具两遍、等模型 30 秒、一段长回答；
- `view`：翻和会话：`long.py` 说四轮，滚轮、PageUp/PageDown、跳到顶和底、点开折叠的步骤、翻输入历史、`/new` 说一轮再 `/sessions`
  切回来；
- `f-<操作>`：各个功能各一段（[`FEATURES`]），`long.py --ops round,<操作>,round`；
- `mixed`：混合剧本（`long.py` 种子 1，[`MIXED_TURNS`] 轮）：各功能逐个录还是漏了混着用时走到的路（看内容、看次数的分支）；
- `acp`、`askcli`、`shellhook`：不经全屏界面的三样。

**排法**（[`arrange`]）：`order.py` 原来的清单原样在前；后面依次接打字和编辑、真模型节奏的出字、翻和会话、两个以上功能都碰到的
（「共用」）、各个功能各一簇、混合剧本另外碰到的；ACP、`ask`、shell 集成三簇，英文用户平常的起法另外碰到的一簇放在最后
（原型看到前三簇挨着前面一层被带进一片 64 kB：全屏用不到它们；最后一簇放在前面会挤开别的层，见 [`EVERYDAY`]）。每一层只收前面都没有的（照名字和地址认，同一个地址上的别名算有了）；从没走到的照旧留在最后。拆出去的
冷的部分（`<函数>.cold`）同函数一样，碰到的接进来（同本机那一段）。

**只读数据**（[`RODATA_WALKS`]，`order.py` 第 4 步）：英文用户平常的起法、打字、真模型节奏、翻和会话、各功能一遍（一个进程）四件，在 gdb 里照
`tools/rodata.py` 的办法（只读数据设成不可读，一次一次记下读到的输入段）再走一遍，新读到的接在 `.rodata.hot` 原来那一截的后面。
被 gdb 拦着走的程序慢，几件都比上面的短；子进程在 `exec` 以前一读只读数据就死（`rodata.py` 的老规矩），工具起的命令在这几件里
多半是失败的，读到的少了几样起子进程的那一路，排法照旧。

**没走完的重来，都不成的停下。** 一件走法的一遍没走完——在 gdb 里卡死（OR-1，2026-12-05，`tools/stall.py`：认出来就收掉）、
程序提前退了、驱动等不到、没走到剧本的最后一步（OR-1c，2026-12-05；各件的「走完了」见 [`_walk`]）——换一个新的目录从头重来，最多
`stall.TRIES` 遍；都没走完的以非零退出，`order.py` 报出是哪一件、走到哪一步（最后一个段落标记）、程序的退出码或者信号、gdb 日志
最后几行。原来（2026-12-01 起）没走完的照收录到的、只印一句，OR-1b 那次 `mixed` 在第 51 步程序退了、少录五百多个函数，排出来
的清单照常交了出去，没人看出来。
交叉编的（`order.py --target` 别的架构）程序在 gdb 里起不来，整个跳过（`order.py` 说一声）；`--idle-only`、`--reuse`、
`--unordered`、`--no-walks` 不录。

要装 gdb（同第 3b、4 步）。
"""

import codecs
import json
import os
import pty
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

import fcntl
import termios

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bench"))
import editing  # noqa: E402
import fake_model  # noqa: E402
import pace  # noqa: E402
import pty_run  # noqa: E402
import vt  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rodata  # noqa: E402
import stall  # noqa: E402

# 混合剧本录几轮。原型录的 300 轮里，清单以外头一次碰到的名字照轮数累计（`h114` 的 `data/q2/mixed.hits`）：100 轮到了 87% 的字节、
# 150 轮 94%、200 轮 96%，300 轮全部；在 gdb 里 150 轮约 7 分钟，300 轮约 14 分钟。取 150 轮。
MIXED_TURNS = 150
# 各功能一段：(走法名, `long.py` 的操作, 排的时候那一簇叫什么)。
FEATURES = (
    ("f-paste", "paste", "粘贴大段文字"), ("f-pasteimg", "pasteimg", "贴图"), ("f-model", "model", "/model"),
    ("f-preset", "preset", "/preset"), ("f-config", "config", "设置页"), ("f-agents", "agents", "子代理"),
    ("f-mcp", "mcp", "MCP"), ("f-bgdone", "bgdone", "后台命令跑完"), ("f-bgkill", "bgkill", "后台命令被打断"),
    ("f-watch", "watch", "后台命令 watch"), ("f-compact", "compact", "压缩"), ("f-undo", "undo", "撤回和重做"),
    ("f-patch", "patch", "经命令改文件"), ("f-image", "image", "view 图片"),
    ("f-readbig", "readbig", "view 大文件"), ("f-big", "big", "大的工具输出"), ("f-longans", "longans", "几万 token 的长回答"),
    ("f-files", "files", "/files"), ("f-editor", "editor", "外部编辑器"), ("f-interrupt", "interrupt", "回答中途打断"),
    ("f-copy", "copy", "/copy"), ("f-suspend", "suspend", "Ctrl+Z"), ("f-resize", "resize", "改窗口大小"),
    ("f-redraw", "redraw", "整屏重画"),
)
VIEW_OPS = "round,round,round,round,scroll,pgkeys,expand,history,sessions,round"
# 最后三簇：(走法名, 那一簇叫什么)。
LAST = (("acp", "ACP"), ("askcli", "ask 命令行"), ("shellhook", "shell 集成"), ("settings", "设置页（litemiyu config 进程）"))
# 不属于对话进程的走法（CF-1，2026-12-05）：对话里的设置页、`/preset` 的预设页、第一次运行的开头都在 `litemiyu config` 的子进程里跑，
# 对话进程从来不跑设置页的函数；它们只在这几件走法里录（`walk_settings` 直接起 `litemiyu config`、`litemiyu shellhook setup`），
# 排的时候算 `litemiyu config` 那个进程的，不该和对话的代码排在一起。对话里开设置页的 `f-config`（和 `order.py` 的「开一次设置页」）
# 现在只录得到对话进程让出、接回终端那一截（gdb、模拟器都只跟着对话进程，不跟进子进程）。
SETTINGS_PROCESS = ("settings",)
# 前三层：(层名, [(走法, 收哪些段落)])：段落照走法里的标记（[`Recorder.mark`]）认，`None` 是整份。打字那一段里「照真模型的节奏说
# 一句」归第二层，翻和会话那一段里「翻输入历史」归第一层（同原型的 `plan2.json`）。
LAYERS = (
    ("打字和编辑", (("typing", lambda label: label != "send"), ("view", lambda label: label.endswith(":history")))),
    ("真模型节奏的出字", (("stream", None), ("typing", lambda label: label == "send"))),
    ("翻和会话", (("view", None),)),
)
# 英文用户平常的起法（`everyday`）那一簇放在整截的最后（[`arrange`]）：别的走法也碰到的照旧归别的层，这一簇只收英文界面、XDG、
# `secrets.toml`、存下的配色、HTTP 明文这几样条件才走到的。放在前面时它挤开后面各层，中文界面、单目录的人照拟真剧本说一轮多带进
# 64～128 kB（帮手一百四十一 P6 第一、二版量到）。
EVERYDAY = ("everyday", "英文用户平常的起法")
# 全部走法，照「长的先起」的先后（`run_tasks` 照先后起，同时几件）。
WALKS = ("mixed", "stream", "view", "typing", "everyday", *(name for name, _op, _what in FEATURES), *(name for name, _what in LAST))
# 只读数据补量的几件，照排的先后：(走法名, 量多久封顶（秒）)。
RODATA_WALKS = (("ro-everyday", 900), ("ro-typing", 900), ("ro-stream", 1500), ("ro-view", 1500), ("ro-features", 2400))
RODATA_FEATURE_OPS = ("round,paste,pasteimg,model,preset,config,agents,mcp,bgdone,watch,compact,undo,patch,image,"
                      "readbig,big,files,editor,interrupt,copy,resize,redraw,history,pgkeys,round")
# 等输入框最多等多久（秒）：gdb 里起来要先插一万多个断点（几秒到十几秒），只读数据那几件被拦着走更慢。
READY = 600.0

# gdb 里跑的那一段（gdb 自带的 Python，同 `sweep.py` 的 `INSIDE`）：要的东西都从环境变量拿。每停一次往 `WK_HITS` 追加一行
# 「时刻\t进程号\t名字」（写一行冲一次，gdb 被杀掉也不丢）。`WK_ATTACH=1` 是接到启动脚本里停着的 sh 上，等它 `exec` 成程序。
INSIDE = r'''
import json, os, time
import gdb
TODO = json.load(open(os.environ["WK_TODO"]))
BINARY = os.path.realpath(os.environ["WK_BINARY"])
HITS = open(os.environ["WK_HITS"], "a", buffering=1)
for command in ("set language c", "set pagination off", "set confirm off", "set breakpoint always-inserted on"):
    gdb.execute(command)
if os.environ.get("WK_ATTACH"):
    gdb.execute("handle SIGSTOP nostop noprint nopass")
    gdb.execute("catch exec")
    apid = gdb.selected_inferior().pid
    for _ in range(50):
        gdb.execute("continue")
        if os.path.realpath(f"/proc/{apid}/exe") == BINARY:
            break
    else:
        raise gdb.GdbError("启动脚本没 exec 成程序")
    gdb.execute("delete")
else:
    gdb.execute("set inferior-tty " + os.environ["WK_TTY"])
    gdb.execute("break main")
    gdb.execute("run")
    gdb.execute("delete")
# 程序自己用的信号照常交给它，不停。
gdb.execute("handle SIGPIPE SIGCHLD SIGWINCH SIGALRM SIGUSR1 SIGUSR2 SIGTERM SIGHUP SIGTSTP SIGCONT SIGTTIN SIGTTOU SIGINT SIGQUIT nostop noprint pass")
gdb.execute("set detach-on-fork on")
gdb.execute("set follow-fork-mode parent")
pid = gdb.selected_inferior().pid
base = None
for line in open(f"/proc/{pid}/maps"):
    fields = line.split()
    if len(fields) >= 6 and os.path.realpath(fields[5]) == BINARY and int(fields[2], 16) == 0:
        base = int(fields[0].split("-")[0], 16) - int(os.environ["WK_FIRST"], 16)
        break
if base is None:
    raise gdb.GdbError("没找到程序装在哪")
names = {}
for address, name in TODO:
    names.setdefault(address, name)
for address in names:
    gdb.Breakpoint(f"*{base + address:#x}", internal=True, temporary=True)
HITS.write(f"{time.time():.3f}\t{pid}\t#ready {len(names)}\n")
# 驱动要发给程序的 SIGCONT（OR-1）：驱动不从外面发（会清掉 gdb 停线程时发出去、还没收走的 SIGSTOP，gdb 等不到那条线程报停，
# 卡死），只放下记号 `WK_CONT`；这里在所有线程都停在手里的时候用 `queue-signal` 交给停下的那条线程。记号放下 0.3 秒还没停下，
# 给程序发一个它不用的实时信号 `SIG44`，gdb 照下面的设置停下、不交给程序（OR-1b，2026-12-05：原来请 gdb `interrupt`，gdb 的
# `interrupt` 是给程序的进程组发 SIGINT，程序收到就照 Ctrl+C 那样退了，混着用的走法在第 51 步提前结束、少录五百多个函数）。
CONT = os.environ.get("WK_CONT")
NUDGE = 44
running = [False]
gdb.execute(f"handle SIG{NUDGE} stop noprint nopass")


def watch_cont():
    asked = None
    while True:
        time.sleep(0.05)
        if not (CONT and os.path.exists(CONT)):
            asked = None
            continue
        if running[0] and asked is None:
            asked = time.monotonic()
        if asked is not None and time.monotonic() - asked > 0.3 and running[0]:
            asked = time.monotonic() + 3600
            try:
                os.kill(pid, NUDGE)
            except OSError:
                pass


if CONT:
    import threading
    threading.Thread(target=watch_cont, daemon=True).start()
while True:
    running[0] = True
    try:
        gdb.execute("continue")
    except gdb.error:
        break
    finally:
        running[0] = False
    try:
        pc = int(gdb.parse_and_eval("$pc")) - base
    except gdb.error:
        break
    name = names.pop(pc, None)
    if name is not None:
        HITS.write(f"{time.time():.3f}\t{pid}\t{name}\n")
    if CONT and os.path.exists(CONT):
        # 交给主线程：从外面发给进程的信号，内核先挑主线程（它没挡着的话），读按键的线程等在 poll 里的那一路（被打断）照样走得到。
        gdb.execute("thread 1")
        gdb.execute("queue-signal SIGCONT")
        os.remove(CONT)
        HITS.write(f"{time.time():.3f}\t{pid}\t#cont\n")
# 程序自己退了（OR-1c）：退出码或者信号也写上（[`Recorder.kill`] 认「提前退了」时报出来）。
code, sig = gdb.convenience_variable("_exitcode"), gdb.convenience_variable("_exitsignal")
HITS.write(f"{time.time():.3f}\t{pid}\t#over code={code} signal={sig}\n")
'''

# 启动脚本（[`Recorder.launcher`]）：分出一个子进程，它先准 gdb 接上来（`prctl(PR_SET_PTRACER, 任何进程)`：Yama 的
# `ptrace_scope` 是 1 的机器上，gdb 不是它的祖先就接不上；另一台测试机、GitHub 的机器都是 1），再停住自己；gdb 接上去以后放它
# `exec` 成程序。标准输入、输出、错误原样是调的一方给的；脚本等它退出，照它的退出码退。gdb 的输出写进日志，不混进程序的。
LAUNCH = """#!{python} -I
import ctypes, os, signal, subprocess, sys, time
child = os.fork()
if child == 0:
    ctypes.CDLL(None).prctl(0x59616D61, ctypes.c_ulong(0xFFFFFFFFFFFFFFFF), 0, 0, 0)
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv({binary!r}, [{binary!r}] + sys.argv[1:])
env = dict(os.environ, WK_ATTACH="1", WK_TODO={todo!r}, WK_BINARY={binary!r}, WK_HITS={hits!r}, WK_FIRST={first!r})
with open({log!r}, "a") as log:
    gdb = subprocess.Popen(["gdb", "-q", "-nx", "-batch", "-p", str(child), "-x", {script!r}], env=env,
                           stdin=subprocess.DEVNULL, stdout=log, stderr=log)
woke = False
while True:
    done, status = os.waitpid(child, os.WNOHANG)
    if done:
        break
    if gdb.poll() is not None and not woke:
        # gdb 没接上就退了（不让接、没装）：放它照常跑，不录。
        os.kill(child, signal.SIGCONT)
        woke = True
    time.sleep(0.05)
try:
    gdb.wait(30)
except subprocess.TimeoutExpired:
    gdb.kill()
sys.exit(os.waitstatus_to_exitcode(status) if os.WIFEXITED(status) else 128 + os.WTERMSIG(status))
"""


class Recorder:
    """把 `pty_run.spawn`、`pty_run.kill` 换成在 gdb 里起、杀（这个进程里，`install` 以后）。`mode` 是 `calls`（录函数，[`INSIDE`]）或者
    `rodata`（录只读数据，`rodata.INSIDE`：只拦第一次起的那一个程序，读完以后才放它退出）。起的不是 `binary` 的照原样起。"""

    def __init__(self, binary, work, mode="calls", todo=None, map_file=None, cap=600.0):
        self.binary, self.work, self.mode, self.cap = os.path.realpath(binary), work, mode, cap
        os.makedirs(work, exist_ok=True)
        self.hits = os.path.join(work, "hits.tsv")
        self.todo = todo
        self.first = rodata.first_load(self.binary) & ~(rodata.PAGE - 1)
        self.script = os.path.join(work, "inside.py")
        with open(self.script, "w") as f:
            f.write(INSIDE if mode == "calls" else rodata.INSIDE)
        self.traced = {}
        self.logs = 0
        # 要交给程序的 SIGCONT 的记号（gdb 里那一段看它，[`INSIDE`]）；交了几次、退回从外面发了几次。
        self.cont_flag = os.path.join(work, "cont.flag")
        self.conts = {"gdb": 0, "outside": 0}
        # 在 gdb 里起的程序里，杀它以前已经自己没了的（OR-1c）：每个一句「怎么没的、gdb 日志最后几行」。
        self.ended = []
        self.rodata = None
        if mode == "rodata":
            sections = rodata.sections(map_file)
            if not sections:
                raise SystemExit(f"链接地图 {map_file} 里没认出只读数据的输入段")
            with open(os.path.join(work, "sections.json"), "w") as f:
                json.dump(sections, f)
        self.plain_spawn, self.plain_kill = pty_run.spawn, pty_run.kill
        pty_run.spawn, pty_run.kill = self.spawn, self.kill

    def cont(self, pid):
        """给 gdb 底下跑着的程序 `pid` 发 SIGCONT（OR-1）：放下记号，等 gdb 里那一段在线程都停着的时候交给它，最多等 3 秒；
        等不到（gdb 那一头没停下来）的退回从外面发。`pid` 不是 gdb 底下的程序的交回假，由调的一方照常发。"""
        if self.mode != "calls" or not any(pid in descendants(gdb) for gdb in self.traced):
            return False
        with open(self.cont_flag, "w") as f:
            f.write("SIGCONT\n")
        end = time.monotonic() + 3.0
        while os.path.exists(self.cont_flag) and time.monotonic() < end:
            time.sleep(0.02)
        if os.path.exists(self.cont_flag):
            os.remove(self.cont_flag)
            self.conts["outside"] += 1
            os.kill(pid, signal.SIGCONT)
        else:
            self.conts["gdb"] += 1
        return True

    def mark(self, label):
        """在记录里写一行「从这一刻起是哪一段」。"""
        with open(self.hits, "a") as f:
            f.write(f"{time.time():.3f}\t0\t@{label}\n")

    def environment(self, env):
        environ = pty_run.environment(env)
        if self.mode == "calls":
            environ.update(WK_TODO=self.todo, WK_BINARY=self.binary, WK_HITS=self.hits, WK_FIRST=hex(self.first),
                           WK_CONT=self.cont_flag)
        else:
            environ.update(RO_SECTIONS=os.path.join(self.work, "sections.json"), RO_OUT=os.path.join(self.work, "rodata.json"),
                           RO_READY=os.path.join(self.work, "ready"), RO_BINARY=self.binary, RO_FIRST=hex(self.first),
                           RO_PAGE=str(rodata.PAGE), RO_QUIET=str(rodata.QUIET), RO_CAP=str(self.cap),
                           RO_BUDGET=str(rodata.BUDGET), RO_SIGNALS="1")
        environ.setdefault("PATH", "/usr/bin:/bin")
        return environ

    def spawn(self, argv, env=None, host=(), cwd=None, fds=None):
        """同 `pty_run.spawn`，起的是 `binary` 的改在 gdb 里起（程序的终端是另开的一对伪终端，gdb 的 `inferior-tty`）。交回的
        进程号是 gdb 的，伪终端是那一对的主端。`host`（套 `systemd-run` 的那一层）不要：gdb 和程序都在 `order.py` 那一层里。"""
        traced = not fds and os.path.realpath(argv[0]) == self.binary and (self.mode == "calls" or self.rodata is None)
        if not traced:
            return self.plain_spawn(argv, env, cwd=cwd, fds=fds)
        runtime = pty_run.runtime_dir()
        environ = self.environment({"XDG_RUNTIME_DIR": runtime, **(env or {})})
        pty_run.steady(environ, self.binary)  # 放好「在这一种终端里用过」的样子（同 `pty_run.spawn`，RL-2）
        master, slave = pty.openpty()
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", pty_run.ROWS, pty_run.COLS, *pty_run.pixels()))
        environ["WK_TTY" if self.mode == "calls" else "RO_TTY"] = os.ttyname(slave)
        self.logs += 1
        with open(os.path.join(self.work, f"gdb.{self.logs}.log"), "w") as log:
            proc = subprocess.Popen(["gdb", "-q", "-nx", "-batch", "-x", self.script, "--args", self.binary, *argv[1:]],
                                    env=environ, cwd=cwd, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                    start_new_session=True)
        self.traced[proc.pid] = (proc, slave, runtime, log.name)
        if self.mode == "rodata":
            self.rodata = proc.pid
        return proc.pid, master

    def kill(self, pid, fd):
        """同 `pty_run.kill`。录只读数据的那一个：先告诉 gdb 走完了（`RO_READY`），接着读伪终端，等它再闲 `rodata.QUIET` 秒、自己
        写完结果杀掉程序；录函数的：先杀程序（gdb 底下的进程）再杀 gdb。"""
        if pid not in self.traced:
            return self.plain_kill(pid, fd)
        proc, slave, runtime, log = self.traced.pop(pid)
        # 走法里在 gdb 里起的程序都该活到这里（录只读数据的那一个由 gdb 那一头认，`rodata.json` 的 `why`）。
        if self.mode == "calls" and not self.alive(pid, proc):
            self.ended.append(f"程序在杀它以前自己没了（{ended_how(log, self.hits)}）；gdb 日志最后几行：{log_tail(log)}")
        if self.mode == "rodata":
            open(os.path.join(self.work, "ready"), "w").close()
            end = time.monotonic() + self.cap + 120
            while proc.poll() is None and time.monotonic() < end:
                try:
                    pty_run.pump(fd, 0.2)
                except OSError:
                    time.sleep(0.2)
        for child in descendants(pid):
            try:
                os.kill(child, signal.SIGKILL)
            except ProcessLookupError:
                pass
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        for handle in (slave, fd):
            try:
                os.close(handle)
            except OSError:
                pass
        shutil.rmtree(runtime, ignore_errors=True)
        return None

    def alive(self, gdb_pid, proc):
        """gdb `gdb_pid` 底下的程序还活着：gdb 还在，它的子进程里有一个没退出的是 `binary`。"""
        if proc.poll() is not None:
            return False
        try:
            with open(f"/proc/{gdb_pid}/task/{gdb_pid}/children") as f:
                kids = [int(x) for x in f.read().split()]
        except OSError:
            return False
        for kid in kids:
            try:
                with open(f"/proc/{kid}/stat") as f:
                    if f.read().rsplit(")", 1)[1].split()[0] in "ZX":
                        continue
                if os.path.realpath(f"/proc/{kid}/exe") == self.binary:
                    return True
            except OSError:
                continue
        return False

    def launcher(self, path):
        """写一个启动脚本到 `path`（[`LAUNCH`]），交回 `path`。只用于录函数。"""
        with open(path, "w") as f:
            f.write(LAUNCH.format(python=sys.executable, binary=self.binary, todo=self.todo, hits=self.hits,
                                  first=hex(self.first), script=self.script, log=os.path.join(self.work, "gdb.launch.log")))
        os.chmod(path, 0o755)
        return path

    def close(self):
        pty_run.spawn, pty_run.kill = self.plain_spawn, self.plain_kill


def log_tail(path, lines=6):
    """gdb 日志 `path` 的最后几行（一行，`⏎` 隔开）。"""
    try:
        with open(path, errors="replace") as f:
            text = f.read()[-4000:]
    except OSError:
        return "（没有 gdb 的日志）"
    return " ⏎ ".join(line.strip() for line in text.strip().splitlines()[-lines:])[-700:] or "（gdb 的日志是空的）"


def ended_how(log, hits):
    """程序怎么没的：gdb 日志里「退出码 N」「收到信号 X 死了」那一行，没有的看命中记录最后的 `#over`（[`INSIDE`]）。"""
    try:
        with open(log, errors="replace") as f:
            text = f.read()
    except OSError:
        text = ""
    for line in reversed(text.splitlines()):
        if "exited with code" in line or "exited normally" in line or "terminated with signal" in line:
            return line.strip()
    try:
        with open(hits, errors="replace") as f:
            over = [line.split("\t")[2].strip() for line in f if "\t#over" in line]
    except OSError:
        over = []
    if over and over[-1] != "#over code=None signal=None":
        return over[-1]
    return "退出码没拿到：杀它的时候它正在退出，或者 gdb 也没了"


def exit_status(pid):
    """进程 `pid` 已经退出的交回「退出码 N」「信号 X」，还在跑的交回 `None`。不收尸（留给 `pty_run.kill`）。多线程的进程主线程
    先退时 `/proc/<pid>/stat` 已经是 `Z`，别的线程退完以前还收不了尸、拿不到退出码：是 `Z` 的最多等 10 秒。"""
    end = time.monotonic() + (10.0 if _zombie(pid) else 0.0)
    while True:
        try:
            info = os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
        except ChildProcessError:
            return "已经收过尸"
        if info is not None or time.monotonic() >= end:
            break
        time.sleep(0.05)
    if info is None:
        return None
    if info.si_code == os.CLD_EXITED:
        return f"退出码 {info.si_status}"
    try:
        return f"信号 {signal.Signals(info.si_status).name}"
    except ValueError:
        return f"信号 {info.si_status}"


def _zombie(pid):
    try:
        with open(f"/proc/{pid}/stat") as f:
            return f.read().rsplit(")", 1)[1].split()[0] == "Z"
    except OSError:
        return False


def last_mark(path):
    """命中记录里最后一行段落标记（[`Recorder.mark`]），即走到了哪一步。"""
    mark = "（还没写第一个标记）"
    try:
        with open(path, errors="replace") as f:
            for line in f:
                fields = line.rstrip("\n").split("\t")
                if len(fields) >= 3 and fields[2].startswith("@"):
                    mark = fields[2][1:]
    except OSError:
        pass
    return mark


def descendants(pid):
    """`pid` 底下的全部进程。"""
    out, todo = [], [pid]
    while todo:
        at = todo.pop()
        try:
            with open(f"/proc/{at}/task/{at}/children") as f:
                kids = [int(x) for x in f.read().split()]
        except OSError:
            continue
        out += kids
        todo += kids
    return out


def wait_prompt(fd, seconds=READY):
    """读伪终端，等画出输入框。"""
    seen, end = b"", time.monotonic() + seconds
    while pace.realuse.measure.PROMPT not in seen:
        if time.monotonic() > end:
            raise SystemExit(f"没画出输入框：{seen[-300:]!r}")
        seen = (seen + pty_run.pump(fd, 0.3))[-65536:]


def sandbox(root):
    """`root` 下的数据目录、工作目录（`bench/pace.py` 的小项目）和照真模型节奏回答的假模型，交回 (假模型, 环境, 工作目录)。"""
    work = pace.project(root)
    server = pace.Server(os.path.join(root, "certs"), work)
    env = fake_model.home(os.path.join(root, "data"), server.url, server.trusted, fake_model.generated())
    return server, env, work


def walk_typing(rec, root):
    """打字和编辑（开头「走法」）。"""
    server, env, work = sandbox(root)
    rec.mark("start")
    pid, fd = pty_run.spawn([rec.binary], env, cwd=work)
    try:
        wait_prompt(fd)
        pty_run.pump(fd, 3.0)
        rec.mark("type")
        editing.edit(fd, pty_run.pump)
        rec.mark("slash")
        editing.slash(fd, pty_run.pump)
        rec.mark("send")
        pace.say(server, fd, pty_run.pump, "S3")
        pty_run.pump(fd, 2.0)
        rec.mark("history")
        editing.history(fd, pty_run.pump)
        rec.mark("end")
    finally:
        pty_run.kill(pid, fd)
        server.close()


# 英文用户平常的起法（[`walk_everyday`]）：走完开头设置写下的配置、`secrets.toml` 里的密钥、上次存下的终端配色（程序自己写的
# 那一行：前景、背景、16 色）。终端配色照 VS Code 自带终端的默认色（很多人用的那一套）。
EVERYDAY_CONFIG = """[ui]
language = "auto"

[tui]
keys = "vim"
icons = "nerd"

[providers.local]
driver = "openai-chat"
base_url = "{url}"
key = {{ secret = "local" }}

[providers.local.models."m1"]
window = 128000
reasoning = ["low", "medium", "high"]
effort = "high"

[models]
chat = "local/m1"

[presets.mine]
unlisted = "on"

[presets.mine.features]
env-time = false

[models.catalog]
url = "{catalog}"
"""
EVERYDAY_WORDS = "please take a look at the main file and tell me what the first function does "


class CatalogHandler(pace.Handler):
    """同 `pace.Handler`，另回 `GET /api.json`：模型目录（`fake_model.generated()` 造的那一份）。程序照配置的地址去取目录，
    不去连外面真的 models.dev（录的时候不碰外网；头一次起来取到、记下取的时刻，第二次起来照缓存用、不再取，同平常）。"""

    def do_GET(self):  # noqa: N802
        if self.path.rstrip("/").endswith("/api.json"):
            body = fake_model.generated().encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            self.send_error(404)


class PlainServer(pace.Server):
    """同 `pace.Server`（照真模型的节奏回），只是走本机的 HTTP 明文：自己跑模型、走内网转发的人连的多半是 `http://`。
    模型目录也在这里取（[`CatalogHandler`]）。"""

    def __init__(self, project, seed=1):  # noqa: D107  不调父类：父类一开头就套 TLS
        import http.server  # noqa: PLC0415
        import threading  # noqa: PLC0415

        self.project, self.seed = project, seed
        self.lock = threading.Lock()
        self.finished = []
        self.requests = 0
        self.httpd = http.server.ThreadingHTTPServer((fake_model.REMOTE, 0), CatalogHandler)
        self.httpd.daemon_threads = True
        self.httpd.owner = self
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.url = f"http://{fake_model.REMOTE}:{self.httpd.server_address[1]}/v1"
        self.catalog = f"http://{fake_model.REMOTE}:{self.httpd.server_address[1]}/api.json"


def everyday_home(root, url, catalog):
    """`root/home` 下照 XDG 摆好英文用户的数据（开头「走法」的 `everyday`），交回给程序的环境变量（不设 `LITEMIYU_HOME`）。"""
    home = os.path.join(root, "home")
    dirs = {"XDG_CONFIG_HOME": ".config", "XDG_DATA_HOME": ".local/share", "XDG_STATE_HOME": ".local/state",
            "XDG_CACHE_HOME": ".cache"}
    env = {key: os.path.join(home, sub) for key, sub in dirs.items()}
    config = os.path.join(env["XDG_CONFIG_HOME"], "litemiyu")
    state = os.path.join(env["XDG_STATE_HOME"], "litemiyu")
    for path in (config, state, os.path.join(env["XDG_DATA_HOME"], "litemiyu"), os.path.join(env["XDG_CACHE_HOME"], "litemiyu")):
        os.makedirs(path, mode=0o700, exist_ok=True)
    with open(os.path.join(config, "config.toml"), "w") as f:
        f.write(EVERYDAY_CONFIG.format(url=url, catalog=catalog))
    fd = os.open(os.path.join(config, "secrets.toml"), os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write('local = "sk-bench"\n')
    # 终端颜色和照它生成的配色不在这里写：`pty_run.spawn` 起程序以前照伪终端扮的那一种终端放好（`pty_run.steady`，RL-2）。
    env.update({"HOME": home, "LANG": "en_US.UTF-8", "LANGUAGE": "en_US:en", "TMPDIR": os.path.join(root, "tmp")})
    return env


def say_en(server, fd, tag, timeout=600.0):
    """同 `pace.say`，打的是英文：一个字一个字地打（像人敲键），回车，等这一轮回完、屏幕静下来。"""
    before = len(server.finished)
    for ch in f"〔{tag}〕" + EVERYDAY_WORDS:
        os.write(fd, ch.encode())
        pty_run.pump(fd, 0.02)
    pty_run.pump(fd, 0.3)
    os.write(fd, b"\r")
    end = time.monotonic() + timeout
    while True:
        chunk = pty_run.pump(fd, 0.5 if len(server.finished) > before else 0.1)
        if len(server.finished) > before and not chunk:
            return
        if time.monotonic() > end:
            raise SystemExit(f"〔{tag}〕等了 {timeout:.0f} 秒没回完")


def walk_everyday(rec, root):
    """英文用户平常的起法（开头「走法」）。头一次起来说一轮、退出（留下输入历史和一个旧会话，同平常用过的人）；第二次起来是
    要录的那一段：不等画完就打字，删掉重打，照真模型的节奏说一轮问答、一轮带工具，闲一会儿再敲一个键删掉。两次都录（头一次
    是新用户第一次起来的路，同样是真的）。"""
    work = pace.project(root)
    os.makedirs(os.path.join(root, "tmp"), exist_ok=True)
    server = PlainServer(work)
    env = everyday_home(root, server.url, server.catalog)
    # 问终端的几句（颜色、DA1、键盘协议）由 `pty_run.pump` 照真终端回（RL-2，原来这一件自己回、别的走法都不回）。
    try:
        rec.mark("first")
        pid, fd = pty_run.spawn([rec.binary], env, cwd=work)
        try:
            wait_prompt(fd)
            say_en(server, fd, "S3")
            pty_run.pump(fd, 1.0)
        finally:
            pty_run.kill(pid, fd)
        rec.mark("start")
        pid, fd = pty_run.spawn([rec.binary], env, cwd=work)
        try:
            # 起来就打字：程序还在起（gdb 里起得更慢），字先进伪终端，程序读到时照样当打字办。
            os.write(fd, b"hello")
            wait_prompt(fd)
            pty_run.pump(fd, 1.0)
            rec.mark("type")
            for _ in range(5):
                os.write(fd, b"\x7f")
                pty_run.pump(fd, 0.05)
            rec.mark("S3")
            say_en(server, fd, "S3")
            pty_run.pump(fd, 2.0)
            rec.mark("S4")
            say_en(server, fd, "S4")
            pty_run.pump(fd, 3.0)
            rec.mark("idle-key")
            os.write(fd, b"a")
            pty_run.pump(fd, 0.5)
            os.write(fd, b"\x7f")
            pty_run.pump(fd, 2.0)
            rec.mark("end")
        finally:
            pty_run.kill(pid, fd)
    finally:
        server.close()


def walk_stream(rec, root):
    """照真模型的节奏出字（开头「走法」）：闲着敲一个键再删掉，〔S3〕〔S3〕〔S4〕〔S4〕〔S5〕〔S6〕。"""
    server, env, work = sandbox(root)
    rec.mark("start")
    pid, fd = pty_run.spawn([rec.binary], env, cwd=work)
    try:
        wait_prompt(fd)
        pty_run.pump(fd, 3.0)
        rec.mark("S1k")
        os.write(fd, b"a")
        pty_run.pump(fd, 0.5)
        os.write(fd, b"\x7f")
        pty_run.pump(fd, 2.0)
        for tag in ("S3", "S3", "S4", "S4", "S5", "S6"):
            rec.mark(tag)
            pace.say(server, fd, pty_run.pump, tag)
            pty_run.pump(fd, 2.0)
        rec.mark("end")
    finally:
        pty_run.kill(pid, fd)
        server.close()


def walk_long(rec, root, ops=None, turns=MIXED_TURNS, seed=1):
    """`bench/long.py`：给了 `ops` 的照 `--ops` 那一串，没给的照种子 `seed` 走 `turns` 轮的混合剧本。每一步开头写一行标记
    `op:<第几步>:<操作>`。交回 long.py 记到的毛病（条数）和没做成的步。"""
    import long  # noqa: PLC0415  （只在这几件里用：它引的东西多）
    import scene  # noqa: PLC0415

    plain_ready = scene.Window.ready
    scene.Window.ready = lambda self, timeout=READY: plain_ready(self, timeout)
    long.os = _ContViaGdb(rec)
    for name in {*(ops.split(",") if ops else ()), *long.TALK_OPS, *long.UI_OPS}:
        method = getattr(long.Script, "op_" + name)

        def op(self, *args, _method=method, _name=name, **kwargs):
            rec.mark(f"op:{self.d.step}:{_name}")
            return _method(self, *args, **kwargs)

        setattr(long.Script, "op_" + name, op)

    class Args:
        pass

    args = Args()
    args.turns, args.every, args.settle, args.seed, args.until, args.ops, args.skip = turns, 10_000, 2.0, seed, None, ops, ""
    args.strace, args.json, args.keep, args.dump, args.root = 0, None, False, None, root
    rec.mark("start")
    place = tempfile.mkdtemp(prefix="long-", dir=root)
    try:
        result = long.run(rec.binary, args, place)
    finally:
        long.os = os
    findings = result.get("findings") or []
    note = f"long.py 记了 {len(findings)} 条毛病" + (
        "（" + "；".join(f"{f.get('op')}：{f.get('what')}" for f in findings[:3]) + "）" if findings else "")
    if result.get("failed_ops"):
        note += f"，没做成的步 {result['failed_ops']}"
    if result.get("crashed"):
        # 走法没走到最后一步（OR-1c）：这一件没录成，[`run`] 换新目录重来。
        raise SystemExit(f"程序退了：{result['crashed']}（{note}）")
    return note


class _ContViaGdb:
    """给 `bench/long.py` 换上的 `os`（[`walk_long`]）：别的照原样，`kill` 发给 gdb 底下的程序的 SIGCONT 改经 [`Recorder.cont`]。"""

    def __init__(self, rec):
        self.rec = rec

    def __getattr__(self, name):
        return getattr(os, name)

    def kill(self, pid, sig):
        if sig == signal.SIGCONT and self.rec.cont(pid):
            return
        os.kill(pid, sig)


def walk_settings(rec, root):
    """设置页那个进程（[`SETTINGS_PROCESS`]）：`litemiyu config` 起来，主菜单的每一页进去、往下挪几格、出来（预设页开新建的窗、
    供应商页开加一家的窗再关），关掉；再在一份没有配置的数据目录里起 `litemiyu shellhook setup`（只走开头，同第一次运行时
    子进程走的那一路），操作方式、图标两步回车过去，到接模型那一步。两个程序都停在那里由 `rec.kill` 收掉（OR-1c：自己退出的算
    没走完）。按键照 `crates/lm2/tests/pty/settings_keys.rs`。"""
    url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)

    screens = {}

    def wait(fd, text, seconds=READY, seen=b""):
        """等 `text` 画到屏幕上；`seen` 是刚才已经读到的（按了键以后等着的那一下读到的也算，不然画面不再变时等不到）。照画出来的
        屏幕认（`vt.Screen`），不照字节认：真彩色下一行里的字分几段上色（RL-2 伪终端照真终端回话以后，「Enter」和「进入」中间
        夹着颜色），字节里找不到整句。"""
        screen, decode = screens.setdefault(fd, (vt.Screen(pty_run.ROWS, pty_run.COLS),
                                                 codecs.getincrementaldecoder("utf-8")(errors="replace").decode))
        screen.feed(decode(seen))
        end = time.monotonic() + seconds
        while text not in screen.text():
            if time.monotonic() > end:
                raise SystemExit(f"没等到「{text}」：{screen.text()[-300:]!r}")
            screen.feed(decode(pty_run.pump(fd, 0.3)))

    rec.mark("start")
    pid, fd = rec.spawn([rec.binary, "config"], env, cwd=work)
    try:
        wait(fd, "Enter 进入")
        rec.mark("pages")
        for page in range(8):
            # 键照真终端发（`pty_run.key`：程序开了 kitty 键盘协议以后 `Esc` 照协议发，RL-2）。
            for _ in range(page):
                pty_run.key(fd, "Down")
                pty_run.pump(fd, 0.2)
            pty_run.key(fd, "Return")
            pty_run.pump(fd, 1.0)
            for _ in range(6):
                pty_run.key(fd, "Down")
                pty_run.pump(fd, 0.15)
            if page in (2, 4):
                # 供应商和模型：加一家的目录窗；预设：新建的窗。
                os.write(fd, b"a")
                pty_run.pump(fd, 1.0)
                pty_run.key(fd, "Escape")
                pty_run.pump(fd, 0.6)
            # 回主菜单：不认画面上的字（页里拉模型列表没拉到时，底下那一行换成了一句报错，「Enter 进入」不一定在），只等一会儿。
            pty_run.key(fd, "Escape")
            pty_run.pump(fd, 1.0)
            # 回到主菜单时光标照旧停在进去的那一页：挪回第一页。
            for _ in range(page):
                pty_run.key(fd, "Up")
                pty_run.pump(fd, 0.15)
        # 停在主菜单，由 `rec.kill` 收掉（自己按 `Esc` 退出的话 OR-1c 当它没走完）。
        rec.mark("end")
        pty_run.pump(fd, 1.0)
    finally:
        rec.kill(pid, fd)
    fresh = os.path.join(root, "fresh")
    os.makedirs(os.path.join(fresh, "home"), exist_ok=True)
    screens.clear()  # 另一个程序：伪终端的号可能是同一个，屏幕重新认
    rec.mark("opening")
    pid, fd = rec.spawn([rec.binary, "shellhook", "setup"], {"LITEMIYU_HOME": fresh, "HOME": os.path.join(fresh, "home")},
                        cwd=work)
    try:
        wait(fd, "你喜欢的操作方式")
        seen = b""
        for _ in range(2):
            os.write(fd, b"\r")
            seen += pty_run.pump(fd, 1.0)
        wait(fd, "选择模型供应商", 60.0, seen[-65536:])
        rec.mark("end")
        pty_run.pump(fd, 1.0)
    finally:
        rec.kill(pid, fd)


def walk_acp(rec, root):
    """`litemiyu acp`：像编辑器那样从标准输入发 JSON-RPC、从标准输出读（两头都是管道，同 `bench/acp.py`；经启动脚本起，起来那一截
    也录）：握手、开会话、说两句、让假模型调一次 `shell`（`fake_model.SHELL_CALL`）。"""
    import threading  # noqa: PLC0415

    url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    runtime = pty_run.runtime_dir()
    environ = pty_run.environment({"XDG_RUNTIME_DIR": runtime, **env})
    launch = rec.launcher(os.path.join(root, "launch.sh"))
    rec.mark("start")
    proc = subprocess.Popen([launch, "acp"], env=environ, cwd=work, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL)
    lines, cond = [], threading.Condition()

    def read():
        for line in proc.stdout:
            with cond:
                lines.append(line)
                cond.notify_all()

    threading.Thread(target=read, daemon=True).start()

    def send(message):
        proc.stdin.write((json.dumps(message, ensure_ascii=False) + "\n").encode())
        proc.stdin.flush()

    def answer(rid):
        """等编号 `rid` 的回答；路上程序来问权限的（`session/request_permission`）照第一个选项答。"""
        end = time.monotonic() + READY
        seen = 0
        while time.monotonic() < end:
            with cond:
                cond.wait(0.5)
                fresh, seen = lines[seen:], len(lines)
            for raw in fresh:
                try:
                    got = json.loads(raw)
                except ValueError:
                    continue
                if got.get("id") == rid and "method" not in got:
                    return got
                if got.get("method") == "session/request_permission":
                    options = got.get("params", {}).get("options") or [{}]
                    send({"jsonrpc": "2.0", "id": got["id"],
                          "result": {"outcome": {"outcome": "selected", "optionId": options[0].get("optionId", "allow")}}})
        raise SystemExit(f"ACP 编号 {rid} 没等到回答")

    try:
        send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}})
        answer(1)
        send({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": work, "mcpServers": []}})
        session = answer(2)["result"]["sessionId"]
        for rid, text in ((3, "你好"), (4, fake_model.SHELL_CALL), (5, "再说一句")):
            rec.mark(f"prompt:{rid}")
            send({"jsonrpc": "2.0", "id": rid, "method": "session/prompt",
                  "params": {"sessionId": session, "prompt": [{"type": "text", "text": text}]}})
            answer(rid)
        time.sleep(2.0)
    finally:
        proc.stdin.close()
        try:
            proc.wait(30)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        shutil.rmtree(runtime, ignore_errors=True)
    # 走完了（OR-1c）：五个回答都等到了（上面等不到的报错），标准输入关上以后程序自己退出、退出码 0。
    if proc.returncode != 0:
        raise SystemExit(f"ACP 关上标准输入以后程序的退出码是 {proc.returncode}（启动脚本照程序的交回，128 以上是信号）")


def walk_askcli(rec, root):
    """`litemiyu ask`：标准输出是管道（经启动脚本起，起来那一截也录）。说一句；再从标准输入交一段话说一句。"""
    url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    environ = pty_run.environment({"XDG_RUNTIME_DIR": pty_run.runtime_dir(), "TMPDIR": env.get("TMPDIR", root), **env})
    launch = rec.launcher(os.path.join(root, "launch.sh"))
    notes = []
    for argv, given in (([launch, "ask", "你好，说两句"], b""), ([launch, "ask", "看看这一段"], "标准输入里的一段话。".encode())):
        rec.mark("ask")
        done = subprocess.run(argv, env=environ, cwd=root, input=given, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              timeout=READY)
        notes.append(f"退出码 {done.returncode}、输出 {len(done.stdout)} 字节")
        # 走完了（OR-1c）：每一次都是退出码 0、标准输出上有回答。
        if done.returncode != 0 or not done.stdout:
            shutil.rmtree(environ["XDG_RUNTIME_DIR"], ignore_errors=True)
            raise SystemExit(f"ask 第 {len(notes)} 次没答完：" + "；".join(notes))
    shutil.rmtree(environ["XDG_RUNTIME_DIR"], ignore_errors=True)
    return "；".join(notes)


def walk_shellhook(rec, root):
    """shell 集成（开头「录法」）：前台 `shellhook say` 经启动脚本起（它起的后台进程不录）；后台 `shellhook worker` 照前台起它的
    样子经启动脚本直接起三次（打 `/model` 开选择框再关上、说一句后等一条前台命令跑完（CT-3d 以前是被问一个问题再答）、说一句
    让假模型调一次 `shell`），前台的消息由这边发（同 `order.py` 的 `shell_say`）。"""
    import shellhook  # noqa: PLC0415  （借它的「说一句以后跑一条前台命令」那一种假模型）

    url, trusted = fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)
    env = fake_model.home(os.path.join(root, "data"), url, trusted, fake_model.generated())
    work = os.path.join(root, "work")
    os.makedirs(work, exist_ok=True)
    launch = rec.launcher(os.path.join(root, "launch.sh"))
    me = str(os.getpid())
    notes = []
    # 前台：同 shell 的钩子脚本那样，那句话从标准输入给。
    rec.mark("front")
    script = f'printf \'%s\' "$MESSAGE" | "$PROGRAM" shellhook say --shell bash --shell-pid $$ --terminal {me}-front'
    pid, fd = pty_run.spawn(["/bin/sh", "-c", script], {**env, "MESSAGE": "你好", "PROGRAM": launch}, cwd=work)
    try:
        end = time.monotonic() + READY
        while time.monotonic() < end and not shellhook.zombie(pid):
            pty_run.pump(fd, 0.2)
        front = exit_status(pid)
        notes.append("前台" + (f"退出了（{front}）" if front else "没退出"))
    finally:
        pty_run.kill(pid, fd)
    # 走完了（OR-1c）：前台自己退出、退出码 0；后台三次都画出来了、自己退出、退出码 0（下面，见 [`_walk`]）。
    if front != "退出码 0":
        raise SystemExit("shell 集成没走完：" + "；".join(notes))
    # 后台：三次，各自一个终端记号。
    for n, (kind, text) in enumerate((("model", "/model"), ("asked", shellhook.ASKED), ("shell", fake_model.SHELL_CALL))):
        rec.mark(f"worker:{kind}")
        shellhook.ASK[0] = kind == "asked"
        near, far = socket.socketpair()
        argv = [launch, "shellhook", "worker", "--shell-pid", me, "--terminal", f"{me}-{n}"]
        pid, fd = pty_run.spawn(argv, env, cwd=work, fds={2: far.fileno()})
        far.close()
        try:
            data = text.encode()
            near.sendall(b"M" + struct.pack("<I", len(data)) + data)
            want = {"model": "╰".encode(), "asked": fake_model.ANSWER[-1].encode(), "shell": fake_model.ANSWER[-1].encode()}[kind]
            seen, end = b"", time.monotonic() + READY
            while want not in seen and time.monotonic() < end:
                seen += pty_run.pump(fd, 0.2)
            pty_run.pump(fd, 2.0)
            # 选择框按 Esc 关掉；`asked` 那一次（CT-3d 起回完话跑一条前台命令，`shellhook.HOLD`）、`shell` 那一次等它自己了结。
            if kind == "model":
                os.write(fd, b"\x1b")
            near.setblocking(False)
            got, end = b"", time.monotonic() + 60
            while b"X" not in got and time.monotonic() < end:
                pty_run.pump(fd, 0.1)
                try:
                    chunk = near.recv(4096)
                except BlockingIOError:
                    continue
                if not chunk:
                    break
                got += chunk
            notes.append(f"后台 {kind}：" + ("画出来了" if want in seen else "没等到画出来") + ("、办完了" if b"X" in got else "、没等到退出码"))
            near.close()
            # 控制线关了以后等它自己退出：在 gdb 底下收尾慢，机器忙的时候 10 秒不够（OR-1c 完整排一次时碰到过一次），等到 60 秒。
            end = time.monotonic() + 60
            while time.monotonic() < end and not shellhook.zombie(pid):
                pty_run.pump(fd, 0.1)
            back = exit_status(pid)
            notes[-1] += f"、{back}" if back else "、没退出"
        finally:
            pty_run.kill(pid, fd)
        # 关上选择框（`model`）不交退出码（没跑命令），历来的记录都是「没等到退出码」，不算没走完。
        if want not in seen or (kind != "model" and b"X" not in got) or back != "退出码 0":
            shellhook.ASK[0] = False
            raise SystemExit("shell 集成没走完：" + "；".join(notes))
    shellhook.ASK[0] = False
    return "；".join(notes)


def run(name, binary, root, todo=None, map_file=None):
    """录一件（`order.py` 的 `run_tasks` 里 `walk:<名字>` 那一件，在它自己的子进程里），交回能写成 JSON 的结果：
    录函数的 {"hits": [[段落, 名字]…], "note": 说明, "seconds": 秒}；录只读数据的（`ro-` 开头）{"names", "rests", "note", "seconds"}。
    一遍没走完的（OR-1c：在 gdb 里卡死、程序提前退了、驱动等不到、没走到剧本的最后一步，各件的「走完了」见 [`_walk`]）换一个新的
    目录从头重来，最多 `stall.TRIES` 遍；都没走完的以非零退出（`SystemExit`），报出是哪一件、走到哪一步、怎么没走完。"""
    started = time.monotonic()
    os.makedirs(root, exist_ok=True)
    # 被测程序的临时目录指沙箱（不去 /tmp/litemiyu-<uid>/ 碰别人留下的门铃）：每一遍自己的。
    plain_home = fake_model.home
    tmp = [None]

    def home(where, *args, **kwargs):
        env = plain_home(where, *args, **kwargs)
        env.setdefault("TMPDIR", tmp[0])
        return env

    fake_model.home = home
    ro = name.startswith("ro-")
    cap = dict(RODATA_WALKS).get(name, 600.0)
    what = name[3:] if ro else name
    misses = []
    try:
        for attempt in range(1, stall.TRIES + 1):
            # 头一遍照原来的目录；重来的整个换一个新的（数据目录、工作目录、假服务器的证书都不沿用上一遍的）。
            here = root if attempt == 1 else os.path.join(root, f"again-{attempt}")
            tmp[0] = os.path.join(here, "tmp")
            os.makedirs(tmp[0], exist_ok=True)
            rec = Recorder(binary, os.path.join(here, "gdb"), "rodata" if ro else "calls", todo, map_file, cap)
            watch = None if ro else stall.Watch(rec)
            if watch:
                watch.start()
            note, failed = _walk(rec, here, name, what)
            if watch:
                watch.stop()
            if watch is not None and watch.stalled is not None:
                failed = f"在 gdb 里卡死（{stall.describe(watch.stalled)}）"
            if not failed and ro:
                failed = _rodata_failed(rec)
            if not failed:
                break
            misses.append(f"第 {attempt} 遍没走完（最后一个段落标记「{last_mark(rec.hits)}」）：{failed}")
            print(f"走法 {name} {misses[-1]}", file=sys.stderr, flush=True)
        else:
            raise SystemExit(f"走法 {name} 连着 {stall.TRIES} 遍没走完，最后一遍（最后一个段落标记「{last_mark(rec.hits)}」）：{failed}")
    finally:
        fake_model.home = plain_home
    seconds = round(time.monotonic() - started)
    if misses:
        note = (note + "；" if note else "") + f"没走完、换新目录重来过 {len(misses)} 遍（" + "；".join(m[:300] for m in misses) + "）"
    if ro:
        with open(os.path.join(rec.work, "rodata.json")) as f:
            got = json.load(f)
        note = (note + "；" if note else "") + (f"读到 {len(got['order'])} 个输入段、{got['bytes'] // 1024} kB，拦了 {got['traps']} 次，"
                                                 f"{got['seconds']} 秒（{got['why']}）")
        return {"names": got["order"], "rests": got["rest"], "note": note, "seconds": seconds}
    return {"hits": read_hits(rec.hits), "note": note, "seconds": seconds}


def _rodata_failed(rec):
    """录只读数据的一遍走完了没有：gdb 写出了结果，而且是驱动走完、告诉它以后等到程序闲下来才收的（`why` 是 `quiet`）；
    `exited`／`stopped` 是程序半路没了，`cap` 是没走完就到了封顶的时间，`outside` 是读到了只读数据以外。没走完的交回为什么。"""
    out = os.path.join(rec.work, "rodata.json")
    if not os.path.exists(out):
        return f"gdb 没写出结果；gdb 日志最后几行：{log_tail(os.path.join(rec.work, 'gdb.1.log'))}"
    with open(out) as f:
        why = json.load(f).get("why")
    if why != "quiet":
        return f"gdb 那一头不是等到闲下来收的（{why}）；gdb 日志最后几行：{log_tail(os.path.join(rec.work, 'gdb.1.log'))}"
    return None


def _walk(rec, root, name, what):
    """[`run`] 的一遍：照 `what` 走，交回 (long.py 记的说明, 没走完的原因，走完了的是 `None`)。各件「走完了」是（OR-1c）：

    - `typing`、`stream`：剧本一步不落地走到最后（写了 `end` 那个标记），在 gdb 里起的程序一直活到这边杀它；
    - `view`、`mixed`、`f-*`、`ro-features`（`bench/long.py`）：`long.run` 走完了全部步、没记「程序退了」（`crashed`），程序活到
      最后被杀；某一步卡住或者没画出来的（`failed_ops`），long.py 自己恢复、接着往下走，记在说明里，不算没走完；
    - `acp`：握手、开会话、三句的回答都等到了，关上标准输入以后程序自己退出、退出码 0；
    - `askcli`：两次都是退出码 0、标准输出上有回答；
    - `shellhook`：前台自己退出、退出码 0；后台三次都画出来了、自己退出、退出码 0，其中说话的两次（`asked`、`shell`）从控制线
      交回了退出码（`X`；打开又关上 `/model` 的那次不跑命令、不交）；
    - `ro-*`：上面同名的一件走完了，而且 gdb 那一头是等到程序闲下来才收的（[`_rodata_failed`]）。
    驱动等不到、出错的一律算没走完。"""
    note, failed = "", None
    try:
        if what == "everyday":
            walk_everyday(rec, root)
        elif what == "typing":
            walk_typing(rec, root)
        elif what == "stream":
            walk_stream(rec, root)
        elif what == "view":
            note = walk_long(rec, root, VIEW_OPS)
        elif what == "mixed":
            note = walk_long(rec, root, None, MIXED_TURNS)
        elif what == "features":
            note = walk_long(rec, root, RODATA_FEATURE_OPS)
        elif what.startswith("f-"):
            op = dict((walk, op) for walk, op, _what in FEATURES)[what]
            note = walk_long(rec, root, f"round,{op},round")
        elif what == "acp":
            walk_acp(rec, root)
        elif what == "settings":
            walk_settings(rec, root)
        elif what == "askcli":
            note = walk_askcli(rec, root)
        elif what == "shellhook":
            note = walk_shellhook(rec, root)
        else:
            raise SystemExit(f"不认识的走法：{name}")
    except (SystemExit, Exception) as error:  # noqa: BLE001  没走完：交给 run 重来
        failed = f"{type(error).__name__}：{error}"[:700]
    finally:
        for pid in list(rec.traced):
            _kill_left(rec, pid)
        rec.close()
    if rec.ended:
        failed = "；".join(filter(None, [failed, *rec.ended]))[:1400]
    return note, failed


def _kill_left(rec, pid):
    """走法半路出错时还开着的 gdb：杀掉（伪终端的主端已经不知道在哪，只关从端）。"""
    proc, slave, runtime, _log = rec.traced.pop(pid)
    for child in descendants(pid):
        try:
            os.kill(child, signal.SIGKILL)
        except ProcessLookupError:
            pass
    if proc.poll() is None:
        proc.kill()
    proc.wait()
    try:
        os.close(slave)
    except OSError:
        pass
    shutil.rmtree(runtime, ignore_errors=True)


def read_hits(path):
    """记录里的名字照先后，各带着当时的段落标记：[[段落, 名字]…]。"""
    out, label = [], ""
    if not os.path.exists(path):
        return out
    with open(path, errors="replace") as f:
        for line in f:
            fields = line.rstrip("\n").split("\t")
            if len(fields) < 3:
                continue
            name = fields[2]
            if name.startswith("@"):
                label = name[1:]
            elif not name.startswith("#"):
                out.append([label, name])
    return out


def tasks(rodata_too):
    """`order.py` 交给 `run_tasks` 的几件：录函数的 `walk:<名字>`，再加上（`rodata_too`）录只读数据的 `walk:ro-<名字>`。"""
    out = [f"walk:{name}" for name in WALKS]
    if rodata_too:
        # 只读数据的几件慢：排在最前面先起。
        out = [f"walk:{name}" for name, _cap in RODATA_WALKS] + out
    return out


def arrange(existing, results, table, sizes):
    """照几件走法录到的（`results` 是 {走法名: [`run`] 交回的}）在 `existing`（`order.py` 原来那份清单，原样在前）后面接上新的几层
    （开头「排法」）。`table` 是那一份程序的符号表 [(地址, 名字)]，`sizes` 是名字 → 字节。交回 (新清单, 新接的各段 [[段名, 名字…]…],
    说明)。"""
    where = {}
    for address, name in table:
        where.setdefault(name, address)
    have = set(existing)
    taken = {where[name] for name in existing if name in where}

    def fresh(names):
        out = []
        for name in dict.fromkeys(names):
            address = where.get(name)
            if name in have or (address is not None and address in taken):
                continue
            have.add(name)
            if address is not None:
                taken.add(address)
            out.append(name)
        return out

    def hits(walk, keep=None):
        got = results.get(walk) or {}
        return [name for label, name in got.get("hits", ()) if keep is None or keep(label)]

    parts = []
    for layer, sources in LAYERS:
        parts.append([layer, fresh(name for walk, keep in sources for name in hits(walk, keep))])
    # 各功能：前几层都没有的；两个以上功能碰到的进「共用」一簇，只一个功能碰到的归它。
    found = [(what, [n for n in dict.fromkeys(hits(walk)) if n not in have and where.get(n) not in taken])
             for walk, _op, what in FEATURES]
    count = {}
    for _what, names in found:
        for name in names:
            count[name] = count.get(name, 0) + 1
    parts.append(["几个功能共用的", fresh(name for _what, names in found for name in names if count[name] > 1)])
    for what, names in found:
        parts.append([what, fresh(name for name in names if count[name] == 1)])
    parts.append(["混合剧本另外碰到的", fresh(hits("mixed"))])
    for walk, what in LAST:
        parts.append([what, fresh(hits(walk))])
    parts.append([EVERYDAY[1], fresh(hits(EVERYDAY[0]))])
    order = list(existing) + [name for _part, names in parts for name in names]

    def kb(names):
        return sum(sizes.get(name, 0) for name in names) / 1024

    added = sum(len(names) for _part, names in parts)
    cold = sum(1 for _part, names in parts for name in names if name.endswith(".cold"))
    notes = [f"{part} {len(names)} 个、{kb(names):.0f} kB" for part, names in parts if names]
    note = (f"走法补录了 {added} 个名字（其中冷的部分 {cold} 个）、{kb([n for _p, ns in parts for n in ns]):.0f} kB，接在原来的 "
            f"{len(existing)} 个后面：" + "，".join(notes))
    return order, parts, note


def sizes_of(binary, nm="nm"):
    """名字 → 字节（`nm -S`，同名的取最大）。"""
    listing = subprocess.run([nm, "--defined-only", "-S", binary], check=True, capture_output=True, text=True).stdout
    out = {}
    for line in listing.splitlines():
        fields = line.split()
        if len(fields) == 4 and fields[2] in "tTwW":
            out[fields[3]] = max(out.get(fields[3], 0), int(fields[1], 16))
    return out


def summary(results):
    """各件走法的一行说明：录到几个名字、花了几秒、没走完的为什么。"""
    rows = []
    for name, got in results.items():
        if name.startswith("ro-"):
            rows.append(f"{name} {len(got.get('names', ()))} 个输入段 {got.get('seconds')} 秒" + (f"（{got['note']}）" if got.get("note") else ""))
        else:
            rows.append(f"{name} {len(got.get('hits', ()))} 个 {got.get('seconds')} 秒" + (f"（{got['note']}）" if got.get("note") else ""))
    return "；".join(rows)
