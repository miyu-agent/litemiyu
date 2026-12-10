"""排完函数的自检（`tools/order.py` 最后一步，2026-11-30 帮手九十八）：用排出来的程序跑一小段拟真剧本，量清单区外面常驻的代码页。

**为什么要它。** 同一份源码完整排两遍，清单（`order.txt`、`bbsections.txt`）几乎一样，量出来的最高点却可以差 1 MB：差的全在
清单区外面常驻的代码页上（第八节 2026-11-30 帮手六十七、九十八那两小节）。清单区外面是没排的那一截，碰上一个没录到的函数（或者
冷的部分）就带进一整块；一块多大不看程序，看程序文件在页缓存里是怎么进来的（下面「先把页缓存换成小块」）。自检量的是「清单区外面」这一
个数：排得好的程序跑拟真剧本时，清单区外面只有零星几块。

**量法**（照 `bench/codepages.py realuse`）：程序原地起，假模型（`bench/realuse.py` 的 HTTPS 假服务器，本机回环，不连网），种子 1
的拟真剧本跑 [`TURNS`] 轮，每一轮停下来读 `/proc/<pid>/pagemap`，记下程序文件里常驻的代码页。清单区是清单里的函数（连同排进清单
的冷的部分）在代码段里占的那一截：照同一次链接的不去符号的那一份的符号表算，换成文件里的偏移（去符号不挪代码，位置无关的程序也
一样认）。每一遍取各轮里清单区外面最多的那一轮；跑 [`RUNS`] 遍，取中位数（看时机的冷分支偶尔在某一遍多带进一两片，
排坏了的是每一遍都多）。

**先把页缓存换成小块。** 系统给程序文件缺页时，一次映进来的是页缓存里的一整块：`cp` 写出来的、被整份顺着读过的（`cat`、`cmp`、
`sha256sum`、`rsync --checksum`）是大块（另一台测试机上 256 kB 上下），`strip` 写出来的是一页一页的小块，缺页时照
`fault_around_bytes`（64 kB）一片片映。同一份程序换了页缓存的样子，清单区外面能差三倍（2026-11-30 帮手九十八量过）。所以每一遍
起来以前照 `bench/codepages.py` 的 `prime_cache` 刷盘、丢掉这个文件的页缓存，再关掉预读一页一页地读回来：量出来的只看程序的排法，
不看文件刚才是怎么写的、被谁读过。

**门槛** [`LIMIT`] 256 kB（2026-11-30 帮手九十八定的）：另一台测试机上照这个量法，主树头 `41c3d16` 完整排的三份是
68、136、136 kB，帮手六十七那一份 `final-824284c` 是 176～180 kB；同一份程序页缓存是大块时（不照这个量法）是 620 kB。比好的
最多的 180 kB 多出一片多（64 kB 一片），不到大块那种的一半。

**第二样**（[`pace_check`]，2026-12-01 帮手一百一十九）：拟真剧本是假模型一次回完、只说不打字，守不住「打字」「真模型一秒三十段的
出字」这两类路（`tools/walks.py` 的第一、二层）。另起一遍：照真模型的节奏说一轮（`bench/pace.py`）、再打几十个字、编辑、删空
（`bench/editing.py`），两个时刻各读一次 pagemap，取清单区外面多的那一个；同样先把页缓存换成小块，跑 [`RUNS`] 遍取中位数。门槛
[`PACE_LIMIT`] 192 kB：另一台测试机上主树 `ae8c55b`，现在的工具（没有第 3d 步）排的那一份三遍都是 644 kB，录了第 3d 步的那一份三遍
都是 8 kB；门槛放在三片 64 kB，比好的多出两片还有余量，不到坏的三分之一。只在录了第 3d 步时判（`order.py` 的 `walked`）。

**切段以后的门槛**（LG-1，2026-12-08；改前 [`LIMIT`] 256、[`PACE_LIMIT`] 192 kB，改后两个都是 64 kB）：VS-1 以后程序一起来就把代码段
的映射切成每段 16 kB，清单区外面碰一处只带进 16 kB（原来是 64 kB 的一片，页缓存是大页块时更多），原来照 64 kB 一片定的数放宽了
三倍以上。另一台测试机上主线头 `661058a` 照这个量法各量 3 遍（中位数，kB）：

| 那一份 | 拟真剧本 | 真模型节奏 |
|---|---:|---:|
| 主线的工具排的（好的） | 4 | 4 |
| LG-1 的工具排的（好的） | 4 | 4 |
| 同一份清单去掉第 3d 步那几层、`--reuse` 重链（坏的） | 20（三遍最多 20、20、36） | 212 |

真模型节奏：好的 4、坏的 212，门槛放在 64 kB（四段 16 kB）：比好的多出三段还有余量，不到坏的三分之一（同原来的定法）。拟真剧本：
好的 4、坏的 20～36，两样挨得太近，放在中间会把偶尔多碰一两段的好的判坏（切段以前好的就常多碰一两片）。所以照「好的多出三段」
同样放在 64 kB：它守的是比这粗得多的坏（清单区外面整片地碰），去掉第 3d 步这一种坏由第二样判。
"""

