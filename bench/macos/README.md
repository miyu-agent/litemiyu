# macOS 上量占用、录排函数的清单

这个目录是 2026-11-22 在一台 M1 的 MacBook（macOS 15.6）上量 LiteMiyu、录 `bench/macos-order.txt` 时用的几份脚本，
照当时的样子放在这里。

2026-11-27 搬到单进程的新主干：`iterate.sh` 里编的包换成了 `lm2`，别的照旧。旧程序的那份清单大半是旧 crate 的名字，没有搬过来，
下面说的「拿仓库里现成的 `macos-order.txt` 当起点」要等照新程序录过一次以后才用得上。钉的是 nightly，`-Zbuild-std` 不用再带
`RUSTC_BOOTSTRAP=1`。在 Mac 上要跑的命令写在发版手册里。它们不进门禁、不进发版流程；发版时用到的只有上一层的 `macos_order.py` 和 `macos-order.txt`。

2026-11-27 在 Mac 上照新主干重录、重量时（帮手四十八）改用 `macbench.py`、`tracerun.py`、`iterate.sh`（2026-11-22 的
`macmeasure.py`、`breakdown.py` 写死了工作目录、连真的 HTTPS 站点，2026-12-10 删了）：工作目录是环境
变量 `LM_MAC_LAB`（不设是 `~/litemiyu-lab`），沙箱在它的 `s/`、临时文件在 `tmp/`、伪终端的运行时目录在 `r/`、录排函数的东西在
`ord/` 下；`bench/` 的脚本照仓库里的用，不用拷；**不连外网**，只连本机的假模型。

## 量占用

- `macbench.py <程序> <场景>…`（2026-11-27）：`ps` 的 RSS、`footprint` 的 `phys_footprint` 和 `phys_footprint_peak`（运行中最高）、
  `ps` 的 CPU 时间。场景：`idle`（没有目录、供应商在本机，闲 4 秒）、`cidle`（缓存里有目录、连 HTTPS
  的假模型、信 `SSL_CERT_FILE`）、`talk`（`cidle` 说一句）、`keychain`（同 `talk`，不设 `SSL_CERT_FILE`：读钥匙串，证书不受信任，
  握手失败；2026-12-07 起钥匙串在一个短命的子进程里读，量的是对话进程，KC-1）、`start`（21 次到输入框，去掉第一次）、`ten`（十个 `cidle` 窗口合计）、`real`（`realuse.py` 的拟真剧本 80 轮）、
  `stream1000`、`stream4000`（`stream.py` 的前台流式，每秒 50 个 token）。macOS 的回环上没有 127.0.0.2（Linux 上假模型听它，
  好让程序当成网上的供应商），这里让程序连 `0.0.0.0`（macOS 送到本机回环，两版程序都不当它是本机地址），假模型照旧只听 127.0.0.1。

和 Linux 的 PSS 最接近的是 `phys_footprint`。`vmmap` 汇总里的 resident 把整个 dyld 共享缓存算进去，不是 RSS。

## 录排函数的清单

macOS 上没有 Linux 那套录轨迹的工具（`order.py` 用的模拟器只跑 Linux 的程序），调试器要开开发者模式。这里用的是
不动系统设置的办法：

1. `pagetrace.c` 编成一个动态库（`cc -O1 -dynamiclib -o pagetrace.dylib pagetrace.c`），用 `DYLD_INSERT_LIBRARIES`
   插进被测程序：进 `main` 以前把程序的代码段整个设成不可访问，之后每碰到一页（16 kB）记下是谁碰的、放开这一页；
   收到 `SIGUSR1` 把记下的写出来。
2. `tracerun.py <带符号的程序> <dylib> idle|real <清单> <输出>`：带探针跑一遍，把碰过的页对到符号上，分出
   「清单里的函数」「清单外的函数」「读只读数据」。
3. `iterate.sh`：一轮轮来——跑、把碰到的清单外的函数接到清单后面、照新的清单重链带符号的那一份、再跑，直到
   清单外的只剩两三个。每一页只记得到第一个碰它的函数，所以要好几轮。2026-11-27 起 `tracerun.py` 跑六段（`idle`、`talk`、
   `keychain`、`shell`、`bg`、`sub`，都连本机的假模型），探针认 `LM_PAGES_REARM_MS=N`：另起一条线程每 N 毫秒把代码段重新设防，
   一页里先后跑过的几个函数一轮就记下大半。那一次从 949 个起，十轮到 1944 个，后面几轮每轮还有 30 个上下是清单外的（每次跑
   碰到的不全一样：时机、哈希表的次序），没有降到两三个，停在第十轮。

