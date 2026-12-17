# 数据放在哪

> <sub>本文档由 Anthropic 的 Claude Fable 5.2 生成。</sub>

这一页说明 LiteMiyu 在你的电脑上放了哪些文件、各自是做什么的，以及备份、搬到另一台电脑、清理的方法。

## 四个目录

LiteMiyu 按照 XDG 的习惯把文件分放在四个目录里。Linux、macOS、BSD 上都是这几个位置：

| 目录 | 放什么 | 能不能删 |
|---|---|---|
| `~/.config/litemiyu/` | 配置 | 删除之后要重新配置 |
| `~/.local/share/litemiyu/` | 会话和记忆 | 删除之后会话和记忆就没有了 |
| `~/.cache/litemiyu/` | 缓存 | 可以随时删除，会自动重建 |
| `~/.local/state/litemiyu/` | 输入历史和日志 | 可以删除，只是输入历史没有了 |

程序本身只有一个文件，在你安装的位置（例如 `/usr/bin/litemiyu` 或者 `~/.local/bin/litemiyu`）；和它一起发布的联网工具 [`web`](tools.md#放在哪)放在程序旁边，不在下面这四个目录里。除此之外，LiteMiyu 只在临时目录里放几个运行时用的小文件，见下面的[运行时的临时文件](#运行时的临时文件)。

LiteMiyu 新建的目录只有你自己能访问（权限 `700`），新建的文件只有你自己能读写（权限 `600`）。

### 配置：~/.config/litemiyu/

| 文件 | 内容 |
|---|---|
| `config.toml` | 全部配置，见[配置](config.md) |
| `secrets.toml` | 密钥，一行一个 |
| `prompt.md` | 你改过的提示词。没有改过、改回和内置的一样、或者恢复成内置的提示词时，这个文件不存在 |
| `skills/` | 你的技能，一个技能一个文件夹 |
| `tools/` | 你加的命令，一个可执行文件一件，见[工具和权限](tools.md#tools-目录自己加的命令) |

### 数据：~/.local/share/litemiyu/

| 路径 | 内容 |
|---|---|
| `sessions/<会话编号>/` | 一个会话一个文件夹，里面是会话的记录、后台命令的输出、别的会话发来的消息 |
| `blobs/` | 会话里比较大的内容（例如很长的命令输出），多个会话共用 |
| `memory/` | 全局记忆，见[提示词、用户身份和记忆](memory.md#记忆) |
| `projects/<项目>/memory/` | 项目记忆；`projects/<项目>/origin` 记着项目根目录的路径，见[怎样算一个项目](memory.md#怎样算一个项目) |

会话的文件夹里主要有三个文件：

| 文件 | 内容 |
|---|---|
| `log.jsonl` | 会话的记录，JSONL 格式的文本文件，一行一个事件 |
| `meta.json` | 会话的名字、预设、最后使用的时间等。这个文件损坏时，LiteMiyu 会根据 `log.jsonl` 重新算出来 |
| `lock` | 防止同一个会话同时在两个窗口里打开 |

### 缓存：~/.cache/litemiyu/

| 路径 | 内容 |
|---|---|
| `models/` | 从 models.dev 取回的模型目录，以及各家供应商的模型列表 |
| `skills/` | 自带的技能 `skill-creator` |
| `mcp/` | 各个 MCP 服务提供的工具列表 |
| `tool-help/` | tools 目录里各件命令的 `--help` 输出，文件变了以后重新取 |
| `tui/pasted/` | 粘贴进来、还没有发送的图片，退出时删除。[shell 集成](shell.md)里按 `Ctrl+V` 贴的图片放在 `tui/pasted/<shell 的进程号>/`，那个 shell 退出以后照同样的规矩清理。LiteMiyu 没有正常退出时留下的，等那个进程不在了、并且一天没有改动过以后，下一次启动时清理。在 Linux、BSD 上从剪贴板读图时，图先写进 `tui/.clip-<进程号>-<序号>`，收下以后移进 `tui/pasted/`，收不下的立即删除；LiteMiyu 没有正常退出时留下的，等那个进程不在了以后，下一次启动时清理 |
| `tui/edit/` | 用 `Ctrl+G` 打开外部编辑器时的草稿；编辑器出错时你写的内容留在这里 |

### 状态：~/.local/state/litemiyu/

| 路径 | 内容 |
|---|---|
| `history.jsonl` | 你在输入框里输入过的话，`↑` 和 `Ctrl+R` 用的就是它 |
| `logs/mcp-<服务名>.stderr` | MCP 服务输出的错误信息。超过 1 MiB 时改名成 `mcp-<服务名>.stderr.old`（覆盖上一份），再开一份新的，所以一个服务最多留下约 2 MiB |
| `mcp/<服务名>/` | MCP 服务运行时的工作目录 |
| `models/learned.json` | 从供应商的报错里得知的模型上下文窗口 |
| `shellhook/` | [shell 集成](shell.md)的记录：每个终端各用哪个会话、在命令行里按 `Ctrl+V` 贴进去的块（`<终端的记号>.pasted`）等。打开这个终端的 shell 退出以后，对应的记录会被清理 |
| `crash.log` | 程序崩溃时的记录，没有崩溃过就不存在 |
| `keychain-fallback.log` | 只在 macOS 上：读钥匙串的子进程没能启动或者读取失败、改为在对话里直接读取时，记下时间和原因（见[排错](troubleshooting.md#tls-证书验证失败)）；没有发生过就不存在 |
| `settings-fallback.log` | 配置界面没能在单独的进程里启动、改为在对话里直接打开时，记下时间和原因（见[命令](commands.md#config)）；没有发生过就不存在 |

### 运行时的临时文件

| 文件 | 内容 |
|---|---|
| `$XDG_RUNTIME_DIR/litemiyu-<一串字符>.sock` | 每个打开着的窗口一个，别的窗口给它发消息时靠这个文件叫醒它。关闭窗口时删除。没有设置 `XDG_RUNTIME_DIR`、这个目录不能用、或者路径太长时，放在临时目录（`$TMPDIR`，默认 `/tmp`）下的 `litemiyu-<用户编号>/` 里；两处都放不下时不使用这个文件，窗口改为每 5 秒检查一次有没有新消息，消息照样收得到，只是慢一些，不会提示 |
| `$XDG_RUNTIME_DIR/litemiyu-shellhook-<一串字符>.sock` | shell 集成在等后台命令、循环时，每个终端一个，同一个终端里的下一句话靠它交给留着的进程。进程退出时删除。依次尝试三处：`$XDG_RUNTIME_DIR`；设置了 `LITEMIYU_HOME` 时，它下面的 `litemiyu-<用户编号>/`；`/tmp/litemiyu-<用户编号>/`。后两处的目录由 LiteMiyu 建立，只有你能访问；已经存在的目录如果是符号链接、属主不是你、或者其他用户有权限，LiteMiyu 不使用它。套接字文件的完整路径在 Linux 上最多 107 个字节，在 macOS 上最多 103 个字节，超过的那一处不使用 |
| `$TMPDIR/litemiyu-shellhook-typed.<终端的记号>` | shell 集成用来把你在回答时提前输入的字放回命令行，放回以后删除 |

## 改变位置

- 设置了 `XDG_CONFIG_HOME`、`XDG_DATA_HOME`、`XDG_CACHE_HOME`、`XDG_STATE_HOME` 时，对应的目录改放在这些变量指定的位置下面的 `litemiyu/` 里。
- 设置了 `LITEMIYU_HOME` 时，四类文件全部放在这个目录下面，分别是 `config/`、`data/`、`cache/`、`state/` 四个子目录。

`LITEMIYU_HOME` 适合用来试验：想试一个配置又不想影响平时用的那一份，可以这样运行，用完把目录删掉即可：

```bash
LITEMIYU_HOME=/tmp/litemiyu-test litemiyu
```

## 备份和搬家

需要备份的只有两个目录：

```bash
tar -czf litemiyu-backup.tar.gz -C ~ .config/litemiyu .local/share/litemiyu
```

> 备份里有 `secrets.toml`，也就是你的密钥，请像保管密码一样保管这个压缩包。

搬到另一台电脑：在新电脑上装好 LiteMiyu，把这两个目录解压到同样的位置即可。

```bash
tar -xzf litemiyu-backup.tar.gz -C ~
```

如果只想带走配置、不带会话，只复制 `~/.config/litemiyu/` 就可以了。

## 清理

- 删除个别会话：在界面里用 `/sessions` 列表的 `Ctrl+D`，见[会话](sessions.md#删除)。
- 删除缓存：`rm -r ~/.cache/litemiyu`，下次启动会重新获取。
- 全部删除：见[安装、升级、卸载](install.md#卸载)。

## 和 Miyu 的关系

LiteMiyu 的数据和 [Miyu](https://github.com/miyu-agent/miyu) 完全分开：它不读取 Miyu 的配置、会话和记忆，也不向 Miyu 的数据目录写任何东西。
