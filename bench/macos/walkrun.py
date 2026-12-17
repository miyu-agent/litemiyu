#!/usr/bin/env python3
"""带页探针走一件「走法」（2026-12-01 帮手一百三十一）：Linux 的排函数在 gdb 里录的那几类走法（`tools/walks.py`：打字和编辑、
真模型节奏的出字、翻页和会话、各功能各一段、混合剧本、ACP、`ask`、shell 集成），在 Mac 上照页探针（`pagetrace.c`）的办法录。
驱动和 Linux 是同一套（`walks.py` 里的 `walk_*`、`bench/pace.py`、`editing.py`、`long.py --ops`、`shellhook.py`），只把录的那一头
换掉（[`Probe`]）：

- 起程序的那一处（`pty_run.spawn`）照旧起，环境里多给探针（`DYLD_INSERT_LIBRARIES`、`LM_PAGES_OUT=<目录>/`，各进程各写一份）；
  `pty_run.kill` 杀以前先发 `SIGUSR1` 让探针写出来；
- 不经伪终端起的（`acp`、`ask`、shell 集成）照 Linux 的样子经启动脚本起（[`Probe.launcher`]）：Mac 上不用 gdb 接，启动脚本是一个
  Python 小脚本，设上探针的环境变量再 `exec` 成程序（经 `/bin/sh` 起的时候系统会去掉 `DYLD_*`，所以写死在脚本里）；正常退出时
  探针自己写出来；
- 段落标记（`rec.mark`）记下时刻，探针每一次也记时刻，读的时候照时刻分段（Linux 上照 gdb 停下的先后）。

另有一件 `real`（`realuse.py` 的拟真剧本，`--turns` 轮，默认 80）：Linux 上第 3b 步在 gdb 里照它补录，排在走法前面；Mac 上原来
`tracerun.py` 的六段没有它。

用法：walkrun.py <带符号的程序> <探针 dylib> <走法> <排序清单> <输出>（输出同 `tracerun.py`，多一格段落：`走法:标记`）
走法：`real`，`walks.WALKS` 里的那些（`typing`、`stream`、`view`、`f-<操作>`、`mixed`、`acp`、`askcli`、`shellhook`）。
环境变量：`LM_PAGES_REARM_MS`（同 `tracerun.py`）、`LM_WALK_MIXED_TURNS`（混合剧本几轮，默认同 Linux 的 `walks.MIXED_TURNS`）、
`LM_WALK_REAL_TURNS`（`real` 几轮，默认 80）。

Mac 上和 Linux 不一样的地方：贴图（`f-pasteimg`；2026-12-14 CT-3d 以前还有提问里贴图的 `f-askimg`）Mac 上程序问的是 `osascript`，`long.py` 的假剪贴板只交 `wl-paste`
的图，所以 Mac 上走的是「剪贴板里没有图」那一路；别的照 Linux。
"""
import bisect
import os
import shutil
import signal
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import macbench  # noqa: E402  先导入：补 Mac 上的那几处
import macport  # noqa: E402,F401
import fake_model  # noqa: E402
import pages  # noqa: E402
import pty_run  # noqa: E402

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(HERE)), "tools"))
import walks  # noqa: E402

LAB = macbench.LAB

LAUNCH = """#!{python} -I
import os, sys
os.environ.update({probe!r})
os.execv({binary!r}, [{binary!r}] + sys.argv[1:])
"""


