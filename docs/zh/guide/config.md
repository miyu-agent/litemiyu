# 配置

> <sub>本文档由 Anthropic 的 Claude Fable 5.2 生成。</sub>

这一页是 LiteMiyu 的全部配置：配置界面的每一页，以及配置文件里可以写的每一项。

## 两种改法

LiteMiyu 的配置保存在一个文件里：`~/.config/litemiyu/config.toml`。修改它有两种方法：

- **配置界面**（推荐）：在界面里运行 `/config`，或者在终端里运行 `litemiyu config`。改动会立即写进配置文件。在界面里打开的配置界面也是在单独的进程里运行的，关上时这个进程退出，改动在关上时用到当前的对话上（见[命令](commands.md#config)）。
- **直接编辑文件**：用任何编辑器修改 `config.toml`。有几项只能用这种方法修改，下面会标出来。修改之后重新启动 LiteMiyu 生效。

密钥单独保存在旁边的 `secrets.toml` 里，`config.toml` 里只写引用，所以把 `config.toml` 给别人看、放进自己的 dotfiles 仓库都不会泄露密钥。

## 配置界面

![配置界面](../../assets/tui-settings.webp)

主菜单有这几页：

| 页 | 内容 |
|---|---|
| `通用` | 显示、新会话、会话、终端界面、时间线、交互、压缩 |
| `外观` | 配色方案、图标 |
| `供应商和模型` | 供应商、默认模型，见[模型和供应商](models.md) |
| `提示词` | AI 提示词、用户提示词（用户身份），见[提示词、用户身份和记忆](memory.md) |
| `预设` | 新建、编辑、删除预设，见[预设](presets.md)。默认预设在 `通用` 页设置 |
| `工具` | 随程序安装的工具的开关，现在只有 `联网`（`web`）。装了 `web` 才有这一页，见[工具和权限](tools.md#随程序安装的工具web) |
| `MCP` | MCP 服务的状态、开关。配置了 MCP 服务才有这一页，见[技能和 MCP](skills-mcp.md) |
| `技能` | 技能的说明、开关 |

操作方法写在每一页的最下面：

| 按键 | 作用 |
|---|---|
| `j` `k` 或者 `↑` `↓` | 移动 |
| `Enter` | 进入一页；编辑选中的一项 |
| `d` | 把选中的一项恢复成默认值，会先询问确认 |
| `Esc` | 返回上一层；`q` 在主菜单里退出配置界面 |

![通用页](../../assets/tui-settings-general.webp)

保存成功时页面下方显示 `已保存`。大部分配置立即生效，或者从下一句话开始生效；只有界面语言会提示 `重启 LiteMiyu 后生效`。

## 全部配置项

下面按配置界面的页面顺序列出每一项。“键”是它在 `config.toml` 里的写法，例如 `tui.keys` 写成：

```toml
[tui]
keys = "arrows"
```

### 通用

| 界面上的名字 | 键 | 默认 | 说明 |
|---|---|---|---|
| `界面语言` | `ui.language` | `auto` | `auto`（跟随系统）、`zh`、`en`。重启后生效 |
| `默认预设` | `sessions.default` | `full` | 新会话没有另外指定时使用的预设：`full`（全部功能）、`bare`（无功能），或者你自己定义的预设的名称，见[预设](presets.md)。只影响之后新开的会话 |
| `后台命令最长运行时间` | `jobs.max_running` | `30m` | AI 放到后台的命令最多运行多久，范围 1 分钟到 2 小时。写成 `30m`、`2h` 这样 |
| `侧边栏最近会话` | `tui.sidebar_sessions` | `8` | 侧边栏列出几个会话，`0` 表示不显示。范围 0 到 100 |
| `侧边栏跳转消息` | `tui.sidebar_jumps` | `8` | 侧边栏列出你说过的几句话，`0` 表示不显示。范围 0 到 100 |
| `动画刷新间隔` | `tui.animation_interval_ms` | `120` | 等待模型回应时，转圈、状态行流光等动画每隔多少毫秒更新一次。数值越小动画越流畅，占用的 CPU 越多。范围 40 到 1000 |
| `自动折叠时间线` | `tui.timeline_fold` | `true` | 回答完成后，把这一轮的步骤折叠成一行 |
| `展开思考` | `tui.timeline_expand_thought` | `false` | 思考的内容默认显示全文，而不是只显示预览 |
| `展开命令` | `tui.timeline_expand_command` | `false` | 命令的输出默认显示全文 |
| `展开编辑` | `tui.timeline_expand_edit` | `false` | 文件改动的差异默认显示全文 |
| `时间线区域高度限制` | `tui.timeline_limit_live` | `false` | 打开以后，进行中的步骤只显示最新的几行；关闭时全部展开 |
| `思考预览行数` | `tui.timeline_thought_rows` | `15` | 思考进行中显示最新的几行。范围 3 到 60 |
| `命令预览行数` | `tui.timeline_preview_rows` | `10` | 命令的输出最多预览几行。范围 3 到 60 |
| `按键模式` | `tui.keys` | `vim` | `vim` 或者 `arrows`（方向键），见[界面和按键](interface.md#按键模式vim-和方向键) |
| `压缩触发线` | `compaction.line` | `85` | 上下文用到窗口的百分之几时自动压缩，范围 20 到 95。窗口比较小的模型要给回答留出空间，实际会更早压缩 |
| `预压缩` | `compaction.prepare` | `true` | 上下文快满时在后台提前准备好摘要，到触发线时直接换上，不用停下来等 |

### 外观

| 界面上的名字 | 键 | 默认 | 说明 |
|---|---|---|---|
| `明暗` | `tui.theme_mode` | `auto` | `auto`（跟随终端的背景色）、`dark`、`light` |
| `背景填充` | `tui.theme_background` | `true` | 整个界面铺上配色方案的底色。关掉以后使用终端自己的背景，适合设置了透明背景的终端 |
| `图标` | `tui.icons` | `nerd` | `nerd`（Nerd Font 图标）或者 `plain`（普通字符） |

LiteMiyu 没有可以切换的主题。界面的颜色是根据终端的前景色和背景色算出来的，所以换了终端的配色，LiteMiyu 的颜色也跟着变。

终端不回答颜色查询时，LiteMiyu 在支持真彩色的终端里使用内置的 Tokyo Night 配色：`明暗` 是 `auto` 时使用深色的一套，选了 `dark`、`light` 的按选择的使用。`背景填充` 关掉时，或者终端不支持真彩色时，界面的文字改用终端自己的 16 种颜色，以便在任何背景上都看得清。

### 提示词

| 界面上的名字 | 键 | 说明 |
|---|---|---|
| `提示词` | （单独的文件 `prompt.md`） | 每个会话开头交给 AI 的一段话，内置的是空的；第一次启动的引导会写好一句 `You are a helpful software engineer.`。按 `Enter` 在大窗口里修改，`d` 恢复成内置的，见[提示词、用户身份和记忆](memory.md#提示词) |
| `用户名称` | `profile.name` | AI 平时对你的称呼，最多 64 个字符 |
| `期望回复语言` | `profile.preferred_reply_language` | AI 默认使用哪种语言回复，最多 64 个字符。不设时不告诉 AI |
| `具体描述` | `profile.about` | 你想让 AI 了解的关于你的信息，可以写几行，最多 2000 个字符 |

三项用户身份都没有默认值，不填写时不交给 AI。配置文件里写成：

```toml
[profile]
name = "小林"
preferred_reply_language = "简体中文"
about = "写 Rust 的独立开发者"
```

### 供应商和模型

这一页的用法见[模型和供应商](models.md)。对应的配置：

```toml
[providers.deepseek]
key = { secret = "deepseek" }

[providers.local]
name = "本机的模型"
driver = "openai-chat"
base_url = "http://127.0.0.1:8080/v1"

[providers.local.models.my-model]
window = 32000
max_output = 4096

[models]
chat = "deepseek/deepseek-chat"
```

每家供应商一张 `[providers.<ID>]` 表：

| 键 | 说明 |
|---|---|
| `name` | 界面上显示的名字。没有填写时使用模型目录里的名字，目录里也没有就显示 ID |
| `driver` | 接口：`openai-chat`、`anthropic`、`openai-responses`。模型目录里有的供应商可以不写。这个版本不再支持 `acp`，见[把别的 agent 当作模型](models.md#把别的-agent-当作模型) |
| `base_url` | 接口的地址。模型目录里有的供应商可以不写 |
| `key` | 密钥的引用：`{ secret = "名字" }` 指向 `secrets.toml` 里的一行，`{ env = "变量名" }` 从环境变量读取。没有填写时请求不带认证。用 `{ env = … }` 引用的环境变量不会传给 AI 运行的命令，AI 无法从命令里读到它 |
| `catalog` | 这家对应模型目录里的哪一家。例如一个只转发 DeepSeek 的中转站可以写 `catalog = "deepseek"`，这样模型的窗口和价格就按照 DeepSeek 的来计算 |
| `local` | 是不是本机运行的模型服务（价格按 0 计算）。没有填写时按地址判断：地址在本机就是 |
| `headers` | 另外发送的请求头，例如中转站要求的头，见[另配的请求头](#另配的请求头)。只能在文件里写 |

每个模型一张 `[providers.<ID>.models.<模型名>]` 表，都是可选的，用来补充或者覆盖模型目录里的资料：

| 键 | 说明 |
|---|---|
| `window` | 上下文窗口，单位 token |
| `max_output` | 最大输出，单位 token |
| `inputs` | 能接收的输入，例如 `["text", "image"]`。可以写 `text`、`image`、`pdf`、`audio`、`video` |
| `effort` | 默认的思考程度，必须是这个模型有的一档 |
| `temperature` | 温度，0 到 2。没有填写时不发送 |
| `reasoning` | 这个模型有哪几档思考程度，例如 `["low", "medium", "high"]`。只能在文件里写。没有填写时使用模型目录里的档位；目录里也没有、而你填写了 `effort` 时，按接口的常见档位处理：DeepSeek 的模型（模型名里有 `deepseek`，或者供应商是 DeepSeek 官方）是 `high`、`max`，Anthropic 的接口是 `low`、`medium`、`high`、`max`，两种 OpenAI 的接口是 `low`、`medium`、`high`；能关闭思考的供应商（Anthropic 的接口、DeepSeek 官方）前面多一档 `off`。`effort` 不在这几档里时按未设置处理 |
| `catalog` | 这个模型对应模型目录里的哪一个，写成 `供应商/模型`。只能在文件里写 |
| `added` | 这个模型是你自己添加的（配置界面里按 `n` 添加时自动写上）。写了 `true` 的模型即使不在供应商的模型列表里也会列出，见[模型](models.md) |

默认模型在 `[models]` 表里：

| 键 | 说明 |
|---|---|
| `chat` | 新会话使用的模型，写成 `供应商/模型`，也可以写模型分级的一档，例如 `@normal` |
| `vision` | 多模态模型：对话模型不支持多模态时，由它提供多模态能力。可以不写 |
| `flagship`、`normal`、`lite` | 模型分级的三档（`@旗舰`、`@普通`、`@轻量`），每一档写一个模型，写成 `供应商/模型`。都可以不写。见[模型分级](models.md#模型分级) |

#### 另配的请求头

有的中转站要求请求带上特定的头，例如它自己的令牌，或者靠头来知道这一次请求的模型和上下文窗口。这时可以在供应商的表里写 `headers`，每一条写成「名字: 值」：

```toml
[providers.relay]
base_url = "https://relay.example.com/v1"
key = { secret = "relay" }
headers = [
  "X-Relay-Token: {secret:relay-token}",
  "X-Model: {model}",
  "X-Context-Window: {context_window}",
  "X-Max-Output: {max_output}",
]
```

值里可以写下面这些占位，发送请求时换成实际的值：

| 占位 | 换成 |
|---|---|
| `{model}` | 这一次请求的模型名，也就是请求里 `model` 写的那一个 |
| `{context_window}` | 这个模型的上下文窗口，单位 token |
| `{max_output}` | 这一次请求的最大输出，单位 token。请求里写了输出上限时用它，没有写时用模型的最大输出 |
| `{session_digest}` | 根据会话算出的一串字符，同一个会话总是同一个值 |
| `{secret:名字}` | `secrets.toml` 里这个名字的那一行 |
| `{env:变量名}` | 这个环境变量的值 |

使用方法如下：

- 令牌请写成 `{secret:名字}` 或 `{env:变量名}`，这样配置文件里不会出现令牌。它们和 `key` 一样，在找不到这个密钥、环境变量没有设置或者是空的时候，这个供应商就用不上，发话时会提示没有可用的模型。用 `{env:…}` 引用的环境变量也不会传给 AI 运行的命令。
- 如果这一次不知道上下文窗口或者最大输出（配置里没写，模型目录里也没有），用到它的那一条头就不发送，其他的头照常发送。
- 没有用到 `{model}`、`{context_window}`、`{max_output}` 的头，发给这个供应商的所有请求都会带上，包括获取模型列表和测试连接。用到它们的头只在对话的请求里发送，获取模型列表和测试连接时不发送。
- 同一个名字（不区分大小写）只发送一条，写在这里的那一条代替 LiteMiyu 自带的同名的头，例如 `User-Agent`。`Host`、`Content-Length`、`Transfer-Encoding`、`Connection`、`Content-Type`、`Accept` 由 LiteMiyu 自己写，不能在这里写。
- 每一条最多 8192 个字符。只要有一条写得不对（不是「名字: 值」、写了不能写的头、写了上表以外的占位），整个 `headers` 都不生效，第一次发话以后输入框上方会提示 `以下内容无效，已忽略：配置项 providers.<ID>.headers`，`/config` 主菜单的最下面也会列出它。
- 设置界面不显示 `headers`，在设置界面里修改这个供应商的其他项时，这一行保持原样。

#### 模型的价格

模型目录里没有价格、或者你的价格和目录不一样（例如中转站有折扣）时，可以在文件里写价格，底栏的花费就按照你写的计算。价格只能在文件里写：

```toml
[providers.local.models.my-model.price]
input = 2.0          # 每一百万输入 token 的价格
output = 8.0         # 每一百万输出 token 的价格
cache_read = 0.2     # 可选：命中缓存的输入
cache_write = 2.5    # 可选：写入缓存的输入
currency = "CNY"     # 可选：币种，默认 USD
```

只要写了其中一项，这个模型的价格就全部以你写的为准。如果只是打折，可以不写价格，在模型的表里写一个倍率，例如 `price_multiplier = 0.5`。

#### 模型目录

模型目录怎么获取只能在文件里修改，一般不需要动：

```toml
[models.catalog]
update = true                          # 设成 false 就不联网获取
url = "https://models.dev/api.json"    # 从哪里获取
every = "24h"                          # 多久更新一次，范围 1 小时到 30 天
```

环境变量 `LITEMIYU_CATALOG_UPDATE=false` 的作用和 `update = false` 一样，并且优先于配置文件。

### MCP 和技能

MCP 服务写在 `[mcp.<名字>]` 表里，写法见[技能和 MCP](skills-mcp.md#添加-mcp-服务)。

技能、MCP 服务和随程序安装的工具的开关在 `[features]` 表里。没有写的都是开着的：

```toml
[features]
skill-commit-message = false    # 关掉名叫 commit-message 的技能
mcp-echo = false                # 关掉名叫 echo 的 MCP 服务
web = false                     # 关掉随程序安装的工具 web（联网）
```

## 配置写错了会怎样

- **个别配置项写错**（名字不存在、值不对）：这一项被忽略，使用默认值，其他配置照常生效。发第一句话时会提示 `以下内容无效，已忽略：配置项 …。详情请查看 /config`；`/config` 的主菜单最下面会逐项列出写错的配置项和原因，例如 `config.toml 中的配置项 ui.nope 无效，已忽略（没有这个配置项）`。见[技能和 MCP](skills-mcp.md#以下内容无效已忽略)。
- **整个文件有语法错误**（不是合法的 TOML）：LiteMiyu 仍然可以启动，但是不能对话，配置界面里也不能修改，会显示 `config.toml 第 16 行第 2 列有语法错误：请手动修正后重新打开`。按照提示的行号用编辑器改正即可。

> 实在改不好的话，可以把 `config.toml` 改个名字，重新运行 `litemiyu` 走一遍首次引导，再把需要的内容从旧文件里抄回来。

## 一份完整的例子

```toml
[ui]
language = "zh"

[tui]
keys = "arrows"
icons = "plain"
theme_mode = "dark"

[sessions]
default = "full"

[providers.deepseek]
key = { secret = "deepseek" }

[models]
chat = "deepseek/deepseek-chat"

[compaction]
line = 80

[jobs]
max_running = "1h"

[profile]
name = "小林"
preferred_reply_language = "简体中文"
```

对应的 `secrets.toml`：

```toml
deepseek = "sk-…"
```
