#!/usr/bin/env python3
"""平常的会话用到了哪些函数。用法：MI_AGENT_TEST_TMP=<目录> python3 tools/cold.py …（只认 x86_64）：
  cold.py <mi>              跑一次平常的会话，印出少用的那一段（`#[cold]`、tools/cold.ld）里被调到的函数，和头一帧以后还走到的启动函数（`#[boot]`）
  cold.py <mi> crash <记录> 崩溃记录（状态目录的 crash.log）里的地址换成函数的名字；要是崩溃的那一个程序
  cold.py <mi> list [遍数]  三种平常的会话各跑几遍（默认 3）：该去掉 `#[cold]`、`#[boot]` 的，可以加的，cold.ld 里标准库的两份名单
  cold.py <mi> order        少用的功能（USES）各用一次：cold.ld 里「一起用到的」那一份名单
<mi> 旁边要有 mi.map，tools/build-min.sh 编的时候留下的。给每个函数的开头放一个断点，碰到一次就拿掉。"""
import ctypes, importlib.util, json, os, re, signal, subprocess, sys, threading, time

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("drive", os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty-drive.py"))
drive = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drive)

exe, listing, order = os.path.abspath(sys.argv[1]), sys.argv[2:3] == ["list"], sys.argv[2:3] == ["order"]
# 程序每次请求发完、闲下来都放掉少用的那一段，再载入的是文件里的，放在那里的断点就没有了，以后走到的数不出来。跑的时候不让它放。
drive.EXE = exe
deny = drive.never_released()
drive.never_released = lambda: deny
UNMARKED = re.compile(r"_RN[CS]|_RINvNt\w+?_4core3ptr9drop_glue")  # 自己写的，可是没法标：闭包、析构
OWN = re.compile(r"_(6yujian|3app)\d|^boot\.")     # 名字里 crate 后面还接着路径的，是自己写的；标准库的泛型只在末尾带一个 yujian、app
# 假会话走不到、真用起来却常走的，不收：问域名服务器（连它用到的 recvmsg、读 resolv.conf）、有夏令时的时区、几条线程碰巧撞在一起、
# 一块内存长得很大。
KEEP = re.compile(r"res_|resolv|dns|dn_|msg|shgetc|_secs|rule|wait|wake|lock|sem_|contended|mremap")
HASH = re.compile(r"Cs[0-9A-Za-z]+_")
# cold.ld 里写的样子：散列写成 `*`；标准库的泛型，末尾是给哪个包生成的（yujian、app），两个都认。
wild = lambda name: re.sub(r"Cs\*_(6yujian|3app)$", "Cs*_[63][ya]*", HASH.sub("Cs*_", name))
# 少用的功能各怎么用：说过一句话以后依次按这些。常用的在前。加一个命令、一个列表，就在这里加一行。
ENTER, ESC = "\r", "\x1b"
USES = [["甲\x1b[13;2u乙", "\x1b[A", "\x1b[B"], ["!", "echo 好😀", ENTER], ["/model", ENTER, "j", ESC], ["/config", ENTER, ESC, ESC, ESC], ["/sessions", ENTER, "j", ESC], ["/new", ENTER, "/sessions", ENTER, ENTER, "\x1b[5~"],
        ["/", "m", ESC], ["/help", ENTER, ESC], ["/effort", ENTER, "j", ESC], ["/status", ENTER, ESC], ["/preset", ENTER, "j", ESC], ["\x12", "j", ESC], ["/jump", ENTER, "j", ESC], ["/undo", ENTER],
        ["/undo", ENTER, "\x03", "/redo", ENTER], ["/compact", ENTER], ["/copy", ENTER], ["/icons", ENTER, "j", ENTER], ["/model", ENTER, "j", ENTER],
        ["/effort", ENTER, "j", ENTER], ["/preset", ENTER, "j", "\x13", ENTER], ["/sessions", ENTER, " ", "\x04", ESC, ESC],
        ["/loop 1h 看看", ENTER, "/loop off", ENTER], ["/rename 名字", ENTER, "/sessions 名字", ENTER, "/rename -", ENTER], ["/export", ENTER], ["/delete", ENTER]]


def functions(whole=False):
    """链接的清单 → {地址: (名字, 字节, 在哪一段：""、"cold"、"boot"，少用的那一段里鼠标的是 "mouse")}。标了 `#[boot]` 的名字是 `boot.` 加函数名。只有 TLS 用得到的那一段不看：
    它不照标记分（tools/apart.py）；`whole` 是连它也要。"""
    text = open(exe + ".map").read().split("Linker script and memory map", 1)[1]
    parts = [(k, int(a, 16), int(z, 16)) for k, a, z in re.findall(r"^\.(text_cold|text_boot|tls_text)\s+0x(\w+)\s+0x(\w+)", text, re.M)]
    # 鼠标的在少用的那一段最前面，用到才载入，不算标错。
    cold = next(at for k, at, _ in parts if k == "text_cold")
    parts.insert(0, ("text_mouse", cold, int(re.search(r"0x(\w+)\s+mouse_end = \.", text)[1], 16) - cold))
    where = lambda a: next((k[5:] for k, at, size in parts if at <= a < at + size), "")
    found = re.findall(r"^ \.text\.(?:unlikely\.)?(\S+)\s+0x0*([1-9a-f]\w*)\s+0x(\w+) ", text, re.M)
    return {a: (n, z, where(a)) for n, a, z in ((n, int(a, 16), int(z, 16)) for n, a, z in found) if z and (whole or where(a) != "ext")}


