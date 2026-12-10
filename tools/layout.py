"""排函数第 3e 步：照几个真实场景在 qemu 里逐字节的执行位图，重排清单的先后（2026-12-06 帮手一百四十一；`order.py` 调它）。

**为什么。** 系统给程序文件缺页时一次映进来一整片（`fault_around_bytes`，常见 64 kB），一个场景常驻的代码页约等于「它碰过的片数
× 片的大小」。第 2～3d 步的清单照「谁先录到就归谁那一层」排，一个场景用到的函数散在几十层里，碰的片数比执行过的字节多出几倍
（研究里基准测试的轻度使用执行过 628 kB，碰了 44 片、2.8 MB）。这一步把「用到它的场景集合」一样的函数归成一组，搜索组和组的先后，
让每个场景用到的组尽量挨着。

**场景**（[`SCENES`]：在 qemu 里带插件 `covplug.c` 跑第 2 遍编出来的那一份程序，记执行过的指令字节和读过的只读字节；四件同时录，
和第 3b、3d 步一起交给 `run_tasks`）：
- `old`：数据目录一个（`LITEMIYU_HOME`）、HTTPS，起来闲 [`IDLE`] 秒、照真模型的节奏说一轮问答、一轮带工具，三刻各一张；
- `realzh`：装了发行包的中文用户：XDG 的四个目录、`secrets.toml`、存下的终端配色、HTTPS、起来就打字（先在 qemu 外面起一次说一轮
  再退，留下历史和旧会话，第二次起来是录的那一次）：起来、说一轮问答、一轮带工具三刻；
- `en`：英文用户平常的起法（同 `walks.walk_everyday`：XDG、HTTP 明文、替终端回话），起来就打字、一轮问答、一轮带工具。基准测试的
  轻度使用（L1，测具不在这个仓库里）用它和 `realzh` 代表：研究里录过 L1 照原样放 30 分钟和快放的位图，快放少了 63 个函数、15.6 kB
  执行过的字节（会话窗口收拢、读回那几支，要真的等时间才走到），多了 104 个；
- `realuse`：拟真剧本种子 1、[`REALUSE_TURNS`] 轮，第 [`REALUSE_EARLY`] 轮另拍一张；
- `pace`：自检第二样那一路（照真模型的节奏说一轮、再打几个字）；
- `real`：真实用法那一路（`realwalk.py`，2026-12-07 RL-2）：照项目主人在真终端里的 22 步，检查点（起来、说了一句、带过工具、开过几种
  选择框、走完）各拍一张。
2026-12-07 起（RL-2）伪终端照真终端回话（`pty_run.answer`：颜色、DA1、kitty 键盘协议，`COLORTERM=truecolor`），起程序以前放好「在这一种
终端里用过」的样子（`pty_run.steady`：记下的终端颜色和配色）。原来什么都不回：起来时认颜色、问键盘协议那一路排函数从来没录到，
真终端里起来就因此多常驻 576 kB（实验室 804 kB、真 alacritty 1380 kB，帮手一百四十八 RL-1）。
闲着的几个场景和真实用法的检查点（[`STRICT`]）在硬约束里一片都不许多（[`allow`]）。
位图场景的权重照档（[`TIER`]：人人每次都走的 3、真用一阵会走到的 2），别的 [`HEAVY`]。位图只记得到模拟器里走的路，同一个场景在本机跑时另走的路（看时机、看 CPU 的分支：`getaddrinfo` 那一路、
shell 输出那一路、冷的部分）由第 2 步模拟器的段、第 3b 步本机那一段的层、英文用户起来的走法录到，照函数并进对应的位图场景
（[`NATIVE_INTO`]）。各功能那几段（第 2 步模拟器的轨迹：ACP、MCP、shell 集成、子代理、后台命令、herdr、技能记忆、应急模式、两种
退出、几个页、`ask`；第 3d 步本机录的各功能、混合剧本、ACP、`ask`、shell 集成）只知道哪些函数执行过，照函数（热的那一段整段）算，
权重 [`LIGHT`]。设置页在 `litemiyu config` 的子进程里跑（CF-1）：第 3d 步录的设置页那个进程（`walks.SETTINGS_PROCESS`）
不进对话进程的目标，单列一行只印数；对话场景的位图里设置页模块（[`SETTINGS_MODULE`]）的函数该一个都没有，数记进 `layout.json`。

**目标和约束**（[`objective`]，LG-1 2026-12-08 照切段改过）：各场景碰的片数 × 权重的和，先各自除以原来那份清单在同一种片下的同一个和，
再照片的权重（[`WEIGHT`]）相加（原来的 = 3）。VS-1 以后 Linux 上常驻的粒度是 16 kB 一段，目标照 16 kB 段（权重 2）和 4 kB 页（权重 1，
管段里挤得紧不紧）；64 kB、256 kB、2 MB 只算出来印在表里，不进目标、不进约束。超出允许多出的片数（[`allow`]）的，每多一片罚
[`PENALTY`]：闲着的、真实用法的检查点、真用的场景 16 kB 上一段都不许多、4 kB 上照字节不多于 16 kB；只在个别功能里用到的场景照字节
不多于 [`CAP`]。原来（RL-2）照五种片一起算、64 kB 及以上一片都不许多：那时常驻的粒度是 64 kB 的预映射和大页块。

**摆法**（[`Model`]）：照第 2 遍链接地图里的输入段摆（每个函数在哪个输入段照地址认，段的大小、对齐照地图），起点是基线那一遍
（第 2～3d 步的清单、同一份只读数据排法，`order.py` 先链）的 `.text` 起点；和真链出来的地址差几百字节。片照虚拟地址对齐
（内核的 `fault_around` 照虚拟地址对齐）。

**不动的**：清单开头 [`HEAD_LAYERS`] 那几层照原样放在最前面（研究里只照位图搜、不固定时空闲多了 104 kB；固定三层和两层比过，两层的
真实中文用户说一句少 58 kB、空闲一样）；本机 gdb 录到、哪个场景都没有的函数（本机那一段、[`NATIVE_WALKS`] 几件走法录到的：看时机、
看 CPU 才走的路，模拟器走不到）各自接在原来清单里它前一个排进来的邻居后面，跟着那个邻居走，搜索不动它们（它们没有位图可依）。

**搜索**（[`search`]）：两个起点（[`STARTS`]）各局部搜索 [`STEPS`] 步（随机挑一块挪到别处，分变低就留），取照慢算法（[`Model.place`]）
重算分最低的那一份：「真实先后」（RL-2）照「用到它的场景集合」分组，组照用到它的场景里在 [`CHAIN`] 上最早的那一个排（真实使用里头一次
走到它的先后：起来闲着、说一句、带工具、开选择框、真实用法走完、英文用户、拟真剧本），同一层、只有各功能用到的组照原来清单里的位置；
「照原样」就是原来的清单，原来清单里挨着、场景集合一样的一串是一块，一步一步照慢算法比（[`EXACT_STARTS`]），一步都不接受时排出来的
就是原来的清单。原来另有「嵌套」「原来的先后」两个起点：在原来的规则下总守不住约束，只剩「照原样」，大的挪动都被挡住（RL-1 离线
估计：照原样搜出来的起来只少 1～3 片，照真实先后的少 17 片），2026-12-07 换掉。两份都守不住的，这一次不用新的排法，清单照
第 2～3d 步的（说一声）。最后一遍链完以后 `order.py` 照真地址再核对一遍（[`real_check`]），超出 [`allow`] 的同样退回旧清单重链。输入存在 `target/order/layout-input/`，`python3 -I tools/layout.py target/order` 照它单独重排。
随机数的种子固定（[`SEED`]），组、场景的先后一律照名字排好，不依赖字典、集合的遍历顺序和时间：同样的位图和清单进来，排出来的
一字不差。

**只读数据**（[`rodata_order`]）：空闲时读的（第 4 步量的，`rodata.KERNEL` 和空闲那两次）照原样在最前面，接着照 [`CHAIN`] 一层层往外排
位图里读过的输入段（层内同上分组、接重合最多的），再接原来那份排法里剩下的。

**做不了的照原来的排**（[`wanted`]）：`LM2_ORDER_LAYOUT=0`、`--no-layout`、位置无关的程序（`--pie`：插件照固定的地址认段）、交叉编的、
插件编不出来（要 `cc`、`pkg-config`、glib 的头文件和 qemu 的 `qemu-plugin.h`）的，照第 2～3d 步的清单排，印一句为什么。录位图的哪一件
没录成，同别的活一样报错停下（OR-1c 的规矩：录不全的不往下排）。
"""

import bisect
import json
import os
import random
import re
import shutil
import subprocess
import sys
import time
from types import SimpleNamespace

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "bench"))
import pace  # noqa: E402
import fake_model  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402

sys.path.insert(0, HERE)
import bbsplit  # noqa: E402
import rodata  # noqa: E402
import walks  # noqa: E402

