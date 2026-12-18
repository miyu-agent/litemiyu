#!/usr/bin/env python3
"""排函数：照空闲、说一句、拟真剧本跑到函数的先后，让链接器把它们排到代码段的最前面。

    python3 -I tools/order.py                  编出 target/ordered/litemiyu（排过函数、去了符号）
    python3 -I tools/order.py --turns 5        拟真剧本跑 5 轮（默认 3）
    python3 -I tools/order.py --rev HEAD       编 git 里这一版的源码，不编工作区里正在改的
    python3 -I tools/order.py --idle-only      只录「空闲」那一段（阶段 2 块一 1a：缝下面是桩，说不了话，②③ 跑不了）
    python3 -I tools/order.py --plain          另照平常的参数编一份没排过的 target/ordered/plain/litemiyu（同一份源码，对照用）
    python3 -I tools/order.py --from <目录>    编这个目录里的源码（同工作区一样摆的一份），不编工作区
    python3 -I tools/order.py --no-rodata      不排只读数据（第 4 步），只排函数
    python3 -I tools/order.py --native-turns 0 不补本机上跑的那一段（第 3b 步，默认拟真剧本 80 轮）
    python3 -I tools/order.py --pie            编位置无关的（只为对照量；发的程序不是位置无关的，项目主人 2026-11-25 定）
    python3 -I tools/order.py --target aarch64-unknown-linux-musl   编这个目标（默认 x86_64-unknown-linux-musl），见下面「别的架构」
    python3 -I tools/order.py --out <目录>     程序放进这个目录（默认 target/ordered/；别的目标默认 target/ordered/<三元组>/）
    python3 -I tools/order.py --no-cap         不套 systemd-run 和 taskset（CI 上没有用户的 systemd 会话、核也少；也可以设环境变量 LM2_NO_CAP=1）
    python3 -I tools/order.py --keep-unwind    链接时不丢展开表（`.eh_frame`），只为对照量；发的程序不带它（见第 5 步）
    python3 -I tools/order.py --unordered lm2-migrate   照同样的发版参数编这个 crate 的程序，不录轨迹、不排函数（迁移工具用）
    python3 -I tools/order.py --jobs 1         录轨迹的各段、量只读数据的各组一件接一件（默认同时 4 件，见下面「几段同时录」）
    python3 -I tools/order.py --reuse <order.txt>   不录，拿以前录的清单直接链一遍（见下面「借用清单」）
    python3 -I tools/order.py --target loongarch64-unknown-linux-musl --listed bench/loongarch64-order.txt   照仓库里的清单排（见下面「别的架构」）
    python3 -I tools/order.py --no-split       不照轨迹拆冷块（第 3c 步），只为对照量
    python3 -I tools/order.py --no-selfcheck   排完不做自检（第 7 步，同环境变量 LM2_ORDER_SELFCHECK=0；本机手排时省几分钟）
    python3 -I tools/order.py --no-layout      不照真实场景的位图重排先后（第 3e 步，同环境变量 LM2_ORDER_LAYOUT=0）

**为什么。** 系统给程序文件缺页时，把周围对齐的 64 kB 一片一起映进来（程序文件整个在页缓存里，装好的程序也是这样）。
没排过的程序，空闲时跑到的函数散在整个代码段里，每碰一处就带进一片邻居：原型空闲时代码页进了 764 kB，代码段一共才
1148 kB。把跑到的函数挨着排在最前面，空闲时进内存的就只有最前面那一截。2026-12-08 起（VS-1）程序一起来就把代码段的映射切成
每段 16 kB，Linux、Android 上一次缺页带进的是一段 16 kB，不再是 64 kB 的一片或者整个大页块；第 3e 步的目标、约束照 16 kB 算（LG-1）。

**做法**（照旧 litemiyu 的 `bench/order.py`，做到它的第 1～5 步，再加上它用过的三样不用另量的链接参数）：

1. 照正式的参数编一份不去符号的，带着一份空的清单。参数和最后那一遍一字不差：链接时优化以后有的函数名带着编出来的后缀，
   参数一变，名字就对不上，清单里的名字链接器一个都不认（它也不报，`--no-warn-symbol-ordering`）。
2. 在 qemu 的用户态模拟器里（`qemu-x86_64 -d exec,nochain`）、160×45 的伪终端里照剧本跑，模拟器把每一块执行过的地址写进
   临时目录里的一个命名管道，这边边读边认，只记每个地址第一次出现的先后。轨迹一段有几个 GB，**不落盘**。用模拟器不用覆盖率：
   标准库和 musl 是预先编好的，覆盖率记不到它们，起来时跑的又大半是它们。剧本三段，先后照这个次序（前一段跑到的排在前面，
   后一段新跑到的接在后面，后面的不影响前面的先后）：
   - 空闲：新的数据目录，起来、闲着，不敲字（量尺第 1 条）；
   - 说一句：另一个新的数据目录，起来、说「你好」、等回完、闲一会儿；同一个数据目录再起一次、再说一句（第二次起来读的是
     抽出来的小文件，不扫整份目录，走的路不一样）；
   - 拟真剧本：`bench/realuse.py` 的假模型和小项目，跑几轮，每轮想一想、调几回工具（真跑 `view`、`shell`，在 `shell` 里经 `tool apply_patch` 改一行、用 `cat >` 写新文件）、
     再回一段话。
   后面还有几段，各自新的数据目录、排在最后（前面几段跑到的先后不变）：ACP 说一句（帮手十七）；配了一个标准输入输出的 MCP 服务
   （`bench/fake_mcp.sh`）说一句、再让模型调一次它的工具（帮手十九）；（原来第 ⑥ 段是默认模型交给 ACP agent 说一句、
   调一次工具，帮手二十一加的；这个功能 2026-12-05 去掉了（RM-1），那一段跟着去掉，后面几段的编号照旧）；在 shell 里说一句的前台、后台两个进程（`litemiyu shellhook say`、`shellhook worker`，
   帮手二十四，[`shell_say`]）；派一个子代理、等它报回来（子会话调一次 `shell` 再说一句，主会话被报告叫醒再说一句）；起一条
   后台命令、等它跑完的回报叫醒她再说一句；在（假的）herdr 窗格里起来、等它收到第一条报告、闲一会儿（[`herdr_idle`]）；数据目录
   里放好技能和记忆的目录 `MEMORY.md`，说一句（[`put_notes`]）；应急模式（`--rescue`）起来
   闲着、说一句（后五段是帮手二十九加的，2026-11-26）；起来、说一句、收到 SIGTERM 退出，起来、说一句、按 Ctrl+D 退出（最后这两段
   是帮手四十七加的，2026-11-27：前面几段都是被杀掉的，退出、收尾的函数一个都没录到）；起来、说一句，开一次设置页（`/config`，
   翻两页、关上）；起来、说一句，依次开、关帮助、模型列表、会话列表、改过的文件那一页；说一句让假模型经命令 `tool apply_patch` 改一次
   文件、再用 `view` 看一次（最后这三段是帮手六十二加的，2026-11-28，最后一段原来是在抽屉里答一次 `ask_user` 的提问，CT-3 删了提问，
   2026-12-14 CT-3d 换成这一段：前面几段一个斜杠命令都没敲过，头一次敲 `/` 弹出命令列表就多进来 740 kB 代码，
   开设置页多进来 1.6 MB，`bench/coldpath.py`）。
   几段都连本机的 HTTPS 假服务器（现造的临时 CA），缓存里有模型目录（`catalog.py` 造的那一份），同量尺一样。只录明文的话
   TLS 那一路（rustls、ring、读证书库）一个都不在清单里；没有模型目录的话读目录那一路不在清单里。说一句的那一段假服务器等
   两秒再回：等着时画的那几帧（「在回答」）才每次都录得到。
3. 地址减去装载的起点（第一块就是程序的入口，起点 = 第一块的地址 − ELF 头里的入口），照第 1 步那一份的符号表换成函数名，
   照第一次跑到的先后写成清单。
3b. 补一段在本机上直接跑的（`tools/sweep.py`，2026-11-25 加的；照先后插在全屏那几段后面、排在最后的 ACP、MCP 几段前面）：模拟器模拟的 CPU 和这台机器的不一样（ring 在本机挑的是
   VAES、AVX2 的 AES-GCM，模拟器里跑的是另一套），模拟器里拟真剧本也只录得了几轮，这些函数散在清单以外，拟真剧本 80 轮以后
   清单以外的代码页有 676 kB、分在 11 片里（录 3 轮、录 20 轮都一样）。在 gdb 里起第 1 步那一份，给清单以外的每个函数的入口下
   一次性的断点，程序在本机上照拟真剧本跑 80 轮（约 2 分钟），头一次被调到的照先后接在全屏那几段后面。断点也下在只在最后
   那几段（ACP、MCP）录到的函数上（2026-11-25 帮手二十一加的）：碰上线程抢锁、换线程这类看时机的路
   （`Mutex::lock_contended`、`sched_yield`），模拟器里头一次跑到它们是在全屏的哪一段、还是到了最后那几段，每一遍不一样；落在后面的，全屏的
   拟真剧本 80 轮一用到，就在清单最后那一截带进一片 64 kB（量到第 7 条的代码页一遍 1600、一遍 1536 kB，差的就是这一片）。
   本机上全屏用到的，不管模拟器里先在哪一段见到，都挪到全屏这一截来。还有几个只在线程抢锁时才走的函数（[`CONTENDED`]），
   本机那一趟也是有时碰上、有时碰不上，碰不上的散在清单以外，量的时候一碰上又带进一片 64 kB（量到过 1536 → 1600 kB）；
   它们不管录没录到，都排在本机那一段的最后。2026-12-01（帮手一百二十四）起：本机那一段的被测程序另设 `COLORTERM=truecolor`、
   `TMPDIR` 指数据目录旁边的空目录，同开发机上量的样子（[`native_env`]）；第一遍和走法都做完以后再跑第二遍（[`late_tasks`]）：
   第一遍没碰到、走法或者后面那几段录到了的名字，断点每 [`LATE_CHUNK`] 个一份、各跑一遍拟真剧本，碰到的同第一遍一样并进来
   （第一遍一万多个断点，程序每起一条命令都在 gdb 里停一阵，「命令还没跑完」那几支走不到）。2026-11-28（帮手六十二）起：本机那一段照两个种子各跑一遍（[`SEEDS`]：种子 1 跑 80 轮、种子 2 跑 40 轮，两遍同时跑、
   和第 4 步一起交给 `run_tasks`），碰到的并起来；起来闲着、说第一句时碰到的不接在全屏那几段后面，挨着模拟器录的「空闲」「说一句」
   排（`sweep.py` 开头「每一次停下记在哪一截」）；打头的全屏那几段是 `LATER` 以前的那几段（空闲、说一句、拟真剧本），退出、开界面
   那几段和 `LATER` 一样排在本机那一段后面。
3c. 照轨迹把函数里没走过的基本块拆出去（`tools/bbsplit.py`，2026-11-28 帮手六十二照帮手五十七的实验做进来；x86_64 上默认做，
   aarch64 加 `--split` 才做（[`SPLIT_TARGETS`]、[`SPLIT_LATER`]，aarch64 是帮手七十一加的），`--no-split` 不做）：排函数是按函数排的，被跑到的函数里大半是没走过的分支，和热的代码混在同一页里（常驻的代码页里真执行过
   的字节只有 35%～40%）。第 1 遍起就带着 LLVM 的 `-basic-block-address-map`（每个函数每个基本块的编号、起点、长度留在程序里）
   和 `-basic-block-sections=<基本块的清单>`（第 1 遍是空的清单）；这两样不改代码（第 1 遍的 `.text` 和不带它们时逐字节一样，
   2026-11-28 核对过），清单换了内容参数也一字不差，cargo 不重编依赖、只重链（LTO 以后生成代码时才读清单）。第 2 步录完以后，
   照录到的翻译块写出清单：每个函数里执行过的块留在原处，没执行过的放进 `<函数>.cold`。真用时录下的块级清单（`tools/profiles/blocks/`，
   2026-12-08 LG-1：项目主人真用时执行到的块）里的块也算执行过，函数名、块的个数和最大的编号都对得上才用（`bbsplit.profile_blocks`）。带着清单和模拟器录的函数清单编第 2 遍，
   核对真照清单拆了（`bbsplit.verify`：清单错了 LLVM 不报，只是拆得不准；对上的太少就停下）。第 3b 步（本机那一段）和第 4 步
   （只读数据）在第 2 遍那一份上做：本机那一段另在拆出去的冷的部分里进得去的块上下断点（`bbsplit.cold_blocks`；`sweep.py` 只在
   函数入口下断点，冷的部分是从热的部分跳进来的，拦不到），本机上碰到的冷的部分照先后接在本机那一段里；只读数据要在拆过的那一份
   上量，基本块分段让约 3% 的只读输入段换了名字，照第 1 遍量的 `hot.ld` 对不上（帮手五十七量到空闲变坏到 730 kB）。两样同时做。
   最后一遍（第 5 步）带着同一份基本块的清单。去符号时连同基本块的地址表一起去掉。
3d. 补录几种走法（`tools/walks.py`，2026-12-01 帮手一百一十九照帮手一百一十四的原型做进来；`--no-walks`、环境变量
   `LM2_ORDER_WALKS=0` 不录）：上面几段录的是空闲、假模型等两秒一次回完的说一句、拟真剧本和各功能开一次，真用时走的打字和编辑
   （退格、按词挪、翻输入历史）、真模型一秒三十段的出字、翻页和切会话、各个功能混着用这几类路没录到，散在清单外面，每碰一处带进
   一片 64 kB（原型量到说过一轮多带进 640 kB、混着用 300 轮多 1.4 MB）。在 gdb 里起第 2 遍那一份，断点同第 3b 步，照
   `walks.WALKS` 那几件走（英文用户平常的起法、打字和编辑、真模型节奏、翻和会话、各功能各一段、混合剧本、ACP、`ask`、shell 集成，各自新的数据目录），
   和第 3b 步、拆冷块时的第 4 步一起交给 `run_tasks`（这一批同时 `--walk-jobs` 件，默认 6）。录到的照 `walks.arrange` 分层接在
   上面那份清单的最后（原来那一截的先后一个不变：空闲、拟真剧本时常驻的不变），冷的部分同函数一样接。一件走法没走完的（卡死、
   程序提前退了、没走到最后一步）换新目录重来，最多三遍，都不成的排函数失败、报出哪一件走到哪一步（OR-1c，`walks.run`）；
   交叉编的、`--idle-only` 不录（说一声）。
3e. 照几个真实场景的位图重排先后（`tools/layout.py`，2026-12-06 帮手一百四十一；`--no-layout`、环境变量 `LM2_ORDER_LAYOUT=0` 不做）：
   上面几步的清单照「谁先录到就归谁那一层」排，一个真实场景用到的函数散在几十层里，每一层带进一片（研究里基准测试的轻度使用执行过
   628 kB、碰了 44 片 64 kB）。在 qemu 里带插件（`tools/covplug.c`）跑第 2 遍那一份，记老场景、中文用户、英文用户三种起法各几刻和
   拟真剧本 80 轮逐字节执行过、读过的地方（四件和第 3b、3d 步一起交给 `run_tasks`）；「用到它的场景集合」一样的函数归一组，照碰到的
   16 kB 段（切段以后常驻的粒度）和 4 kB 页算的目标搜组的先后，约束照 `layout.allow`（2026-12-08 LG-1：闲着的、真实用法的检查点、真用的
   场景 16 kB 上一段都不许多，只在个别功能里用到的照字节不多于 `layout.CAP`；起点照真实使用里头一次走到的先后，伪终端照真终端回话，见 `layout.py` 开头）。同一个场景本机跑时另走的路（别的录法录到的）
   照函数并进那个场景；函数照第 2 遍链接地图里的输入段摆。开头两层（空闲、本机那一段起来闲着）照原样在最前；本机 gdb 才录到、哪个场景都
   没有的函数跟着原来的邻居走；设置页那个进程（`litemiyu config`，CF-1）录到的不进目标。只读数据空闲读到的照原样在最前，位图里读过的
   照场景一层层往外排。搜之前照上面的清单和新的只读数据排法先链一遍基线（`target/order/layout-base/`，二十几秒），最后一遍链完照真地址
   和它比，哪个场景超出 `layout.allow` 的退回上面的清单重链（不算失败）。同样的录到的东西进来，排出来的一字不差（种子、步数固定）。各场景前后
   碰几片印在日志里，连同位图存进 `target/order/layout.json`、`target/order/cov/`，输入存进 `target/order/layout-input/`。位置无关的
   （`--pie`）、交叉编的、插件编不出来的不做（说一声），照上面的清单排。
4. 排只读数据（`tools/rodata.py`，2026-11-25 加的）：在 gdb 里起第 1 步那一份，把只读数据整段设成不可读，一次一次地记下读到了
   哪些输入段（照链接地图 `-Map` 认），写成链接脚本 `hot.ld`：读到的输入段挨在一起，排在只读数据的最前面。量八次：同一个数据目录
   起来闲着两次（第一次是新的数据目录，第二次是日常起来的样子）；另一个数据目录连 HTTPS 假服务器说一句、等回完、闲下来，
   同一个数据目录再来一次；再另一个数据目录说一句让假模型调一次 `shell`（每次调 `shell` 都先认一遍高危，认高危读的只读数据
   空闲、说一句读不到；帮手十九加的），同一个数据目录再来一次。空闲读到的在最前，说一句新读到的接在后面，调 `shell` 新读到
   的再接在后面（排法见 `rodata.arrange`）。最后再另一个数据目录在假的 herdr 窗格里起来闲着两次（2026-11-26 帮手二十九加的：
   herdr 那一路读的只读数据前面几次都读不到），新读到的照 `rodata.arrange` 的 `later` 排在前面几次读到的后面。第 1 步起就带着 `hot.ld`
   （空的那一份），几遍的参数一样，输入段的名字才对得上。2026-12-01（帮手一百一十九）起，录了第 3d 步的另把英文用户平常的起法、打字、
   真模型节奏、翻和会话、各功能五件走法在 gdb 里照同样的办法再走一遍（`walks.RODATA_WALKS`，和第 3d 步一起做），新读到的照 `rodata.arrange`
   的 `walks` 接在上面整个一截的最后。
5. 带着清单再链一遍：工具链自带的 rust-lld（`-fuse-ld=lld`，`-B` 指到工具链里 `gcc-ld/ld.lld` 那一层包装），
   `--symbol-ordering-file=<清单>`。musl 的目标默认交给 cc 和 GNU ld 链，排函数的参数是 lld 的，所以这里换成 lld。
   三样别的链接参数（第 1 步起就带着，几遍一样）：
   - `-z pack-relative-relocs`：位置无关的程序起来时要改写所有存着地址的地方，重定位表原来 48 kB，起来时整份读一遍；打包以后
     不到 1 kB（musl 1.2.4 起认）。
   - `--icf=all`：一模一样的函数只留一份，程序小一截。`--icf=safe` 在 Rust 上合不了几个（rustc 不写哪些函数的地址被拿来比过）；
     Rust 不保证不同函数的地址各不相同，虚表、带指针的表在可写的段里，lld 不合。
   - 链接脚本 `head.ld`：`.init`、`.fini` 挪到代码段的最前面。它们是 C 库起来、退出时各调一次的 `_init`、`_fini`（各 3 个字节），
     平常排在代码段的最后面，起来时调一次 `_init` 就把代码段最后那 64 kB 一片带进内存（2026-11-24 量到 52 kB，那一片别的
     函数空闲时一个都没跑）。挪到最前面，和空闲时跑的那一截在同一片里。
   - 链接脚本 `no-unwind.ld`（[`NO_UNWIND`]，2026-11-27 照旧 litemiyu 的 `bench/no-unwind.ld` 加回来）：丢掉展开表
     `.eh_frame`、它的索引 `.eh_frame_hdr` 和各函数的异常表 `.gcc_except_table`。发的程序 `panic = "abort"`，标准库重编时
     不带打印调用栈的那一套，展开表一处都用不上；崩溃时照旧先跑崩的钩子（还原终端、写崩溃记录，`crates/lm2-ui/src/crash.rs`），
     报错里的「文件:行:列」是 panic 的位置，不靠展开表。旧版发的就是没有 `.eh_frame` 的，`cargo xtask dist-check` 也这样查。
     `--keep-unwind` 不加这一份（只为对照量）。
6. 核对清单真的生效了（清单最前面的函数在代码段的最前面、挨在一起；排了只读数据的，`.rodata.hot` 在），去掉符号，拷到
   `target/ordered/litemiyu`。
7. 自检（`tools/selfcheck.py`，2026-11-30 帮手九十八；第二样是 2026-12-01 帮手一百一十九加的：录了第 3d 步的，另照真模型的节奏
   说一轮、再打几个字，量清单区外面常驻的代码页，门槛 [`selfcheck.PACE_LIMIT`]，两样都过才算过）：用拷出去的那一份跑 20 轮拟真剧本（`bench/realuse.py` 的假模型，
   本机回环，不连网），每一轮读 pagemap，量清单区外面常驻的代码页；跑三遍、每遍取最多的一轮、三遍取中位数，每一遍起来以前把程序文件的页缓存换成一页一页的
   小块（量出来的只看排法，不看文件刚才是怎么写的，见 `selfcheck.py` 开头）。最多的那一轮超过 [`selfcheck.LIMIT`] 的算这一遍排坏了：清单清空、从第 1 步
   重排，连第一遍最多 [`SELFCHECK_TRIES`] 遍；都没过的删掉拷出去的程序、以非零退出，印出每一遍的数。`--no-selfcheck`、
   `LM2_ORDER_SELFCHECK=0` 不做；`--idle-only`、交叉编的不做（说一声）；`--reuse` 不做（照存下的清单重出同一份程序，排法
   不变）。一遍自检多花的时间印在日志里。

**旧脚本的另一步这里没做**：
- 把代码段往后挪几页，让空闲那一截正好结束在 64 kB 一片的边界上（旧的 `pad.ld`）。这一步在这里没用：旧程序 8 MB，系统把
  它装在 2 MB 对齐的地址上，64 kB 一片在文件里的位置是定的；这个程序不到 2 MB，装载的起点只对齐到 4 kB、每次随机，一片落在
  文件的哪里每次都不一样（2026-11-24 起了八次，起点除以 64 kB 的余数 0～60 kB 都有，空闲 432～520 kB 跟着变）。

**几段同时录**（2026-11-28 帮手五十四，`--jobs`，默认 4）：第 2 步的十四段剧本、第 4 步的四组只读数据各用自己新的数据目录、自己
的假服务器（自己的临时 CA、端口，数到的请求次数各数各的）、自己的模拟器或 gdb 进程，互不相干。`run_tasks` 每件起一个子进程（还是
这个脚本，`--task`），同时最多 `--jobs` 件，结果写成 JSON（先写别的名字、写完再改名）；都做完以后照原来的先后并清单
（[`first_touch`]、`rodata.arrange`），所以先后的规矩和一件接一件录的一样。第 3b 步（本机那一段）要用录到的清单，等它们做完再跑。
录到的本身有看时机的出入（第八节「换钉死日期的 nightly……排函数的稳定性」）：一件接一件录两遍之间也不完全一样。拆冷块（第 3c 步）时
只读数据的四组不和录轨迹的各段一起做，等第 2 遍编好，和本机那一段的两遍（[`SEEDS`]，`native:<种子>`）一起交给 `run_tasks`。

**借用清单**（`--reuse <order.txt>`，2026-11-28）：不录轨迹、不量只读数据，拿以前录的清单（同一个目录里有 `hot.ld`、
`bbsections.txt` 的连它们一起）直接链一遍，只编一次。改过的函数、链接时优化以后名字后缀变了的对不上，链接器不认、落到后面；
印出清单里有几个名字对上了。两种用法：
- 改动很小时快快地看一眼趋势：**这样排出来的数只能看趋势，交回的数、和红线比的数必须是完整录过的。**
- 照发版时存下来的三份清单（`.github/workflows/release.yml` 存成那一趟的产物）重新出同一份程序：同一份源码、同一个工具链、
  同样的三份清单，出来的程序逐字节一样（2026-11-28 核对过）。录轨迹本身每一遍有看时机的出入，完整排两遍出来的不一样。

**源码先拷一份。** 两遍链接的源码必须一样（不然清单里的名字对不上），所以起来先把工作区的源码（`Cargo.toml`、`Cargo.lock`、
`rust-toolchain.toml`、`crates/`、`resources/`）拷进 `target/order/src/`，两遍都编那一份；别人在这期间改工作区不碍事。给了
`--rev` 的拷 git 里那一版（`git archive`，只读）。

**标准库跟着重编**（2026-11-25 起，[`BUILD_STD`]）：两遍编译都带 `-Zbuild-std=std,panic_abort`、
`-Zbuild-std-features=optimize_for_size`（环境变量 `CARGO_UNSTABLE_BUILD_STD`、`CARGO_UNSTABLE_BUILD_STD_FEATURES`），要
`rust-toolchain.toml` 钉的 nightly 和它的 `rust-src`；源码路径去掉本机的前缀（[`remap`]）。`--plain` 那一份不重编标准库。

**只在这个脚本里开。** 平常的 `cargo build`、门禁不排函数、不换链接器：清单要先编一遍、跑一遍模拟器才有，放进平常的编译里会
拖慢每一次编译。这里的编译在自己的目录 `target/order/` 里（`RUSTFLAGS` 不同，和平常的 `target/` 混用会让两边互相重编）。
清单不是 cargo 看着的文件，换了清单 cargo 不会重链：链之前删掉编好的程序和 cargo 留着的同一份（`deps/` 或者 `build/lm2/<哈希>/out/` 里），逼它重链（[`forget`]）。

**数据目录、工作目录**都在 `~/.cache/litemiyu-try/runs/` 下面现建的临时目录里（不在 /tmp），家目录也指到那下面，不碰真实的家目录、
不连外网（假服务器在本机的回环上）；跑完删掉。命名管道也在那里面。

要装：`qemu-<架构>`（qemu 的用户态模拟器，`qemu-x86_64`、`qemu-aarch64`）、`gdb`（第 3b、4 步）、`openssl`（现造证书）、
binutils 的 `nm`、`readelf`、`strip`（交叉时 `strip` 换成 `llvm-strip`，`nm` 换成 `llvm-nm`）；拆冷块（第 3c 步）另要工具链的
`llvm-readobj`（`rustup component add llvm-tools`：要和 rustc 同一版 LLVM），x86_64 再要 binutils 的 `objdump`，aarch64 再要同一个
组件里的 `llvm-objdump`；第 3e 步另要 `cc`、`pkg-config`、glib 的头文件和 qemu 的插件头文件 `qemu-plugin.h`（Arch 的 `glib2`、`qemu-common`；
别的发行版看哪个包带 `qemu-plugin.h`；没有的这一步不做、说一声）。

**别的架构**（2026-11-27 加的 `--target`，发行的是 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl` 两份）：
- 第 3c 步（拆冷块）在 x86_64 上默认做，aarch64 加 `--split` 才做（[`SPLIT_TARGETS`]、[`SPLIT_LATER`]：交叉那一路跑通、原生
  arm64 那一路在真机上验过以后再改成默认）：认翻译块在哪里结束的那一处（`bbsplit.ARCHES`）认这两个架构的
  指令。aarch64 的跳转表存相对的偏移，本机那一段给冷的部分里「没有直接跳转进来、又不是顺着落进来」的块都下断点（`bbsplit.cold_blocks`），
  比 x86_64 多一些。别的目标（armv7、riscv64 经 `tools/cross.py` 编，不经这里）照原来的排法，参数里不带基本块的那两样。
- 在这个架构的原生机器上跑（发版时 aarch64 那一份在 GitHub 的原生 arm64 机器上排）：七步照旧。第 2 步换这个架构的模拟器
  （模拟器模拟的还是同一个架构的 CPU，只是记下轨迹）；第 3b、4 步在 gdb 里原生地跑程序，和 x86_64 上一样。
- 在别的架构上交叉（例如在 x86_64 上编 aarch64 的）：C 和链接照 `tools/cross.py` 的编法（本机的 clang、`cross.py headers` 装的
  musl 头文件），去符号用 `llvm-strip`。第 4 步（只读数据）要在 gdb 里原生地跑程序，交叉时跳过并说一声；第 3b 步改在模拟器里跑
  同一段剧本（`sweep.emulated`：模拟器翻译过的地址代替断点，2026-11-28 帮手七十一），补得到「拟真剧本几十轮才走到的路」，补不到
  「真的 ARM 芯片才挑的实现」。这样现录现排的比原生机器上排的差，不拿来发，只用来在没有 arm64 机器时估拆冷块的效果。几段剧本里程序
  要再起自己（工具起的命令经跳板起在新的会话里，跳板就是程序自己），宿主的内核要认得这个架构的程序：脚本自己在一个只属于这一次的
  用户命名空间里重起一遍、挂一份私有的 binfmt_misc（[`private_binfmt`]，同 `tools/cross.py test`，要 Linux 6.7 起，不用 sudo）。
- 龙芯（`loongarch64-unknown-linux-musl`）发版时在 x86_64 上交叉编，但不现录：清单是在一台 LoongArch 的机器上（真的龙芯内核）
  照第 2 步的剧本、第 3b 步的本机那一段录好放进仓库的（`bench/loongarch64-order.txt`，解开的名字，录法见
  `bench/loongarch64_order.py`），`--listed` 照它排：编一遍空清单的、把名字换成这一份的符号、再链一遍，不跑程序、不要模拟器。
  同一份源码、同一个工具链、同一份清单，出来的程序逐字节一样。拆冷块、走法、位图重排、只读数据这几步龙芯上都没有。
- 编译、数据目录各在自己的目录：x86_64 照旧是 `target/order/`、`target/ordered/`，别的目标是 `target/order-<三元组>/`、
  `target/ordered/<三元组>/`。

**内存上限的那一层**（[`cap`]）：本机的 cargo 套 `systemd-run --user --scope` 的内存上限（20 GB，不许换出）和 `taskset -c 0-11`，
同 `tools/gate.py`。CI 上没有用户的 systemd 会话、只有几个核，`--no-cap` 或者环境变量 `LM2_NO_CAP=1` 关掉这一层。

红线量的是 x86_64 的这一份。
"""