这一次的起点不是空清单：先拿一份连标准库一起带执行计数的程序（`-C instrument-coverage` 加
`RUSTC_BOOTSTRAP=1 -Zbuild-std`）跑一遍，知道哪些函数跑过，再从它开始补，四轮就收敛了。以后重录可以拿仓库里
现成的 `macos-order.txt` 当起点（先用 `macos_order.py write` 换成符号）。

2026-11-28（帮手六十一）在 `0b893e4` 上拿仓库里的清单当起点又补了八轮（`LM_PAGES_REARM_MS=3`）：旧清单 1985 个名字在新程序里对上 1937 个，头一轮清单外的函数 122 个，之后 43、24、10、5、4、13、5、3 个，清单换成 2163 个名字。

2026-12-01（帮手一百三十一）在一台借来的 Mac Studio（M4 Max，macOS 26.6）上补录了 Linux 那天加的几类走法（`tools/walks.py`：
打字和编辑、真模型节奏的出字、翻页和会话、各功能各一段、混合剧本、ACP、`ask`、shell 集成），录法改成这样：

- `iterate.sh` 改写成 `iterate.py`（`iterate.sh` 只是照原来的用法调它）。每一轮几段同时跑（`--jobs`，默认 6）：「本体」是原来的六段
  加拟真剧本 80 轮（`walkrun.py real`，Linux 上第 3b 步照它补录）；「走法」是 `walkrun.py` 的那几件，驱动和 Linux 是同一套
  （`walks.py` 的 `walk_*`、`pace.py`、`editing.py`、`long.py --ops`、`shellhook.py`），只把录的那一头换成页探针。
- 排法同 Linux 的 `walks.arrange`：起点清单（仓库里的旧清单换成符号）原样在前，本体几段碰到的清单外的接在它后面，再后面是走法的
  几层（每一轮照到这一轮为止走法碰到过的全部重排）。录完用 `macos_order.py names` 写回名字：旧的清单原样在前（一行不改，这一份
  程序里对不上的也留着），后面接新的。
- 探针（`pagetrace.c`）每一次记下时刻，驱动记下段落标记的时刻，读的时候照时刻分段（打字那一件里「说一句」那一截归真模型节奏那一层，
  同 Linux）；按目录写（`LM_PAGES_OUT=<目录>/`，程序自己起的子进程各写一份，正常退出时也写）；同一个地址执行时只记第一次。
- **重新设防只去掉执行、留着读**（`LM_PAGES_REARM_MS`）：原来设成不可访问，系统调用从代码段里读常量时不报信号、直接回 EFAULT，
  那一步就失败了（量到：外部编辑器起不来）。11-27、11-30 那两次录的时候有没有这样失败过的路，没有查。
- `macport.py`：`long.py`、`realuse.py`、`shellhook.py` 在 Mac 上要的几处（没有 `/proc`），导入时只补这个进程里的模块，驱动文件不改。
- `iterate.py` 开头只编一次 `catalog_seed`（备目录缓存的例子程序），经 `LM_CATALOG_SEED` 交给各段：原来每个进程各跑一次
  `cargo build --example`，几段同时跑时起它有四次出事（一次被系统杀掉、三次卡在 `_dyld_start`）。
- `moments.py`：量 Linux 那张表对应的几个时刻（敲一个键再删掉、打两百字、照真模型的节奏说一轮、长回答、各功能挨个用一遍、
  混合 300 轮）。
- `macbench.py` 起的被测程序也设 `TMPDIR`（沙箱里），原来没设，程序退到系统的临时目录。

收敛以后（旧的做法）把清单里的符号解开（`c++filt < 清单 > 名字`，去掉重复的行），换掉 `bench/macos-order.txt`；现在用
`macos_order.py names`（见发版手册第十六节）。

## 踩过的坑

- **去符号要在链接以后单做。** 让 cargo 照 profile 的 `strip = true` 一步做完，链接器不照 `-order_file` 排，
  编出来的和没排的一样（当时排了四种清单都「没有效果」，就是这个原因）。`cargo xtask dist` 是带符号链接、
  核对排上了、再 `strip`。
- **光换清单文件的内容、甚至换文件名，cargo 不一定重链。** 要删掉编好的程序和 `deps/` 里那一份。
- 只统计自己代码的执行计数不够：发行版里大半函数是标准库的泛型展开、编译器生成的析构、Apple 芯片上抽出来的
  公共片段（`OUTLINED_FUNCTION_*`），计数看不到，要靠页探针补。