# 五种片的大小（字节）：4 kB 是页本身（没有预映射），16 kB 是 Apple 芯片和一部分 arm64 Linux 的页，64 kB 是 x86_64 上常见的
# `fault_around_bytes`，256 kB、2 MB 看更大的预读、大页时稳不稳（协调人 2026-12-05 定的五种）。
GRANULES = (4096, 16384, 65536, 262144, 2 * 1024 * 1024)
# 各种片在目标和约束里的权重（LG-1，2026-12-08）。VS-1 以后 Linux、Android 上程序一起来就把代码段的映射切成每段 16 kB（边界照虚拟地址
# 对齐到 16 kB，`crates/lm2-macmem/src/split.rs`），内核一次缺页映射的范围出不了一段：常驻的粒度就是 16 kB 一段，64 kB 的预映射窗口、
# 256 kB 以上的大页块都不再决定常驻。所以目标照「碰到的 16 kB 段数」算（权重 2），4 kB 的页数作参考（权重 1，段里没执行到的页也常驻，
# 它管的是段里挤得紧不紧）；64 kB 及以上三档只照旧算出来印在表里（切段没切成、没切段的平台看），不进目标、不进约束。排函数只给 Linux
# 的目标排（`order.py`），没有切段的 macOS 不经这里。
WEIGHT = {4096: 1.0, 16384: 2.0, 65536: 0.0, 262144: 0.0, 2 * 1024 * 1024: 0.0}
SCORED = tuple(g for g in GRANULES if WEIGHT[g] > 0)
# 这么大及以上的片照文件里的偏移对齐（REC-2）：页缓存里程序文件是大页块（large folio）时，内核缺页把整块映进来，块照文件里的
# 偏移对齐（帮手一百五十五在本机 7.2 内核上量：顺着读过一遍的程序文件，碰代码段里隔得远的 8 处常驻 1088 kB，冷着 508 kB）；
# 64 kB 及以下的预映射照虚拟地址对齐。代码段的虚拟地址和文件偏移差 2 MB 再加 4 kB（`readelf -l`），不照文件偏移数时 256 kB 片的
# 边界差出 4 kB。
FOLIO = 262144
# 合并一个场景在一块里碰到的几段：中间空出来不到最小的片的并成一段，碰的片数一样（空出来的地方放不下一整片）。
MERGE = GRANULES[0]
# 位图场景的权重和各功能那几段的权重：协调人 2026-12-05 定「对话场景大、各功能小一档」；研究里 3:1 和 1:1 排出来的推荐的排法
# 一样、加权和差不到 4%（`layout-sim` 第三节）。
HEAVY, LIGHT = 3.0, 1.0
# 超出 [`allow`] 允许多出的片数时每多一片记进目标的罚分：目标本身原来是 5，罚分大三个数量级，等于硬约束。
PENALTY = 1000.0
# 局部搜索的步数和随机数的种子。研究里 2 万步时目标已经不怎么动了（1.4 万步以后只再降 0.01）。
STEPS = 20000
SEED = 1
# 局部搜索的起点（[`search`]），各搜 [`STEPS`] 步；分一样时取前一个。
STARTS = ("真实先后", "照原样")
# 照慢算法一步一步比的起点（[`search`]）：「照原样」要守「一片都不多」，快算法的误差在这里会变成违反约束。一次 25 毫秒，2 万步约 8 分钟。
EXACT_STARTS = ("照原样",)
# 快算法起点一路上每多少步照慢算法核一次（[`search`]，一次 25 毫秒上下，2 万步核 40 次）。
CHECK_EVERY = 500
# 清单开头照原样固定的几层（`order.py` 的分层名，第 2、3b 步的头两层）。
HEAD_LAYERS = ("空闲", "本机那一段（起来闲着）")
# 本机 gdb 录到的、哪个场景都没有就照原来的邻居放的：本机那一段的几层，和这几件走法（真用时的打字、出字、翻页、英文用户起来）。
NATIVE_WALKS = ("typing", "stream", "view", "everyday")
# 拟真剧本录几轮（同研究的 80 轮），和第几轮另拍一张早的（同自检的 20 轮）。只有 80 轮那一张时（2026-12-06 测试机 fin7），
# 80 轮的常驻比原来少，自检那 20 轮却多了 256～320 kB：80 轮里才用到的函数和头几轮常用的混在同一组里，头几轮碰的片变多了；
# 早的这一张进了目标、受「不多出一片以上」管着。
REALUSE_TURNS = 80
REALUSE_EARLY = 20
# 老场景起来以后闲几秒再拍「空闲」那一张。60 秒同量空闲的 `meas/scen.py`（帮手一百一十一）和用户闲着的样子：闲到半分钟以后才走的
# 那几支（定时的检查、收拢）只闲 3 秒录不到，fin9 的空闲因此多了一片（2026-12-07）。
IDLE = 60.0
# 中文用户、英文用户起来以后闲几秒再拍（同 p6real.py 量「起来」的 2 秒左右，起来就打字的人不会先闲一分钟）。
SETTLE = 3.0
# 录位图的几件（`order.py` 的活 `cov:<件>`）和各自拍的几刻。
SCENES = {
    "old": ("老场景 空闲", "老场景 说一句", "老场景 一轮带工具"),
    "realzh": ("中文用户 起来", "中文用户 说一句", "中文用户 一轮带工具"),
    "en": (None, None, "英文用户"),
    "realuse": ("拟真剧本 前 20 轮", "拟真剧本"),
    "pace": ("真模型节奏 说一轮再打字",),
    "real": ("真实用法 起来", "真实用法 说一句", "真实用法 一轮带工具", "真实用法 开过选择框", "真实用法 走完"),
    # 同一路在照 kitty 回话的伪终端里再走一遍（RL-3：项目主人用的是 kitty），只拍起来、走完两张。
    "kitty": ("kitty 真实用法 起来", None, None, None, "kitty 真实用法 走完"),
}
# 真实用法那一路（`realwalk.py`）的检查点：硬约束里同闲着的场景（[`STRICT`]）。模拟器里慢，等屏幕静下来的时间乘 [`REAL_SLOW`]。
REAL_SLOW = 3.0
REAL = SCENES["real"]
KITTY = tuple(n for n in SCENES["kitty"] if n)
# 一层层往外排的先后（起点「真实先后」、只读数据）：照真实使用里头一次走到的先后（RL-2）。起来闲着的在最前，接着说一句、带工具、
# 开选择框、真实用法走完、英文用户、拟真剧本；只在个别功能里用到的（各段、各件走法）排在这一截后面。
CHAIN = ("真用 HTTPS-起来", "真用 甲-起来", "老场景 空闲", "中文用户 起来", "真实用法 起来", "kitty 真实用法 起来", "在 herdr 里起来闲着",
         "真用 HTTPS-说一句", "真用 头一次-说一句", "真用 甲-说一句", "真模型节奏 说一轮再打字", "老场景 说一句", "中文用户 说一句",
         "真实用法 说一句", "真用 HTTPS-走完", "真用 甲-走完", "老场景 一轮带工具", "中文用户 一轮带工具", "真实用法 一轮带工具", "真实用法 开过选择框", "真实用法 走完", "kitty 真实用法 走完",
         "英文用户", "拟真剧本 前 20 轮", "拟真剧本")
# 只在个别功能里用到的场景不接进这条链：照它们在原来清单里的位置排。试过照「用得多的在前」接在后面（同一个功能挨在一起），
# 离线算下来各功能反而多碰 5～7 片（几件功能共用的代码被排到第一个用它的功能那里，别的功能要跨过去），2026-12-07。
# 权重的档（RL-2）：人人每次都走的（起来、说一句、带工具、照真模型节奏出字）3；真用一阵会走到的（选择框、走完、英文用户、拟真剧本、
# 老场景说过话的两刻）2；只在个别功能里用到的（各段、各件走法）1（[`LIGHT`]）。
TIER = {**{n: 3.0 for n in ("老场景 空闲", "中文用户 起来", "真实用法 起来", "kitty 真实用法 起来", "中文用户 说一句", "真实用法 说一句", "中文用户 一轮带工具",
                            "真实用法 一轮带工具", "真模型节奏 说一轮再打字")},
        **{n: 2.0 for n in ("老场景 说一句", "老场景 一轮带工具", "真实用法 开过选择框", "真实用法 走完", "kitty 真实用法 走完", "英文用户", "拟真剧本 前 20 轮",
                            "拟真剧本")}}
# 只在个别功能里用到的场景（不在 [`STRICT`] 里的）每一种片下最多比原来多出多少字节（[`allow`]，至少一片）。
CAP = 512 * 1024
# 位图场景里，说过话的几刻和全部几刻。
TALKED = ("老场景 说一句", "老场景 一轮带工具", "中文用户 说一句", "中文用户 一轮带工具", "英文用户", "拟真剧本 前 20 轮", "拟真剧本",
          "真模型节奏 说一轮再打字")
# 闲着的场景：硬约束对它们是「一片都不许多」（[`allow`]）。空闲常驻是红线上的数、对外比的头一个数（协调人 2026-12-07 定）。
# RL-2：真实用法的每个检查点也一样不许多（64 kB 及以上的片一片都不许多；更细的片照字节不多于 64 kB，[`allow`]）。
STRICT = ("老场景 空闲", "中文用户 起来", "在 herdr 里起来闲着") + REAL + KITTY + (
    "真用 HTTPS-起来", "真用 HTTPS-说一句", "真用 头一次-说一句", "真用 HTTPS-走完", "真用 甲-起来", "真用 甲-说一句", "真用 甲-走完")
# 以后再录的真用场景（[`PROFILES`] 里的文件名照「<谁>-起来」「<谁>-说一句」「<谁>-走完」起）不用改上面两处：[`chain`] 照名字的最后
# 一截把它接在同一刻的真用场景旁边，[`allow`] 对 `真用 ` 开头的一律同 [`STRICT`]（REC-2）。
REAL_STAGE = {"起来": "老场景 空闲", "说一句": "真模型节奏 说一轮再打字", "走完": "老场景 一轮带工具"}