import argparse
import bisect
import json
import os
import random
import re
import resource
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "bench"))
import fake_patch  # noqa: E402
import fake_model  # noqa: E402
import pace  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import vt  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bbsplit  # noqa: E402
import layout  # noqa: E402
import rodata  # noqa: E402
import selfcheck  # noqa: E402
import sweep  # noqa: E402
import walks  # noqa: E402

DEFAULT_TRIPLE = "x86_64-unknown-linux-musl"
BINARY = "litemiyu"
PACKAGE = "lm2"
# `xtask` 是工作区的一员（发版那一套），不拷的话 cargo 认不出工作区；程序不依赖它。
SOURCES = ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates", "resources", "xtask")
RUNS = os.environ.get("LM2_ORDER_RUNS") or os.path.expanduser("~/.cache/litemiyu-try/runs")
# 下面几样照 `--target` 定（[`configure`]），默认是 x86_64 的那一份，路径同以前。
TRIPLE = DEFAULT_TRIPLE
WORK = os.path.join(ROOT, "target", "order")
SRC = os.path.join(WORK, "src")
OUT = os.path.join(ROOT, "target", "ordered")
QEMU = "qemu-x86_64"
NM, STRIP = "nm", "strip"
CROSS = False


def cap(jobs=None):
    """cargo 前面套的那一层（开头「内存上限的那一层」）：本机是内存上限和 `taskset`，`LM2_NO_CAP=1` 时什么都不套。并行几件照
    环境变量 `CARGO_BUILD_JOBS`（没设的是 12）。"""
    if os.environ.get("LM2_NO_CAP") == "1":
        return []
    jobs = jobs or int(os.environ.get("CARGO_BUILD_JOBS") or 12)
    return ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=20G", "-p", "MemorySwapMax=0",
            "env", f"CARGO_BUILD_JOBS={jobs}", "taskset", "-c", f"0-{jobs - 1}"]


def configure(triple, out=None):
    """照目标定编译目录、程序放哪、用哪个模拟器、哪套 binutils（开头「别的架构」）。"""
    global TRIPLE, WORK, SRC, OUT, QEMU, NM, STRIP, CROSS
    TRIPLE = triple
    arch = triple.split("-")[0]
    if triple != DEFAULT_TRIPLE:
        WORK = os.path.join(ROOT, "target", f"order-{triple}")
        OUT = os.path.join(ROOT, "target", "ordered", triple)
    SRC = os.path.join(WORK, "src")
    if out:
        OUT = os.path.abspath(out)
    QEMU = f"qemu-{arch}"
    CROSS = arch != os.uname().machine
    NM, STRIP = ("llvm-nm", "llvm-strip") if CROSS else ("nm", "strip")
PROMPT = "❯".encode()
# 底栏查到目录里那一家时写出的窗口（`120/1M`）：说完一句以后等它画出来，认不出目录那一家的当场报错，不悄悄录成没有目录的样子。
WINDOW = b"/1M"
# 模拟器里等输入框、等回答最多等多久（秒）：录轨迹时模拟器每跑一块写一行，这边读得慢了它跟着等。
WAIT = float(os.environ.get("LM2_ORDER_WAIT", "600"))
# 模拟器里等 ACP 开会话（`session/new`）最多等多久（秒）：另一台测试机上量到改前改后都要 170～176 秒，机器忙时 600 秒等不到
# （2026-11-30 帮手九十四照帮手六十七的话放宽）。同样照 `LM2_ORDER_WAIT` 盖。
OPEN_WAIT = float(os.environ.get("LM2_ORDER_WAIT", "1800"))
TRACE = re.compile(rb"^Trace \d+: \S+ \[[0-9a-f]+/([0-9a-f]+)/", re.MULTILINE)
CHUNK = 1 << 22


# ---------------------------------------------------------------- 编


