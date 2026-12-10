#!/usr/bin/env python3
"""在 Mac 上并排量新旧程序（同一台机器、同一个假模型、同样的口径；2026-11-27 帮手四十八写）。只用标准库，Mac 自带的
Python 3.9 也能跑。不连外网：假模型只听 127.0.0.1。

工作目录是环境变量 `LM_MAC_LAB`（不设是 `~/litemiyu-lab`）：沙箱在它的 `s/` 下，临时文件在 `tmp/` 下，伪终端的运行时目录在
`r/` 下（路径要短：Unix 套接字的路径最多 104 字节）。`bench/` 的几份脚本照仓库里的用（这个文件的上一层），不用拷。
那几份脚本照 Linux 写的，这里在导入以后补几处：
- 「不算本机的地址」：Linux 上假模型听 127.0.0.2，macOS 的回环上没有这个地址（只有 127.0.0.1）。这里让程序连 `0.0.0.0`
  （macOS 把连 0.0.0.0 送到本机回环；两版程序都不把它算本机地址，照网上的供应商走、查目录里的窗口和价格），假模型照旧只听
  127.0.0.1；证书里的地址照 fake_model 的写法多写一个 IP:0.0.0.0。
- 内存：`ps` 的 RSS，`footprint` 的 phys_footprint（活动监视器「内存」那一列）和 phys_footprint_peak（运行中最高）。
- CPU：`ps -o time`（百分之一秒）。
- 伪终端的运行时目录放在 lm2/r（Mac 上没有 /dev/shm）。不套 systemd-run。

用法：macbench.py <程序> <场景>...
场景：idle（旧版发布说明的量法：没有目录、供应商在本机、闲 4 秒）、cidle（缓存里有目录、HTTPS、信 SSL_CERT_FILE）、
talk（cidle 说一句「你好」）、keychain（同 talk，但不设 SSL_CERT_FILE：读钥匙串，证书不受信任，握手失败；2026-12-07 起钥匙串在子进程里读，量的是对话进程，KC-1）、
start（21 次到输入框，去掉第一次）、ten（十个 cidle 窗口）、real（拟真剧本 80 轮）、stream（流式 1000、4000 token 的 CPU）
"""
import http.server
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

LAB = os.environ.get("LM_MAC_LAB") or os.path.expanduser("~/litemiyu-lab")
TMP = os.path.join(LAB, "tmp")
for d in ("tmp", "s", "r"):
    os.makedirs(os.path.join(LAB, d), exist_ok=True)
os.environ["TMPDIR"] = TMP
tempfile.tempdir = TMP
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

_init = http.server.ThreadingHTTPServer.__init__


def _bind_loopback(self, address, *a, **k):
    host, port = address
    if host == "0.0.0.0":
        host = "127.0.0.1"
    _init(self, (host, port), *a, **k)


http.server.ThreadingHTTPServer.__init__ = _bind_loopback

import fake_model  # noqa: E402
import pty_run  # noqa: E402

fake_model.REMOTE = "0.0.0.0"
_home = fake_model.home


def _home_with_tmp(root, *a, **k):
    # 被测程序的 `TMPDIR` 也指沙箱（2026-12-01 帮手一百三十一）：`pty_run.environment` 不从这边带 `TMPDIR`，不设的话程序退到系统的
    # 临时目录（`/var/folders/…/T/`），不在工作目录里。
    env = _home(root, *a, **k)
    tmp = os.path.join(root, "tmp")
    os.makedirs(tmp, exist_ok=True)
    env.setdefault("TMPDIR", tmp)
    return env


fake_model.home = _home_with_tmp
pty_run.SHORT = os.path.join(LAB, "r")
os.makedirs(pty_run.SHORT, exist_ok=True)
_spawn = pty_run.spawn


def _spawn_here(argv, env=None, host=(), cwd=None, fds=None):
    return _spawn(argv, env, (), cwd, fds)


pty_run.spawn = _spawn_here
PROMPT = "❯".encode()


def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True).stdout


def kb(text, name):
    m = re.search(name + r":\s*([\d.]+)\s*(B|KB|MB|GB)", text)
    if not m:
        return None
    return round(float(m.group(1)) * {"B": 1 / 1024, "KB": 1, "MB": 1024, "GB": 1024 * 1024}[m.group(2)])


def cpu_ms(pid):
    t = run(["ps", "-o", "time=", "-p", str(pid)]).strip()
    if not t:
        return 0
    parts = t.split(":")
    sec = float(parts[-1]) + 60 * int(parts[-2]) + (3600 * int(parts[-3]) if len(parts) > 2 else 0)
    return int(round(sec * 1000))


def look(pid):
    rss = int(run(["ps", "-o", "rss=", "-p", str(pid)]).strip() or 0)
    foot = run(["footprint", str(pid)])
    threads = run(["ps", "-M", "-p", str(pid)]).count("\n") - 1
    return {"rss_kb": rss, "foot_kb": kb(foot, "phys_footprint"), "peak_kb": kb(foot, "phys_footprint_peak"),
            "cpu_ms": cpu_ms(pid), "threads": threads}


def show(name, m):
    print(f"{name}: RSS {m['rss_kb']} kB，footprint {m['foot_kb']} kB，最高 {m['peak_kb']} kB，CPU {m['cpu_ms']} ms，线程 {m['threads']}",
          flush=True)


