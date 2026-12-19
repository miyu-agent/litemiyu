# 在 MIPS64 的龙芯上编 LiteMiyu（研究记录，不发布）

> 2026-12 做的可行性研究，留在仓库里作为记录。LiteMiyu 不为这个平台出发行包（2026-12-19 项目主人定）：想在
> MIPS64 的机器上用的，可以照这里的做法自己编。

适用的机器：龙芯 3A4000 及更早的 MIPS64 处理器（小端，`uname -m` 显示 `mips64`），以及别的小端 MIPS64 Linux 机器。
龙芯 3A5000 及以后是 LoongArch，用发行包里的 `linux-loongarch64` 那一份，不用看这里。

## 结论

- **编得出来，能用**：全静态的单个文件，6.5 MB 左右；全屏界面、终端原始模式、对话、联网、冒烟测试都正常，闲着不占 CPU。
- **要额外处理三件事**（下面一件件说）：一个 `libc` 的补丁、不加 `-C relocation-model=static`、标准库和 musl 的 C 库都要自己编。
- 以上都是在 x86_64 的 Linux 上交叉编译、在 qemu 的用户态模拟器（qemu-mips64el 11.1）里验证的，**没有在真的龙芯机器、真的内核上跑过**。
- 全仓测试在模拟器里跑过一遍，没有找到指向程序本身的问题（见「测试结果」）。

研究时用的源码是 `a7af767`（2026.12.3），工具链是仓库钉的 `nightly-2026-10-25`（rustc 1.101.0）。

## 三件额外的事

### 1. `libc` 0.2.191 漏掉了 mips64，联网全坏（要打补丁）

`libc` 0.2.191 的 `src/new/linux_uapi/asm/mod.rs` 把 `"mips"`、`"mips32r6"` 写了两遍，漏了 `"mips64"`、`"mips64r6"`，
mips64 因此用了通用的套接字常量（`SOL_SOCKET` 成了 1，MIPS 上是 0xffff；`SO_RCVTIMEO`、`SO_REUSEADDR` 等也不对）。
结果是每一次设套接字选项都报 `Protocol not available`（errno 99），程序连不上任何服务器、反复重连；标准库自己的
`TcpListener::bind`、`set_read_timeout` 一样踩到，所以只改 LiteMiyu 自己的代码不够。

上游 2026-10-20 已经修了（rust-lang/libc `299afed`，「fix typos that rule out mips64{,r6} by accident」），但到 2026-12-19 还没有发新版；
nightly 的标准库也还是 0.2.191（2026-12-18 的 nightly 也是）。等标准库用上修过的版本，这一条就不用了。

现在的做法：拷一份 `libc` 0.2.191 的源码，打上 [`libc-0.2.191-mips64.patch`](libc-0.2.191-mips64.patch)（只改上面那一处），编的时候用
cargo 的 `--config 'patch.crates-io.libc.path="<那份源码>"'` 换掉它。发版的编法连标准库一起重编（`-Zbuild-std`），补丁对标准库也生效。
加了 `patch` 以后 `Cargo.lock` 会变，不能带 `--locked`；编完把 `Cargo.lock` 还原。

验证：一个只开端口、连上、设读超时的小程序，不打补丁 `abort`，打了补丁正常；打了补丁的 LiteMiyu 能连本机的假服务器说完一句。
另外把 76 个常用常量（套接字、文件、信号、错误码、ioctl……）和 musl 头文件里的逐个比过，打了补丁以后都一致。

### 2. 不能加 `-C relocation-model=static`

发版的编法（`tools/order.py`、`tools/cross.py` 的 `release_flags`）为了省空间加 `-C relocation-model=static`。在 mips64 上这样编，
有的函数开头照 `$t9`（`$25`）寄存器算全局指针（`$gp`），调用它的地方却是不设 `$t9` 的 `jal`，函数里取到的地址是错的，一用就段错误。
一个只用标准库 `mpsc::channel` 加 `recv` 的十几行程序就能重现；去掉这个参数就好了，同样的程序在 riscv64 上没事。