def gcc_ld():
    """工具链里 `gcc-ld` 那一层包装所在的目录（里面的 `ld.lld` 调工具链自带的 rust-lld）。"""
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, check=True, capture_output=True, text=True)
    verbose = subprocess.run(["rustc", "-vV"], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    host = next(line.split()[1] for line in verbose.splitlines() if line.startswith("host:"))
    wrapper = os.path.join(sysroot.stdout.strip(), "lib", "rustlib", host, "bin", "gcc-ld")
    if not os.path.exists(os.path.join(wrapper, "ld.lld")):
        raise SystemExit(f"工具链里没有 {wrapper}/ld.lld：要工具链自带的 rust-lld")
    return wrapper


# `.init`、`.fini` 挪到代码段的最前面（开头第 4 步）。两份照链接的先后拼成的（crti.o、crtn.o 各出一半），原样留着、不能丢。
HEAD = """/* tools/order.py 写的：.init、.fini 挪到代码段最前面，起来时调 _init 不再带进代码段最后那一片。 */
SECTIONS
{
  .text.head : { KEEP(*(.init)) KEEP(*(.fini)) }
}
INSERT BEFORE .text;
"""

# 丢掉展开表（开头第 5 步，照旧 litemiyu 的 `bench/no-unwind.ld`）：`INSERT` 让这几行加在 lld 默认的布局上，别的段照旧；索引段
# 没了，程序头里的 `GNU_EH_FRAME` 链接器也不再写。
NO_UNWIND = """/* tools/order.py 写的：发的程序不要展开表（panic = "abort"，标准库不带打印调用栈的那一套）。 */
SECTIONS
{
  /DISCARD/ : { *(.eh_frame) *(.eh_frame_hdr) *(.gcc_except_table .gcc_except_table.*) }
}
INSERT AFTER .text;
"""


# 标准库跟着程序一起重编（2026-11-25 项目主人定）：照发行配置
# （`opt-level = "s"`、`panic = "abort"`、整个程序一起 LTO，连同下面的 `RUSTFLAGS`：不编成位置无关的、链接参数）重编标准库，
# 打开 `optimize_for_size`（排序、整数转字这些换成小的写法）。给了 `-Zbuild-std-features` 就不带默认的特性，打印调用栈的那一套
# （`backtrace`：addr2line、gimli、object、miniz_oxide）不进程序；发的程序本来去了符号，调用栈也打不出名字。不开
# `panic_immediate_abort`、`-Zfmt-debug=none`：崩溃时照旧打 `panicked at 文件:行:列` 和原因（项目主人同意不开）。
# 要 nightly 的 cargo（`rust-toolchain.toml` 钉的那一版）和它的 `rust-src`。标准库的依赖（libc 等）照 `rust-src` 里的
# `library/Cargo.lock` 从 crates.io 取，取过一次以后 `--offline` 也编得成。
# 只在这个脚本的两遍编译（[`build`]）里开：平常的 `cargo build`、门禁、`--plain` 那一份照旧用工具链带的标准库。
BUILD_STD = {
    "CARGO_UNSTABLE_BUILD_STD": "std,panic_abort",
    "CARGO_UNSTABLE_BUILD_STD_FEATURES": "optimize_for_size",
}


def remap():
    """源码路径去掉本机的前缀（`--remap-path-prefix`）：崩溃时打的位置里记着源码文件的路径。标准库跟着重编以后它的源码在
    `<工具链>/lib/rustlib/src/rust/library/…`（rustup 的家里，在家目录下；工具链带的标准库写的是 `/rustc/<哈希>/library/…`），
    换成 `library/…`；依赖的在 `<cargo 的家>/registry/src/<索引>/ring-0.17.14/…`，换成 `ring-0.17.14/…`。不把编的人的家目录
    写进发出去的程序，程序也小一截（同 litemiyu 的 `bench/order.py`）。"""
    cargo_home = os.environ.get("CARGO_HOME") or os.path.expanduser("~/.cargo")
    sources = os.path.join(cargo_home, "registry", "src")
    flags = ""
    if os.path.isdir(sources):
        flags = "".join(f" --remap-path-prefix={os.path.join(sources, index)}/=" for index in sorted(os.listdir(sources)))
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, check=True, capture_output=True, text=True)
    std_sources = os.path.join(sysroot.stdout.strip(), "lib", "rustlib", "src", "rust")
    if not os.path.isdir(os.path.join(std_sources, "library")):
        raise SystemExit(f"工具链里没有标准库的源码（{std_sources}）：要装 rust-src 组件（rust-toolchain.toml 里写着）")
    return flags + f" --remap-path-prefix={std_sources}/="


def rustflags(order_file, head_file, map_file, hot_file, no_pie=False, unwind_file=None, split_file=None):
    """几遍编译的 `RUSTFLAGS`（几遍一字不差）。`unwind_file` 是 [`NO_UNWIND`] 写成的链接脚本，`None` 是留着展开表（`--keep-unwind`）。
    `split_file` 是基本块分段的清单（开头第 3c 步），`None` 是不拆冷块（`--no-split`、别的架构）。
    交叉时另加 `tools/cross.py` 的链接参数（clang 的 `--target`、全静态），C 编译器这些在 [`cross_env`] 里。"""
    flags = ("-C relocation-model=static " if no_pie else "") + remap().lstrip() + " " + (
        f"-C link-arg=-fuse-ld=lld -C link-arg=-B{gcc_ld()}"
        f" -C link-arg=-Wl,--symbol-ordering-file={order_file} -C link-arg=-Wl,--no-warn-symbol-ordering"
        " -C link-arg=-Wl,-z,pack-relative-relocs -C link-arg=-Wl,--icf=all"
        f" -C link-arg=-Wl,-T,{head_file}"
        # 第 4 步：链接地图用来认只读数据的输入段，`hot.ld` 是量出来的排法（第 1 步是空的那一份）。
        f" -C link-arg=-Wl,-Map={map_file} -C link-arg=-Wl,-T,{hot_file}"
    )
    if unwind_file:
        flags += f" -C link-arg=-Wl,-T,{unwind_file}"
    if split_file:
        # 第 3c 步：基本块的地址表不改代码；清单在 LTO 以后生成代码时读，内容换了不用重编依赖（参数一字不差，cargo 只重链）。
        flags += f" -C llvm-args=-basic-block-address-map -C llvm-args=-basic-block-sections={split_file}"
    if CROSS:
        import cross  # noqa: PLC0415  （cross.py 也引这个文件，放在这里引，不互相卡住）

        flags += " " + cross.link_flags(TRIPLE)
    return flags


def cross_env(flags):
    """交叉时编这个目标的环境变量（C 编译器、归档器、链接器、`RUSTFLAGS`，照 `tools/cross.py`）；不交叉的只有 `RUSTFLAGS`。"""
    if not CROSS:
        return {"RUSTFLAGS": flags}
    import cross  # noqa: PLC0415

    return cross.environment(TRIPLE, flags)


def snapshot(rev, source=None):
    """把源码拷进 `SRC`（开头「源码先拷一份」）。拷出来的文件修改时间都是现在：cargo 照修改时间认改没改，留着原来的时间的话，
    换了一版源码（比如上一次拷的是 `--rev HEAD`，这一次拷工作区）里早于上一次编译改过的文件会被当成没改，编出旧的。工作区的
    几个 crate 每次都重编（几十秒），依赖不在拷的范围里，不重编。"""
    if os.path.isdir(SRC):
        shutil.rmtree(SRC)
    os.makedirs(SRC)
    if rev:
        archive = subprocess.run(["git", "archive", "--format=tar", rev, *SOURCES], cwd=ROOT, check=True,
                                 capture_output=True).stdout
        subprocess.run(["tar", "-x", "-m", "-C", SRC], input=archive, check=True)
        return
    for name in SOURCES:
        source_path = os.path.join(source or ROOT, name)
        if os.path.isdir(source_path):
            shutil.copytree(source_path, os.path.join(SRC, name), ignore=shutil.ignore_patterns("target", "__pycache__"),
                            copy_function=shutil.copy)
        else:
            shutil.copy(source_path, os.path.join(SRC, name))


def plain():
    """照平常的参数（平常的链接器、工具链带的标准库、去符号）编一份没排过的，拷到 `target/ordered/plain/litemiyu`：和排过的同一份源码。程序名
    不改：量尺照进程名认程序。"""
    target = os.path.join(WORK, "plain")
    env = dict(os.environ, CARGO_TARGET_DIR=target)
    env.pop("RUSTFLAGS", None)
    if CROSS:
        import cross  # noqa: PLC0415

        env.update(cross.environment(TRIPLE, cross.link_flags(TRIPLE)))
    subprocess.run(cap() + ["cargo", "build", "--release", "--quiet", "-p", PACKAGE, "--target", TRIPLE],
                   cwd=SRC, env=env, check=True)
    os.makedirs(os.path.join(OUT, "plain"), exist_ok=True)
    final = os.path.join(OUT, "plain", BINARY)
    shutil.copy2(os.path.join(target, TRIPLE, "release", BINARY), final + ".tmp")
    os.replace(final + ".tmp", final)
    return final


def final_path(binary=None):
    return os.path.join(WORK, TRIPLE, "release", binary or BINARY)


def forget(package=PACKAGE, binary=BINARY):
    """删掉编好的程序，连同 cargo 留着的和它是同一个文件的那一份：cargo 下一次才会真的重链。那一份在哪照 cargo 的版本不同：
    旧的摆法在 `release/deps/litemiyu-<哈希>`，钉的这一版 nightly 的 cargo（1.101.0-nightly）换了新的摆法，在
    `release/build/lm2/<哈希>/out/litemiyu`；只删 `release/litemiyu` 的话 cargo 照留着的那一份再拷一份出来、不重链，换了清单
    也链不进去（2026-11-25 换 nightly 时碰到：第二遍链出来和空清单的那一份逐字节一样）。两种摆法都找，最后核对真的删干净了。"""
    final = final_path(binary)
    release = os.path.dirname(final)
    stem = binary.replace("-", "_") + "-"
    found = []
    deps = os.path.join(release, "deps")
    if os.path.isdir(deps):
        found += [os.path.join(deps, name) for name in os.listdir(deps) if name.startswith(stem) and "." not in name]
    built = os.path.join(release, "build", package)
    if os.path.isdir(built):
        found += [os.path.join(built, hashed, "out", binary) for hashed in os.listdir(built)]
    for path in found + [final]:
        if os.path.lexists(path):
            os.remove(path)
    # 别的摆法里还有和程序同名的可执行文件的，当场报错：不然清单悄悄不生效（[`check`] 只在链完以后才看得出）。
    for top, _dirs, names in os.walk(release):
        if binary in names and os.access(os.path.join(top, binary), os.X_OK):
            raise SystemExit(f"{os.path.join(top, binary)}：删不干净编好的程序，cargo 不会重链（又换了摆法？）")


def build(flags, package=PACKAGE, binary=BINARY):
    """编 release，不去符号（符号表用来认地址、核对清单），标准库跟着重编（[`BUILD_STD`]）。带 --target：`RUSTFLAGS` 只给
    程序本身和标准库，不给构建脚本。"""
    forget(package, binary)
    env = dict(os.environ, CARGO_TARGET_DIR=WORK, CARGO_PROFILE_RELEASE_STRIP="false", **BUILD_STD, **cross_env(flags))
    subprocess.run(cap() + ["cargo", "build", "--release", "--quiet", "-p", package, "--target", TRIPLE],
                   cwd=SRC, env=env, check=True)
    return final_path(binary)


def symbols(binary):
    """程序里每个函数：(地址, 名字)，照地址的先后。"""
    listing = subprocess.run([NM, "--defined-only", "--numeric-sort", binary],
                             check=True, capture_output=True, text=True).stdout
    found = []
    for line in listing.splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[1] in "tTwW":
            found.append((int(fields[0], 16), fields[2]))
    return found


def entry(binary):
    """ELF 头里的入口。发行的两个架构都是 64 位、小端的 ELF（`e_ident` 的第 5、6 个字节），别的样子当场报错。"""
    with open(binary, "rb") as elf:
        head = elf.read(32)
    if head[:4] != b"\x7fELF" or head[4] != 2 or head[5] != 1:
        raise SystemExit(f"{binary} 不是 64 位小端的 ELF：入口的读法只认这一种")
    return int.from_bytes(head[24:32], "little")


def text_range(binary):
    """`.text` 的 (起点, 终点)。"""
    listing = subprocess.run(["readelf", "-SW", binary], check=True, capture_output=True, text=True).stdout
    for line in listing.splitlines():
        fields = line.replace("[ ", "[").split()
        if len(fields) > 5 and fields[1] == ".text":
            start, size = int(fields[3], 16), int(fields[5], 16)
            return start, start + size
    raise SystemExit(f"{binary} 里没有 .text")


# ---------------------------------------------------------------- 录轨迹


class Reader:
    """在自己的线程里读模拟器写进管道的轨迹，交回执行过的地址（十六进制的字），照第一次出现的先后。"""

    def __init__(self, pipe):
        self.seen = {}
        self.failed = None
        self.thread = threading.Thread(target=self.read, args=(pipe,), daemon=True)
        self.thread.start()

    def read(self, pipe):
        try:
            # 打开读的一头要等模拟器打开写的一头。
            with open(pipe, "rb", buffering=0) as stream:
                rest = b""
                while True:
                    chunk = stream.read(CHUNK)
                    if not chunk:
                        break
                    chunk = rest + chunk
                    cut = chunk.rfind(b"\n") + 1
                    rest = chunk[cut:]
                    self.note(chunk[:cut])
                self.note(rest)
        except OSError as error:
            self.failed = error

    def note(self, text):
        seen = self.seen
        # 一块里大半是重复的地址：先在 C 里去重（保持先后），再挨个看。
        for address in dict.fromkeys(TRACE.findall(text)):
            if address not in seen:
                seen[address] = None

    def done(self):
        self.thread.join()
        if self.failed is not None:
            raise SystemExit(f"读不了轨迹：{self.failed}")
        if not self.seen:
            raise SystemExit("轨迹是空的：模拟器没写出来")
        return list(self.seen)


class Traced:
    """在模拟器里起一个程序，轨迹经命名管道流过来。`with` 出来时杀掉、读完，`.addresses` 是这一段跑过的地址。"""

    def __init__(self, binary, pipe, env, cwd, args=()):
        self.binary, self.pipe, self.env, self.cwd, self.args = binary, pipe, env, cwd, list(args)
        # 这一段要程序自己退出的（退出那两段，[`seg_quit`]）在这里写上该是什么样（`walks.exit_status` 的写法）；`None` 的
        # 程序要活到 `with` 出来、这边杀它（OR-1c）。
        self.expect = None

    def __enter__(self):
        self.reader = Reader(self.pipe)
        self.pid, self.fd = pty_run.spawn([QEMU, "-d", "exec,nochain", "-D", self.pipe, self.binary, *self.args],
                                          self.env, cwd=self.cwd)
        if not wait_for(self.fd, [PROMPT], WAIT):
            pty_run.kill(self.pid, self.fd)
            self.reader.done()
            raise SystemExit("模拟器里没画出输入框")
        return self

    def __exit__(self, kind, *_exc):
        # 剧本走完了才看（OR-1c）：程序活到这里（或者照这一段的要求自己退了）。半路自己没了的录到的不全，不能照常往下排。
        status = walks.exit_status(self.pid) if kind is None else None
        pty_run.kill(self.pid, self.fd)
        self.addresses = self.reader.done()
        if kind is None and status != self.expect:
            raise SystemExit(f"模拟器里的程序{'该自己退出、却是' if self.expect else '在这一段走完以前自己退了：'}"
                             f"{status or '没退出'}（要的是{self.expect or '活到最后被杀'}）")
        return False


class TracedAcp(Traced):
    """同 [`Traced`]，起的是 `litemiyu acp`（阶段 3，ACP 甲）：不画输入框，标准输入上一行一条 JSON-RPC。"""

    def __enter__(self):
        self.reader = Reader(self.pipe)
        self.pid, self.fd = pty_run.spawn([QEMU, "-d", "exec,nochain", "-D", self.pipe, self.binary, "acp"],
                                          self.env, cwd=self.cwd)
        return self


def acp_talk(traced, work, settle):
    """像编辑器那样握手、开会话、说一句「你好」、等它答完，再闲 `settle` 秒。"""
    seen = b""

    def ask(rid, method, params, mark):
        nonlocal seen
        line = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}) + "\n"
        os.write(traced.fd, line.encode())
        end = time.monotonic() + (OPEN_WAIT if method == "session/new" else WAIT)
        while time.monotonic() < end:
            seen += pty_run.pump(traced.fd, 0.2)
            if mark in seen:
                return
        raise SystemExit(f"模拟器里 ACP 的 {method} 没等到回答；最后读到的：{seen[-1500:]!r}")

    ask(1, "initialize", {"protocolVersion": 1, "clientCapabilities": {}}, b'"agentInfo"')
    ask(2, "session/new", {"cwd": work, "mcpServers": []}, b'"configOptions"')
    session = re.search(rb'"sessionId":"([0-9a-f-]+)"', seen).group(1).decode()
    ask(3, "session/prompt", {"sessionId": session, "prompt": [{"type": "text", "text": "你好"}]}, b'"stopReason"')
    pty_run.pump(traced.fd, settle)


# 排在最后的几段（全屏界面跑不到的，或者配了 MCP 服务、派子代理、起后台命令、在 herdr 里、有技能和记忆这些才跑得到的）：
# 本机那一段排在它们前面（[`native`]）；本机的拟真剧本 80 轮用到的照旧从这几段挪到本机那一段（开头第 3b 步）。录在它们后面的
# 退出、开界面那几段（[`SEGMENTS`] 的最后五段）不在这里，排的时候同样在本机那一段后面（[`native`] 照第一个 `LATER` 的段切）。
LATER = ("ACP 说一句", "MCP 说一句、调一次", "shell 里说一句（前台）",
         "shell 里说一句（后台）", "派一个子代理、等它报回来", "起一条后台命令、等它回报", "在 herdr 里起来闲着",
         "有技能、记忆时说一句", "应急模式起来闲着、说一句")


# 只在线程抢锁、让出 CPU 时才走的函数（开头第 3b 步）：模拟器、本机那一趟碰不碰得上看时机，三遍里有的录到、有的没录到。
# 标准库的锁抢不到时的那几条慢路（`Mutex::lock_contended`、`RwLock::read_contended`、`write_contended`），通道忙等时让出
# CPU 的 `sched_yield`（musl）。照名字认：前者名字里带着 crate 的哈希，只认结尾。
CONTENDED = re.compile(r"(lock|read|write)_contended$|^sched_yield$")


def mcp_call(traced, seen, settle):
    """让模型调一次假 MCP 服务的工具：回车以后等两次请求（调用、带着结果的那一次）都回完、回答画出来，核对服务真的收到了调用
    （它记下的 `seen`），再闲 `settle` 秒。"""
    before = fake_model.served()
    os.write(traced.fd, fake_model.MCP_CALL.encode())
    pty_run.pump(traced.fd, 0.5)
    os.write(traced.fd, b"\r")
    texts = [fake_model.ANSWER[-1].encode()]
    if not wait_for(traced.fd, texts, WAIT, lambda: fake_model.served() >= before + 2):
        raise SystemExit("模拟器里没等到调完 MCP 的工具以后的回答")
    with open(seen) as log:
        if '"tools/call"' not in log.read():
            raise SystemExit("假 MCP 服务没收到调用（工具没在工具面上，或者没调成）")
    pty_run.pump(traced.fd, settle)


def converse(traced, text, requests, settle, what):
    """说 `text`，等假服务器从回车起收到 `requests` 次请求、最后一次的回答画出来，再闲 `settle` 秒（[`trace`] 第 ⑧、⑨、⑪ 段）。
    最后一次请求是叫醒她的那一次（子代理的报告、后台命令跑完的回报），它到了以后画出来的回答才算。"""
    before = fake_model.served()
    os.write(traced.fd, text.encode())
    pty_run.pump(traced.fd, 0.5)
    os.write(traced.fd, b"\r")
    if not wait_for(traced.fd, [fake_model.ANSWER[-1].encode()], WAIT,
                    lambda: fake_model.served() >= before + requests):
        raise SystemExit(f"模拟器里没等到{what}（假服务器收到 {fake_model.served() - before} 次请求，要 {requests} 次）")
    pty_run.pump(traced.fd, settle)


