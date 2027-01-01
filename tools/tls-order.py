#!/usr/bin/env python3
"""排只有 TLS 用得到的那一段代码（`.tls_text`）的先后，印出 tools/tls.txt 的整份：
  MI_AGENT_TEST_TMP=<目录> python3 tools/tls-order.py <mi> > 新的一份（只认 x86_64，约两分钟）
<mi> 旁边要有 mi.map，tools/build-min.sh 编的时候留下的。

这一段切成 8 kB 一片载入，握手分成几段，每段用完放一次（core/src/net/tls.rs）。连几种服务器各说一次话，看每一段走到哪些函数，再把一段里一起走到的挨着放。
在每个函数的开头放断点，碰到一次就拿掉；程序放掉这一段的时候断点也没有了，重新放一遍，就是下一段的开始。换了 rustls、工具链以后重做；过期了只是多载入几片，编译时不会说：
伪终端的 a_handshake_gives_back_the_tls_code_between_steps 红了，多半就是名单过期，照这里重做。"""
import ctypes, importlib.util, json, math, os, random, re, signal, sys, threading, time

sys.dont_write_bytecode = True
exe, PIECE = os.path.abspath(sys.argv[1]), 8192
spec = importlib.util.spec_from_file_location("drive", os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty-drive.py"))
drive = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drive)
drive.EXE = exe
text = open(exe + ".map").read().split("Linker script and memory map", 1)[1]
first, size = (int(x, 16) for x in re.search(r"^\.tls_text\s+0x(\w+)\s+0x(\w+)", text, re.M).groups())
found = ((n, int(a, 16), int(z, 16)) for n, a, z in re.findall(r"^ \.text\.(?:unlikely\.)?(\S+)\s+0x0*([1-9a-f]\w*)\s+0x(\w+) ", text, re.M))
fs = {a: (n, z) for n, a, z in found if z and first <= a < first + size}


def trace(root, parts, ready):
    """跟着进程 `root`：走到的函数记进 `parts` 的最后一份，程序放掉这一段的时候另起一份。"""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.ptrace.argtypes, libc.ptrace.restype = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p], ctypes.c_long
    GETREGS, SETREGS, DETACH, SYSCALL, SEIZE, INTERRUPT = 12, 13, 17, 24, 0x4206, 0x4207
    base, regs, old = min(int(l.split("-")[0], 16) for l in open(f"/proc/{root}/maps") if l.rstrip().endswith(exe)), (ctypes.c_ulonglong * 27)(), {}
    mem = open(f"/proc/{root}/mem", "r+b", 0)

    def put(a, byte):
        mem.seek(a)
        mem.write(byte)

    for tid in os.listdir(f"/proc/{root}/task"):
        assert libc.ptrace(SEIZE, int(tid), None, ctypes.c_void_p(1 | 2 | 4 | 8 | 16)) == 0, os.strerror(ctypes.get_errno())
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
        if event == 4:
            libc.ptrace(DETACH, pid, None, None)     # 命令换成别的程序了，放开它
            continue
        if event == 128 and pid == root and not old:
            for a in fs:
                mem.seek(base + a)
                old[base + a] = mem.read(1)
                put(base + a, b"\xcc")
            ready.set()
        elif event == 0 and sig == signal.SIGTRAP | 0x80:
            libc.ptrace(GETREGS, pid, None, ctypes.byref(regs))
            # `madvise(这一段, 长度, MADV_DONTNEED)` 做完了。
            if pid == root and regs[15] == 28 and regs[12] == 4 and regs[10] == 0 and regs[14] <= base + first < regs[14] + regs[13]:
                parts.append(set())
                for a in old:
                    put(a, b"\xcc")
        elif event == 0 and sig == signal.SIGTRAP:
            libc.ptrace(GETREGS, pid, None, ctypes.byref(regs))
            a = regs[16] - 1
            if a in old:
                parts[-1].add(a - base)
                put(a, old[a])
                regs[16] = a
                libc.ptrace(SETREGS, pid, None, ctypes.byref(regs))
            else:
                give = sig
        elif event == 0:
            give = sig
        libc.ptrace(SYSCALL, pid, None, ctypes.c_void_p(give))