这次编出来的 LiteMiyu 碰巧没踩到（反汇编里照 `$t9` 算地址的 341 个函数没有一个被 `jal` 调到），但换一份代码、换一版工具链就可能踩到，
所以一律不加。不加以后程序仍然是全静态、非位置无关的可执行文件，调用都经 `jalr $25`，大 0.4 MB 左右（6 379 320 → 6 787 840 字节）。
[`cross.patch`](cross.patch) 里的 `DYNAMIC_MODEL` 就是做这个的。

### 3. 标准库、musl 的 C 库都要自己编

`mips64el-unknown-linux-muslabi64` 是 Rust 的 Tier 3 目标，rustup 没有现成的标准库，也不带 musl 的 C 库：

- 标准库：用 `-Zbuild-std`（仓库钉的就是 nightly，本来就有 `rust-src`）。发版编法本来就这样编，不用另外做什么。
- musl：`tools/cross.py` 原有的 `libc` 子命令照 32 位 mipsel 的做法从 musl 1.2.5 源码编 `libc.a` 和启动文件，clang 的参数是 `-march=mips64r2`（龙芯 3A 有硬浮点，不用 mipsel 那样的软浮点参数）。
- 终端库 rustix 在 MIPS 上要加 `--cfg rustix_use_experimental_asm`，同 mipsel（不加的话 `tcsetattr` 的 ioctl 号不对，进不了原始模式）。
- 没有现成的标准库，目标默认又是动态链接，所以同 riscv64、loongarch64 一样加 `-C target-feature=+crt-static`。

## 怎么编

在 x86_64 的 Linux 上，要 clang、llvm-ar、llvm-strip、make、qemu-user（`qemu-mips64el`，跑测试才要）：

```sh
git apply experiments/mips64el/cross.patch        # tools/cross.py 加上这个目标
# libc 的补丁：拷一份 0.2.191 的源码打上
cp -r ~/.cargo/registry/src/index.crates.io-*/libc-0.2.191 /tmp/libc-mips64
patch -d /tmp/libc-mips64 -p1 < experiments/mips64el/libc-0.2.191-mips64.patch
# musl 1.2.5 的源码包：https://musl.libc.org/releases/musl-1.2.5.tar.gz
python3 -I tools/cross.py headers musl-1.2.5.tar.gz
python3 -I tools/cross.py libc mips64el-unknown-linux-muslabi64 musl-1.2.5.tar.gz
LM2_LIBC_PATCH=/tmp/libc-mips64 python3 -I tools/cross.py build mips64el-unknown-linux-muslabi64
git checkout Cargo.lock
# 成品：target/cross/mips64el-unknown-linux-muslabi64/litemiyu
```

编出来的是全静态的 `ELF 64-bit LSB executable, MIPS, MIPS64 rel2`，LOAD 段按 64 kB 对齐，4 kB、16 kB、64 kB 页的内核都能装。
拷到机器上直接运行。没有排函数（排函数的清单要在真内核上录），空闲时的内存占用会比排过的发行包高一些。

`cross.patch` 里另有两个只为研究加的开关：`LM2_LIBC_PATCH`（上面用的）和 `LM2_TEST_UNWIND`（跑测试用，见下面）。

## 测试结果

全仓测试要展开（unwind），发版编法用的 `panic = "abort"` 不行：设 `LM2_TEST_UNWIND=1`，标准库照 `std,panic_unwind` 重编、打开
`panic-unwind,llvm-libunwind` 两个特性；`llvm-libunwind` 在 `-Zbuild-std` 下不会自己编 libunwind，要先用 clang 从
`rust-src` 带的 `src/llvm-project/libunwind` 编一份 `libunwind.a` 放进 `target/cross/sysroot/mips64/usr/lib/`（换掉 `libc` 子命令放的那个空的）：
C 和汇编的源文件是 `libunwind.cpp`、`UnwindLevel1.c`、`UnwindLevel1-gcc-ext.c`、`Unwind-sjlj.c`、`UnwindRegistersSave.S`、`UnwindRegistersRestore.S`，
参数 `--target=mips64el-unknown-linux-muslabi64 -march=mips64r2 --sysroot=… -I<libunwind>/include -O2 -funwind-tables -D_LIBUNWIND_IS_NATIVE_ONLY`
（C++ 另加 `-fno-exceptions -fno-rtti -nostdinc++ -std=c++17`）。然后：

