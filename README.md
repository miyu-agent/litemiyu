<p align="center">
  <img src="docs/assets/logo.png" alt="mi" width="160">
</p>

<p align="center">
  <a href="https://github.com/miyu-agent/mi/stargazers"><img src="https://img.shields.io/github/stars/miyu-agent/mi?style=flat&logo=github&label=Stars" alt="GitHub Stars"></a>
  <a href="https://github.com/miyu-agent/mi/blob/main/LICENSE"><img src="https://img.shields.io/github/license/miyu-agent/mi?style=flat&label=License" alt="License"></a>
  <a href="https://space.bilibili.com/9202840"><img src="https://img.shields.io/badge/-bilibili-00A1D6?style=flat&logo=bilibili&logoColor=white" alt="bilibili"></a>
  <a href="https://github.com/SHORiN-KiWATA/.github/blob/main/SPONSOR.md"><img src="https://img.shields.io/badge/-%E8%B5%9E%E5%8A%A9-ea4aaa?style=flat&logo=githubsponsors&logoColor=white" alt="赞助"></a>
</p>

<p align="center">
  简体中文 | <a href="README.en.md">English</a>
</p>

# mi

mi 是一个架构简洁，新手友好，无需动态链接，开箱即用，占用仅 KiB 级别的终端 AI Agent Harness。

<p align="center">
  <a href="docs/assets/preview-home-zh.webp"><img src="docs/assets/preview-home-zh.webp" alt="mi 首页：输入框和最近会话" width="860"></a>
</p>

<table>
  <tr>
    <td align="center" width="33.33%">
      <strong>对话中</strong><br>
      <a href="docs/assets/preview-chat-zh.webp"><img src="docs/assets/preview-chat-zh.webp" alt="对话中：执行命令、修改代码并回答" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>回答排版</strong><br>
      <a href="docs/assets/preview-answer-zh.webp"><img src="docs/assets/preview-answer-zh.webp" alt="回答里的项目结构、代码块和命令" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>命令列表</strong><br>
      <a href="docs/assets/preview-commands-zh.webp"><img src="docs/assets/preview-commands-zh.webp" alt="输入 / 打开的命令列表" width="100%"></a>
    </td>
  </tr>
  <tr>
    <td align="center" width="33.33%">
      <strong>首次引导</strong><br>
      <a href="docs/assets/preview-oobe-zh.webp"><img src="docs/assets/preview-oobe-zh.webp" alt="首次启动引导：操作方式" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>选择模型供应商</strong><br>
      <a href="docs/assets/preview-provider-zh.webp"><img src="docs/assets/preview-provider-zh.webp" alt="首次启动引导：选择模型供应商" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>终端集成对话</strong><br>
      <a href="docs/assets/preview-shell-zh.webp"><img src="docs/assets/preview-shell-zh.webp" alt="终端无缝集成后，在 shell 提示符后面直接对话" width="100%"></a>
    </td>
  </tr>
  <tr>
    <td align="center" width="33.33%">
      <strong>设置</strong><br>
      <a href="docs/assets/preview-settings-zh.webp"><img src="docs/assets/preview-settings-zh.webp" alt="设置：配置菜单" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>通用设置</strong><br>
      <a href="docs/assets/preview-settings-general-zh.webp"><img src="docs/assets/preview-settings-general-zh.webp" alt="设置：通用页" width="100%"></a>
    </td>
    <td align="center" width="33.33%">
      <strong>会话状态</strong><br>
      <a href="docs/assets/preview-status-zh.webp"><img src="docs/assets/preview-status-zh.webp" alt="会话状态：模型、上下文、用量和缓存命中" width="100%"></a>
    </td>
  </tr>
</table>

## 特点

- KiB 级别的轻量

  `mi`是真正的轻量，用 KiB 级别的占用做到了完整的 TUI Harness 体验。寻常宣传自己轻量的 Agent Harness 会耍文字游戏，计算占用时剔除动态链接消耗的占用，更有甚者会把模型请求外包给 curl 于是自己本身便轻量了一大截。而`mi`是静态程序，你看到的就是真实占用。冷启动占用约 450 KB 内存，干活时约 600 KB，上亿 Token 的长任务占用最高不超过 1 MB。

  <picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/perf-light-use-zh-dark.webp">
  <img src="docs/assets/perf-light-use-zh-light.webp" alt="mi、Miyu 和另外 12 款 Harness 的内存、CPU 和安装占用对比" width="860">
  </picture>

  >测试方法和完整的数据见 [性能测试](docs/性能测试.md)。

- 人性化

  `mi`精心设计的新手引导让小白也能快速上手，界面也简洁美观且易于阅读，交互体验舒适。子代理、跨会话通讯、Loop、定时触发、Skills、MCP、记忆等基本功能开箱即用。

- CLI Tools 架构

  AI 的原生工具只有 `shell`、`view`、`schedule_wakeup` 三件，我将其类比为 AI 的“手脚”、“感官”和“生命”。其他所有工具都是一条命令，使用 shell 调用，就像调用一个普通程序一样，往工具目录里放一个可执行文件就装上了一件新工具，AI 也可以自己编写工具，增删工具不会影响缓存命中。将功能从 Harness 本身分离，把“工具”视作一种需要用“手脚”去使用的东西。这样的架构在保证了极高扩展性的同时还大幅降低了 Token 消耗。

- 极端负载下也能稳定运行

   Agent Harness 必须在任何情况下都能运行，这是我的基本理念之一。经过实测，在电脑极端负载，已经卡的不行，诸如`dsh` `pi` 甚至 Rust 编写的 `codex` `jcode`等 Agent Harness 都无法启动的情况，`mi` 可以正常启动并”救场“。`mi`还支持以[应急模式](docs/应急模式.md)启动，运行于内存中，以应对更极端的场景。

- [终端无缝集成](docs/shell集成.md)

  我设计了 `shellhook` 功能，在新手引导的时候会询问是否将 `mi` 集成进你使用的 shell。集成之后你的终端就变成了 Harness 本身，可以直接打字对话，粘贴多模态文件，甚至直接运行`/model`之类的 TUI 指令。

- 多种使用方式

  `mi` 原生使用  ACP 格式输出，还支持管道符，于是使用方式非常多。无论是[通过 ACP 接入编辑器](docs/编辑器.md)，还是[基于](docs/接口.md) `mi` 做一个[桌面端程序](https://github.com/miyu-agent/mi-agent-desktop)，亦或者[用管道符接入其他命令行工具](docs/命令行.md)

- 毫秒压缩

  为了让用户知道 AI 在做什么，我设计 shell 工具的时候强制 AI 在执行前填写一个标题。在 CLI Tools 架构下这个标题就代表着所有 AI 做过的事情，只要在压缩时留下用户提示词、过程中所有的标题和 AI 输出的正文，整个压缩便几乎没有丢失信息，这就是毫秒压缩。唯一的问题是标题的积累让压缩后的内容膨胀，所以还要结合 AI 摘要，在膨胀时将前段的标题写成摘要。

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

程序和 `core/` 里的核心库 `yujian` 都使用 AGPL-3.0-or-later，见 [`LICENSE`](LICENSE) 和 [`core/LICENSE`](core/LICENSE)。

程序里静态链接的第三方库和它们各自的许可证见 [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt)。

供应商、模型的名称是各自所有者的商标，归各自所有者。
