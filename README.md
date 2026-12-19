<p align="center">
  <a href="https://github.com/SHORiN-KiWATA/.github/blob/main/SPONSOR.md"><img src="https://img.shields.io/badge/-%E8%B5%9E%E5%8A%A9-ea4aaa?style=flat&logo=githubsponsors&logoColor=white" alt="赞助"></a>
</p>

<p align="center">
  简体中文 | <a href="README.en.md">English</a>
</p>

# LiteMiyu

LiteMiyu 是一个终端 TUI Agent Harness（智能体框架）。使用 CLI Tools 架构，AI 的原生工具只有 `shell`、`view`、`schedule_wakeup`三件，子代理、跨会话通讯、MCP 等其余功能都通过 `shell` 工具调用。往工具目录里放一个可执行文件就装上了一件新工具，AI 也可以自己编写工具，增删工具不会影响缓存命中。

LiteMiyu 在轻量化这方面做到了极致，并且没有牺牲使用体验。整个软件只有一个约 5 MB 的静态程序，没有任何依赖，放进 `PATH` 就能使用；启动后占用不到 1 MB 内存，正常干活时约 3 MB，几毫秒就能启动。子代理、跨会话通讯、Loop、定时触发、Skills、MCP、记忆等基本功能开箱即用。所有代码由世界前沿 AI 编写。

电脑出了问题、别的 Agent 都启动不了的时候，LiteMiyu 还可以用应急模式启动，完成“救场”。

## 预览图片

**对话中**

![对话中](docs/assets/tui-chat.webp)

<details>
<summary>更多截图（新会话、设置）</summary>
<br>

**新会话**

![新会话](docs/assets/tui-new.webp)

**设置**

![设置](docs/assets/tui-settings.webp)

</details>

## 极致性能

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/perf-light-use-zh-dark.webp">
  <img alt="轻度使用测试结果" src="docs/assets/perf-light-use-zh-light.webp" width="860">
</picture>

[测试详情](docs/zh/guide/benchmark.md)

## 快速上手

请阅读以下文章快速了解安装方法和基本的使用方法。

- [快速上手](docs/zh/guide/quickstart.md)
- [完整文档](docs/README.md)

用安装脚本安装（Linux、macOS，以及 Android 上的 Termux）：

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh
```

已经安装过时，再运行一次就是更新。卸载，以及卸载并删除配置和数据：

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- uninstall
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- purge
```

## 许可证

AGPL-3.0-or-later，见 `LICENSE`。LiteMiyu 的代码派生自 Miyu，Miyu 同样以 AGPL 发布。

程序里静态链接的第三方库和它们各自的许可证见 `THIRD-PARTY-LICENSES.txt`。

供应商、模型的名称是各自所有者的商标，归各自所有者。LiteMiyu 只在运行时从 models.dev 获取模型目录并缓存在本机，不随程序发布；用到它们不表示这些所有者认可或赞助 LiteMiyu。上面的对比测试里提到的其他软件，名称同样归各自所有者。