def chain(names):
    """[`CHAIN`]，连同 `names` 里 [`CHAIN`] 没列的真用场景：照名字的最后一截（[`REAL_STAGE`]）插在那一刻的实验室场景前面，
    认不出那一截的接在「走完」那一处。"""
    out = list(CHAIN)
    for n in sorted(names):
        if n.startswith("真用 ") and n not in out:
            anchor = REAL_STAGE.get(n.rsplit("-", 1)[-1], REAL_STAGE["走完"])
            out.insert(out.index(anchor), n)
    return tuple(out)
EVERY = ("老场景 空闲", "中文用户 起来") + TALKED
# 同一个场景别的录法录到的函数（照函数算）并进位图场景：(来源, 并进哪几个场景)。来源：「段:」第 2 步模拟器的段、「层:」第 3b 步
# 本机那一段（gdb）的层、「走法:」第 3d 步的走法。位图是累计的（从起来算起），所以起来时的并进每一刻，说一句的并进说过话的每一刻。
# 本机那一段是拟真剧本 80 轮本机跑（种子 1、2），哪一轮碰到的没记，两张拟真剧本都并。
NATIVE_INTO = (
    ("段:空闲", EVERY), ("段:说一句（第一次起来）", TALKED), ("段:说一句（第二次起来）", TALKED),
    ("段:拟真剧本 3 轮", ("拟真剧本 前 20 轮", "拟真剧本")),
    ("层:本机那一段（起来闲着）", EVERY), ("层:本机那一段（说第一句）", TALKED),
    ("层:本机那一段", ("拟真剧本 前 20 轮", "拟真剧本")),
    ("走法:everyday", ("英文用户",)),
    ("段:空闲", REAL), ("段:说一句（第一次起来）", REAL[1:]), ("段:说一句（第二次起来）", REAL[1:]),
    ("层:本机那一段（起来闲着）", REAL), ("层:本机那一段（说第一句）", REAL[1:]),
)
# 没并的：真模型节奏（`stream`，〔S3〕～〔S6〕，比各场景说的多，并进去 150 个函数、前 20 轮多算 7 片）、打字和编辑（`typing`，
# 退格、按词挪、翻历史，各场景都没有）：它们只用来认「本机才录到的」（[`NATIVE_WALKS`]）。
# 第 2 步模拟器录的段里不另算一个场景的：空闲、说一句、拟真剧本 3 轮（并进了位图场景，[`NATIVE_INTO`]）。「开一次设置页」那一段 CF-1 以后
# 只录得到对话进程让出、接回终端那一截（`walks.SETTINGS_PROCESS` 的说明），是对话进程的功能，照别的功能算。
# 「真实用法」那一段（RL-3）是给第 3c 步拆冷块用的，同一路在第 3e 步另有逐字节的位图场景（`real`），不再另算一个。
EXCLUDED = ("空闲", "说一句（第一次起来）", "说一句（第二次起来）", "拟真剧本 3 轮", "真实用法")
# 第 3d 步本机录的走法里进目标（[`LIGHT`]）的：各功能（`f-` 开头的）并成一个场景，另几件各一个。设置页那个进程的几件
# （`walks.SETTINGS_PROCESS`，`litemiyu config`）不进对话进程的目标，单列一行只印数（权重 0）。
WALK_SCENES = {"mixed": "混合剧本（走法）", "acp": "ACP（走法）", "askcli": "ask 命令行（走法）", "shellhook": "shell 集成（走法）"}
# 设置页模块（CF-1 以后只在 `litemiyu config` 那个进程里跑）的函数认法：去掉名字修饰以后带这一截的。对话场景的位图里该一个都没有
# （[`arrange`] 交回的 `settings_in_dialogue`）。
SETTINGS_MODULE = "lm2_ui::settings::"


def wanted(args, pie, cross):
    """这一次做不做第 3e 步：交回 (做不做, 不做的原因)。"""
    if getattr(args, "no_layout", False) or os.environ.get("LM2_ORDER_LAYOUT") == "0":
        return False, "不做第 3e 步（--no-layout 或者 LM2_ORDER_LAYOUT=0）"
    if pie:
        return False, "位置无关的程序不做第 3e 步（插件照固定的地址认代码段、只读段）"
    if cross:
        return False, "交叉编的不做第 3e 步（插件要编成宿主的，换架构的 qemu 没验过）"
    return True, ""


# ---------------------------------------------------------------- 录位图


def build_plugin(work):
    """在 `work` 下编 `covplug.so`，交回 (路径, None)；编不出来的交回 (None, 原因)。"""
    out = os.path.join(work, "covplug.so")
    if shutil.which("cc") is None or shutil.which("pkg-config") is None:
        return None, "没有 cc 或者 pkg-config"
    cflags = subprocess.run(["pkg-config", "--cflags", "glib-2.0"], capture_output=True, text=True)
    if cflags.returncode != 0:
        return None, "pkg-config 找不到 glib-2.0"
    r = subprocess.run(["cc", "-O2", "-shared", "-fPIC", *cflags.stdout.split(), "-o", out, os.path.join(HERE, "covplug.c")],
                       capture_output=True, text=True)
    if r.returncode != 0:
        return None, f"编不了 covplug.c：{r.stderr.strip()[-300:]}"
    return out, None


def load_segments(binary):
    """程序里代码段、只读段两个装载段的 ((起, 长), (起, 长))。"""
    text = ro = None
    for line in subprocess.run(["readelf", "-lW", binary], check=True, capture_output=True, text=True).stdout.splitlines():
        f = line.split()
        if f and f[0] == "LOAD":
            flags = "".join(f[6:-1])
            if flags == "RE" and text is None:
                text = (int(f[2], 16), int(f[5], 16))
            elif flags == "R" and ro is None:
                ro = (int(f[2], 16), int(f[5], 16))
    if text is None or ro is None:
        raise SystemExit(f"{binary} 里认不出代码段、只读段两个装载段")
    return text, ro


def wrapper(where, binary, plugin, prefix, qemu):
    """`where/litemiyu`：一段 sh，经名叫 litemiyu 的 qemu（指向 `qemu` 的符号链接）起 `binary`、带插件。进程名还是 litemiyu，
    认程序的几处（`realuse.target_pid`）照旧认得。"""
    (tlo, tlen), (rlo, rlen) = load_segments(binary)
    plugin, prefix = os.path.abspath(plugin), os.path.abspath(prefix)
    qdir = os.path.join(where, "qbin")
    os.makedirs(qdir, exist_ok=True)
    link = os.path.join(qdir, "litemiyu")
    if not os.path.lexists(link):
        os.symlink(shutil.which(qemu), link)
    path = os.path.join(where, "litemiyu")
    with open(path, "w") as out:
        out.write(f"#!/bin/sh\nexec '{link}' -cpu max -plugin '{plugin},text={tlo:#x}:{tlen:#x},ro={rlo:#x}:{rlen:#x},"
                  f"out={prefix}' '{os.path.realpath(binary)}' \"$@\"\n")
    os.chmod(path, 0o755)
    return path


def snap(prefix, pid, dest):
    """插件每 0.5 秒把累计的位图写进 `<prefix>.<进程号>`：等它再写一次，拷一份到 `dest`。"""
    time.sleep(1.2)
    src = f"{prefix}.{pid}"
    if pid is None or not os.path.exists(src):
        raise SystemExit(f"插件没写出位图（{src}）")
    shutil.copy(src, dest)
    return dest


# 一件没录成的（等回话超时、程序在模拟器里没了）换新目录重来，最多这么多遍（同 OR-1c 的走法）。本机录试的时候拟真剧本 80 轮
# 停住过几次，查出来是插件的写盘线程接了整个进程的信号、qemu 自己崩了（`covplug.c` 起线程那一处，已修）；重来留着兜别的
# 偶发的（等回话超时、程序在模拟器里没了），三遍都不成的报错停下，不拿录了一半的排。
TRIES = 3


def record(key, binary, root, plugin, qemu):
    """在 qemu 里录一件（[`SCENES`]），交回 {刻: 位图文件}。每一遍在 `root/try-<几>` 里（家目录、数据目录、临时目录都在它下面）；
    没录成的重来（[`TRIES`]），重来过的印出前几遍为什么没成。"""
    failed = []
    root = os.path.abspath(root)  # 起程序的地方换了工作目录，启动脚本的路径要是绝对的
    for attempt in range(1, TRIES + 1):
        try:
            got = record_once(key, binary, os.path.join(root, f"try-{attempt}"), plugin, qemu)
        except SystemExit as error:
            failed.append(f"第 {attempt} 遍：{str(error)[:300]}")
            print(f"{key} 第 {attempt} 遍没录成：{str(error)[:300]}", file=sys.stderr, flush=True)
            continue
        if failed:
            print(f"{key} 重来过（{'；'.join(failed)}），第 {attempt} 遍录成", file=sys.stderr, flush=True)
        return got
    raise SystemExit(f"第 3e 步 {key} 录了 {TRIES} 遍都没成：" + "；".join(failed))


