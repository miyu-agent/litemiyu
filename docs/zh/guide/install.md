# 安装、升级、卸载

> <sub>本文档由 Anthropic 的 Claude Fable 5.2 生成。</sub>

这一页是 LiteMiyu 的安装、升级和卸载方法。如果只是想尽快用上，看[快速上手](quickstart.md)就够了。

> 下面各节命令里的 `<版本>` 请换成[发行版页面](https://github.com/miyu-agent/litemiyu/releases)上的版本号，例如 `2026.11.0`。预发布版的版本号写成 `2026.11.0-rc.1` 这样。

## 选择安装方式

LiteMiyu 整个程序只有一个文件 `litemiyu`，不带其他资源文件；压缩包里程序的旁边另有一个 `tools/` 文件夹，里面是和程序一起发布的联网工具 [`web`](tools.md#随程序安装的工具web)，程序照自己的位置找到它。压缩包一共六份（下表四份，另有 [Android](#androidtermux) 的两份），解压以后放进自己的目录就能用，不需要管理员权限：

| 系统 | 压缩包 | 说明 |
|---|---|---|
| Linux x86_64 | `litemiyu-<版本>-linux-x86_64.tar.gz` | 全静态链接，不依赖任何共享库，任何发行版都能运行 |
| Linux aarch64 | `litemiyu-<版本>-linux-aarch64.tar.gz` | 同上，例如树莓派 4、5 的 64 位系统和 ARM 服务器 |
| Linux loongarch64（龙芯） | `litemiyu-<版本>-linux-loongarch64.tar.gz` | 同上，只支持新世界的系统，要求 CPU 带 LSX 向量扩展（见下面的说明） |
| macOS（Apple 芯片） | `litemiyu-<版本>-macos-aarch64.tar.gz` | 只链接系统自带的库 |

龙芯的这一份只支持「新世界」的系统，也就是上游内核和新版发行版使用的接口（例如 Loongnix 25、Debian 的 loong64、Anolis OS 23、openEuler、deepin 23、AOSC OS、Arch Linux 的龙芯移植）；`uname -m` 显示 `loongarch64` 的系统才能运行，旧世界的系统（例如 Loongnix 20、UOS 早期的龙芯版）不能运行。程序使用 LSX 向量指令，龙芯 3A5000 及以后的处理器都带 LSX；不带 LSX 的小型处理器（例如 2K1000LA）不能运行，这一点是按照编译器的目标说明和龙芯的处理器资料判断的，没有在这类处理器上实测。

Linux 的三份另外各有三种系统包。系统包里的程序和压缩包里的一字不差，安装在 `/usr/bin/litemiyu`，联网工具 `web` 在 `/usr/share/litemiyu/tools/web`，不依赖任何其他的包；安装、升级和卸载都交给系统的包管理器，需要管理员权限：

| 系统包 | 适用的系统 | x86_64 的文件 | aarch64 的文件 | loongarch64 的文件 |
|---|---|---|---|---|
| deb | Debian、Ubuntu、Loongnix、deepin | `litemiyu_<版本>-1_amd64.deb` | `litemiyu_<版本>-1_arm64.deb` | `litemiyu_<版本>-1_loong64.deb` |
| rpm | Fedora、RHEL、openSUSE、Anolis OS、openEuler | `litemiyu-<版本>-1.x86_64.rpm` | `litemiyu-<版本>-1.aarch64.rpm` | `litemiyu-<版本>-1.loongarch64.rpm` |
| Arch 的包 | Arch Linux、Arch Linux ARM、Arch Linux 的龙芯移植 | `litemiyu-<pkgver>-1-x86_64.pkg.tar.zst` | `litemiyu-<pkgver>-1-aarch64.pkg.tar.zst` | `litemiyu-<pkgver>-1-loong64.pkg.tar.zst` |

Arch 的包的文件名里，预发布版的版本号写成 `2026.11.0rc1` 这样（`<pkgver>`），正式版和 `<版本>` 相同。

不同的系统推荐的安装方式：

| 系统 | 推荐 |
|---|---|
| Debian、Ubuntu | [deb](#debdebianubuntu) |
| Fedora、RHEL、openSUSE | [rpm](#rpmfedorarhelopensuse) |
| Arch Linux、Arch Linux ARM | [AUR](#arch-linuxaur)；不想用 AUR 的话安装 [Arch 的包](#arch-的包arch-linuxarch-linux-arm) |
| macOS（Apple 芯片） | [Homebrew](#homebrewmacoslinux)，或者[下载发行包](#下载发行包linuxmacos) |
| 其他 Linux 发行版 | [下载发行包](#下载发行包linuxmacos)；已经在用 Homebrew 的话也可以用 [Homebrew](#homebrewmacoslinux) |
| 已经装了 Node.js 的 Linux、macOS（Apple 芯片） | 也可以用 [npm](#npm) |
| Intel 芯片的 Mac、FreeBSD 等 BSD、其他 POSIX 兼容的系统 | [从源码编译](#从源码编译) |
| Windows | 在 WSL2 里按照 Linux 的方法安装 |
| Android 手机 | 在 Termux 里用[安装脚本](#androidtermux) |

## 安装脚本（Linux、macOS）

安装脚本会按这台电脑的情况选择安装方式，不需要你自己挑：

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh
```

| 这台电脑的情况 | 脚本的做法 |
|---|---|
| Arch 系（龙芯的除外），并且装了 `base-devel` | 从 [AUR](#arch-linuxaur) 下载 `litemiyu-bin` 的打包文件，用 `makepkg -si` 装成系统包。安装进系统那一步会用到 `sudo` |
| macOS，并且装了 Homebrew | 运行 `brew install miyu-agent/tap/litemiyu` |
| 龙芯（新世界的 Linux） | 下载龙芯的发行包，安装到 `~/.local`，同下面的「其他情况」；装了 `base-devel` 的龙芯 Arch 系统也这样装，AUR 上的包没有龙芯的 |
| Android（在 Termux 里） | 下载 Android 的发行包，安装到 `~/.local`，同下面的「其他情况」，见 [Android（Termux）](#androidtermux) |
| 其他情况 | 下载[发行包](#下载发行包linuxmacos)，核对校验和，把程序放在 `~/.local/lib/litemiyu`，命令是 `~/.local/bin/litemiyu`。不需要管理员权限 |
| 用 root 运行（live 环境这类只有 root 的地方，或者 `sudo sh`） | 不管是哪种系统，都下载发行包，把程序放在 `/usr/local/lib/litemiyu`，命令是 `/usr/local/bin/litemiyu`，这台电脑上的所有用户都能使用。脚本不修改任何 shell 的配置文件 |

- 给自己一个人安装时，请用普通用户运行。用 root 运行时安装到 `/usr/local`；用 `sudo` 运行时，脚本不在任何家目录里写文件，结尾印出的更新、卸载命令前面会带上 `sudo`。
- 已经安装过时，再运行一次就是更新到最新版。安装到 `~/.local` 的会保留上一个版本，更早的版本会被删除。
- `PATH` 里没有 `~/.local/bin` 时，脚本会在 shell 的配置文件里加一段把它加进去，在新打开的终端里生效。不想让脚本修改配置文件的话，加上 `--no-modify-path`。
- 联网工具 `web` 跟着程序放在版本目录里（例如 `~/.local/lib/litemiyu/releases/<版本>/tools/web`），不在家目录的别处放文件；更新、卸载都跟着程序走。用 root 或者 `sudo` 安装的，这台电脑上的所有用户都能用。
- 电脑上已经有用别的方式安装的 LiteMiyu（系统包、npm）时，脚本不会再安装第二份，只说明那一份怎么更新和卸载。
- 下载发行包安装时（`~/.local` 或者 `/usr/local`）可以指定版本：把命令末尾的 `sh` 换成 `sh -s -- --version <版本>`。
- 没有预编译包的系统（Intel 芯片的 Mac、BSD、其他架构的 Linux）上，脚本只给出提示，不做任何改动。

卸载：

```bash
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- uninstall   # 卸载，保留配置和数据
curl -fsSL https://shorin.xyz/litemiyusetup | sh -s -- purge       # 卸载，并删除配置和数据
```

脚本会先列出将要删除和保留的内容，等你确认以后再执行；加上 `--yes` 可以跳过确认。卸载时脚本会一并移除 [shell 集成](shell.md)。`purge` 删除的是[数据放在哪](data.md)里列的四个目录，删除以后无法恢复；LiteMiyu 的全屏界面还开着时，`purge` 会拒绝执行。

安装在 `/usr/local` 的，卸载时也要用 root 运行（把命令末尾的 `sh` 换成 `sudo sh`）。用 `sudo` 卸载时，脚本只删除 `/usr/local` 里的程序，不动任何用户的配置、数据和 shell 集成，并在结尾印出那个用户自己删除它们的命令；直接以 root 登录运行的 `purge` 照常删除 root 自己的配置和数据。

## deb（Debian、Ubuntu）

1. 下载包和校验文件，并校验

    `arch` 在 x86_64 的机器上是 `amd64`，在 aarch64 的机器上是 `arm64`，在龙芯的机器上是 `loong64`：

    ```bash
    version=<版本>
    arch=amd64   # 或者 arm64、loong64
    base=https://github.com/miyu-agent/litemiyu/releases/download/v$version
    curl -LO "$base/litemiyu_${version}-1_${arch}.deb"
    curl -LO "$base/SHA256SUMS"
    grep " litemiyu_${version}-1_${arch}.deb\$" SHA256SUMS | sha256sum -c -
    ```

2. 安装

    ```bash
    sudo apt install "./litemiyu_${version}-1_${arch}.deb"
    ```

    文件名前面的 `./` 不能省略，否则 `apt` 会到软件源里找这个名字的包。

- 升级：下载新版本的包，用同样的 `sudo apt install` 命令安装，旧版本会被替换。
- 卸载：`sudo apt remove litemiyu`。

程序安装在 `/usr/bin/litemiyu`，许可证在 `/usr/share/doc/litemiyu/`。

## rpm（Fedora、RHEL、openSUSE）

1. 下载包和校验文件，并校验

    `arch` 是 `x86_64`、`aarch64` 或者 `loongarch64`：

    ```bash
    version=<版本>
    arch=x86_64   # 或者 aarch64、loongarch64
    base=https://github.com/miyu-agent/litemiyu/releases/download/v$version
    curl -LO "$base/litemiyu-${version}-1.${arch}.rpm"
    curl -LO "$base/SHA256SUMS"
    grep " litemiyu-${version}-1.${arch}.rpm\$" SHA256SUMS | sha256sum -c -
    ```

2. 安装

    ```bash
    sudo dnf install "./litemiyu-${version}-1.${arch}.rpm"                              # Fedora、RHEL
    sudo zypper install --allow-unsigned-rpm "./litemiyu-${version}-1.${arch}.rpm"     # openSUSE
    ```

    这个包没有签名，所以 openSUSE 上要加 `--allow-unsigned-rpm`。在 Fedora、RHEL 上请用上面的 `dnf install` 安装；直接用 `rpm -i` 安装时，新版本的系统会因为没有签名而拒绝，要加 `--nosignature`。包的完整性由上一步的校验保证。

- 升级：下载新版本的包，用同样的命令安装，旧版本会被替换。
- 卸载：`sudo dnf remove litemiyu`（Fedora、RHEL）或者 `sudo zypper remove litemiyu`（openSUSE）。

程序安装在 `/usr/bin/litemiyu`，许可证在 `/usr/share/licenses/litemiyu/`。

## Arch 的包（Arch Linux、Arch Linux ARM）

1. 下载包和校验文件，并校验

    文件名里的版本号是 `pkgver`。预发布版的 `pkgver` 去掉了 `-rc.` 里的 `-` 和 `.`，例如 `2026.11.0-rc.1` 写成 `2026.11.0rc1`，第二行就是做这个换算的：

    ```bash
    version=<版本>
    pkgver=${version/-rc./rc}
    arch=x86_64   # 或者 aarch64；龙芯的 Arch Linux 移植写 loong64
    base=https://github.com/miyu-agent/litemiyu/releases/download/v$version
    curl -LO "$base/litemiyu-${pkgver}-1-${arch}.pkg.tar.zst"
    curl -LO "$base/SHA256SUMS"
    grep " litemiyu-${pkgver}-1-${arch}.pkg.tar.zst\$" SHA256SUMS | sha256sum -c -
    ```

2. 安装

    ```bash
    sudo pacman -U "litemiyu-${pkgver}-1-${arch}.pkg.tar.zst"
    ```

- 升级：这个包不在任何软件源里，`pacman -Syu` 不会升级它。下载新版本的包，用同样的 `sudo pacman -U` 命令安装。
- 卸载：`sudo pacman -R litemiyu`。

程序安装在 `/usr/bin/litemiyu`，许可证在 `/usr/share/licenses/litemiyu/`。

## Arch Linux（AUR）

AUR 上的包名是 [`litemiyu-bin`](https://aur.archlinux.org/packages/litemiyu-bin)。用 AUR 安装的话，升级可以跟着系统一起做：

```bash
paru -S litemiyu-bin   # 或者 yay -S litemiyu-bin
```

这个包安装的是发行包里的那一个程序，不在你的电脑上编译。x86_64 和 aarch64 都可以安装；龙芯的系统不能用这个包，请用 Arch 的包或者安装脚本。

- 升级：跟着系统更新，例如 `paru -Syu`。
- 卸载：`sudo pacman -R litemiyu-bin`。

程序安装在 `/usr/bin/litemiyu`，许可证在 `/usr/share/licenses/litemiyu-bin/`。`litemiyu-bin` 和上一节的 Arch 的包（包名 `litemiyu`）装的是同一个文件，两个不能同时安装。

## Homebrew（macOS、Linux）

```bash
brew install miyu-agent/tap/litemiyu
```

这条命令会添加 [miyu-agent/tap](https://github.com/miyu-agent/homebrew-tap) 这个软件源，然后下载对应系统的发行包、核对校验和、安装。它支持 Apple 芯片的 macOS，以及 Linux 上的 Homebrew（x86_64、aarch64）；不支持 Intel 芯片的 Mac。

- 升级：`brew upgrade litemiyu`。
- 卸载：`brew uninstall litemiyu`。不再需要这个软件源的话，再运行 `brew untap miyu-agent/tap`。

安装的程序和发行包里的是同一个文件。

## npm

电脑上已经有 Node.js（16 或更新的版本）的话，可以用 npm 安装：

```bash
npm install -g litemiyu
```

这个包还有一个带组织前缀的名字 `@miyu-agent/litemiyu`，两个名字的内容相同，用 `npm install -g @miyu-agent/litemiyu` 安装也可以。

`litemiyu` 这个包本身不带程序。程序放在每个平台各一个的包里，npm 只安装对应你这台电脑的那一个：

| 系统 | 包 |
|---|---|
| Linux x86_64 | `@miyu-agent/litemiyu-linux-x64` |
| Linux aarch64 | `@miyu-agent/litemiyu-linux-arm64` |
| macOS（Apple 芯片） | `@miyu-agent/litemiyu-darwin-arm64` |

安装的程序和发行包里的是同一个文件。

`litemiyu` 命令是一个很短的启动脚本。在 Node.js 22.15 或更新的版本上，它会把自己直接换成程序，运行时不会多留一个 Node.js 进程；在更早的版本上，它把程序作为子进程启动。

npm 12 起默认不运行安装脚本，所以安装时会看到一条 `install scripts blocked` 的提示。这时程序照常可以使用，但是没有联网工具 [`web`](tools.md#随程序安装的工具web)：程序要由安装脚本放到 `litemiyu` 这个包里，才能在自己旁边找到这件工具。想要 `web`、并且让 `litemiyu` 命令就是程序本身、启动时完全不经过 Node.js，可以在安装时允许它的安装脚本：

```bash
npm install -g --allow-scripts=litemiyu litemiyu
```

npm 按安装时用的包名判断允许哪个包的安装脚本。如果你用带前缀的名字安装，允许时也要写带前缀的名字：

```bash
npm install -g --allow-scripts=@miyu-agent/litemiyu @miyu-agent/litemiyu
```

- 升级：`npm install -g litemiyu@latest`。
- 卸载：`npm uninstall -g litemiyu`。
- 用带前缀的名字安装的，升级和卸载时也写带前缀的名字：`npm install -g @miyu-agent/litemiyu@latest`、`npm uninstall -g @miyu-agent/litemiyu`。

## 下载发行包（Linux、macOS）

1. 下载压缩包和校验文件

    `platform` 按照上面的表选择一个：

    ```bash
    version=<版本>
    platform=linux-x86_64   # 或者 linux-aarch64、linux-loongarch64、macos-aarch64
    base=https://github.com/miyu-agent/litemiyu/releases/download/v$version
    curl -LO "$base/litemiyu-$version-$platform.tar.gz"
    curl -LO "$base/SHA256SUMS"
    ```

2. 校验

    ```bash
    grep " litemiyu-$version-$platform.tar.gz\$" SHA256SUMS | sha256sum -c -        # Linux
    grep " litemiyu-$version-$platform.tar.gz\$" SHA256SUMS | shasum -a 256 -c -    # macOS
    ```

    如果输出 `litemiyu-<版本>-<平台>.tar.gz: OK`，说明下载的文件是完整的。

    > 可选：每个文件都带有 GitHub 的构建出处证明。如果装了 `gh`，可以运行 `gh attestation verify litemiyu-$version-$platform.tar.gz -R miyu-agent/litemiyu`，确认它是这个仓库的发版流程编出来的。

3. 解压，把程序放进 `PATH`

    ```bash
    tar -xzf "litemiyu-$version-$platform.tar.gz"
    mkdir -p ~/.local/bin
    install -m 755 "litemiyu-$version-$platform/litemiyu" ~/.local/bin/litemiyu
    ```

    如果 `~/.local/bin` 不在 `PATH` 里，把 `export PATH="$HOME/.local/bin:$PATH"` 加进 shell 的配置文件即可。

    这样只复制了程序文件，没有联网工具 [`web`](tools.md#随程序安装的工具web)。想要它的话，把解开的整个文件夹放在一个固定的地方，命令链接到其中的程序（安装脚本做的就是这几步）：

    ```bash
    mkdir -p ~/.local/lib
    mv "litemiyu-$version-$platform" ~/.local/lib/
    ln -sf "$HOME/.local/lib/litemiyu-$version-$platform/litemiyu" ~/.local/bin/litemiyu
    ```

    > macOS：用 `curl` 下载的文件可以直接运行。如果是用浏览器下载的，由于程序没有经过 Apple 公证，第一次运行会被系统拦下，运行 `xattr -d com.apple.quarantine ~/.local/bin/litemiyu` 去掉下载标记就可以了。

## Android（Termux）

在 Android 手机上，你可以在 [Termux](https://termux.dev)（Android 上的终端环境）里使用 LiteMiyu 的全屏界面、`litemiyu ask` 和 [shell 集成](shell.md)。Android 的发行包有两份，都是照 Android 的系统库（bionic）编译的：

| 手机的处理器 | 压缩包 |
|---|---|
| 64 位 ARM（绝大多数手机） | `litemiyu-<版本>-android-aarch64.tar.gz` |
| x86_64（模拟器、少数平板） | `litemiyu-<版本>-android-x86_64.tar.gz` |

Linux 的发行包不能在 Termux 里使用：它是全静态链接的，Android 的系统调用过滤会在它写文件时结束这个进程，它也解析不了网站的域名。32 位的 Termux（`uname -m` 是 `armv7l` 或者 `armv8l`）暂时没有发行包。

1. 在 Termux 里运行安装脚本

    ```bash
    curl -fsSL https://shorin.xyz/litemiyusetup | sh
    ```

    脚本认出这是 Android 以后，下载 Android 的发行包、核对校验和，把程序放在 `~/.local/lib/litemiyu`，命令是 `~/.local/bin/litemiyu`，并在 `~/.bashrc` 里把 `~/.local/bin` 加进 `PATH`。请用 Termux 的普通用户运行，不要加 `su` 或者 `sudo`。用 pacman 的 Termux 也是这样安装，不使用 AUR。

2. 打开一个新的 Termux 会话，运行 `litemiyu`

    更新、卸载和[安装脚本](#安装脚本linuxmacos)一节相同：再运行一次安装的命令就是更新，卸载用那一节里的 `uninstall`、`purge`。以前在 Termux 里用安装脚本装过 Linux 的发行包的，再运行一次安装的命令，脚本会换成 Android 的发行包。

几点说明：

- 界面语言跟着 `LANG` 走，Termux 默认是英文（`en_US.UTF-8`）。要用中文界面，在 `~/.bashrc` 里加一行 `export LANG=zh_CN.UTF-8`，或者在设置里把界面语言改成中文。
- 时间照手机设置的时区显示，不需要设置 `TZ`。
- AI 运行的命令用的是 Termux 的 shell 和命令，缺少的程序可以用 `pkg install <包名>` 安装。
- 要让 LiteMiyu 读写手机的共享存储（相册、下载等），先运行一次 `termux-setup-storage` 并在系统的提示里允许，之后共享存储在 `~/storage` 下面。
- 配置和数据的位置同 Linux，在 Termux 的家目录下，见[数据放在哪](data.md)。

也可以手动安装：按照[下载发行包](#下载发行包linuxmacos)一节操作，`platform` 写 `android-aarch64` 或者 `android-x86_64`，校验用 `sha256sum`。

## 从源码编译

编译需要 Rust 和一个 C 编译器。推荐用 `rustup` 安装 Rust，它会按照仓库里的 `rust-toolchain.toml` 自动装好指定的版本。

```bash
git clone https://github.com/miyu-agent/litemiyu
cd litemiyu
cargo build --release -p lm2
install -m 755 target/release/litemiyu ~/.local/bin/litemiyu
```

编好的程序在 `target/release/litemiyu`，最后一行把它放进 `~/.local/bin`。

> LiteMiyu 的源码以 POSIX 为底，除了 Linux 和 macOS 各有专门的写法，其余系统都使用通用的 POSIX 写法，所以 BSD 和其他 POSIX 兼容的系统按设计都可以编译运行。不过目前只在 Linux 和 macOS 上实际编译和运行过，在其他系统上遇到问题请到仓库提出。

两种平台有现成的研究记录，写了怎么编、测过什么：Intel 芯片的 Mac 见 [`experiments/macos-x86_64`](https://github.com/miyu-agent/litemiyu/tree/main/experiments/macos-x86_64)（照上面的命令直接编就能用），MIPS64 的龙芯（3A4000 及更早）见 [`experiments/mips64el`](https://github.com/miyu-agent/litemiyu/tree/main/experiments/mips64el)（要在 x86_64 的 Linux 上交叉编译，另有几处额外的处理）。

## 确认安装成功

```bash
litemiyu --version
```

输出 `litemiyu <版本>` 说明安装成功。这条命令不读配置，也不会创建任何文件。

## 升级

LiteMiyu 没有自动更新，也没有升级命令，升级就是换掉那一个程序文件：

- deb、rpm、Arch 的包：下载新版本的包，用安装时的命令再装一次，见上面各节。
- 安装脚本：再运行一次安装的那条命令。
- AUR：跟着系统更新，例如 `paru -Syu`。
- Homebrew：`brew upgrade litemiyu`。
- npm：`npm install -g litemiyu@latest`。
- 发行包：下载新版本，按照上面的第 3 步用 `install` 覆盖 `~/.local/bin/litemiyu`。
- 源码：`git pull` 之后重新运行 `cargo build --release -p lm2`，再覆盖一次。

配置和会话不需要任何处理（从 2026.11.3 及更早的版本升级时除外，见下一小节）。正在运行的窗口不受影响，关掉重开之后用的就是新版本。

如果以前手动把程序放进过 `~/.local/bin`，改用系统包以后请删掉 `~/.local/bin/litemiyu`，因为 `~/.local/bin` 在 `PATH` 里通常排在 `/usr/bin` 前面，不删的话运行的还是旧的那一份。

### 从 2026.11.3 及更早的版本升级

2026.12.0 重构了核心，会话的格式和以前不同，新版本不能直接打开 2026.11.3 及更早版本留下的会话。按上面的方法升级以后，请用迁移工具把旧会话转换一次：

1. 到 [v2026.12.0 的发行版页面](https://github.com/miyu-agent/litemiyu/releases/tag/v2026.12.0)下载对应系统的迁移工具（`litemiyu-migrate-2026.12.0-<系统>-<架构>.tar.gz`），解压。
2. 先看会转换哪些会话（不写任何文件）：

    ```bash
    ./litemiyu-migrate --dry-run
    ```

3. 转换全部旧会话：

    ```bash
    ./litemiyu-migrate
    ```

    只想转换其中几个会话时，在命令后面写上会话编号。

迁移工具把新的记录写在原来的会话目录里，旧文件一个字节都不改，所以装回旧版本以后照样能打开原来的会话。可以重复运行，已经转换过的会话会跳过。退出码 0 表示全部成功（或者没有需要转换的会话），1 表示有会话没有转换成功。配置文件不需要转换。

## 卸载

用[安装脚本](#安装脚本linuxmacos)安装的，请用那一节里的卸载命令。其他方式安装的，按下面两步做。

1. 删除程序

    ```bash
    sudo apt remove litemiyu      # 用 deb 安装的
    sudo dnf remove litemiyu      # 用 rpm 安装的（openSUSE 上是 sudo zypper remove litemiyu）
    sudo pacman -R litemiyu       # 用 Arch 的包安装的
    sudo pacman -R litemiyu-bin   # 用 AUR 安装的
    brew uninstall litemiyu       # 用 Homebrew 安装的
    npm uninstall -g litemiyu     # 用 npm 安装的
    rm ~/.local/bin/litemiyu      # 手动安装的
    ```

2. 可选：删除数据

    只删除程序的话，配置和会话都还在，以后重新安装可以接着用。卸载系统包也不会删除它们。想卸载干净，再删除这四个目录：

    ```bash
    rm -r ~/.config/litemiyu ~/.local/share/litemiyu ~/.cache/litemiyu ~/.local/state/litemiyu
    ```

    > 会话、记忆和密钥都在这几个目录里，删除之后无法恢复。每个目录具体放了什么，见[数据放在哪](data.md)。
