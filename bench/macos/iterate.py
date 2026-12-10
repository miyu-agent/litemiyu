#!/usr/bin/env python3
"""一轮轮补 macOS 的排函数清单（2026-12-01 帮手一百三十一，原来的 `iterate.sh` 改写成这一份，`iterate.sh` 现在只是调它）。

每一轮：照这一轮的清单重链带符号的那一份（同 `cargo xtask dist` 在 macOS 上的编法：标准库跟着重编、源码路径去掉本机前缀、带符号），
带页探针跑几段，把碰到的清单外的函数接进清单，再下一轮，直到清单外的只剩两三个（或者到了 `--rounds`）。

**几段。** 原来的六段（`tracerun.py` 的 `idle`、`talk`、`keychain`、`shell`、`bg`、`sub`）加拟真剧本（`walkrun.py` 的 `real`）叫
「本体」；今天给 Linux 加的走法（`walkrun.py`，同 `tools/walks.py` 的 `WALKS`）叫「走法」。几段同时跑 `--jobs` 件。

**排法**（同 Linux 的 `walks.arrange`）：起点清单（`--start`，一般是仓库里的 `macos-order.txt` 换成符号）原样在前；本体几段碰到的
清单外的接在它后面（每一轮新碰到的照页的先后接在最后）；再后面是走法的几层：打字和编辑、真模型节奏的出字、翻和会话、几个功能
共用的、各功能各一簇、混合剧本另外碰到的、ACP、`ask`、shell 集成（`walks.arrange`，每一轮照到这一轮为止走法碰到过的全部重排，
同一个名字归最早碰到它的那一层）。

工作目录是 `$LM_MAC_LAB`（不设是 `~/litemiyu-lab`），录的东西在它的 `ord/` 下：`order-r<N>.txt`（第 N 轮的清单，符号）、
`r<N>/trace-<段>.txt`、`r<N>/<段>.out`、`state.json`（各段碰到的）、`iterate.log`（每一轮一行）、`order-final.txt`。源码是这个脚本
所在的仓库。先编好页探针 `$LM_MAC_LAB/ord/pagetrace.dylib`、照 `cargo xtask dist` 打过一次（依赖、标准库编好在 `target/plain/`）。

用法：iterate.py [--from-names bench/macos-order.txt | --start 起点清单（符号）] [--rounds 12] [--jobs 6] [--only 段,段]（只跑这几段）
                  [--resume N]（从第 N 轮接着跑）
`--from-names` 拿一份名字的清单当起点：先用空清单重链一份带符号的，照它的符号表换成符号（`macos_order.py write`），写成 `ord/start.txt`。
"""
import argparse
import concurrent.futures
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.join(SRC, "tools"))
sys.path.insert(0, os.path.dirname(HERE))
import walks  # noqa: E402

LAB = os.environ.get("LM_MAC_LAB") or os.path.expanduser("~/litemiyu-lab")
O = os.path.join(LAB, "ord")
TARGET = os.path.join(SRC, "target", "plain")
TRIPLE = "aarch64-apple-darwin"
P = os.path.join(TARGET, TRIPLE, "release", "litemiyu")
OLD = ("idle", "talk", "keychain", "shell", "bg", "sub")
CORE = (*OLD, "real")
# 长的先起。
WALKS = ("mixed", "real", "stream", "shellhook", "view", "typing", *(n for n, _op, _w in walks.FEATURES), "acp", "askcli")


def log(line):
    with open(os.path.join(O, "iterate.log"), "a") as f:
        f.write(line + "\n")
    print(line, flush=True)


def build_env():
    env = dict(os.environ, CARGO_TARGET_DIR=TARGET, CARGO_PROFILE_RELEASE_STRIP="false",
               CARGO_UNSTABLE_BUILD_STD="std,panic_abort", CARGO_UNSTABLE_BUILD_STD_FEATURES="optimize_for_size")
    registry = os.path.join(env.get("CARGO_HOME") or os.path.expanduser("~/.cargo"), "registry", "src")
    flags = [f"--remap-path-prefix={os.path.join(registry, d)}/=" for d in sorted(os.listdir(registry))] if os.path.isdir(registry) else []
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=SRC, capture_output=True, text=True, check=True).stdout.strip()
    flags.append(f"--remap-path-prefix={sysroot}/lib/rustlib/src/rust/=")
    env["RUSTFLAGS"] = " ".join(flags)
    return env