def record_once(key, binary, root, plugin, qemu):
    """在 qemu 里录一件，录一遍（[`record`]）。"""
    os.makedirs(root, exist_ok=True)
    prefix = os.path.join(root, "cov")
    q = wrapper(root, binary, plugin, prefix, qemu)
    got = {}
    if key == "realuse":
        realuse.HOST = []
        args = SimpleNamespace(seed=1, turns=REALUSE_TURNS, every=REALUSE_EARLY, settle=1.0, token_scale=1.0, dump=None,
                               heaptrack=None, count=False, maps=None)
        place = os.path.join(root, "place")
        os.makedirs(place)
        seen = {}
        real_memory = realuse.memory

        def memory(prog, path):
            # 每个量点照旧量（交回原样），顺手记下程序的进程号；量点是第 1 轮和 [`REALUSE_EARLY`] 的倍数，第二个量点（第
            # REALUSE_EARLY 轮）拷一张早的位图，最后一轮量完再拷一张。
            seen["pid"] = prog
            seen["calls"] = seen.get("calls", 0) + 1
            got_back = real_memory(prog, path)
            if seen["calls"] == 2:
                got["拟真剧本 前 20 轮"] = snap(prefix, prog, os.path.join(root, "realuse-early.cov"))
            return got_back

        real_pump = pty_run.pump

        def first_pump(fd, seconds, *more):
            # `realuse.run` 起来以后只读 1 秒就要看到输入框；模拟器里起得慢（机器忙时几秒），头一次读等到画出输入框为止。
            pty_run.pump = real_pump
            out, end = b"", time.monotonic() + 600
            while realuse.measure.PROMPT not in out and time.monotonic() < end:
                began = time.monotonic()
                chunk = real_pump(fd, min(seconds, 1.0), *more)
                out += chunk
                if not chunk and time.monotonic() - began < 0.5:
                    break  # 伪终端那一头关了（程序没起来或者退了），不再等
            return out

        realuse.memory = memory
        pty_run.pump = first_pump
        try:
            realuse.run(q, args, place)
        finally:
            realuse.memory = real_memory
            pty_run.pump = real_pump
        got["拟真剧本"] = snap(prefix, seen.get("pid"), os.path.join(root, "realuse.cov"))
        return got
    if key in ("real", "kitty"):
        if key == "kitty":
            pty_run.TERMINAL = "kitty"  # 这一件在自己的进程里录（`order.py` 的活 `cov:kitty`），换掉只影响这一件
        # 真实用法那一路（`realwalk.py`，RL-2）：装了发行包的中文用户（同 `realzh`：XDG、HTTPS、先在 qemu 外面起一次说一轮再退），
        # 在 qemu 里照 22 步走，检查点各拍一张。
        import realwalk  # noqa: PLC0415
        work = realwalk.project(root)
        server = pace.Server(os.path.join(root, "certs"), work)
        env = walks.everyday_home(root, server.url, "http://127.0.0.1:9/api.json")
        env.update({"LANG": "zh_CN.UTF-8", "LANGUAGE": "zh_CN:zh", "SSL_CERT_FILE": server.trusted, "TMPDIR": os.path.join(root, "tmp")})
        os.makedirs(env["TMPDIR"], exist_ok=True)
        try:
            for _ in range(realwalk.PRIOR):
                pid, fd = pty_run.spawn([binary], env, cwd=work)
                try:
                    walks.wait_prompt(fd, 120)
                    pace.say(server, fd, pty_run.pump, "S3", timeout=300)
                    pty_run.pump(fd, 1.0)
                finally:
                    pty_run.kill(pid, fd)
            pid, fd = pty_run.spawn([q], env, cwd=work)
            try:
                walks.wait_prompt(fd, 600)
                prog = realuse.target_pid(pid, "litemiyu")

                names = dict(zip(SCENES["real"], SCENES[key]))

                def mark(name):
                    if names.get(name):
                        got[names[name]] = snap(prefix, prog, os.path.join(root, names[name].replace(" ", "-") + ".cov"))

                realwalk.run(server, fd, mark, slow=REAL_SLOW)
            finally:
                pty_run.kill(pid, fd)
        finally:
            server.close()
        return got
    if key == "pace":
        # 自检第二样（`selfcheck.pace_once`）那一路：起来、闲两秒，照真模型的节奏说一轮（`〔S3〕`），闲两秒，再打几个字、编辑、删空
        # （`bench/editing.py` 的 `few`），闲两秒。照真模型节奏出字、打字是每个人每一轮都走的路，别的场景没有一个真的盖住它
        # （协调人 2026-12-07 定加进来；第 3d 步那件走法照函数并进来试过，比各场景说的多，不对）。
        import editing  # noqa: PLC0415
        work = pace.project(root)
        server = pace.Server(os.path.join(root, "certs"), work)
        env = xdg_home(root, server)
        try:
            pid, fd = pty_run.spawn([q], env, cwd=work)
            try:
                walks.wait_prompt(fd, 600)
                prog = realuse.target_pid(pid, "litemiyu")
                pty_run.pump(fd, 2.0)
                pace.say(server, fd, pty_run.pump, "S3", timeout=900)
                pty_run.pump(fd, 2.0)
                editing.few(fd, pty_run.pump)
                pty_run.pump(fd, 2.0)
                got[SCENES["pace"][0]] = snap(prefix, prog, os.path.join(root, "pace.cov"))
            finally:
                pty_run.kill(pid, fd)
        finally:
            server.close()
        return got
    tmp = os.path.join(root, "tmp")
    os.makedirs(tmp, exist_ok=True)
    work = pace.project(root)
    fd = None
    if key == "en":
        server = walks.PlainServer(work)
        env = walks.everyday_home(root, server.url, server.catalog)

        def say(tag, timeout):
            walks.say_en(server, fd, tag, timeout=timeout)
    else:
        server = pace.Server(os.path.join(root, "certs"), work)
        env = xdg_home(root, server)

        def say(tag, timeout):
            pace.say(server, fd, pty_run.pump, tag, timeout=timeout)
    env["TMPDIR"] = tmp
    names = SCENES[key]
    typed = {"realzh": "你好", "en": "hello"}.get(key, "")
    try:
        if key != "old":
            # 先起几次（不经 qemu）：各说一轮就退，留下历史、几个旧会话、算好的配色，同用了一阵的人（RL-3：原来一次）。
            import realwalk  # noqa: PLC0415
            for _ in range(realwalk.PRIOR):
                pid, fd = pty_run.spawn([binary], env, cwd=work)
                try:
                    walks.wait_prompt(fd, 120)
                    say("S3", 300)
                    pty_run.pump(fd, 1.0)
                finally:
                    pty_run.kill(pid, fd)
        pid, fd = pty_run.spawn([q], env, cwd=work)
        try:
            if typed:
                # 起来就打字：程序还在起，字先进伪终端。
                os.write(fd, typed.encode())
            walks.wait_prompt(fd, 600)
            prog = realuse.target_pid(pid, "litemiyu")
            pty_run.pump(fd, IDLE if key == "old" else SETTLE)
            for _ in typed:
                os.write(fd, b"\x7f")
                pty_run.pump(fd, 0.05)
            if names[0]:
                got[names[0]] = snap(prefix, prog, os.path.join(root, "m0.cov"))
            say("S3", 900)
            pty_run.pump(fd, 2.0)
            if names[1]:
                got[names[1]] = snap(prefix, prog, os.path.join(root, "m1.cov"))
            say("S4", 1200)
            pty_run.pump(fd, 2.0)
            got[names[2]] = snap(prefix, prog, os.path.join(root, "m2.cov"))
        finally:
            pty_run.kill(pid, fd)
    finally:
        server.close()
    return got


def xdg_home(root, server):
    """录位图的数据目录（RL-3）：同装了发行包、配好、用了一阵的中文用户：XDG 的四个目录、`secrets.toml`、供应商走 HTTPS
    （`walks.everyday_home` 的配置：模型那一张表写了窗口、思考程度）。原来老场景、真模型节奏两件用 `LITEMIYU_HOME` 一个数据目录，
    真装的人不这样摆（帮手一百四十八查实测多出的片时找到：认那种目录的路径带进一片）。"""
    env = walks.everyday_home(root, server.url, server.url.rsplit("/v1", 1)[0] + "/api.json")
    env.update({"LANG": "zh_CN.UTF-8", "LANGUAGE": "zh_CN:zh", "SSL_CERT_FILE": server.trusted, "TMPDIR": os.path.join(root, "tmp")})
    os.makedirs(env["TMPDIR"], exist_ok=True)
    # 用了一阵的人常有的（RL-3，项目主人的真进程里这几样的代码都常驻着）：模型目录从（假的）网上取得到（上面的地址，HTTPS）、
    # 一个标准输入输出的 MCP 服务（`bench/fake_mcp.sh`）、一个技能、记忆的目录、一个自己建的预设（`walks.EVERYDAY_CONFIG`）。
    config = os.path.join(env["XDG_CONFIG_HOME"], "litemiyu")
    with open(os.path.join(config, "config.toml"), "a") as out:
        out.write(f"\n[mcp.bench]\ncommand = {json.dumps(['/bin/sh', fake_model.FAKE_MCP])}\n")
    data = os.path.join(env["XDG_DATA_HOME"], "litemiyu")
    files = {os.path.join(config, "skills", "notes", "SKILL.md"):
             "---\nname: notes\ndescription: Keeps short notes in a file.\n---\nWrite the note into notes.md.\n",
             os.path.join(data, "memory", "MEMORY.md"): "- [项目主人](owner.md) — 回答用中文\n",
             os.path.join(data, "memory", "owner.md"): "回答用中文。\n"}
    for path, text in files.items():
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as out:
            out.write(text)
    return env


# 真用时录下的场景（REC-1，2026-12-07 帮手一百四十八）：在真终端（kitty）、真模型、供应商走 HTTPS 的样子底下，在 qemu 里带
# `covplug.c` 跑第 2 遍那一份程序录的执行位图，换成函数名存进仓库（`tools/profiles/real/<场景>.txt`，一行一个修饰过的名字，
# `#` 开头的是说明），和哪一次链接无关。代码改了、名字对不上的照认得出的排，认不出几个印出来。为什么要它：项目主人真用时
# （HTTPS、一句话里五六轮工具）代码常驻 3848 kB，实验室的场景一个都没走到 HTTPS 那一整条路、多轮工具，清单区外面常驻 1.4 MB。
PROFILES = os.path.join(HERE, "profiles", "real")
REAL_WEIGHT = 5.0


