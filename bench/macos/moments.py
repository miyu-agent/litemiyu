#!/usr/bin/env python3
"""在 Mac 上量几个「时刻」的占用（2026-12-01 帮手一百三十一）：对应 Linux 上补录走法以后量的那张表（2026-12-01
帮手一百一十九），驱动同 `tools/walks.py` 的那几件。量法同 `macbench.py`：`ps` 的 RSS、`footprint` 的 `phys_footprint`，
做完那一步闲 4 秒再量。不连外网，只连本机的假模型；剪贴板照 `pty_run.environment` 挡住。

用法：moments.py <程序> <时刻>...
时刻：`key`（起来闲 3 秒，敲一个键再删掉）、`type200`（打两百字上下并编辑，`bench/editing.py`）、`pace`（照真模型的节奏说一轮，
`bench/pace.py` 的〔S3〕）、`longans`（一段长回答，〔S6〕）、`features`（各功能挨个用一遍，`long.py --ops`，同 `walks.RODATA_FEATURE_OPS`）、
`mixed300`（混合剧本 300 轮，`long.py` 种子 1）。
"""
import json
import os
import shutil
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import macbench  # noqa: E402
import macport  # noqa: E402,F401
import long  # noqa: E402
import pace  # noqa: E402
import pty_run  # noqa: E402

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(HERE)), "tools"))
import editing  # noqa: E402
import walks  # noqa: E402

LAB = macbench.LAB


def window_moment(binary, kind, root):
    tmp = os.path.join(root, "tmp")
    os.makedirs(tmp)
    server, env, work = walks.sandbox(root)
    env.setdefault("TMPDIR", tmp)
    pid, fd = pty_run.spawn([binary], env, cwd=work)
    try:
        walks.wait_prompt(fd, 30)
        pty_run.pump(fd, 3.0)
        if kind == "key":
            os.write(fd, b"a")
            pty_run.pump(fd, 0.5)
            os.write(fd, b"\x7f")
        elif kind == "type200":
            editing.edit(fd, pty_run.pump)
        elif kind == "pace":
            pace.say(server, fd, pty_run.pump, "S3")
        elif kind == "longans":
            pace.say(server, fd, pty_run.pump, "S6")
        pty_run.pump(fd, 4.0)
        return macbench.look(pid)
    finally:
        pty_run.kill(pid, fd)
        server.close()


def long_moment(binary, kind, root):
    class Args:
        pass

    a = Args()
    a.turns, a.every, a.settle, a.seed, a.until, a.skip = 300, 10, 2.0, 1, None, ""
    a.ops = walks.RODATA_FEATURE_OPS if kind == "features" else None
    a.strace, a.json, a.keep, a.dump, a.root = 0, None, False, None, root
    place = tempfile.mkdtemp(prefix="long-", dir=root)
    result = long.run(binary, a, place)
    last = result["rows"][-1] if result["rows"] else {}
    return {"rss_kb": last.get("rss_kb"), "foot_kb": last.get("pss_kb"), "peak_kb": max((r.get("hwm_kb") or 0 for r in result["rows"]), default=0),
            "cpu_ms": last.get("cpu_ms"), "findings": len(result.get("findings") or []), "crashed": result.get("crashed"),
            "failed_ops": result.get("failed_ops"), "requests": result.get("requests")}


def main():
    binary = os.path.abspath(sys.argv[1])
    for kind in sys.argv[2:]:
        root = tempfile.mkdtemp(prefix="t-", dir=os.path.join(LAB, "s"))
        try:
            if kind in ("key", "type200", "pace", "longans"):
                r = window_moment(binary, kind, root)
            elif kind in ("features", "mixed300"):
                r = long_moment(binary, kind, root)
            else:
                raise SystemExit(f"不认识的时刻：{kind}")
        finally:
            shutil.rmtree(root, ignore_errors=True)
        print(kind, json.dumps(r, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