def relink(n):
    """照 `order-r<n>.txt` 重链带符号的那一份，放到 `P`（同 `xtask/src/dist/macos.rs`：文件名带内容的哈希，cargo 才重链；新链的那一份
    在 `release/build/lm2/<哈希>/out/` 下面，照时刻找出来）。"""
    order = os.path.join(O, f"order-r{n}.txt")
    h = hashlib.sha256(open(order, "rb").read()).hexdigest()[:16]
    link = os.path.join(O, f"link-{h}.txt")
    shutil.copyfile(order, link)
    started = time.time()
    with open(os.path.join(O, "build-iter.log"), "a") as out:
        done = subprocess.run(["nice", "cargo", "rustc", "--release", "--locked", "--offline", "--quiet", "--target", TRIPLE, "-p", "lm2",
                               "--bin", "litemiyu", "--", "-C", f"link-arg=-Wl,-order_file,{link}"], cwd=SRC, env=build_env(),
                              stdout=out, stderr=out)
        if done.returncode:
            raise SystemExit(f"第 {n} 轮重链失败")
        units = os.path.join(TARGET, TRIPLE, "release", "build", "lm2")
        fresh = [os.path.join(units, u, "out", "litemiyu") for u in os.listdir(units)]
        fresh = [p for p in fresh if os.path.exists(p) and os.path.getmtime(p) >= started - 1]
        if fresh:
            shutil.copyfile(max(fresh, key=os.path.getmtime), P)
            os.chmod(P, 0o755)
        if os.path.getsize(order):
            check = subprocess.run([sys.executable, "-I", os.path.join(os.path.dirname(HERE), "macos_order.py"), "check", P, link],
                                   stdout=out, stderr=out)
            if check.returncode:
                log(f"第 {n} 轮：重链以后清单没排上")


def seed_once():
    """`catalog_seed` 编一次、拷到 `ord/` 下面，交给各段（`LM_CATALOG_SEED`，`macport.py`）。"""
    out = subprocess.run(["cargo", "build", "-q", "--example", "catalog_seed", "-p", "lm2-core", "--message-format=json"], cwd=SRC,
                         check=True, stdout=subprocess.PIPE).stdout.decode()
    exe = [json.loads(l).get("executable") for l in out.splitlines() if '"catalog_seed"' in l]
    exe = [e for e in exe if e]
    if exe:
        shutil.copyfile(exe[-1], os.path.join(O, "catalog_seed"))
        os.chmod(os.path.join(O, "catalog_seed"), 0o755)
        os.environ["LM_CATALOG_SEED"] = os.path.join(O, "catalog_seed")


def run_one(n, seg):
    where = os.path.join(O, f"r{n}")
    script = "tracerun.py" if seg in OLD else "walkrun.py"
    trace, report = os.path.join(where, f"trace-{seg}.txt"), os.path.join(where, f"{seg}.out")
    started = time.monotonic()
    with open(report, "w") as out:
        subprocess.run([sys.executable, "-I", os.path.join(HERE, script), P, os.path.join(O, "pagetrace.dylib"), seg,
                        os.path.join(O, f"order-r{n}.txt"), trace], stdout=out, stderr=subprocess.STDOUT,
                       env=dict(os.environ, LANG="zh_CN.UTF-8"), timeout=3600)
    return seg, round(time.monotonic() - started)


def outside(trace):
    """`trace` 里清单外的函数：[(段落标记, 名字)]，照页的先后。"""
    out = []
    if not os.path.exists(trace):
        return out
    for line in open(trace, errors="replace"):
        f = line.rstrip("\n").split("\t")
        if len(f) >= 3 and "清单外" in f[1] and f[2] != "?":
            label = f[4].split(":", 1)[1] if len(f) >= 5 and ":" in f[4] else ""
            out.append((label, f[2]))
    return out


def table():
    """带符号的那一份的 [(地址, 名字)] 和 名字 → 字节（照 `nm -n` 相邻的地址算）。"""
    rows = []
    for line in subprocess.run(["nm", "-n", P], capture_output=True, text=True).stdout.splitlines():
        f = line.split()
        if len(f) == 3 and f[1] in "tTsS":
            rows.append((int(f[0], 16), f[2]))
    sizes = {}
    for i, (a, name) in enumerate(rows):
        if i + 1 < len(rows):
            sizes[name] = max(sizes.get(name, 0), rows[i + 1][0] - a)
    return rows, sizes