import os
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bench"))
import codepages  # noqa: E402
import editing  # noqa: E402
import fake_model  # noqa: E402
import pace  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402

TURNS = 20
RUNS = 3
LIMIT = 64
# 第二样（[`pace_check`]）的门槛：照真模型的节奏说一轮、再打几个字以后清单区外面常驻的代码页（kB）。怎么定的见开头「门槛」。
PACE_LIMIT = 64
# 照门槛判好坏的目标。门槛是在 x86_64 上量出来的；aarch64（发版时在原生 arm64 机器上排，默认不拆冷块）只量、印数、不判坏，
# 等有 arm64 机器的人在真机上量过好的、坏的各是多少，再挪进来。
JUDGED = ("x86_64-unknown-linux-musl",)
PAGE = codepages.PAGE


def text_spans(binary):
    """程序里每个装载段的 (虚地址, 文件偏移, 长度)：虚地址换成文件偏移用。"""
    listing = subprocess.run(["readelf", "-lW", binary], check=True, capture_output=True, text=True).stdout
    spans = []
    for line in listing.splitlines():
        fields = line.split()
        if fields and fields[0] == "LOAD":
            offset, vaddr, size = int(fields[1], 16), int(fields[2], 16), int(fields[5], 16)
            spans.append((vaddr, offset, size))
    return spans


def to_offset(spans, address):
    for vaddr, offset, size in spans:
        if vaddr <= address < vaddr + size:
            return offset + address - vaddr
    return None


def listed_span(unstripped, names, nm="nm"):
    """清单区在文件里的 [起, 止)：清单上找得到的名字（函数和排进清单的冷的部分）占的最低到最高。"""
    wanted = set(names)
    listing = subprocess.run([nm, "--defined-only", "-S", unstripped], check=True, capture_output=True, text=True).stdout
    low = high = None
    for line in listing.splitlines():
        fields = line.split()
        if len(fields) == 4 and fields[2] in "tTwW" and fields[3] in wanted:
            start, size = int(fields[0], 16), int(fields[1], 16)
            low = start if low is None else min(low, start)
            high = start + size if high is None else max(high, start + size)
    if low is None:
        raise SystemExit("自检：清单上的名字在程序里一个都找不到")
    spans = text_spans(unstripped)
    return to_offset(spans, low), to_offset(spans, high - 1) + 1


def host_ok():
    """`systemd-run --user --scope` 用得了没有（CI 上没有用户的 systemd 会话）。"""
    if shutil.which("systemd-run") is None:
        return False
    return subprocess.run(["systemd-run", "--user", "--scope", "-q", "true"], capture_output=True).returncode == 0