def profiles():
    """{场景名: [函数名…]}：[`PROFILES`] 里每一份。"""
    out = {}
    if os.path.isdir(PROFILES):
        for f in sorted(os.listdir(PROFILES)):
            if f.endswith(".txt"):
                with open(os.path.join(PROFILES, f)) as lines:
                    out["真用 " + f[:-4]] = [x.strip() for x in lines if x.strip() and not x.startswith("#")]
    return out


def load_cov(path):
    """插件的位图（COV1）：交回 ((代码起点, 长, 位图), (只读起点, 长, 位图))。"""
    with open(path, "rb") as f:
        b = f.read()
    if b[:4] != b"COV1":
        raise SystemExit(f"不是 covplug 的位图：{path}")
    tlo, tlen, rlo, rlen = (int.from_bytes(b[4 + 8 * i:12 + 8 * i], "little") for i in range(4))
    nt, nr = (tlen + 7) // 8, (rlen + 7) // 8
    if len(b) < 36 + nt + nr:
        raise SystemExit(f"位图不全：{path}")
    return (tlo, tlen, b[36:36 + nt]), (rlo, rlen, b[36 + nt:36 + nt + nr])


def runs_of(seg):
    """位图里置位的一段段 [起, 止)（地址），照地址。"""
    lo, n, bm = seg
    out, start = [], None
    for i, byte in enumerate(bm):
        if (byte == 0xFF and start is not None) or (byte == 0 and start is None):
            continue
        for k in range(8):
            on = byte >> k & 1
            if on and start is None:
                start = lo + i * 8 + k
            elif not on and start is not None:
                out.append((start, lo + i * 8 + k))
                start = None
    if start is not None:
        out.append((start, lo + n))
    return out


# ---------------------------------------------------------------- 模型


def text_shift(binary):
    """代码段的虚拟地址减文件里的偏移（[`FOLIO`] 及以上的片照文件偏移数）。"""
    for line in subprocess.run(["readelf", "-lW", binary], check=True, capture_output=True, text=True).stdout.splitlines():
        f = line.split()
        if f and f[0] == "LOAD" and "".join(f[6:-1]) == "RE":
            return int(f[2], 16) - int(f[1], 16)
    return 0


