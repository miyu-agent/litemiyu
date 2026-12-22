#!/usr/bin/env python3
"""照一次发布写 GitHub Release 的说明，印在标准输出上。

用法：tools/release-notes.py <标签> "<开头的一两句话，中文>" "<同样意思的英文>" > target/release-notes.md
  例如 tools/release-notes.py v2026.12.0 "这一版加了某某功能，修了某某问题。" "This release adds X and fixes Y." > target/release-notes.md

格式是项目主人 2026-11-23 定的：说明不用写得复杂，要紧的是把「下载哪个」写清楚。先后是：从软件源安装的三条命令在最上面，
下面是下载的表（每一格直接是能点了就下载的链接），再一张小表写 Linux 和 macOS 量到的占用，最后是同样内容的英文（不折叠，项目主人定的）。

Linux 的数读 target/release-verify/<标签>/measured.txt（先跑 tools/release-measure.sh <标签>；2026-11-27 起量尺是
bench/redlines.py，内存是 RSS，启动时间不再每次量）。macOS 的数要在真的 Mac 上照新程序重量：2026-11-22、11-27 在一台
M1 MacBook Pro 上量的数不能拿来写新程序；2026-12-10 在一台借来的 Mac Studio（M4 Max）上照发版工作流编出的程序重量过一次，
下面的 MAC 是那一次的数。

工作区里有迁移工具（crates/lm2-migrate）的那一次，下载的表下面另有迁移工具的一张小表（三个平台各一个压缩包）。怎么迁移那一段
（旧会话要先运行一次 litemiyu-migrate）写在开头的那一两句话里，这个脚本不替你写。
"""
import os
import re
import sys

if len(sys.argv) != 4 or not re.fullmatch(r"v\d{4}\.\d+\.\d+(-rc\.\d+)?", sys.argv[1]):
    sys.exit("用法：tools/release-notes.py <标签> \"<开头的一两句话，中文>\" \"<同样意思的英文>\"")
version = sys.argv[1][1:]
intro = sys.argv[2].strip()
intro_en = sys.argv[3].strip()
root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
measured_file = os.path.join(root, "target", "release-verify", sys.argv[1], "measured.txt")
if not os.path.exists(measured_file):
    sys.exit(f"没有 {measured_file}：先跑 tools/release-measure.sh {sys.argv[1]}，要它退出码是 0")
measured = open(measured_file, encoding="utf-8").read().strip()
prerelease = "-rc." in version
# 2026-12-10 帮手一百七十九在一台借来的 Mac Studio（M4 Max，macOS 26.6）上量的：程序是发 v2026.12.0 以前发版工作流第二次演练
# （这个仓库的 run 48519876607）编出的 macOS 成品（排过函数）。量法同 2026-11-27 帮手四十八那一次
# （`bench/macos/macbench.py`，`ps` 的 RSS，160×45 的伪终端，闲 4 秒），每格 5 遍取中位数：程序文件照
# Linux 那一列的算法（kB ÷ 1024）；空闲是 `idle`；「连 HTTPS 发过消息以后」是 `talk`（本机的 HTTPS 假模型，证书照 SSL_CERT_FILE
# 信），读系统钥匙串的那一种是 `keychain`（不设 SSL_CERT_FILE，证书不受信任、握手失败以后的数；2026-12-07 起钥匙串在一个短命的
# 子进程里读，量的是对话进程），两个都写；启动是 `start` 的中位数，取整到毫秒。换了程序以后要在 Mac 上照同样的量法重量，再改下面的 MAC。
MAC = {"file": "4.3 MB", "idle": "3.1 MB",
       "talked": "5.0 MB（信 `SSL_CERT_FILE` 给的证书时；读系统钥匙串时约 4.8 MB）", "start": "7 ms"}
MAC_EN = dict(MAC, talked="5.0 MB (trusting the certificates in `SSL_CERT_FILE`; about 4.8 MB when reading the system keychain)")
migrate = os.path.isfile(os.path.join(root, "crates", "lm2-migrate", "Cargo.toml"))
pkgver = version.replace("-rc.", "rc")
base = f"https://github.com/miyu-agent/litemiyu/releases/download/v{version}"
def link(text, name):
    return f"[{text}]({base}/{name})"