def talk(k, key, how):
    """连一种服务器说一句话，中间有几条命令；交回每一段走到了哪些。"""
    c = drive.certs(f"order{k}")
    step = lambda i: drive.reply(drive.said("接着看😀"), drive.call(0, json.dumps({"description": "看看", "command": f"seq {i}000 {i}900"}, ensure_ascii=False), f"c{i}", "shell"), finish="tool_calls")
    t = drive.start(f"order{k}", [*map(step, range(1, 6)), drive.reply(drive.said("好了，结尾是中文"))], host="localhost", chunked=True, tls=c.leaf("leaf", key=key, **how), env=c.env)
    parts, ready = [set()], threading.Event()
    threading.Thread(target=trace, args=(t.pid, parts, ready), daemon=True).start()
    assert ready.wait(10), "ptrace 没有接上"
    t.type("看看")
    drive.answered(t, "好了，结尾是中文")
    os.kill(t.pid, signal.SIGKILL)
    assert len(parts) > 12, f"只放掉了 {len(parts)} 次，握手没有分段"
    return [frozenset(part) for part in parts if part]


talks = [talk(k, key, how) for k, (key, how) in enumerate([("ec:P-256", {}), ("rsa:2048", {}), ("rsa:2048", drive.TLS12), ("ec:P-256", drive.TLS12_OLD), ("ec:P-384", {})])]
# 走到的一样的几段合在一起算；握完手以后每次请求都走的，算三倍。
often = {part: min(3, max(one.count(part) for one in talks)) for one in talks for part in one}
uses = [*often]


def cost(groups):
    """照这个先后，每一段各载入几片，平方以后加起来：最多的那一段最要紧。"""
    at, where = 0, {}
    for a in (a for g in groups for a in g):
        where[a], at = at, at + (fs[a][1] + 15 & -16)
    loads = {use: len({p for a in use for p in range(where[a] // PIECE, (where[a] + fs[a][1] - 1) // PIECE + 1)}) for use in uses}
    return sum((n * often[use]) ** 2 for use, n in loads.items()), loads


# 用在一样的几段里的不拆开，一组一组地挪；种子写死，同样的程序排出来的一样。
same = {}
for a in sorted(set().union(*uses), key=lambda a: ([a in use for use in sorted(uses, key=lambda use: -often[use])], -a), reverse=True):
    same.setdefault(tuple(a in use for use in uses), []).append(a)
random.seed(1)
now = best = [*same.values()]
have = least = cost(now)[0]
heat = have / 100
for _ in range(20000):
    new = now[:]
    g = new.pop(random.randrange(len(new)))
    new.insert(random.randrange(len(new) + 1), g)
    n = cost(new)[0]
    if n <= have or random.random() < math.exp((have - n) / heat):
        now, have = new, n
        if n < least:
            best, least = new, n
    heat = max(heat * 0.9995, 1)
loads = cost(best)[1]
print("\n".join("、".join(f"{loads[part] * PIECE // 1024}" for part in one) + " kB" for one in talks), file=sys.stderr)
# 名字里的散列、往回数几个字的 `B…_` 都会变，写成 `*`。
print("# 只有 TLS 用得到的函数，一起走到的挨着（tools/apart.py 照它排，没有写的照模块排在后面）。由 tools/tls-order.py 印出来，换了 rustls 或者工具链以后整份换。")
print(*dict.fromkeys(re.sub(r"B[0-9A-Za-z]*_", "B*_", re.sub(r"Cs[0-9A-Za-z]+_", "Cs*_", fs[a][0])) for g in best for a in g), sep="\n")
sys.stdout.flush()
os._exit(0)
