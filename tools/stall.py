#!/usr/bin/env python3
"""排函数在 gdb 里录走法时认出卡死（OR-1，2026-12-05 帮手一百四十二）：`tools/walks.py` 的 [`Recorder`] 起的每个 gdb 旁边看一眼，
卡死了就当场收掉，交给 `walks.run` 重来；不让走法一步一步等 60 秒、拖到外面的时限。

**卡死是什么样子、为什么**（2026-12-05 在另一台测试机和本机各碰上过，本机重现过，OR-1）：gdb 的主线程在
事件循环里睡着，被录的程序只有一条线程在跑（多半在等别的线程放锁），其余的线程都停在 gdb 手里（`/proc` 里是 `t`），命中记录不再长。
起因是驱动 `bench/long.py` 的 suspend 一步：按 `Ctrl+Z` 以后给程序发 `SIGCONT`。gdb 停全部线程的办法是给每条线程发 `SIGSTOP`、
等它们一条条报停；内核收到 `SIGCONT` 时把各线程还没收走的停止信号一并清掉，正好在 gdb 停线程的当口发来的，那一条线程永远不会
报停，gdb 就一直等它，别的线程也不放（重现：4 件同时走混合剧本 40 轮各 20 遍，照常发卡 9 遍，不发 `SIGCONT` 卡 0 遍）。程序的
进程组在 gdb 底下本来就是孤儿，`SIGTSTP` 被内核丢掉，程序并不真停。治根的在 `walks.py`：驱动的 `SIGCONT` 改由 gdb 在线程都停在
手里的时候交给程序（[`walks.Recorder.cont`]、`INSIDE` 里的 `queue-signal`），同样的重现卡 0 遍；这里留着当保险。

**两个数怎么定的**：[`QUIET`] 45 秒——比走法等一步的 60 秒短，赶得在它一步步等下去以前；插完断点以后，正常走的程序要么有线程在
跑（等模型、等按键的线程是睡着，不是 `t`），要么在停下记新的命中；重现时用 20 秒的门槛认了几十次，每一次取下的样子都是卡死
（只有一条线程在跑、gdb 在事件循环里等），这里取它的两倍多，再留些余量。认错了的代价只是这一件重走一遍，不会少录。[`TRIES`] 3 遍——只靠看门时，4 件同时走的重压下一遍卡死的机会约三成五（23 遍里 8 遍），
3 遍都卡死约 4%；`SIGCONT` 改由 gdb 交以后没再碰上卡死，重来只是保险，每多一遍多走一整件走法（混合剧本几分钟）。

**认法**：断点插完以后（命中记录里有 `#ready` 那一行；插一万多个断点时程序停着、gdb 在忙，那一段不算），连着 [`QUIET`] 秒同时
满足：程序没停在 gdb 手里的线程不超过一条、命中记录里程序停下记的行没有多（驱动写的段落标记不算）、gdb 的主线程睡着。走法自己等一步最多 60 秒，这里比它短一截，
赶在它一步步等下去以前认出来。只看录函数的那几件（录只读数据的不写命中记录，用不上这个认法）。

**认出以后**：记下当时的样子（各线程的状态、gdb 日志的最后几行），先杀程序、再杀 gdb；走法的驱动跟着认出程序没了，很快结束。
`walks.run` 照 [`TRIES`] 重来这一件，都卡死的以非零退出，`order.py` 报出是哪一件。
"""

import os
import signal
import threading
import time

# 连着多少秒像卡死就算卡死。
QUIET = 45.0
# 一件走法最多走几遍（第一遍加重来的）。
TRIES = 3


def _read(path):
    try:
        with open(path, errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def states(pid):
    """进程 `pid` 每条线程的 (名字, 状态, wchan)。进程没了交回空的。"""
    out = []
    try:
        tids = sorted(os.listdir(f"/proc/{pid}/task"), key=int)
    except OSError:
        return out
    for tid in tids:
        base = f"/proc/{pid}/task/{tid}"
        stat = _read(f"{base}/stat")
        state = stat.rsplit(")", 1)[1].split()[0] if ")" in stat else "?"
        out.append((_read(f"{base}/comm").strip(), state, _read(f"{base}/wchan")))
    return out


def _children(pid):
    found = []
    try:
        for tid in os.listdir(f"/proc/{pid}/task"):
            found += [int(x) for x in _read(f"/proc/{pid}/task/{tid}/children").split()]
    except OSError:
        pass
    return found


def program_of(gdb_pid, binary):
    """gdb 底下跑着的那个程序（`binary`）的进程号，还没起来的交回 `None`。"""
    todo = _children(gdb_pid)
    while todo:
        pid = todo.pop()
        try:
            if os.path.realpath(f"/proc/{pid}/exe") == binary:
                return pid
        except OSError:
            continue
        todo += _children(pid)
    return None


class Watch(threading.Thread):
    """看着 `rec`（`walks.Recorder`，录函数的）起的 gdb。认出卡死的把当时的样子放在 `stalled`，收掉程序和 gdb。"""

    def __init__(self, rec, quiet=QUIET):
        super().__init__(daemon=True, name="stall-watch")
        self.rec, self.quiet = rec, quiet
        self.stalled = None
        self.done = threading.Event()

    def stop(self):
        self.done.set()

    def run(self):
        since, size, ready = None, -1, False
        while not self.done.wait(1.0):
            gdbs = list(self.rec.traced)
            if not gdbs:
                since = None
                continue
            gdb_pid = gdbs[0]
            prog = program_of(gdb_pid, self.rec.binary)
            if prog is None:
                since = None
                continue
            text = _read(self.rec.hits)
            ready = ready or "#ready" in text
            # 只数程序停下记的行：驱动每一步开头写的段落标记（进程号那一格是 0）不算，卡死以后驱动照样一步步往下走、照样写标记。
            now_size = sum(1 for line in text.splitlines() if line.count("\t") == 2 and line.split("\t")[1] != "0")
            threads = states(prog)
            moving = [t for t in threads if t[1] not in ("t", "T")]
            gdb_main = next((t for t in states(gdb_pid)[:1]), ("", "?", ""))
            quiet = ready and threads and len(moving) <= 1 and now_size == size and gdb_main[1] == "S"
            size = now_size
            if not quiet:
                since = None
                continue
            since = since or time.monotonic()
            if time.monotonic() - since < self.quiet:
                continue
            logs = sorted(f for f in os.listdir(self.rec.work) if f.startswith("gdb.") and f.endswith(".log"))
            tail = _read(os.path.join(self.rec.work, logs[-1]))[-800:] if logs else ""
            self.stalled = {"seconds": round(time.monotonic() - since), "threads": threads, "gdb": gdb_main,
                            "gdb_log_tail": tail}
            for victim in (prog, gdb_pid):
                try:
                    os.kill(victim, signal.SIGKILL)
                except OSError:
                    pass
            return


def describe(stalled):
    """一行说明卡死时的样子。"""
    threads = "、".join(f"{name} {state}" for name, state, _wchan in stalled["threads"])
    return f"{stalled['seconds']} 秒没有动静：程序的线程 {threads}；gdb 主线程 {stalled['gdb'][1]}（{stalled['gdb'][2]}）"
