<p align="center">
  简体中文 | <a href="README.en.md">English</a>
</p>

# mi

mi 是一个架构简洁，极其轻量的终端 AI Agent Harness（智能体框架）。刚打开时占用约 450 KB 内存，正常干活时约 600 KB，连续数千步的长任务最高也只有约 1 MB。启动只需要几毫秒，三个静态程序一共约 3.5 MB，不依赖任何动态库，解压以后就能使用。极度轻量化的设计让更广的跨平台支持变为可能。

轻量化没有牺牲使用体验，mi 精心设计的引导让小白也能快速上手，界面也简洁美观，使用 TUI 进行的配置文件修改非常易用。子代理、跨会话通讯、Loop、定时触发、Skills、MCP、记忆等基本功能开箱即用。

## 特点

- **CLI Tools 架构。** 

  AI 的原生工具只有 `shell`、`view`、`schedule_wakeup` 三件，子代理、跨会话通讯、联网搜索、MCP 等其余功能都是命令，AI 需要时才查看用法。接入再多的 MCP 服务，平时的请求也不会变长。往工具目录里放一个可执行文件就装上了一件新工具，AI 也可以自己编写工具，增删工具不会影响缓存命中。这样的架构在保证了极高扩展性的同时还大幅降低了 Token 消耗。

- **电脑卡住时也能使用。**

   得益于极其轻量的设计和独特的 `rescue` 模式，别的 Agent 都启动不了的时候，mi 还可以用[应急模式](docs/应急模式.md)启动，运行于内存中，完成“救场”。

- **使用方式丰富。** 

  mi 原生使用  ACP 格式输出，同时支持管道符，核心的 Rust 库 [yujian](https://github.com/Shorin-Linux/yujian) 也可以单独使用，于是接入其他程序非常方便。 

  | 用法 | 说明 |
  |---|---|
  | 全屏界面 | 运行 `mi`。多个会话可以同时工作，回答、代码和表格都会排好版显示，见[界面](docs/界面.md) |
  | shell 集成 | 在 bash、zsh、fish 的提示符后面直接和 AI 对话，见 [shell 集成](docs/shell集成.md) |
  | 命令行 | 用 `mi ask` 运行一句话就退出，适合写进脚本，见[命令行](docs/命令行.md) |
  | 编辑器 | 通过 ACP 在 Zed、JetBrains、Neovim 等编辑器里使用，见[编辑器](docs/编辑器.md) |
  | 图形界面和其他程序 | 通过 ACP 把 mi 当作核心，开发自己的界面，见[接口](docs/接口.md) |

- **毫秒压缩。** 

  得益于 CLI Tools 架构，所有工具执行都是一段命令，而运行命令时设计上要求 AI 必须填写一个标题，利用这个标题，便有了毫秒压缩，无需等待，压缩上下文只需要一瞬间，并且还是异步进行

## 预览图片

**对话中**

![对话中](docs/assets/tui-chat-zh.webp)

<details>
<summary>更多截图（新会话、设置）</summary>
<br>

**新会话**

![新会话](docs/assets/tui-new-zh.webp)

**设置**

![设置](docs/assets/tui-settings-zh.webp)

</details>

## 极致性能

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/perf-light-use-zh-dark.webp">
  <img src="docs/assets/perf-light-use-zh-light.webp" alt="mi、Miyu 和另外 12 款 Harness 的内存、CPU 和安装占用对比" width="860">
</picture>

测试方法和完整的数据见 [性能测试](docs/性能测试.md)。

## 快速上手

请阅读以下文章快速了解安装方法和基本的使用方法。

- [快速上手](docs/快速上手.md)
- [完整文档](docs/README.md)
- [从旧版迁移](docs/安装和迁移.md#从旧版迁移)

用安装脚本安装（Linux、macOS，以及 Android 上的 Termux）：

```bash
curl -fsSL https://shorin.xyz/misetup | sh
```

卸载，以及卸载并删除配置和数据：

```bash
curl -fsSL https://shorin.xyz/misetup | sh -s -- uninstall
curl -fsSL https://shorin.xyz/misetup | sh -s -- purge
```

AUR、Homebrew、npm 和系统包的安装方法见[快速上手](docs/快速上手.md#安装)。

## 支持的平台

| 系统 | 处理器 |
|---|---|
| Linux | x86-64、aarch64、loongarch64（新世界）、riscv64 |
| macOS | Apple 芯片 |
| Android（在 Termux 里使用） | 64 位 ARM、x86-64 |

Windows 用户请在 WSL 里使用。

Intel 芯片的 Mac 和 MIPS64 处理器的龙芯（3A4000 以及更早的型号）没有现成的安装包，可以从源码编译：

- [在 Intel 芯片的 Mac 上编译](experiments/macos-x86_64/README.md)
- [在 MIPS64 的龙芯上编译](experiments/mips64el/README.md)

## 赞助

我用业余时间自费开发了这个项目，如果觉得不错的话可以到[赞助页](https://github.com/SHORiN-KiWATA/.github/blob/main/SPONSOR.md)赞助一手，你的支持会让它持续更新下去。

## 许可证

程序使用 AGPL-3.0-or-later，见 [`LICENSE`](LICENSE)。`core/` 里的核心库 `yujian` 使用 MPL-2.0，见 [`core/LICENSE`](core/LICENSE)。

程序里静态链接的第三方库和它们各自的许可证见 [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt)。

供应商、模型的名称是各自所有者的商标，归各自所有者。