def logged(data, marker, what):
    """核对数据目录 `data` 下面的文件（会话的日志）里写着 `marker`：剧本走的真是这一路，不是半路换了一条也凑够了请求的次数。"""
    for top, _dirs, names in os.walk(data):
        for name in names:
            try:
                with open(os.path.join(top, name), "rb") as stream:
                    if marker.encode() in stream.read():
                        return
            except OSError:
                continue
    raise SystemExit(f"{what}：数据目录的日志里没有 {marker}")


def fake_herdr(root):
    """在 `root` 下摆一个假的 herdr（`/bin/sh` 脚本，只把收到的参数一行行记进 `root/herdr.log`；同 `crates/lm2/tests/pty/herdr.rs`、
    旧程序 `bench/order.py` 的 `run_in_herdr`），交回 (要加的环境变量, 记的文件)。不碰真的 herdr：`HERDR_BIN_PATH` 指这个脚本。"""
    os.makedirs(root, exist_ok=True)
    script = os.path.join(root, "herdr")
    log = os.path.join(root, "herdr.log")
    with open(script, "w") as out:
        out.write(f"#!/bin/sh\necho \"$*\" >> '{log}'\n")
    os.chmod(script, 0o755)
    return {"HERDR_ENV": "1", "HERDR_PANE_ID": "order", "HERDR_BIN_PATH": script}, log


def herdr_idle(traced, log, settle):
    """在 herdr 的窗格里起来闲着（[`trace`] 第 ⑩ 段）：画出输入框以后等假的 herdr 收到第一条报告，再闲 `settle` 秒。"""
    end = time.monotonic() + WAIT
    while not (os.path.exists(log) and os.path.getsize(log)):
        if time.monotonic() >= end:
            raise SystemExit("模拟器里没等到报给假 herdr 的第一条报告")
        pty_run.pump(traced.fd, 0.2)
    pty_run.pump(traced.fd, settle)


def put_notes(env):
    """在 [`place`] 摆好的数据目录里放一个技能（配置目录的 `skills/notes/SKILL.md`）、记忆的目录（数据目录的 `memory/MEMORY.md`，
    带一条记忆；位置照 `crates/lm2-core/src/skills.rs`、`prompt/memory.rs`），[`trace`] 第 ⑪ 段用。原来还在工作目录里放一份项目说明
    `AGENTS.md`：2026-11-29 项目主人定回合开始不再读它，没人读了，去掉。"""
    home = env["LITEMIYU_HOME"]
    files = {
        os.path.join(home, "config", "skills", "notes", "SKILL.md"):
            "---\nname: notes\ndescription: Keeps short notes in a file.\n---\nWrite the note into notes.md.\n",
        os.path.join(home, "data", "memory", "MEMORY.md"): "- [项目主人](owner.md) — 回答用中文\n",
        os.path.join(home, "data", "memory", "owner.md"): "回答用中文。\n",
    }
    for path, text in files.items():
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as out:
            out.write(text)


def shell_say(binary, pipe, env, work, settle):
    """在 shell 里说一句的两个进程（`litemiyu shellhook`，阶段 3 的 P17；照旧程序 `bench/order.py` 的 `run_in_shell`），交回两段
    跑过的地址（[`trace`] 第 ⑦ 段）。

    前台的进程：在模拟器里起 `shellhook say`，那句话（「你好」）从标准输入给，等假服务器回完、它退出。它起的后台进程不在模拟器里
    （模拟器照系统的 `execve` 换成程序本身），照常回完这一句就退出。
    后台的进程：这边当前台，在模拟器里起 `shellhook worker`（标准输入、标准输出是伪终端，标准错误的位置上是控制线，格式照
    `crates/lm2-ui/src/shellhook/wire.rs`），交一句 [`fake_model.SHELL_CALL`]：假服务器回一次 `shell` 调用（印在光标下面的
    那一步）、再回一段话；等它交回退出码（`X`）、自己退出。新主干的后台命令、回报还没接上（P2），旧程序那一半（留下来等命令、
    `SIGUSR1`、接上新的前台印回报）等 P2 再加。"""
    me = str(os.getpid())
    # 前台的进程。
    theirs, ours = os.pipe()
    os.write(ours, "你好".encode())
    os.close(ours)
    before = fake_model.served()
    reader = Reader(pipe)
    argv = [QEMU, "-d", "exec,nochain", "-D", pipe, binary, "shellhook", "say", "--shell", "bash",
            "--shell-pid", me, "--terminal", me + "-1"]
    pid, fd = pty_run.spawn(argv, env, cwd=work, fds={0: theirs})
    os.close(theirs)
    try:
        if not wait_for(fd, [fake_model.ANSWER[-1].encode()], WAIT, lambda: fake_model.served() > before):
            raise SystemExit("模拟器里没等到假服务器的回答（在 shell 里说一句的前台那一段）")
        if not exited(pid, fd, WAIT):
            raise SystemExit("回完以后前台的进程没退出（在 shell 里说一句的前台那一段）")
        status = walks.exit_status(pid)
        if status != "退出码 0":
            raise SystemExit(f"前台的进程退出时是{status}（在 shell 里说一句的前台那一段）")
    finally:
        pty_run.kill(pid, fd)
    front = reader.done()

    # 后台的进程。
    reader = Reader(pipe)
    near, far = socket.socketpair()
    argv = [QEMU, "-d", "exec,nochain", "-D", pipe, binary, "shellhook", "worker",
            "--shell-pid", me, "--terminal", me + "-2"]
    before = fake_model.served()
    pid, fd = pty_run.spawn(argv, env, cwd=work, fds={2: far.fileno()})
    far.close()
    try:
        text = fake_model.SHELL_CALL.encode()
        near.sendall(b"M" + struct.pack("<I", len(text)) + text)
        if dismissed(near, fd, WAIT) != 0:
            raise SystemExit("后台的进程没把那一句办完（在 shell 里说一句的后台那一段）")
        if fake_model.served() < before + 2:
            raise SystemExit("后台的进程没调成 shell（假服务器没收到带着结果的那一次请求）")
        near.close()
        if not exited(pid, fd, WAIT):
            raise SystemExit("办完以后后台的进程没退出（在 shell 里说一句的后台那一段）")
        status = walks.exit_status(pid)
        if status != "退出码 0":
            raise SystemExit(f"后台的进程退出时是{status}（在 shell 里说一句的后台那一段）")
        pty_run.pump(fd, settle)
    finally:
        pty_run.kill(pid, fd)
    return front, reader.done()


def dismissed(control, fd, seconds):
    """当前台等后台的进程办完一件：一边读伪终端（不读的话它写满了会卡住），一边读控制线 `control`，等到退出码（`X` 加一个
    字节，`wire.rs`）交回它；控制线关了、等不到的交回 `None`。"""
    control.setblocking(False)
    got = b""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        pty_run.pump(fd, 0.1)
        try:
            chunk = control.recv(4096)
        except BlockingIOError:
            continue
        if not chunk:
            return None
        got += chunk
        at = got.find(b"X")
        if at >= 0 and len(got) > at + 1:
            return got[at + 1]
    return None


def exited(pid, fd, seconds):
    """等进程 `pid` 自己退出（不收尸，留给 [`pty_run.kill`]），一边读它的伪终端；等到了交回 `True`。"""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        pty_run.pump(fd, 0.1)
        try:
            with open(f"/proc/{pid}/stat") as stat:
                if stat.read().rsplit(")", 1)[1].split()[0] == "Z":
                    return True
        except OSError:
            return True
    return False


def wait_for(fd, texts, seconds, after=None):
    """读输出，等到 `texts` 里每一串都出现过；等到了交回 `True`。给了 `after` 的，它成真以前读到的不算。"""
    out = b""
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        chunk = pty_run.pump(fd, 0.2)
        if after is None or after():
            out += chunk
        if all(text in out for text in texts):
            return True
    return False


def place(root, name, url, trusted):
    """在 `root/name` 下摆好数据目录（缓存里有模型目录，供应商指向 `url` 的假服务器）和工作目录，交回 (环境, 工作目录)。"""
    home = os.path.join(root, name)
    env = fake_model.home(os.path.join(home, "data"), url, trusted, fake_model.generated())
    work = os.path.join(home, "work")
    os.makedirs(work, exist_ok=True)
    return env, work


def talk(traced, settle):
    """说一句「你好」，等回答和底栏的窗口画出来，再闲 `settle` 秒。"""
    before = fake_model.served()
    os.write(traced.fd, "你好".encode())
    pty_run.pump(traced.fd, 0.5)
    os.write(traced.fd, b"\r")
    texts = [fake_model.ANSWER[-1].encode(), WINDOW]
    if not wait_for(traced.fd, texts, WAIT, lambda: fake_model.served() > before):
        raise SystemExit("模拟器里没等到回答，或者底栏没写模型的窗口（目录里那一家没认出来）")
    pty_run.pump(traced.fd, settle)


# 说一句的那几段：假服务器等两秒再回，等着的那几帧每次都画得出来（[`servers`]）。
def servers(root):
    """这一段自己的 HTTPS 假服务器（现造的临时 CA 在 `root/certs` 下），交回 (地址, 给程序信任的证书)。每一段各起一个：几段并行
    录的时候各在自己的进程里，假服务器收到几次请求（`fake_model.served`）各数各的。"""
    fake_model.DELAY[0] = 2.0
    return fake_model.start_tls(os.path.join(root, "certs"), fake_model.REMOTE)


def seg_idle(binary, pipe, root, settle, turns):
    """① 空闲：起来、闲着，不敲字。"""
    url, trusted = servers(root)
    env, work = place(root, "idle", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, settle)
    return [("空闲", traced.addresses)]


def seg_talk(binary, pipe, root, settle, turns):
    """② 说一句：新的数据目录第一次起来说一句；同一个数据目录再起来说一句。"""
    url, trusted = servers(root)
    env, work = place(root, "talk", url, trusted)
    runs = []
    for name in ("说一句（第一次起来）", "说一句（第二次起来）"):
        with Traced(binary, pipe, env, work) as traced:
            pty_run.pump(traced.fd, 0.5)
            talk(traced, settle)
        runs.append((name, traced.addresses))
    return runs


def seg_realuse(binary, pipe, root, settle, turns):
    """③ 拟真剧本：realuse.py 的假模型（流式的思考、工具调用、带表格和代码块的回答）和小项目，跑 `turns` 轮。"""
    fake_model.DELAY[0] = 2.0
    server, url, trusted = realuse.serve_tls(os.path.join(root, "certs-realuse"))
    try:
        env, work = place(root, "realuse", url, trusted)
        seed = 1
        realuse.Model.seed, realuse.Model.project = seed, work
        realuse.Model.files = realuse.make_project(work, random.Random(seed))
        with Traced(binary, pipe, env, work) as traced:
            for n in range(1, turns + 1):
                line = f"第{n}轮：" + realuse.chinese(random.Random(seed * 7 + n), 60)
                realuse.say(traced.fd, line, n, timeout=WAIT)
            pty_run.pump(traced.fd, settle)
        return [(f"拟真剧本 {turns} 轮", traced.addresses)]
    finally:
        server.shutdown()


def seg_acp(binary, pipe, root, settle, turns):
    """④ ACP（实验，帮手十七）：像编辑器那样说一句。排在最后：全屏三段跑到的先后不变。"""
    url, trusted = servers(root)
    env, work = place(root, "acp", url, trusted)
    with TracedAcp(binary, pipe, env, work) as traced:
        acp_talk(traced, work, settle)
    return [("ACP 说一句", traced.addresses)]


def seg_mcp(binary, pipe, root, settle, turns):
    """⑤ MCP（帮手十九）：配了一个标准输入输出的 MCP 服务（`bench/fake_mcp.sh`），说一句、再让模型调一次它的工具。同样排在最后。"""
    url, trusted = servers(root)
    env, work = place(root, "mcp", url, trusted)
    seen = os.path.join(root, "mcp", "seen")
    fake_model.add_mcp(os.path.join(root, "mcp", "data"), seen)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        talk(traced, settle)
        mcp_call(traced, seen, settle)
    return [("MCP 说一句、调一次", traced.addresses)]


def seg_shell(binary, pipe, root, settle, turns):
    """⑦ 在 shell 里说一句（阶段 3 的 P17，帮手二十四加的）：前台 `shellhook say` 一段、后台 `shellhook worker` 一段（[`shell_say`]）。
    同样排在最后：只有在 shell 里说话才走这一路（前台管终端、后台印在光标下面）。"""
    url, trusted = servers(root)
    env, work = place(root, "shell", url, trusted)
    front, back = shell_say(binary, pipe, env, work, settle)
    return [("shell 里说一句（前台）", front), ("shell 里说一句（后台）", back)]