def window(binary, env, cwd=None):
    pid, fd = pty_run.spawn([binary], env, cwd=cwd)
    out = pty_run.pump(fd, 2.0)
    if PROMPT not in out:
        pty_run.kill(pid, fd)
        raise SystemExit(f"没画出输入框：{out[-300:]!r}")
    return pid, fd


def say(fd, text, until, limit=60):
    os.write(fd, text.encode())
    pty_run.pump(fd, 0.3)
    os.write(fd, b"\r")
    got, end = b"", time.monotonic() + limit
    while not until(got):
        if time.monotonic() > end:
            print("  没等到", repr(got[-300:]))
            return got
        got += pty_run.pump(fd, 0.1)
    return got


def catalog_env(root, trusted=True):
    url, ca_bundle = fake_model.start_tls(os.path.join(root, "tls"), fake_model.REMOTE)
    return fake_model.home(root, url, ca_bundle if trusted else None, fake_model.generated())


def scene(binary, kind):
    root = tempfile.mkdtemp(prefix="m-", dir=os.path.join(LAB, "s"))
    answer = fake_model.ANSWER[-1].encode()
    try:
        if kind == "idle":
            pid, fd = window(binary, fake_model.home(root, "http://127.0.0.1:9/v1"))
            pty_run.pump(fd, 4.0)
            m = look(pid)
            pty_run.kill(pid, fd)
            return m
        if kind in ("cidle", "talk", "keychain"):
            env = catalog_env(root, trusted=kind != "keychain")
            pid, fd = window(binary, env)
            if kind == "talk":
                say(fd, "你好", lambda g: answer in g)
            elif kind == "keychain":
                say(fd, "你好", lambda g: "证书".encode() in g or "出错".encode() in g or b"rror" in g, limit=90)
            pty_run.pump(fd, 4.0)
            m = look(pid)
            pty_run.kill(pid, fd)
            return m
        if kind == "start":
            env = fake_model.home(root, "http://127.0.0.1:9/v1")
            times = []
            for _ in range(21):
                t = time.perf_counter()
                pid, fd = pty_run.spawn([binary], env)
                out = b""
                while PROMPT not in out and time.perf_counter() - t < 5:
                    out += pty_run.pump(fd, 0.002)
                times.append((time.perf_counter() - t) * 1000)
                pty_run.kill(pid, fd)
            times = sorted(times[1:])
            return {"median_ms": round(times[len(times) // 2], 1), "min_ms": round(times[0], 1), "max_ms": round(times[-1], 1)}
        if kind == "ten":
            env = catalog_env(root)
            procs = [pty_run.spawn([binary], env) for _ in range(10)]
            try:
                for _ in range(5):
                    for _, fd in procs:
                        pty_run.pump(fd, 0.4)
                ms = [look(pid) for pid, _ in procs]
                return {"rss_kb": sum(m["rss_kb"] for m in ms), "foot_kb": sum(m["foot_kb"] or 0 for m in ms)}
            finally:
                for pid, fd in procs:
                    pty_run.kill(pid, fd)
    finally:
        shutil.rmtree(root, ignore_errors=True)


def real(binary, turns):
    import realuse

    def memory(pid, _binary):
        m = look(pid)
        zero = {k: 0 for k in ("code", "rodata", "heap", "anon", "stack", "libs")}
        return {"hwm_kb": m["peak_kb"] or 0, "cpu_ms": m["cpu_ms"], "io_kb": {"rchar": 0, "wchar": 0, "read_bytes": 0, "write_bytes": 0},
                "rss_kb": m["rss_kb"], "pss_kb": m["foot_kb"] or 0, "lazyfree_kb": 0, "parts_kb": zero, "threads": m["threads"]}

    def target(root_pid, name):
        return root_pid

    realuse.memory, realuse.target_pid = memory, target

    class Args:
        pass

    a = Args()
    a.seed, a.turns, a.every, a.settle, a.token_scale = 1, turns, 10, 2.0, 1.0
    a.heaptrack = a.count = a.dump = a.maps = None
    place = tempfile.mkdtemp(prefix="r-", dir=os.path.join(LAB, "s"))
    try:
        rows = realuse.run(os.path.abspath(binary), a, place)
    finally:
        shutil.rmtree(place, ignore_errors=True)
    last = rows[-1]
    return {"rss_kb": last["rss_kb"], "foot_kb": last["pss_kb"], "peak_kb": max(r["hwm_kb"] for r in rows),
            "cpu_ms": last["cpu_ms"], "requests": last["requests"], "summaries": last["summaries"],
            "rows": [(r["turn"], r["rss_kb"], r["pss_kb"], r["hwm_kb"]) for r in rows]}


def stream(binary, n):
    import scene as sc
    import stream as st
    sc.cpu_ms = cpu_ms
    st.ROOT = os.path.join(LAB, "s")
    return st.front(os.path.abspath(binary), n, 50)


def main():
    binary = os.path.abspath(sys.argv[1])
    out = {}
    for kind in sys.argv[2:]:
        if kind == "real":
            r = real(binary, 80)
        elif kind.startswith("stream"):
            n = int(kind[6:] or 1000)
            r = stream(binary, n)
        else:
            r = scene(binary, kind)
        out[kind] = r
        print(kind, json.dumps(r, ensure_ascii=False), flush=True)
    return out


if __name__ == "__main__":
    main()
