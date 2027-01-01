# 在 Intel 芯片的 Mac 上编译

> <sub>本文档由 Anthropic 的 Claude Opus 5.6 生成。</sub>

mi 不为 Intel 芯片的 Mac 提供发行包，安装脚本也不支持这种 Mac。这一页介绍怎样在 Intel 芯片的 Mac 上，从源码编译和安装 mi。源码不需要修改。

这里的步骤在 Apple 芯片的 Mac 上通过 Rosetta 2 验证过，还没有在真正的 Intel Mac 上运行过，见 [测试过什么](#测试过什么)。

## 适用的电脑

请先点击屏幕左上角的苹果菜单，再点击“关于本机”：

| 显示的内容 | 应该怎样安装 |
|---|---|
| “处理器”一行写着 Intel | 按照这一页的步骤编译 |
| “芯片”一行写着 Apple M1 或者更新的型号 | 使用发行包，见 [安装和迁移](../../docs/安装和迁移.md) |

如果使用 `uname -m` 查看，Intel 芯片显示 `x86_64`，Apple 芯片显示 `arm64`。但是，在通过 Rosetta 2 运行的终端里，Apple 芯片也会显示 `x86_64`，所以请以“关于本机”为准。

根据 Apple 的 [macOS 26.4 发布说明](https://developer.apple.com/documentation/macos-release-notes/macos-26_4-release-notes)，macOS 26 是最后一个支持 Intel 芯片的版本。

## 准备编译用的软件

你需要安装：

- Xcode 的命令行工具，其中包括 `git` 和链接程序。如果还没有安装，请运行 `xcode-select --install`，然后按照窗口中的提示操作；
- [rustup](https://rustup.rs)。第一次编译时，它会自动下载指定日期的 nightly。

然后把源码下载到 `~/mi`。如果你把它放在其他位置，请相应地修改后面的命令：

```bash
git clone https://github.com/miyu-agent/mi ~/mi
```

## 编译

第一次编译需要联网下载依赖。运行：

```bash
cd ~/mi
TARGET=x86_64-apple-darwin tools/build-min.sh --locked
```

完成以后，`target/x86_64-apple-darwin/release/` 里有三个程序：`mi`、`mi-config` 和 `mi-mcp`。它们只使用 macOS 自带的库。

## 安装

下面的命令安装三个程序，以及 AI 联网搜索用的脚本：

```bash
cd ~/mi
mkdir -p ~/.local/lib/mi-agent ~/.local/bin
install -m 755 target/x86_64-apple-darwin/release/{mi,mi-config,mi-mcp} ~/.local/lib/mi-agent/
cp -R assets/tools ~/.local/lib/mi-agent/
ln -sf ~/.local/lib/mi-agent/{mi,mi-config,mi-mcp} ~/.local/bin/
```

这样程序保存在 `~/.local/lib/mi-agent`，三个命令放在 `~/.local/bin`，和安装脚本使用的位置相同。三个程序和 `tools` 目录必须放在一起，请不要单独移动其中的一个。

最后运行 `mi --version`，显示版本号就说明安装成功。如果提示找不到命令，请把 `~/.local/bin` 加入 `PATH`。macOS 默认使用 zsh，可以运行下面的命令，然后重新打开终端：

```bash
echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc
```

以后更新时，请先退出所有正在运行的 mi，再用 `git pull` 更新源码，然后重新编译和安装。安装脚本不支持 Intel 芯片的 Mac，不能用来更新。

## 测试过什么

以下结果来自 2026 年 12 月 31 日的源码。测试使用的是一台 Apple M4 Max 的 Mac，系统是 macOS 26.6，Intel 版本的 mi 通过 Rosetta 2 运行：

| 内容 | 结果 |
|---|---|
| 这一页的命令 | 从 `git clone` 到 `mi --version`，按照原文运行成功，只把下载源码的网址换成了本机的一份。rustup 和它自动下载的 nightly 都是 Intel 版本，也通过 Rosetta 2 运行。这样安装的一份通过了 12 个场景 |
| 三个程序的大小 | `mi` 约 2.03 MB，`mi-config` 约 0.59 MB，`mi-mcp` 约 0.87 MB |
| 依赖的库 | 只有 macOS 自带的 `libSystem` 和 `libiconv` |
| 界面、对话、第一次打开时的引导、运行命令、撤回、压缩、子代理、配置程序、`mi ask`、MCP（包括在浏览器里登录），使用 HTTP 和 HTTPS（TLS 1.2） | 45 个场景中 42 个通过，3 个因为缺少测试需要的工具而没有运行。其余的场景和单元测试使用的 Intel 版本，是用 Apple 芯片版本的编译工具编译的 |
| 单元测试 | 测试时共 2337 条，之后又增加了一些。运行了 2334 条，2333 条通过，1 条没有通过；其余 3 条平时就不运行，或者会读取系统的证书信任设置 |

没有通过的是单元测试 `blocks_never_overlap_and_everything_goes_back`。它检查的内容都正确，只有最后一步不符：mi 把不再使用的内存还给系统以后，系统应该显示还占用 1 页，实际显示 11 页，也就是多出 40 KB。Rosetta 2 里的程序看到的一页是 4 KB，而 Apple 芯片一次分配 16 KB，所以页数对不上。用一个十几行的程序单独试过：只写入一个字节，Rosetta 2 里显示占用 4 页，在 Apple 芯片上直接运行则显示 1 页。这可以说明前 4 页，其余 7 页没有找出确切的原因。同一条测试在 Apple 芯片上直接运行时可以通过。

## 没有测试过什么

- **没有在真正的 Intel Mac 上运行过。** Rosetta 2 使用的是 Apple 芯片的内核。
- **只在 macOS 26.6 上运行过。** 程序文件里标明的最低版本是 macOS 10.12，但是程序用到了 macOS 10.15 才提供的功能，所以至少需要 macOS 10.15。更旧的编译工具能否编译，也没有验证过。
- **没有测量过内存占用。** Rosetta 2 需要保存转换以后的代码，内存页的大小也不同，测量的结果不能代表 Intel Mac。
- 没有验证过从系统读取受信任的根证书。测试用环境变量 `SSL_CERT_FILE` 指定了证书。如果程序提示找不到根证书，请参考 [配置](../../docs/配置.md) 里关于 `SSL_CERT_FILE` 的说明。
- 没有用 TLS 1.3 完整地连接过，因为测试用的服务器只支持 TLS 1.2。
- 程序崩溃时，`crash.log` 里通常没有崩溃的位置，只有信号的名称。