def count_blocks(ranges, g, shift):
    """照起点排好、并过的几段 [(起, 止)]（地址）在 `g` 字节一片下碰几片；`g` ≥ [`FOLIO`] 的照文件偏移（地址减 `shift`）分片。"""
    sh = shift if g >= FOLIO else 0
    last, count = -1, 0
    for a, b in ranges:
        lo, hi = max((a - sh) // g, last + 1), (b - 1 - sh) // g
        if hi >= lo:
            count += hi - lo + 1
            last = hi
    return count


def text_symbols(binary, nm, unique=True):
    """代码段里的函数 [(起, 长, 名字)]，照地址、再照名字；`unique` 的同一个名字只留地址最小的那个（链接器的清单照名字认）。"""
    rows = []
    out = subprocess.run([nm, "--defined-only", "-S", binary], check=True, capture_output=True, text=True).stdout
    for line in out.splitlines():
        f = line.split()
        if len(f) == 4 and f[2] in "tTwW":
            rows.append((int(f[0], 16), int(f[1], 16), f[3]))
        elif len(f) == 3 and f[1] in "tTwW":
            # 没有长度的（汇编里的别名，`__memcpy_fwd` 这类）：清单里有它的名字，链接器照它排它所在的段，模型也要认得
            rows.append((int(f[0], 16), 0, f[2]))
    rows.sort()
    if not unique:
        return rows
    seen, keep = set(), []
    for row in rows:
        if row[2] not in seen:
            seen.add(row[2])
            keep.append(row)
    return keep


def merged(ranges, gap):
    """[(起, 止)] 照起点排好、空出来不到 `gap` 的并成一段。"""
    out = []
    for a, b in sorted(ranges):
        if out and a - out[-1][1] < gap:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return [tuple(r) for r in out]


def text_sections(map_file):
    """链接地图里 `.text` 那个输出段：交回 (输出段的起点, [(输入段的起点, 大小, 对齐)…] 照起点排)。lld 的地图一行一个输入段（带
    「文件:(段名)」）；段里的符号名是去掉修饰的，不拿来认，函数归哪个输入段照地址认（[`Model`]）。"""
    pattern = re.compile(r"^\s*([0-9a-f]+)\s+[0-9a-f]+\s+([0-9a-f]+)\s+(\d+)( +)(\S.*)$")
    start, secs, inside = None, [], False
    with open(map_file, errors="replace") as lines:
        for raw in lines:
            m = pattern.match(raw)
            if not m:
                continue
            addr, size, align, indent, rest = int(m.group(1), 16), int(m.group(2), 16), int(m.group(3)), len(m.group(4)), m.group(5)
            if indent <= 2:
                inside = rest.strip() == ".text"
                if inside:
                    start = addr
                continue
            if inside and ":(" in rest and size:
                secs.append((addr, size, max(align, 1)))
    if start is None:
        raise SystemExit(f"链接地图 {map_file} 里没有 .text")
    return start, sorted(secs)


class Model:
    """一份程序的函数和各场景碰到的（逐字节的照函数里的偏移，照函数算的照热的那一段整段）。

    摆法（[`place`]）：给了第 2 遍的链接地图的，照输入段摆（每个函数在哪个输入段、段多大、对齐多少，同一个段里的几个符号跟着段走，
    起点是 `.text` 的起点，`text_start` 另给的用它）；没给的照函数的长度对齐到 16 字节、起点是第一个函数（2026-12-06 以前的摆法，
    和真链出来的地址差 -12～+13 kB、起点差 3.7 kB）。"""

    def __init__(self, binary, nm, map_file=None, text_start=None):
        self.syms = text_symbols(binary, nm)
        self.fshift = text_shift(binary)
        self.starts = [s for s, _z, _n in self.syms]
        self.index = {n: i for i, (_s, _z, n) in enumerate(self.syms)}
        self.span = [max(16, (z + 15) // 16 * 16) for _s, z, _n in self.syms]
        self.base = self.starts[0] if self.starts else 0
        self.sec = None
        if map_file:
            start, secs = text_sections(map_file)
            self.base = start
            self.secs = [(z, al) for _a, z, al in secs]
            begins = [a for a, _z, _al in secs]
            # 同名的几个函数（C 库里各文件自己的 static 函数，`dummy`、`start` 这类）：清单照名字认，链接器把同名的几个段一起排到
            # 那个位置；模型的符号表同名只留了一个，另几个的段跟着它摆（[`place`]），不然它们被当成清单外的接在最后，后面的地址
            # 全差几十到几百字节（2026-12-07 fin11 的基线上量到的）。
            kept = {a for a, _z, _n in self.syms}
            self.dups = {}
            for addr, _z, name in text_symbols(binary, nm, unique=False):
                if addr not in kept and name in self.index:
                    k = bisect.bisect_right(begins, addr) - 1
                    if k >= 0 and addr < begins[k] + secs[k][1]:
                        self.dups.setdefault(self.index[name], []).append(k)
            self.sec = []
            for addr, _z, _n in self.syms:
                k = bisect.bisect_right(begins, addr) - 1
                inside = k >= 0 and addr < begins[k] + secs[k][1]
                self.sec.append((k, addr - begins[k]) if inside else None)
            first = {}
            for i, got in enumerate(self.sec):
                if got is not None:
                    first.setdefault(got[0], i)
            # 快算法（[`Units`]）用的长度：一个输入段的第一个符号占整个段（对齐到段的对齐），同段别的符号占 0。
            for i, got in enumerate(self.sec):
                if got is not None:
                    size, align = self.secs[got[0]]
                    self.span[i] = -(-size // align) * align if first[got[0]] == i else 0
        if text_start is not None:
            self.base = text_start
        self.scenes = {}  # 名字 → (权重, {下标: [(偏移起, 偏移止)]})

    def place(self, order, at=None):
        """照 `order`（下标）一个接一个摆，交回 {下标: 地址}。"""
        at = self.base if at is None else at
        where, placed = {}, {}
        dups = getattr(self, "dups", {})
        for i in order:
            got = self.sec[i] if self.sec else None
            if got is None:
                where[i] = at
                at += self.span[i]
                continue
            sid, off = got
            for k in [sid] + dups.get(i, []):
                if k not in placed:
                    size, align = self.secs[k]
                    at = -(-at // align) * align
                    placed[k] = at
                    at += size
            where[i] = placed[sid] + off
        return where

    def add_union(self, name, names):
        """把 `names` 里这个场景还没有的函数（照函数算，热的那一段整段）并进场景 `name`。交回并进来几个。"""
        _w, per = self.scenes[name]
        added = 0
        for n in sorted(names):
            i = self.index.get(n)
            if i is not None and i not in per:
                per[i] = [(0, max(self.syms[i][1], 1))]
                added += 1
        return added

    def add_exact(self, name, weight, text):
        per = {}
        for a, b in runs_of(text):
            i = bisect.bisect_right(self.starts, a) - 1
            if i < 0:
                a, i = self.starts[0], 0
            while a < b and i < len(self.syms):
                s = self.starts[i]
                end = min(b, self.starts[i + 1] if i + 1 < len(self.syms) else b)
                if a < end:
                    # 函数的长度以外、下一个函数以前的字节（对齐的空隙，执行不到）照函数的末尾算。
                    per.setdefault(i, []).append((min(a - s, self.span[i] - 1), min(end - s, self.span[i])))
                a = max(a, end)
                i += 1
        self.scenes[name] = (weight, {i: merged(r, 1) for i, r in per.items()})

    def add_names(self, name, weight, names):
        per = {}
        for n in sorted(names):
            i = self.index.get(n)
            if i is not None:
                per[i] = [(0, max(self.syms[i][1], 1))]
        self.scenes[name] = (weight, per)

    def scored(self):
        return sorted(n for n, (w, _p) in self.scenes.items() if w > 0)

    def blocks(self, order, names=None):
        """照 `order`（下标，没列的照地址接在后面）摆，交回 {片: {场景: 碰的片数}}。慢的一份，量开头和结果、核对快的一份用。"""
        have = set(order)
        full = list(order) + [i for i in range(len(self.syms)) if i not in have]
        where = self.place(full)
        out = {g: {} for g in GRANULES}
        for name in sorted(self.scenes if names is None else names):
            per = self.scenes[name][1]
            ranges = merged([(where[i] + a, where[i] + b) for i, rs in per.items() for a, b in rs], MERGE)
            for g in GRANULES:
                out[g][name] = count_blocks(ranges, g, self.fshift)
        return out


def objective(scenes, weight, res, base):
    """交回 (合起来的分, 跨片大小的目标, 超出允许的片数)：见开头「目标和约束」。原来那一份的目标 = 片的种数。"""
    tot, over = 0.0, 0
    for g in SCORED:
        num = sum(res[g][n] * weight[n] for n in scenes)
        den = sum(base[g][n] * weight[n] for n in scenes) or 1
        tot += WEIGHT[g] * num / den
        over += sum(max(0, res[g][n] - base[g][n] - allow(n, g)) for n in scenes)
    return tot + PENALTY * over, tot, over


def allow(name, g):
    """场景 `name` 在 `g` 字节一片下最多比原来多几片（LG-1 照切段改过；只用在 [`SCORED`] 那两档）：闲着的、真实用法的检查点、
    真用的场景（[`STRICT`]）在常驻的粒度 16 kB 上一段都不许多，4 kB 上照字节不多于 16 kB；别的照字节不多于 [`CAP`]、至少一片。
    RL-2 以前是「64 kB 及以上一片都不许多、更细的照字节不多于 64 kB」：那时常驻的粒度是 64 kB 的预映射，更细的档上几百字节的漂移会把
    整份排法退掉（P6c 第五条）；切段以后 16 kB 就是常驻的粒度，P6c 以后模型和真链的地址也一字节不差了，照常驻的粒度守。"""
    if name in STRICT or name.startswith("真用 "):
        return 0 if g >= 16384 else 16384 // g
    return max(1, CAP // g)


class Units:
    """搜索时的快算法：开头、每一组（连同接在组里函数后面的本机才录到的）、剩下的各是一块，块里的先后不变；各场景在一块里碰到的
    几段预先算好（块内的偏移，空隙不到 [`MERGE`] 的并起来）。挪组只换块的先后，算一次是「块数 × 每块的场景数」。"""

    def __init__(self, model, scenes, head, groups, after, tail):
        self.scenes = scenes
        self.fshift = model.fshift
        self.lead = self.unit(model, scenes, head, after)
        self.groups = {g: self.unit(model, scenes, members, after) for g, members in groups.items()}
        self.tail = self.unit(model, scenes, tail, {})

    @staticmethod
    def unit(model, scenes, members, after):
        at, seq, per = 0, [], {}
        for i in members:
            for j in [i] + after.get(i, []):
                seq.append(j)
                for name in scenes:
                    rs = model.scenes[name][1].get(j)
                    if rs:
                        per.setdefault(name, []).extend((at + a, at + b) for a, b in rs)
                at += model.span[j]
        return SimpleNamespace(seq=seq, length=at, per=sorted((n, merged(r, MERGE)) for n, r in per.items()))

    def blocks(self, base, gorder):
        last = {(n, g): -1 for n in self.scenes for g in GRANULES}
        count = dict.fromkeys(last, 0)
        at = base
        for u in [self.lead] + [self.groups[g] for g in gorder] + [self.tail]:
            for name, rs in u.per:
                for g in GRANULES:
                    k = (name, g)
                    lt, c = last[k], 0
                    sh = at - (self.fshift if g >= FOLIO else 0)
                    for a, b in rs:
                        lo, hi = (sh + a) // g, (sh + b - 1) // g
                        if lo <= lt:
                            lo = lt + 1
                        if hi >= lo:
                            c += hi - lo + 1
                            lt = hi
                    last[k] = lt
                    count[k] += c
            at += u.length
        return {g: {n: count[(n, g)] for n in self.scenes} for g in GRANULES}

    def sequence(self, gorder):
        out = list(self.lead.seq)
        for g in gorder:
            out += self.groups[g].seq
        return out + self.tail.seq


def search(model, baseline, head, pinned):
    """`baseline`：原来的清单（下标）；`head`：开头照原样的（下标，照先后）；`pinned`：本机才录到的（下标），接在原来的邻居后面。
    交回 (新的先后（下标，全部函数）, 记下来的数)。"""
    scenes = model.scored()
    weight = {n: model.scenes[n][0] for n in scenes}
    fixed = set(head) | set(pinned)
    use = {}
    for name in scenes:
        for i in model.scenes[name][1]:
            if i not in fixed:
                use.setdefault(i, set()).add(name)
    order_pos = {i: k for k, i in enumerate(baseline)}
    # 组里的函数照原来清单里的先后（不在原来清单里的照地址接在后面）
    groups = {}
    for i in sorted(use, key=lambda i: (order_pos.get(i, len(order_pos)), i)):
        groups.setdefault(tuple(sorted(use[i])), []).append(i)
    placed = set(head) | {i for members in groups.values() for i in members}
    # 本机才录到的接在原来清单里它前一个排进来的邻居（开头的、组里的）后面；前面没有排进来的接在最前面（开头就是原来清单的最前面
    # 几层，实际上没有）。
    after, front = {}, []
    for i in sorted(pinned, key=lambda i: (order_pos.get(i, len(order_pos)), i)):
        k = order_pos.get(i)
        prev = next((baseline[j] for j in range(k - 1, -1, -1) if baseline[j] in placed), None) if k is not None else None
        if prev is None:
            front.append(i)
        else:
            after.setdefault(prev, []).append(i)
    taken = placed | set(pinned)
    tail = [i for i in baseline if i not in taken]
    taken |= set(tail)
    tail += [i for i in range(len(model.syms)) if i not in taken]
    units = Units(model, scenes, front + list(head), groups, after, tail)

    # 两个起点各搜一遍（[`STARTS`]），取照慢算法重算分最低的。原来的「嵌套」「原来的先后」两个起点 2026-12-07 换成「真实先后」：
    # 原来的规则下它们总守不住「哪个场景都不许多一片以上」，只剩「照原样」能用，大的挪动全被挡住（RL-1）。
    # 「真实先后」（RL-2）：组照「用到它的场景里在 [`CHAIN`] 上最早的那一个」排（真实使用里头一次走到它的先后），同一层照组在原来
    # 清单里最靠前的位置排（离原来近，邻居不乱）；只有各功能用到的组排在后面，也照原来的位置。
    links = chain(scenes)
    level = {g: next((k for k, name in enumerate(links) if name in g), len(links)) for g in groups}
    first = {g: min(order_pos.get(i, len(order_pos)) for i in groups[g]) for g in groups}
    starts = {"真实先后": (units, sorted(groups, key=lambda g: (level[g], first[g], g)))}
    # 第三个起点「照原样」（协调人 2026-12-06 选的 B）：就是原来的清单。原来清单里挨着、用到它的场景集合一样的一串函数是一块（没有
    # 场景用到的也成串，留在原处当块），本机才录到的照旧跟着前一个邻居；挪的是这些块。一步都不接受时排出来的就是原来的清单。
    runs, keys = {}, []
    for i in baseline:
        if i in fixed:
            continue
        sig = tuple(sorted(use.get(i, ())))
        if not keys or keys[-1][0] != sig:
            keys.append((sig, len(keys)))
        runs.setdefault(keys[-1], []).append(i)
    in_runs = set(head) | {i for members in runs.values() for i in members}
    after_b = {}
    for i in sorted(pinned, key=lambda i: (order_pos.get(i, len(order_pos)), i)):
        k = order_pos.get(i)
        prev = next((baseline[j] for j in range(k - 1, -1, -1) if baseline[j] in in_runs), None) if k is not None else None
        if prev is not None:
            after_b.setdefault(prev, []).append(i)
    taken_b = in_runs | {j for js in after_b.values() for j in js}
    tail_b = [i for i in range(len(model.syms)) if i not in taken_b and i not in set(front)]
    units_b = Units(model, scenes, front + list(head), runs, after_b, tail_b)
    starts["照原样"] = (units_b, list(keys))

    # 守住（同开头「目标和约束」那一句）：每一个进目标的场景、每一种片的大小下，都不超出 [`allow`]。搜索时照快算法比，
    # 比的底是快算法算的原来的清单（「照原样」那一份一步不挪时就是它），快、慢两种算法的差不会算成多出的片。
    base = model.blocks(baseline, scenes)
    fast_base = units_b.blocks(model.base, list(keys))
    tried = {}
    for name in STARTS:
        here, gorder = starts[name]
        if name in EXACT_STARTS:
            # 照慢算法（照输入段对齐摆，和真链的差几百字节）一步一步比：快算法挪块时对不上对齐的空隙，在「一片都不许多」的
            # 起点上搜出来的照慢算法一核对多出几十处（2026-12-06 fin8 的输入：快算法 0 处、慢算法 21 处）。
            def score(order, here=here):
                return objective(scenes, weight, model.blocks(here.sequence(order), scenes), base)
        else:
            def score(order, here=here):
                return objective(scenes, weight, here.blocks(model.base, order), fast_base)
        start = best = score(gorder)
        rng = random.Random(SEED)

        def checked(order, here=here):
            return objective(scenes, weight, model.blocks(here.sequence(order), scenes), base)

        # 快算法的起点：一路上每 [`CHECK_EVERY`] 步照慢算法核一次，留下慢算法核过、守得住约束里分最低的那一份（RL-3）。原来只核
        # 最后一份：2026-12-07 主线 `0527847` 那一次「真实先后」搜完照慢算法多出 1 处，整份不用、退回「照原样」，起来多常驻 3～4 片
        # （同样的工具、帮手一百四十八那一次没有多出，排出来起来 676 kB；主线那一次 804～864 kB）。
        keep = None if name in EXACT_STARTS else (checked(gorder), list(gorder))
        for step in range(STEPS if len(gorder) > 1 else 0):
            a, b = rng.randrange(len(gorder)), rng.randrange(len(gorder))
            if a == b:
                continue
            cand = gorder[:]
            g = cand.pop(a)
            cand.insert(b if b < a else b - 1, g)
            sc = score(cand)
            if sc[0] < best[0]:
                gorder, best = cand, sc
            if keep is not None and step % CHECK_EVERY == CHECK_EVERY - 1:
                now = checked(gorder)
                if now[0] < keep[0][0]:
                    keep = (now, list(gorder))
        # 每个起点搜完的那一份照慢算法（[`Model.place`]，照输入段对齐摆）重算分和多出的片，照重算的挑。
        exact = checked(gorder)
        if keep is not None and keep[0][0] < exact[0]:
            exact, gorder = keep
        tried[name] = (exact, start, gorder, best, here)
    chosen = min(STARTS, key=lambda name: (tried[name][0][0], STARTS.index(name)))
    best, start, gorder, _fast, units = tried[chosen]
    numbers = {"groups": len(groups), "pinned": len(pinned), "head": len(head), "chosen": chosen,
               "starts": {name: {"start": round(tried[name][1][1], 4), "objective": round(tried[name][0][1], 4),
                                 "over": tried[name][0][2], "fast_objective": round(tried[name][3][1], 4)}
                          for name in STARTS}}
    if best[2]:
        # 两个起点都守不住硬约束：不用这一次的排法，清单照第 2～3d 步的（目标 = 片的种数，多出的 0 处）。
        final = list(baseline) + [i for i in range(len(model.syms)) if i not in set(baseline)]
        numbers.update({"fallback": True, "start": round(start[1], 4), "objective": float(sum(WEIGHT.values())), "over": 0,
                        "base": model.blocks(baseline), "new": model.blocks(baseline)})
        return final, numbers
    final = units.sequence(gorder)
    res = model.blocks(final)
    numbers.update({"fallback": False, "start": round(start[1], 4), "objective": round(best[1], 4), "over": best[2],
                    "base": model.blocks(baseline), "new": res})
    return final, numbers


# ---------------------------------------------------------------- 只读数据


def rodata_order(map_file, covs, idle_first, hot):
    """只读数据（开头「只读数据」）：交回 (输入段的名字照先后, 说明)。"""
    secs = rodata.sections(map_file)
    starts = [a for a, _z, _n in secs]
    use = {}
    for name in CHAIN:
        if name not in covs:
            continue
        _t, ro = load_cov(covs[name])
        for a, b in runs_of(ro):
            i = max(bisect.bisect_right(starts, a) - 1, 0)
            while i < len(secs) and secs[i][0] < b:
                if secs[i][0] + secs[i][1] > a:
                    use.setdefault(secs[i][2], set()).add(name)
                i += 1
    out, have = [], set()
    for n in idle_first:
        if n not in have:
            out.append(n)
            have.add(n)
    fixed = len(out)
    level = {n: next(k for k, name in enumerate(CHAIN) if name in sig) for n, sig in use.items()
             if n not in have and not n.startswith("<")}
    for k in range(len(CHAIN)):
        groups = {}
        for n in sorted(x for x, lv in level.items() if lv == k):
            groups.setdefault(tuple(sorted(use[n])), []).append(n)
        if not groups:
            continue
        left = sorted(groups)
        cur = max(left, key=lambda g: (len(g), len(groups[g]), g))
        while True:
            for n in groups[cur]:
                out.append(n)
                have.add(n)
            left.remove(cur)
            if not left:
                break
            last = set(cur)
            cur = max(left, key=lambda g: (len(set(g) & last) / len(set(g) | last), len(g), len(groups[g]), g))
    nested = len(out) - fixed
    out += [n for n in hot if n not in have]
    return out, (f"只读数据：空闲读到的 {fixed} 个照原样在最前，位图里读过的 {nested} 个一层层往外排，原来排法里剩下的 "
                 f"{len(out) - fixed - nested} 个接在后面")


# ---------------------------------------------------------------- 第 3e 步


def table(numbers, scenes):
    """搜索前后各场景碰的片（kB，原来→排过）：印给人看的一张表。"""
    rows = ["| 场景 | " + " | ".join(f"{g // 1024} kB 片" for g in GRANULES) + " |", "|---|" + "---:|" * len(GRANULES)]
    for n in scenes:
        cells = [f"{numbers['base'][g][n] * g // 1024}→{numbers['new'][g][n] * g // 1024}" for g in GRANULES]
        rows.append(f"| {n} | " + " | ".join(cells) + " |")
    return "\n".join(rows)


def settings_module(binary, nm):
    """设置页模块（[`SETTINGS_MODULE`]）的函数：{修饰过的名字（同清单）: 下一级模块名}。"""
    plain = subprocess.run([nm, "--defined-only", "--no-sort", binary], check=True, capture_output=True, text=True).stdout.splitlines()
    shown = subprocess.run([nm, "--defined-only", "--no-sort", "-C", binary], check=True, capture_output=True, text=True).stdout.splitlines()
    out = {}
    for a, b in zip(plain, shown):
        fa, fb = a.split(None, 2), b.split(None, 2)
        if len(fa) == 3 and len(fb) == 3 and fa[1] in "tTwW" and SETTINGS_MODULE in fb[2]:
            out[fa[2]] = fb[2].split(SETTINGS_MODULE, 1)[1].split("::", 1)[0]
    return out


def native_sets(segments, parts, walked):
    """[`NATIVE_INTO`]：{位图场景: 同一个场景别的录法录到的函数名}。"""
    out = {}
    for source, scenes in NATIVE_INTO:
        kind, key = source.split(":", 1)
        if kind == "段":
            names = set(segments.get(key, ()))
        elif kind == "层":
            names = {n for layer, members in parts if layer == key for n in members}
        else:
            names = {n for _l, n in (walked.get(key) or {}).get("hits", ())}
        for scene in scenes:
            out.setdefault(scene, set()).update(names)
    return out


def build_model(binary, map_file, parts, walked, segments, covs, nm, text_start=None):
    """第 3e 步的模型：位图场景（并上同场景本机录到的）、各功能那几段、设置页那个进程（权重 0）。交回 (模型, 各场景并进来几个,
    设置页那个进程的函数名)。[`arrange`] 和最后一遍链完以后照真地址的核对（[`real_check`]）用同一个。"""
    model = Model(binary, nm, map_file, text_start)
    for name in sorted(covs):
        text, _ro = load_cov(covs[name])
        model.add_exact(name, TIER.get(name, HEAVY), text)
    # 真用时录下的（[`PROFILES`]，REC-1）：照函数名认，权重最高、守得最严。
    for name, names in sorted(profiles().items()):
        # 照去掉 crate 哈希的名字对到这一份程序上（LG-1，`bbsplit.translate`：换源码以后 crate 的哈希会变）。
        here = bbsplit.translate(names, list(model.index))
        names = [here.get(n, n) for n in names]
        model.add_names(name, REAL_WEIGHT, names)
        missing = sum(1 for n in names if n not in model.index)
        if missing:
            print(f"第 3e 步：真用的场景「{name}」{len(names)} 个函数里 {missing} 个在这一份程序里认不出（代码改过、名字变了），照认得出的排",
                  file=sys.stderr, flush=True)
    # 位图只记得到模拟器里走的路；同一个场景在本机跑时另走的路（看时机、看 CPU 的分支，`getaddrinfo` 那一路、shell 输出那一路、
    # 冷的部分）别的录法录到了，照函数并进来（[`NATIVE_INTO`]）。不并的话它们被当成别的场景的函数搬走，实测多出片来（P6c「根因」）。
    unions = {}
    for scene, names in sorted(native_sets(segments, parts, walked).items()):
        if scene in model.scenes:
            unions[scene] = model.add_union(scene, names)
    for name in sorted(segments):
        if name not in EXCLUDED:
            model.add_names(name, LIGHT, segments[name])
    features = set()
    for key in sorted(walked):
        hits = {n for _l, n in (walked[key] or {}).get("hits", ())}
        if key.startswith("f-"):
            features |= hits
        elif key in WALK_SCENES:
            model.add_names(WALK_SCENES[key], LIGHT, hits)
    if features:
        model.add_names("各功能（走法）", LIGHT, features)
    # 设置页那个进程单列、权重 0：只印它碰几片，不进目标。
    settings = set()
    for key in walks.SETTINGS_PROCESS:
        settings |= {n for _l, n in (walked.get(key) or {}).get("hits", ())}
    if settings:
        model.add_names("设置页那个进程（不进目标）", 0.0, settings)
    return model, unions, settings


def real_blocks(model, unstripped, nm):
    """照一份真链出来的程序（不去符号的）里每个函数的地址，数模型里各场景碰的片：{片: {场景: 片数}}，和认不出的函数个数。"""
    where = {n: a for a, _z, n in text_symbols(unstripped, nm)}
    shift = text_shift(unstripped)
    out, missing = {g: {} for g in GRANULES}, 0
    for name in sorted(model.scenes):
        ranges = []
        for i, rs in model.scenes[name][1].items():
            a0 = where.get(model.syms[i][2])
            if a0 is None:
                missing += 1
                continue
            ranges += [(a0 + a, a0 + b) for a, b in rs]
        ranges = merged(ranges, MERGE)
        for g in GRANULES:
            out[g][name] = count_blocks(ranges, g, shift)
    return out, missing


def real_check(work, final_unstripped, base_unstripped, nm):
    """最后一遍链完以后的核对（协调人 2026-12-06 定：硬约束要在成品上守，不只在模型里守）：照 `work/layout-input/` 存下的输入建模型，
    数新排法的成品和基线（同一份 hot.ld、照第 2～3d 步的清单链的那一份）各场景碰的片；任何一个进目标的场景、任何一种片下新的比
    基线超出 [`allow`] 的列出来。交回 (多出的 [(场景, 片的大小, 基线, 新)], 记下来的数)。"""
    here = os.path.join(work, "layout-input")
    with open(os.path.join(here, "input.json")) as f:
        data = json.load(f)
    with open(os.path.join(work, "walks.json")) as f:
        walked = json.load(f)
    covs = {m: os.path.join(work, "cov", m.replace(" ", "-") + ".cov") for ms in SCENES.values() for m in ms if m}
    map_file = os.path.join(here, "link.map")
    model, _u, _s = build_model(os.path.join(here, "litemiyu"), map_file if os.path.exists(map_file) else None, data["parts"],
                                walked, {k: set(v) for k, v in data["segments"].items()}, covs, nm)
    new, miss_new = real_blocks(model, final_unstripped, nm)
    base, miss_base = real_blocks(model, base_unstripped, nm)
    over = [(n, g, base[g][n], new[g][n]) for g in SCORED for n in model.scored()
            if new[g][n] > base[g][n] + allow(n, g)]
    return over, {"base": {str(g): base[g] for g in GRANULES}, "new": {str(g): new[g] for g in GRANULES},
                  "missing": [miss_base, miss_new]}


def arrange(binary, map_file, order, parts, walked, segments, covs, idle_first, hot, nm, text_start=None):
    """`order.py` 第 3e 步：交回 (新的清单, 新的只读数据的先后, 说明, 记下来的数)。

    `binary`、`map_file`：录位图的那一份程序（第 2 遍）和它的链接地图；`order`、`parts`：第 2～3d 步排好的清单和各层；`walked`：
    第 3d 步各件走法录到的；`segments`：第 2 步模拟器各段执行过的函数 {段名: 名字的集合}；`covs`：[`record`] 录的 {刻: 位图}；
    `idle_first`：空闲时读的只读输入段（照原样在最前）；`hot`：原来那份只读数据的排法；`text_start`：最后一遍 `.text` 的起点
    （[`Model`]，不给的照第 2 遍的）。"""
    model, unions, settings = build_model(binary, map_file, parts, walked, segments, covs, nm, text_start)
    baseline = [model.index[n] for n in order if n in model.index]
    head = list(dict.fromkeys(model.index[n] for layer, names in parts if layer in HEAD_LAYERS for n in names
                              if n in model.index))
    native = set()
    for layer, names in parts:
        if layer.startswith("本机那一段"):
            native.update(names)
    for key in NATIVE_WALKS:
        native.update(n for _l, n in (walked.get(key) or {}).get("hits", ()))
    covered = {i for n in model.scored() for i in model.scenes[n][1]}
    pinned = sorted({model.index[n] for n in native if n in model.index} - covered - set(head))
    mark = time.monotonic()
    final, numbers = search(model, baseline, head, pinned)
    numbers["seconds"] = round(time.monotonic() - mark, 1)
    numbers["unions"] = unions
    # 清单只收原来清单里有的、场景碰到的；别的（没碰到、原来也不在清单里的）留给链接器照默认的排。
    keep = set(order) | {model.syms[i][2] for n in model.scored() for i in model.scenes[n][1]}
    names = [model.syms[i][2] for i in final if model.syms[i][2] in keep]
    names += [n for n in order if n not in model.index]  # 这一份程序里认不出的名字原样留在最后（链接器不认的不起作用）
    if map_file:
        new_hot, ro_note = rodata_order(map_file, covs, idle_first, hot)
    else:
        new_hot, ro_note = hot, "没有链接地图，只读数据照原来的排"
    scenes = sorted(model.scenes)
    numbers["table"] = table(numbers, scenes)
    numbers["executed_kb"] = {n: round(sum(b - a for rs in model.scenes[n][1].values() for a, b in rs) / 1024, 1)
                              for n in scenes}
    module = settings_module(binary, nm)
    # 对话场景执行过的设置页模块的函数，照下一级模块数个数（{刻: {模块: 个数}}）。
    numbers["settings_in_dialogue"] = {}
    for n in sorted(covs):
        got = {}
        for i in model.scenes[n][1]:
            sub = module.get(model.syms[i][2])
            if sub is not None:
                got[sub] = got.get(sub, 0) + 1
        numbers["settings_in_dialogue"][n] = dict(sorted(got.items()))
    tries = "；".join(f"从「{n}」起 {v['start']} → {v['objective']}、超出允许的 {v['over']} 处" for n, v in numbers["starts"].items())
    pick = ("两个起点都守不住约束（[`allow`]），这一次不用新的排法，清单照第 2～3d 步的" if numbers["fallback"]
            else f"用从「{numbers['chosen']}」起的那一份")
    note = (f"{numbers['groups']} 组、每个起点 {STEPS} 步、{numbers['seconds']} 秒；跨片大小的目标（原来 = {sum(WEIGHT.values()):g}）{tries}；"
            f"{pick}；开头固定 {numbers['head']} 个、"
            f"本机才录到的 {numbers['pinned']} 个照原来的邻居放；清单 {len(order)} → {len(names)} 个名字；{ro_note}")
    numbers["base"] = {str(g): v for g, v in numbers["base"].items()}
    numbers["new"] = {str(g): v for g, v in numbers["new"].items()}
    return names, new_hot, note, numbers


# ---------------------------------------------------------------- 单独重排


def save_inputs(where, binary, map_file, order, parts, segments, idle_first, hot):
    """第 3e 步的输入存进 `where`（[`replay`] 照它重排）：录位图的那一份程序、它的链接地图、排之前的清单、各层、各段执行过的函数、
    空闲读到的只读输入段、原来那份只读数据的排法。走法录到的、位图在 `where` 的上一层（`walks.json`、`cov/`）。"""
    shutil.rmtree(where, ignore_errors=True)
    os.makedirs(where)
    shutil.copy(binary, os.path.join(where, "litemiyu"))
    if map_file:
        shutil.copy(map_file, os.path.join(where, "link.map"))
    with open(os.path.join(where, "input.json"), "w") as out:
        json.dump({"order": order, "parts": parts, "segments": {k: sorted(v) for k, v in sorted(segments.items())},
                   "idle_first": idle_first, "hot": hot}, out, ensure_ascii=False)


def replay(work, nm="nm"):
    """照 `work`（`target/order`）里存下的输入重排一遍（[`save_inputs`]），交回 (清单, 只读数据的先后, 说明)。"""
    here = os.path.join(work, "layout-input")
    with open(os.path.join(here, "input.json")) as f:
        data = json.load(f)
    with open(os.path.join(work, "walks.json")) as f:
        walked = json.load(f)
    covs = {}
    for key in SCENES:
        for moment in SCENES[key]:
            if moment:
                covs[moment] = os.path.join(work, "cov", moment.replace(" ", "-") + ".cov")
    map_file = os.path.join(here, "link.map")
    # 起点同 `order.py`：基线那一份（`layout-base/`）里清单第一个函数的真地址
    text_start = None
    base = os.path.join(work, "layout-base", "litemiyu")
    if os.path.exists(base):
        at = {n: a for a, _z, n in text_symbols(base, nm, unique=False)}
        text_start = next((at[n] for n in data["order"] if n in at), None)
    names, hot, note, numbers = arrange(os.path.join(here, "litemiyu"), map_file if os.path.exists(map_file) else None,
                                        data["order"], data["parts"], walked, {k: set(v) for k, v in data["segments"].items()},
                                        covs, data["idle_first"], data["hot"], nm, text_start=text_start)
    return names, hot, note


if __name__ == "__main__":
    # python3 -I tools/layout.py <target/order> [输出目录]：照存下的输入重排，清单、只读数据的先后写进输出目录（默认当前目录）。
    target = sys.argv[1]
    out = sys.argv[2] if len(sys.argv) > 2 else "."
    got, ro, said = replay(target)
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "order.txt"), "w") as f:
        f.write("\n".join(got) + "\n")
    with open(os.path.join(out, "rodata.txt"), "w") as f:
        f.write("\n".join(ro) + "\n")
    print(said)