class Probe:
    """`walks.Recorder` 在 Mac 上的替身：同样的 `binary`、`mark`、`launcher`，把 `pty_run.spawn`、`pty_run.kill` 换成带探针的。"""

    def __init__(self, binary, probe, work):
        self.binary, self.work = os.path.realpath(binary), work
        self.out = os.path.join(work, "pages") + "/"
        os.makedirs(self.out, exist_ok=True)
        self.env = {"DYLD_INSERT_LIBRARIES": probe, "LM_PAGES_OUT": self.out}
        if os.environ.get("LM_PAGES_REARM_MS"):
            self.env["LM_PAGES_REARM_MS"] = os.environ["LM_PAGES_REARM_MS"]
        self.marks = []
        self.launchers = set()
        self.probed = set()
        self.plain_spawn, self.plain_kill = pty_run.spawn, pty_run.kill
        pty_run.spawn, pty_run.kill = self.spawn, self.kill

    def mark(self, label):
        self.marks.append((time.time(), label))

    def launcher(self, path):
        with open(path, "w") as f:
            f.write(LAUNCH.format(python=sys.executable, probe=self.env, binary=self.binary))
        os.chmod(path, 0o755)
        self.launchers.add(os.path.realpath(path))
        return path

    def spawn(self, argv, env=None, host=(), cwd=None, fds=None):
        real = os.path.realpath(argv[0])
        if real == self.binary:
            env = {**(env or {}), **self.env}
        pid, fd = self.plain_spawn(argv, env, host, cwd, fds)
        if real == self.binary or real in self.launchers:
            self.probed.add(pid)
        return pid, fd

    def kill(self, pid, fd):
        if pid in self.probed:
            self.probed.discard(pid)
            dump = os.path.join(self.out, f"{pid}.bin")
            try:
                os.kill(pid, signal.SIGUSR1)
            except ProcessLookupError:
                pass
            end, size = time.monotonic() + 5, -1
            while time.monotonic() < end and macport.running(pid):
                try:
                    pty_run.pump(fd, 0.2)
                except OSError:
                    time.sleep(0.2)
                now = os.path.getsize(dump) if os.path.exists(dump) else -1
                if now >= 0 and now == size:
                    break
                size = now
        return self.plain_kill(pid, fd)

    def close(self):
        pty_run.spawn, pty_run.kill = self.plain_spawn, self.plain_kill

    def label(self, at):
        """时刻 `at` 在哪一段（最近的一个标记）。"""
        times = [t for t, _ in self.marks]
        k = bisect.bisect_right(times, at) - 1
        return self.marks[k][1] if k >= 0 else "start"


def walk_real(rec, root):
    turns = int(os.environ.get("LM_WALK_REAL_TURNS", "80"))
    rec.mark("start")
    r = macbench.real(rec.binary, turns)
    return f"拟真 {turns} 轮，请求 {r['requests']} 个"


def go(name, rec, root):
    if name == "real":
        return walk_real(rec, root)
    if name == "typing":
        return walks.walk_typing(rec, root)
    if name == "stream":
        return walks.walk_stream(rec, root)
    if name == "view":
        return walks.walk_long(rec, root, walks.VIEW_OPS)
    if name == "mixed":
        return walks.walk_long(rec, root, None, int(os.environ.get("LM_WALK_MIXED_TURNS", walks.MIXED_TURNS)))
    if name.startswith("f-"):
        op = dict((walk, op) for walk, op, _what in walks.FEATURES)[name]
        return walks.walk_long(rec, root, f"round,{op},round")
    if name == "acp":
        return walks.walk_acp(rec, root)
    if name == "askcli":
        return walks.walk_askcli(rec, root)
    if name == "shellhook":
        return walks.walk_shellhook(rec, root)
    raise SystemExit(f"不认识的走法：{name}")


def main():
    binary, probe, name, order_file, result = (os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), sys.argv[3],
                                               sys.argv[4], sys.argv[5])
    started = time.monotonic()
    root = tempfile.mkdtemp(prefix="w-", dir=os.path.join(LAB, "s"))
    tmp = os.path.join(root, "tmp")
    os.makedirs(tmp)
    # 被测程序的临时目录指沙箱（同 `walks.run`）。
    plain_home = fake_model.home

    def home(where, *args, **kwargs):
        env = plain_home(where, *args, **kwargs)
        env.setdefault("TMPDIR", tmp)
        return env

    fake_model.home = home
    rec = Probe(binary, probe, os.path.join(root, "rec"))
    note, failed = "", None
    try:
        note = go(name, rec, root) or ""
    except (SystemExit, Exception) as error:  # noqa: BLE001  走不完的照收录到的（同 `walks.run`）
        failed = f"{type(error).__name__}：{error}"[:400]
    finally:
        for pid in list(rec.probed):
            try:
                os.kill(pid, signal.SIGUSR1)
                time.sleep(1.0)
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        rec.close()
        fake_model.home = plain_home
    try:
        files = pages.records(rec.out)
        page, hits = pages.load(files)
    finally:
        shutil.rmtree(root, ignore_errors=True)
    syms = pages.Symbols(binary)
    listed = set(l.strip() for l in open(order_file))
    kinds, touched, rows = pages.classify(syms, page, hits, listed, lambda at: f"{name}:{rec.label(at)}")
    pages.write(result, rows)
    outside = len({r[2] for r in rows if "清单外" in r[1]})
    seconds = round(time.monotonic() - started)
    if failed:
        note = (note + "；" if note else "") + f"没走完（{failed}）"
    print(f"{name}：{len(files)} 个进程，碰过 {touched} 页 = {touched * page // 1024} K，记了 {len(hits)} 次，清单外的函数 {outside} 个，"
          f"{seconds} 秒" + (f"（{note}）" if note else ""))
    for k, v in kinds.most_common():
        print(f"  {v:4d} 页  {k}")


if __name__ == "__main__":
    main()
