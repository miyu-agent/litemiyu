#!/usr/bin/env python3
"""带页探针跑一遍，把碰过的页、是谁碰的对到符号上。2026-11-27 帮手四十八改：不连外网（原来的 real 连 example.com，换成本机的
HTTPS 假模型，几种用法各一段），工作目录照 `macbench.py`（`LM_MAC_LAB`），`bench/` 的脚本照仓库里的用。
2026-12-01 帮手一百三十一改：探针按目录写（程序自己起的子进程各写一份，合起来算）、读记录挪到 `pages.py`；今天加的几类走法在
`walkrun.py`。

用法：tracerun.py <带符号的程序> <探针 dylib> <段> <排序清单> <输出>
段：idle（缓存里有目录、HTTPS、闲着）、talk（说一句「你好」，信 SSL_CERT_FILE）、keychain（同 talk，不设 SSL_CERT_FILE：
读钥匙串、证书不受信任、报错；2026-12-07 起钥匙串在子进程里读（KC-1），子进程继承探针、各写一份，合起来算）、shell（模型跑一条命令再答）、bg（放一条命令到后台、等它回报）、sub（派一个子代理）
"""
import os, shutil, signal, sys, tempfile, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import macbench  # noqa: E402  先导入：补 Mac 上的那几处
import fake_model, pages, pty_run  # noqa: E402
LAB = macbench.LAB
binary, probe, mode, order_file, result = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2]), sys.argv[3], sys.argv[4], sys.argv[5]
root = tempfile.mkdtemp(prefix="o-", dir=os.path.join(LAB, "s")); out = os.path.join(root, "pages") + "/"
os.makedirs(out)
answer = fake_model.ANSWER[-1].encode()
SAY = {"talk": "你好", "keychain": "你好", "shell": fake_model.SHELL_CALL, "bg": fake_model.BACKGROUND, "sub": fake_model.SUBAGENT}
def go(measure):
    h = os.path.join(root, "h")
    shutil.rmtree(h, ignore_errors=True)
    env = macbench.catalog_env(h, trusted=mode != "keychain")
    if measure:
        env = dict(env, DYLD_INSERT_LIBRARIES=probe, LM_PAGES_OUT=out)
        if os.environ.get("LM_PAGES_REARM_MS"):
            env["LM_PAGES_REARM_MS"] = os.environ["LM_PAGES_REARM_MS"]
    pid, fd = pty_run.spawn([binary], env, cwd=root)
    try:
        seen = pty_run.pump(fd, 3.0)
        if "❯".encode() not in seen:
            print("没画出输入框", repr(seen[-200:]))
        if mode in SAY:
            served = fake_model.served()
            os.write(fd, SAY[mode].encode()); pty_run.pump(fd, 0.3); os.write(fd, b"\r")
            end = time.monotonic() + 60; got = b""
            want = {"keychain": lambda: "出错".encode() in got or "证书".encode() in got,
                    "bg": lambda: fake_model.served() >= served + 3,
                    "sub": lambda: fake_model.served() >= served + 5}.get(mode, lambda: got.count(answer) >= 1 and fake_model.served() > served)
            while not want() and time.monotonic() < end:
                got += pty_run.pump(fd, 0.1)
            if not want():
                print("没等到", mode, repr(got[-200:]))
        pty_run.pump(fd, 4.0)
        if measure:
            os.kill(pid, signal.SIGUSR1); pty_run.pump(fd, 0.5)
    finally:
        pty_run.kill(pid, fd)
try:
    go(True)
    page, hits = pages.load(pages.records(out))
finally:
    shutil.rmtree(root, ignore_errors=True)
syms = pages.Symbols(binary)
listed = set(l.strip() for l in open(order_file))
# 每一页照第一次碰到的那一下分类（同不重新设防时），记下的 (页, 函数) 去重以后都写出来（设了 LM_PAGES_REARM_MS 时一页会有几个）。
kinds, touched, rows = pages.classify(syms, page, hits, listed, lambda t: mode)
pages.write(result, rows)
print(f"{mode}：碰过 {touched} 页 = {touched * page // 1024} K（一页 {page // 1024} K），记了 {len(hits)} 次")
for k, v in kinds.most_common():
    print(f"  {v:4d} 页  {k}")
