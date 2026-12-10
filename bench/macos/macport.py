"""在 Mac 上用 `bench/` 里照 Linux 写的几份驱动（`long.py`、`realuse.py`、`shellhook.py`）时补的几处（2026-12-01 帮手一百三十一）。
导入它就补上，只改这个进程里的模块，不改那几份文件：Linux 上照旧。先导入 `macbench`（回环地址、伪终端的运行时目录、不套
`systemd-run`）。只用标准库。

Mac 上没有 `/proc`：
- 程序还在不在（`long.Driver.alive`、`shellhook.zombie`）：程序是这个进程直接起的子进程（不套 `systemd-run`），用 `waitid` 带
  `WNOWAIT` 看它退了没有，不收尸（收尸照旧是 `pty_run.kill` 的事）；
- `long.py` 每 10 轮记的那一行（`snapshot`）：RSS 读 `ps`，`pss_kb` 那一格放 `footprint` 的 `phys_footprint`（同 `macbench.py`），
  读不到的几样（匿名、描述符、子进程、写盘）记 0；每 2 毫秒读 `statm` 的那条线程（`Sampler`）不起；每一步前后的匿名内存
  （`anon`）记「没有」；卡住时抓现场（`capture`）只记为什么；
- `realuse.target_pid`：程序就是起的那个进程。

另外：设了 `LM_CATALOG_SEED=<程序>` 的，`fake_model` 备目录缓存时直接用它，不在每个进程里各跑一次 `cargo build --example catalog_seed`
（`iterate.py` 开头编一次、拷到 `ord/` 下面再交给各段：几段同时跑时各自的 `cargo` 重新挂一次 `target/debug/examples/` 里的那个文件，
2026-12-01 有一段起它时被系统杀掉了）。
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import macbench  # noqa: E402,F401  先补回环地址、伪终端那几处

import fake_model  # noqa: E402
import long  # noqa: E402
import realuse  # noqa: E402
import shellhook  # noqa: E402


def running(pid):
    """`pid`（这个进程的子进程）还没退出。"""
    if not pid:
        return False
    if hasattr(os, "waitid"):
        try:
            return os.waitid(os.P_PID, pid, os.WEXITED | os.WNOHANG | os.WNOWAIT) is None
        except ChildProcessError:
            return False
    state = macbench.run(["ps", "-o", "stat=", "-p", str(pid)]).strip()
    return bool(state) and not state.startswith("Z")


def snapshot(pid, data_root):
    m = macbench.look(pid)
    return {"rss_kb": m["rss_kb"], "pss_kb": m["foot_kb"], "anon_kb": 0, "swap_kb": 0, "hwm_kb": m["peak_kb"] or 0,
            "threads": m["threads"], "fds": 0, "children": 0, "zombies": 0, "kids": [], "data_kb": long.dir_kb(data_root),
            "cpu_ms": m["cpu_ms"], "write_bytes_kb": 0, "wchar_kb": 0}


def capture(self, why):
    info = {"why": why, "requests_started": self.policy.started, "requests_done": len(self.server.records)}
    self.captures.append(info)
    print(f"  !! 现场：{info}", file=sys.stderr, flush=True)
    return info


long.Driver.alive = lambda self: running(self.w.prog or self.w.pid)
long.Driver.capture = capture
long.snapshot = snapshot
long.Sampler.run = lambda self: None
long.anon = lambda pid: None
long.proc_children = lambda pid: []
realuse.target_pid = lambda root_pid, name: root_pid
shellhook.zombie = lambda pid: not running(pid)
if os.environ.get("LM_CATALOG_SEED"):
    fake_model._SEEDER[:] = [os.environ["LM_CATALOG_SEED"]]  # noqa: SLF001