files = {
    "deb_x": f"litemiyu_{version}-1_amd64.deb", "deb_a": f"litemiyu_{version}-1_arm64.deb",
    "rpm_x": f"litemiyu-{version}-1.x86_64.rpm", "rpm_a": f"litemiyu-{version}-1.aarch64.rpm",
    "pkg_x": f"litemiyu-{pkgver}-1-x86_64.pkg.tar.zst", "pkg_a": f"litemiyu-{pkgver}-1-aarch64.pkg.tar.zst",
    "deb_l": f"litemiyu_{version}-1_loong64.deb", "rpm_l": f"litemiyu-{version}-1.loongarch64.rpm",
    "pkg_l": f"litemiyu-{pkgver}-1-loong64.pkg.tar.zst", "tar_l": f"litemiyu-{version}-linux-loongarch64.tar.gz",
    "mig_l": f"litemiyu-migrate-{version}-linux-loongarch64.tar.gz",
    "tar_x": f"litemiyu-{version}-linux-x86_64.tar.gz", "tar_a": f"litemiyu-{version}-linux-aarch64.tar.gz",
    "mac": f"litemiyu-{version}-macos-aarch64.tar.gz",
    "and_x": f"litemiyu-{version}-android-x86_64.tar.gz", "and_a": f"litemiyu-{version}-android-aarch64.tar.gz",
    "mig_x": f"litemiyu-migrate-{version}-linux-x86_64.tar.gz",
    "mig_a": f"litemiyu-migrate-{version}-linux-aarch64.tar.gz",
    "mig_mac": f"litemiyu-migrate-{version}-macos-aarch64.tar.gz",
}
f = files
kind = "预发布版" if prerelease else "正式版"
migrate_zh = migrate_en = ""
if migrate:
    migrate_zh = f"""迁移工具 `litemiyu-migrate`（只在这一次发布上提供）：

| 系统 | x86_64 | aarch64 | loongarch64（龙芯） |
|---|---|---|---|
| Linux | {link("tar.gz", f["mig_x"])} | {link("tar.gz", f["mig_a"])} | {link("tar.gz", f["mig_l"])} |
| macOS（Apple 芯片） | — | {link("tar.gz", f["mig_mac"])} | — |

"""
    migrate_en = f"""The migration tool `litemiyu-migrate` (provided with this release only):

| System | x86_64 | aarch64 | loongarch64 |
|---|---|---|---|
| Linux | {link("tar.gz", f["mig_x"])} | {link("tar.gz", f["mig_a"])} | {link("tar.gz", f["mig_l"])} |
| macOS (Apple silicon) | — | {link("tar.gz", f["mig_mac"])} | — |

"""
zh = f"""LiteMiyu {version}（{kind}）。{intro}

LiteMiyu 是一个终端 Agent Harness：整个软件是一个静态程序，没有任何依赖。

## 从软件源安装

| 软件源 | 命令 |
|---|---|
| AUR（Arch Linux） | `paru -S litemiyu-bin` |
| Homebrew（macOS、Linux） | `brew install miyu-agent/tap/litemiyu` |
| npm | `npm install -g litemiyu` |

## 下载

也可以下载文件来安装，点表里的链接直接下载。

| 系统 | x86_64 | aarch64 | loongarch64（龙芯） | 下载以后 |
|---|---|---|---|---|
| Debian、Ubuntu | {link("deb", f["deb_x"])} | {link("deb", f["deb_a"])} | {link("deb", f["deb_l"])} | `sudo apt install ./下载的文件` |
| Fedora、RHEL、openSUSE | {link("rpm", f["rpm_x"])} | {link("rpm", f["rpm_a"])} | {link("rpm", f["rpm_l"])} | `sudo dnf install ./下载的文件` |
| Arch Linux | {link("pkg.tar.zst", f["pkg_x"])} | {link("pkg.tar.zst", f["pkg_a"])} | {link("pkg.tar.zst", f["pkg_l"])} | `sudo pacman -U 下载的文件` |
| 其他 Linux | {link("tar.gz", f["tar_x"])} | {link("tar.gz", f["tar_a"])} | {link("tar.gz", f["tar_l"])} | 解压，把里面的 `litemiyu` 放进 `PATH` |
| macOS（Apple 芯片） | — | {link("tar.gz", f["mac"])} | — | 解压，把里面的 `litemiyu` 放进 `PATH` |
| Android（Termux） | {link("tar.gz", f["and_x"])} | {link("tar.gz", f["and_a"])} | — | 在 Termux 里运行安装脚本，或者解压，把里面的 `litemiyu` 放进 `PATH` |

{migrate_zh}装好以后运行 `litemiyu`，第一次会进入引导。接下来请看[快速上手](https://github.com/miyu-agent/litemiyu/blob/main/docs/zh/guide/quickstart.md)；每种装法的完整步骤、升级和卸载在[安装文档](https://github.com/miyu-agent/litemiyu/blob/main/docs/zh/guide/install.md)里。

macOS 的程序没有 Apple 的签名和公证：用浏览器下载压缩包的，解压后先运行 `xattr -d com.apple.quarantine litemiyu`。用 Homebrew、npm 安装的不需要这一步。
"""
linux = dict(line.split("=", 1) for line in measured.splitlines() if "=" in line)
# 启动时间不再每次量（tools/release-measure.sh 不写它）：没有的写「—」，不编数。
linux.setdefault("start", "—")
mac = MAC
if linux:
    zh += f"""
## 占用

| | Linux x86_64 | macOS（M4 Max） |
|---|---:|---:|
| 程序文件 | {linux["file"]} | {mac["file"]} |
| 空闲时的内存 | {linux["idle"]} | {mac["idle"]} |
| 连 HTTPS 发过消息以后的内存 | {linux["talked"]} | {mac["talked"]} |
| 启动到可以打字 | {linux["start"]} | {mac["start"]} |

Linux 量的是这次发布的程序（RSS）；macOS 量的是 2026-12-10 的程序（RSS，一台 M4 Max 的 Mac Studio）。
"""
zh += f"""
## 核对下载的文件

下载 {link("SHA256SUMS", "SHA256SUMS")}，和下载的文件放在一起，运行 `sha256sum -c --ignore-missing SHA256SUMS`（macOS：`shasum -a 256 -c --ignore-missing SHA256SUMS`）。构建出处：`gh attestation verify <文件> -R miyu-agent/litemiyu`。
"""
en_table = ""
if linux:
    en_table = f"""## Footprint

| | Linux x86_64 | macOS (M4 Max) |
|---|---:|---:|
| Program file | {linux["file"]} | {MAC_EN["file"]} |
| Memory when idle | {linux["idle"]} | {MAC_EN["idle"]} |
| Memory after a message over HTTPS | {linux["talked"]} | {MAC_EN["talked"]} |
| Start to ready for typing | {linux["start"]} | {MAC_EN["start"]} |

Linux figures are for the program in this release (RSS); the macOS figures are for the program as of 2026-12-10 (RSS, a Mac Studio with M4 Max).

"""
en = f"""
---

LiteMiyu {version}{" (pre-release)" if prerelease else ""}. {intro_en}

LiteMiyu is a terminal agent harness: the whole thing is one static program with no dependencies.

## Install from a package source

| Source | Command |
|---|---|
| AUR (Arch Linux) | `paru -S litemiyu-bin` |
| Homebrew (macOS, Linux) | `brew install miyu-agent/tap/litemiyu` |
| npm | `npm install -g litemiyu` |

## Download

Or download a file and install it; the links in the table download directly.

| System | x86_64 | aarch64 | loongarch64 | Then |
|---|---|---|---|---|
| Debian, Ubuntu | {link("deb", f["deb_x"])} | {link("deb", f["deb_a"])} | {link("deb", f["deb_l"])} | `sudo apt install ./the-file` |
| Fedora, RHEL, openSUSE | {link("rpm", f["rpm_x"])} | {link("rpm", f["rpm_a"])} | {link("rpm", f["rpm_l"])} | `sudo dnf install ./the-file` |
| Arch Linux | {link("pkg.tar.zst", f["pkg_x"])} | {link("pkg.tar.zst", f["pkg_a"])} | {link("pkg.tar.zst", f["pkg_l"])} | `sudo pacman -U the-file` |
| Other Linux | {link("tar.gz", f["tar_x"])} | {link("tar.gz", f["tar_a"])} | {link("tar.gz", f["tar_l"])} | Unpack and put `litemiyu` on your `PATH` |
| macOS (Apple silicon) | — | {link("tar.gz", f["mac"])} | — | Unpack and put `litemiyu` on your `PATH` |
| Android (Termux) | {link("tar.gz", f["and_x"])} | {link("tar.gz", f["and_a"])} | — | Run the install script in Termux, or unpack and put `litemiyu` on your `PATH` |

{migrate_en}Run `litemiyu`; the first start walks you through setup. See the [Quick start](https://github.com/miyu-agent/litemiyu/blob/main/docs/en/guide/quickstart.md) and [Install](https://github.com/miyu-agent/litemiyu/blob/main/docs/en/guide/install.md).

The macOS program is not signed or notarized by Apple: if you downloaded the archive with a browser, run `xattr -d com.apple.quarantine litemiyu` after unpacking. Homebrew and npm installs do not need this.

{en_table}## Verify your download

Download {link("SHA256SUMS", "SHA256SUMS")} next to your file and run `sha256sum -c --ignore-missing SHA256SUMS`.
"""
sys.stdout.write(zh + en)
