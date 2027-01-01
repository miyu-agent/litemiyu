<p align="center">
  <a href="README.md">简体中文</a> | English
</p>

# mi

mi is an extremely lightweight AI agent harness for the terminal with a simple architecture. It uses about 450 KB of memory when it has just opened and about 600 KB while working, and even tasks of several thousand steps peak at only about 1 MB. It starts in a few milliseconds. Its three static programs add up to about 3.5 MB, need no dynamic libraries, and run as soon as they are unpacked. Being this light also makes it possible to support a wider range of platforms.

Being light does not cost you the experience. A carefully designed setup guide gets newcomers started quickly, the interface is clean and good-looking, and changing the configuration through the TUI is easy. Subagents, messaging between sessions, loops, scheduled wakeups, skills, MCP and memory all work out of the box.

## Features

- **CLI tools architecture.**

  The AI has only three native tools: `shell`, `view` and `schedule_wakeup`. Everything else, such as subagents, messaging between sessions, web search and MCP, is a command whose usage the AI looks up only when it needs it. However many MCP servers you connect, everyday requests do not get longer. Putting an executable file in the tools directory installs a new tool, the AI can write tools itself, and adding or removing tools does not affect cache hits. This architecture is highly extensible and also greatly reduces token use.

- **It still works when your computer is stuck.**

  Thanks to its extremely light design and its own `rescue` mode, mi can still start in [rescue mode](docs/en/rescue.md) when no other agent will. It runs in memory and helps you save the day.

- **Many ways to use it.**

  mi speaks ACP natively and also works in pipes, and its core, the Rust library [yujian](https://github.com/Shorin-Linux/yujian), can be used on its own, so connecting it to other programs is easy.

  | Use | Description |
  |---|---|
  | Full-screen interface | Run `mi`. Several sessions can work at the same time, and answers, code and tables are laid out for reading; see [Interface](docs/en/interface.md) |
  | Shell integration | Talk to the AI right at your bash, zsh or fish prompt; see [Shell integration](docs/en/shell.md) |
  | Command line | `mi ask` answers one message and exits, which suits scripts; see [Command line](docs/en/cli.md) |
  | Editors | Use it over ACP in Zed, JetBrains, Neovim and other editors; see [Editors](docs/en/editors.md) |
  | Graphical interfaces and other programs | Build your own interface with mi as the core, over ACP; see [Interface for graphical clients](docs/接口.md) (in Chinese) |

- **Compaction in milliseconds.**

  In the CLI tools architecture every tool call is a command, and the AI is required to give each command a title. Those titles make it possible to compact the context in an instant, without waiting, and compaction runs asynchronously.

## Screenshots

**In a conversation**

![In a conversation](docs/assets/tui-chat-en.webp)

<details>
<summary>More screenshots (new session, settings)</summary>
<br>

**New session**

![New session](docs/assets/tui-new-en.webp)

**Settings**

![Settings](docs/assets/tui-settings-en.webp)

</details>

## Performance

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/perf-light-use-en-dark.webp">
  <img src="docs/assets/perf-light-use-en-light.webp" alt="Memory, CPU and install size of mi, Miyu and 12 other harnesses" width="860">
</picture>

See [Benchmarks](docs/en/benchmark.md) for the method and the full results.

## Getting started

These pages cover installation and basic use.

- [Quick start](docs/en/quickstart.md)
- [Full documentation](docs/en/README.md)
- [Migrating from an earlier version](docs/en/install.md#migrating-from-an-earlier-version)

Install with the install script (Linux, macOS, and Termux on Android):

```bash
curl -fsSL https://shorin.xyz/misetup | sh
```

To uninstall, or to uninstall and delete the configuration and data:

```bash
curl -fsSL https://shorin.xyz/misetup | sh -s -- uninstall
curl -fsSL https://shorin.xyz/misetup | sh -s -- purge
```

To install from the AUR, with Homebrew or npm, or from a system package, see [Quick start](docs/en/quickstart.md#installation).

## Supported platforms

| System | Processors |
|---|---|
| Linux | x86-64, aarch64, loongarch64 (new world), riscv64 |
| macOS | Apple silicon |
| Android (in Termux) | 64-bit ARM, x86-64 |

On Windows, use mi inside WSL.

There are no ready-made packages for Intel Macs and for Loongson machines with MIPS64 processors (3A4000 and earlier), but you can build from source (instructions in Chinese):

- [Building on an Intel Mac](experiments/macos-x86_64/README.md)
- [Building on MIPS64 Loongson](experiments/mips64el/README.md)

## Sponsor

I build this project in my spare time and at my own expense. If you like it, you can chip in on the [sponsor page](https://github.com/SHORiN-KiWATA/.github/blob/main/SPONSOR.md). Your support keeps it going.

## License

The program is licensed under AGPL-3.0-or-later; see [`LICENSE`](LICENSE). The core library in `core/`, named `yujian`, is licensed under MPL-2.0; see [`core/LICENSE`](core/LICENSE).

The third-party libraries statically linked into the program, and their licenses, are listed in [`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt).

The names of providers and models are trademarks of their respective owners.