def session(kind, k):
    """平常的会话：画鹈鹕那样的一次；一步一条命令的五十步；想很久，然后十条命令一起调。"""
    ls = lambda k, i: drive.call(i, json.dumps({"description": f"列目录第{k}次", "command": f"ls -la /; echo 完{k}😀"}, ensure_ascii=False), f"c{k}", "shell")
    kw = {"args": ["-c", 'kill -STOP $$; exec "$0"', exe]}
    drive.EXE = "/bin/sh"
    if kind == 0:
        return drive.ordinary(f"cold{k}", keeps=True, **kw)
    end = drive.reply(drive.said("好了，结尾是中文。"))
    scripts = [drive.reply(ls(k, 0), finish="tool_calls") for k in range(50)] if kind == 1 else [
        drive.reply(*[drive.thought("想了很久的一段，结尾是中文。" * 20) for _ in range(350)], *[ls(k, k) for k in range(10)], finish="tool_calls")]
    t = drive.start(f"cold{k}", [*scripts, end], env=drive.short_home(f"cold{k}"), keeps=True, **kw)
    t.type("看看目录")
    t.wait(lambda s: "好了，结尾是中文" in s and "▣ " in s, timeout=100)
    t.pump(0.5)
    return t


def use(keys, k):
    """说一句话，中间有一条后台命令；它结束以后，用一样少用的功能。"""
    drive.EXE = "/bin/sh"
    run = json.dumps({"description": "等一等", "command": "sleep 2", "run_in_background": True}, ensure_ascii=False)
    t = drive.start(f"use{k}", [drive.reply(drive.call(0, run, "c0", "shell"), finish="tool_calls"), *[drive.reply(drive.said("好了，结尾是中文。"))] * 3],
                    go='[models]\nchat = "opencode-go/假模型"\n\n[providers.opencode-go]\nkey = { secret = "go" }\n', env=drive.short_home(f"use{k}"),
                    args=["-c", 'kill -STOP $$; exec "$0"', exe], keeps=True)
    t.type("看看目录")
    t.wait(lambda s: s.count("▣ ") == 2)
    for key in keys:
        t.pump(0.6)
        t.send(key)
    t.pump(0.6)
    return t


def trace(at, hit, mark, later):
    """跟着 drive.LIVE 里新起的那一个：在 at 的每个地址放断点，碰到的记进 hit。到了 mark（界面的循环开始，头一帧画完了）全部重新放一遍，
    从那以后碰到的记进 later。"""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.ptrace.argtypes, libc.ptrace.restype = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p], ctypes.c_long
    CONT, GETREGS, SETREGS, DETACH, SEIZE, INTERRUPT = 7, 12, 13, 17, 0x4206, 0x4207
    while not drive.LIVE:
        time.sleep(0.001)
    root, base, old, mem, regs, into = drive.LIVE[-1].pid, None, {}, None, (ctypes.c_ulong * 27)(), hit
    if libc.ptrace(SEIZE, root, None, ctypes.c_void_p(4 | 8 | 16)):     # 连它的线程、vfork 出来的一起
        return
    libc.ptrace(INTERRUPT, root, None, None)
    while True:
        try:
            pid, st = os.waitpid(-1, 0x40000000)
        except ChildProcessError:
            return
        if not os.WIFSTOPPED(st):
            if pid == root:
                return
            continue
        sig, event, give = os.WSTOPSIG(st), st >> 16, 0
        if event == 4 and base is not None:
            libc.ptrace(DETACH, pid, None, None)     # 命令换成别的程序了，放开它
            continue
        if event == 4:
            maps = [l.split() for l in open(f"/proc/{root}/maps") if l.rstrip().endswith(exe)]
            if maps:
                base, mem = min(int(l[0].split("-")[0], 16) for l in maps), open(f"/proc/{root}/mem", "r+b", 0)
                for a in at:
                    mem.seek(base + a)
                    old[base + a] = mem.read(1)
                    mem.seek(base + a)
                    mem.write(b"\xcc")
        elif event == 128 and sig == signal.SIGSTOP:
            os.kill(pid, signal.SIGCONT)
        elif event == 0 and sig == signal.SIGTRAP:
            libc.ptrace(GETREGS, pid, None, ctypes.byref(regs))
            a = regs[16] - 1
            if a in old:
                into.add(a - base)
                if a - base == mark and into is hit:
                    into = later
                    for b in old:
                        mem.seek(b)
                        mem.write(b"\xcc")
                mem.seek(a)
                mem.write(old[a])
                regs[16] = a
                libc.ptrace(SETREGS, pid, None, ctypes.byref(regs))
            else:
                give = sig
        elif event == 0:
            give = sig
        libc.ptrace(CONT, pid, None, ctypes.c_void_p(give))


