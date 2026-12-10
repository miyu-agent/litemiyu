#!/usr/bin/env python3
"""冷启动的缺页：排函数值不值（帮手三十二，2026-11-26；第 6 项）。

每个要量的程序拷一份到硬盘上的目录里（`--dir`，默认 `~/.cache/litemiyu-try/h32/cold/<名字>/litemiyu`，不放 tmpfs；程序名不改，
量尺照进程名认程序）。每一次：
1. 同步到盘（`fsync`）以后对这份副本做 `posix_fadvise(POSIX_FADV_DONTNEED)`，把它从页缓存里赶出去（不用 sudo；副本没有别的
   进程映射着），用 `fincore` 核对真的赶出去了（在内存里的页是 0，不是 0 的这一次不量）。
2. 在 160×45 的伪终端里起它（不套 systemd-run），等输入框（`❯`）画出来，敲一个字，等这个字显示出来：记从起进程到这一刻的毫秒，
   这一刻进程的主缺页（`/proc/<pid>/stat` 的 majflt）、小缺页，和副本有多少页在页缓存里（`fincore`）。
3. 说一句「你好」（连本机 HTTPS 假服务器，缓存里有模型目录），等回完、屏幕静下来，再记一遍主缺页和在内存里的页。
几份程序交替着量（甲、乙、丙、甲、乙、丙……），各 `--runs` 次。量时间要机器安静：拿 quiet.pid。

页缓存里的页（`fincore`）是这一次起来连同预读一起从盘上读进来的：排函数少读了多少，就看排过的和没排过的这一格差多少。
另记进程实际映进来的程序文件的页（smaps 里程序文件那几段的 RSS）。注意：本机的数据目录在 btrfs 上，btrfs 的预读窗口是 4 MB
（`/sys/class/bdi/btrfs-*/read_ahead_kb`），缺一次页就把周围 4 MB 一起读进来，几 MB 的程序起来时差不多整个读进页缓存。

用法：cold.py 名字=程序 [名字=程序 …] [--runs 5] [--json 文件]
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import quiet  # noqa: E402
import scene  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
KEY = "ㄓ".encode()


def resident(path):
    """(在页缓存里的页, 字节)。"""
    out = subprocess.run(["fincore", "-b", "-n", "-r", "-o", "PAGES,RES", path], check=True, capture_output=True, text=True).stdout.split()
    return int(out[0]), int(out[1])


def evict(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
    finally:
        os.close(fd)
    return resident(path)


def one(binary):
    with tempfile.TemporaryDirectory(prefix="h32-cold-", dir=ROOT) as place:
        work, files, big = scene.project(place)
        srv = scene.Server(place, scene.Talk(work, files, big))
        env = scene.sandbox(place, srv.url, srv.trusted)
        pages0, _ = evict(binary)
        if pages0:
            return {"evicted": False, "pages_before": pages0}
        t0 = time.monotonic()
        w = scene.Window(binary, env, work, host=False)
        try:
            pid = w.ready()
            t_box = time.monotonic() - t0
            os.write(w.fd, KEY)
            w.wait_for(KEY, 30)
            t_echo = time.monotonic() - t0
            minor, major = scene.faults(pid)
            pages, res = resident(binary)
            mapped = scene.memory(pid, binary)["parts_kb"]
            os.write(w.fd, b"\x7f")
            w.settle(0.3)
            w.say("你好")
            scene.wait_until(lambda: scene.tagged(srv, ("hello", 0)), 60, pump=[w])
            w.settle(1.0)
            minor2, major2 = scene.faults(pid)
            pages2, res2 = resident(binary)
            mapped2 = scene.memory(pid, binary)["parts_kb"]
            return {"evicted": True, "box_ms": t_box * 1000, "echo_ms": t_echo * 1000, "majflt": major, "minflt": minor,
                    "pages": pages, "resident_kb": res // 1024, "talked_majflt": major2, "talked_minflt": minor2,
                    "talked_pages": pages2, "talked_resident_kb": res2 // 1024,
                    # 进程实际映进来的程序文件的页（代码、只读和数据的 RSS）：排函数省的是这一格；盘上读进来多少看上面的页缓存。
                    "mapped_kb": mapped["code"] + mapped["rodata"], "talked_mapped_kb": mapped2["code"] + mapped2["rodata"]}
        finally:
            w.close()
            srv.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("programs", nargs="+", help="名字=程序")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--dir", default=os.path.expanduser("~/.cache/litemiyu-try/h32/cold"))
    parser.add_argument("--json")
    args = parser.parse_args()
    os.makedirs(ROOT, exist_ok=True)
    copies = []
    for item in args.programs:
        name, path = item.split("=", 1)
        d = os.path.join(args.dir, name)
        os.makedirs(d, exist_ok=True)
        copy = os.path.join(d, "litemiyu")
        shutil.copyfile(path, copy)
        os.chmod(copy, 0o755)
        copies.append((name, path, copy))
    out = {"programs": [{"name": n, "source": p, "bytes": os.path.getsize(c), "copy": c} for n, p, c in copies], "runs": []}
    for run in range(args.runs):
        for name, _path, copy in copies:
            for attempt in range(4):
                with quiet.Held() as held:
                    with quiet.Watch() as watch:
                        r = one(copy)
                if r.get("evicted") and not watch.spoiled:
                    break
            r.update(name=name, run=run, load_at_start=held.load, watch=watch.summary(), attempts=attempt + 1)
            out["runs"].append(r)
            print(f"  {name}：能打字 {r.get('echo_ms', 0):.1f} ms，主缺页 {r.get('majflt')}，页缓存 {r.get('pages')} 页；"
                  f"说一句以后 主缺页 {r.get('talked_majflt')}，{r.get('talked_pages')} 页；负载 {held.load}", file=sys.stderr, flush=True)
            if args.json:
                with open(args.json, "w") as f:
                    json.dump(out, f, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
