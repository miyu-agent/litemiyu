#!/usr/bin/env python3
"""量按键到回显：往伪终端写一个字，紧读输出，直到这个字出现在输出字节里。空闲、模型出字、模型思考、命令不停输出、后台命令不停输出各 60 个键，
再量按 Esc 到出现提示（终端不答 kitty 协议的询问、答了但标记是 0 各一遍）。用法：timeout 280 python3 tools/key-latency.py <mi 的路径>，环境 MI_AGENT_TEST_TMP 同 pty-drive.py。"""
import importlib.util, json, os, select, statistics, sys, threading, time
spec = importlib.util.spec_from_file_location("pd", os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty-drive.py"))
pd = importlib.util.module_from_spec(spec); spec.loader.exec_module(pd)
pd.EXE = sys.argv[1]

def echo(t, ch, want=None, limit=2.0):
    want = (want or ch).encode()
    mark = len(t.raw)
    t0 = time.perf_counter()
    os.write(t.fd, ch.encode())
    while True:
        if want in t.raw[mark:]:
            return (time.perf_counter() - t0) * 1000
        if time.perf_counter() - t0 > limit:
            return None
        r, _, _ = select.select([t.fd], [], [], 0.0005)
        if r:
            d = os.read(t.fd, 65536)
            t.raw.extend(d); t.screen.feed(t.dec.decode(d))

def run(name, t, n=60, gap=0.07):
    got = []
    for i in range(n):
        ch = "键" if i % 3 == 0 else chr(ord("a") + i % 26)
        ms = echo(t, ch)
        got.append(ms)
        t.pump(gap)
    ok = sorted(x for x in got if x is not None)
    q = lambda p: ok[min(len(ok) - 1, int(len(ok) * p))]
    print(f"| {name} | {len(ok)}/{n} | {statistics.median(ok):.2f} | {q(0.95):.2f} | {ok[-1]:.2f} |", flush=True)

print("| 场景 | 回显到的 | 中位数 ms | p95 ms | 最大 ms |\n|---|---|---|---|---|")
# 1 空闲
t = pd.start("lat-idle", []); t.pump(0.3); run("空闲", t); t.kill()
# 2 模型出字：每 4 毫秒一小段
stream = []
for i in range(4000):
    stream += [pd.said(f"这是第 {i} 段回答的文字，`代码` 和 **粗体**。\n" if i % 5 == 0 else "接着说一些话，"), 0.004]
t = pd.start("lat-text", [pd.reply(*stream)]); t.type("说"); t.wait("这是第 5 段"); run("模型出字（每 4 ms 一段）", t); t.kill()
# 3 思考流式
stream = []
for i in range(4000):
    stream += [pd.thought(f"先想第 {i} 步，再看看别的情况。\n"), 0.004]
t = pd.start("lat-think", [pd.reply(*stream)]); t.type("想"); t.wait("先想第 3 步"); run("模型思考（每 4 ms 一段）", t); t.kill()
# 4 命令猛出字
args = json.dumps({"description": "猛出字", "command": "yes 一行输出一行输出一行输出"}, ensure_ascii=False)
t = pd.start("lat-yes", [pd.reply(pd.call(0, args, "c1", "shell"), finish="tool_calls")]); t.type("跑"); t.wait("猛出字"); t.pump(0.5); run("命令不停输出（yes）", t); t.kill()
# 5 后台命令不停输出：一条只收 100 MiB，全速的 yes 不到一秒就到了，这里每 10 毫秒放 160 kB
args = json.dumps({"description": "后台出字", "command": "yes 一行输出一行输出一行输出 | while head -c 160000; do sleep 0.01; done", "run_in_background": True}, ensure_ascii=False)
t = pd.start("lat-job", [pd.reply(pd.call(0, args, "c1", "shell"), finish="tool_calls"), pd.reply(pd.said("放到后台了"))]); t.type("跑"); t.wait("放到后台了"); run("后台命令不停输出（16 MB/s）", t); t.kill()
# 6 Esc 到提示；7 同样，但终端答了 kitty 协议的询问、标记是 0（认得这个询问，可「消除歧义」没开，Esc 仍是裸的 ESC）
for name, reply in [("按 Esc 到出现提示", b""), ("按 Esc（终端答 `CSI ? 0 u`）", b"\x1b[?0u")]:
    t = pd.start("lat-esc", [pd.reply(*stream)]); os.write(t.fd, reply); t.type("想"); t.wait("先想第 3 步")
    got = []
    for i in range(15):
        ms = echo(t, "\x1b", "再按一次"); got.append(ms); t.pump(2.0)
    ok = sorted(x for x in got if x is not None)
    print(f"| {name} | {len(ok)}/15 | {statistics.median(ok):.2f} | {ok[int(len(ok)*0.95)-1]:.2f} | {ok[-1]:.2f} |" if ok else f"| {name} | 0/15 | | | |")
    t.kill()
