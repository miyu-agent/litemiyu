#!/usr/bin/env python3
"""伪终端场景（pty-drive.py）几个同时跑，每个单独一个进程、单独一个目录：
  tools/scenes.py <mi 的路径> [--jobs <同时几个，默认 4>] [--part <第几份>/<一共几份>] [--without <场景名,场景名>] [场景名…]
没有过的，等别的都跑完，一个一个再跑一次：限了时间的，机器忙时会来不及。写出有哪些是第二次才过的；第二次也没有过的算红，以非零退出。"""
import concurrent.futures, os, re, shutil, subprocess, sys, tempfile, time

DRIVE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty-drive.py")


def every():
    """那里列着的场景；缩进去的那几行（`SCENES += […]`）是只有 macOS 上有的。"""
    lists = re.findall(r"^( *)SCENES \+?= \[(.*?)\]", open(DRIVE, encoding="utf-8").read(), re.M | re.S)
    return [name for inside, names in lists if not inside or sys.platform == "darwin" for name in re.findall(r"\w+", names)]


def scene(exe, top, name):
    """交回 (怎样, 印出来的)：过了是 ok，跳过是 skip，别的都是 FAIL。"""
    # 名字短：路径长了放不进套接字的地址。
    at = tempfile.mkdtemp(dir=top)
    os.mkdir(at + "/home")
    env = {k: v for k, v in os.environ.items() if k in ("PATH", "USER", "TZ")} | {"HOME": at + "/home", "MI_AGENT_TEST_TMP": at, "LANG": "zh_CN.UTF-8", "TERM": "xterm-256color", "PYTHONDONTWRITEBYTECODE": "1"}
    try:
        done = subprocess.run([sys.executable, DRIVE, exe, name], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=600)
        said = done.stdout.decode("utf-8", "replace")
    except subprocess.TimeoutExpired as e:
        said = (e.stdout or b"").decode("utf-8", "replace") + "\n600 秒没有跑完"
    shutil.rmtree(at, ignore_errors=True)
    how = re.search(rf"(?m)^(ok|skip) +{name}\b", said)
    return how[1] if how else "FAIL", said


def main(exe, *args):
    jobs, part, without, names = 4, (1, 1), [], []
    args = iter(args)
    for a in args:
        if a == "--jobs": jobs = int(next(args))
        elif a == "--part": part = tuple(map(int, next(args).split("/")))
        elif a == "--without": without = next(args).split(",")
        else: names.append(a)
    known, start = every(), time.time()
    names = names or [n for n in known if n not in without][part[0] - 1::part[1]]
    if not names or set(names + without) - set(known) or not 1 <= part[0] <= part[1]:
        sys.exit(f"没有这些场景：{' '.join(set(names + without) - set(known)) or part}")
    exe, late, red, count = os.path.abspath(exe), [], [], {"ok": 0, "skip": 0}
    with tempfile.TemporaryDirectory(prefix="s.", dir=os.environ.get("MI_AGENT_TEST_TMP")) as top:
        with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
            for name, (how, said) in zip(names, pool.map(lambda n: scene(exe, top, n), names)):
                if how == "FAIL": late.append((name, said))
                else: count[how] += 1
                if how == "skip": print(re.search(rf"(?m)^skip {name}.*", said)[0], flush=True)
        for name, first in late:
            how, said = scene(exe, top, name)
            if how == "FAIL":
                red.append(name)
                print(f"FAIL {name}\n{said[-6000:]}", flush=True)
            else:
                count[how] += 1
                print(f"第二次才过：{name}", *re.findall(r"(?m)^FAIL .*: (.*)", first)[:1] or [first[-300:]], sep="\n  头一次：", flush=True)
    print(f"伪终端：{len(names)} 个场景，过 {count['ok']} 个，跳过 {count['skip']} 个，红 {len(red)} 个，{time.time() - start:.0f} 秒")
    sys.exit(bool(red))


if __name__ == "__main__":
    if len(sys.argv) < 2: sys.exit(__doc__)
    main(*sys.argv[1:])
