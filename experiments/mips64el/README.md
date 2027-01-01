# 在 MIPS64 的龙芯上编译

> <sub>本文档由 Anthropic 的 Claude Opus 5.6 生成。</sub>

mi 不为 MIPS64 的处理器提供发行包。这一页介绍怎样在一台 x86-64 的 Linux 电脑上，为 MIPS64 的龙芯电脑编译 mi，再把它安装到龙芯电脑上。

这里的步骤只在模拟器（`qemu-mips64el` 的用户态模拟）里验证过，还没有在真正的龙芯电脑上运行过，见 [测试过什么](#测试过什么)。

## 适用的电脑

请先在龙芯电脑上运行 `uname -m`：

| 显示的内容 | 处理器 | 应该怎样安装 |
|---|---|---|
| `mips64` | 龙芯 3A4000 以及更早的 3 号系列 | 按照这一页的步骤编译 |
| `loongarch64` | 龙芯 3A5000 以及更新的型号 | 使用发行包，只支持新世界的系统，见 [安装和迁移](../../docs/安装和迁移.md) |

其他小端的 MIPS64 电脑，如果处理器支持 MIPS64 第 2 版（`mips64r2`）的指令集，并且运行 64 位的 Linux，也可以使用这一页的步骤。大端的 MIPS64 电脑不适用。

因为 Rust 官方没有提供可以在 MIPS64 上运行的编译器，所以不能直接在龙芯电脑上编译。

## 准备编译用的电脑

以下的准备和编译都在 x86-64 的 Linux 电脑上进行。你需要安装：

- [rustup](https://rustup.rs)。第一次编译时，它会自动下载指定日期的 nightly；
- `clang` 和 `llvm`，用来编译 C 语言的部分和链接程序；
- `gcc`、`make`、`patch`、`curl`、`git`。

在 Debian 上，除 rustup 以外的用 `sudo apt install clang llvm gcc libc6-dev make patch curl git` 安装，在 Arch Linux 上用 `sudo pacman -S clang llvm gcc make patch curl git` 安装。

然后把源码下载到 `~/mi`。如果你把它放在其他位置，请相应地修改后面的命令：

```bash
git clone https://github.com/miyu-agent/mi ~/mi
```

## 准备 C 语言的标准库

其他平台可以用 rustup 下载编译好的 C 语言标准库 `musl`，MIPS64 没有，所以需要自己编译一份。下面的命令把它安装在 `~/mips64el/musl`，不会影响系统里的其他程序：

```bash
mkdir -p ~/mips64el
cd ~/mips64el
curl -fLO https://musl.libc.org/releases/musl-1.2.5.tar.gz
echo "a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4  musl-1.2.5.tar.gz" | sha256sum -c
tar -xf musl-1.2.5.tar.gz
cd musl-1.2.5
CC="clang --target=mips64el-linux-muslabi64 -march=mips64r2" AR=llvm-ar RANLIB=llvm-ranlib \
  ./configure --target=mips64el-linux-muslabi64 --prefix="$HOME/mips64el/musl" --disable-shared
make -j"$(nproc)" install
```

Rust 在链接时还会寻找另外三个文件。mi 用不到它们的内容，但是缺少它们就无法链接，所以再建立三个空的：

```bash
cd ~/mips64el/musl/lib
clang --target=mips64el-linux-muslabi64 -march=mips64r2 -c -x c /dev/null -o crtbeginS.o
cp crtbeginS.o crtendS.o
llvm-ar rcs libunwind.a
```

## 准备修正过的 libc 库

Rust 的标准库使用一个名为 `libc` 的库，里面写着各个平台的常量。它的 0.2.191 版写错了 MIPS64 的网络常量，指定日期的 nightly 使用的正是这一版。mi 自己使用的是已经修正的 0.2.192 版，所以对话、联网和其他功能都不受影响，只有在浏览器里登录 MCP 服务时会失败，并且提示“无法在本机接收登录结果：Protocol not available”。

如果你需要这个功能，请下载 0.2.191 版的源码，再加上仓库里的补丁。补丁只修改了一处：

```bash
cd ~/mips64el
curl -fLO https://static.crates.io/crates/libc/libc-0.2.191.crate
echo "65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a  libc-0.2.191.crate" | sha256sum -c
tar -xf libc-0.2.191.crate
patch -d libc-0.2.191 -p1 < ~/mi/experiments/mips64el/libc-0.2.191.patch
```

`libc` 在 0.2.192 版修正了这个错误，等 Rust 的标准库也使用这一版以后，这一步就不再需要了。2026 年 12 月 31 日查看时，Rust 的开发版本使用的仍然是 0.2.191 版。运行下面的命令，可以查看指定日期的 nightly 使用哪一版：

```bash
cd ~/mi
grep -A1 'name = "libc"' "$(rustc --print sysroot)/lib/rustlib/src/rust/library/Cargo.lock"
```

如果显示的是 0.2.192 或者更新的版本，请跳过这一步，并且使用下一节里不带补丁的编译命令。

## 编译

第一次编译需要联网下载依赖。运行：

```bash
cd ~/mi
export MUSL_HOME="$HOME/mips64el/musl"
TARGET=mips64el-unknown-linux-muslabi64 tools/build-min.sh --config "patch.crates-io.libc.path='$HOME/mips64el/libc-0.2.191'"
git checkout Cargo.lock
```

编译时会显示一条警告，内容是 ``patch `libc v0.2.191 …` was not used in the crate graph``。这是正常的：补丁只用于标准库，mi 自己不需要它。因为换用了修正过的 `libc`，编译以后 `Cargo.lock` 会多出几行，最后一条命令用来还原它。

如果你跳过了上一节，请改用下面的命令，这样 `Cargo.lock` 不会改变，也就不需要还原：

```bash
cd ~/mi
export MUSL_HOME="$HOME/mips64el/musl"
TARGET=mips64el-unknown-linux-muslabi64 tools/build-min.sh --locked
```

完成以后，`target/mips64el-unknown-linux-muslabi64/release/` 里有三个程序：`mi`、`mi-config` 和 `mi-mcp`。它们都是静态链接的，不依赖龙芯电脑上的其他库。

## 安装到龙芯电脑上

先把三个程序，以及 AI 联网搜索用的脚本打包：

```bash
cd ~/mi
mkdir -p ~/mips64el/mi-agent
cp target/mips64el-unknown-linux-muslabi64/release/{mi,mi-config,mi-mcp} ~/mips64el/mi-agent/
cp -r assets/tools ~/mips64el/mi-agent/
tar -czf ~/mips64el/mi-agent-mips64el.tar.gz -C ~/mips64el mi-agent
```

把 `~/mips64el/mi-agent-mips64el.tar.gz` 复制到龙芯电脑上，然后在龙芯电脑上运行：

```bash
mkdir -p ~/.local/lib ~/.local/bin
tar -xf mi-agent-mips64el.tar.gz -C ~/.local/lib
ln -sf ~/.local/lib/mi-agent/{mi,mi-config,mi-mcp} ~/.local/bin/
```

这样程序保存在 `~/.local/lib/mi-agent`，三个命令放在 `~/.local/bin`，和安装脚本使用的位置相同。三个程序和 `tools` 目录必须放在一起，请不要单独移动其中的一个。联网搜索用的脚本需要系统里有 `curl`。

最后运行 `mi --version`，显示版本号就说明安装成功。如果提示找不到命令，请把 `~/.local/bin` 加入 `PATH`。

以后更新时，请先用 `git pull` 更新源码，再重新编译和安装。`~/mips64el/musl` 可以继续使用；如果新版更换了 nightly 的日期，请重新检查 `libc` 的那一步。安装脚本不支持 MIPS64，不能用来更新。

## 测试过什么

以下结果来自 2026 年 12 月 31 日的源码，在 x86-64 的 Linux 上用 clang 23.1.5 编译，在 `qemu-mips64el` 11.1.4 里运行：

| 内容 | 结果 |
|---|---|
| 三个程序的大小 | `mi` 约 2.97 MB，`mi-config` 约 0.86 MB，`mi-mcp` 约 1.28 MB |
| 界面、对话、运行命令、撤回、压缩、配置程序、应急模式、`mi ask`，使用 HTTP 和 HTTPS（TLS 1.2 和 1.3） | 26 个场景全部通过 |
| MCP：本机的服务、用 HTTP 和 HTTPS 连接的服务、在浏览器里登录 | 13 个场景中 11 个通过，2 个在模拟器里无法判断。因为模拟器里的环境变量 `MI_AGENT_BIN` 指向模拟器自己，这些场景里的命令改用了程序的完整路径 |
| 单元测试 | 测试时共 2342 条，之后又增加了一些。运行了 2197 条，2191 条通过，6 条没有通过；其余的在模拟器里无法运行，或者平时就不运行 |
| 代码里用到的系统常量和数据结构，与 `musl` 的头文件比较 | 345 项全部一致 |

没有通过的测试都逐条检查过原因，没有发现 mi 在 MIPS64 上的错误：

| 测试 | 没有通过的原因 |
|---|---|
| 单元测试 `the_writer_takes_no_signals`、`a_command_starts_clean_and_a_failure_says_why` | 模拟器：测试从 `/proc` 读取被屏蔽的信号，读到的是编译用的电脑的信号编号，而 MIPS 的编号不同。用一个只有十几行的程序单独确认过 |
| 单元测试 `a_waiter_that_leaves_is_let_go_and_a_closed_session_gets_nothing`、`the_model_of_a_session_cannot_wait_and_is_not_told_of_it` | 模拟器：AI 的命令再启动 mi 时，启动的是模拟器。riscv64 的模拟器里同样不能通过 |
| 单元测试 `anything_else_takes_back_the_question_of_deleting` | 模拟器较慢：无法读取剪贴板的提示出现得晚，覆盖了测试要检查的提示。riscv64 的模拟器里同样不能通过 |
| 单元测试 `every_zone_of_the_system_agrees_with_the_library` | `musl` 1.2.5 的错误：只切换过一次时间的时区，切换以前的时刻也按照切换以后的规则计算。mi 自己计算时间，结果是正确的。riscv64 的结果相同 |
| 场景 `many_mcp_calls_leave_nothing_behind`、`mcp_servers_go_with_whatever_ends_first` | 模拟器：前一个测量内存，量到的是模拟器的内存；后一个从 `/proc` 里寻找 mi 的进程，找到的是模拟器 |

## 没有测试过什么

- **没有在真正的龙芯电脑上运行过。** 模拟器使用的是编译用的电脑的内核，所以龙芯的内核、16 kB 的内存页都没有验证过。程序按照 64 kB 对齐，一般可以在 4 kB、16 kB 和 64 kB 的内存页上载入。
- **没有避开龙芯 3 号处理器的一个硬件缺陷。** 这些处理器执行原子操作的 `ll`、`sc` 指令时，少数情况下会误报成功，Linux 内核为此加了[专门的处理](https://github.com/torvalds/linux/blob/v6.12/arch/mips/include/asm/sync.h#L113-L144)。Rust 使用的编译工具没有对应的选项，所以程序在真机上可能偶尔卡住或者出错。模拟器里看不出这个问题。
- **没有测量过内存占用。** 这样编译的程序不会把少用的代码单独分开，因此占用的内存会比发行包多。
- 子代理、会话之间发送消息，以及让 AI 的命令再启动 mi 的功能，在模拟器里无法完整运行，没有全部验证。
- 程序崩溃时，`crash.log` 里通常没有崩溃的位置，只有信号的名称。