- 拿 Linux 上录的清单照函数名对过来不够准（三千五百个里对上三千二百个，剩下的散在各处，一处带进一页）。
- `mincore` 的 referenced 位分不出这一页是不是本进程碰的；`vmmap` 的 resident 是本进程的。
- Mac 上代码段里的只读数据（`__const`）排不了：苹果的链接器只照有名字的符号排。
- **新版 cargo 带着额外参数重链以后，拷到 `release/` 的不是这一次链的那一份**（2026-11-27 量到）：链好的程序在
  `release/build/<包>/<哈希>/out/` 下面，`cargo rustc … -- -C link-arg=-Wl,-order_file,…` 链出来的新的一份在那里，`release/litemiyu`
  却一直是头一遍 `cargo build` 的。`iterate.sh` 和 `cargo xtask dist`（`xtask/src/dist/macos.rs` 的 `relinked`）都照时刻从 `out/`
  下面取这一次的；清单的文件名带内容的哈希，清单变了参数才变、cargo 才重链。之前那几轮录的是没排过的程序。
- Mac 自带的 `openssl` 是 LibreSSL：EC 私钥默认把曲线参数整份写进去、签发默认用 SHA-1，rustls 都不认。造证书要加
  `-pkeyopt ec_param_enc:named_curve`、签发加 `-sha256`（`fake_model.py`、`lm2-net` 的测试已经加了）。
- Unix 套接字的路径最多 104 字节：沙箱、`XDG_RUNTIME_DIR` 要短。端到端测试不设 `XDG_RUNTIME_DIR`，程序退到系统的临时目录
  （`/var/folders/…/T/litemiyu-<uid>/`），被 `kill -9` 的窗口的门铃套接字留在那里，测完要删。
- 剪贴板：程序复制时另交 `pbcopy`、`Ctrl+V` 问 `pbpaste`、`osascript`，都照 `PATH` 找。端到端测试（`support/start.rs`）和
  `bench/` 起程序的地方（`bench/noclip.py`，经 `pty_run.environment`、`toolcmp.py`、`profiles.py`）在 macOS 上默认
  在 `PATH` 前面放假的这三个；自己另写的脚本要照样经 `noclip.env`（见 `bench/noclip.py`）。

## 照 Linux 上录的真用清单排（2026-12-08，MC-1）

`bench/macos-order.txt` 现在照 `tools/profiles/real/` 和 `tools/profiles/blocks/甲.txt` 排：先照 `cargo xtask dist` 打一次，拿带符号的那一份（`target/plain/aarch64-apple-darwin/release/build/lm2/<哈希>/out/litemiyu`，照它重链过、`macos_order.py check` 核得上的那一个）跑 `python3 -I bench/macos_order.py real <带符号的程序> bench/macos-order.txt <写到哪>`，写出来的换掉 `bench/macos-order.txt`，再打一次。

## 加上 Mac 上自己录的真用清单（2026-12-08，MC-2）

`tools/profiles/macos/` 是在 Mac 上真模型、HTTPS 录的真用清单（MC-2 在 ssh 伪终端里照 Terminal.app 出厂的样子录，MC-3 换成 Terminal.app 的真窗口重录，加了改窗口大小、滚轮、点、拖选），录法见那个目录的 `README.md`。`macos_order.py real` 先排它、再排 Linux 的同一刻，每个函数后面紧跟它调的 `OUTLINED_FUNCTION_<n>`（照 `otool -tV` 的反汇编）。用法同上一段：照 `cargo xtask dist` 打一次，拿带符号的那一份跑 `python3 -I bench/macos_order.py real <带符号的程序> bench/macos-order.txt <写到哪>`，换掉 `bench/macos-order.txt` 再打一次。照没排的、照排过的成品生成，结果一字不差。

## 清单在换过代码以后照旧排得上（2026-12-08，MC-4）

`macos_order.py write` 照名字把清单换成符号时有两样会随代码变：LLVM 给局部符号加的编号（` (.1089)`）、苹果链接器抽出来的公共片段的编号（`OUTLINED_FUNCTION_<n>`）。只改了读钥匙串那几个文件，照原名就有 48 个热函数对不上、2000 多个片段指到了别处，起来时代码常驻从 944 kB 涨到 1424 kB。现在编号对不上的照去掉编号的名字认；清单里的片段不认，照这一份的反汇编把每个函数调的片段紧跟着放（同 `real`）。换了较多代码以后仍建议照新程序跑一遍 `real` 重写清单。