def show(what, some):
    """名字照人看的写，大的在前。"""
    some = sorted(some, key=lambda f: -f[1])
    names = subprocess.run(["c++filt"], input="\n".join(f[0] for f in some), capture_output=True, text=True).stdout.split("\n")
    print(f"{what}：{len(some)} 个，{sum(f[1] for f in some)} 字节")
    for (_, size, _), n in zip(some, names):
        print(f"  {size:6} {re.sub(r'\[[0-9a-f]+\]', '', n)}")


if sys.argv[2:3] == ["crash"]:
    # 记的是离程序开头多远，和清单里的地址是同一个数。
    every = functions(True)

    def named(m):
        x = int(m[1], 16)
        a = max((a for a in every if a <= x), default=0)
        return f"\n  {every[a][0]} +{x - a:x}" if a and x < a + every[a][1] else f"\n  ? {m[1]}"
    text = re.sub(r" \+([0-9a-f]+)", named, open(sys.argv[3]).read())
    print(re.sub(r"\[[0-9a-f]+\]", "", subprocess.run(["c++filt"], input=text, capture_output=True, text=True).stdout), end="")
    sys.exit(0)

fs = functions()
[mark] = [a for a, f in fs.items() if re.search(r"3tui3app\w*3App3run$", f[0])]
hit, later, each = set(), set(), []
for k, kind in enumerate(USES if order else [0, 1, 2] * int((sys.argv[3:] or [3])[0]) if listing else [0]):
    drive.LIVE.clear()
    seen, then, was = set(), set(), len(hit | later)
    tracer = threading.Thread(target=trace, args=([a for a in fs if order or a not in later or a == mark], seen, mark, then), daemon=True)
    tracer.start()
    t = use(kind, k) if order else session(kind, k)
    text = [json.loads(l) for d, _, names in os.walk(t.root) for n in names if n == "log.jsonl" for l in open(os.path.join(d, n))]
    assert not [l for l in text if "by signal" in str(l)], "断点把命令打死了"
    assert mark in seen, "没有走到界面的循环：ptrace 没有接上"
    os.kill(t.pid, signal.SIGKILL)
    tracer.join(10)
    hit |= seen
    later |= then
    each.append(seen | then)
    if listing:
        print(f"第 {k + 1} 次会话：又多用到 {len(hit | later) - was} 个函数", flush=True)
used, early = hit | later, hit - later - {mark}
pick = lambda want: [f for a, f in fs.items() if want(a, f)]
if order:
    # 哪几样功能用得到它，一样的挨着。自己写的只收标着 #[cold] 的（.text.unlikely.），名字只写 crate 后面的：里面的 `B…_` 是往回数几个字，
    # 跟着散列的长短变。
    for a in sorted((a for a in sorted(used) if fs[a][2] == "cold"), key=lambda a: [a in one for one in each], reverse=True):
        f = wild(fs[a][0])
        own = re.match(r"[^*]*Cs\*(_(?:6yujian|3app)\d.*)", f)      # 头一个 crate 是自己的；标准库的泛型装着自己的类型的，小节的名字里没有 unlikely
        print(f"    *(.text.unlikely.*{re.sub(r'B[0-9A-Za-z]*_', 'B*_', own[1])})" if own else f"    *(.text.{f} .text.unlikely.{f})")
    sys.stdout.flush()
    os._exit(0)
show("少用的那一段里用到的，应当去掉 #[cold]（标准库的从 cold.ld 里去掉）", pick(lambda a, f: f[2] == "cold" and a in used))
show("启动的那一段里头一帧以后还走到的，应当去掉 #[boot]（标准库的从 cold.ld 里去掉）", pick(lambda a, f: f[2] == "boot" and a in later))
if listing:
    show("没有用到、可以加 #[cold] 的", pick(lambda a, f: not f[2] and a not in used and OWN.search(f[0])))
    show("只在头一帧以前走到、可以加 #[boot] 的", pick(lambda a, f: not f[2] and a in early and OWN.search(f[0])))
    for name, some in [(".text_cold", pick(lambda a, f: a not in used and not KEEP.search(f[0]))), (".text_boot", pick(lambda a, f: a in early))]:
        print(f"cold.ld 里照名字列的那一份，{name}：")
        for f in sorted({wild(f[0]) for f in some if f[1] >= 128 and (not OWN.search(f[0]) or name == ".text_boot" and UNMARKED.match(f[0]))}):
            print(f"    *(.text.{f} .text.unlikely.{f})")
sys.stdout.flush()
os._exit(0)