def outside_kb(rows, span):
    """每一轮清单区外面常驻的代码页（kB）。`rows` 是 `codepages.run_realuse` 交回的一遍，每一页照它在程序文件里的偏移认。"""
    low, high = span
    return [sum(1 for off in row["pages"]["code_off"] if not low <= off < high) * PAGE // 1024 for row in rows]


def check(binary, unstripped, names, nm="nm", turns=TURNS, runs=RUNS, root=None):
    """自检一份排好的程序：交回 (几遍里清单区外面最多的那一轮的中位数（kB）, 说明)。"""
    span = listed_span(unstripped, names, nm)
    if not host_ok():
        # 量尺照例套 systemd-run 禁换出；CI 上没有用户的 systemd 会话，直接起。
        realuse.HOST = []
    started = time.monotonic()
    each_run, notes = [], []
    for n in range(runs):
        left, back = codepages.prime_cache(binary)
        rows = codepages.run_realuse(binary, 1, turns, root=root)[0]
        each = outside_kb(rows, span)
        each_run.append(max(each))
        notes.append(f"第 {n + 1} 遍（页缓存丢完剩 {left} kB、读回 {back} kB）：第 1 轮 {each[0]} kB，最多 {max(each)} kB"
                     f"（第 {each.index(max(each)) + 1} 轮），代码页最多 {max(len(r['pages']['code']) for r in rows) * 4} kB")
    # 取几遍的中位数：看时机的冷分支（流式回答在哪里断开、缓存的表什么时候变大）偶尔在某一遍多带进一两片，排坏了的是每一遍都多。
    middle = sorted(each_run)[len(each_run) // 2]
    return middle, "；".join(notes) + f"，{time.monotonic() - started:.0f} 秒"


def pace_once(binary, root):
    """[`pace_check`] 的一遍：起来、闲两秒，照真模型的节奏说一轮（`bench/pace.py` 的 `〔S3〕`），闲两秒记一次常驻的代码页；再打几个字、
    编辑、删空（`bench/editing.py` 的 `few`），闲两秒再记一次。交回两次的 [程序文件里的偏移…]。"""
    with tempfile.TemporaryDirectory(prefix="lm2-selfcheck-pace-", dir=root) as place:
        work = pace.project(place)
        server = pace.Server(os.path.join(place, "certs"), work)
        env = fake_model.home(os.path.join(place, "data"), server.url, server.trusted, fake_model.generated())
        env["TMPDIR"] = os.path.join(place, "tmp")
        os.makedirs(env["TMPDIR"])
        pid, fd = pty_run.spawn([binary], env, host=realuse.HOST, cwd=work)
        try:
            seen, end = b"", time.monotonic() + 60
            while realuse.measure.PROMPT not in seen:
                if time.monotonic() > end:
                    raise SystemExit(f"自检（真模型的节奏）：没画出输入框：{seen[-300:]!r}")
                seen = (seen + pty_run.pump(fd, 0.2))[-65536:]
            prog = realuse.target_pid(pid, os.path.basename(binary))
            pty_run.pump(fd, 2.0)
            pace.say(server, fd, pty_run.pump, "S3", timeout=120)
            pty_run.pump(fd, 2.0)
            said = codepages.resident(prog, binary)["code_off"]
            editing.few(fd, pty_run.pump)
            pty_run.pump(fd, 2.0)
            typed = codepages.resident(prog, binary)["code_off"]
        finally:
            pty_run.kill(pid, fd)
            server.close()
    return said, typed


def pace_check(binary, unstripped, names, nm="nm", runs=RUNS, root=None):
    """自检的第二样（2026-12-01 帮手一百一十九，[`PACE_LIMIT`]）：照真模型的节奏说一轮、再打几个字以后，清单区外面常驻的代码页。
    每一遍起来以前同 [`check`] 把页缓存换成小块，两个时刻取多的那一个；跑 `runs` 遍取中位数。交回 (kB, 说明)。"""
    span = listed_span(unstripped, names, nm)
    if not host_ok():
        realuse.HOST = []
    started = time.monotonic()
    each_run, notes = [], []
    root = root or redlines_root()
    os.makedirs(root, exist_ok=True)
    for n in range(runs):
        codepages.prime_cache(binary)
        said, typed = pace_once(binary, root)
        low, high = span
        kb = [sum(1 for off in pages if not low <= off < high) * PAGE // 1024 for pages in (said, typed)]
        each_run.append(max(kb))
        notes.append(f"第 {n + 1} 遍：说一轮以后 {kb[0]} kB、打几个字以后 {kb[1]} kB（代码页 {len(typed) * PAGE // 1024} kB）")
    middle = sorted(each_run)[len(each_run) // 2]
    return middle, "；".join(notes) + f"，{time.monotonic() - started:.0f} 秒"


def redlines_root():
    return codepages.redlines.ROOT