def arrange(state):
    """照 `state` 排出清单（开头「排法」）：交回 (清单, 说明)。"""
    core = list(dict.fromkeys(state["start"] + state["core"]))
    results = {w: {"hits": hits} for w, hits in state["walks"].items()}
    rows, sizes = table()
    order, _parts, note = walks.arrange(core, results, rows, sizes)
    return order, f"本体 {len(core)} 个（起点 {len(state['start'])} 个）；{note}"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--start", help="起点清单（符号，一行一个）；不给的是空的")
    p.add_argument("--from-names", help="起点清单（名字，`macos-order.txt` 的写法），换成符号再用")
    p.add_argument("--rounds", type=int, default=12)
    p.add_argument("--jobs", type=int, default=6)
    p.add_argument("--only", help="只跑这几段，逗号分开")
    p.add_argument("--resume", type=int, help="从第几轮接着跑（state.json、order-r<N>.txt 已经有了）")
    a = p.parse_args()
    segs = a.only.split(",") if a.only else list(dict.fromkeys((*WALKS, *OLD)))
    state_file = os.path.join(O, "state.json")
    if a.resume is not None:
        n = a.resume
        state = json.load(open(state_file))
    else:
        n = 0
        if a.from_names:
            open(os.path.join(O, "order-r0.txt"), "w").close()
            relink(0)
            a.start = os.path.join(O, "start.txt")
            subprocess.run([sys.executable, "-I", os.path.join(os.path.dirname(HERE), "macos_order.py"), "write", P, a.from_names, a.start],
                           check=True)
        start = [l.strip() for l in open(a.start)] if a.start else []
        state = {"start": [s for s in start if s], "core": [], "walks": {}, "rounds": []}
        with open(os.path.join(O, "order-r0.txt"), "w") as f:
            f.write("".join(s + "\n" for s in state["start"]))
        log(f"开始：起点 {len(state['start'])} 个，段 {' '.join(segs)}，同时 {a.jobs} 件，"
            f"LM_PAGES_REARM_MS={os.environ.get('LM_PAGES_REARM_MS', '')}")
    seed_once()
    relink(n)
    while True:
        os.makedirs(os.path.join(O, f"r{n}"), exist_ok=True)
        t0 = time.monotonic()
        took = {}
        with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
            for seg, secs in pool.map(lambda s: run_one(n, s), [s for s in WALKS + OLD if s in segs] + [s for s in segs if s not in WALKS + OLD]):
                took[seg] = secs
        listed = set(l.strip() for l in open(os.path.join(O, f"order-r{n}.txt")))
        fresh, per = set(), {}
        for seg in segs:
            got = [(label, name) for label, name in outside(os.path.join(O, f"r{n}", f"trace-{seg}.txt")) if name not in listed]
            per[seg] = len({name for _l, name in got})
            fresh |= {name for _l, name in got}
            if seg in CORE:
                have = set(state["core"])
                state["core"] += [name for _l, name in got if name not in have and not have.add(name)]
            else:
                state["walks"].setdefault(seg, []).extend([[label, name] for label, name in got])
        firsts = {}
        for seg in segs:
            # 驱动的进度行（`long.py` 每 10 轮一行）不算：取「<段>：」开头的那一行（`tracerun.py`、`walkrun.py` 的总结）。
            lines = [l.strip() for l in open(os.path.join(O, f"r{n}", f"{seg}.out"), errors="replace")]
            firsts[seg] = next((l for l in lines if l.startswith(seg + "：")), lines[-1] if lines else "没有输出")
        state["rounds"].append({"round": n, "outside": len(fresh), "per": per, "seconds": took})
        log(f"第 {n} 轮（清单 {len(listed)} 个，{round(time.monotonic() - t0)} 秒）：清单外的函数 {len(fresh)} 个；各段 "
            + "，".join(f"{s} {per[s]}" for s in segs if per[s]))
        for seg in segs:
            if not firsts[seg].startswith(seg + "："):
                log(f"  {seg}：{firsts[seg][:300]}")
            elif "没走完" in firsts[seg] or "没等到" in firsts[seg] or ("毛病" in firsts[seg] and "记了 0 条毛病" not in firsts[seg]):
                log(f"  {firsts[seg][:400]}")
        with open(state_file, "w") as f:
            json.dump(state, f, ensure_ascii=False)
        order, note = arrange(state)
        log("  " + note)
        if len(fresh) < 4 or n + 1 >= a.rounds:
            break
        n += 1
        with open(os.path.join(O, f"order-r{n}.txt"), "w") as f:
            f.write("".join(s + "\n" for s in order))
        relink(n)
    order, _note = arrange(state)
    with open(os.path.join(O, "order-final.txt"), "w") as f:
        f.write("".join(s + "\n" for s in order))
    log(f"完（第 {n} 轮），最后的清单 {len(order)} 个")


if __name__ == "__main__":
    main()
