<p align="center">
  <a href="https://github.com/SHORiN-KiWATA/.github/blob/main/SPONSOR.md"><img src="https://img.shields.io/badge/-Sponsor-ea4aaa?style=flat&logo=githubsponsors&logoColor=white" alt="Sponsor"></a>
</p>

<p align="center">
  <a href="README.md">简体中文</a> | English
</p>

# LiteMiyu

LiteMiyu is a terminal TUI agent harness. It uses a CLI tools architecture: the AI's only native tools are `shell`, `view` and `schedule_wakeup`, and everything else, such as subagents, messaging between sessions and MCP, is called through the `shell` tool. Putting an executable file in the tools directory installs a new tool, the AI can write tools itself, and adding or removing tools does not hurt cache hits.

LiteMiyu takes lightness as far as it can go without giving up the experience. The whole thing is one static program of about 5 MB with no dependencies: put it on your `PATH` and it works. It uses under 1 MB of memory after starting and about 3 MB while working, and starts in a few milliseconds. Subagents, cross-session messaging, loops, scheduled continuation, skills, MCP and memory all work out of the box. All of the code is written by frontier AI.

When your computer is in trouble and no other agent will start, LiteMiyu can still start in rescue mode and save the day.

## Screenshots

**In a conversation**

![In a conversation](docs/assets/tui-chat.webp)

<details>
<summary>More screenshots (new session, settings)</summary>
<br>

**New session**

![New session](docs/assets/tui-new.webp)

**Settings**

![Settings](docs/assets/tui-settings.webp)

</details>

## Performance

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/perf-light-use-en-dark.webp">
  <img alt="Light-use test results" src="docs/assets/perf-light-use-en-light.webp" width="860">
</picture>

[Test details](docs/en/guide/benchmark.md)

## Getting started

These pages cover installation and basic use.

- [Quick start](docs/en/guide/quickstart.md)
- [Full documentation](docs/README.md)

Install with the install script (Linux, macOS, and Termux on Android):

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh
```

Run it again to update. To uninstall, or to uninstall and delete the configuration and data:

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- uninstall
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- purge
```

## License

AGPL-3.0-or-later; see `LICENSE`. LiteMiyu's code is derived from Miyu, which is also released under the AGPL.

The third-party libraries statically linked into the program, and their licenses, are listed in `THIRD-PARTY-LICENSES.txt`.

The names of providers and models are trademarks of their respective owners. LiteMiyu only fetches the model catalog from models.dev at run time and caches it locally; the catalog is not distributed with the program. Using these names does not imply that their owners endorse or sponsor LiteMiyu. The same applies to the names of the other programs in the comparison above.