# 下面几段是帮手二十九加的（2026-11-26），同样排在最后、各自新的数据目录：帮手二十五到二十八量到这几样跑着时比说一句多出几百
# kB 到 1 MB 多，大头是这几路的代码页没排进清单、散在代码段各处。
def seg_subagent(binary, pipe, root, settle, turns):
    """⑧ 派一个子代理、等它报回来（阶段 3 的 P1）：说 `fake_model.SUBAGENT`，主会话在后台跑一次 `litemiyu tool agent`（CT-3 起子代理
    只经命令派，2026-12-14 CT-3d；原来是调原生的 `subagent`）、拿到「放到后台了」的结果说一句；子会话在自己的线程上调一次 `shell`
    （`SUBAGENT_COMMAND`）、拿到结果说一句，这一句是它的报告；那条后台命令印出报告、结束，回报叫醒主会话再说一句。一共五次请求。"""
    url, trusted = servers(root)
    env, work = place(root, "subagent", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        converse(traced, fake_model.SUBAGENT, 5, settle, "子代理报回来以后主会话的回答")
    logged(env["LITEMIYU_HOME"], "<subagent-report", "派一个子代理那一段")
    return [("派一个子代理、等它报回来", traced.addresses)]


def seg_background(binary, pipe, root, settle, turns):
    """⑨ 起一条后台命令、等它回报（阶段 3 的 P2）：说 `fake_model.BACKGROUND`，她调一次放到后台的 `shell`（`sleep 3; echo done`）、
    拿到「开始了」的结果说一句；命令跑完的回报叫醒她再说一句。一共三次请求。"""
    url, trusted = servers(root)
    env, work = place(root, "background", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        converse(traced, fake_model.BACKGROUND, 3, settle, "后台命令回报以后的回答")
    logged(env["LITEMIYU_HOME"], "<command-ended", "起一条后台命令那一段")
    return [("起一条后台命令、等它回报", traced.addresses)]


def seg_herdr(binary, pipe, root, settle, turns):
    """⑩ 在 herdr 的窗格里起来闲着（阶段 3 的 P16；照旧程序 `bench/order.py` 的 `run_in_herdr`，LM-21）：环境变量指向临时目录里
    假的 herdr（[`fake_herdr`]），起来、等它收到第一条报告、闲一会儿，不说话。在 herdr 里一起来就起一条上报的线程、起一次子进程，
    前面几段一个都录不到。"""
    url, trusted = servers(root)
    env, work = place(root, "herdr", url, trusted)
    more, log = fake_herdr(os.path.join(root, "herdr", "fake"))
    with Traced(binary, pipe, dict(env, **more), work) as traced:
        herdr_idle(traced, log, settle)
    return [("在 herdr 里起来闲着", traced.addresses)]


def seg_notes(binary, pipe, root, settle, turns):
    """⑪ 回合开始读技能、记忆（阶段 3 的 P10、P13）：数据目录里放好一个技能、记忆的目录（[`put_notes`]），说一句「你好」。这两样
    没有的时候回合开始也找一遍（说一句那一段录得到），有的时候读文件、认技能开头的那几行、包外壳的这几路才走到。不放进说一句
    那一段的数据目录：那一段跑到的先后、量尺第 2 条量的数据目录（没有这两样）都不变。"""
    url, trusted = servers(root)
    env, work = place(root, "notes", url, trusted)
    put_notes(env)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        converse(traced, "你好", 1, settle, "有技能、记忆时说一句的回答")
    # 日志里核对两样都交给她了：记忆的目录里那一行、技能列表里那一个（定下的那一份记在日志里）。
    for marker in ("[项目主人](owner.md)", "notes: Keeps short notes"):
        logged(env["LITEMIYU_HOME"], marker, "有技能、记忆时说一句那一段")
    return [("有技能、记忆时说一句", traced.addresses)]


def seg_rescue(binary, pipe, root, settle, turns):
    """⑫ 应急模式起来闲着、说一句（阶段 3 的 P14；帮手三十量到应急模式起来闲着 2424 kB、比平常起来多 1.7 MB，几乎都是这一路的
    代码页和只读数据：读命令行和环境变量、备好那一份配置、进应急模式的界面；帮手二十九加的）。数据目录照旧摆好（同帮手三十的
    `rescue_rss.py`：配置、模型目录都在，应急模式读得了的配置照用），只在起程序时加 `--rescue`；起来闲一会儿，再说一句「你好」。"""
    url, trusted = servers(root)
    env, work = place(root, "rescue", url, trusted)
    with Traced(binary, pipe, env, work, ["--rescue"]) as traced:
        pty_run.pump(traced.fd, settle)
        talk(traced, settle)
    return [("应急模式起来闲着、说一句", traced.addresses)]


# 退出那两段（[`seg_quit`]）程序自己退出时该是什么样（`walks.exit_status` 的写法）：收到 SIGTERM 的照 128 加信号号退出
# （`crates/lm2-ui/src/term/signals.rs`），按键退出的 0。2026-12-05 在模拟器里量的。
QUIT_STATUS = {"TERM": "退出码 143", "key": "退出码 0"}


def seg_quit(name, quit):
    """⑬⑭ 退出那一条路（2026-11-27 帮手四十七）：起来、说一句，再收到 SIGTERM 退出；另一个数据目录起来、说一句，再按 Ctrl+D 退出。
    前面几段都是被杀掉的（[`Traced`] 出来时 `SIGKILL`），退出、收尾的函数一个都没录到，散在代码段各处：内存紧的时候退出要一处
    一处缺页（帮手三十二量到按键退出 10～26 秒）。录下来排在最后，收尾的那一截挨在一起。程序自己退，等它退完再出来。"""

    def run(binary, pipe, root, settle, turns):
        url, trusted = servers(root)
        env, work = place(root, f"quit-{quit}", url, trusted)
        with Traced(binary, pipe, env, work) as traced:
            pty_run.pump(traced.fd, 0.5)
            talk(traced, settle)
            # 走完了（OR-1c）：程序照这一条路自己退出，退出码照 [`QUIT_STATUS`]。
            traced.expect = QUIT_STATUS[quit]
            if quit == "TERM":
                os.kill(traced.pid, signal.SIGTERM)
            else:
                os.write(traced.fd, b"\x04")
            if not exited(traced.pid, traced.fd, WAIT):
                raise SystemExit(f"模拟器里没退出：{name}")
        return [(name, traced.addresses)]

    return run


class Screen:
    """读模拟器里那个程序的伪终端、还原屏幕（`bench/vt.py`），等屏幕上出现、消失某段字（第 ⑮⑯⑰ 段用：开关一个界面以后，画出来的
    只是改了的那几格，照字节流认不出整句）。"""

    def __init__(self, traced):
        self.fd = traced.fd
        self.screen = vt.Screen(pty_run.ROWS, pty_run.COLS)

    def pump(self, seconds):
        self.screen.feed(pty_run.pump(self.fd, seconds))

    def wait(self, ok, what):
        end = time.monotonic() + WAIT
        while not ok(self.screen.text()):
            if time.monotonic() >= end:
                # 卡住时屏幕上是什么，记进这一段的日志（`task.log`）。
                print(self.screen.text(), file=sys.stderr, flush=True)
                raise SystemExit(f"模拟器里没等到{what}")
            self.pump(0.2)

    def quiet(self, seconds=2.0):
        """等它画完：连着 `seconds` 秒没有新的输出（模拟器里一帧要画多久说不准，不睡固定的时间）。最多等 [`SETTLE_CAP`] 秒：
        有的界面一直在动（转圈、闪的光标），等不到不出声的时候（2026-11-28 量到第 ⑯ 段照 `WAIT` 等了五分钟以上）。"""
        end = time.monotonic() + SETTLE_CAP
        while time.monotonic() < end:
            chunk = pty_run.pump(self.fd, seconds)
            self.screen.feed(chunk)
            if not chunk:
                return

    def press(self, keys):
        os.write(self.fd, keys)
        self.quiet()

    def command(self, name):
        """在输入框里敲一条斜杠命令（命令列表跟着弹出来、筛），等整条命令画进输入框再回车。2026-11-28 帮手七十一：只等「不出声」
        的话，模拟器里录轨迹时程序慢、两秒没输出不等于字都处理完了，回车早了，选中的会是只筛了一半的那一条。"""
        os.write(self.fd, name.encode())
        self.quiet()
        self.wait(lambda s: name in s, f"输入框里的 {name}")
        self.quiet()
        os.write(self.fd, b"\r")


DOWN, ESC = b"\x1b[B", b"\x1b"
# [`Screen.quiet`] 最多等几秒。
SETTLE_CAP = 20.0


def step(what):
    """第 ⑮⑯⑰ 段走到哪一步，记进这一段的日志（`task.log`），卡住时看得出卡在哪。"""
    print(f"{time.strftime('%H:%M:%S')} {what}", file=sys.stderr, flush=True)


def seg_config(binary, pipe, root, settle, turns):
    """⑮ 开一次设置页（2026-11-28 帮手六十二）：起来、说一句，`/config` 开设置页（敲 `/` 时命令列表也弹出来），进第一页「通用」、往下
    挪十格，回主菜单，往下一格进第二页，回主菜单，关掉。帮手五十七、六十二量到前面几段都没录到这一路：头一次开设置页多进来
    1.5 MB 代码，光是敲一个 `/` 弹出命令列表就多进来 740 kB。按键照 `crates/lm2/tests/pty/settings_keys.rs`。

    CF-1（2026-12-05）以后设置页在 `litemiyu config` 的子进程里跑，模拟器只跟着对话进程：这一段录到的只有对话进程让出终端、
    起子进程、接回来、整帧重画那一截。设置页自己的函数在 `tools/walks.py` 的 `settings` 那一件里录（`walks.SETTINGS_PROCESS`）。"""
    url, trusted = servers(root)
    env, work = place(root, "config", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        talk(traced, settle)
        screen = Screen(traced)
        step("开设置页")
        screen.command("/config")
        screen.wait(lambda s: "Enter 进入" in s, "设置页的主菜单")
        screen.press(b"\r")
        screen.wait(lambda s: "◉ 通用" in s, "设置页的通用页")
        for _ in range(10):
            screen.press(DOWN)
        screen.press(ESC)
        screen.wait(lambda s: "Enter 进入" in s, "从通用页回主菜单")
        screen.press(DOWN)
        screen.press(b"\r")
        screen.press(ESC)
        screen.wait(lambda s: "Enter 进入" in s, "从第二页回主菜单")
        screen.press(ESC)
        screen.wait(lambda s: "● 配置" not in s, "关上设置页")
        step("关上了设置页")
        pty_run.pump(traced.fd, settle)
    return [("开一次设置页", traced.addresses)]


# 第 ⑯ 段依次开、关的几样（斜杠命令，开了以后按 Esc 关上）。
PANELS = ("/help", "/model", "/sessions", "/files")


def seg_panels(binary, pipe, root, settle, turns):
    """⑯ 开一次帮助、模型列表、会话列表、改过的文件那一页（2026-11-28 帮手六十二）：起来、说一句，依次敲 [`PANELS`] 里的命令，
    等画完、按 Esc 关上。前面几段一个都没开过：照第 ⑮ 段排过以后，头一次开它们各还多进来几百 kB（`bench/coldpath.py`）。"""
    url, trusted = servers(root)
    env, work = place(root, "panels", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        talk(traced, settle)
        screen = Screen(traced)
        for name in PANELS:
            step(f"开 {name}")
            screen.command(name)
            screen.quiet()
            screen.press(ESC)
        pty_run.pump(traced.fd, settle)
    return [("开帮助、模型列表、会话列表、文件页", traced.addresses)]


def seg_patch(binary, pipe, root, settle, turns):
    """⑰ 经命令改一次文件、再看一次（2026-12-14 CT-3d，原来这一段是帮手六十二加的「在抽屉里答一次提问」，CT-3 删了 `ask_user`）：
    说 `fake_patch.SAY`，假模型调一次 `shell` 跑 `litemiyu tool apply_patch`（经会话的通道办、记内层调用、界面画「调用了」那一行），
    再调一次原生的 `view` 看改好的文件，最后说一句（`bench/fake_patch.py`，一共三次请求）。核对文件真的改成了、日志里有内层调用。"""
    fake_patch.install()
    url, trusted = servers(root)
    env, work = place(root, "patch", url, trusted)
    with Traced(binary, pipe, env, work) as traced:
        pty_run.pump(traced.fd, 0.5)
        step("说要改文件的那句")
        converse(traced, fake_patch.SAY, 3, settle, "改完、看完以后的回答")
    with open(os.path.join(work, fake_patch.FILE), encoding="utf-8") as f:
        if f.read() != fake_patch.RESULT:
            raise SystemExit("经命令改一次文件那一段：补丁没有照样写成")
    logged(env["LITEMIYU_HOME"], '"k":"inner"', "经命令改一次文件那一段")
    return [("经命令改一次文件、再看一次", traced.addresses)]


def seg_real(binary, pipe, root, settle, turns):
    """⑱ 真实用法那一路（`realwalk.py`，2026-12-07 RL-3）：照项目主人在真终端里的 22 步走一遍。录它是为了第 3c 步拆冷块：拆法照这一步
    的轨迹定冷热，原来真用时走到的块有一大截被当成冷的拆出去（RL-1：真用一阵执行到 222 个冷的部分、全长 522 kB、执行过 70 kB），
    执行到一处就带进一片。数据目录同 `layout.xdg_home`（XDG、HTTPS、先用过几次）。"""
    import realwalk  # noqa: PLC0415
    work = realwalk.project(root)
    server = pace.Server(os.path.join(root, "certs-real"), work)
    try:
        env = layout.xdg_home(root, server)
        for _ in range(realwalk.PRIOR):
            pid, fd = pty_run.spawn([binary], env, cwd=work)
            try:
                walks.wait_prompt(fd, 120)
                pace.say(server, fd, pty_run.pump, "S3", timeout=300)
                pty_run.pump(fd, 1.0)
            finally:
                pty_run.kill(pid, fd)
        with Traced(binary, pipe, env, work) as traced:
            realwalk.run(server, traced.fd, lambda _name: None, slow=layout.REAL_SLOW)
        return [("真实用法", traced.addresses)]
    finally:
        server.close()


# 录轨迹的各段，照排的先后（前一段跑到的排在前面，后一段新跑到的接在后面；开头第 2 步）。每一段各用自己新的数据目录、自己的
# 假服务器、自己的模拟器进程，互不相干，所以可以几段同时录（[`trace`] 的 `jobs`）；先后只在最后并清单时用（[`first_touch`]）。
SEGMENTS = (
    ("idle", seg_idle), ("talk", seg_talk), ("realuse", seg_realuse), ("acp", seg_acp), ("mcp", seg_mcp),
    ("shell", seg_shell), ("subagent", seg_subagent), ("background", seg_background),
    ("herdr", seg_herdr), ("notes", seg_notes), ("rescue", seg_rescue),
    ("quit-TERM", seg_quit("起来、说一句、收到 SIGTERM 退出", "TERM")), ("quit-key", seg_quit("起来、说一句、按键退出", "key")),
    ("config", seg_config), ("panels", seg_panels), ("patch", seg_patch), ("real", seg_real),
)


def segment_keys(turns, idle_only):
    """这一次要录的段（照 [`SEGMENTS`] 的先后）：`--idle-only` 只录空闲，`--turns 0` 不录拟真剧本。"""
    if idle_only:
        return ["idle"]
    return [key for key, _ in SEGMENTS if key != "realuse" or turns]


def run_segment(key, binary, root, settle, turns):
    """在这个进程里录一段，交回 [(段名, 跑过的地址)]。命名管道、数据目录都在 `root` 下（这一段自己的）。"""
    os.makedirs(root, exist_ok=True)
    pipe = os.path.join(root, "trace.fifo")
    if not os.path.exists(pipe):
        os.mkfifo(pipe)
    return dict(SEGMENTS)[key](binary, pipe, root, settle, turns)


def first_touch(runs, table, binary):
    """各段跑过的地址换成函数名，照第一次跑到的先后；交回 (清单, 各段新添的个数)。地址减去装载的起点：每一段的第一块就是
    程序的入口。"""
    starts = [address for address, _ in table]
    low, high = text_range(binary)
    start_at = entry(binary)
    order, seen, added = [], set(), []
    for name, addresses in runs:
        base = int(addresses[0], 16) - start_at
        if base % 4096:
            raise SystemExit(f"{name}：第一块 {addresses[0]} 不是程序的入口（起点没对齐到页）")
        before = len(order)
        for text in addresses:
            address = int(text, 16) - base
            if not low <= address < high:
                continue
            at = bisect.bisect_right(starts, address) - 1
            if at < 0:
                continue
            symbol = table[at][1]
            if symbol not in seen:
                seen.add(symbol)
                order.append(symbol)
        added.append((name, len(order) - before))
    return order, added


def segment_names(runs, table, binary):
    """各段跑过的函数：{段名: 名字的集合}（地址换名字同 [`first_touch`]）。第 3e 步（`tools/layout.py`）照它算各功能那几段。"""
    starts = [address for address, _ in table]
    low, high = text_range(binary)
    start_at = entry(binary)
    out = {}
    for name, addresses in runs:
        base = int(addresses[0], 16) - start_at
        got = out.setdefault(name, set())
        for text in addresses:
            address = int(text, 16) - base
            if low <= address < high:
                at = bisect.bisect_right(starts, address) - 1
                if at >= 0:
                    got.add(table[at][1])
    return out


# ---------------------------------------------------------------- 排只读数据


# 说一句的那几次量只读数据：一次没量成的再试，最多这么多次。被 gdb 拦着走的程序偶尔会走岔（内核替它读只读数据的那种系统调用
# 会报地址不对，见 `rodata.py`）。
TRIES = 3


def rodata_group(key, binary, map_file, root):
    """量一组只读数据（开头第 4 步的四组之一，[`RODATA_GROUPS`]），交回 {"names": [每次读到的], "rests": [每次放开的页上没记到的],
    "notes": [每次的说明]}。每组各用自己的数据目录、自己的假服务器（`root` 是这一组自己的），几组可以同时量（[`run_tasks`]）。"""
    fake_model.DELAY[0] = 2.0
    url, trusted = fake_model.start_tls(os.path.join(root, "certs-rodata"), fake_model.REMOTE)
    out = {"names": [], "rests": [], "notes": []}
    answer = fake_model.ANSWER[-1].encode()

    def tried(what, read, enough=True):
        # 一次没量成的再试，最多 TRIES 次（被 gdb 拦着走的程序偶尔会走岔；读到的输入段太少的也算没量成）。
        for attempt in range(TRIES):
            try:
                names, rest, note = read()
            except SystemExit as failed:
                if attempt + 1 == TRIES:
                    raise
                print(f"{what}那一次量只读数据没量成，再试：{failed}", file=sys.stderr, flush=True)
                continue
            if not enough or len(names) >= rodata.FEWEST:
                return names, rest, note
            if attempt + 1 == TRIES:
                break
            # 偶尔一次只读到二三十个就停了（2026-11-25 碰到过一次，下一次照常）：再试，几次都这样的才算没量成。
            print(f"{what}那一次量只读数据只读到 {len(names)} 个输入段，再试", file=sys.stderr, flush=True)
        raise SystemExit(f"{what}量只读数据只读到 {len(names)} 个输入段：没量成")

    if key == "idle":
        # 同一个数据目录起来闲着两次（第一次是新的数据目录，第二次是日常起来的样子）。
        env, work = place(root, "rodata-idle", url, trusted)
        for _ in range(2):
            names, _rest, note = tried("空闲", lambda: rodata.read(binary, map_file, env, work, root))
            out["names"].append(names)
            out["notes"].append("空闲 " + note)
    elif key in ("talk", "shell"):
        # 说一句：另一个数据目录连 HTTPS 假服务器说一句、等回完、闲下来，同一个数据目录再来一次。
        # 调一次 shell（帮手十九，2026-11-25）：每次调 `shell` 都先认一遍高危（阶段 3 起全屏也问人），认高危那一路读的只读数据
        # 空闲、说一句都读不到。另一个数据目录说一句让假模型调一次 `shell`，等两次请求（调用、带着结果的那一次）都回完、回答
        # 画出来；同一个数据目录再来一次。新读到的接在说一句的后面（`arrange` 照先后合）。
        said, requests, what = ("你好", 1, "说一句") if key == "talk" else (fake_model.SHELL_CALL, 2, "调一次 shell")
        env, work = place(root, f"rodata-{key}", url, trusted)
        for _ in range(2):
            def once():
                before = fake_model.served()

                def drawn(seen):
                    return fake_model.served() >= before + requests and answer in seen and WINDOW in seen

                return rodata.read(binary, map_file, env, work, root, said=said.encode(), until=drawn)

            names, rest, note = tried(what, once)
            out["names"].append(names)
            out["rests"].append(rest)
            out["notes"].append(f"{what} " + note)
    elif key == "herdr":
        # 在 herdr 的窗格里起来闲着（帮手二十九，2026-11-26；同 [`trace`] 第 ⑩ 段）：再另一个数据目录，环境变量指向假的 herdr，起来
        # 闲着两次（第一次是新的数据目录）。认出在 herdr 里、起上报的线程、拼参数读的只读数据，前面几次都读不到（帮手二十六量到在 herdr
        # 里空闲时只读数据 136 → 456 kB）。新读到的交给 `arrange` 的 `later`，排在前面几次读到的后面，不改前面几截的位置。
        # 假的 herdr 在这里收不到报告：gdb 底下起的子进程和程序共用那几段设成不可读的只读数据，`exec` 以前一读就收到 SIGSEGV 死掉
        # （2026-11-26 核对过，「调一次 shell」那两次的命令也是这样，日志里工具的结果是「Killed by signal 11」）。所以这里只认读到的
        # 输入段够不够数，假 herdr 收没收到照实写进说明；子进程那一头读的（musl 起子进程的那几个函数）这里录不到。
        env, work = place(root, "rodata-herdr", url, trusted)
        for n in range(2):
            logs = []

            def once(n=n):
                more, log = fake_herdr(os.path.join(root, "rodata-herdr", f"fake-{n}-{len(logs)}"))
                logs.append(log)
                return rodata.read(binary, map_file, dict(env, **more), work, root)

            names, _rest, note = tried("herdr 里", once)
            log = logs[-1]
            reported = os.path.exists(log) and os.path.getsize(log) > 0
            out["names"].append(names)
            out["notes"].append(f"herdr 里空闲 {note}（假 herdr {'收到了' if reported else '没收到'}报告）")
    else:
        raise SystemExit(f"不认识的只读数据组：{key}")
    return out


# 量只读数据的四组（开头第 4 步），照排的先后：空闲读到的在最前；说一句、调一次 shell 新读到的接在后面；herdr 里的交给 `arrange`
# 的 `later`。
RODATA_GROUPS = ("idle", "talk", "shell", "herdr")


def read_data(results, map_file, walked=()):
    """四组量到的（[`rodata_group`] 交回的，照组名）并成最后的排法，交回 (名字照排的先后, 每次的说明)。只有空闲一组的（`--idle-only`）
    同原来一样只照空闲那两次排。"""
    idle = results["idle"]["names"]
    talked, rests, later, notes = [], [], [], list(results["idle"]["notes"])
    for key in ("talk", "shell"):
        if key in results:
            talked += results[key]["names"]
            rests += results[key]["rests"]
            notes += results[key]["notes"]
    if "herdr" in results:
        later += results["herdr"]["names"]
        notes += results["herdr"]["notes"]
    names, note = rodata.arrange(idle, talked, rests, rodata.sizes(map_file), later, walked)
    return names, notes + [note]


# ---------------------------------------------------------------- 几段同时录


def run_task(task, binary, map_file, root, settle, turns):
    """在这个进程里做一件（录一段轨迹 `trace:<段>`，或者量一组只读数据 `rodata:<组>`），交回能写成 JSON 的结果：轨迹是
    [[段名, [地址（十六进制的字）…]]…]，只读数据是 [`rodata_group`] 交回的那一份。"""
    kind, key = task.split(":", 1)
    os.makedirs(root, exist_ok=True)
    if kind == "trace":
        return [[name, [a.decode() if isinstance(a, bytes) else a for a in addresses]]
                for name, addresses in run_segment(key, binary, root, settle, turns)]
    if kind == "rodata":
        return rodata_group(key, binary, map_file, root)
    if kind == "native":
        return native_task(int(key), binary, root, turns)
    if kind == "late":
        # 本机那一段的第二遍（[`late_tasks`]）：种子 1 的拟真剧本，断点照这一份自己的 `todo.json`。
        return native_task(1, binary, root, turns)
    if kind == "cov":
        # 第 3e 步（`tools/layout.py`）：在 qemu 里带插件录一件的位图。插件在上一层目录里（[`record`] 编的）。
        return layout.record(key, binary, root, os.path.join(os.path.dirname(root), LAYOUT_PLUGIN), QEMU)
    if kind == "walk":
        # 第 3d 步（`tools/walks.py`）：断点照 [`record`] 写在上一层目录里的那一份。没走完的重来，三遍都不成的报错（OR-1c）。
        return walks.run(key, binary, root, todo=os.path.join(os.path.dirname(root), WALK_TODO), map_file=map_file)
    raise SystemExit(f"不认识的活：{task}")


def run_tasks(tasks, binary, map_file, root, settle, turns, jobs):
    """做完 `tasks` 里的每一件，交回 {活: 结果}。`jobs` 是同时做几件：1 是在这个进程里一件接一件（同原来）；大于 1 的每件起一个
    子进程（还是这个脚本，`--task`），同时最多 `jobs` 个：各段的假服务器、数到的请求次数、临时 CA、端口、命名管道、数据目录都是
    那个子进程自己的，互不相干。一件做砸了的停掉别的、报它的日志的最后几行。每件的日志在 `root/<活>/task.log`。"""
    results = {}
    if jobs <= 1:
        for task in tasks:
            results[task] = run_task(task, binary, map_file, os.path.join(root, task.replace(":", "-")), settle, turns)
        return results
    waiting, running = list(tasks), {}
    me = os.path.abspath(__file__)
    try:
        while waiting or running:
            while waiting and len(running) < jobs:
                task = waiting.pop(0)
                here = os.path.join(root, task.replace(":", "-"))
                os.makedirs(here, exist_ok=True)
                log = open(os.path.join(here, "task.log"), "w")
                argv = [sys.executable, "-I", me, "--task", task, "--task-binary", binary, "--task-map", map_file or "",
                        "--task-root", here, "--task-out", os.path.join(here, "result.json"),
                        "--settle", str(settle), "--turns", str(turns), "--target", TRIPLE]
                running[task] = (subprocess.Popen(argv, stdout=log, stderr=subprocess.STDOUT), here, log)
            for task, (proc, here, log) in list(running.items()):
                code = proc.poll()
                if code is None:
                    continue
                log.close()
                del running[task]
                if code != 0:
                    with open(os.path.join(here, "task.log"), errors="replace") as f:
                        tail = f.read()[-1500:]
                    raise SystemExit(f"{task} 没做成（退出码 {code}）：\n{tail}")
                with open(os.path.join(here, "result.json")) as f:
                    results[task] = json.load(f)
            time.sleep(0.2)
    finally:
        for proc, _here, log in running.values():
            proc.kill()
            proc.wait()
            log.close()
    return results


def task_main(args):
    """子进程那一头（[`run_tasks`]）：做一件，结果写进 `--task-out`（先写别的名字、写完再改名：读的一头只会读到完整的）。"""
    result = run_task(args.task, args.task_binary, args.task_map or None, args.task_root, args.settle, args.turns)
    temp = args.task_out + ".part"
    with open(temp, "w") as out:
        json.dump(result, out, ensure_ascii=False)
    os.replace(temp, args.task_out)


# ---------------------------------------------------------------- 核对


def check(binary, order, hot):
    """清单最前面的函数要排在代码段的最前面、挨在一起：交回清单前 200 个里排在代码段前 1/4 的有几成，和代码段多大。排了只读
    数据的（`hot` 不空），`.rodata.hot` 要在。"""
    if hot:
        listing = subprocess.run(["readelf", "-SW", binary], check=True, capture_output=True, text=True).stdout
        if " .rodata.hot " not in listing:
            raise SystemExit("链出来的程序里没有 .rodata.hot：hot.ld 没起作用")
    where = {}
    for address, name in symbols(binary):
        where.setdefault(name, address)
    low, high = text_range(binary)
    head = [where[name] for name in order[:200] if name in where]
    if not head:
        raise SystemExit("清单前面的函数在链出来的程序里一个都找不到：名字对不上")
    near = sum(1 for address in head if address < low + (high - low) // 4)
    if near * 10 < len(head) * 9:
        raise SystemExit(f"清单前 200 个函数只有 {near}/{len(head)} 个排在代码段的前 1/4：清单没生效")
    return near, len(head), high - low


def install(binary, final):
    """去符号（拆冷块时连同基本块的地址表 `.llvm_bb_addr_map`：只给排函数用，程序跑的时候用不上），拷到 `final`（先写别的名字、
    写完再改名）。"""
    os.makedirs(os.path.dirname(final), exist_ok=True)
    shutil.copy2(binary, final + ".tmp")
    subprocess.run([STRIP, "--strip-all", f"--remove-section={bbsplit.SECTION}", final + ".tmp"], check=True)
    os.replace(final + ".tmp", final)


def reuse(reused, flags, files, started):
    """`--reuse`（开头「借用清单」）：不录轨迹、不量只读数据，拿以前录的清单（和 hot.ld、基本块的清单）直接链一遍，去符号，拷到 `OUT`。
    清单里的名字在这一份程序里对不上的（改过的函数、链接时优化以后后缀变了的），链接器不认、落到后面；印出对上了几个。"""
    with open(files["order"], "w") as out:
        out.write("\n".join(reused["order"]) + "\n")
    if reused["hot"] is not None:
        with open(files["hot"], "w") as out:
            out.write(reused["hot"])
    if files["split"] and reused["split"] is not None:
        with open(files["split"], "w") as out:
            out.write(reused["split"])
    binary = build(flags)
    names = {name for _, name in symbols(binary)}
    matched = sum(1 for name in reused["order"] if name in names)
    hot_note = "没有 hot.ld，只读数据照默认的排"
    hot_whole = reused["hot"] is None
    if reused["hot"] is not None:
        listing = subprocess.run(["readelf", "-SW", binary], check=True, capture_output=True, text=True).stdout
        # hot.ld 里的输入段名字带着各个包的哈希（`.rodata..Lanon.<哈希>.<序号>`），改过的包整包都换了名字，对不上的照默认排。
        wanted = [p for line in reused["hot"].splitlines() if line.strip().startswith("*(")
                  for p in line.strip()[2:-1].split() if "*" not in p]
        have = {name for _, _, name in rodata.sections(os.path.join(WORK, "link.map"))}
        found = sum(1 for p in wanted if p in have)
        hot_whole = found == len(wanted) and " .rodata.hot " in listing
        hot_note = (f"hot.ld 里 {len(wanted)} 个输入段对上了 {found} 个"
                    + ("" if " .rodata.hot " in listing else "（链出来没有 .rodata.hot）"))
    split_note = "不拆冷块"
    if files["split"]:
        if reused["split"] is None:
            split_note = "旁边没有基本块的清单 bbsections.txt，没拆冷块"
        else:
            # 借来的基本块清单对不上的不停下（同函数清单，只能看趋势），印出对上了几成。
            split_note = bbsplit.verify(binary, files["split"], strict=False)
    final = os.path.join(OUT, BINARY)
    install(binary, final)
    # 函数、只读数据全对上的（照发版时存下的清单重新出同一份程序，开头「两种用法」的第二种）不说「只能看趋势」。
    tail = ("清单全对上了" if matched == len(reused["order"]) and hot_whole else
            "这样排出来的只能看趋势，交回的数、和红线比的数要完整录过的")
    print(f"借用清单：{len(reused['order'])} 个名字里 {matched} 个在这一份程序里对上了；{hot_note}；{split_note}。{tail}", flush=True)
    print(f"{final}：{os.path.getsize(final)} 字节，一共 {time.monotonic() - started:.0f} 秒")


def listed(path, flags, files, started):
    """`--listed`（开头「别的架构」，龙芯）：照空清单编一遍，带符号的那一份拷到 `WORK/listed-base/`（在龙芯的机器上照它录清单），
    照它的符号表把仓库里的名字清单换成符号，再照 [`reuse`] 链一遍、核对、去符号。清单还没有、是空的：只编带符号的那一份，退出码 1。"""
    import loongarch64_order  # noqa: PLC0415

    binary = build(flags)
    base = os.path.join(WORK, "listed-base", BINARY)
    os.makedirs(os.path.dirname(base), exist_ok=True)
    shutil.copy2(binary, base)
    if not os.path.exists(path) or not loongarch64_order.read_lines(path):
        raise SystemExit(f"{path} 还没有、或者是空的：只编了没排过的带符号的一份 {base}，照 bench/loongarch64_order.py 开头录")
    order, note = loongarch64_order.translate(base, path, NM)
    print(f"照清单排：{note}", flush=True)
    reuse({"order": order, "hot": None, "split": None}, flags, files, started)
    near, head, size = check(final_path(), order, None)
    print(f"核对：清单前 {head} 个函数里 {near} 个排在代码段（{size // 1024} kB）的前 1/4", flush=True)


def bin_name(crate):
    """`crates/<crate>/Cargo.toml` 里 `[[bin]]` 的 `name`（只认一个程序的 crate）。"""
    manifest = os.path.join(SRC, "crates", crate, "Cargo.toml")
    if not os.path.isfile(manifest):
        raise SystemExit(f"没有 crates/{crate}")
    with open(manifest) as f:
        names = re.findall(r'^\[\[bin\]\]\s*\nname\s*=\s*"([^"]+)"', f.read(), re.MULTILINE)
    if len(names) != 1:
        raise SystemExit(f"crates/{crate}/Cargo.toml 里该有一个 [[bin]]，有 {len(names)} 个")
    return names[0]


def unordered(flags, crate, started):
    """`--unordered`：照排函数同样的参数（清单、`hot.ld`、基本块的清单都是空的）编 `crate` 的程序，去符号，拷到 `OUT/<程序名>`。
    交回印的那一行。"""
    binary = bin_name(crate)
    built = build(flags, crate, binary)
    final = os.path.join(OUT, binary)
    install(built, final)
    return f"{final}：{os.path.getsize(final)} 字节（没排函数），一共 {time.monotonic() - started:.0f} 秒"


def program_blocks(runs, binary):
    """各段录到的翻译块的起点换成程序里的地址（减去装载的起点，同 [`first_touch`]），并成一个集合（第 3c 步写基本块的清单用）。"""
    start_at = entry(binary)
    found = set()
    for _name, addresses in runs:
        base = int(addresses[0], 16) - start_at
        found.update(int(text, 16) - base for text in addresses)
    return found


# 本机那一段跑几遍：(拟真剧本的种子, 最多几轮)。种子 1 是量尺第 7 条用的那一份，轮数照 `--native-turns`；种子 2 是另一份话和
# 小项目，最多 40 轮（`bench/realuse.py --seed 2` 第 80 轮等不到答完，2026-11-28 本机直接跑也一样，是剧本那一头的事，没有查）。
# 两遍同时跑，碰到的并起来（种子 1 的照先后在前）。2026-11-28 帮手六十二加的第二遍：拆冷块以后，同样 80 轮再跑一遍还会碰到十来个
# 前一遍没碰到的冷的部分（看时机、看内容的分支），每一个都散在没排的那一截里，量的时候碰上一个就带进一片 64 kB（量到第 7 条那一刻
# 清单以外的代码页有 6 片、388 kB）。
SEEDS = ((1, None), (2, 40))

# 本机那一段的被测程序另加的环境（[`native_env`]，2026-12-01 帮手一百二十四）：照开发机上量的样子，不照排函数的机器。
# - `COLORTERM=truecolor`：量尺、开发机的终端、多数真用的终端都是真彩色；排函数的机器（另一台测试机、CI）多半没设，程序照 256 色走。
#   起来时认色深的那一支（`lm2-ui` 的 `run::run` 里读到 `COLORTERM` 的分支，拆在冷的部分里）只有设了才走，本机那一段录不到，
#   量的时候一起来就在后面走法那几层里带进一片 64 kB。
# - `TMPDIR` 指数据目录旁边的空目录：量尺（`selfcheck.py`、各量具）和走法（`walks.py`）都这样摆，本机那一段原来没设、用的是系统的
#   `/tmp`。开会话绑门铃时照它定第二处的路径（`lm2-core` 的 `peers/bell.rs`），路径一长走的就是另一支（`spots`、听门铃的线程、
#   登记门铃的表的冷的部分），本机那一段录不到，量的时候第 1 轮又在走法那几层里带进一片。
NATIVE_COLORTERM = "truecolor"


# 本机那一段的第二遍（[`late_tasks`]，2026-12-01 帮手一百二十四）每一份最多下几个断点。第一遍下一万五千个上下，程序每起一条命令
# （跳板是 `vfork` 加 `exec`），gdb 要把全部断点从共用的内存里拔掉、再插回去，主程序在这期间停着；等它接着跑，命令早就跑完了。
# 所以「命令还没跑完」的那几支（`tools/shell.rs` 等命令时的 `thread::sleep`、`shell::execute` 的冷的部分）、看时机的冷分支
# 第一遍一次都走不到，量的时候第 1 轮就走、各在走法那几层里带进一片 64 kB。断点少到几百个时停得短，这几支照真的时机走（量到过：
# 388 个、835 个时第 1、2 轮就停在它们上面；5407 个、15250 个时 80 轮都没停）。
LATE_CHUNK = 600


def late_tasks(todo, plan, more, root):
    """本机那一段的第二遍：第一遍（[`SEEDS`]）没碰到、走法或者排在后面的那几段（`LATER` 起）录到了的名字（量的时候最可能被拟真剧本
    碰到、又会落在本机那一段以后的），断点每 [`LATE_CHUNK`] 个一份，各份照第一遍的剧本、环境再跑一遍。写好各份的 `todo.json`，交回
    `run_tasks` 的活 `late:<第几份>`；没有要补的交回空的。`more` 是第一遍那一批 `run_tasks` 的结果。交叉的（模拟器里补，没有 gdb
    停着的事）不做。"""
    if CROSS:
        return []
    hit = {name for seed, _most in SEEDS for name in (more.get(f"native:{seed}") or {}).get("hit", ())}
    wanted = {name for _part, names in plan["parts"][plan["lead"]:] for name in names}
    for task, value in more.items():
        if task.startswith("walk:") and not task.startswith("walk:ro-"):
            wanted.update(name for _label, name in value.get("hits", ()))
    picked = sorted((address, name) for address, name in todo if name in wanted and name not in hit)
    tasks = []
    for at in range(0, len(picked), LATE_CHUNK):
        task = f"late:{at // LATE_CHUNK}"
        here = os.path.join(root, task.replace(":", "-"))
        os.makedirs(here, exist_ok=True)
        with open(os.path.join(here, "todo.json"), "w") as out:
            json.dump(picked[at:at + LATE_CHUNK], out)
        tasks.append(task)
    return tasks


def native_env(home):
    """本机那一段（第 3b 步）的被测程序另加的环境（[`NATIVE_COLORTERM`] 上面的说明）；`home` 是这一遍的数据目录所在。"""
    tmp = os.path.join(home, "tmp")
    os.makedirs(tmp, exist_ok=True)
    return {"COLORTERM": NATIVE_COLORTERM, "TMPDIR": tmp}


def native_plan(binary, table, order, added):
    """第 3b 步（本机那一段）要下的断点：打头的全屏那几段以外的每个函数的入口；拆过冷块的，另给拆出去的冷的部分里进得去的基本块
    （`bbsplit.cold_blocks`）。交回 (断点 [(地址, 名字)], 并清单时要的 [`native_merge`] 的参数)。`table` 是 `binary` 的符号表，
    `order`、`added` 是 [`first_touch`] 交回的。"""
    parts, at = [], 0
    for name, count in added:
        parts.append([name, order[at:at + count]])
        at += count
    # 本机那一段跑的是全屏的拟真剧本：接在打头的全屏那几段（空闲、说一句、拟真剧本）后面、排在后面那些段（`LATER`，连同排在它们
    # 后面的退出、开界面那几段）前面，全屏用到的代码挨在一起。断点下在打头那几段以外的每个函数上，连只在后面那些段录到的也下
    # （开头第 3b 步：看时机的路每一遍落的段不一样）。打头的是 `LATER` 以前的那几段（2026-11-28 帮手六十二改：原来照「不在
    # `LATER` 里的段一共多少个函数」从清单开头切，退出那两段在 `LATER` 后面，切进来的是 ACP 那一段的头 19 个）。
    lead = next((i for i, (name, _count) in enumerate(added) if name in LATER), len(added))
    full = sum(count for _name, count in added[:lead])
    head = order[:full]
    listed = set(head)
    low, high = text_range(binary)
    # 全屏那几段里的函数的地址（同一个地址上的别名也算排过了）。
    done = {address for address, name in table if name in listed}
    todo = [(address, name) for address, name in table
            if low <= address < high and name not in listed and address not in done
            and not name.endswith(bbsplit.COLD)]
    split = any(name.endswith(bbsplit.COLD) for _address, name in table)
    if split:
        # 交叉时在模拟器里补（`sweep.emulated`），地址多少不费事：冷的部分里每一块都交上去。
        todo += bbsplit.cold_blocks(binary, listed, every=CROSS or not static(binary))
    return todo, {"table": table, "order": order, "added": added, "parts": parts, "lead": lead, "full": full,
                  "split": split, "todo": len(todo)}


def native_merge(plan, runs):
    """几遍本机那一段（[`SEEDS`]，`runs` 是各遍的 {"hit", "phases", "note"}，照种子的先后）碰到的并进清单，交回 (清单, 各段, 说明)。"""
    table, order, added, parts, lead, full = (plan[k] for k in ("table", "order", "added", "parts", "lead", "full"))
    head, later = order[:full], order[full:]
    # 冷的部分下了几个断点，同一个名字可能停几次、几遍里都碰到：只记第一次，在哪一截照最早的那一截。
    first = {}
    for run in runs:
        for name, phase in zip(run["hit"], run["phases"]):
            first[name] = min(phase, first.get(name, phase))
    hit = list(first)
    # 本机上碰到的从排在最后的几段（`LATER`）挪出来（照地址认：sweep 交回的可能是同一个地址上的另一个名字）。
    hits = set(hit)
    moved = {address for address, name in table if name in hits}
    where = {name: address for address, name in table}

    def stay(name):
        return where.get(name) not in moved

    # 看时机的那几个（[`CONTENDED`]）没录到的补在最后。
    have = set(head) | hits
    slow = list(dict.fromkeys(name for _, name in table if CONTENDED.search(name) and name not in have))
    hits.update(slow)
    moved |= {where[name] for name in slow}
    hit = hit + slow
    # 本机上起来闲着（第 0 截）、说第一句（第 1 截）时碰到的，接在模拟器录的空闲、说一句那几段后面（`sweep.py` 开头「每一次停下
    # 记在哪一截」），别的接在打头的全屏那几段后面。
    idle = [name for name in hit if first.get(name) == 0]
    said = [name for name in hit if first.get(name) == 1]
    rest = [name for name in hit if first.get(name, 2) >= 2]
    counts = dict(added)
    idle_end = counts.get("空闲", 0)
    talk_end = idle_end + counts.get("说一句（第一次起来）", 0) + counts.get("说一句（第二次起来）", 0)
    order = (head[:idle_end] + idle + head[idle_end:talk_end] + said + head[talk_end:] + rest
             + [name for name in later if stay(name)])
    parts = [[name, names if i < lead else [n for n in names if stay(n)]] for i, (name, names) in enumerate(parts)]
    parts[1:1] = [["本机那一段（起来闲着）", idle]]
    at = next((i for i, (name, _names) in enumerate(parts) if name == "说一句（第二次起来）"), None)
    parts.insert(at + 1 if at is not None else len(parts), ["本机那一段（说第一句）", said])
    parts.insert(lead + 2, ["本机那一段", rest])
    each = "、".join(str(len(dict.fromkeys(run["hit"]))) for run in runs)
    note = (f"拟真剧本跑了 {len(runs)} 遍（同时跑），"
            f"{plan['todo']} 个断点，各遍碰到 {each} 个，并起来 {len(first)} 个；"
            f"起来闲着时碰到的 {len(idle)} 个、说第一句时碰到的 {len(said)} 个挨着空闲、说一句排，"
            f"别的 {len(rest)} 个（其中 {sum(1 for name in later if not stay(name))} 个原来在排在后面的几段"
            + (f"，拆出去的冷的部分 {sum(1 for name in hit if name.endswith(bbsplit.COLD))} 个" if plan["split"] else "")
            + f"），看时机的补了 {len(slow)} 个；" + "；".join(run["note"] for run in runs))
    return order, parts, note


def native_task(seed, binary, root, turns):
    """一遍本机那一段（[`run_task`] 的 `native:<种子>`）：断点照 `root/todo.json`（[`native_plan`] 写的），拟真剧本最多 `turns` 轮、
    不超过 [`SEEDS`] 里给这个种子的轮数，交回能写成 JSON 的结果。"""
    most = dict(SEEDS).get(seed)
    turns = min(turns, most) if most else turns
    with open(os.path.join(root, "todo.json")) as f:
        todo = [tuple(item) for item in json.load(f)]

    def where(name, url, trusted):
        env, work = place(root, name, url, trusted)
        env.update(native_env(os.path.join(root, name)))
        return env, work

    if CROSS:
        # 交叉的：程序在 gdb 里原生地跑不了，同一段剧本改在模拟器里跑（`sweep.py` 开头「交叉时在模拟器里代替」）。
        hit, note, phases = sweep.emulated(binary, todo, where, root, turns, QEMU, seed=seed, wait=WAIT, phases=True)
    else:
        hit, note, phases = sweep.sweep(binary, todo, where, root, turns, seed=seed, wait=WAIT, phases=True)
    return {"hit": hit, "phases": phases, "note": f"种子 {seed}：{note}"}


def static(binary):
    """是不是装在固定地址的程序（ELF 类型 `EXEC`；`--pie` 编的是 `DYN`）。"""
    with open(binary, "rb") as elf:
        head = elf.read(18)
    return int.from_bytes(head[16:18], "little") == 2


def empty_lists(order_file, hot_file, split_file):
    """清单、`hot.ld`、基本块的清单照第 1 遍的样子写成空的（几遍的参数一样，只换内容）。"""
    with open(order_file, "w") as out:
        out.write("")
    with open(hot_file, "w") as out:
        out.write(rodata.script([]))
    if split_file:
        with open(split_file, "w") as out:
            out.write(bbsplit.EMPTY)


# 第 3d 步的断点（`tools/walks.py`）写在本机那一段的目录里的这个名字下。
WALK_TODO = "walk-todo.json"
# 第 3e 步录位图的插件（[`record`] 编在本机那一段的目录里，`cov:` 那几件照这个名字找）。
LAYOUT_PLUGIN = "covplug.so"


def walks_wanted(args):
    """这一次录不录第 3d 步的几种走法（`tools/walks.py`）：默认录；`--no-walks` 或者环境变量 `LM2_ORDER_WALKS=0` 不录；只录空闲的
    （`--idle-only`）、交叉编的（程序在 gdb 里起不来）不录，说一声。"""
    if args.no_walks or os.environ.get("LM2_ORDER_WALKS") == "0":
        print("不录第 3d 步的走法（--no-walks 或者 LM2_ORDER_WALKS=0）", flush=True)
        return False
    if args.idle_only:
        print("只录空闲的不录第 3d 步的走法", flush=True)
        return False
    if CROSS:
        print(f"交叉编 {TRIPLE}：第 3d 步的走法要在 gdb 里原生地跑程序，跳过（这样排出来的本来不拿来发）", flush=True)
        return False
    return True


# 自检（开头第 7 步，`tools/selfcheck.py`）没过的重排，连第一遍一共最多几遍。
SELFCHECK_TRIES = 3


def selfcheck_wanted(args):
    """这一次做不做自检（开头第 7 步）：默认做；`--no-selfcheck` 或者环境变量 `LM2_ORDER_SELFCHECK=0` 不做。只录空闲的
    （`--idle-only`，说不了话）、交叉编的（程序在这台机器上只能在模拟器里跑，量到的是模拟器读代码的样子，不是程序缺页的样子）
    不做，说一声。"""
    if args.no_selfcheck or os.environ.get("LM2_ORDER_SELFCHECK") == "0":
        print("不做自检（--no-selfcheck 或者 LM2_ORDER_SELFCHECK=0）", flush=True)
        return False
    if args.idle_only:
        print("只录空闲的不做自检（跑不了拟真剧本）", flush=True)
        return False
    if CROSS:
        print(f"交叉编 {TRIPLE}：不做自检（程序在这台机器上只能在模拟器里跑，量不到它自己缺页的样子）", flush=True)
        return False
    return True


def no_cores():
    """这个进程和它起的所有进程（被测程序、gdb、qemu、子进程：上限跟着 fork、exec 往下传）崩了都不留核心转储（2026-12-06 帮手
    一百四十一）。录法里本来就有预期之内的崩溃：第 4 步在 gdb 底下把只读数据设成不可读，程序 fork 出来的子进程 exec 以前一读就
    收到 SIGSEGV（本机排一次 217 个）；每一个都被系统的 coredump 服务收走写盘、记进日志，白写几百 MB。上限设成 1 字节而不是 0：
    核心转储交给管道（`/proc/sys/kernel/core_pattern` 是 `|…systemd-coredump …`）时内核不看上限，0 也照样起 systemd-coredump
    （它只是不存内容，照样记一条）；内核专门把 1 当作「不要转储」，管道那一头都不起，只在内核日志里记一行（本机实测：0 时
    coredumpctl 照样多一条、1 时一条不多）。写成文件的那种转储，不到一页的上限本来就不写。"""
    resource.setrlimit(resource.RLIMIT_CORE, (1, 1))


def main():
    no_cores()
    parser = argparse.ArgumentParser(description="排函数：编出 target/ordered/litemiyu")
    parser.add_argument("--turns", type=int, default=3, help="拟真剧本跑几轮（默认 3）")
    parser.add_argument("--settle", type=float, default=3.0, help="每段最后闲几秒（默认 3）")
    parser.add_argument("--rev", help="编 git 里这一版（例如 HEAD），不编工作区")
    parser.add_argument("--idle-only", action="store_true",
                        help="只录空闲那一段（缝下面是桩、说不了话的时候用，阶段 2 块一 1a）")
    parser.add_argument("--plain", action="store_true", help="另编一份没排过的 target/ordered/plain/litemiyu 对照")
    parser.add_argument("--from", dest="source", help="编这个目录里的源码（同工作区一样摆的一份），不编工作区")
    parser.add_argument("--no-rodata", action="store_true", help="不排只读数据（开头第 4 步）")
    parser.add_argument("--no-split", action="store_true",
                        help="不照轨迹拆冷块（开头第 3c 步），只为对照量；别的架构本来就不拆")
    parser.add_argument("--split", action="store_true",
                        help="默认不拆的目标（aarch64，见 SPLIT_LATER）也拆冷块")
    parser.add_argument("--pie", action="store_true",
                        help="编位置无关的程序，只为对照量：发的程序不是位置无关的（-C relocation-model=static，项目主人 2026-11-25 定）")
    parser.add_argument("--native-turns", type=int, default=80,
                        help="本机上直接跑的那一段（开头第 3b 步）拟真剧本跑几轮（默认 80，0 是不跑）")
    parser.add_argument("--target", default=DEFAULT_TRIPLE, help=f"编哪个目标（默认 {DEFAULT_TRIPLE}，开头「别的架构」）")
    parser.add_argument("--out", help="程序放进这个目录（默认 target/ordered/，别的目标 target/ordered/<三元组>/）")
    parser.add_argument("--no-cap", action="store_true", help="cargo 不套 systemd-run、taskset（同环境变量 LM2_NO_CAP=1）")
    parser.add_argument("--keep-unwind", action="store_true", help="链接时不丢展开表，只为对照量（开头第 5 步）")
    parser.add_argument("--unordered", metavar="CRATE",
                        help="照发版的参数编这个 crate 的程序（例如 lm2-migrate），不录轨迹、不排函数")
    parser.add_argument("--jobs", type=int, default=4,
                        help="录轨迹的各段、量只读数据的各组同时做几件（默认 4；1 是一件接一件，同 2026-11-27 以前）")
    parser.add_argument("--no-walks", action="store_true",
                        help="不录第 3d 步的走法（打字、真模型节奏、翻页、各功能、混合剧本、ACP、ask、shell 集成；同环境变量 LM2_ORDER_WALKS=0）")
    parser.add_argument("--walk-jobs", type=int, default=6,
                        help="录第 3d 步那一批（本机那一段、拆冷块时的只读数据、走法）同时做几件（默认 6，不少于 --jobs；--jobs 1 时照旧一件接一件）")
    parser.add_argument("--no-selfcheck", action="store_true",
                        help="排完不做自检（开头第 7 步；同环境变量 LM2_ORDER_SELFCHECK=0），本机手排时省几分钟")
    parser.add_argument("--no-layout", action="store_true",
                        help="不做第 3e 步（照几个真实场景的位图重排清单的先后，`tools/layout.py`；同环境变量 LM2_ORDER_LAYOUT=0）")
    parser.add_argument("--listed", metavar="NAMES",
                        help="不录：照仓库里录好的名字清单排（龙芯，`bench/loongarch64_order.py`；开头「别的架构」），编两遍")
    parser.add_argument("--reuse", metavar="ORDER_TXT",
                        help="不录：直接拿这一份以前录的清单（和它旁边的 hot.ld、bbsections.txt）去链接，只编一遍（开头「借用清单」）")
    # 下面几个是 `run_tasks` 起子进程时用的，不是给人用的。
    for name in ("--task", "--task-binary", "--task-map", "--task-root", "--task-out"):
        parser.add_argument(name, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.task:
        configure(args.target)
        task_main(args)
        return
    if args.rev and args.source:
        raise SystemExit("--rev 和 --from 只能给一个")
    if args.no_cap:
        os.environ["LM2_NO_CAP"] = "1"
    configure(args.target, args.out)
    if args.listed:
        # 照清单排的不录轨迹、不跑程序：不要模拟器、私有的 binfmt_misc、gdb，只读数据照默认的排。
        args.no_rodata, args.native_turns, args.no_walks = True, 0, True
    if CROSS and not args.unordered and not args.listed:
        private_binfmt()
        if not args.no_rodata:
            print(f"交叉编 {TRIPLE}（这台是 {os.uname().machine}）：第 4 步（只读数据）要在 gdb 里原生地跑程序，跳过；"
                  "第 3b 步改在模拟器里跑（`sweep.emulated`）。这样排出来的比在原生机器上排的差，不拿来发", flush=True)
        args.no_rodata = True
    split = split_ok(args.no_split, args.split)
    needs_gdb = not args.unordered and (not args.no_rodata or (
        (args.native_turns or not args.no_walks) and not args.idle_only and not CROSS))
    needs_gdb = needs_gdb and not args.listed
    tools = ((QEMU, "openssl") if not args.unordered and not args.listed else ()) + (NM, "readelf", STRIP)
    tools += ("gdb",) if needs_gdb else ()
    tools += ("objdump",) if split and not args.unordered and TRIPLE == DEFAULT_TRIPLE else ()
    for tool in tools:
        if shutil.which(tool) is None:
            raise SystemExit(f"要装 {tool}")
    if split and not args.unordered:
        bbsplit.llvm_tool("llvm-readobj")
        if TRIPLE != DEFAULT_TRIPLE:
            bbsplit.llvm_tool("llvm-objdump")
    started = time.monotonic()
    os.makedirs(WORK, exist_ok=True)
    order_file = os.path.join(WORK, "order.txt")
    hot_file = os.path.join(WORK, "hot.ld")
    split_file = os.path.join(WORK, bbsplit.LIST) if split else None
    # `--unordered` 和排函数用同一串参数（同样的文件路径，依赖、标准库不重编），要的是空的清单、`hot.ld` 和基本块的清单：先存下
    # 上一次排函数写的那几份，编完放回去（`cargo xtask dist` 先排主程序、再编迁移工具，编完以后 `order.txt` 还是主程序的清单）。
    kept = {}
    # `--reuse`：那一份清单（和旁边的 hot.ld、基本块的清单）先读进来，下面要把 WORK 里的清单清空（给的可能正是 WORK 里那一份）。
    reused = None
    if args.reuse:
        with open(args.reuse) as f:
            reused = {"order": [line for line in f.read().splitlines() if line]}
        here = os.path.dirname(os.path.abspath(args.reuse))
        for key, name, wanted in (("hot", "hot.ld", not args.no_rodata), ("split", bbsplit.LIST, split)):
            reused[key] = None
            if wanted and os.path.exists(os.path.join(here, name)):
                with open(os.path.join(here, name)) as f:
                    reused[key] = f.read()
    if args.unordered:
        for path in (order_file, hot_file, split_file):
            if path and os.path.exists(path):
                with open(path) as f:
                    kept[path] = f.read()
    empty_lists(order_file, hot_file, split_file)
    head_file = os.path.join(WORK, "head.ld")
    with open(head_file, "w") as out:
        out.write(HEAD)
    map_file = os.path.join(WORK, "link.map")
    unwind_file = None
    if not args.keep_unwind:
        unwind_file = os.path.join(WORK, "no-unwind.ld")
        with open(unwind_file, "w") as out:
            out.write(NO_UNWIND)
    flags = rustflags(order_file, head_file, map_file, hot_file, not args.pie, unwind_file, split_file)
    snapshot(args.rev, args.source)
    if args.unordered:
        try:
            print(unordered(flags, args.unordered, started))
        finally:
            for path, text in kept.items():
                with open(path, "w") as out:
                    out.write(text)
        return
    if args.plain:
        print(f"没排过的：{plain()}", flush=True)
    if reused is not None:
        reuse(reused, flags, {"order": order_file, "hot": hot_file, "split": split_file}, started)
        return
    if args.listed:
        listed(args.listed, flags, {"order": order_file, "hot": hot_file, "split": split_file}, started)
        return

    selfcheck_on = selfcheck_wanted(args)
    tries = SELFCHECK_TRIES if selfcheck_on else 1
    seen = []
    for attempt in range(1, tries + 1):
        if attempt > 1:
            # 重排：清单照第 1 遍的样子清空，整个从头录（录轨迹本身看时机，再录一遍出来的不一样）。
            empty_lists(order_file, hot_file, split_file)
            print(f"== 第 {attempt} 遍排函数", flush=True)
        binary, order, final = record(args, flags, split, order_file, hot_file, split_file, map_file, started)
        if not selfcheck_on:
            print(f"{final}：{os.path.getsize(final)} 字节，一共 {time.monotonic() - started:.0f} 秒（没做自检）")
            return
        worst, note = selfcheck.check(final, binary, order, nm=NM, root=RUNS)
        judged = TRIPLE in selfcheck.JUDGED
        good = worst <= selfcheck.LIMIT or not judged
        seen.append(f"第 {attempt} 遍 {worst} kB（{note}）")
        verdict = ("过" if good else "算坏的") if judged else f"{TRIPLE} 只印数、不判（selfcheck.JUDGED）"
        print(f"自检：拟真剧本 {selfcheck.TURNS} 轮 × {selfcheck.RUNS} 遍，清单区外面常驻的代码页（每遍最多的一轮，取中位数）{worst} kB，"
              f"门槛 {selfcheck.LIMIT} kB，{verdict}；{note}", flush=True)
        if getattr(args, "walked", False):
            # 第二样（2026-12-01 帮手一百一十九）：录了第 3d 步的走法才判（没录的本来就守不住，只印数）。
            paced, pace_note = selfcheck.pace_check(final, binary, order, nm=NM, root=RUNS)
            pace_good = paced <= selfcheck.PACE_LIMIT or not judged
            good = good and pace_good
            seen[-1] += f"、真模型节奏 {paced} kB（{pace_note}）"
            verdict = ("过" if pace_good else "算坏的") if judged else "只印数、不判"
            print(f"自检：照真模型的节奏说一轮、再打几个字 × {selfcheck.RUNS} 遍，清单区外面常驻的代码页（取中位数）{paced} kB，"
                  f"门槛 {selfcheck.PACE_LIMIT} kB，{verdict}；{pace_note}", flush=True)
        if good:
            print(f"{final}：{os.path.getsize(final)} 字节，一共 {time.monotonic() - started:.0f} 秒")
            return
    # 三遍都坏：不留一份坏的程序（清单留着，查的时候用）。
    os.remove(final)
    raise SystemExit(f"排了 {tries} 遍，自检都没过（门槛 {selfcheck.LIMIT} kB、真模型节奏 {selfcheck.PACE_LIMIT} kB）："
                     + "；".join(seen))


def record(args, flags, split, order_file, hot_file, split_file, map_file, started):
    """录轨迹、排、链最后一遍（开头第 1～6 步），交回 (不去符号的那一份, 清单, 去了符号拷出去的那一份)。清单文件照第 1 遍的样子
    是空的（[`empty_lists`]）。"""
    binary = build(flags)
    table = symbols(binary)
    print(f"第 1 遍（空清单）编好了：{len(table)} 个函数，{time.monotonic() - started:.0f} 秒", flush=True)

    os.makedirs(RUNS, exist_ok=True)
    timing = {}
    split_note = original = None
    numbers = None  # 第 3e 步记下来的数（没做的是 None）
    with tempfile.TemporaryDirectory(prefix="lm2-order-", dir=RUNS) as root:
        # 录的时候程序拷进临时目录：后面几遍链接会删掉 target 里那一份。
        traced_binary = os.path.join(root, BINARY)
        shutil.copy2(binary, traced_binary)
        traced_map = None
        if not args.no_rodata:
            # 链接地图拷一份：后面几遍链接会重写它。
            traced_map = os.path.join(root, "link.map")
            shutil.copy2(map_file, traced_map)
        # 录轨迹的各段（开头第 2 步）和量只读数据的各组（第 4 步）互不相干，一起交给 `run_tasks`，同时做 `--jobs` 件；只读数据的几组
        # 先起（一组要量两次，最长）。本机那一段（第 3b 步）要用录到的清单，等它们都做完再跑。拆冷块的（第 3c 步）只读数据要在
        # 拆过的那一份上量（基本块分段让一部分只读的输入段换了名字），等第 2 遍编好再和本机那一段一起做。
        keys = segment_keys(args.turns, args.idle_only)
        groups = [] if args.no_rodata else (["idle"] if args.idle_only else list(RODATA_GROUPS))
        tasks = ([] if split else [f"rodata:{g}" for g in groups]) + [f"trace:{k}" for k in keys]
        mark = time.monotonic()
        results = run_tasks(tasks, traced_binary, traced_map, root, args.settle, args.turns, args.jobs)
        timing["录轨迹"] = time.monotonic() - mark
        runs = [(name, addresses) for k in keys for name, addresses in results[f"trace:{k}"]]
        order, added = first_touch(runs, table, traced_binary)
        # 第 3e 步要的各段执行过的函数（`runs` 下面会换成本机那一段的）。
        laying, why = layout.wanted(args, args.pie, CROSS)
        if laying and args.idle_only:
            laying, why = False, "只录空闲的不做第 3e 步"
        segments = segment_names(runs, table, traced_binary) if laying else {}
        parts, at = [], 0
        for name, count in added:
            parts.append([name, order[at:at + count]])
            at += count
        print("录完了：" + "，".join(f"{name}新添 {count} 个" for name, count in added)
              + f"，一共 {len(order)} 个函数，{time.monotonic() - started:.0f} 秒", flush=True)
        later_binary, later_map, later_table = traced_binary, traced_map, table
        if split:
            # 第 3c 步：照录到的翻译块写基本块的清单，带着它和模拟器录的函数清单编第 2 遍。参数和第 1 遍一字不差，依赖不重编。
            mark = time.monotonic()
            print(bbsplit.write_list(traced_binary, program_blocks(runs, traced_binary), split_file, traced_map or map_file),
                  flush=True)
            with open(order_file, "w") as out:
                out.write("\n".join(order) + "\n")
            original = bbsplit.last_ids(traced_binary)
            second = build(flags)
            split_note = bbsplit.verify(second, split_file, original=original)
            timing["第 2 遍（带基本块的清单）"] = time.monotonic() - mark
            print(f"第 2 遍编好了：{split_note}，{time.monotonic() - started:.0f} 秒", flush=True)
            later_binary = os.path.join(root, "split", BINARY)
            os.makedirs(os.path.dirname(later_binary))
            shutil.copy2(second, later_binary)
            later_table = symbols(later_binary)
            if not args.no_rodata:
                later_map = os.path.join(root, "split", "link.map")
                shutil.copy2(map_file, later_map)

        # 本机那一段（第 3b 步，[`SEEDS`] 几遍）和拆冷块时的只读数据（第 4 步）互不相干，一起交给 `run_tasks`。本机那一段的拟真剧本
        # 轮数照 `--native-turns`（任务里的 `turns`）。
        tasks, plan = [], None
        if args.native_turns and not args.idle_only:
            todo, plan = native_plan(later_binary, later_table, order, added)
            for seed, _most in SEEDS:
                here = os.path.join(root, "native", f"native-{seed}")
                os.makedirs(here, exist_ok=True)
                with open(os.path.join(here, "todo.json"), "w") as out:
                    json.dump(todo, out)
                tasks.append(f"native:{seed}")
        if split:
            tasks = [f"rodata:{g}" for g in groups] + tasks
        # 第 3d 步（`tools/walks.py`）：几种走法在 gdb 里补录，和本机那一段一起交给 `run_tasks`。断点同本机那一段（打头的全屏
        # 那几段以外的每个函数、冷的部分里进得去的块），并清单时只收本机那一段并完以后还没有的。
        walking = walks_wanted(args)
        args.walked = walking
        if walking:
            walk_todo = todo if plan is not None else native_plan(later_binary, later_table, order, added)[0]
            os.makedirs(os.path.join(root, "native"), exist_ok=True)
            with open(os.path.join(root, "native", WALK_TODO), "w") as out:
                json.dump(walk_todo, out)
            tasks += walks.tasks(not args.no_rodata)
        if laying:
            # 第 3e 步（`tools/layout.py`）：几件位图在 qemu 里录，和本机那一段、走法一起做（排在最前面先起：拟真剧本 80 轮最长）。
            os.makedirs(os.path.join(root, "native"), exist_ok=True)
            plugin, why = layout.build_plugin(os.path.join(root, "native"))
            if plugin is None:
                laying = False
            else:
                tasks = [f"cov:{key}" for key in layout.SCENES] + tasks
        if not laying:
            print(f"{why}，清单照第 2～3d 步的排", flush=True)
        note = None
        walked = {}
        if tasks:
            mark = time.monotonic()
            more = run_tasks(tasks, later_binary, later_map, os.path.join(root, "native"), args.settle,
                             args.native_turns, max(args.jobs, args.walk_jobs) if walking and args.jobs > 1 else args.jobs)
            timing["本机那一段" + ("和量只读数据" if split and groups else "") + ("、走法" if walking else "")] = (
                time.monotonic() - mark)
            if plan is not None:
                runs = [more[f"native:{seed}"] for seed, _most in SEEDS]
                late = late_tasks(todo, plan, more, os.path.join(root, "native"))
                if late:
                    # 本机那一段的第二遍（[`LATE_CHUNK`]）：断点少的几份，看时机的分支照真的时机走。
                    mark = time.monotonic()
                    later_runs = run_tasks(late, later_binary, later_map, os.path.join(root, "native"), args.settle,
                                           args.native_turns, max(args.jobs, args.walk_jobs) if args.jobs > 1 else 1)
                    timing["本机那一段第二遍"] = time.monotonic() - mark
                    runs += [later_runs[task] for task in late]
                order, parts, note = native_merge(plan, runs)
            results.update({task: value for task, value in more.items() if task.startswith("rodata:")})
            walked = {task[5:]: value for task, value in more.items() if task.startswith("walk:")}
            if laying:
                # 位图拷进 WORK/cov/（临时目录排完就删；量的时候、查的时候还要用），名字照刻。
                keep = os.path.join(WORK, "cov")
                shutil.rmtree(keep, ignore_errors=True)
                os.makedirs(keep)
                covs = {}
                for key in layout.SCENES:
                    for moment, path in sorted(more[f"cov:{key}"].items()):
                        covs[moment] = shutil.copy(path, os.path.join(keep, moment.replace(" ", "-") + ".cov"))
        if note:
            print(f"本机那一段：{note}，{time.monotonic() - started:.0f} 秒", flush=True)
        if walking:
            calls = {name: value for name, value in walked.items() if not name.startswith("ro-")}
            order, more_parts, walk_note = walks.arrange(order, calls, later_table, walks.sizes_of(later_binary, NM))
            parts += more_parts
            print(f"走法：{walk_note}", flush=True)
            print(f"各件走法：{walks.summary(walked)}", flush=True)
            # 各件走法录到的（照先后、带段落标记），连同只读数据那几件的说明：查「哪一段录到了什么」用，同 `parts.json`。
            with open(os.path.join(WORK, "walks.json"), "w") as out:
                json.dump(walked, out, ensure_ascii=False)
        hot = []
        if not args.no_rodata:
            ro_walks = [(walked[name]["names"], walked[name]["rests"]) for name, _cap in walks.RODATA_WALKS if name in walked]
            hot, notes = read_data({g: results[f"rodata:{g}"] for g in groups}, later_map, ro_walks)
            print(f"只读数据：{'；'.join(notes)}，{time.monotonic() - started:.0f} 秒", flush=True)
        if laying:
            # 第 3e 步：照位图重排清单和只读数据的先后（`tools/layout.py`）。只读数据空闲读到的那一截照原样在最前。
            mark = time.monotonic()
            idle_first = [] if args.no_rodata else rodata.merge([list(rodata.KERNEL)] + list(results["rodata:idle"]["names"]))
            # 这一步的输入全部存进 WORK/layout-input/（程序、链接地图、清单、各段），`python3 -I tools/layout.py target/order` 能照它们
            # 单独重排一遍：同样的输入排出来的一字不差（开头「搜索」），查两次完整排为什么不一样时先分开「录到的不一样」和「排法」。
            layout.save_inputs(os.path.join(WORK, "layout-input"), later_binary, None if args.no_rodata else later_map, order,
                               parts, segments, idle_first, hot)
            # 基线：照第 2～3d 步的清单、新的只读数据排法先链一遍（二十几秒）。它是最后一遍照真地址核对的底（[`layout.real_check`]），
            # 也给出最后一遍 `.text` 的起点（只读数据的排法一样，起点一样），新排法守不住时直接退回它的清单。
            base_hot = layout.rodata_order(later_map, covs, idle_first, hot)[0] if not args.no_rodata else hot
            with open(order_file, "w") as out:
                out.write("\n".join(order) + "\n")
            with open(hot_file, "w") as out:
                out.write(rodata.script(base_hot))
            base_dir = os.path.join(WORK, "layout-base")
            shutil.rmtree(base_dir, ignore_errors=True)
            os.makedirs(base_dir)
            shutil.copy2(build(flags), os.path.join(base_dir, BINARY))
            shutil.copy2(map_file, os.path.join(base_dir, "link.map"))
            # 模型摆清单的起点：基线那一份里清单第一个函数的真地址（`.text` 最前面还有几个不在清单里的，例如 `_start` 22 字节）。
            first_at = {name: address for address, name in symbols(os.path.join(base_dir, BINARY))}
            text_start = next((first_at[name] for name in order if name in first_at),
                              layout.text_sections(os.path.join(base_dir, "link.map"))[0])
            pre_order = order
            order, laid_hot, lay_note, numbers = layout.arrange(
                later_binary, None if args.no_rodata else later_map, order, parts, walked, segments, covs, idle_first, hot, NM,
                text_start=text_start)
            if not args.no_rodata:
                hot = laid_hot
            timing["排法搜索（连同基线那一遍链接）"] = time.monotonic() - mark
            print(f"排法：{lay_note}，{time.monotonic() - started:.0f} 秒\n{numbers['table']}", flush=True)
            with open(os.path.join(WORK, "layout.json"), "w") as out:
                json.dump(numbers, out, ensure_ascii=False, indent=0)
    with open(order_file, "w") as out:
        out.write("\n".join(order) + "\n")
    # 各段录到的函数、排进热区的只读输入段，照先后：几遍 `order.py` 之间比哪里不一样用（第八节「换钉死日期的 nightly、标准库跟着重编、排函数的稳定性」）。
    with open(os.path.join(WORK, "parts.json"), "w") as out:
        json.dump({"函数": parts, "只读数据": hot, "拆冷块": split_note}, out, ensure_ascii=False, indent=0)
    with open(hot_file, "w") as out:
        out.write(rodata.script(hot))

    mark = time.monotonic()
    binary = build(flags)
    timing["最后一遍"] = time.monotonic() - mark
    if laying and numbers and not numbers.get("fallback"):
        # 照真地址核对（协调人 2026-12-06 定）：新排法的成品比基线（同一份只读数据排法、第 2～3d 步的清单）在哪个进目标的场景、
        # 哪种片下超出 `layout.allow` 的，这一次退回基线的清单重链（同「两个起点都守不住」是一个出口；不算排函数失败）。
        over, real = layout.real_check(WORK, binary, os.path.join(WORK, "layout-base", BINARY), NM)
        numbers["real"] = real
        numbers["real_over"] = over
        if over:
            numbers["fallback"] = "real"
            print("排法：照真地址核对，" + "；".join(f"{n} 在 {g // 1024} kB 片下 {b} → {x} 片" for n, g, b, x in over)
                  + "，超出允许多出的片数（layout.allow），这一次退回第 2～3d 步的清单重链", flush=True)
            order = pre_order
            with open(order_file, "w") as out:
                out.write("\n".join(order) + "\n")
            mark = time.monotonic()
            binary = build(flags)
            timing["退回旧清单重链"] = time.monotonic() - mark
        else:
            print("排法：照真地址核对过了（进目标的场景在五种片下都没有超出 layout.allow 允许多出的片数）", flush=True)
        with open(os.path.join(WORK, "layout.json"), "w") as out:
            json.dump(numbers, out, ensure_ascii=False, indent=0)
    near, head, size = check(binary, order, hot)
    if split:
        print(bbsplit.verify(binary, split_file, original=original), flush=True)
    final = os.path.join(OUT, BINARY)
    install(binary, final)
    print(f"核对：清单前 {head} 个函数里 {near} 个排在代码段（{size // 1024} kB）的前 1/4")
    print("各步用的时间：" + "，".join(f"{name} {seconds:.0f} 秒" for name, seconds in timing.items()), flush=True)
    return binary, order, final


# 拆冷块（开头第 3c 步）的目标：认翻译块在哪里结束的那一处（`bbsplit.ARCHES`）认得这两个架构的指令。aarch64 是 2026-11-28
# 帮手七十一加的：原生的 arm64 机器上照 x86_64 的七步做；在 x86_64 上交叉时第 3b 步改在模拟器里跑（开头「别的架构」）。
SPLIT_TARGETS = (DEFAULT_TRIPLE,)
# 认得指令、可以拆，但还没验够、默认不拆的目标：加 `--split` 才拆。aarch64 在 x86_64 上交叉的那一路跑通、数是好的以后挪进
# [`SPLIT_TARGETS`]；发版的原生 arm64 那一路要先在真机上验。
SPLIT_LATER = ("aarch64-unknown-linux-musl",)


def split_ok(off, on=False):
    """这一次拆不拆冷块（开头第 3c 步）：[`SPLIT_TARGETS`] 里的拆，`--no-split` 不拆；[`SPLIT_LATER`] 里的加 `--split` 才拆。别的
    架构照原来的排法，说一声。"""
    if off:
        return False
    if TRIPLE in SPLIT_LATER and not on:
        print(f"{TRIPLE} 默认不拆冷块（还没验够，加 --split 拆），照原来的排法", flush=True)
        return False
    if TRIPLE not in SPLIT_TARGETS + SPLIT_LATER:
        print(f"{TRIPLE} 不拆冷块（第 3c 步认跳转的那一处只认 x86_64、aarch64 的指令），照原来的排法", flush=True)
        return False
    return True


def private_binfmt():
    """交叉时（开头「别的架构」）：几段剧本里程序要再起自己（工具起的命令经跳板起在新的会话里，跳板就是程序自己；在 shell 里说一句
    起后台进程），宿主的内核要认得这个架构的程序。宿主的 binfmt_misc 不动、不用 sudo：照 `tools/cross.py test` 的做法，这个脚本
    在一个只属于这一次的用户命名空间里重新起一遍，里面另挂一份私有的 binfmt_misc，只登记这个目标的模拟器（Linux 6.7 起）。已经在
    里面的（环境变量 `LM2_ORDER_BINFMT`）不再套。"""
    if os.environ.get("LM2_ORDER_BINFMT") == TRIPLE:
        return
    import cross  # noqa: PLC0415

    os.environ["LM2_ORDER_BINFMT"] = TRIPLE
    argv = cross.private_binfmt(TRIPLE, [sys.executable, "-I", os.path.abspath(__file__), *sys.argv[1:]])
    sys.stdout.flush()
    os.execvp(argv[0], argv)


if __name__ == "__main__":
    main()