```sh
LM2_TEST_UNWIND=1 LM2_LIBC_PATCH=/tmp/libc-mips64 python3 -I tools/cross.py test mips64el-unknown-linux-muslabi64 --workspace --no-fail-fast
```

在 qemu 的用户态模拟器里跑（打了 libc 补丁，2026-12-19，50 分钟上限到时 lm2-ui 还没跑完）：

| 测试程序 | 结果 |
|---|---|
| lm2 的单元测试 | 78 / 78 |
| 端到端（pty） | 860 过，18 红 |
| lm2-core | 833 过，5 红 |
| lm2-json、lm2-macmem、lm2-migrate（两组）、lm2-net、lm2-testkit 等 | 全过 |
| lm2-ui | 没跑完（排版的大测试在模拟器里每条一分钟以上） |

红的逐条查过，**没有一条是程序在 MIPS64 上的毛病**：

| 测试 | 原因 | 依据 |
|---|---|---|
| `foreground_more` ×3、`suspend_wrapped` ×2、`program_moved` ×2 | 模拟器：测试照 `/proc` 找名叫 litemiyu 的进程，找到的是 qemu；`/proc/self/exe` 是模拟的 | 同样的测试在 riscv64、loongarch64 的模拟器里也红 |
| `probe::each_failure_is_told_apart`、`mcp::…falls_back_to_the_old_transport` | 模拟器慢，10 秒的超时不够 | 同上 |
| `turn::timer_tests::…cannot_start…` | qemu 自己在线程起不来时断言失败（退出码 134） | 同上 |
| `acp::stacks::…`、`tools::patch::tests::peak` ×2 | 量的是进程的内存，在模拟器里量到的是 qemu 自己的（翻译缓存） | loongarch64 上同样的 |
| `named_more::…`、`switch_only::…` | 整套并行跑时的时机 | 单独跑就过 |
| `terminal_end::holding_the_scrollbar…`、`presets` ×2 | 时机：测试编法（没优化）的程序在 mips64 的模拟器里比 riscv64 慢一倍（起来 0.43 s 对 0.22 s，按键后重画 85 ms 对 41 ms），长回答分几帧到时正文按设计停在回答开头；预设那两条每 60 ms 按一次 ↓，重画跟不上就按过了头 | 把 riscv64 拖慢以后同样会停在开头（20 次 7 次）；手动走 `/config` → 预设，mips64 上正常 |
| `shellhook::real_reports` ×3、`shellhook::stay::…` | 模拟器：litemiyu 给外壳发 `SIGUSR1` 以前看外壳的 `/proc/<pid>/status` 里 `SigCgt` 有没有接这个信号。MIPS 上 `SIGUSR1` 是 16 号，x86 上是 10 号；测试里的外壳是宿主 x86 的 bash，litemiyu 照 16 号查，认为没接，不发 | 实测宿主 bash 接的是第 10 位；真 MIPS 机器上外壳也是 MIPS 程序，编号一致（推测，没在真机上验） |
| `open_typing::…` | 慢：要打开几十 MB 的会话日志，测试给 300 秒 | 推测，单跑 300 秒内没跑完 |

## 没做的

- 没有在真的龙芯机器上跑过；要发版还得有真内核的环境录排函数的清单（照 `bench/loongarch64_order.py`），再量占用。
- 没有做发行包、系统包、安装脚本（deb 的架构名会是 `mips64el`）。
- 上游 `libc` 发了修过的版本、nightly 的标准库也换上以后，第 1 件事就不用了；第 2、3 件会一直在。
