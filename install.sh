#!/bin/sh
# mi 的安装脚本：安装、更新、卸载、卸载并删除配置和数据，以及把旧版的数据迁移到新的位置。
#
#   curl -fsSL <这个脚本的地址> | sh                    安装；已经安装过时更新到最新版
#   curl -fsSL <这个脚本的地址> | sh -s -- uninstall    卸载（remove 是同义词），保留配置和数据
#   curl -fsSL <这个脚本的地址> | sh -s -- purge        卸载，并删除配置和数据
#   curl -fsSL <这个脚本的地址> | sh -s -- migrate      把旧版（2026.12.3 及更早）的数据迁移到 ~/.mi-agent；加 back 退回
#
# 选项：--version <版本> 安装指定的版本（只在下载发行包安装时可用）；--yes 不询问，直接执行；
#       --no-modify-path 不修改 shell 的配置文件。
#
# 普通用户运行时，按这台机器的情况选择安装方式：
#   Arch 系（有 pacman、makepkg、fakeroot）：下载 AUR 上 mi-agent-bin 的 PKGBUILD，用 makepkg 打包，再用 sudo pacman -U 装成系统包
#             （没有 sudo 的用 su，和 makepkg -si 一样）。
#   装了 Homebrew 的 macOS：brew install miyu-agent/tap/mi-agent。
#   这两种只有最新版：带 --version 的一律走下面的「其他情况」。
#   Android（Termux 里，uname -o 是 Android）：下载 Android 的发行包（照 bionic 编的），装法同下面的「其他情况」。即使装了
#             pacman 版的 Termux，也不走 AUR。Linux 的发行包是 musl 全静态的，在 Android 的系统调用过滤里一写文件就会被杀掉。
#   已经用别的方式装过的（npm、pnpm、yarn、bun、deb、rpm、pacman、AUR、Homebrew，或者 root 装在 /usr/local 的）：用原来的那一种方式更新
#             PATH 上第一个 litemiyu（新版也有这个命令，是指到 mi 的链接），不另装第二份（identify、update_with）。认不出来的不动，只说明怎样处理。
#   其他情况：程序放在 ~/.local/lib/mi-agent，命令是 ~/.local/bin/mi（一个链接）。只有 PATH 里没有
#             ~/.local/bin 时，脚本才在 shell 的配置文件里加一段；卸载时不删除这一段，因为别的程序也会用这个目录。
# 用 root 运行时（live 环境这类只有 root 的地方，或者 sudo sh install.sh），一律下载发行包，程序放在 /usr/local/lib/mi-agent，
#   命令是 /usr/local/bin/mi，这台机器上的所有用户都能用。makepkg、Homebrew 都不许用 root 运行，所以不走那两种方式。
#   脚本不修改任何 shell 的配置文件，也不在任何家目录里写文件：用 sudo 运行时 HOME 可能还是原来那个用户的，写进去的文件
#   会变成 root 的。所以用 sudo 卸载时只删除 /usr/local 里的程序，各个用户的配置、数据和 shell 集成留给那个用户自己删；
#   直接以 root 登录的（没有 SUDO_USER），卸载、purge 照常处理 root 自己的配置、数据和 shell 集成。
# 装完以后把装好的每个程序真的运行一次，运行不了的算安装失败。
# 三个程序：mi、配置程序 mi-config 和管理 MCP 服务的 mi-mcp，放在同一个目录里，都建立命令，另有一个指到 mi 的链接 litemiyu。
# 2026.12.3 及更早的叫 LiteMiyu：发行包、包、命令都是 litemiyu，只有一个程序。照版本选名字（names）。更新时换掉以前的包：
#   先下载、核对好新的，再看命令 mi 是不是别的程序的（taken），再动旧的。用包管理器装的，mi 被占着的不更新；这个脚本装的照样更新，
#   不建立 mi，用 litemiyu 启动。以前的命令一直留着。
# 发行包里程序旁边的别的东西（tools/，里面是随程序装的联网工具 web）：程序照自己的真实位置认它，脚本不往任何家目录里装，也不改它；更新时跟着新的版本
#   目录一起换，卸载时跟着程序一起删。AUR、Homebrew 的包自己放好（PKGBUILD、配方）。
# 环境变量 MI_AGENT_BIN_DIR、MI_AGENT_LIB_DIR（旧名 LITEMIYU_BIN_DIR、LITEMIYU_LIB_DIR 照样认）可以更换这两个位置（普通用户是 ~/.local 下的，root 是 /usr/local 下的）；
# 卸载时要设成和安装时一样。
#
# 卸载时，脚本会先让 mi 移除它加在 shell 启动文件里的 shell 集成，并让留在各终端后面的后台进程退出。
#
# 输出：开头一块写明系统、方式、版本，每一步一行（做完打勾，失败打叉），结尾一句结论。别的程序（curl、tar、makepkg、
# pacman、brew）的输出写进一个记录文件：成功了删掉；失败了印出最后 15 行和记录文件的路径。标准输出是终端时用颜色，
# 并把正在做的那一步改写成做完的样子；不是终端、设了 NO_COLOR、TERM=dumb 时不印任何控制字符。
#
# 提示里凡是要人「再运行一次」「加某个选项」「自己做某件事」的，都直接印出能整行复制的完整命令（单独一行、缩进四格），
# 不要求读的人知道怎么给脚本传参数：从管道跑的印 curl … | sh -s -- <参数>，从文件跑的印 sh <文件> <参数>（again）。
#
# 改了这个脚本以后，请运行 tools/install-test.sh（不联网）。
# 注意：变量后面紧跟中文字符时要写成 ${名字}。macOS 自带的 sh（bash 3.2）会把后面的字节当成变量名的一部分。

set -eu

REPO="miyu-agent/mi"
# 短链，302 跳到公开仓库 main 上的这个文件（https://raw.githubusercontent.com/miyu-agent/mi/main/install.sh）。
# 短链必须是 HTTP 301 或 302 的跳转：curl -L 不认网页里的 meta refresh。
SCRIPT_URL="https://shorin.xyz/misetup"
AUR_PKG="mi-agent-bin"
BREW_FORMULA="miyu-agent/tap/mi-agent"
# 环境变量的旧名字照样认；两个都设了的用新的。HOME_VAR 是人设的那一个，提示里照它说。
HOME_VAR=MI_AGENT_HOME; [ -n "${MI_AGENT_HOME:-}" ] || [ -z "${LITEMIYU_HOME:-}" ] || HOME_VAR=LITEMIYU_HOME
MI_AGENT_HOME="${MI_AGENT_HOME:-${LITEMIYU_HOME:-}}"
MI_AGENT_BIN_DIR="${MI_AGENT_BIN_DIR:-${LITEMIYU_BIN_DIR:-}}"
MI_AGENT_LIB_DIR="${MI_AGENT_LIB_DIR:-${LITEMIYU_LIB_DIR:-}}"
# AS_ROOT：用 root 运行（装到 /usr/local）。SUDOED：用 sudo 从普通用户提权来的（HOME 可能还是那个用户的，不碰家目录）。
# HOME 是别的用户的而没有 SUDO_USER 的（su -p）也算。不能只看属主：容器常把外面的目录挂成 /root，那是 root 自己的家。
AS_ROOT=0; SUDOED=0; HOME_UID=0; ROOT_HOME=/root
uid_of() { ls -ldn "$1/." 2>/dev/null | awk '{ print $3 }'; }
owner_of() { ls -ld "$1/." 2>/dev/null | awk '{ print $3 }'; }
u=$(awk -F: '$1 == "root" { print $6; exit }' /etc/passwd 2>/dev/null || true); ROOT_HOME="${u:-$ROOT_HOME}"
if [ "$(id -u)" = 0 ]; then
  AS_ROOT=1
  if [ -n "${SUDO_USER:-}" ] && [ "$SUDO_USER" != root ]; then SUDOED=1
  else
    u=$(uid_of "${HOME:-/}"); HOME_UID="${u:-0}"
    if [ "$HOME_UID" != 0 ] && [ "$(cd -P "$HOME" && pwd -P)" != "$(cd -P "$ROOT_HOME" 2>/dev/null && pwd -P)" ]; then
      SUDOED=1; HOME_UID=0; SUDO_USER=$(owner_of "$HOME")
    fi
  fi
  # 装好的程序要让别的用户也能读、能运行：不跟着 root 的 umask（有的 live 环境是 077）。
  umask 022
fi
: "${HOME:=}"   # 没有设的先当成空的，到要做事的时候再说
ROOT_BIN_DIR=/usr/local/bin
ROOT_LIB_DIR=/usr/local/lib/mi-agent
# WAS_LIB：2026.12.3 及以前装在这里。换好命令再删掉它。
if [ "$AS_ROOT" = 1 ]; then
  BIN_DIR="${MI_AGENT_BIN_DIR:-$ROOT_BIN_DIR}"
  LIB_DIR="${MI_AGENT_LIB_DIR:-$ROOT_LIB_DIR}"; WAS_LIB=/usr/local/lib/litemiyu
else
  BIN_DIR="${MI_AGENT_BIN_DIR:-$HOME/.local/bin}"
  LIB_DIR="${MI_AGENT_LIB_DIR:-$HOME/.local/lib/mi-agent}"; WAS_LIB="$HOME/.local/lib/litemiyu"
fi
[ -z "$MI_AGENT_LIB_DIR" ] || WAS_LIB=""
while [ "$BIN_DIR" != "${BIN_DIR%/}" ]; do BIN_DIR="${BIN_DIR%/}"; done
while [ "$LIB_DIR" != "${LIB_DIR%/}" ]; do LIB_DIR="${LIB_DIR%/}"; done
# placed <程序目录>：里面的 current 是这个脚本放的。没有收据而有它，是断在写收据以前的，也算装过；不是它放的不能换、不能删。
# 没有 current，只有 releases/ 里的，断得更早，也算。
placed() {
  [ -n "$1" ] || return 1
  case "$(readlink "$1/current" 2>/dev/null)" in releases/litemiyu-* | releases/mi-agent-*) return 0 ;; esac
  if [ -e "$1/current" ] || [ -L "$1/current" ]; then return 1; fi
  for r in "$1"/releases/litemiyu-* "$1"/releases/mi-agent-*; do [ ! -d "$r" ] || return 0; done
  return 1
}
# HAVE_LIB：装着的那一份在哪里。
HAVE_LIB="$LIB_DIR"
if [ ! -f "$LIB_DIR/receipt" ] && [ -n "$WAS_LIB" ] && { [ -f "$WAS_LIB/receipt" ] || { placed "$WAS_LIB" && ! placed "$LIB_DIR"; }; }; then HAVE_LIB="$WAS_LIB"; fi
RECEIPT="$HAVE_LIB/receipt"
# 包管理器换程序以前记下的一份，断在中途时照它接着做。root 不在家目录里写文件。
if [ "$AS_ROOT" = 1 ]; then RESUME="$LIB_DIR.updating"; WAS_RESUME="${WAS_LIB:-$LIB_DIR}.updating"
else RESUME="$HOME/.mi-agent.updating"; WAS_RESUME="$HOME/.litemiyu.updating"; fi
NOW_RESUME=$RESUME
MARK_BEGIN="# >>> added by the mi-agent installer: put ~/.local/bin on PATH >>>"
MARK_END="# <<< added by the mi-agent installer <<<"
WAS_MARK_BEGIN="# >>> added by the litemiyu installer: put ~/.local/bin on PATH >>>"
WAS_MARK_END="# <<< added by the litemiyu installer <<<"
RELEASES="https://github.com/$REPO/releases"
# 用法和提示里举例用的版本号，只是一个例子（提示里写明「换成你要的版本号」），不用跟着发版改。
EXAMPLE_VERSION="2026.12.3"
# 叫 LiteMiyu、把数据放在四个 XDG 目录里的最后一版。
LAST_OLD="2026.12.3"

# 这一次是怎么跑的：从文件跑的（sh ./install.sh）$0 是那个文件，文件里有上面 SCRIPT_URL 那一行；从管道读进来的
# （curl … | sh）$0 是 sh 自己的名字或者路径，读不到文件，或者读到的是 sh 程序本身，里面没有那一行。
# SELF 是从文件跑时那个文件的绝对路径，从管道跑的是空的。
SELF=""
if [ -f "$0" ] && grep -qF "SCRIPT_URL=\"$SCRIPT_URL\"" "$0" 2>/dev/null; then
  case "$0" in
    /*) SELF="$0" ;;
    */*) SELF="$(CDPATH='' cd -- "${0%/*}" && pwd)/${0##*/}" ;;
    *) SELF="$(pwd)/$0" ;;
  esac
fi

case "${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}" in
  zh*) ZH=1 ;;
  *) ZH=0 ;;
esac

# 符号：字符集不是 UTF-8 的换成 ASCII。
case "${LC_ALL:-${LC_CTYPE:-${LANG:-}}}" in
  *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) OK='✓'; NO='✗'; ELL='…'; TO='→' ;;
  *) OK='[ok]'; NO='[failed]'; ELL='...'; TO='->' ;;
esac
# 终端上改写正在做的那一步（回车加清行），颜色另外看 NO_COLOR。不是终端的一个控制字符都不印。
ESC=$(printf '\033')
REWRITE=0
if [ -t 1 ] && [ "${TERM:-dumb}" != dumb ]; then REWRITE=1; fi
BOLD=""; GREEN=""; RED=""; YELLOW=""; DIM=""; RESET=""
if [ "$REWRITE" = 1 ] && [ -z "${NO_COLOR:-}" ]; then
  BOLD="${ESC}[1m"; GREEN="${ESC}[32m"; RED="${ESC}[31m"; YELLOW="${ESC}[33m"; DIM="${ESC}[2m"; RESET="${ESC}[0m"
fi

# msg 中文 英文：照界面语言选一句印出来。t 中文 英文：同样选，不换行（放在 $(...) 里用）。
msg() { if [ "$ZH" = 1 ]; then printf '%s\n' "$1"; else printf '%s\n' "$2"; fi; }
t() { if [ "$ZH" = 1 ]; then printf '%s' "$1"; else printf '%s' "$2"; fi; }

# shq <字>：印成 shell 里的一个词：只有安全字符的原样印，别的加单引号（里面的单引号写成 '\''）。
shq() {
  case "$1" in
    '' | *[!A-Za-z0-9_./:=@%+,-]*) printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")" ;;
    *) printf '%s' "$1" ;;
  esac
}
# show_path <路径>：印成能整行复制的路径。家目录下、剩下的部分只有安全字符的写成 ~/…，别的照 shq。
show_path() {
  case "$1" in
    "$HOME"/?*)
      rest="${1#"$HOME"/}"
      # shellcheck disable=SC2088 # 印出来给人复制的就是 ~
      case "$rest" in
        *[!A-Za-z0-9_./:=@%+,-]*) shq "$1" ;;
        *) printf '~/%s' "$rest" ;;
      esac ;;
    *) shq "$1" ;;
  esac
}

# again <参数>：「现在就照着再跑一次」的完整的一行（参数是已经拼好的一串，可以是空的），照这一次的跑法：
# 从文件跑的：sh <那个文件> <参数>；从管道跑的：curl -fsSL <短链> | sh -s -- <参数>，没有 curl、有 wget 的写 wget -qO-。
# later <参数>：装完、卸完以后留给以后用的那几行（结尾的更新、卸载等），一律写短链的那一种：那个文件以后可能已经不在了。
# 设了 MI_AGENT_BIN_DIR、MI_AGENT_LIB_DIR 的一起写上：卸载、更新时这两个要和安装时一样。用 sudo 运行的，sh 前面写 sudo。
SH_WORD="sh"   # 换一种 sh 才能做的，改成 bash
again() { run_cmd "$SELF" "$1"; }
later() { run_cmd "" "$1" "${2:-$SUDOED}"; } # later <参数> [前面写 sudo：0|1，默认照这一次]
# js_env：pnpm、yarn、bun 装的那一份，用 sudo 时要写明的变量。sudo 会换掉环境，少了它们就找不到那个全局目录，当成没有装过，又装一份。
js_env() {
  # shellcheck disable=SC2016 # $PATH 照原样印，由运行它的 shell 展开
  case "${KIND:-}" in
    pnpm) printf '"PATH=$PATH" PNPM_HOME=%s ' "$(shq "$NPM_AT")" ;;
    bun) printf '"PATH=$PATH" BUN_INSTALL=%s ' "$(shq "$NPM_AT")" ;;
    yarn) printf '"PATH=$PATH" ' ;;
  esac
}
run_cmd() { # run_cmd <脚本文件，空的写短链> <参数> [前面写 sudo：0|1]
  pre=""
  if [ "${3:-$SUDOED}" = 1 ]; then pre=$(js_env); pre="sudo ${pre:+env $pre}"; fi
  if [ -n "$MI_AGENT_BIN_DIR" ]; then pre="${pre}MI_AGENT_BIN_DIR=$(shq "$MI_AGENT_BIN_DIR") "; fi
  if [ -n "$MI_AGENT_LIB_DIR" ]; then pre="${pre}MI_AGENT_LIB_DIR=$(shq "$MI_AGENT_LIB_DIR") "; fi
  if [ -n "$1" ]; then
    if [ -n "$2" ]; then printf '%s %s %s' "$pre$SH_WORD" "$(show_path "$1")" "$2"; else printf '%s %s' "$pre$SH_WORD" "$(show_path "$1")"; fi
    return 0
  fi
  if command -v curl >/dev/null 2>&1 || ! command -v wget >/dev/null 2>&1; then get="curl -fsSL $SCRIPT_URL"
  else get="wget -qO- $SCRIPT_URL"; fi
  if [ -n "$2" ]; then printf '%s | %s -s -- %s' "$get" "$pre$SH_WORD" "$2"; else printf '%s | %s' "$get" "$pre$SH_WORD"; fi
}
# args <动作或空> <版本或空> <加 --yes: 0|1>：拼出给 again 的参数。这一次加了 --no-modify-path 的照样带上。
args() {
  a="$1"
  if [ -n "$2" ]; then a="${a:+$a }--version $(shq "$2")"; fi
  if [ "$3" = 1 ]; then a="${a:+$a }--yes"; fi
  if [ "$MODIFY_PATH" = 0 ]; then a="${a:+$a }--no-modify-path"; fi
  printf '%s' "$a"
}
# same_args：和这一次一样的参数（再运行同一件事）。
same_args() { args "$ACT_WORD" "$WANT" "$YES"; }
# hint_cmd <中文> <英文> <命令>：一句说明，下一行是缩进四格的命令。
hint_cmd() { msg "  $1" "  $2"; printf '    %s\n' "$3"; }

usage() {
  msg "用法：install.sh [install|update|uninstall|remove|purge|migrate [back]] [--version <版本>] [--yes] [--no-modify-path]" \
      "usage: install.sh [install|update|uninstall|remove|purge|migrate [back]] [--version <version>] [--yes] [--no-modify-path]"
  printf '\n'
  msg "常用的几条命令：" "Common commands:"
  hint_cmd "安装；已经安装过时，更新到最新版：" "Install, or update to the latest version:" "$(again "")"
  hint_cmd "安装指定的版本（把 ${EXAMPLE_VERSION} 换成你要的版本号）：" \
           "Install a given version (replace $EXAMPLE_VERSION with the version you want):" "$(again "--version $EXAMPLE_VERSION")"
  hint_cmd "卸载，保留配置和数据：" "Uninstall, keeping the configuration and data:" "$(again uninstall)"
  hint_cmd "卸载，并删除配置和数据：" "Uninstall and delete the configuration and data:" "$(again purge)"
  hint_cmd "把旧版（${LAST_OLD} 及更早）的数据迁移到 ~/.mi-agent：" "Migrate the data of the old version ($LAST_OLD and earlier) to ~/.mi-agent:" "$(again migrate)"
  hint_cmd "把数据移回旧版的位置：" "Move the data back to where the old version keeps it:" "$(again "migrate back")"
  printf '\n'
  msg "选项：" "Options:"
  msg "  --version <版本>    安装指定的版本。用 AUR、Homebrew 安装过的需要先卸载。" \
      "  --version <ver>     install that version (uninstall AUR/Homebrew first)."
  msg "                      版本号在发行版页面上：" "                      The versions are listed at"
  printf '                      %s\n' "$RELEASES"
  msg "  --yes               不询问，直接执行" "  --yes               do not ask, go ahead"
  msg "  --no-modify-path    不修改 shell 的配置文件" "  --no-modify-path    do not edit the shell's configuration files"
}

ACTION=install
ACT_WORD=""     # 再运行时写的动作：安装不写，卸载写 uninstall，别的照原样
BACK=0          # migrate back
WANT=""
YES=0
MODIFY_PATH=1
while [ $# -gt 0 ]; do
  case "$1" in
    install|update) ACTION=install; ACT_WORD="" ;;
    uninstall|remove) ACTION=uninstall; ACT_WORD=uninstall ;;
    purge) ACTION=purge; ACT_WORD=purge ;;
    migrate) ACTION=migrate; ACT_WORD=migrate ;;
    back)
      if [ "$ACTION" != migrate ]; then { msg "错误：back 只能写在 migrate 后面" "error: back must follow migrate"; printf '\n'; usage; } >&2; exit 2; fi
      BACK=1; ACT_WORD="migrate back" ;;
    --version)
      if [ $# -lt 2 ]; then
        {
          msg "错误：--version 后面要跟版本号，例如：" "error: --version needs a version number, for example:"
          printf '    %s\n' "$(again "--version $EXAMPLE_VERSION")"
          msg "  请把 ${EXAMPLE_VERSION} 换成你要的版本号。版本号在发行版页面上：" \
              "  Replace $EXAMPLE_VERSION with the version you want. The versions are listed at:"
          printf '    %s\n' "$RELEASES"
        } >&2
        exit 1
      fi
      WANT="${2#v}"; shift ;;
    --version=*) WANT="${1#--version=}"; WANT="${WANT#v}" ;;
    -y|--yes) YES=1 ;;
    --no-modify-path) MODIFY_PATH=0 ;;
    -h|--help) usage; exit 0 ;;
    *) { msg "错误：不认识的参数 $(shq "$1")" "error: unknown argument $(shq "$1")"; printf '\n'; usage; } >&2; exit 2 ;;
  esac
  shift
done

# ---- 输出 ----

# 结尾的第一行用的说法：什么都没做就停下的（NOT_*），做到一半失败的（FAILED_*），失败时什么都没改的（UNCHANGED_*）。
words() {
  case "$ACTION" in
    install)
      NOT_ZH="没有安装"; NOT_EN="Not installed"
      FAILED_ZH="安装没有完成"; FAILED_EN="Installation did not finish"
      UNCHANGED_ZH="没有改动你的系统。"; UNCHANGED_EN="Nothing on your system was changed." ;;
    migrate)
      NOT_ZH="没有迁移"; NOT_EN="Not migrated"
      FAILED_ZH="迁移没有完成"; FAILED_EN="The migration did not finish"
      UNCHANGED_ZH="原来的数据没有改动。"; UNCHANGED_EN="Your data was not changed." ;;
    *)
      NOT_ZH="没有卸载"; NOT_EN="Not uninstalled"
      FAILED_ZH="卸载没有完成"; FAILED_EN="Uninstalling did not finish"
      UNCHANGED_ZH="没有删除任何东西。"; UNCHANGED_EN="Nothing was deleted." ;;
  esac
}
words

LOG=""          # 别的程序的输出记在这里
KEEP_LOG=0      # 失败时留着记录文件
auto=0          # 1 = 更新完接着迁移
tmp=""          # 下载用的临时目录
ENDED=0         # 已经印了结尾
CHANGED=0       # 已经动了系统（失败时不再说「没有改动」）
STEP=""         # 正在做的那一步
FAIL_HINT=""    # 失败的结尾再加的一行

# tilde <路径>：印的时候把家目录写成 ~。
tilde() {
  case "$1" in
    "$HOME" | "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;;
    *) printf '%s' "$1" ;;
  esac
}

# step <文本>：开始一步。终端上先印「… 文本」，做完由 ok 改写成打勾的一行；不是终端的做完才印。
step() {
  STEP="$1"
  if [ "$REWRITE" = 1 ]; then printf '  %s %s' "$ELL" "$STEP"; fi
}
# step_quiet <文本>：开始一步，但先不印（这一步里 sudo、su 可能会在终端上问密码）。
step_quiet() { STEP="$1"; QUIET_STEP=1; }
QUIET_STEP=0
clear_line() {
  if [ "$REWRITE" = 1 ] && [ "$QUIET_STEP" = 0 ] && [ -n "$STEP" ]; then printf '\r%s[K' "$ESC"; fi
}
# ok [文本]：这一步做完了；给了文本的印这个文本（例如带上结果）。
ok() {
  if [ $# -gt 0 ]; then new_text="$1"; else new_text="$STEP"; fi
  clear_line
  printf '  %s%s%s %s\n' "$GREEN" "$OK" "$RESET" "$new_text"
  STEP=""; QUIET_STEP=0
}
# step_clear：这一步做完了，不留一行（查版本号那一步，结果印在开头那一块里）。
step_clear() { clear_line; STEP=""; QUIET_STEP=0; }
# step_failed：正在做的那一步失败了，印成打叉的一行。
step_failed() {
  if [ -n "$STEP" ]; then
    clear_line
    printf '  %s%s%s %s\n' "$RED" "$NO" "$RESET" "$STEP"
    STEP=""; QUIET_STEP=0
  fi
}

# conclude ok|fail|note <中文> <英文>：结尾的第一行，前面空一行。
conclude() {
  ENDED=1
  case "$1" in
    ok) c="$GREEN"; s="$OK" ;;
    fail) c="$RED"; s="$NO" ;;
    *) c="$YELLOW"; s="!" ;;
  esac
  printf '\n%s%s%s %s%s%s\n' "$c" "$s" "$RESET" "$BOLD" "$(t "$2" "$3")" "$RESET"
}

# tmp_full：临时目录里一个字节也写不下了。
tmp_full() {
  if probe=$(LC_ALL=C mktemp "${tmp:-${TMPDIR:-/tmp}}/mi-agent-full.XXXXXX" 2>&1); then
    if printf '%04096d' 0 2>/dev/null >"$probe"; then rm -f "$probe"; return 1; fi
    rm -f "$probe"; return 0
  fi
  case "$probe" in *"No space"*) ;; *) return 1 ;; esac
}
# show_log：失败的结尾里印记录文件的最后 15 行和它的路径（这时不删）。
show_log() {
  if tmp_full; then
    msg "  临时目录 ${TMPDIR:-/tmp} 没有空间，请清理它，或者用 TMPDIR 指定另一个目录。" "  The temporary directory ${TMPDIR:-/tmp} is full. Clear it, or set TMPDIR to another."
    NEXT_ZH="然后再运行一次："; NEXT_EN="Then run this again:"
    if [ "$CHANGED" = 0 ]; then FAIL_HINT=""; fi   # 不是下载地址、网络的原因
  fi
  if [ -n "$LOG" ] && [ -s "$LOG" ]; then
    KEEP_LOG=1
    printf '\n'
    msg "  最后的输出：" "  Last output:"
    tail -n 15 "$LOG" | tr -d '\r' | sed "s/${ESC}\[[0-9;?]*[A-Za-z]//g; s/^/    ${DIM}/; s/\$/${RESET}/"
    msg "  完整的输出  $LOG" "  Full output  $LOG"
  fi
}

# die <中文原因> <英文原因>：做到一半失败了。印出打叉的那一步和结尾，退出 1。
die() {
  {
    step_failed
    conclude fail "${FAILED_ZH}：$1" "$FAILED_EN: $2"
    show_log
    if [ "$CHANGED" = 0 ]; then msg "  $UNCHANGED_ZH" "  $UNCHANGED_EN"; fi
    if [ -n "$FAIL_HINT" ]; then printf '%s\n' "$FAIL_HINT"; else next_step; fi
  } >&2
  exit 1
}
# next_step：失败的结尾最后一句「接下来可以怎么办」和再运行的命令。NEXT_ZH、NEXT_EN 是出错的地方给的那一句，没给的用通用的。
NEXT_ZH=""; NEXT_EN=""
next_step() {
  nz="$NEXT_ZH"; ne="$NEXT_EN"
  if [ -n "$nz" ]; then :
  elif [ "$KEEP_LOG" = 1 ]; then nz="出错的原因在上面最后的输出里，解决以后再运行一次："; ne="The cause is in the last output above. Once it is fixed, run this again:"
  else nz="解决以后再运行一次："; ne="Once that is fixed, run this again:"; fi
  hint_cmd "$nz" "$ne" "$(again "$(same_args)")"
}
# net_next <地址>：连不上、下载不了时的那一句。
net_next() {
  NEXT_ZH="请确认这台机器能打开 ${1}，然后再运行一次："; NEXT_EN="Check that this machine can reach $1, then run this again:"
}

# refuse <中文原因> <英文原因>：什么都没做就停下（没有安装，因为……），退出 1。要再加几行的，调用的地方先 refuse_line。
refuse_line() { step_failed; conclude fail "${NOT_ZH}：$1" "$NOT_EN: $2"; }
# 更新完接着迁移时停下的，再说以后怎样迁移（auto_next）。
refuse() { { refuse_line "$1" "$2"; auto_next; } >&2; exit 1; }
auto_next() { [ "${auto:-0}" = 0 ] || hint_cmd "处理以后，请运行以下命令迁移：" "After that, run this to migrate the data:" "$(again "$(same_args)")"; }

# set_traps：被打断时怎样做。换包的那一段另有一套（whole），做完再换回来。
SUB=0   # 1 = 在 update_with 的子 shell 里：只退出，结尾由外面印
set_traps() {
  if [ "$SUB" = 1 ]; then trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; return 0; fi
  # 直接叫 on_exit：bash 在陷阱里 exit，偶尔不再执行 EXIT 的那一个。
  trap 'on_exit 130' INT
  trap 'exec >/dev/null 2>&1 3>&1; on_exit 129' HUP   # 终端关掉了：不能再写它，照样收拾
  trap 'on_exit 143' TERM
}
# landed <程序> <版本>：全都做完了，在印结尾以前记下来。被打断时只看它，不再运行程序：那时起的程序也不理会 Ctrl+C，卡住了就停不下来。
landed() {
  kind=old; ! is_new "$1" || kind=new
  [ -n "$tmp" ] || new_tmp
  { echo "$kind $2" >"$tmp/landed"; } 2>>"$LOG" || true
}
# 退出时：删掉临时目录；成功的删掉记录文件。没有走到结尾就退出的（被中断、意外出错）补一个结尾。
on_exit() {
  st=$?; st=${1:-$st}
  set +e
  trap - EXIT
  trap '' INT HUP TERM
  exec >&3 2>&3   # 断在 { …; } 2>>"$LOG" 里的，这时的标准错误还是记录文件
  case "$st" in 129 | 130 | 143) if [ "$ACTION" = install ] && read -r kind v 2>/dev/null <"$tmp/landed"; then
      if [ "$kind$SUDOED$MI_AGENT_HOME" = new0 ] && [ ! -e "$NEW/config/config.toml" ] && old_left; then to_migrate
      elif [ "$ENDED" = 0 ]; then step_clear; conclude note "$(named "$v") 已经装好：被中断" "$(named "$v") is installed: interrupted"; fi
    fi ;; esac
  if [ "$st" != 0 ] && [ "$ENDED" = 0 ]; then
    {
      step_failed
      case "$st" in
        129|130|143) if [ "$ACTION$BACK" = migrate0 ] && [ ! -f "$M/plan" ]; then FAILED_ZH="数据还没有迁移"; FAILED_EN="The data has not been migrated"; fi
                 conclude fail "${FAILED_ZH}：被中断" "$FAILED_EN: interrupted"
                 NEXT_ZH="请再运行一次，继续完成："; NEXT_EN="To finish it, run this again:" ;;
        *) conclude fail "${FAILED_ZH}：脚本意外中止（退出码 ${st}）" "$FAILED_EN: the script stopped unexpectedly (exit code $st)"; show_log ;;
      esac
      next_step
    } >&2
  fi
  undo_prepare
  case "$ACTION$st" in uninstall0 | purge0) rm -f "$RESUME" "$WAS_RESUME" ;; esac
  if [ -n "$tmp" ]; then rm -rf "$tmp"; fi
  if [ -n "$LOG" ] && [ "$LOG" != /dev/null ] && [ "$KEEP_LOG" = 0 ]; then rm -f "$LOG"; fi
  exit "$st"
}

# run <命令…>：命令的输出进记录文件。只用来运行别的程序，不能是函数：在函数里被打断时，结尾也会印进记录文件。
# 3 是留给 on_exit 的屏幕，不交给它们：有的会留下后台进程，一直占着。run_in <目录> <命令…>：在那个目录里跑。
# note <字>：写进记录文件。写不进时照样往下做。
note() { printf '%s\n' "$1" 2>/dev/null >>"$LOG" || true; }
run() {
  note "$ $*"
  "$@" >>"$LOG" 2>&1 3>&-
}
run_in() {
  dir="$1"; shift
  note "$ (cd $dir) $*"
  (cd "$dir" && "$@") >>"$LOG" 2>&1 3>&-
}

# field <中文标签> <英文标签> <值>：开头那一块的一行。
field() { if [ "$ZH" = 1 ]; then printf '  %s    %s\n' "$1" "$3"; else printf '  %-9s%s\n' "$2" "$3"; fi; }
header() { # header <方式>：开头那一块的系统、方式两行
  field "系统" "System" "$OS_DESC"
  field "方式" "Method" "$1"
}
version_line() { # version_line <装着的，可以空> <要装的>
  if [ -n "$1" ] && [ "$1" != "$2" ]; then field "版本" "Version" "$1 $TO $2"; else field "版本" "Version" "$2"; fi
}

# 成功的结尾后面的三行。PATH_STATE：added 刚加进 PATH，manual 没加（--no-modify-path，或者写不进配置文件），空的是本来就在 PATH 里。
# RC_FAILED：写不进配置文件，照印的命令也写不进，要另说一句。
PATH_STATE=""; RC_FAILED=0
done_hint() { # done_hint <这一份的 litemiyu> <版本> <以前的版本，可以空>
  use_of "$1"
  if is_mi "$2" && [ -n "${3:-}" ] && ! is_mi "$3"; then
    msg "  LiteMiyu 已改名为 mi，命令 litemiyu 仍然可以使用。" "  LiteMiyu is now called mi; the command litemiyu still works."
  fi
  if [ "$PATH_STATE" = manual ]; then
    tp=$(show_path "$BIN_DIR/$USE")
    msg "  开始使用    $tp" "  Run         $tp"
  else
    msg "  开始使用    $USE" "  Run         $USE"
    if [ "$PATH_STATE" = added ]; then
      msg "              （PATH 在新打开的终端里才生效，请先打开一个新的终端）" \
          "              (PATH changes apply to new terminals; open a new one first)"
    fi
  fi
  up=$(later "$(args "" "" 0)")
  msg "  更新        $up" "  Update      $up"
  uninstall_hint
  if [ "$PATH_STATE" = manual ]; then path_hint; fi
  if is_mi "$2" && [ "$USE" = litemiyu ] && there "$(dirname "$1")/mi"; then
    m=$(tilde "$(dirname "$1")/mi")
    printf '\n'
    msg "  没有建立命令 mi：$m 是别的程序的。" "  The command mi was not created: $m belongs to another program."
    hint_cmd "请继续使用 litemiyu，或者移走那个文件，再运行一次：" "Keep using litemiyu, or move that file away and run this again:" "$(later "$(args "" "$WANT" 0)")"
  fi
}
uninstall_hint() {
  un="${DEL:-$(later uninstall)}"
  msg "  卸载        $un" "  Uninstall   $un"
}

# rc_file：照 $SHELL 选加 PATH 那一段的文件，放进 rc；shell_name 是 shell 的名字。fish 的是 conf.d 下单独的一个文件。
rc_file() {
  shell_name=$(basename "${SHELL:-sh}")
  case "$shell_name" in
    fish) rc="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/local-bin-path.fish" ;;
    zsh) if [ "$(uname -s)" = Darwin ]; then rc="$HOME/.zprofile"; else rc="${ZDOTDIR:-$HOME}/.zshrc"; fi ;;
    bash) if [ "$(uname -s)" = Darwin ]; then rc="$HOME/.bash_profile"; else rc="$HOME/.bashrc"; fi ;;
    *) rc="$HOME/.profile" ;;
  esac
}

# path_hint：没有把 BIN_DIR 加进 PATH 的（--no-modify-path），印出把它加进去的那一条命令：bash、zsh 和别的 sh 是往配置文件
# 末尾加一行 export，fish 是 fish_add_path。
path_hint() {
  rc_file
  tb=$(show_path "$BIN_DIR")
  printf '\n'
  case "$BIN_DIR" in
    *[\"\$\`\\\'!]*)   # 写进 export 那一行会出错的字符：只说一句
      msg "  ${tb} 不在 PATH 里，如果要直接输入 $USE 运行，请将它加入 PATH。" \
          "  $tb is not on PATH; add it to PATH to run $USE by name."
      return 0 ;;
  esac
  if [ "$RC_FAILED" = 1 ]; then
    msg "  无法写入 $(show_path "$rc")。" "  Could not write $(show_path "$rc")."
    msg "  请先让它可以写入，或者将下面命令中的文件换成 shell 会读取的另一个。" \
        "  Make it writable first, or use another file that your shell reads below."
  fi
  case "$BIN_DIR" in "$HOME"/*) val="\$HOME/${BIN_DIR#"$HOME"/}" ;; *) val="$BIN_DIR" ;; esac
  msg "  ${tb} 不在 PATH 里。如果要直接输入 $USE 运行，请运行以下命令，" \
      "  $tb is not on PATH. To run $USE by name, run the command below;"
  if [ "$shell_name" = fish ]; then
    # 和不加 --no-modify-path 时一样写进 conf.d 下的一个文件（fish_add_path -g）。不直接印 fish_add_path：
    # 系统的配置里把 fish_user_paths 设成全局变量的机器上，它改的是全局的那一份，新开的终端里没有。
    msg "  它把 PATH 的设置写进 fish 的配置，加完以后重新打开终端：" \
        "  it adds a PATH line to fish's configuration. Then open a new terminal:"
    # shellcheck disable=SC2016 # 写进 fish 配置里的就是字面的 $HOME
    printf '    mkdir -p %s && echo '\''fish_add_path -g "%s"'\'' >> %s\n' "$(show_path "$(dirname "$rc")")" "$val" "$(show_path "$rc")"
    return 0
  fi
  if [ "$shell_name" = bash ] || [ "$shell_name" = zsh ]; then
    msg "  它在 $(show_path "$rc") 的末尾加一行 PATH 的设置，加完以后重新打开终端：" \
        "  it adds a PATH line to the end of $(show_path "$rc"). Then open a new terminal:"
  else
    msg "  它在 $(show_path "$rc") 的末尾加一行 PATH 的设置，加完以后重新登录：" \
        "  it adds a PATH line to the end of $(show_path "$rc"). Then log in again:"
  fi
  # shellcheck disable=SC2016 # 印出来的命令里就是字面的 $PATH
  printf '    echo '\''export PATH="%s:$PATH"'\'' >> %s\n' "$val" "$(show_path "$rc")"
}

# ---- 安装 ----

# 问一句，答 y 才往下。`curl | sh` 时标准输入是脚本本身，只能从终端读；没有终端又没加 --yes 的不做。
confirm() {
  [ "$YES" = 1 ] && return 0
  # 在子 shell 里试：给 `:` 这种特殊内建命令的重定向失败，整个脚本会直接退出。
  if ! (exec </dev/tty) 2>/dev/null; then
    {
      refuse_line "没有可以用来确认的终端" "no terminal to confirm on"
      hint_cmd "确认以上内容以后，请加上 --yes 运行，不再询问：" \
               "To go ahead without being asked, run it again with --yes:" "$(again "$(args "$ACT_WORD" "$WANT" 1)")"
    } >&2
    exit 1
  fi
  printf '%s ' "$1" >/dev/tty
  read -r answer </dev/tty || return 1
  printf '\n'
  case "$answer" in y|Y|yes|YES) return 0 ;; *) return 1 ;; esac
}

# busybox 的 wget 不认 --https-only（只有 GNU wget 有）：认得的才加。
wget_https() { if wget --help 2>&1 | grep -q -- --https-only; then echo --https-only; fi; }

# on_android：这台机器是 Android（Termux 里 uname -s 也是 Linux，-o 是 Android）。
on_android() { [ "$(uname -o 2>/dev/null || true)" = Android ]; }
# in_termux：在 Termux 里运行（Termux 设 TERMUX_VERSION；没设的看 PREFIX 是不是 Termux 的）。
in_termux() {
  [ -n "${TERMUX_VERSION:-}" ] && return 0
  case "${PREFIX:-}" in */com.termux/files/usr) return 0 ;; esac
  return 1
}

# pkg_cmd <包名>：照这台机器的包管理器印出装这个包的命令；认不出包管理器的印空的。Termux 里有 apt-get，但没有 sudo，
# 装包用 pkg。
pkg_cmd() {
  if in_termux && command -v pkg >/dev/null 2>&1; then printf 'pkg install %s' "$1"
  elif command -v apt-get >/dev/null 2>&1; then printf 'sudo apt-get install %s' "$1"
  elif command -v dnf >/dev/null 2>&1; then printf 'sudo dnf install %s' "$1"
  elif command -v yum >/dev/null 2>&1; then printf 'sudo yum install %s' "$1"
  elif command -v zypper >/dev/null 2>&1; then printf 'sudo zypper install %s' "$1"
  elif command -v apk >/dev/null 2>&1; then printf 'sudo apk add %s' "$1"
  elif command -v pacman >/dev/null 2>&1; then printf 'sudo pacman -S %s' "$1"
  elif command -v brew >/dev/null 2>&1; then printf 'brew install %s' "$1"
  fi
}
# refuse_missing <中文原因> <英文原因> <包名>：缺了某个程序。印出装它的命令和装好以后再运行的命令，退出 1。
refuse_missing() {
  {
    refuse_line "$1" "$2"
    pm=$(pkg_cmd "$3")
    if [ -n "$pm" ]; then hint_cmd "请先运行以下命令安装 ${3}：" "Install $3 first:" "$pm"
    else msg "  请先用系统的包管理器安装 ${3}。" "  Install $3 with your system's package manager first."; fi
    hint_cmd "安装以后再运行：" "Then run:" "$(again "$(same_args)")"
  } >&2
  exit 1
}
need_fetch() {
  command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 || refuse_missing "需要 curl 或 wget" "curl or wget is required" curl
}
# shellcheck disable=SC2046 # wget_https 没有那个选项时印的是空的，要让它分词
fetch() { # fetch <地址> <存到哪>
  if command -v curl >/dev/null 2>&1; then run curl -fsSL --proto '=https' --tlsv1.2 -o "$2" "$1"
  else run wget -q $(wget_https) -O "$2" "$1"; fi
}

# clean <版本号>：版本号会写进要运行的命令，只许有这几种字符。
clean() { case "$1" in [!0-9]* | '' | *[!0-9A-Za-z.-]*) return 1 ;; esac; }
latest_version() { # 跟着 releases/latest 的跳转取标签名，放进 LATEST
  url="https://github.com/$REPO/releases/latest"
  note "$ latest_version $url"
  net_next "https://github.com"
  if command -v curl >/dev/null 2>&1; then
    final=$(curl -fsSLI --proto '=https' -o /dev/null -w '%{url_effective}' "$url" 2>>"$LOG") ||
      die "无法连接 GitHub" "could not reach GitHub"
  else
    # shellcheck disable=SC2046
    final=$(wget -q $(wget_https) --spider -S "$url" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -n 1 | tr -d '\r')
  fi
  tag="${final##*/}"
  LATEST="${tag#v}"
  if [ "$LATEST" = "$tag" ] || ! clean "$LATEST"; then die "无法取得最新的版本号" "could not find the latest version"; fi
  NEXT_ZH=""; NEXT_EN=""
}

# pick_version：要装的是哪一版，放进 version：--version 给的，没给的查最新的。
pick_version() {
  version="$WANT"
  [ -z "$version" ] || return 0
  need_fetch
  step "$(t "查询最新的版本" "Look up the latest version")"
  latest_version
  step_clear
  version="$LATEST"
}

same_ver() { if [ -n "$WANT" ]; then t "已经是这一版" "Already this version"; else t "已经是最新版" "Already up to date"; fi; }

need_sha() {
  command -v sha256sum >/dev/null 2>&1 || command -v shasum >/dev/null 2>&1 ||
    refuse_missing "需要 sha256sum 或 shasum 来核对下载的文件" "sha256sum or shasum is required to verify the download" coreutils
}
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# 认出这台机器：TARGET 是发行包的名字里的那一段，OS_DESC 是开头那一块里印的。
detect_target() {
  os=$(uname -s); arch=$(uname -m)
  case "$os" in
    Linux)
      if on_android; then
        case "$arch" in
          aarch64|arm64) TARGET=android-aarch64 ;;
          x86_64) TARGET=android-x86_64 ;;
          *) refuse_source "Android 上暂时只有 aarch64 和 x86_64 的包，这台机器是 $arch" "only aarch64 and x86_64 builds exist for Android, this machine is $arch" ;;
        esac
        ver=$(getprop ro.build.version.release 2>/dev/null || true)
        if in_termux; then OS_DESC="Android${ver:+ $ver} (Termux) $arch"; else OS_DESC="Android${ver:+ $ver} $arch"; fi
        return 0
      fi
      case "$arch" in
        x86_64|amd64) TARGET=linux-x86_64 ;;
        aarch64|arm64) TARGET=linux-aarch64 ;;
        loongarch64) TARGET=linux-loongarch64 ;;
        riscv64) TARGET=linux-riscv64 ;;
        *) refuse_source "Linux 上暂时没有 $arch 的包" "no Linux build for $arch yet" ;;
      esac
      name=$(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | head -n 1 | tr -d '"' || true)
      OS_DESC="${name:-Linux} $arch" ;;
    Darwin)
      if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then arch=arm64; fi
      case "$arch" in
        arm64) TARGET=macos-aarch64 ;;
        *) refuse_source "macOS 上只有 Apple 芯片的包" "macOS builds exist only for Apple silicon" ;;
      esac
      name=$(sw_vers -productVersion 2>/dev/null || true)
      OS_DESC="macOS${name:+ $name} $arch" ;;
    MINGW*|MSYS*|CYGWIN*) refuse "Windows 上暂时没有 mi" "mi is not available for Windows yet" ;;
    *) refuse_source "$os 上暂时没有预编译的包" "no prebuilt package for $os yet" ;;
  esac
}
# refuse_source <中文原因> <英文原因>：这台机器没有现成的包。指到从源码编译的说明，退出 1。
refuse_source() {
  {
    refuse_line "$1" "$2"
    msg "  可以按照 https://github.com/$REPO 的说明从源码编译。" "  See https://github.com/$REPO to build it from source."
  } >&2
  exit 1
}

# 这台机器走哪种装法：aur、brew、local。root 一律 local（装到 /usr/local）：makepkg、brew 都不许用 root 运行。
# Android 一律 local：pacman 版的 Termux 也有 pacman，AUR 上的包是给 Arch 的。龙芯、riscv64 一律 local：AUR 上的包只有 x86_64 和 aarch64 的。
route() {
  case "$(uname -m)" in loongarch64|riscv64) echo local; return ;; esac
  if [ "$AS_ROOT" = 1 ] || on_android; then
    echo local
  elif command -v pacman >/dev/null 2>&1 && command -v makepkg >/dev/null 2>&1 && command -v fakeroot >/dev/null 2>&1; then
    echo aur
  elif [ "$(uname -s)" = Darwin ] && command -v brew >/dev/null 2>&1; then
    echo brew
  else
    echo local
  fi
}

# aur_name：装着的是哪一个，mi-agent-bin 或者以前的 litemiyu-bin。aur_installed：它的版本。
# pac_ver <包>：pacman -Q 问的名字没有装时，会答提供它的那个包，所以要核对。
pac_ver() { v=$(pacman -Q "$1" 2>/dev/null) || return 1; case "$v" in "$1 "*) echo "${v#* }" ;; *) return 1 ;; esac; }
aur_name() { for p in "$AUR_PKG" litemiyu-bin; do if pac_ver "$p" >/dev/null; then echo "$p"; return 0; fi; done; return 1; }
aur_installed() { if p=$(aur_name); then pac_ver "$p"; fi; }
# pac_names <包>：卸载它时要写的几个。mi-agent 这个包依赖它，要一起卸。
pac_names() { if [ "$1" != mi-agent ] && pac_ver mi-agent >/dev/null; then echo "mi-agent $1"; else echo "$1"; fi; }
# --force 把留着的旧的几份（设了 HOMEBREW_NO_INSTALL_CLEANUP 的）一起删掉，不带时只删在用的一份。
# brew_name：装着的是 mi-agent 还是以前的 litemiyu。看目录，不问 brew list：没有信任过的 tap，它不认新名字。
brew_name() {
  command -v brew >/dev/null 2>&1 || return 1
  cellar=$(brew --cellar 2>/dev/null) || return 1
  for p in mi-agent litemiyu; do if [ -d "$cellar/$p" ]; then echo "$p"; return 0; fi; done
  return 1
}
brew_installed() { brew_name >/dev/null; }
brew_rm() { printf 'brew uninstall --force %s' "$(brew_name || echo mi-agent)"; }
tap_stash() { git -C "$tap" rev-parse -q --verify refs/stash 2>/dev/null || true; }
brew_version() { brew list --versions "$(brew_name)" 2>/dev/null | awk '{ print $NF }' | head -n 1; }

# canon <文件>：顺着链接找到本体，目录里的链接也去掉。
canon() { c=$(real "$1"); printf '%s/%s\n' "$(phys "$(dirname "$c")")" "${c##*/}"; }
# foreign <程序>：用 root 运行时，它的本体所在的目录是别的用户的，不能用 root 运行它。不看链接所在的目录：把 Node.js 的压缩包解到
# /usr/local 的机器上，/usr/local/bin 会变成别的用户的。
foreign() {
  [ "$AS_ROOT" = 1 ] || return 1
  # 链接指到别的程序的（mise、volta）：它照链接的名字去运行那个用户自己的程序，所以看链接在哪里。
  o=$(canon "$1"); case "${o##*/}" in litemiyu | mi) ;; *) o=$1 ;; esac
  o=$(uid_of "$(dirname "$o")"); [ "$o" != 0 ] && [ "$o" != "$HOME_UID" ]
}
not_foreign() {
  ! foreign "$1" || no_update "$1 属于其他用户" "$1 belongs to another user" "请用那个用户运行，前面不要加 sudo：" "Run this as that user, without sudo:" "$(later "$(same_args)" 0)" 1
}
ver_of() { ! foreign "$1" || return 0; "$1" --version </dev/null 2>/dev/null | sed -n -e '1s/^litemiyu //p' -e '1s/^mi //p'; }

# is_mi <版本>：是改名以后的。names <版本>：照它放进 ART（发行包的名字）、CMD（命令）。named <版本>：印出来的名字和版本。
is_mi() { newer "$1" "$LAST_OLD"; }
names() { if is_mi "$1"; then ART=mi-agent; CMD=mi; else ART=litemiyu; CMD=litemiyu; fi; }
named() { if is_mi "$1"; then printf 'mi %s' "$1"; else printf 'LiteMiyu %s' "$1"; fi; }

# mi_ours <目录>：那里的 mi 是不是和旁边的 litemiyu 同一份，或者是 npm 的包 mi-agent 的。mi 这个名字别的程序也在用，不运行它，只看它指到哪里。
mi_ours() {
  there "$1/mi" || return 1
  o=$(canon "$1/mi")
  case "$o" in */node_modules/mi-agent/bin/mi) return 0 ;; esac
  if there "$1/litemiyu" && [ "$o" = "$(canon "$1/litemiyu")" ]; then return 0; fi
  pnpm_ours "$1/mi"
}
# pnpm_ours <命令>：pnpm 的命令是一个 sh 脚本，里面写着包里的程序。
pnpm_ours() { [ ! -L "$1" ] && [ "$(C head -c 2 "$1" 2>/dev/null)" = "#!" ] && C grep -q 'node_modules/mi-agent/bin/mi' "$1" 2>/dev/null; }
# use_of <这一份的 litemiyu>：叫人用哪个命令，放进 USE。
USE=mi; AGAIN=0   # AGAIN：上一次断在换包的中途，这一次接着做
use_of() { if mi_ours "$(dirname "$1")"; then USE=mi; else USE=litemiyu; fi; }
# taken <目录>：换成新的包以前，看那里的 mi、mi-config、mi-mcp 是不是别的程序的。是的放进 TAKEN。每一种包管理器都先看它：
# npm 加了 --force、yarn、bun 会不声不响地盖掉，pacman 加了 --ask 会把那个包卸掉。断在中途以后再运行的也看：隔了一段时间，人可能装了别的。
taken() {
  TAKEN=""
  if mi_ours "$1"; then return 1; fi
  for c in mi mi-config mi-mcp; do
    there "$1/$c" || continue
    # 断在中途的，可能只放好了这几个里的一两个，或者只剩断了的链接。
    case "$(canon "$1/$c")" in */node_modules/mi-agent/bin/* | */Cellar/mi-agent/* | */Cellar/litemiyu/*) continue ;; esac
    ! pnpm_ours "$1/$c" || continue
    # yarn 的命令隔着 node_modules/.bin 里的一层，断电时可能只剩外面的：已经断了，谁也用不了它。
    if [ "$AGAIN" = 1 ] && [ ! -e "$1/$c" ]; then case "$(canon "$1/$c")" in */node_modules/.bin/*) continue ;; esac; fi
    TAKEN="$1/$c"; return 0
  done
  return 1
}
# not_taken <目录>：是的就停下，说明怎样让出来。
not_taken() {
  taken "$1" || return 0
  p=""; rm_with=""
  if command -v pacman >/dev/null 2>&1 && p=$(pacman -Qqo "$TAKEN" 2>/dev/null) && [ -n "$p" ]; then rm_with="sudo pacman -R $p"
  elif command -v dpkg-query >/dev/null 2>&1 && p=$(dpkg-query -S "$TAKEN" 2>/dev/null | cut -d: -f1 | head -n 1) && [ -n "$p" ]; then rm_with="sudo apt remove $p"
  elif command -v rpm >/dev/null 2>&1 && p=$(rpm -qf --qf '%{NAME}\n' "$TAKEN" 2>/dev/null) && [ -n "$p" ]; then rm_with="sudo dnf remove $p"; ! command -v zypper >/dev/null 2>&1 || rm_with="sudo zypper remove $p"
  fi
  # AUR 上占名字的那一个是我们的。
  case "$p" in mi-agent | "$AUR_PKG") TAKEN=""; return 0 ;; esac
  # 断在中途的，文件放好了，包管理器还没有记下是谁的。npm 这几种和 brew 的命令是链接，看得出是谁的，上面已经看过。
  if [ -z "$rm_with" ] && [ "$AGAIN" = 1 ] && [ ! -L "$TAKEN" ]; then case "$KIND" in aur | pacman | deb | rpm) TAKEN=""; return 0 ;; esac; fi
  if [ -n "$rm_with" ]; then
    no_update "$(tilde "$TAKEN") 属于另一个包 $p" "$(tilde "$TAKEN") belongs to another package, $p" "如果不需要它，请先卸载：" "If you do not need it, remove it first:" "$rm_with"
  fi
  spare "$TAKEN"
  if [ -w "$1" ]; then su_word=""; else su_word="sudo "; fi
  no_update "$(tilde "$TAKEN") 已经存在，是别的程序" "$(tilde "$TAKEN") exists and is another program" \
    "请先把它改名移走，例如改成 ${bak##*/}：" "Move it out of the way first, for example to ${bak##*/}:" "${su_word}mv $(show_path "$TAKEN") $(show_path "$bak")"
}

# identify <命令的完整路径>：这一份 litemiyu（npm 上占名字的只有 mi）是怎样装的，只照它的位置和包管理器的记录认，不运行它。认不准的一律算 unknown。
#   KIND    self（这个脚本装的）、root（root 用这个脚本装在 /usr/local 的）、aur、pacman、deb、rpm、brew、npm、pnpm、yarn、bun、unknown
#   PKG     包名        NPM_AT  npm 的 prefix，pnpm、bun 的目录        SHOWN  印出来的方式        DEL  卸载它的命令，可以是空的
identify() {
  KIND=unknown; PKG=""; NPM_AT=""; DEL=""; SHOWN=$(t "安装方式未知" "installed some other way")
  file=$(canon "$1"); lib=$(phys "$LIB_DIR"); was=$(phys "${WAS_LIB:-$LIB_DIR}"); name=${1##*/}
  case "$file" in "$lib"/* | "$was"/*) by self "" ""; return 0 ;; esac
  if [ "$1" = "$BIN_DIR/litemiyu" ] && { [ -f "$RECEIPT" ] || ours "$1"; }; then by self "" ""; return 0; fi
  case "$file" in
    "$(phys "$ROOT_LIB_DIR")"/releases/mi-agent-* | "$(phys "$ROOT_LIB_DIR")"/releases/litemiyu-* | "$(phys "${ROOT_LIB_DIR%/*}")"/litemiyu/releases/litemiyu-*) by root "" "$(later uninstall 1)"; SHOWN=$(t "由 root 安装" "installed by root"); return 0 ;;
    */Cellar/litemiyu/* | */Cellar/mi-agent/*) by brew "" "$(brew_rm)"; SHOWN=Homebrew; return 0 ;;
  esac
  for p in mi-agent litemiyu @miyu-agent/litemiyu; do
    # pnpm 的命令是一个 sh 脚本，里面写着全局目录里的程序。
    if [ -n "${PNPM_HOME:-}" ] && [ ! -L "$1" ]; then
      case "$1" in
        "${PNPM_HOME%/}/$name" | "${PNPM_HOME%/}/bin/$name")
          if C grep -q "global/.*node_modules/$p/bin/$name" "$1" 2>/dev/null; then KIND=pnpm; NPM_AT="${PNPM_HOME%/}"; by pnpm "$p" "$(sudo_js)pnpm remove -g $p"; return 0; fi ;;
      esac
    fi
    real=${file##*/}; top="${file%/node_modules/"$p"/bin/"$real"}"   # 包里的 litemiyu 是指到 mi 的链接
    case "$top" in
      "$file") ;;
      */yarn/global) KIND=yarn; by yarn "$p" "$(sudo_js)yarn global remove $p"; return 0 ;;
      */install/global) KIND=bun; NPM_AT="${top%/install/global}"; by bun "$p" "$(sudo_js)bun remove -g $p"; return 0 ;;
      */lib)
        NPM_AT="${top%/lib}"
        if [ "$(canon "$NPM_AT/bin/$real")" = "$file" ]; then by npm "$p" "$(npm_root)npm uninstall -g --prefix $(shq "$NPM_AT") $p"; return 0; fi ;;
    esac
  done
  if command -v pacman >/dev/null 2>&1 && p=$(pacman -Qqo "$file" 2>/dev/null) && [ -n "$p" ]; then by pacman "$p" "sudo pacman -R $(pac_names "$p")"
  elif command -v dpkg-query >/dev/null 2>&1 && p=$(dpkg-query -S "$file" 2>/dev/null | cut -d: -f1 | head -n 1) && [ -n "$p" ]; then by deb "$p" "sudo apt remove $p"
  elif command -v rpm >/dev/null 2>&1 && p=$(rpm -qf --qf '%{NAME}\n' "$file" 2>/dev/null) && [ -n "$p" ]; then
    if command -v zypper >/dev/null 2>&1; then rm_with=zypper; else rm_with=dnf; fi
    by rpm "$p" "sudo $rm_with remove $p"
  fi
  # 别人打的包，新版在哪里不知道。
  case "$KIND $PKG" in "pacman $AUR_PKG" | "pacman litemiyu-bin") KIND=aur ;; "pacman litemiyu" | "deb litemiyu" | "rpm litemiyu" | "deb mi-agent" | "rpm mi-agent" | "unknown ") ;; *) KIND=unknown ;; esac
}
by() { KIND="$1"; PKG="$2"; DEL="$3"; SHOWN=$(t "$1 包 $2" "$1 package $2"); }
# npm_root：npm 的目录要 root 才能写的，印「sudo env HOME=<root 的家> 」：HOME 还是用户的，会在他的 ~/.npm 里留下 root 的文件。
# 不用 sudo -H：有人把 sudo 链接到 doas，它不认。
SUDO_ENV="sudo env HOME=$(shq "$ROOT_HOME") "
# sudo_js：pnpm、yarn、bun，脚本是用 sudo 运行的，卸载时也要。有 SUDO_USER 时 pnpm 不肯做。
sudo_js() {
  [ "$SUDOED" = 1 ] || return 0
  if [ "$KIND" = pnpm ]; then printf 'sudo env -u SUDO_USER '; else printf 'sudo env '; fi
  printf '%sHOME=%s ' "$(js_env)" "$(shq "$ROOT_HOME")"
}
npm_root() { if [ "$SUDOED" = 1 ] || [ ! -w "$NPM_AT/lib/node_modules" ] || [ ! -w "$NPM_AT/bin" ]; then printf '%s' "$SUDO_ENV"; fi; }

# 卸载时碰到不是这个脚本装的 litemiyu：印出那一份的位置和它该用的命令。
other_install() {
  mine=$(command -v litemiyu 2>/dev/null || true)
  [ -n "$mine" ] || return 1
  if foreign "$mine"; then
    who=$(canon "$mine"); case "${who##*/}" in litemiyu | mi) ;; *) who=$mine ;; esac
    who=$(owner_of "$(dirname "$who")")
    conclude note "${NOT_ZH}：$mine 属于 $who" "$NOT_EN: $mine belongs to $who"
    hint_cmd "请用 $who 运行以下命令卸载（不加 sudo）：" "Uninstall it as $who (without sudo):" "$(later "$ACTION" 0)"
    return 0
  fi
  identify "$mine"
  case "$KIND" in
    self) return 1 ;;
    root)
      conclude note "${NOT_ZH}：mi 由 root 装在 ${mine}，" "$NOT_EN: mi was installed at $mine by root,"
      msg "  这台机器上的所有用户都能用。卸载要用 root 运行这个脚本：" "  for every user of this machine. Remove it by running this script as root:" ;;
    *)
      conclude note "${NOT_ZH}：mi 已经装在 ${mine}（${SHOWN}），" "$NOT_EN: mi is already installed at $mine ($SHOWN),"
      msg "  它不是这个脚本安装的，脚本不会改动它。" "  not by this script; it is left alone." ;;
  esac
  printf '\n'
  if [ "$SUDOED" = 0 ] && [ -n "$(hook_files)" ]; then hint_cmd "请先移除 shell 集成：" "Remove the shell integration first:" "litemiyu shellhook uninstall"; fi
  if [ -n "$DEL" ]; then msg "  卸载        $DEL" "  Uninstall   $DEL"
  else
    set --
    at=$(dirname "$mine"); list="litemiyu litemiyu-config litemiyu-mcp"
    ! mi_ours "$at" || list="mi mi-config mi-mcp $list"
    for c in $list; do
      if there "$at/$c"; then set -- "$@" "$(show_path "$at/$c")"; fi
      # 链接指到的可能是别的程序：volta、mise 的命令都指到它们自己。指到旁边的那一个的，已经写上了。
      [ -L "$at/$c" ] || continue
      to=$(canon "$at/$c"); [ "$(dirname "$to")" != "$(phys "$at")" ] || continue
      case "${to##*/}" in litemiyu | litemiyu-config | litemiyu-mcp | mi | mi-config | mi-mcp)
        case " $* " in *" $(show_path "$to") "*) ;; *) set -- "$@" "$(show_path "$to")" ;; esac ;; esac
    done
    if [ -w "$(dirname "$mine")" ]; then su_word=""; else su_word="sudo "; fi
    msg "  请用原来的方式卸载它。" "  Remove it the way it was installed."
    hint_cmd "如果它是自己下载以后放在这里的，请运行：" "If you downloaded it and put it there yourself, run:" "${su_word}rm $*"
  fi
  return 0
}

# 主程序旁边的程序，叫 mi-<这里的一个>，由 mi <这里的一个> 启动。
PARTS="config mcp"
# needs <主程序> <哪一个>：它要不要旁边的这个程序。改名以后的都要；以前的只有一个程序。
needs() { case "$(canon "$1")" in */mi) ;; *) is_new "$1" ;; esac; }
# bad_part <主程序>：旁边的程序各运行一次，印出第一个无法运行的名字；都能运行的不印。
bad_part() {
  for part in $PARTS; do
    if needs "$1" "$part" && ! run "$1" "$part" --help </dev/null; then printf 'mi-%s' "$part"; return 0; fi
  done
}

receipt_get() { sed -n "s/^$1=//p" "$RECEIPT" 2>/dev/null | head -n 1; }

new_tmp() {
  tmp=$(mktemp -d 2>>"$LOG") || { tmp=""; NEXT_ZH="请用 TMPDIR 指定另一个目录，然后再运行一次："; NEXT_EN="Set TMPDIR to another directory, then run this again:"
    die "无法在 ${TMPDIR:-/tmp} 里建立临时目录" "could not create a temporary directory in ${TMPDIR:-/tmp}"; }
}

# try_run <程序>：装好的程序真的运行一次 --version，印出它答的版本。运行不了的算安装失败。
try_run() {
  step "$(t "试运行" "Test run")"
  note "$ $1 --version"
  if answer=$("$1" --version </dev/null 2>>"$LOG") && [ -n "$answer" ]; then
    answer=$(printf '%s\n' "$answer" | head -n 1)
    bad=$(bad_part "$1")
    if [ -n "$bad" ]; then
      FAIL_HINT=$(uninstall_hint)
      die "程序已安装，但是其中的 $bad 无法运行" "the program was installed, but its $bad does not run"
    fi
    ok "$(t "试运行：${answer}" "Test run: $answer")"
  else
    note "$answer"
    FAIL_HINT=$(t "  程序装在 $(tilde "$1")，但是无法在这台机器上运行。" "  The program is at $(tilde "$1"), but this machine cannot run it.")
    FAIL_HINT="$FAIL_HINT
$(uninstall_hint)"
    die "程序已安装，但是无法运行" "the program was installed but does not run"
  fi
}

# 用 sudo（没有 sudo 的用 su，和 makepkg -si 一样）装、卸系统包。要密码的，先说一声；密码由 sudo、su 自己在终端上问。
# 命令读不到终端：rpm 在终端上碰到锁会一直等，从管道读进来的脚本也不会被它们读走。
# sudo 照用户的 umask 建立文件，是 077 的，npm 装好的程序、whole 记下的退出码，用户自己都读不了：root_022 换成 022 再运行，做完换回来。
root_022() { mask=$(umask); umask 022; did=0; "$@" || did=$?; umask "$mask"; return "$did"; }
# as_root <这一步的文字> <命令…>
as_root() { root_022 as_root_do "$@"; }
as_root_do() {
  label="$1"; shift
  if [ "$AS_ROOT" = 1 ]; then
    step "$label"
    run "$@" </dev/null
  elif command -v sudo >/dev/null 2>&1; then
    if sudo -n true >/dev/null 2>&1; then
      step "$label"
    else
      msg "  下一步需要 root 权限，sudo 会要求输入密码：" "  The next step needs root; sudo asks for your password:"
      step_quiet "$label"
    fi
    run sudo "$@" </dev/null
  else
    msg "  下一步需要 root 权限，请输入 root 的密码：" "  The next step needs root; enter the root password:"
    step_quiet "$label"
    cmd=""
    for arg; do cmd="$cmd $(shq "$arg")"; done; cmd="$cmd </dev/null"
    note "$ su root -c $cmd"
    # su 在标准错误上问密码，从标准输入读：脚本从管道来的，标准输入要换成终端。
    su root -c "$cmd" >>"$LOG" </dev/tty 3>&-
  fi
}

# whole <命令…>：换包的那一段，不让 Ctrl+C、关终端打断。pacman 先卸旧的、再装新的，断在两段之间两个命令都没有；brew 换链接时也有一两秒是这样。
# 断了的先记在 CUT，做完再照它退出。pacman 自己会接 Ctrl+C，不理会这里的忽略，所以要没有控制终端的（setsid）。
# sudo、su 被打断时不一定等它的命令做完：真的开始、做完了，由命令那一头各记一个文件（at、rc），照它等。
CUT=""
whole_cut() {
  CUT=$1
  if [ -f "$tmp/at" ]; then clear_line; msg "  正在更换软件包，完成后退出。" "  Replacing the package; this will stop when it is done."; fi
}
whole() {
  CUT=""; rm -f "$tmp/at" "$tmp/rc"
  note "$ $*"
  trap 'whole_cut 130' INT; trap 'whole_cut 143' TERM; trap 'CUT=129; exec >/dev/null 2>&1 3>&1' HUP
  if [ "$1" = su ]; then
    # su 自己在终端上问密码，在前台运行，那时按 Ctrl+C 能取消。
    rc=0; "$@" >>"$LOG" </dev/tty 3>&- || rc=$?
  else
    (trap '' INT HUP TERM; exec "$@") </dev/null >>"$LOG" 2>&1 3>&- & p=$!
    while :; do rc=0; wait "$p" || rc=$?; kill -0 "$p" 2>/dev/null || break; done
  fi
  while [ -s "$tmp/at" ] && [ ! -f "$tmp/rc" ] && [ -d "/proc/$(cat "$tmp/at")" ]; do sleep 1; done
  [ ! -s "$tmp/rc" ] || rc=$(cat "$tmp/rc")   # 临时目录满了的，两个都是空的
  set_traps
  [ -z "$CUT" ] || exit "$CUT"
  return "$rc"
}
# shellcheck disable=SC2016 # 由里面的 sh 展开
WHOLE_SH='(umask 022; echo $$ >"$0/at"); "$@"; rc=$?; (umask 022; echo $rc >"$0/rc"); exit $rc'
# whole_root <这一步的文字> <命令…>：用 root 运行，没有控制终端。
whole_root() { root_022 whole_root_do "$@"; }
whole_root_do() {
  label="$1"; shift
  set -- setsid -w sh -c "$WHOLE_SH" "$tmp" "$@"
  if [ "$AS_ROOT" = 1 ]; then step "$label"; whole "$@"
  elif command -v sudo >/dev/null 2>&1; then
    if sudo -n true >/dev/null 2>&1; then step "$label"
    else
      msg "  下一步需要 root 权限，sudo 会要求输入密码：" "  The next step needs root; sudo asks for your password:"
      step_quiet "$label"
      # 先问好密码，那时按 Ctrl+C 照常取消。链接到 doas 的 sudo 没有 -v。
      ! sudo -V >/dev/null 2>&1 || sudo -v || return 1
    fi
    whole sudo "$@"
  else
    msg "  下一步需要 root 权限，请输入 root 的密码：" "  The next step needs root; enter the root password:"
    step_quiet "$label"
    cmd=""
    for arg; do cmd="$cmd $(shq "$arg")"; done
    whole su root -c "$cmd </dev/null 2>&1"
  fi
}
# pac_put <这一步的文字> <包文件…>：用 pacman 装这几个包，换掉以前的。pacman 的几样特例都在这里：
#   --noconfirm 对“要不要卸掉冲突的包”答否，加 --ask 4 才答是；所以先看过 mi 是谁的（not_taken）。
#   断在装到一半的，记录只有半份，那样的装不了，要先用 -Rdd 清掉；已经放好的文件要 --overwrite。
#   断了电的留下锁，要人删掉：分不清是不是别的 pacman 正在用。
pac_put() {
  put="$1"; shift
  db=$(pacman-conf DBPath 2>/dev/null) || db=""; db="${db:-/var/lib/pacman/}"; db="${db%/}"
  if [ "$AGAIN" = 1 ]; then set -- --overwrite '/usr/*' "$@"; fi
  if [ ! -e "$db/db.lck" ]; then
    for d in "$db/local/$AUR_PKG"-[0-9]*; do
      if [ ! -d "$d" ] || { [ -s "$d/desc" ] && [ -s "$d/files" ] && [ -s "$d/mtree" ]; }; then continue; fi
      whole_root "$(t "清理上一次没有装完的记录" "Clear the unfinished record of the last run")" pacman -Rdd --noconfirm "$AUR_PKG" || return 1
      ok
      [ "$AGAIN" = 1 ] || set -- --overwrite '/usr/*' "$@"
      break
    done
  fi
  whole_root "$put" pacman -U --noconfirm --ask 4 "$@" && return 0
  only_pacman "$@"
  if [ -e "$db/db.lck" ]; then
    first_do "如果没有别的 pacman 正在运行，请删除它的锁：" "If no other pacman is running, delete its lock:" "sudo rm $db/db.lck"
  fi
  return 1
}

# only_pacman <pac_put 的参数>：没有装成，是因为 sudo 只许运行 pacman 的，说明原因，留下包，印出人可以自己运行的命令。
only_pacman() {
  if [ "$AS_ROOT" = 1 ] || [ -s "$tmp/at" ] || ! command -v sudo >/dev/null 2>&1; then return 0; fi
  if sudo -n -l setsid >/dev/null 2>&1 || ! sudo -n -l pacman >/dev/null 2>&1; then return 0; fi
  # 这一次什么也没有动，不留断点：不然人自己装好以后再运行，又要重装一遍，又装不成。
  [ "$AGAIN" = 1 ] || rm -f "$RESUME"
  kept=$(mktemp -d "${TMPDIR:-/tmp}/mi-agent-pkg.XXXXXX" 2>>"$LOG") || return 0
  s="sudo pacman -U"
  for f; do
    if [ -f "$f" ]; then cp "$f" "$kept/" 2>>"$LOG" || return 0; f="$kept/${f##*/}"; fi
    s="$s $(shq "$f")"
  done
  first_do "这台电脑的 sudo 只允许运行 pacman，不允许运行安装脚本使用的 setsid。
  请自行安装已经下载的包：" "sudo on this computer allows pacman, but not setsid, which this script uses.
  Install the downloaded package yourself:" "$s"
}

# say_update：装着的更新不了时，标题说的是更新，不是安装。
say_update() { NOT_ZH="没有更新"; NOT_EN="Not updated"; FAILED_ZH="更新没有完成"; FAILED_EN="The update did not finish"; }
# no_update <中文原因> <英文原因> [<中文说明> <英文说明> <命令> [1]]：更新不了，装着的没有动过。印出原因和人要运行的命令，退出 1。
# 命令本身就是再运行一次的，最后写 1。
no_update() {
  {
    refuse_line "$1" "$2"
    if [ $# -gt 2 ]; then hint_cmd "$3" "$4" "$5"; [ $# -gt 5 ] || hint_cmd "然后再运行一次：" "Then run this again:" "$(again "$(same_args)")"
    else hint_cmd "解决以后再运行一次：" "Once that is fixed, run this again:" "$(again "$(same_args)")"; fi
  } >&2
  : >"$LOG"   # 原因已经说清楚了，不留记录文件
  exit 1
}
# only_latest <中文原因> <英文原因> <卸载命令>：AUR、Homebrew 只有最新版，--version 要先卸载这一份，再走发行包。
only_latest() {
  no_update "$1" "$2" "如果要安装 ${WANT}，请先卸载现在的版本：" "To install $WANT, first remove the current version:" "$3"
}

aur_install() {
  detect_target; DEL=""
  have=$(aur_installed)
  [ -z "$have" ] || say_update
  [ -z "$WANT" ] || only_latest "AUR 上只有最新版，不能指定版本" "the AUR has only the latest; --version is not possible" "sudo pacman -R $(pac_names "$(aur_name)")"
  header "$(t "AUR 的 ${AUR_PKG}，用 makepkg 打包、pacman 安装" "$AUR_PKG from the AUR, built by makepkg, installed by pacman")"
  need_fetch
  [ -n "$tmp" ] || new_tmp
  step "$(t "查询 AUR" "Query the AUR")"
  net_next "https://aur.archlinux.org"
  fetch "https://aur.archlinux.org/rpc/v5/info?arg[]=$AUR_PKG" "$tmp/info.json" || die "无法连接 AUR" "could not reach the AUR"
  latest=$(sed -n 's/.*"Version":"\([^"]*\)".*/\1/p' "$tmp/info.json")
  clean "$latest" || die "AUR 上找不到 $AUR_PKG" "$AUR_PKG was not found on the AUR"
  step_clear
  # /usr 只读时 pacman 换不了文件，却照样记成了新版：照程序自己说的算。
  if [ -n "$have" ] && v=$(ver_of "${mine:-/usr/bin/litemiyu}" | sed 's/-rc\./rc/') && [ -n "$v" ] && [ "$v" != "${have%-*}" ]; then have="$v-0"; fi
  if [ -n "$have" ] && newer "${have%-*}" "${latest%-*}"; then version_line "" "${have%-*}"; else version_line "${have%-*}" "${latest%-*}"; fi
  # 发行版页面上的包和它同名，可能比 AUR 上的新，不换回去。
  if [ "$AGAIN" = 0 ] && [ "$(aur_name)" = "$AUR_PKG" ] && { [ "$have" = "$latest" ] || newer "${have%-*}" "${latest%-*}"; }; then
    conclude ok "已经是最新版：$(named "${have%-*}")（pacman 包 ${AUR_PKG}）" "Already up to date: $(named "${have%-*}") (pacman package $AUR_PKG)"
    after_install "$(command -v litemiyu 2>/dev/null || echo /usr/bin/litemiyu)"
    exit 0
  fi
  if [ -n "$have" ]; then KIND=aur; PKG=$(aur_name); pinned; fi
  plan 1 "makepkg -si" "makepkg -si"
  step "$(t "下载打包文件" "Download the packaging files")"
  fetch "https://aur.archlinux.org/cgit/aur.git/snapshot/$AUR_PKG.tar.gz" "$tmp/aur.tar.gz" || die "无法下载 PKGBUILD" "could not download the PKGBUILD"
  NEXT_ZH=""; NEXT_EN=""
  run tar -xzf "$tmp/aur.tar.gz" -C "$tmp" || die "无法解压 AUR 的打包文件" "could not unpack the AUR snapshot"
  ok
  # 打包文件的下载地址有缓存，刚发新版的几分钟里拿到的可能还是上一版：装的是哪一版以拿到的这一份为准。
  srcinfo="$tmp/$AUR_PKG/.SRCINFO"
  got="$(sed -n 's/^[[:space:]]*pkgver = //p' "$srcinfo" 2>/dev/null | head -n 1)-$(sed -n 's/^[[:space:]]*pkgrel = //p' "$srcinfo" 2>/dev/null | head -n 1)"
  if [ "$got" != "$latest" ] && clean "$got"; then
    if [ "$have" = "$got" ]; then
      conclude note "没有更新：AUR 上已经有 ${latest%-*}，但是它的打包文件还在同步" "Not updated: the AUR already lists ${latest%-*}, but its packaging files are still syncing"
      hint_cmd "现在安装的是 ${have%-*}。请过几分钟再运行一次：" "${have%-*} is installed for now. Run this again in a few minutes:" "$(again "$(same_args)")"
      exit 0
    fi
    msg "  （AUR 的打包文件还是 ${got%-*}，装的是这一版）" "  (the AUR packaging files are still at ${got%-*}; installing that)"
    latest="$got"
  fi
  step "$(t "用 makepkg 打包" "Build the package with makepkg")"
  run_in "$tmp/$AUR_PKG" makepkg -s --noconfirm || die "makepkg 打包失败" "makepkg failed to build the package"
  # makepkg -si 装的就是 --packagelist 列的这几个包：拆成打包、装包两步，sudo 问密码时屏幕上不夹着 makepkg 的输出。
  pkgs=$(cd "$tmp/$AUR_PKG" && makepkg --packagelist 2>>"$LOG") || die "makepkg 没有列出打好的包" "makepkg did not list the built package"
  set --
  for f in $pkgs; do
    if [ -f "$f" ]; then set -- "$@" "$f"; fi
  done
  [ $# -gt 0 ] || die "makepkg 没有打出包" "makepkg did not produce a package"
  ok
  not_taken /usr/bin
  KIND=aur; PKG="$AUR_PKG"; mine="${mine:-/usr/bin/litemiyu}"
  mark
  pac_put "$(t "用 pacman 安装" "Install with pacman")" "$@" || not_updated "pacman 没有完成安装" "pacman did not finish the installation"
  ok
  prog=$(pacman -Qlq "$AUR_PKG" 2>/dev/null | grep '/bin/litemiyu$' | head -n 1 || true)
  try_run "${prog:-/usr/bin/litemiyu}"
  rm -f "$RESUME"
  landed "${prog:-/usr/bin/litemiyu}" "${latest%-*}"
  if [ -n "$have" ]; then
    conclude ok "已更新：${have%-*} $TO ${latest%-*}（pacman 包 ${AUR_PKG}）" "Updated: ${have%-*} $TO ${latest%-*} (pacman package $AUR_PKG)"
  else
    conclude ok "安装成功：$(named "${latest%-*}")（pacman 包 ${AUR_PKG}）" "Installed: $(named "${latest%-*}") (pacman package $AUR_PKG)"
  fi
  printf '\n'
  done_hint "${prog:-/usr/bin/litemiyu}" "${latest%-*}" "${have%-*}"
  after_install "${prog:-/usr/bin/litemiyu}"
}

# first_do <中文说明> <英文说明> <命令>：失败的结尾里，再运行以前要先做的一件事。
FIRST=0
first_do() {
  FIRST=1; FAIL_HINT="$(hint_cmd "$1" "$2" "$3")
$(hint_cmd "然后再运行一次：" "Then run this again:" "$(again "$(same_args)")")"
}
# brew_run <命令…>。下载的文件坏了时 brew 一直用缓存里的那一份，要人删掉它；路径在它自己的输出里（brew --cache 不肯读没有信任过的 tap）。
brew_run() {
  KIND=brew; PKG=""; mine="$prog"; mark
  whole sh -c "$WHOLE_SH" "$tmp" "$@" && return 0
  bad=$(sed -n 's/^ *File: //p' "$LOG" | tail -n 1)
  if [ -f "$bad" ]; then first_do "下载的文件已经损坏，请先删除它：" "The downloaded file is damaged; delete it first:" "rm $(show_path "$bad")"; fi
  return 1
}
# brew_look：只刷新自己的这一个 tap，查最新的版本，放进 latest（查不到的空着）。合不上的（人改过、换过分支）stale=1。
brew_look() {
  tap=$(brew --repository "${BREW_FORMULA%/*}" 2>/dev/null || true)
  if [ -d "$tap/.git" ] && command -v git >/dev/null 2>&1; then
    net_next "https://github.com"
    run git -C "$tap" fetch -q origin </dev/null || die "无法更新 Homebrew 的 ${BREW_FORMULA%/*}" "could not refresh the Homebrew tap ${BREW_FORMULA%/*}"
    NEXT_ZH=""; NEXT_EN=""
    run git -C "$tap" merge -q --ff-only '@{u}' </dev/null || stale=1
    latest=$(git -C "$tap" show origin/HEAD:Formula/mi-agent.rb 2>/dev/null |
      awk -F '"' '/^ *version "/ { v = $2 } /^ *revision [0-9]/ { split($0, r, " "); v = v "_" r[2] } END { print v }')
    clean "${latest%_*}" || latest=""
  else stale=1; latest=$(latest_version 2>/dev/null; printf '%s' "$LATEST") || latest=""; fi
}
# tap_stuck <装着的版本>：tap 更新不了，说明怎样重新下载。
# 不用 brew untap：它会先卸载装着的配方，再删掉里面的文件。装着配方时重新 brew tap 又会检查它在每一种系统上的写法，过不了。
tap_stuck() {
  no_update "Homebrew 无法更新 ${BREW_FORMULA%/*}，仍然是 $(named "$1")" "Homebrew could not refresh ${BREW_FORMULA%/*}; it is still $(named "$1")" \
    "请重新下载这个 tap，原来的文件会移动到 ~/homebrew-tap.bak：" "Download the tap again; its files are moved to ~/homebrew-tap.bak:" "mv $(shq "$tap") ~/homebrew-tap.bak && git clone https://github.com/${BREW_FORMULA%%/*}/homebrew-tap $(shq "$tap")"
}
brew_install() {
  detect_target; DEL=""; have=""; stale=0; latest=""; LATEST=""
  [ -n "$tmp" ] || new_tmp
  prefix=$(brew --prefix 2>/dev/null || true); prefix="${prefix:-/opt/homebrew}"; prog="$prefix/bin/litemiyu"
  if brew_installed; then have=$(brew_version); say_update; fi
  [ -z "$WANT" ] || only_latest "Homebrew 只装最新版，不能指定版本" "Homebrew installs only the latest; --version is not possible" "$(brew_rm)"
  header "$(t "Homebrew（${BREW_FORMULA}）" "Homebrew ($BREW_FORMULA)")"
  # 装、更新都写全名：Homebrew 6 起，短名碰到没有信任过的 tap 会拒绝。
  if [ -z "$have" ]; then
    field "版本" "Version" "$(t "Homebrew 上的最新版" "the latest on Homebrew")"
    field "命令" "Command" "brew install $BREW_FORMULA"; printf '\n'
    not_taken "$prefix/bin"
    step "$(t "用 Homebrew 安装" "Install with Homebrew")"
    brew_run brew install "$BREW_FORMULA" || not_updated "brew install 没有成功" "brew install failed"
    ok
  else
    step "$(t "查询 Homebrew" "Query Homebrew")"; brew_look; step_clear
    version_line "$have" "${latest:-$(t "Homebrew 上的最新版" "the latest on Homebrew")}"
    if [ "$have" != "$latest" ]; then
      # brew pin 固定住的先看：跟着配方改名时，4.6 不理会它，照样更新。配方改名以后，brew unpin 只认新的名字，去不掉旧的记号，要删掉它。
      p=$(brew_name); at="$prefix/var/homebrew/pinned/$p"
      if [ -n "$(brew list --pinned "$p" 2>/dev/null)" ]; then
        if [ "$p" != litemiyu ]; then held "$p" "brew pin" "brew unpin $p"; else held "$p" "brew pin" "rm $(show_path "$at")"; fi
      fi
      not_taken "$prefix/bin"
      # brew 自己的自动更新会更新人家全部的 tap，平常关掉它。自己的 tap 合不上时只能靠它：它会替人存好改动。
      # 连不上网时它只警告，所以取得到才走到这里。
      set -- env HOMEBREW_NO_AUTO_UPDATE=1 brew upgrade "$BREW_FORMULA"
      [ "$stale" = 0 ] || set -- env -u HOMEBREW_NO_AUTO_UPDATE HOMEBREW_AUTO_UPDATE_SECS=1 brew upgrade "$BREW_FORMULA"
      field "命令" "Command" "$*"
      [ "$stale" = 0 ] || msg "          （无法只更新 ${BREW_FORMULA%/*}，这条命令会更新所有的 tap）" "           (could not refresh only ${BREW_FORMULA%/*}; this updates every tap)"
      printf '\n'
      step "$(t "用 Homebrew 更新" "Update with Homebrew")"
      stash=$(tap_stash); st=0
      brew_run "$@" || st=$?
      # 上一次断在换链接的：新的装好了，只是旧的一份留下的链接挡着，下面再建立。不看记号：只有 brew 被结束的那一次，旧命令还能用，记号已经删了。
      if [ "$st" != 0 ] && [ -L "$prog" ] && [ ! -e "$prog" ] && [ "$(brew_version)" = "$latest" ]; then st=0; AGAIN=1; fi
      if [ "$st" = 0 ]; then ok; else step_failed; fi
      if [ "$(tap_stash)" != "$stash" ]; then
        hint_cmd "Homebrew 把 ${BREW_FORMULA%/*} 里没有提交的改动存进了 git stash，查看：" "Homebrew put the uncommitted changes in ${BREW_FORMULA%/*} into git stash; to see them:" "git -C $(shq "$tap") stash list"
      fi
      if [ "$st" != 0 ]; then
        # 自己的 tap 停在改名以前，里面没有新的配方。
        [ "$stale" = 0 ] || [ -f "$tap/Formula/${BREW_FORMULA##*/}.rb" ] || { rm -f "$RESUME"; tap_stuck "$have"; }
        not_updated "brew upgrade 没有成功" "brew upgrade failed"
      fi
    else printf '\n'; fi
  fi
  new=$(brew_version)
  # 上一次断在换链接的：再更新一次它不补，要另外建立。人自己 brew unlink 的不替他建。
  if [ ! -e "$prog" ] && [ "$AGAIN" = 1 ]; then
    step "$(t "建立命令" "Create the commands")"
    # 旧的一份已经清理掉了，指着它的链接还在，brew 不替换。
    for c in mi mi-config mi-mcp litemiyu; do
      c="$prefix/bin/$c"
      if [ -L "$c" ] && [ ! -e "$c" ]; then case "$(readlink "$c")" in */Cellar/mi-agent/* | */Cellar/litemiyu/*) rm -f "$c" ;; esac; fi
    done
    if run brew link "$(brew_name)" </dev/null; then ok; else step_failed; fi
  fi
  if [ ! -e "$prog" ]; then
    first_do "请先建立链接：" "Link it first:" "brew link $(brew_name)"
    die "Homebrew 没有建立命令 $(tilde "$prog")" "Homebrew has not linked $(tilde "$prog")"
  fi
  try_run "$prog"
  rm -f "$RESUME"
  landed "$prog" "$new"
  if [ -n "$have" ] && [ "$have" = "$new" ]; then
    [ "$have" = "$latest" ] || [ "$stale$latest" = 0 ] || tap_stuck "$new"
    conclude ok "已经是最新版：$(named "$new")（Homebrew）" "Already up to date: $(named "$new") (Homebrew)"
  else
    if [ -n "$have" ]; then conclude ok "已更新：$have $TO ${new}（Homebrew）" "Updated: $have $TO $new (Homebrew)"
    else conclude ok "安装成功：$(named "$new")（Homebrew）" "Installed: $(named "$new") (Homebrew)"; fi
    printf '\n'
    done_hint "$prog" "$new" "$have"
  fi
  after_install "$prog"
}

# PATH 里没有 BIN_DIR 的，在 shell 的配置文件里加一段带首尾标记的（fish 单独放一个文件）。卸载时不去掉。
# root 运行的不改任何配置文件（用 sudo 时 HOME 可能是原来那个用户的），只印出加进 PATH 的那一条。
path_marked() { grep -qF -e "$MARK_BEGIN" -e "$WAS_MARK_BEGIN" "$1" 2>/dev/null; }
add_to_path() {
  case ":$PATH:" in *":$BIN_DIR:"*) return 0 ;; esac
  if [ "$MODIFY_PATH" != 1 ] || [ "$AS_ROOT" = 1 ]; then PATH_STATE=manual; return 0; fi
  rc_file
  file="$rc"
  wrote=1
  if [ "$shell_name" = fish ]; then
    { mkdir -p "$(dirname "$file")" && printf '%s\nfish_add_path -g %s\n%s\n' "$MARK_BEGIN" "$BIN_DIR" "$MARK_END" >"$file"; } 2>>"$LOG" || RC_FAILED=1
  else
    if path_marked "$file"; then
      wrote=0   # 以前加过了（这个终端是加之前开的）：不再印一步
    else
      # shellcheck disable=SC2016 # 写进配置文件的就是字面的 $PATH
      { printf '\n%s\nexport PATH="%s:$PATH"\n%s\n' "$MARK_BEGIN" "$BIN_DIR" "$MARK_END" >>"$file"; } 2>>"$LOG" || RC_FAILED=1
    fi
  fi
  if [ "$RC_FAILED" = 1 ]; then PATH_STATE=manual; return 0; fi
  PATH_STATE=added
  if [ "$wrote" = 1 ]; then
    tb=$(tilde "$BIN_DIR"); tf=$(tilde "$file")
    ok "$(t "把 $tb 加进 PATH（${tf}）" "Add $tb to PATH ($tf)")"
  fi
}

# into_lib <命令>：是不是指到这个脚本装的程序的链接。drop_link：是才删。
into_lib() { case "$(readlink "$1" 2>/dev/null)" in "$LIB_DIR"/* | "${WAS_LIB:-$LIB_DIR}"/*) ;; *) return 1 ;; esac; }
drop_link() { ! into_lib "$1" || rm -f "$1"; }

# new_dirs：安装时要新建的目录，一行一个，里层的在前。sweep_dirs：没有装成的，把其中空的收掉；原来就有的不动。
new_dirs() { for d in "$LIB_DIR/releases" "$BIN_DIR"; do while [ ! -e "$d" ]; do printf '%s\n' "$d"; d=$(dirname "$d"); done; done; }
sweep_dirs() { printf '%s\n' "$made" | while IFS= read -r d; do rmdir "$d" 2>/dev/null || true; done; }

# ours <命令>：这个链接是不是安装脚本建立的，装在别的位置的（MI_AGENT_LIB_DIR 换过、家目录搬过）也算。都是 <程序目录>/current/<命令名>，
# 那个目录里有收据或者 releases/ 里的程序。程序目录已经删掉的，看不到里面，只照这个样子认。
ours() {
  to=$(readlink "$1") || return 1
  case "$to" in "$LIB_DIR"/* | "${WAS_LIB:-$LIB_DIR}"/*) return 0 ;; /*/current/"${1##*/}") ;; *) return 1 ;; esac
  to="${to%/current/*}"
  [ -d "$to" ] || return 0
  [ -f "$to/receipt" ] && grep -q -e '^release=litemiyu-' -e '^release=mi-agent-' "$to/receipt" 2>/dev/null && return 0
  for r in "$to"/releases/litemiyu-* "$to"/releases/mi-agent-*; do [ ! -d "$r" ] || return 0; done
  return 1
}

# abs_dirs：换了位置的，要写绝对路径：命令是指到那里的链接。
abs_dirs() {
  for v in MI_AGENT_BIN_DIR MI_AGENT_LIB_DIR; do
    eval "d=\${$v:-/}"
    case "$d" in /*) ;; *) refuse "$v 应为绝对路径" "$v must be an absolute path" ;; esac
  done
}

# spare <文件>：改名移走用的、还没有的 .bak 名字，放进 bak，不盖掉以前留的。
spare() {
  bak="$1.bak"; n=1
  while [ -e "$bak" ] || [ -L "$bak" ]; do n=$((n + 1)); bak="$1.bak$n"; done
}

# get_release <文件名>：把 $version 这一版的这个文件从发行版页面下载到 $tmp，核对校验和。
get_release() {
  base="$RELEASES/download/v$version"
  step "$(t "下载 $1" "Download $1")"
  net_next "https://github.com"
  if [ -n "$WANT" ]; then
    # 指定的版本下载不了，多半是版本号写错了：指到列着所有版本的页面。
    FAIL_HINT="$(hint_cmd "请确认发行版页面上有 ${WANT} 这一版：" "Check that $WANT is listed on the releases page:" "$RELEASES")
$(hint_cmd "如果版本号正确，请确认这台机器能打开 https://github.com，然后再运行一次：" \
           "If the version is right, check that this machine can reach https://github.com, then run this again:" "$(again "$(same_args)")")"
  fi
  fetch "$base/$1" "$tmp/$1" || die "无法下载 $1" "could not download $1"
  FAIL_HINT=""
  bytes=$(wc -c <"$tmp/$1" | tr -d ' ')
  size=$(awk -v b="$bytes" 'BEGIN { if (b >= 1048576) printf "%.1f MB", b / 1048576; else if (b >= 1024) printf "%.0f kB", b / 1024; else printf "%d B", b }')
  ok "$(t "下载 $1（${size}）" "Download $1 ($size)")"

  step "$(t "核对校验和" "Verify the checksum")"
  fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || die "无法下载校验文件" "could not download SHA256SUMS"
  NEXT_ZH=""; NEXT_EN=""
  want_sum=$(awk -v f="$1" '$2 == f || $2 == "*" f {print $1}' "$tmp/SHA256SUMS")
  [ -n "$want_sum" ] || die "校验文件里没有 $1" "$1 is not listed in SHA256SUMS"
  NEXT_ZH="下载的文件可能不完整，请再运行一次：" NEXT_EN="The download may be incomplete; run this again:"
  [ "$(sha256_of "$tmp/$1")" = "$want_sum" ] || die "下载的文件和校验和不一致" "the download does not match its checksum"
  NEXT_ZH=""; NEXT_EN=""
  ok
}

# COMMANDS：这个脚本建立过的命令，新的在前。link_all <程序目录>：里面有的都建立，没有的（换了名字、装回了旧版）去掉。先建再去，
# 断在哪里都至少有一个能用。mi 是别人的不动它。建了新的 LINKED=1。
COMMANDS="mi mi-config mi-mcp litemiyu litemiyu-config litemiyu-mcp"
link_all() {
  LINKED=0
  for cmd in $COMMANDS; do
    if [ ! -x "$1/current/$cmd" ] || [ "$(readlink "$BIN_DIR/$cmd" 2>/dev/null)" = "$1/current/$cmd" ]; then continue; fi
    if there "$BIN_DIR/$cmd" && ! ours "$BIN_DIR/$cmd"; then continue; fi
    # 改名放上去是一下子的事，没有两边都不在的时候。
    { ln -sfn "$1/current/$cmd" "$BIN_DIR/$cmd.new" && mv -f "$BIN_DIR/$cmd.new" "$BIN_DIR/$cmd"; } 2>>"$LOG" ||
      die "无法建立命令 $(tilde "$BIN_DIR")/$cmd" "could not create $(tilde "$BIN_DIR")/$cmd"
    LINKED=1
  done
  for cmd in $COMMANDS; do [ -x "$1/current/$cmd" ] || drop_link "$BIN_DIR/$cmd"; done
}
# clear_lib <程序目录>：只删自己放的。换过位置的，目录里可能有别的东西。
clear_lib() {
  for dir in "$1"/releases/litemiyu-* "$1"/releases/mi-agent-*; do rm -rf "$dir"; done
  rm -f "$1/current" "$1/receipt" "$1/receipt.new"
  rmdir "$1/releases" "$1" 2>/dev/null || true
}
# sweep_lib <程序目录>：断在刚建好、刚删空的时候，只剩空目录的收掉。里面有东西的 rmdir 不删。
sweep_lib() {
  if [ ! -d "$1" ] || there "$1/current"; then return 1; fi
  rmdir "$1/releases" 2>/dev/null || true
  rmdir "$1" 2>/dev/null
}
# drop_was：已经换到新的目录了，以前的那一份不要了。
drop_was() {
  if [ -z "$WAS_LIB" ] || [ ! -f "$LIB_DIR/receipt" ]; then return 0; fi
  if [ -f "$WAS_LIB/receipt" ] || placed "$WAS_LIB"; then clear_lib "$WAS_LIB"
  else rmdir "$WAS_LIB/releases" "$WAS_LIB" 2>/dev/null || true; fi   # 上一次删到只剩空目录的
}

local_install() {
  abs_dirs
  if [ ! -f "$LIB_DIR/receipt" ] && ! placed "$LIB_DIR" && { [ -e "$LIB_DIR/current" ] || [ -L "$LIB_DIR/current" ]; }; then
    { refuse_line "$(tilde "$LIB_DIR")/current 已经存在，而且不是这个脚本建立的" "$(tilde "$LIB_DIR")/current exists and was not created by this script"
      msg "  请将 MI_AGENT_LIB_DIR 改为另一个目录，然后再运行一次。" "  Set MI_AGENT_LIB_DIR to another directory, then run this again."; } >&2
    exit 1
  fi
  # 名字被占的停下。装着的照样更新：只有 mi 被占时不建立它，命令 litemiyu 照样能用。
  if [ -f "$RECEIPT" ] || placed "$HAVE_LIB"; then list="litemiyu"; else list="mi mi-config mi-mcp litemiyu"; fi
  for cmd in $list; do
    if [ -L "$BIN_DIR/$cmd" ]; then ! ours "$BIN_DIR/$cmd" || continue
    else [ -e "$BIN_DIR/$cmd" ] || continue; fi
    {
      refuse_line "$(tilde "$BIN_DIR")/$cmd 已经存在，而且不是这个脚本安装的" "$(tilde "$BIN_DIR")/$cmd exists and was not installed by this script"
      if [ -L "$BIN_DIR/$cmd" ]; then
        to=$(readlink "$BIN_DIR/$cmd")
        msg "  它是一个符号链接，指向 $(tilde "$to")" "  It is a symbolic link to $(tilde "$to")"
      fi
      spare "$BIN_DIR/$cmd"
      hint_cmd "请先把它改名移走，例如改成 ${bak##*/}：" "Move it out of the way first, for example to ${bak##*/}:" \
               "mv $(show_path "$BIN_DIR/$cmd") $(show_path "$bak")"
      hint_cmd "再运行一次：" "Then run this again:" "$(again "$(same_args)")"
    } >&2
    exit 1
  done
  detect_target
  # shellcheck disable=SC2088 # 只是印出来的字
  if [ -n "$MI_AGENT_BIN_DIR$MI_AGENT_LIB_DIR" ]; then where=$(tilde "$LIB_DIR")
  elif [ "$AS_ROOT" = 1 ]; then where="/usr/local"
  else where="~/.local"; fi
  header "$(t "下载发行包，安装到 ${where}" "release archive, installed into $where")"
  current=$(receipt_get version)
  pick_version
  version_line "$current" "$version"
  names "$version"
  name="$ART-$version-$TARGET"
  # 版本相同、但装着的是别的平台的包（在 Termux 里装过 Linux 的包）的，照样换成这台机器的包；换到一半断开、current 已经指着另一版的也是。
  if [ "$current" = "$version" ] && [ "$(receipt_get release) $(readlink "$HAVE_LIB/current")" = "$name releases/$name" ] &&
     [ -x "$HAVE_LIB/current/$CMD" ]; then
    link_all "$HAVE_LIB"; drop_was
    conclude ok "$(same_ver)：$(named "$version")" "$(same_ver): $(named "$version")"
    if [ "$LINKED" = 1 ]; then use_of "$BIN_DIR/litemiyu"; msg "  已补上缺少的命令，可以使用 ${USE}。" "  The missing commands were added; you can use $USE."; fi
    after_install "$HAVE_LIB/current/litemiyu"
    exit 0
  fi
  need_fetch
  need_sha
  printf '\n'

  new_tmp
  get_release "$name.tar.gz"

  step "$(t "安装到 $(tilde "$LIB_DIR")" "Install into $(tilde "$LIB_DIR")")"
  # root 解包时 tar 默认照包里记的属主改文件的属主（发行包是打包那台机器上的普通用户）：-o 一律归 root。
  if [ "$AS_ROOT" = 1 ]; then untar=-xzof; else untar=-xzf; fi
  run tar "$untar" "$tmp/$name.tar.gz" -C "$tmp" || die "无法解压下载的压缩包" "could not unpack the download"
  # 临时目录可能不许运行程序（noexec），那里的文件都不算可执行：放好以后再试。
  for cmd in $CMD $(if [ "$CMD" = mi ]; then echo mi-config mi-mcp litemiyu; fi); do
    [ -f "$tmp/$name/$cmd" ] || die "压缩包里没有 $cmd" "the archive has no $cmd"
  done
  # 先在旁边放好、落盘，再换：磁盘满了、断电，装着的那一版都还是好的（同一版重新安装也是）。
  new="$LIB_DIR/releases/$name.new"; made=$(new_dirs)
  { mkdir -p "$LIB_DIR/releases" "$BIN_DIR" && rm -rf "$new" && mv "$tmp/$name" "$new" && sync; } 2>>"$LOG" ||
    { rm -rf "$new"; sweep_dirs; die "无法将程序放入 $(tilde "$LIB_DIR")" "could not put the program into $(tilde "$LIB_DIR")"; }
  if ! run "$new/$CMD" --version </dev/null || [ -n "$(bad_part "$new/$CMD")" ]; then
    rm -rf "$new"; sweep_dirs
    # 再运行一次也一样运行不了，不印再运行的命令。
    [ -n "$current" ] || { FAIL_HINT=$(hint_cmd "请确认发行版页面上有适合这台机器的版本：" "Check the releases page for a version that suits this machine:" "$RELEASES")
      die "程序无法在这台机器上运行" "the program does not run on this machine"; }
    die "新的版本无法在这台机器上运行，仍然使用原来的版本" "the new version does not run on this machine; the installed one is kept"
  fi
  CHANGED=1
  {
    rm -rf "$LIB_DIR/releases/$name" &&
      mv "$new" "$LIB_DIR/releases/$name" &&
      ln -sfn "releases/$name" "$LIB_DIR/current"
  } 2>>"$LOG" || die "无法将程序放入 $(tilde "$LIB_DIR")" "could not put the program into $(tilde "$LIB_DIR")"
  ok

  cmd=$CMD; ! there "$BIN_DIR/$CMD" || ours "$BIN_DIR/$CMD" || cmd=litemiyu
  step "$(t "建立命令 $(tilde "$BIN_DIR")/$cmd" "Create the command $(tilde "$BIN_DIR")/$cmd")"
  link_all "$LIB_DIR"

  # 留着正在用的和上一版，更早的删掉。
  previous=$(receipt_get release)
  for dir in "$LIB_DIR"/releases/litemiyu-* "$LIB_DIR"/releases/mi-agent-*; do
    keep="${dir##*/}"
    [ "$keep" = "$name" ] || [ "$keep" = "$previous" ] || rm -rf "$dir"
  done

  ok
  # 收据最后写：有了它，再运行时就说已经装好，前面断在哪里都不再补。以前的目录在它以后删。
  add_to_path
  RECEIPT="$LIB_DIR/receipt"
  { printf 'version=%s\nrelease=%s\nbin=%s\n' "$version" "$name" "$BIN_DIR/litemiyu" >"$RECEIPT.new" && mv "$RECEIPT.new" "$RECEIPT"; } 2>>"$LOG" ||
    die "无法写入 $(tilde "$RECEIPT")" "could not write $(tilde "$RECEIPT")"
  HAVE_LIB="$LIB_DIR"; drop_was
  try_run "$BIN_DIR/litemiyu"
  landed "$BIN_DIR/litemiyu" "$version"

  if [ "$current" = "$version" ]; then
    conclude ok "已重新安装：$(named "$version")（${TARGET}）" "Reinstalled: $(named "$version") ($TARGET)"
  elif [ -n "$current" ]; then
    conclude ok "已更新：$current $TO $version" "Updated: $current $TO $version"
  else
    conclude ok "安装成功：$(named "$version")" "Installed: $(named "$version")"
  fi
  printf '\n'
  done_hint "$BIN_DIR/litemiyu" "$version" "$current"
  after_install "$BIN_DIR/litemiyu"
}

# not_updated：包管理器没有做成。说清楚原来的还能不能用；不能用的留着记号，再运行时照原来的方式接着装。
not_updated() {
  if [ -z "$have" ] && [ ! -e "$mine" ]; then die "$1" "$2"; fi
  if [ -n "$have" ] && v=${have%_*} && [ "$(ver_of "$mine")" = "${v%-[0-9]*}" ]; then
    rm -f "$RESUME"
    [ "$FIRST" = 0 ] || die "$1" "$2"
    FAIL_HINT=$(t "  仍然是原来的 ${have}，可以继续使用。" "  $have is still in place and works.")
  elif [ "$FIRST" = 1 ]; then die "$1" "$2"
  else FAIL_HINT=$(t "  原来的程序现在无法运行，请重新运行，继续完成更新。" "  The program cannot run now; run this again to finish the update."); fi
  FAIL_HINT="$FAIL_HINT
$(hint_cmd "出错的原因在上面最后的输出里，解决以后再运行一次：" "The cause is in the last output above. Once it is fixed, run this again:" "$(again "$(same_args)")")"
  die "$1" "$2"
}
# newer <甲> <乙>：版本甲比乙新。预发布的（-rc.N）排在同一版的前面。
newer() {
  awk -v a="$1" -v b="$2" 'function k(v, s) { split(v, s, /[.-]/); return sprintf("%05d%05d%05d%05d", s[1], s[2], s[3], s[4] == "rc" ? s[5] : 99999) }
    BEGIN { exit !(k(a) > k(b)) }'
}
# plan <要用 root: 0|1> <命令> [<带 sudo 的命令，不是在前面加 sudo 的才写>]：开头那一块的最后一行。要输入密码而没有终端的在这里停下。
plan() {
  need_root=$1
  if [ "$AS_ROOT" = 1 ]; then need_root=0; fi
  if [ "$need_root" = 1 ] && command -v sudo >/dev/null 2>&1; then field "命令" "Command" "${3:-sudo $2}"; else field "命令" "Command" "$2"; fi
  if [ "$need_root" = 1 ] && ! sudo -n true >/dev/null 2>&1 && ! (exec </dev/tty) 2>/dev/null; then
    no_update "需要 root 的密码，但是没有可以输入的终端" "the root password is needed, but there is no terminal to type it on"
  fi
  printf '\n'
}
# mark：要动装着的包了，记下来，断在中途时照它接着做。
mark() {
  CHANGED=1; RESUME=$NOW_RESUME   # 接着旧脚本的断点做的，从这里起是这一版的
  { mkdir -p "${RESUME%/*}" && printf '%s\n' "$KIND" "${PKG:-}" "${NPM_AT:-}" "${mine:-}" >"$RESUME" && rm -f "$WAS_RESUME"; } 2>>"$LOG" || true
}
# change <要用 root: 0|1> <这一步的文字> <命令…>
change() {
  as=$1; label="$2"; shift 2
  mark
  if [ "$as" = 1 ]; then as_root "$label" "$@"; else step "$label"; run "$@" </dev/null; fi
}

# held <包> <用什么固定的> <取消的命令>
held() { no_update "$1 用 $2 固定住了" "$1 is held by $2" "如果要更新，请先取消固定：" "To update it, release it first:" "$3"; }
# pinned：人把这个包固定在现在的版本的，不更新。dpkg -i、rpm -U、pacman -U --noconfirm 都不管这个，要自己问。
pinned() {
  case "$KIND" in
    deb) [ "$(dpkg-query -W -f='${db:Status-Want}' "$PKG" 2>/dev/null)" != hold ] || held "$PKG" "apt-mark hold" "sudo apt-mark unhold $PKG" ;;
    rpm)
      ! zypper -n locks 2>/dev/null </dev/null | grep -qw "$PKG" || held "$PKG" "zypper addlock" "sudo zypper removelock $PKG"
      ! dnf -q -C versionlock list 2>/dev/null </dev/null | grep -qw "$PKG" || held "$PKG" "dnf versionlock" "sudo dnf versionlock delete $PKG" ;;
    *) ! pacman-conf IgnorePkg 2>/dev/null | grep -qxF "$PKG" || held "$PKG" "IgnorePkg" "sudoedit /etc/pacman.conf" ;;
  esac
}
# 发行版页面上的包：deb、rpm、pacman。都没有依赖，不用软件源。包名：以前的都是 litemiyu，现在的是 mi-agent，pacman 的是 mi-agent-bin。
update_package() {
  arch="${TARGET#linux-}"; at="$version"
  case "$KIND $arch" in
    "deb x86_64") arch=amd64 ;; "deb aarch64") arch=arm64 ;; *" loongarch64") if [ "$KIND" != rpm ]; then arch=loong64; fi ;;
  esac
  case "$KIND" in
    deb) f="${ART}_$at-1_$arch.deb"; set -- dpkg -i ;;
    # 包没有签名，新的 rpm 不肯装；文件已经照校验和核对过。
    rpm) f="$ART-$at-1.$arch.rpm"; set -- rpm -U --nosignature --replacepkgs
         [ -z "$WANT" ] || set -- "$@" --oldpackage ;;
    *) if [ "$ART" = mi-agent ]; then p="$AUR_PKG"; else p=litemiyu; fi
       f="$p-$(printf '%s' "$at" | sed 's/-rc\./rc/')-1-$arch.pkg.tar.zst"; set -- pacman -U --noconfirm --ask 4 ;;
  esac
  if [ "$KIND" = rpm ] && [ -e /run/ostree-booted ]; then
    no_update "这个系统的程序由 rpm-ostree 管理" "programs on this system are managed by rpm-ostree" \
      "请运行以下命令更新，然后重新启动电脑：" "Update with this command, then restart the computer:" \
      "sudo rpm-ostree uninstall $PKG --install $RELEASES/download/v$version/$f"
  fi
  pinned
  plan 1 "$* $f"
  need_sha
  get_release "$f"
  [ "$ART" = litemiyu ] || not_taken "$(dirname "$(canon "$mine")")"   # $mine 可能是人自己放的链接
  label=$(t "用 $1 安装" "Install with $1")
  case "$KIND" in
    pacman | aur) mark; pac_put "$label" "$tmp/$f" ;;
    # 断在换包中途的，再装时第一次会在旧命令那个链接上失败，第二次才成。
    rpm) [ "$AGAIN" = 0 ] || set -- sh -c '"$@" || "$@"' rpm "$@"
         change "$need_root" "$label" "$@" "$tmp/$f" ;;
    *) change "$need_root" "$label" "$@" "$tmp/$f" ;;
  esac || not_updated "$KIND 包没有装好" "the $KIND package was not installed"
  ok
}

# npm、pnpm、yarn、bun：用装它的那一个，装回同一个地方。安装脚本允不允许运行照各自的设置，不替人改：不运行时命令由 Node.js 启动，照样能用。
update_js() {
  case "$TARGET" in
    linux-x86_64) cpu=linux-x64 ;; linux-aarch64) cpu=linux-arm64 ;; macos-aarch64) cpu=darwin-arm64 ;;
    *) no_update "npm 上没有适合这台机器的包（${TARGET}）" "npm has no package for this machine ($TARGET)" ;;
  esac
  # 当前目录里的 package.json、.npmrc 会改变它们的做法；一个都没有，bun pm 又不肯运行。
  { mkdir -p "$tmp/js" && cd "$tmp/js" && echo '{}' >package.json; } 2>>"$LOG" || die "无法写入临时目录" "could not write to the temporary directory"
  tool="$KIND"; root=0
  # 用 root 运行的，缓存、设置不能写进别的用户的家目录，那样他自己的 npm 会没有权限。有 SUDO_USER 时 pnpm 不肯装。
  if [ "$AS_ROOT" = 1 ]; then export npm_config_cache="$tmp/npm"; fi
  if [ "$SUDOED" = 1 ]; then HOME="$ROOT_HOME"; unset SUDO_USER XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME; fi
  if [ "$KIND" = npm ]; then
    PATH="$NPM_AT/bin:$PATH"
    [ -z "$(npm_root)" ] || root=1
  fi
  command -v "$tool" >/dev/null 2>&1 || no_update "找不到 ${tool}，mi 是用它安装的" "$tool was not found; mi was installed with it"
  bin=""
  case "$KIND" in
    npm) bin="$NPM_AT/bin" ;;
    pnpm) bin=$(pnpm bin -g </dev/null 2>>"$LOG") ;;
    yarn) bin=$(yarn global bin </dev/null 2>>"$LOG") ;;
    bun) bin=$(bun pm bin -g </dev/null 2>>"$LOG") ;;
  esac
  # 以前的包叫 litemiyu。换成 mi-agent 分三步，mi 从第一步起一直能用：装新的；卸掉旧的，npm 会把新包的 litemiyu 命令也删掉，pnpm 会让它用不了；
  # 所以再装一次新的。
  was=""; p="$PKG"
  if [ "$ART" = mi-agent ] && [ "$PKG" != mi-agent ]; then was="$PKG"; p=mi-agent; fi
  # 装到别处就多出一份：全局目录不是同一个的不装。
  if [ "$KIND" != npm ] && { [ -z "$bin" ] || [ "$(phys "$bin")" != "$(phys "$(dirname "$mine")")" ]; }; then
    set -- "${tool} 的全局目录不是 $(tilde "$(dirname "$mine")")" "the global directory of $tool is not $(tilde "$(dirname "$mine")")"
    if [ "$AS_ROOT" = 0 ] && [ "$(uid_of "$(dirname "$mine")")" = 0 ]; then
      set -- "$@" "它是用 root 安装的，请用 sudo 运行：" "It was installed as root. Run this with sudo:" "$(run_cmd "$SELF" "$(same_args)" 1)" 1
    fi
    no_update "$@"
  fi
  set -- "$(js_do say "${was:+over}" "$p")"
  if [ -n "$was" ]; then set -- "$1" "$(js_do say rm "$was")" "$1"; [ "$KIND" != npm ] || set -- "$1" "$2" "$(js_do say "" "$p")"; fi
  s=""; for w; do s="$s${s:+ && }$w"; done
  s2=""; for w; do s2="$s2${s2:+ && }$SUDO_ENV$w"; done
  plan "$root" "$s" "$s2"
  # 程序在各平台自己的包里，是可选的依赖：取不到时它们也算装成功，旧的却已经换掉了。两个都取得到才动手。
  new=$p
  step "$(t "查询 $p $version" "Look up $p $version")"
  for p in "$new" "@miyu-agent/$ART-$cpu"; do
    note "$ $tool：$p@$version"
    case "$KIND" in
      npm) run npm cache add "$p@$version" </dev/null ;;
      pnpm) run pnpm store add "$p@$version" </dev/null ;;
      # 没有这一版时它照样把问的版本号印回来，所以看下载地址。
      yarn) case "$(yarn --silent info "$p@$version" dist.tarball </dev/null 2>>"$LOG")" in *"-$version.tgz"*) ;; *) false ;; esac ;;
      # 它没有只下载的命令：先装在临时目录里，文件留在它的缓存里。可选的包下载坏了，它在全局装时不当成失败，命令却不能用了。
      bun) [ "$(bun pm view "$p@$version" version </dev/null 2>>"$LOG")" = "$version" ] && run bun add --ignore-scripts "$p@$version" </dev/null ;;
    esac || {
      NEXT_ZH="新版刚发布时，软件源可能还没有同步。请过一段时间再运行一次："; NEXT_EN="Just after a release the registry may not have it yet. Run this again later:"
      die "${tool} 取不到 $p $version" "$tool could not get $p $version"
    }
  done
  ok
  [ "$ART" = litemiyu ] || not_taken "$bin"
  if [ -n "$was" ] && [ "$need_root" = 1 ] && ! command -v sudo >/dev/null 2>&1; then
    # su 每运行一次都要输入密码，三步合成一次。
    s="$(js_do say over "$new") && { $(js_do say rm "$was") || :; } && $(js_do say "" "$new")"; was=""
    change 1 "$(t "用 $tool 更新" "Update with $tool")" env "PATH=$PATH" "HOME=$ROOT_HOME" sh -c "$s"
  else js_do "$(t "用 $tool 更新" "Update with $tool")" "${was:+over}" "$new"; fi || not_updated "$tool 没有完成更新" "$tool did not finish the update"
  ok
  if [ -n "$was" ]; then
    # 上一次断在中途的，旧的可能已经卸掉了，有的会算失败；命令对不对看下一步以后的试运行。
    js_do "$(t "卸载以前的包 $was" "Remove the old package $was")" rm "$was" || true
    ok
    js_do "$(t "补全命令" "Complete the commands")" "" "$new" || not_updated "$tool 没有完成更新" "$tool did not finish the update"
    ok
  fi
}
# js_do <这一步的文字> <怎样做> <包>：over 是换掉别的包的同名命令，rm 是卸载，空的是装、更新。文字写 say 的只印出命令。
js_do() {
  label="$1"; act="$2"; what="$3"; [ "$act" = rm ] || what="$3@$version"
  case "$KIND $act" in
    "npm rm") set -- npm uninstall -g --prefix "$NPM_AT" "$what" ;;
    "npm over") set -- npm install -g --prefix "$NPM_AT" --include=optional --force "$what" ;;
    npm*) set -- npm install -g --prefix "$NPM_AT" --include=optional "$what" ;;
    "yarn rm") set -- yarn global remove "$what" ;;
    yarn*) set -- yarn global add "$what" ;;
    *rm) set -- "$KIND" remove -g "$what" ;;
    *) set -- "$KIND" add -g "$what" ;;
  esac
  if [ "$label" = say ]; then s=""; for w; do s="$s${s:+ }$(shq "$w")"; done; printf '%s' "$s"; return 0; fi
  [ "$need_root" = 0 ] || set -- env "PATH=$PATH" "HOME=$ROOT_HOME" "$@"
  change "$need_root" "$label" "$@"
}

# root 用这个脚本装在 /usr/local 的：用 root 再运行这个脚本。SUDO_USER 让它只换程序，不碰家目录。
update_root() {
  plan 1 "$(later "$(args "" "$WANT" 0)" 0)" "$(later "$(args "" "$WANT" 0)" 1)"
  s="$SELF"
  if [ -z "$s" ]; then
    s="$tmp/install.sh"; net_next "$SCRIPT_URL"
    step "$(t "下载安装脚本" "Download the install script")"
    fetch "$SCRIPT_URL" "$s" || die "无法下载安装脚本" "could not download the install script"
    NEXT_ZH=""; NEXT_EN=""; ok
  fi
  set -- env "HOME=$ROOT_HOME" MI_AGENT_BIN_DIR= MI_AGENT_LIB_DIR= LITEMIYU_BIN_DIR= LITEMIYU_LIB_DIR= "SUDO_USER=$(id -un)" sh "$s" --version "$version"
  change "$need_root" "$(t "用 root 更新 /usr/local 里的程序" "Update the program in /usr/local as root")" "$@" || not_updated "更新没有成功" "the update failed"
  ok
}

# update_steps：在子 shell 里运行，停在哪里都能接着看要不要迁移。
update_steps() {
  dir=$(dirname "$mine")
  case "$KIND" in
    unknown)
      # 写了 --version 的是要换掉它，往下说明怎样移走。
      if [ -z "$WANT" ] && is_new "$mine"; then
        conclude note "没有更新：无法确定 $(tilde "$mine") 是怎样安装的" "Not updated: cannot tell how $(tilde "$mine") was installed"
        msg "  它是 ${have}（${SHOWN}），请用原来的方式更新。" "  It is $have ($SHOWN). Update it the way it was installed."
        exit 0
      fi
      if [ -n "$DEL" ]; then
        no_update "无法更新 ${SHOWN}" "cannot update the $SHOWN" "如果要改用这个脚本安装，请先卸载它：" "To install with this script instead, remove it first:" "$DEL"
      fi
      spare "$mine"
      if [ -w "$dir" ]; then su_word=""; else su_word="sudo "; fi
      no_update "无法确定 $(tilde "$mine") 是怎样安装的" "cannot tell how $(tilde "$mine") was installed" \
        "请先把它改名移走，例如改成 ${bak##*/}：" "Move it out of the way first, for example to ${bak##*/}:" "${su_word}mv $(show_path "$mine") $(show_path "$bak")" ;;
    brew)
      [ "$AS_ROOT" = 0 ] || no_update "$SHOWN 不能用 root 更新" "the $SHOWN copy cannot be updated as root" "请用普通用户运行，前面不要加 sudo：" "Run this as a normal user, without sudo:" "$(later "$(same_args)" 0)" 1
      [ -z "$WANT" ] || only_latest "$SHOWN 只有最新版，不能指定版本" "the $SHOWN copy can only be the latest; --version is not possible" "$DEL"
      no_update "找不到安装它的 Homebrew" "the Homebrew that installed it was not found" ;;
  esac
  detect_target
  header "${SHOWN}$(t "（$(tilde "$mine")）" " ($(tilde "$mine"))")"
  pick_version
  if { [ "$have" = "$version" ] && [ ! -f "$RESUME" ]; } || { [ -z "$WANT" ] && [ -n "$have" ] && newer "$have" "$version"; }; then
    version_line "" "$have"
    conclude ok "$(same_ver)：$(named "$have")（${SHOWN}）" "$(same_ver): $(named "$have") ($SHOWN)"
    exit 0
  fi
  version_line "$have" "$version"
  names "$version"
  # 以前的包不认识 mi-agent，装不上去：包管理器会拒绝，或者把两份混在一起。
  case "$KIND $ART $PKG" in root*) ;; *" litemiyu mi-agent"*)
    no_update "$version 是改名以前的版本，不能直接换回去" "$version is from before the rename and cannot replace this one" \
      "如果要安装它，请先卸载现在的版本：" "To install it, first remove the current version:" "$DEL" ;; esac
  case "$KIND" in
    # AUR 装的，这里没有 makepkg，或者 AUR 上没有适合这台机器的：发行版页面上的包和它同名，以后照样由 AUR 更新。
    deb | rpm | pacman | aur) need_fetch; update_package ;;
    root) need_fetch; update_root ;;
    *) update_js ;;
  esac
  try_run "$mine"
  now=$(ver_of "$mine")
  [ "$now" = "$version" ] || not_updated "更新以后仍然是 $now" "the version is still $now after the update"
  if is_new "$mine"; then
    for part in $PARTS; do run "$mine" "$part" --help </dev/null || not_updated "其中的 mi-$part 无法运行" "its mi-$part does not run"; done
  fi
  rm -f "$RESUME" "$WAS_RESUME"
  landed "$mine" "$version"
  identify "$mine"
  if [ -n "$have" ] && [ "$have" != "$version" ]; then conclude ok "已更新：$have $TO ${version}（${SHOWN}）" "Updated: $have $TO $version ($SHOWN)"
  else conclude ok "安装成功：$(named "$version")（${SHOWN}）" "Installed: $(named "$version") ($SHOWN)"; fi
  printf '\n'
  done_hint "$mine" "$version" "$have"
}
# update_with <update_steps|aur_install|brew_install>：更新 $mine 这一份，再接着迁移。没有更新成、但它已经是新版的，照样迁移，所以更新放在
# 子 shell 里，迁移在外面做。带了 --version 而没有装成的不迁移：多半刚用 migrate back 退回，会把数据又搬走。
MIGRATE_LATER=0
update_with() {
  say_update
  not_foreign "$mine"
  have=$(ver_of "$mine" || true)
  new_tmp
  MIGRATE_LATER=1; st=0
  # 被打断的，子 shell 只退出，结尾由外面印（set_traps）：有的 sh 里它会当成包管理器失败了，再印一遍。
  (SUB=1; set_traps; "$1") || st=$?
  case "$st" in 129 | 130 | 143) on_exit "$st" ;; esac
  MIGRATE_LATER=0; ENDED=1
  if [ "$st" != 0 ] && [ -s "$LOG" ]; then KEEP_LOG=1; fi
  if [ "$st" = 0 ] || { [ -z "$WANT" ] && is_new "$mine"; }; then
    after_install "$mine"
  elif [ "$KIND" = unknown ]; then others_on_path "$mine"   # 移走它以后，再运行更新的就是后面那一份
  fi
  [ "$st" = 0 ] || exit 1
}

# others_on_path <这一次的那一份>：PATH 里别的 litemiyu，还有这个脚本装的而不在 PATH 里的，逐个列出来，不改动它们。现在运行的不是这一次的那一份时另说一句。
others_on_path() {
  this=$(canon "$1"); known="|$this|"; listed=0
  printf '%s\n' "$PATH" | tr ':' '\n' >"$tmp/path"
  [ ! -f "$RECEIPT" ] || printf '%s\n' "$BIN_DIR" >>"$tmp/path"
  while IFS= read -r d; do
    c="${d:-.}/litemiyu"
    if [ ! -f "$c" ] || [ ! -x "$c" ]; then continue; fi
    file=$(canon "$c")
    case "$known" in *"|$file|"*) continue ;; esac
    known="$known$file|"
    if [ "$listed" = 0 ]; then
      listed=1; printf '\n'
      msg "  还有其他的 mi，没有改动：" "  Other copies of mi, left alone:"
    fi
    (identify "$c"; [ "$KIND" != self ] || { SHOWN=$(t "由这个脚本安装" "installed by this script"); DEL=$(later uninstall); }
      v=$(ver_of "$c" || true)
      printf '    %s  %s%s\n' "$(tilde "$c")" "${v:-?}" "$(t "（${SHOWN}）" " ($SHOWN)")"
      [ -z "$DEL" ] || msg "      卸载：$DEL" "      Remove: $DEL")
  done <"$tmp/path"
  [ "$PATH_STATE" != added ] || return 0
  # 别的程序也叫 mi 的，排在前面时 mi 启动的是它。
  use_of "$1"; other=""
  for c in litemiyu mi; do
    first=$(command -v "$c" 2>/dev/null || true)
    if [ "$c" = mi ] && [ "$USE" != mi ]; then continue; fi
    case "$first" in /*) ;; *) continue ;; esac
    if [ "$(canon "$first")" = "$this" ] || [ "$(phys "$(dirname "$first")")" = "$(phys "$(dirname "$1")")" ]; then continue; fi
    other="$other $c"; [ "$listed" = 1 ] || { listed=1; printf '\n'; }
    msg "  在这个终端中运行 ${c}，启动的是 $(tilde "$first")。" "  In this terminal, $c starts $(tilde "$first")."
  done
  [ "$other" != " mi" ] || msg "  请使用命令 litemiyu 启动这一份。" "  Use the command litemiyu to start this one."
}

# can_aur：能不能从 AUR 打包。那里只有 x86_64 和 aarch64 的。
can_aur() {
  case "$(uname -m)" in x86_64 | aarch64) ;; *) return 1 ;; esac
  [ "$AS_ROOT" = 0 ] && command -v makepkg >/dev/null 2>&1 && command -v fakeroot >/dev/null 2>&1
}

# same_mark：断点记号说的是不是这一份。装法和位置都要一样：换了一个 Node.js 的，是另外一份。同一个目录里的就算：断在卸掉旧包以后的，
# 只剩下 mi，记的却是 litemiyu；再不然看本体，PATH 里的可能是人自己放的链接。
same_mark() {
  [ "$(head -n 1 "$RESUME" 2>/dev/null)" = "$KIND" ] || return 1
  m=$(sed -n 4p "$RESUME")
  [ "$(phys "$(dirname "$m")")" = "$(phys "$(dirname "$mine")")" ] || [ "$(canon "$m")" = "$(canon "$mine")" ]
}
do_install() {
  # PATH 上第一个 litemiyu 是在用的那一份，照它原来的方式更新，不另装第二份。
  # 这个脚本装的那一份不在 PATH 里，而 shell 的配置文件里写着的：只差没有开新终端，在用的是它。没有写着的，在用的是 PATH 上那一份。
  DEL=""
  mine=$(command -v litemiyu 2>/dev/null || true); KIND=none
  # npm 上占名字的包 mi-agent 0.0.1 只有命令 mi。
  if [ -z "$mine" ]; then mine=$(command -v mi 2>/dev/null || true); case "$mine" in /*) mi_ours "$(dirname "$mine")" || mine="" ;; esac; fi
  case "$mine" in /*) identify "$mine" ;; *) mine="" ;; esac
  [ -f "$RESUME" ] || [ ! -f "$WAS_RESUME" ] || RESUME="$WAS_RESUME"
  rc_file
  case ":$PATH:" in *":$BIN_DIR:"*) ;; *) if [ -f "$RECEIPT" ] && path_marked "$rc"; then KIND=self; fi ;; esac
  # 断在 pacman 写记录的中途：命令已经在了，pacman 却说不出是哪个包的。
  if [ "$KIND" = unknown ] && { read -r k && read -r p && read -r a && read -r m; } 2>/dev/null <"$RESUME" && [ "$(canon "$m")" = "$(canon "$mine")" ]; then by "$k" "$p" ""; NPM_AT=$a; fi
  # 上一次断在包管理器换程序的中途：命令暂时没有了的，照记下的方式接着做；还在的，同一种方式再装一遍，别的文件可能没有放好。
  if [ "$KIND" != none ]; then
    same_mark || rm -f "$RESUME" 2>/dev/null || true
    # 改名以前的脚本留下的，没有看过 mi 是谁的。
    if [ -f "$RESUME" ] && [ "$RESUME" != "$WAS_RESUME" ]; then AGAIN=1
      # 断在 npm 这几种卸掉旧包以前的，命令已经是新包的，旧包还留着，要从头做完三步。
      case "$KIND" in npm | pnpm | yarn | bun) p=$(sed -n 2p "$RESUME"); [ -z "$p" ] || [ -n "$WANT" ] || PKG=$p ;; esac
    fi
  elif [ -f "$RESUME" ]; then
    { read -r KIND && read -r PKG && read -r NPM_AT && read -r mine; } <"$RESUME" || KIND=none
    case "$KIND" in deb) tool=dpkg ;; root) tool=true ;; aur) tool=pacman ;; *) tool=$KIND ;; esac
    [ "$RESUME" = "$WAS_RESUME" ] || AGAIN=1
    if [ "$KIND" != none ] && [ -d "$(dirname "$mine")" ] && ! foreign "$mine" && (PATH="${NPM_AT:+$NPM_AT/bin:}$PATH"; "$tool" --version </dev/null) >/dev/null 2>&1; then
      SHOWN=$(t "$KIND 包 $PKG" "$KIND package $PKG")
      how=update_steps
      case "$KIND" in aur) ! can_aur || how=aur_install ;; brew) [ "$AS_ROOT" = 1 ] || how=brew_install ;; esac
      update_with "$how"; return
    fi
    rm -f "$RESUME"; KIND=none; AGAIN=0
    msg "  上一次的更新没有做完，原来的安装方式已经不能使用，现在重新安装。" "  The last update did not finish, and what installed it is gone. Installing again."
    printf '\n'
  fi
  how=update_steps
  case "$KIND" in
    none | self) how="" ;;
    aur) ! can_aur || how=aur_install ;;
    brew) prefix=""; [ "$AS_ROOT" = 1 ] || prefix=$(brew --prefix 2>/dev/null || true)
          if [ -n "$prefix" ] && [ "$(canon "$prefix/bin/litemiyu")" = "$(canon "$mine")" ]; then how=brew_install; fi ;;
  esac
  if [ -n "$how" ]; then update_with "$how"; return; fi
  DEL=""; mine=""
  # 用 ~/.local 装过的一直照这种更新；没装过的照这台机器挑。
  if [ -f "$RECEIPT" ]; then local_install; return; fi
  # brew unlink 过的不在 PATH 里，也算装着。AUR、Homebrew 只有最新版，没有装着它们的、带了 --version 的走发行包。
  how=$(route)
  if [ "$AS_ROOT" = 0 ] && brew_installed; then how=brew
  elif [ -n "$WANT" ] && { [ "$how" != aur ] || [ -z "$(aur_installed)" ]; }; then how=local; fi
  case "$how" in
    aur) aur_install ;;
    brew) brew_install ;;
    *) local_install ;;
  esac
}

# ---- 迁移 ----

# 旧版把数据分在四个 XDG 目录里，新版都在 ~/.mi-agent（设了 MI_AGENT_HOME 的，两版都在那里，分法也一样）。做法：
#   一、看：从哪里到哪里、有没有不能搬的、有没有程序正在运行、放不放得下。有一处不行就停下，什么都不动。
#   二、在新位置旁边备一份（<新位置>.migrating）：拷过去，逐个文件核对，再在这一份里转换。原来的目录这时还没有动过。
#   三、换：备好的改名放到新位置，配置最后放（配置不在，新版不会当成搬完了），再把原来的目录整个移到备份目录里。
# 做到哪里记在 <新位置>/.migrate/。第三步以前断了，备的那一份作废，重新来过；第三步里断了，再运行一次接着做。
# migrate back 是同一套，反过来：从新位置搬回 .migrate/from 里记着的地方。
# 新位置本来就有的（设了 MI_AGENT_HOME（旧名 LITEMIYU_HOME）的旧版、整个目录是链接的）不搬，原地转换，转换以前的那几个文件拷进备份目录。

TAB=$(printf '\t')
NEW="${MI_AGENT_HOME:-$HOME/.mi-agent}"
while [ "$NEW" != "${NEW%/}" ] && [ "$NEW" != / ]; do NEW="${NEW%/}"; done
M="$NEW/.migrate"

# C <命令…>：按字节处理。只给要这样的命令换，不把整个脚本换成 C：dash 0.5.13 在 C 语言环境里会弄坏变量里的中文。
C() { env LC_ALL=C "$@"; }

# old_dirs <config|data|state|cache>：旧版的这一类在哪里，一行一个：现在的 XDG 变量说的，和默认的。相对路径的变量旧版当成没有设。
old_dirs() {
  case "$1" in
    config) val="${XDG_CONFIG_HOME:-}"; def="$HOME/.config" ;;
    data) val="${XDG_DATA_HOME:-}"; def="$HOME/.local/share" ;;
    state) val="${XDG_STATE_HOME:-}"; def="$HOME/.local/state" ;;
    *) val="${XDG_CACHE_HOME:-}"; def="$HOME/.cache" ;;
  esac
  case "${val%/}" in /*) [ "${val%/}" = "$def" ] || printf '%s/litemiyu\n' "${val%/}" ;; esac
  printf '%s/litemiyu\n' "$def"
}
# old_left：旧版的位置还有数据。
old_left() {
  [ -n "$(for k in config data; do old_dirs "$k"; done | while IFS= read -r d; do if [ -e "$d/config.toml" ] || [ -d "$d/sessions" ]; then echo 1; fi; done)" ]
}
# holds <目录>：里面有东西，或者看不了。
holds() { [ -d "$1" ] && { [ ! -r "$1" ] || [ ! -x "$1" ] || [ -n "$(ls -A "$1" 2>/dev/null)" ]; }; }
there() { [ -e "$1" ] || [ -L "$1" ]; }
# garbles：这个 sh 的 $(…) 会不会弄坏汉字。dash 0.5.13 会往里面多塞字节：C 语言环境里每次都会，UTF-8 里是在每 128 个字节的交界处。
garbles() { val=$(printf '%0126d格' 0); case "$val" in *0格) return 1 ;; esac; }
# plain_names <目录…>：里面的名称、链接的指向，还有几个变量，全是 ASCII。
plain_names() {
  ! { printf '%s\n' "$HOME" "$NEW" "${XDG_CONFIG_HOME:-}" "${XDG_DATA_HOME:-}" "${XDG_STATE_HOME:-}"
      for d; do [ ! -d "$d" ] || { (cd "$d" && pwd -P); C ls -lR "$d/."; }; done; } 2>/dev/null | C grep -q "[^$TAB -~]"
}
need_bash() { # need_bash <参数>
  refuse_line "这个 sh 无法正确处理中文等非英文的名称" "this sh cannot handle names that are not plain English"
  SH_WORD=bash; hint_cmd "请用 bash 运行：" "Run it with bash:" "$(again "$1")"
}
# phys <路径>：去掉链接以后的路径；还没有的，照最近的那一级已经有的上级算。
phys() {
  if [ -d "$1" ]; then (CDPATH='' cd -P -- "$1" 2>/dev/null && pwd -P) || printf '%s\n' "$1"
  else printf '%s/%s\n' "$(phys "$(dirname "$1")")" "${1##*/}"; fi
}
near() { if [ -d "$1" ]; then printf '%s\n' "$1"; else near "$(dirname "$1")"; fi; }
# is_new <程序>：新版的 `config` 就是和它放在一起的 mi-config，改名以前的叫 litemiyu-config。
# alike <文件> <文件>：内容一样。有的系统没有 cmp。
alike() { a_=$(cksum 2>/dev/null <"$1") && [ "$a_" = "$(cksum 2>/dev/null <"$2")" ]; }
is_new() { ! foreign "$1" && "$1" config --help </dev/null 2>&1 | grep -q -e litemiyu-config -e mi-config; }

# mani <目录> <放到>：每个文件的校验和、大小、权限、修改时间，每个目录的权限，每个链接指到哪里。套接字、管道文件不算：它们只在运行时有用。
mani() {
  (
    cd "$1" || exit 1
    C find . -type f -exec cksum {} + | C sort
    C find . \( -type f -o -type l -o -type d \) -exec ls -ldn {} + | C awk '
      { m = substr($0, 1, 10); s = $0; sub(/^[^ ]+ +[0-9]+ +[0-9]+ +[0-9]+ +/, "", s)
        if (m !~ /^-/) sub(/^[0-9]+ +[^ ]+ +[^ ]+ +[^ ]+ /, "", s)
        print m, s }' | C sort
  ) >"$2" 2>>"$LOG"
}
# scrap <目录>：删掉这个脚本自己拷出来的一份。只读的目录要先能写才删得掉。
scrap() {
  there "$1" || return 0
  find "$1" -type d ! -perm -700 -exec chmod u+rwx {} + 2>/dev/null || true
  rm -rf "$1"
}

# undone <目录>：每个日志里还算数的 revert 在第几行，一个日志一行：「行号 行号…<制表符>./路径」。照旧版的规则：恢复一段，去掉最近的、
# 一模一样的那一段。对不上的写「?」，这个会话不动。没有要转换的不写。
undone() {
  (
    cd "$1" 2>/dev/null || exit 0
    C find . -name log.jsonl -type f -exec grep -l '^{"k":"revert"' {} + 2>/dev/null | C awk '
      function live_rows(f,    n, s, kind, m, i, j, top, bad, seg, live, val, own, gone, has, rev, rows) {
        n = top = bad = 0; rows = ""
        split("", live); split("", gone); split("", has); split("", rev)
        while ((getline s < f) > 0) {
          n++
          # 没有写完的一行，两版都不算。
          if (s !~ /^\{"k":"(revert|unrevert|withdraw)".*\}[ \t\r]*$/) continue
          kind = substr(s, 7); sub(/".*/, "", kind)
          if (!match(s, /"skip":\[(\[[0-9]+,[0-9]+\],?)*\]/)) { bad = 1; continue }
          s = substr(s, RSTART + 8, RLENGTH - 9); m = split(s, seg, /\],?/)
          for (i = 1; i <= m; i++) {
            if (seg[i] == "") continue
            if (kind == "unrevert") {
              for (j = top; j > 0; j--) if (live[j] && val[j] == seg[i]) { live[j] = 0; gone[own[j]]++; break }
            } else { top++; val[top] = seg[i]; own[top] = n; live[top] = 1; has[n]++; if (kind == "revert") rev[n] = 1 }
          }
        }
        close(f)
        for (i in gone) if (gone[i] != has[i] || !(i in rev)) bad = 1
        for (i = 1; i <= top; i++) if (own[i] in rev && !(own[i] in gone)) { rows = rows " " own[i]; delete rev[own[i]] }
        return bad ? " ?" : rows
      }
      { r = live_rows($0); if (r != "") print substr(r, 2) "\t" $0 }'
  )
}
# conv_logs <目录> <转换以前的放到哪，空的不放>：日志里还算数的 revert 换成 withdraw，一行换一行，别的一个字节都不动。
# 在原处转换的（给了第二个参数）全部备好、落盘以后才换：有的文件系统断电以后改名在、内容不在。
conv_logs() {
  undone "$1" >"$tmp/logs" || return 1
  : >"$tmp/swaps"
  while IFS="$TAB" read -r rows p; do
    p="${p#./}"; f="$1/$p"
    if [ "$rows" = "?" ]; then printf '%s\n' "$f" >>"$tmp/odd"; continue; fi
    was=$(wc -c <"$f"); was=$((${was:-0})); now=$was; : >"$tmp/there.sed"; : >"$tmp/back.sed"
    for n in $rows; do
      echo "$n"'s/^{"k":"revert"/{"k":"withdraw"/' >>"$tmp/there.sed"
      echo "$n"'s/^{"k":"withdraw"/{"k":"revert"/' >>"$tmp/back.sed"
      now=$((now + 2))
    done
    keep "$f" "$2" "$p" && cp -p "$f" "$f.migrating" || return 1
    # 末尾没有换行的，有的 sed 会补上一个：照长度截掉。
    C sed -f "$tmp/there.sed" "$f" | head -c "$now" >"$f.migrating" || return 1
    size=$(wc -c <"$f.migrating"); [ $((${size:-0})) -eq "$now" ] && [ "$(C sed -f "$tmp/back.sed" "$f.migrating" | head -c "$was" | cksum)" = "$(cksum <"$f")" ] || return 1
    if [ -z "$2" ]; then swap "$f" || return 1; else printf '%s\n' "$f" >>"$tmp/swaps"; fi
  done <"$tmp/logs"
  [ -s "$tmp/swaps" ] || return 0
  sync
  while IFS= read -r f; do swap "$f" || return 1; done <"$tmp/swaps"
}
# keep <文件> <放到哪，空的不放> <在里面叫什么>
keep() {
  if [ -z "$2" ] || there "$2/$3"; then return 0; fi
  mkdir -p "$(dirname "$2/$3")" && cp -pPR "$1" "$2/$3.partial" && mv "$2/$3.partial" "$2/$3"
}
# swap <文件>：用 <文件>.migrating 换掉它，文件和所在目录的修改时间都照原来的。有的 busybox 的 touch 没有 -r，那里只换，用新的时间。
swap() {
  if ! touch -r "$tmp" "$tmp/time" 2>/dev/null; then mv -f "$1.migrating" "$1"; return; fi
  touch -r "$1" "$1.migrating" && touch -r "$(dirname "$1")" "$tmp/time" && mv -f "$1.migrating" "$1" && touch -r "$tmp/time" "$(dirname "$1")"
}

# 读一份旧的 config.toml，印出新版读得懂的一份；改了哪几行写进 REP：「drop|form|hand 行号 键」。只记键，不记值。
# shellcheck disable=SC2016
CONF_AWK='
function trim(s) { sub(/^[ \t]+/, "", s); sub(/[ \t\r]+$/, "", s); return s }
# 键名 s 接在 P[1..n] 后面，交回一共几段。引号里的点不分段。
function segs(s, n,    c, w, q) {
  s = trim(s); w = ""; q = ""
  while (s != "") {
    c = substr(s, 1, 1); s = substr(s, 2)
    if (q != "") { if (c == q) q = ""; else w = w c }
    else if (c == "\"" || c == "\047") q = c
    else if (c == ".") { P[++n] = trim(w); w = "" }
    else w = w c
  }
  P[++n] = trim(w); return n
}
# P[1..n] 是不是不再使用的一项，或者在它下面。
function gone(n,    i, j, m, w) {
  # 这一组里只有联网的开关、各个 MCP 服务和技能的开关还在；写在一行里的几项由 put 分开看。
  if (P[1] == "features" && (n == 2 && P[2] ~ /^(web|(mcp|skill)-.+)$/ && P[2] != "skill-web" || n == 1 && V ~ /=/)) return 0
  for (i = 1; i <= olds; i++) {
    m = split(OLD[i], w, "."); if (m > n) continue
    for (j = 1; j <= m && (w[j] == "?" || w[j] == P[j]); j++) ;
    if (j > m) return 1
  }
  return 0
}
# 联网的开关以前的名字：没有写新的，它还算数，换成新的名字。
function renamed(n) {
  if (WEB || n != 2 || P[1] != "features" || P[2] != "skill-web") return 0
  P[2] = "web"; return 1
}
function told(what, at, n,    i, s) {
  s = P[1]; for (i = 2; i <= n; i++) s = s "." P[i]
  print what, at, s > REP
}
# 从 L[at] 的第 p 个字符起是一个值：找到它的末尾，放进 V、后面剩下的放进 REST、末行是 TO。认不出的交回 0。
function value(at, p,    c, c3, q, deep, s) {
  V = ""; deep = 0; q = ""; s = substr(L[at], p)
  while (1) {
    if (s == "") {
      if (q == "" && deep == 0) { TO = at; REST = ""; return V != "" }
      if (length(q) == 1 || at >= N) return 0
      V = V "\n"; s = L[++at]; continue
    }
    c = substr(s, 1, 1); c3 = substr(s, 1, 3)
    if (q != "") {
      if (c == "\\" && substr(q, 1, 1) == "\"") { V = V substr(s, 1, 2); s = substr(s, 3); continue }
      if (substr(s, 1, length(q)) == q) {
        # 三个引号收尾的，前面还可以多两个。
        while (length(q) == 3 && substr(s, 4, 1) == c) { V = V c; s = substr(s, 2) }
        V = V q; s = substr(s, length(q) + 1); q = ""; continue
      }
    } else if (c3 == "\"\"\"" || c3 == "\047\047\047") { q = c3; V = V c3; s = substr(s, 4); continue }
    else if (c == "\"" || c == "\047") q = c
    else if (c == "[" || c == "{") deep++
    else if (c == "]" || c == "}") deep--
    else if (c == "#" && deep == 0) { TO = at; match(V, /[ \t]*$/); REST = substr(V, RSTART) s; V = trim(V); return V != "" }
    else if (c == "#") { V = V s; s = ""; continue }
    V = V c; s = substr(s, 2)
  }
}
# 几行的字写成一行：三个引号的换成一对双引号。
function flat(v,    s, c, out, raw) {
  raw = substr(v, 1, 1) == "\047"; s = substr(v, 4, length(v) - 6); sub(/^\r?\n/, "", s); out = ""
  while (s != "") {
    c = substr(s, 1, 1)
    if (c == "\\" && !raw) {
      if (match(s, /^\\[ \t\r]*\n[ \t\r\n]*/)) { s = substr(s, RLENGTH + 1); continue }
      out = out substr(s, 1, 2); s = substr(s, 3); continue
    }
    s = substr(s, 2)
    if (c == "\r") continue
    out = out (c == "\n" ? "\\n" : c == "\"" ? "\\\"" : c == "\\" ? "\\\\" : c)
  }
  return "\"" out "\""
}
# 列表 v 里的几行的字也写成一行，别的（注释、换行）照原样。
function flats(v,    out, q, c, one) {
  out = ""; q = ""; one = ""
  while (v != "") {
    c = substr(v, 1, 1)
    if (q == "") {
      if (c == "#" && match(v, /\n/)) { out = out substr(v, 1, RSTART); v = substr(v, RSTART + 1); continue }
      if (c == "\"" || c == "\047") { q = substr(v, 1, 3); if (q != c c c) q = c; one = q; v = substr(v, length(q) + 1); continue }
      out = out c; v = substr(v, 2); continue
    }
    if (c == "\\" && substr(q, 1, 1) == "\"") { one = one substr(v, 1, 2); v = substr(v, 3); continue }
    if (substr(v, 1, length(q)) == q) {
      while (length(q) == 3 && substr(v, 4, 1) == c) { one = one c; v = substr(v, 2) }
      one = one q; v = substr(v, length(q) + 1)
      out = out (length(q) == 3 ? flat(one) : one); q = ""; continue
    }
    one = one c; v = substr(v, 2)
  }
  return out
}
# 值 v（键的原文是 k，P[1..n] 是它的几段，缩进是 pad）写成新版读得懂的样子，接到 OUT。写在一行里的几项一项一行。
function put(k, v, n, pad, at,    s, c, w, q, deep, m, key, e, one) {
  if (renamed(n)) { sub(/skill-web/, "web", k); CHANGED = 1 }
  if (gone(n)) { OUT = OUT MARK pad k " = " v "\n"; told("drop", at, n); return }
  if (v ~ /^("""|\047\047\047)/) { v = flat(v); CHANGED = 1 }
  else if (v ~ /^[-+]?[0-9][0-9_.]*$/ && v ~ /_/) { gsub(/_/, "", v); CHANGED = 1 }
  else if (v ~ /^\[/ && v ~ /"""|\047\047\047/) { s = flats(v); if (s != v) CHANGED = 1; v = s }
  if (v !~ /^\{/) { OUT = OUT pad k " = " v "\n"; return }
  s = substr(v, 2, length(v) - 2) ","; w = ""; q = ""; deep = 0; m = 0
  gsub(/\n/, " ", s)
  while (s != "") {
    c = substr(s, 1, 1); s = substr(s, 2)
    if (q != "") { if (c == "\\" && q == "\"") { w = w c substr(s, 1, 1); s = substr(s, 2); continue } if (c == q) q = "" }
    else if (c == "\"" || c == "\047") q = c
    else if (c == "[" || c == "{") deep++
    else if (c == "]" || c == "}") deep--
    else if (c == "," && deep == 0) {
      w = trim(w)
      if (w != "") {
        e = eq(w); key = trim(substr(w, 1, e - 1)); one = trim(substr(w, e + 1))
        # 花括号里只有一项的，新版只认加了引号的字和列表，比如 key = { secret = "x" }。
        if (one !~ /^["\047[]/) CHANGED = 1
        put(k "." key, one, segs(key, n), pad, at); m++
      }
      w = ""; continue
    }
    w = w c
  }
  if (m > 1) CHANGED = 1
}
# 引号外面的头一个等号在第几个字符。
function eq(s,    i, c, q) {
  q = ""
  for (i = 1; i <= length(s); i++) {
    c = substr(s, i, 1)
    if (q != "") { if (c == q) q = "" } else if (c == "\"" || c == "\047") q = c; else if (c == "=") return i
  }
  return 0
}
function asis(a, b) { for (; a <= b; a++) print L[a] }
BEGIN {
  REP = ENVIRON["REP"]; MARK = "#old# "; printf "" > REP
  olds = split("tui.timeline_expand_command tui.timeline_expand_edit tui.timeline_limit_live compaction.prepare features memory loading net pools models.cooldown providers.?.local providers.?.cache providers.?.compat providers.?.models.?.tools", OLD, " ")
}
{ L[++N] = $0 }
/^[ \t]*\[/ { F = /^[ \t]*\[[ \t]*features[ \t]*\]/ }
F && /^[ \t]*"?web"?[ \t]*=/ || /^[ \t]*features[ \t]*[.=].*web[ \t]*=/ && !/skill-web/ { WEB = 1 }
END {
  G = 0
  for (i = 1; i <= N; i++) {
    s = L[i]; if (i == 1) sub(/^\357\273\277/, "", s)
    s = trim(s)
    if (s == "" || s ~ /^#/) { print L[i]; continue }
    if (s ~ /^\[/) {
      sub(/^\[+/, "", s); sub(/\][^]"\047]*$/, "", s); sub(/\]$/, "", s)
      # 新版不认 [[…]]；别的分组名留着，下面的几项才还在原来的分组里。
      G = segs(s, 0); for (j = 1; j <= G; j++) H[j] = P[j]
      if (L[i] ~ /^[ \t]*\[\[/ && gone(G)) { print MARK L[i]; told("drop", i, G) } else print L[i]
      continue
    }
    e = eq(L[i]); for (j = 1; j <= G; j++) P[j] = H[j]
    if (!e || !value(i, e + 1)) { print L[i]; continue }
    k = substr(L[i], 1, e - 1); n = segs(k, G)
    if (renamed(n)) { sub(/skill-web/, "web", L[i]); told("form", i, n) }
    if (gone(n)) { for (j = i; j <= TO; j++) print MARK L[j]; told("drop", i, n); i = TO; continue }
    V = trim(V); at = i
    # 地址写在环境变量里的、用 acp 驱动的，新版没有对应的写法。
    if ((P[n] == "base_url" && V ~ /^\{/) || (P[n] == "driver" && V ~ /^.acp.$/)) { told("hand", i, n); asis(i, TO); i = TO; continue }
    rest = REST; to = TO; OUT = ""; CHANGED = 0
    match(k, /^[ \t]*/); pad = substr(k, 1, RLENGTH); k = trim(k)
    if (V !~ /^(\{|"""|\047\047\047)/ && !(V ~ /^\[/ && V ~ /"""|\047\047\047/) && V !~ /^[-+]?[0-9][0-9_.]*$/) { asis(i, TO); i = TO; continue }
    put(k, V, n, pad, i)
    if (!CHANGED && OUT !~ /#old# /) asis(i, to)
    else {
      # 每行末尾的 \r 最后一起加：几行的列表、并成一行的，中间留着的会多出来。
      cr = L[i] ~ /\r$/ ? "\r" : ""; if (cr) { gsub(/\r/, "", OUT); gsub(/\r/, "", rest) }
      m = split(OUT, w, "\n")
      for (j = 1; j < m; j++) print w[j] (j == 1 && w[j] !~ /^#old# / ? rest : "") cr
      if (CHANGED) { n = segs(k, G); told("form", i, n) }
    }
    i = to
  }
}
'
MARK="#old# "
# conv_conf <文件> <印到> <改了什么>
conv_conf() {
  if [ "$BACK" = 1 ]; then
    : >"$3"; C sed "s/^$MARK//" "$1" >"$2"
    n=$(C grep -c "^$MARK" "$1") && printf 'undo 0 %s\n' "$n" >"$3" || true
  else REP="$3" C awk "$CONF_AWK" "$1" >"$2"; fi
}
# real <文件>：顺着链接找到本体。
real() {
  f="$1"
  while [ -L "$f" ]; do
    to=$(readlink "$f")
    case "$to" in /*) f="$to" ;; *) f="$(dirname "$f")/$to" ;; esac
  done
  printf '%s\n' "$f"
}
# set_conf <config.toml> <转换以前的放到哪，空的不放>
set_conf() {
  [ -f "$1" ] && [ -r "$1" ] || return 0   # 断的、指回自己的链接也在这里挡住
  f=$(real "$1")
  conv_conf "$f" "$tmp/conf" "$tmp/conf.rep" || return 1
  if grep -qv '^hand' "$tmp/conf.rep" && ! alike "$tmp/conf" "$f"; then
    if [ ! -w "$(dirname "$f")" ]; then printf '%s\n' "$f" >>"$tmp/locked"; return 0; fi
    keep "$f" "$2" config.toml && cp -p "$f" "$f.migrating" && cat "$tmp/conf" >"$f.migrating" && { [ -z "$2" ] || sync; } && mv -f "$f.migrating" "$f"
  fi
}

# args_of <进程号>：它的命令行。
args_of() { if [ -r "/proc/$1/cmdline" ]; then tr '\0' ' ' <"/proc/$1/cmdline"; else ps -o args= -p "$1" 2>/dev/null || true; fi; }
# helper <进程号>：主程序启动的 mi-mcp，没有参数，另有一个看着它的带 --guard。人运行的、正在更新登录的都有别的参数。
helper() { case "$(args_of "$1" | sed 's/ *$//')" in */mi-mcp | */litemiyu-mcp | *" --guard") return 0 ;; *) return 1 ;; esac; }
# is_proc <进程号> <程序的路径> <能读到它的文件>：是不是我们的。别的程序也有叫 mi 的，那几个名字再看里面有没有 mi-agent。
is_proc() {
  case "${2##*/}" in
    litemiyu | litemiyu-config) return 0 ;; litemiyu-mcp) ;;
    mi | mi-config | mi-mcp) C grep -q mi-agent "$3" 2>/dev/null || return 1 ;; *) return 1 ;;
  esac
  case "${2##*/}" in *-mcp) ! helper "$1" ;; esac
}
# exe_of <进程号> <ps 印的 comm>：没有 /proc 的系统上，它运行的是哪个文件。comm 是启动时写的那个字，在终端里打名字启动的只有 mi，
# 没有目录，所以先问 lsof：头一个 txt 就是程序的文件。文件已经删掉的，头一个可能是系统的库：当作问不到。都没有的什么都不印。
exe_of() {
  l=$(command -v lsof 2>/dev/null) || l=/usr/sbin/lsof
  # 在 C 里，lsof 把路径里的汉字印成 \x 开头的编码。
  f=$(env LC_ALL=en_US.UTF-8 "$l" -a -p "$1" -d txt -Fn 2>/dev/null </dev/null | C sed -n '/^n/{s/^n//p;q;}') || true
  case "$f" in /usr/lib/* | /usr/share/* | /System/*) f="" ;; esac
  if [ -z "$f" ] && [ -r "$2" ]; then f="$2"; fi
  case "$f" in /*) printf '%s\n' "$f" ;; esac
}
# others <comm>：问不到文件时，照名字找到的是不是别人的。只有光是一个名字的能这样猜：它是从 PATH 里启动的。写着目录的
# （./mi）、换了名字的（-mi、yj）不知道是从哪里启动的，交回假；有一个是我们的也交回假。
others() (
  case "$1" in mi | mi-config | mi-mcp) ;; *) exit 1 ;; esac
  rc=1
  for f in "$BIN_DIR/$1" "$(command -v "$1" 2>/dev/null || true)"; do
    if [ ! -r "$f" ]; then continue; fi
    if C grep -q mi-agent "$f" 2>/dev/null; then exit 1; fi
    rc=0
  done
  exit $rc
)
# procs_here：用着这些数据的程序，一行一个：进程号、终端、版本、完整的路径，用制表符隔开。家目录不同的、另设了 MI_AGENT_HOME 的不算；
# 主程序启动的 mi-mcp 跟着主程序退出，也不算。
procs_here() {
  home=$(phys "$HOME")
  if [ -e /proc/self/exe ]; then
    ls -ld /proc/[0-9]*/exe 2>/dev/null | C sed -n 's|^.* /proc/\([0-9][0-9]*\)/exe -> \(.*\)$|\1 \2|p' | while read -r pid exe; do
      exe="${exe% (deleted)}"
      is_proc "$pid" "$exe" "/proc/$pid/exe" || continue
      h=$(env_of "$pid" HOME); l=$(env_of "$pid" MI_AGENT_HOME); l="${l:-$(env_of "$pid" LITEMIYU_HOME)}"
      # 同一个目录可以有几种写法：末尾的斜杠、链接。
      [ -n "$h" ] && [ "$(phys "$h")" = "$home" ] || continue
      [ -z "$l" ] || [ "$(phys "$l")" = "$(phys "$NEW")" ] || continue
      ver=$("/proc/$pid/exe" --version </dev/null 2>/dev/null | head -n 1) || true
      on=$(readlink "/proc/$pid/fd/0" 2>/dev/null) || true
      case "$on" in /dev/pts/* | /dev/tty*) ;; *) on="-" ;; esac
      printf '%s\t%s\t%s\t%s\n' "$pid" "$on" "${ver:-?}" "$exe"
    done
  else
    # 照 ucomm 挑：那是内核记的真的文件名，comm 可以是 -mi、别的名字的链接。硬盘可能不分大小写，打 MI 也启动得了。
    # 已经退出、还没有人收的，comm 是 <defunct>。
    # shellcheck disable=SC2009
    ps -u "$(id -u)" -o pid=,tty=,ucomm=,comm= 2>/dev/null |
      C awk '$1 > 1 && $4 != "<defunct>" && tolower($3) ~ /^(mi|litemiyu)(-config|-mcp)?$/ { print tolower($3), $0 }' | while read -r name pid on _ exe; do
      at=$(exe_of "$pid" "$exe"); ver=""
      if [ -r "$at" ]; then
        is_proc "$pid" "$name" "$at" || continue
        ver=$("$at" --version </dev/null 2>/dev/null | head -n 1) || true
      else
        # 不知道是谁的，当作我们的：认错了只是请人退出它，漏掉了会删掉正在用的数据。刚刚退出的不算。
        case "$name" in *-mcp) if helper "$pid"; then continue; fi ;; esac
        if ! kill -0 "$pid" 2>/dev/null || { [ -z "$at" ] && others "$exe"; }; then continue; fi
      fi
      exe="${at:-$exe}"
      printf '%s\t%s\t%s\t%s\n' "$pid" "$on" "${ver:-?}" "$exe"
    done
  fi
}
env_of() { tr '\0' '\n' 2>/dev/null <"/proc/$1/environ" | sed -n "s/^$2=//p" | head -n 1; }
# login_hint：mi mcp login 等着浏览器时没有输入框，/exit 用不上。
login_hint() { msg "  正在登录 MCP 服务的，请在它的终端中按 Ctrl+C 取消登录。" "  If it is signing in to an MCP server, press Ctrl+C in its terminal to stop."; }
# unsure <进程号…>：procs_here 印的里面，这几个有没有不知道版本的：那可能是别的程序，结束以前请人先看一眼。
unsure() {
  p=$(awk -F '\t' -v all=" $* " '$3 == "?" && index(all, " " $1 " ") { printf "%s%s", s, $1; s = " " }')
  [ -z "$p" ] || msg "  进程 $p 可能不是 mi，请先确认，再结束它。" "  Process $p may not be mi. Check it before ending it."
}
refuse_running() {
  procs_here >"$tmp/procs"
  [ -s "$tmp/procs" ] || return 0
  {
    refuse_line "mi 正在运行" "mi is running"
    msg "  正在运行的程序（进程号、终端、版本、路径）：" "  Running programs (process ID, terminal, version, path):"
    while IFS="$TAB" read -r pid on ver exe; do printf '    %s  %s  %s  %s\n' "$pid" "$on" "$ver" "$exe"; done <"$tmp/procs"
    msg "  请在它的窗口中输入 /exit 退出。" "  Enter /exit in its window to quit."
    login_hint
    msg "  没有窗口的是 shell 集成的后台进程，关闭对应的终端后会退出。" \
        "  One without a window belongs to the shell integration; it exits with its terminal."
    pids=$(cut -f1 "$tmp/procs" | tr '\n' ' ' | sed 's/ $//')
    # shellcheck disable=SC2086
    unsure $pids <"$tmp/procs"
    hint_cmd "找不到窗口或者终端时，可以运行以下命令结束它们：" "If you cannot find the window or terminal, end them with:" "kill $pids"
    hint_cmd "退出后再运行：" "Then run:" "$(again "$(same_args)")"
  } >&2
  exit 1
}

# startup_files：可能设置环境变量的文件。
startup_files() {
  z="${ZDOTDIR:-$HOME}"; c="${XDG_CONFIG_HOME:-$HOME/.config}"
  for f in "$HOME/.profile" "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.xprofile" "$HOME/.pam_environment" \
           "$z/.zshenv" "$z/.zprofile" "$z/.zshrc" "$z/.zlogin" "$c/fish/config.fish" "$c"/fish/conf.d/*.fish "$c"/environment.d/*.conf; do
    if [ -f "$f" ] && [ -r "$f" ]; then printf '%s\n' "$f"; fi
  done
}
# env_lines：启动文件里设置了目录变量、而现在这个环境里没有的行。写的就是默认位置的不算。
env_lines() {
  set --
  [ -n "$MI_AGENT_HOME" ] || set -- MI_AGENT_HOME LITEMIYU_HOME
  for v in XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME; do
    eval "[ -n \"\${$v:-}\" ]" || set -- "$@" "$v"
  done
  startup_files | while IFS= read -r f; do
    for v in "$@"; do
      grep -nE "^[^#]*(^|[^A-Za-z0-9_])$v([^A-Za-z0-9_]|\$)" "$f" | grep -vE "/(\.config|\.local/share|\.local/state)/?[\"'}]*;?\$" |
        sed "s|^|$(tilde "$f" | sed 's/[&|\\]/\\&/g'):|"
    done
  done
}
# old_paths <文件>：里面写着旧位置的行。注释不算。
old_paths() {
  [ -f "$1" ] && [ -r "$1" ] && [ -s "$tmp/moves" ] || return 0
  while IFS="$TAB" read -r _ src _; do printf '%s\n%s\n' "$src" "${src#"$HOME"/}"; done <"$tmp/moves" >"$tmp/paths"
  C grep -nF -f "$tmp/paths" "$1" | C grep -vE '^[0-9]+:[[:space:]]*#' | C sed 's/:.*//' |
    while read -r n; do printf '%s:%s\n' "$(tilde "$1")" "$n"; done
}

# name_of <类>
name_of() { case "$1" in config) t "配置" "configuration" ;; data) t "数据" "data" ;; *) t "状态" "state" ;; esac; }

# find_moves：要搬的几处写进 $tmp/moves，一行一处：类、从哪里、它的真实路径、到哪里、copy 或者 link、备在哪里。配置在最后。
# link 是整个目录为链接的：在新位置也放一个指向同一处的链接，文件不动。
find_moves() {
  : >"$tmp/moves"; : >"$tmp/others"
  # 设了 MI_AGENT_HOME、那里已经有数据的：旧版用的也是那里，别处的不并进来，只说一声。
  stay=0
  if [ "$BACK" = 0 ] && [ -n "$MI_AGENT_HOME" ] && { there "$NEW/config/config.toml" || holds "$NEW/data"; }; then stay=1; fi
  if [ "$BACK" = 1 ] && [ -n "$MI_AGENT_HOME" ] && [ ! -s "$M/from" ]; then return 0; fi
  for cat in data state config; do
    if [ "$BACK" = 1 ]; then
      dst=$(sed -n "s/^$cat$TAB//p" "$M/from" 2>/dev/null | head -n 1)
      [ -n "$dst" ] || dst=$(old_dirs "$cat" | head -n 1)
      printf '%s\n' "$NEW/$cat" >"$tmp/dirs"
    else
      dst="$NEW/$cat"; old_dirs "$cat" >"$tmp/dirs"
    fi
    : >"$tmp/srcs"
    while IFS= read -r src; do
      holds "$src" || continue
      p=$(phys "$src")
      if [ "$p" = "$(phys "$dst")" ]; then continue; fi
      if [ "$stay" = 1 ] && [ "$p" = "$(phys "$NEW")" ]; then continue; fi
      if [ "$stay" = 1 ]; then printf '%s\n' "$src" >>"$tmp/others"; else printf '%s\n' "$src" >>"$tmp/srcs"; fi
    done <"$tmp/dirs"
    n=$(wc -l <"$tmp/srcs"); n=$((${n:-0})); i=0
    while IFS= read -r src; do
      i=$((i + 1)); how=copy; stage="$dst.migrating"
      if [ "$i" -gt 1 ]; then stage="$stage-$i"; fi
      if [ "$n" = 1 ] && [ -L "$src" ] && ! there "$dst"; then how="link"; fi
      p=$(phys "$src")
      case "$p" in *"$TAB"* | *"
"*) refuse "目录名称中有制表符或者换行符" "the directory name has a tab or a line break" ;; esac
      printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$cat" "$src" "$p" "$dst" "$how" "$stage" >>"$tmp/moves"
    done <"$tmp/srcs"
  done
}

# cannot <中文> <英文> <清单文件>：有不能搬的，列出来，什么都不做。
cannot() {
  {
    refuse_line "$1" "$2"
    head -n 20 "$3" | sed 's/^/    /'
    n=$(wc -l <"$3"); n=$((${n:-0}))
    if [ "$n" -gt 20 ]; then msg "    ……共 $n 处" "    ... $n in total"; fi
    if [ -n "$4" ]; then msg "  $4" "  $5"; fi
    hint_cmd "处理后再运行：" "Then run this again:" "$(again "$(same_args)")"
  } >&2
  exit 1
}

# look_paths：几处互相套着的搬不了。
look_paths() {
  : >"$tmp/some"; i=0
  while IFS="$TAB" read -r cat src p dst _; do
    i=$((i + 1)); j=0; d=$(phys "$dst")
    while IFS="$TAB" read -r cat2 src2 p2 dst2 _; do
      j=$((j + 1)); clash=0; d2=$(phys "$dst2")
      if [ "$i" != "$j" ]; then
        case "$p/" in "$p2"/*) clash=$src2 ;; esac
        if [ "$cat" != "$cat2" ] && [ "$d" = "$d2" ]; then clash=$dst2; fi
      fi
      case "$d2/" in "$p"/*) clash=$dst2 ;; esac
      case "$p/" in "$d2"/*) clash=$dst2 ;; esac
      if [ "$clash" != 0 ]; then tilde "$src" >>"$tmp/some"; printf '\n' >>"$tmp/some"; tilde "$clash" >>"$tmp/some"; printf '\n' >>"$tmp/some"; fi
    done <"$tmp/moves"
  done <"$tmp/moves"
  sed '/^$/d' "$tmp/some" | sort -u >"$tmp/bad"
  [ ! -s "$tmp/bad" ] || cannot "以下目录互为上下级或者是同一个目录" "these directories are the same or inside each other" "$tmp/bad" \
    "请把其中的文件分到不同的目录中，方法见文档「安装和迁移」。" "Put their files in separate directories first; see the installation guide."
}
# look_access：读不了的、换不了的。
look_access() {
  : >"$tmp/bad"
  while IFS="$TAB" read -r _ src p dst how _; do
    printf '%s\n%s\n' "$(dirname "$src")" "$(near "$(dirname "$dst")")"
    [ "$how" = link ] || printf '%s\n' "$p"
  done <"$tmp/moves" >"$tmp/dirs"
  near "$NEW" >>"$tmp/dirs"
  C sort -u "$tmp/dirs" | while IFS= read -r d; do
    [ -w "$d" ] && [ -x "$d" ] || printf '%s\n' "$(tilde "$d")$(t "（目录没有写入权限）" " (directory is not writable)")"
  done >>"$tmp/bad"
  while IFS="$TAB" read -r _ _ p dst how _; do
    [ "$how" = copy ] || continue
    # 别的用户的目录，跨分区时删不掉里面的。
    find "$p" -type d ! -user "$(id -u)" -exec sh -c 'for d; do [ -w "$d" ] || printf "%s\n" "$d"; done' sh {} + 2>/dev/null | sed "s|\$|$(t "（目录没有写入权限）" " (directory is not writable)")|" >>"$tmp/bad"
    # 平常只看属主和权限位就够了，别人的文件才一个个试。
    find "$p" \( ! -user "$(id -u)" -o -type f ! -perm -400 -o -type d ! -perm -500 \) -exec sh -c '
      for f; do [ -L "$f" ] || { [ -r "$f" ] && { [ ! -d "$f" ] || [ -x "$f" ]; }; } || printf "%s\n" "$f"; done' sh {} + 2>/dev/null | sed "s|\$|$(t "（没有读取权限）" " (not readable)")|" >>"$tmp/bad"
    # 并进已经有的目录里时，要一个个改名。
    if there "$dst"; then
      find "$p" "$dst/." -type d ! -perm -300 2>/dev/null | sed "s|\$|$(t "（目录没有写入权限）" " (directory is not writable)")|" >>"$tmp/bad"
      find "$p" -name "*
*" 2>/dev/null | sed "s|\$|$(t "（名称中有换行符）" " (line break in the name)")|" >>"$tmp/bad"
    fi
  done <"$tmp/moves"
  [ ! -s "$tmp/bad" ] || cannot "以下位置无法迁移" "these cannot be migrated" "$tmp/bad" "" ""
}
lay() { (cd "$1" && find . -type d | sed 's/^/d /' && find . ! -type d | sed 's/^/f /'); }
# look_merge：新位置已经有数据的，逐个文件看怎样合：一样的留一份；配置、状态不同的用新位置的；输入历史接起来；数据不同的不搬。
look_merge() {
  : >"$tmp/bad"; : >"$tmp/kept"; i=0
  while IFS="$TAB" read -r cat src p dst how _; do
    i=$((i + 1)); : >"$tmp/drop.$i"
    [ "$how" = copy ] || continue
    { ! there "$dst" || printf '%s\n' "$dst"
      D="$dst" awk -F "$TAB" -v i="$i" 'NR < i && $4 == ENVIRON["D"] { print $3 }' "$tmp/moves"; } >"$tmp/bases"
    while IFS= read -r base; do
      if [ ! -d "$base" ]; then printf '%s\n' "$(tilde "$base")$(t "（不是目录）" " (not a directory)")" >>"$tmp/bad"; continue; fi
      lay "$base" >"$tmp/lay.b" 2>/dev/null || true
      lay "$p" >"$tmp/lay.a" 2>/dev/null || true
      C awk 'NR == FNR { k[substr($0, 3)] = $1; next }
        { q = substr($0, 3); if (!(q in k)) print "n " q; else if (k[q] != $1) print "x " q; else if ($1 == "f") print }' "$tmp/lay.b" "$tmp/lay.a" >"$tmp/both"
      while IFS= read -r q; do
        what="${q%% *}"; q="${q#??}"; q="${q#./}"
        # 名字不一样却找得到：这里不分大小写，放过去会盖掉那一个。
        if [ "$what" = n ]; then
          if there "$base/$q"; then printf '%s%s\n' "$(tilde "$src/$q")" "$(t "（名称只有大小写不同）" " (names differ only in letter case)")" >>"$tmp/bad"; fi
          continue
        fi
        if [ "$what" = f ]; then
          if [ -L "$p/$q" ] && [ -L "$base/$q" ]; then
            if [ "$(readlink "$p/$q")" = "$(readlink "$base/$q")" ]; then printf '%s\n' "$q" >>"$tmp/drop.$i"; continue; fi
          elif alike "$p/$q" "$base/$q"; then printf '%s\n' "$q" >>"$tmp/drop.$i"; continue; fi
          if [ "$cat/$q" = state/history.jsonl ]; then continue; fi
          if [ "$cat" != data ]; then printf '%s\n' "$q" >>"$tmp/drop.$i"; printf '%s\n' "$(tilde "$src/$q")" >>"$tmp/kept"; continue; fi
        fi
        printf '%s  %s\n' "$(tilde "$src/$q")" "$(tilde "$base/$q")" >>"$tmp/bad"
      done <"$tmp/both"
    done <"$tmp/bases"
  done <"$tmp/moves"
  [ ! -s "$tmp/bad" ] || cannot "以下文件在两处都有，内容不同" "these files exist in both places with different content" "$tmp/bad" \
    "请重命名或者移走其中一份。" "Rename one of the two, or move it away."
}
look_space() {
  need=0
  while IFS="$TAB" read -r _ src p dst how _; do
    [ "$how" = copy ] || continue
    kb=$(du -sk "$p" 2>/dev/null | awk '{ print $1; exit }'); kb=${kb:-0}; need=$((need + kb))
    # 原来的目录不在备份所在的分区的，移过去时还要再占一份。
    if [ "$(df -Pk "$p" 2>/dev/null | awk 'NR == 2 { print $1 }')" != "$(df -Pk "$(near "$NEW")" 2>/dev/null | awk 'NR == 2 { print $1 }')" ]; then need=$((need + kb)); fi
  done <"$tmp/moves"
  first=$(awk -F "$TAB" 'NR == 1 { print $4 }' "$tmp/moves")
  [ -n "$first" ] || return 0
  # 没有 /proc 的容器里，df 照样答，另有一句读不到挂载表的警告。
  room=$(df -Pk "$(near "$first")" 2>/dev/null | awk 'NR == 2 { for (i = 3; i <= NF; i++) if ($i ~ /^[0-9]+%$/) print $(i - 1) }')
  if [ -n "$room" ] && [ "$room" -lt $((need + need / 20 + 1024)) ]; then
    refuse "磁盘空间不足：需要 $(((need + need / 20) / 1024 + 1)) MB，可用 $((room / 1024)) MB" \
           "not enough disk space ($(((need + need / 20) / 1024 + 1)) MB needed, $((room / 1024)) MB free)"
  fi
}
# look_work：要转换多少。
look_work() {
  sessions=0; logs=0; ancient=0; : >"$tmp/rep"
  { while IFS="$TAB" read -r cat _ p _; do [ "$cat" != data ] || printf '%s\n' "$p"; done <"$tmp/moves"
    if [ "$BACK" = 0 ] && [ -d "$NEW/data" ]; then printf '%s\n' "$NEW/data"; fi; } >"$tmp/dirs"
  while IFS= read -r d; do
    [ "$BACK" = 1 ] || { n=$(undone "$d" | grep -vc '^?' || true); logs=$((logs + ${n:-0})); }
    [ -d "$d/sessions" ] || continue
    n=$(find "$d/sessions/." -name log.jsonl -type f 2>/dev/null | wc -l); sessions=$((sessions + ${n:-0}))
    n=$(find "$d/sessions/." -name '[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9].jsonl' 2>/dev/null | sed 's|/[^/]*$||' | sort -u |
      while IFS= read -r s; do [ -e "$s/log.jsonl" ] || echo "$s"; done | wc -l); ancient=$((ancient + ${n:-0}))
  done <"$tmp/dirs"
  conf=""
  if there "$NEW/config/config.toml"; then conf="$NEW/config/config.toml"
  else conf=$(awk -F "$TAB" '$1 == "config" { print $3 }' "$tmp/moves" | while IFS= read -r d; do if [ -f "$d/config.toml" ]; then printf '%s\n' "$d/config.toml"; break; fi; done); fi
  if [ -n "$conf" ] && [ -f "$conf" ] && [ -r "$conf" ]; then
    conv_conf "$(real "$conf")" "$tmp/conf" "$tmp/rep" || die "无法转换 config.toml" "could not convert config.toml"
  fi
}
count() { if [ -f "$1" ]; then grep -c "$2" "$1" || true; else echo 0; fi; }
# keys <drop|form|hand>：$tmp/rep 里这一类的键，一行一个，带行号。
keys() { sed -n "s/^$1 \([0-9]*\) \(.*\)/\1 \2/p" "$tmp/rep" | while read -r n k; do msg "      第 $n 行  $k" "      line $n  $k"; done; }

show_plan() {
  if [ -s "$tmp/moves" ]; then
    msg "  将要迁移" "  Will migrate"
    while IFS="$TAB" read -r cat src _ dst how _; do
      more=""; if [ "$how" = link ]; then more=$(t "（目录是符号链接，只重建链接，文件不移动）" " (a symbolic link: only the link is recreated, no files move)"); fi
      printf '    %s  %s %s %s%s\n' "$(name_of "$cat")" "$(tilde "$src")" "$TO" "$(tilde "$dst")" "$more"
    done <"$tmp/moves"
    if [ "$sessions" != 0 ]; then msg "    共 ${sessions} 个会话" "    sessions in total: $sessions"; fi
  fi
  drop=$(count "$tmp/rep" '^drop'); form=$(count "$tmp/rep" '^form'); undo=$(sed -n 's/^undo 0 //p' "$tmp/rep")
  if [ "$logs$drop$form$undo" != 000 ]; then
    msg "  将要转换" "  Will convert"
    if [ "$logs" != 0 ]; then msg "    ${logs} 个会话的撤回记录" "    undo records, sessions: $logs"; fi
    if [ "$drop" != 0 ]; then msg "    config.toml 中 ${drop} 个不再使用的配置项，在行首加上 ${MARK}注释掉：" "    config.toml, settings no longer used, commented out with ${MARK% }: $drop"; keys drop; fi
    if [ "$form" != 0 ]; then msg "    config.toml 中 ${form} 个配置项的写法，值不变：" "    config.toml, settings written another way, same values: $form"; keys form; fi
    if [ -n "$undo" ]; then msg "    恢复 config.toml 中以 ${MARK}注释的 ${undo} 行" "    config.toml, lines commented out with ${MARK% } to restore: $undo"; fi
  fi
  msg "  备份" "  Backup"
  if [ -s "$tmp/moves" ]; then msg "    $(tilde "$B")（原来的目录移动到这里）" "    $(tilde "$B") (the original directories are moved here)"
  else msg "    $(tilde "$B")（修改前的文件）" "    $(tilde "$B") (the files before the change)"; fi
}
# show_rest：需要人自己处理的。迁移前后各列一次。
show_rest() {
  if [ -s "$tmp/kept" ]; then
    msg "  以下文件在新位置已经存在，使用新位置的，原来的保留在备份中：" "  Already in the new place, which is used; the originals stay in the backup:"
    sed 's/^/    /' "$tmp/kept"
  fi
  if grep -q '^hand' "$tmp/rep" 2>/dev/null; then
    msg "  以下配置项新版不支持，请自行修改：" "  The new version does not support these settings; change them yourself:"; keys hand
  fi
  if [ -s "$tmp/others" ]; then
    msg "  已设置 ${HOME_VAR}，以下位置的数据不迁移：" "  $HOME_VAR is set, so the data in these places is not migrated:"
    while IFS= read -r d; do item "$d"; done <"$tmp/others"
  fi
  if [ "$ancient" != 0 ] && [ "$BACK" = 0 ]; then
    msg "  ${ancient} 个会话是 2026.11 或更早的格式，文件会迁移，但是新版无法打开。" \
        "  Sessions in the format of 2026.11 or earlier: $ancient. Their files are migrated,"
    msg "  迁移完成以后会说明怎样转换。" "  but the new version cannot open them. How to convert them is shown after the migration."
  fi
  if [ "$BACK" = 0 ]; then
    env_lines >"$tmp/envs"
    if [ -s "$tmp/envs" ]; then
      msg "  以下位置设置了目录变量，但在当前终端中没有生效。如果在变量生效的终端中" \
          "  These set directory variables that are not in effect in this terminal. If you"
      msg "  使用过旧版，请在那样的终端中再运行一次：" \
          "  used the old version where they are, run this again in such a terminal:"
      sed 's/^/    /' "$tmp/envs"
    fi
  fi
}
show_paths() {
  startup_files >"$tmp/files"
  awk -F "$TAB" '$1 == "config" { print $4 "/config.toml"; print $4 "/prompt.md" }' "$tmp/moves" >>"$tmp/files"
  while IFS= read -r f; do old_paths "$f"; done <"$tmp/files" | sort -u >"$tmp/said"
  for v in MI_AGENT_TOOL_PATH LITEMIYU_TOOL_PATH; do eval "p=\${$v:-}"; case "$p" in *litemiyu*) printf '%s\n' "$v" >>"$tmp/said" ;; esac; done
  if [ -s "$tmp/said" ]; then
    msg "  以下位置写有原来的目录，请自行修改（冒号后是行号）：" "  These mention the original directories; change them yourself (file:line):"
    sed 's/^/    /' "$tmp/said"
  fi
}

# moved_to <真实路径>：它在要搬的一处里面时，印出搬完以后在哪里。
moved_to() {
  while IFS="$TAB" read -r _ src p dst _; do
    for from in "$src" "$p"; do
      case "$1/" in "$from"/*) printf '%s%s\n' "$dst" "${1#"$from"}"; return 0 ;; esac
    done
  done <"$tmp/moves"
  return 1
}
# fix_links <原来的目录> <备的一份>：指着旧位置的绝对链接、指到目录外面的相对链接，搬完就断了：改成搬完以后对的绝对路径。
fix_links() {
  (cd "$1" && find . -type l) >"$tmp/links"
  while IFS= read -r l; do
    l="${l#./}"; to=$(readlink "$1/$l"); abs="$to"
    [ -L "$2/$l" ] || continue
    case "$to" in
      /*) ;;
      *) d="$1/$l"; d="${d%/*}/$to"
         if [ -d "$d" ]; then abs=$(phys "$d"); elif [ -d "${d%/*}" ]; then abs="$(phys "${d%/*}")/${d##*/}"; else continue; fi
         case "$abs/" in "$1"/*) continue ;; esac ;;
    esac
    now=$(moved_to "$abs") || now="$abs"
    if [ "$now" != "$to" ]; then rm -f "$2/$l" && ln -s "$now" "$2/$l" || return 1; fi
  done <"$tmp/links"
}

# prepare：第二步。备好、核对、转换。原来的目录只读。
prepare() {
  step "$(t "复制并核对" "Copy and verify")"
  if [ -f "$M/stages" ]; then while IFS= read -r s; do scrap "$s"; done <"$M/stages"; fi
  i=0; : >"$M/stages"
  while IFS="$TAB" read -r cat _ p dst how stage; do
    i=$((i + 1))
    [ "$how" = copy ] || continue
    printf '%s\n' "$stage" >>"$M/stages"
    scrap "$stage"
    mkdir -p "$(dirname "$stage")"
    cp -pPR "$p" "$stage" 2>>"$LOG" || true   # 套接字拷不了的也算它失败：拷全了没有，由核对说
    find "$stage" \( -type s -o -type p \) -exec rm -f {} + 2>>"$LOG" || true
    mani "$p" "$M/was.$i" && mani "$stage" "$tmp/now" || die "无法读取 $(tilde "$p")" "could not read $(tilde "$p")"
    if ! alike "$M/was.$i" "$tmp/now"; then
      lacks "$M/was.$i" "$tmp/now" | head -n 10 >>"$LOG" || true
      die "$(tilde "$p") 的副本与原文件不一致" "the copy of $(tilde "$p") does not match the original"
    fi
    while IFS= read -r q; do rm -f "$stage/$q"; done <"$tmp/drop.$i"
    if [ "$cat" = state ] && [ -f "$stage/history.jsonl" ]; then
      had=$(awk -F "$TAB" -v i="$i" 'NR < i && $1 == "state" { print $6 }' "$tmp/moves" | tail -n 1)
      if [ -z "$had" ] || [ ! -f "$had/history.jsonl" ]; then had="$dst"; fi
      if [ -f "$had/history.jsonl" ]; then
        # 新的是接着旧的写下去的，就是同一份。
        n=$(wc -c <"$stage/history.jsonl"); if [ "$(head -c "$((${n:-0}))" "$had/history.jsonl" | cksum)" = "$(cksum <"$stage/history.jsonl")" ]; then rm -f "$stage/history.jsonl"
        else cat "$had/history.jsonl" >>"$stage/history.jsonl" || die "无法写入 $(tilde "$stage")" "could not write $(tilde "$stage")"; fi
        # 前一处的已经接在这一份里了，核对时不再找它。
        if [ "$had" != "$dst" ] && [ -f "$stage/history.jsonl" ]; then
          rm -f "$had/history.jsonl"; k=$(S="$had" awk -F "$TAB" '$6 == ENVIRON["S"] { print NR }' "$tmp/moves")
          C sed '/ \.\/history\.jsonl$/d' "$M/list.$k" >"$tmp/now" && cat "$tmp/now" >"$M/list.$k"
        fi
      fi
    fi
    fix_links "$p" "$stage" || die "无法写入 $(tilde "$stage")" "could not write $(tilde "$stage")"
    if [ "$cat" = data ] && [ "$BACK" = 0 ]; then conv_logs "$stage" "" || die "无法转换会话日志" "could not convert the session logs"; fi
    if [ "$cat" = config ] && [ -f "$stage/config.toml" ] && [ ! -L "$stage/config.toml" ]; then
      set_conf "$stage/config.toml" "" || die "无法转换 config.toml" "could not convert config.toml"
    fi
    mani "$stage" "$M/list.$i" || die "无法读取 $(tilde "$stage")" "could not read $(tilde "$stage")"
  done <"$tmp/moves"
  sync
  ok
}

# place <备的一份> <放到> <类>：改名放过去。那里已经有的目录，把里面缺的一个个放进去。中途断了再来一遍，接着放剩下的。
# 要换掉的文件（接起来的输入历史、断开以后新写的）先拷进备份。
place() {
  there "$1" || return 0
  if ! there "$2"; then mv "$1" "$2"; return; fi
  (cd "$1" && find . -type d) | C sort >"$tmp/dirs"
  while IFS= read -r q; do
    q="${q#.}"
    [ -d "$1$q" ] && ! there "$2$q" || continue
    mv "$1$q" "$2$q" || return 1
  done <"$tmp/dirs"
  (cd "$1" && find . ! -type d) >"$tmp/files"
  k=0
  while IFS= read -r q; do
    if there "$2/${q#./}"; then keep "$2/${q#./}" "$B/changed/$3" "${q#./}" && k=1 || return 1; fi
  done <"$tmp/files"
  [ "$k" = 0 ] || sync
  while IFS= read -r q; do mv -f "$1${q#.}" "$2${q#.}" || return 1; done <"$tmp/files"
  [ -z "$(find "$1" ! -type d)" ] && scrap "$1"
}
same_disk() { # same_disk <目录> <另一个目录>：里面的文件能不能直接改名过去
  one=$(find "$1/." -type f -user "$(id -u)" 2>/dev/null | head -n 1)
  [ -n "$one" ] && ln "$one" "$2/.same" 2>/dev/null && rm -f "$2/.same"
}
# stow <原来的目录> <备份里的>：整个移过去。不在一个分区的先拷、核对，再删原来的。
stow() {
  there "$1" || return 0
  if [ -L "$1" ]; then there "$2" || ln -s "$(phys "$1")" "$2" || return 1; rm -f "$1"; return; fi
  if ! there "$2"; then
    if same_disk "$1" "$B" && mv "$1" "$2" 2>>"$LOG"; then return 0; fi
    scrap "$2.partial"
    cp -pPR "$1" "$2.partial" 2>>"$LOG" || true
    find "$2.partial" \( -type s -o -type p \) -exec rm -f {} + 2>>"$LOG" || true
    mani "$1" "$tmp/a" && mani "$2.partial" "$tmp/b" && alike "$tmp/a" "$tmp/b" || return 1
    sync; mv "$2.partial" "$2" && sync || return 1   # 备份的名字落了盘才删：两个分区写入的先后不一定
  else
    # 上一次拷好了，没有删完：剩下的每一个都要在备份里才接着删。断开以后又写了新的，另外放一份，说出来。
    mani "$1" "$tmp/a" && mani "$2" "$tmp/b" || return 1
    lacks "$tmp/a" "$tmp/b" >"$tmp/newer"
    if [ -s "$tmp/newer" ]; then
      sed 's|^\./||' "$tmp/newer" | while IFS= read -r q; do printf '%s\n' "$(tilde "$2-later/$q")"; done >>"$tmp/later"
      stow "$1" "$2-later"; return
    fi
  fi
  scrap "$1" 2>>"$LOG" || ! holds "$1"
}
# lacks <清单> <清单>：前一份里的文件和链接，后一份里没有、或者不一样的。
lacks() { C awk 'NR == FNR { k[$0] = 1; next } /^[0-9l]/ && !($0 in k) { if (/^l/) sub(/^[^ ]+ /, ""); else sub(/^[0-9]+ +[0-9]+ +/, ""); print }' "$2" "$1"; }

# finish <是接着上一次做的：0|1>：第三步。每一步都可以再来一遍。
finish() {
  again_="$1"
  NEXT_ZH="迁移已经开始，再运行一次会继续完成："; NEXT_EN="The migration has started; run this again to continue it:"
  B=$(sed -n "s/^B$TAB//p" "$M/plan"); sed -n "s/^M$TAB//p" "$M/plan" >"$tmp/moves"; : >"$tmp/later"
  CHANGED=1
  step "$(t "放到新位置" "Put into place")"
  i=0
  while IFS="$TAB" read -r cat _ p dst how stage; do
    i=$((i + 1))
    if [ "$how" = link ]; then there "$dst" || { mkdir -p "$(dirname "$dst")" && ln -s "$p" "$dst"; }
    else place "$stage" "$dst" "$cat"; fi || die "无法写入 $(tilde "$dst")" "could not write $(tilde "$dst")"
  done <"$tmp/moves"
  sync
  ok
  # 原地的：新位置本来就有的，和链接指着的。
  step "$(t "转换" "Convert")"
  if [ "$BACK" = 1 ]; then conf=$(awk -F "$TAB" '$1 == "config" { print $4 }' "$tmp/moves"); conf="${conf:-$NEW/config}"
  else
    conf="$NEW/config"
    if [ -d "$NEW/data" ]; then conv_logs "$NEW/data" "$B/changed/data" || die "无法转换会话日志" "could not convert the session logs"; fi
  fi
  if there "$conf/config.toml"; then set_conf "$conf/config.toml" "$B/changed/config" || die "无法转换 config.toml" "could not convert config.toml"; fi
  ok
  step "$(t "核对" "Verify")"
  i=0
  while IFS="$TAB" read -r _ _ _ dst how _; do
    i=$((i + 1))
    [ "$how" = copy ] || continue
    mani "$dst" "$tmp/now" || die "无法读取 $(tilde "$dst")" "could not read $(tilde "$dst")"
    lacks "$M/list.$i" "$tmp/now" >"$tmp/miss"
    while IFS= read -r q; do
      q="${q%% -> *}"
      # 接着做的：上一次放好以后，新版可能已经用过了。
      if [ "$again_" = 1 ] && there "$dst/${q#./}"; then continue; fi
      printf '%s\n' "$dst/${q#./}" >>"$LOG"
      die "以下文件没有迁移完整：$(tilde "$dst/${q#./}")" "this file was not migrated correctly: $(tilde "$dst/${q#./}")"
    done <"$tmp/miss"
  done <"$tmp/moves"
  # 新版在搬以前记下的先后里没有搬进来的会话，`/sessions` 又只照它列：删掉，新版自己会重新生成。
  if [ "$BACK" = 0 ] && [ -s "$tmp/moves" ]; then rm -f "$NEW/data/recent" || die "无法删除 $(tilde "$NEW/data/recent")" "could not delete $(tilde "$NEW/data/recent")"; fi
  ok
  if [ -s "$tmp/moves" ]; then
    step "$(t "移动原来的目录到备份" "Move the original directories to the backup")"
    mkdir -p "$B" || die "无法建立 $(tilde "$B")" "could not create $(tilde "$B")"
    i=0; seen=" "
    while IFS="$TAB" read -r cat src p _ how _; do
      i=$((i + 1)); to="$B/$cat"
      case "$seen" in *" $cat "*) to="$B/$cat-2" ;; esac
      seen="$seen$cat "
      # 复制以后又写过的：新位置里没有，说出来。
      if [ "$how" = copy ] && [ -d "$src" ] && ! there "$to"; then
        if [ "$again_" = 0 ]; then find "$src" -type f -newer "$M/plan" 2>/dev/null | while IFS= read -r q; do printf '%s\n' "$(tilde "$to${q#"$src"}")"; done >>"$tmp/later"
        elif mani "$src" "$tmp/now"; then lacks "$tmp/now" "$M/was.$i" | sed "s|^\./||" | while IFS= read -r q; do printf '%s\n' "$(tilde "$to/$q")"; done >>"$tmp/later"; fi
      fi
      stow "$src" "$to" || die "无法将 $(tilde "$src") 移动到 $(tilde "$to")" "could not move $(tilde "$src") to $(tilde "$to")"
    done <"$tmp/moves"
    ok
    if [ "$BACK" = 1 ]; then rm -f "$M/from"
    elif [ ! -s "$M/from" ]; then cut -f1,2 "$tmp/moves" >"$M/from.new" && mv "$M/from.new" "$M/from"; fi
  fi
  sync
  rm -f "$M/plan" "$M/stages" "$M"/was.* "$M"/list.*
  NEXT_ZH=""; NEXT_EN=""
}

# 锁是一个链接，指着的就是进程号：建和删都是一步。
locked() { [ -n "${me:-}" ] && [ "$(readlink "$M/lock" 2>/dev/null)" = "$me" ]; }
unlock() { if locked; then rm -f "$M/lock"; fi; }
# 重新开机以后，同一个进程号可能是别的程序：连它开始的时刻一起记。
born() {
  if [ -r "/proc/$1/stat" ]; then sed 's/.*) //' "/proc/$1/stat" | cut -d' ' -f20
  else TZ=UTC0 LC_ALL=C ps -o lstart= -p "$1" 2>/dev/null | tr -s ' ' _; fi
}
stale() {
  [ -L "$M/lock" ] || return 1
  owner=$(readlink "$M/lock"); pid="${owner%%:*}"
  ! kill -0 "$pid" 2>/dev/null || [ "$owner" != "$pid:$(born "$pid")" ]
}
lock() {
  me="$$:$(born $$)"
  there "$NEW" || MADE=1
  mkdir -p "$M" 2>>"$LOG" || die "无法建立 $(tilde "$M")" "could not create $(tilde "$M")"
  if stale; then rm -f "$M/lock"; fi
  if ! ln -s "$me" "$M/lock" 2>>"$LOG"; then
    [ -L "$M/lock" ] || die "无法在 $(tilde "$M") 中建立符号链接" "could not create a symbolic link in $(tilde "$M")"
    pid=$(readlink "$M/lock" || true); pid="${pid%%:*}"
    refuse "另一个迁移正在运行（进程 ${pid:-?}）" "another migration is running (process ${pid:-?})"
  fi
}
# undo_prepare：第三步还没有开始就停下的，把备的一份删掉，像没有来过一样。
undo_prepare() {
  [ -n "${me:-}" ] || return 0
  if locked && [ ! -f "$M/plan" ]; then
    if [ -f "$M/stages" ]; then while IFS= read -r s; do scrap "$s"; done <"$M/stages"; fi
    rm -f "$M/stages" "$M/plan.new" "$M"/was.* "$M"/list.*
  fi
  unlock
  rmdir "$M" 2>/dev/null || true
  [ "${MADE:-0}" = 0 ] || rmdir "$NEW" 2>/dev/null || true   # 人自己建的空目录留着
}

# do_migrate <装完以后接着问的：0|1>
do_migrate() {
  auto="$1"
  umask 077   # 新建的目录只有自己能看；拷过来的照原来的权限
  [ "$SUDOED" = 0 ] || refuse "请用 ${SUDO_USER} 运行，前面不要加 sudo" "run this as $SUDO_USER, without sudo"
  case "$HOME$NEW${XDG_CONFIG_HOME:-}${XDG_DATA_HOME:-}${XDG_STATE_HOME:-}" in *"$TAB"* | *"
"*) refuse "目录名称中有制表符或者换行符" "the directory name has a tab or a line break" ;; esac
  case "$HOME" in /*) ;; *) refuse "HOME 不是绝对路径" "HOME is not an absolute path" ;; esac
  case "$NEW" in
    /*) ;;
    *) { refuse_line "$HOME_VAR 是相对路径，新版只使用绝对路径" "$HOME_VAR is a relative path; the new version accepts only absolute paths"
         hint_cmd "请改成绝对路径后再运行，例如：" "Change it to an absolute path and run this again, for example:" "export $HOME_VAR=\"\$PWD/$NEW\""; auto_next; } >&2
       exit 1 ;;
  esac
  if there "$NEW" && [ ! -d "$NEW" ]; then refuse "$(tilde "$NEW") 不是目录" "$(tilde "$NEW") is not a directory"; fi
  # 核对副本、找要转换的会话都靠 find。精简的系统可能没有它，那样两边都列不出文件，会被当成一样。
  command -v find >/dev/null 2>&1 || refuse_missing "需要 find" "find is required" findutils
  new_tmp
  if garbles; then
    set -- "$NEW"
    for k in config data state; do
      old_dirs "$k" >"$tmp/dirs"
      while IFS= read -r d; do set -- "$@" "$d"; done <"$tmp/dirs"
    done
    if ! plain_names "$@"; then
      if [ "$auto" = 1 ]; then SH_WORD=bash; hint_cmd "旧版的数据还没有迁移。请用 bash 运行：" "The data of the old version has not been migrated. Run with bash:" "$(later migrate)"; return 0; fi
      need_bash "$(same_args)" >&2; exit 1
    fi
  fi

  if [ "$BACK" = 0 ] && [ "$auto" = 0 ]; then
    prog=$(command -v litemiyu 2>/dev/null || true)
    [ -n "$prog" ] || prog="$BIN_DIR/litemiyu"
    if [ ! -x "$prog" ]; then
      { refuse_line "没有找到 mi" "mi was not found"; hint_cmd "请先安装新版：" "Install the new version first:" "$(again "")"; } >&2; exit 1
    fi
    not_foreign "$prog"
    if ! is_new "$prog"; then
      { refuse_line "$(tilde "$prog") 是旧版，请先更新" "$(tilde "$prog") is the old version; update it first"; hint_cmd "更新：" "Update:" "$(again "")"; } >&2; exit 1
    fi
  fi

  if [ -f "$M/plan" ]; then
    case "$(sed -n "s/^W$TAB//p" "$M/plan")" in back) was_back=1 ;; *) was_back=0 ;; esac
    if [ "$was_back" != "$BACK" ]; then
      BACK=$was_back
      { refuse_line "上一次的迁移还没有完成" "the previous migration has not finished"
        hint_cmd "请先继续完成它：" "Finish it first:" "$(again "$(if [ "$BACK" = 1 ]; then echo 'migrate back'; else echo migrate; fi)")"; } >&2
      exit 1
    fi
    refuse_running
    msg "  继续上一次没有完成的迁移。" "  Continuing the previous migration, which did not finish."
    printf '\n'
    lock; finish 1; conclude_migrate; return 0
  fi

  step "$(t "检查" "Check")"
  find_moves; look_paths; look_access; look_merge; look_space; look_work
  step_clear
  B="$NEW-backup-$(date +%Y%m%d-%H%M%S)"
  [ -w "$(dirname "$NEW")" ] || B="$NEW/backup-${B##*-backup-}"
  while there "$B"; do B="$B-2"; done
  if stale && [ ! -f "$M/stages" ]; then rm -f "$M/lock"; fi   # 上一次全做完了，只差开锁就被中断
  if [ ! -s "$tmp/moves" ] && [ "$logs" = 0 ] && ! grep -qv '^hand' "$tmp/rep"; then
    if [ "$auto" = 0 ]; then
      if [ "$BACK" = 1 ]; then conclude note "没有可以退回的数据" "There is no data to move back"
      else
        conclude ok "没有需要迁移的数据" "There is no data to migrate"
        undone "$NEW/data" | while IFS="$TAB" read -r n f; do [ "$n" != "?" ] || printf '%s\n' "$NEW/data/${f#./}"; done >"$tmp/odd"
        show_odd
      fi
      show_rest
      ancient_hint
    fi
    return 0
  fi
  refuse_running
  show_plan; show_rest
  printf '\n'
  if [ "$auto" = 1 ] && [ "$YES" = 0 ] && ! (exec </dev/tty) 2>/dev/null; then
    hint_cmd "旧版的数据还没有迁移。请运行以下命令：" "The data of the old version has not been migrated. Run:" "$(later "$ACT_WORD")"
    return 0
  fi
  confirm "$(t '确定要继续吗？[y/N]' 'Proceed? [y/N]')" || {
    if [ "$BACK" = 1 ]; then conclude note "已取消，没有改动任何文件" "Cancelled; no files were changed"
    else conclude note "程序已经是新版，数据还没有迁移" "The program is the new version; the data has not been migrated"; fi
    if [ "$auto" = 1 ]; then hint_cmd "以后可以运行以下命令迁移：" "To migrate later, run:" "$(later "$ACT_WORD")"; return 0; fi
    exit 1
  }
  refuse_running
  lock
  # 问话的时候，别的迁移可能已经做完了。
  while IFS="$TAB" read -r _ src _; do
    if [ -f "$M/plan" ] || ! there "$src"; then refuse "$(tilde "$src") 有变化，请再运行一次" "$(tilde "$src") has changed; run this again"; fi
  done <"$tmp/moves"
  cp "$tmp/rep" "$tmp/rep.said"
  if [ -s "$tmp/moves" ]; then prepare; refuse_running; else : >"$M/stages"; fi
  { printf 'W\t%s\nB\t%s\n' "$(if [ "$BACK" = 1 ]; then echo back; else echo forward; fi)" "$B"; sed "s/^/M$TAB/" "$tmp/moves"; } >"$M/plan.new"
  sync; mv "$M/plan.new" "$M/plan"
  finish 0
  conclude_migrate
}
# 撤回记录转换不了的会话：程序打不开它，又让人来运行这个命令，所以没有别的要迁移时也要列出来。
show_odd() {
  if [ -s "$tmp/odd" ]; then
    msg "  以下会话的撤回记录无法识别，没有转换，新版无法打开：" "  Undo records not recognized or converted; this version cannot open these sessions:"
    sed 's/\.migrating\(-2\)\{0,1\}\//\//' "$tmp/odd" | sort -u | while IFS= read -r f; do item "$f"; done
  fi
}
# ancient_hint：2026.11 的会话要用 2026.12.3 的转换工具，印出能整段复制的命令。转换以后再运行一次迁移，转换其中的撤回记录。
ancient_hint() {
  if [ "${ancient:-0}" = 0 ] || [ "$BACK" = 1 ]; then return 0; fi
  pf=$(detect_target >/dev/null 2>&1 && printf '%s' "$TARGET") || pf=""
  printf '\n'
  case "$pf" in
    linux-x86_64 | linux-aarch64 | linux-loongarch64 | macos-aarch64) ;;
    *) msg "  ${ancient} 个会话是 2026.11 或更早的格式，没有适合这台机器的转换工具。" "  Sessions in the format of 2026.11 or earlier: $ancient. No converter exists for this machine."
       return 0 ;;
  esac
  msg "  ${ancient} 个会话是 2026.11 或更早的格式。如果要在新版中打开，请运行以下命令转换：" \
      "  Sessions in the format of 2026.11 or earlier: $ancient. To open them, convert them with:"
  c="litemiyu-migrate-$LAST_OLD-$pf"
  if command -v curl >/dev/null 2>&1 || ! command -v wget >/dev/null 2>&1; then get="curl -fLO"; else get="wget"; fi
  printf '    %s\n' "$get $RELEASES/download/v$LAST_OLD/$c.tar.gz" "tar -xzf $c.tar.gz" "LITEMIYU_HOME=$(shq "$NEW") ./$c/litemiyu-migrate" "$(later migrate)"
}
conclude_migrate() {
  if [ "$BACK" = 1 ]; then conclude ok "已退回旧版的位置" "Moved back to where the old version keeps its data"
  else conclude ok "迁移完成" "Migration finished"; fi
  if [ -d "$B" ]; then
    msg "  备份        $(tilde "$B")" "  Backup      $(tilde "$B")"
    msg "              确认没有问题后可以删除" "              Delete it once everything works"
  fi
  show_odd
  if [ -s "$tmp/locked" ]; then
    msg "  以下文件没有写入权限，没有转换：" "  These files are not writable and were not converted:"; sed 's/^/    /' "$tmp/locked"
  fi
  if [ -s "$tmp/later" ]; then
    msg "  以下文件在复制以后又有改动，改动只在备份中：" "  Changed after they were copied; the changes are only in the backup:"
    sort -u "$tmp/later" | sed 's/^/    /'
  fi
  show_paths
  if [ "$BACK" = 1 ]; then
    # AUR、Homebrew 装的不能换成指定的版本，改了名字的包不能换成以前的，要先卸载。
    mine=$(command -v litemiyu 2>/dev/null || true); KIND=none; PKG=""
    case "$mine" in /*) identify "$mine" ;; esac
    case "$KIND $PKG" in aur* | brew* | *" mi-agent") hint_cmd "先卸载现在的版本：" "Remove the current version first:" "$DEL" ;; esac
    hint_cmd "安装旧版（把 ${LAST_OLD} 换成需要的版本）：" "Install the old version (replace $LAST_OLD with the one you want):" "$(later "--version $LAST_OLD")"
  else
    if [ -s "$tmp/moves" ]; then
      old_dirs cache | while IFS= read -r d; do if [ -z "$MI_AGENT_HOME" ] && holds "$d"; then
        msg "  缓存        $(tilde "$d")（不迁移，可以删除）" "  Cache       $(tilde "$d") (not migrated; can be deleted)"; fi; done
    fi
    msg "  退回旧版    $(later "migrate back")" "  Move back   $(later "migrate back")"
    ancient_hint
  fi
}

# user_copy：用 sudo 装、更新以后，那个用户自己的 ~/.local 里可能还有一份，通常排在 PATH 的前面。只看在不在，不用 root 运行它。
user_copy() {
  case "$SUDO_USER" in -* | *[!0-9A-Za-z._-]*) return 0 ;; esac
  h=$(eval "printf '%s' ~$SUDO_USER" 2>/dev/null) || return 0
  [ -f "$h/.local/lib/mi-agent/receipt" ] || [ -f "$h/.local/lib/litemiyu/receipt" ] || return 0
  printf '\n'
  msg "  ${SUDO_USER} 自己还有一份，是用这个脚本安装的，没有改动：" "  $SUDO_USER also has a separate copy installed by this script, left alone:"
  printf '    %s\n' "$h/.local/bin/litemiyu"
  hint_cmd "如果不需要它，请用 ${SUDO_USER} 运行以下命令卸载（不加 sudo）：" "If it is not needed, uninstall it as $SUDO_USER (without sudo):" "$(later uninstall 0)"
}

# to_migrate：从这里起失败、被打断都照迁移说。更新的结尾印过了，迁移还没有。
to_migrate() { ACTION=migrate; ACT_WORD=migrate; WANT=""; CHANGED=0; ENDED=0; words; }
# after_install <程序>：装好或者已经是最新的。装的是新版、旧版的数据还在的，接着迁移；装的是旧版、数据在新位置的，说怎样退回。
after_install() {
  [ "$MIGRATE_LATER" = 0 ] || return 0
  if [ "$SUDOED" = 1 ]; then
    if is_new "$1"; then
      printf '\n'
      hint_cmd "旧版的数据由各个用户自己迁移，请不加 sudo 运行：" "Each user migrates their own data, without sudo:" "$(later migrate 0)"
    fi
    user_copy; return 0
  fi
  [ -x "$1" ] || return 0
  [ -n "$tmp" ] || new_tmp
  found=0
  if [ ! -f "$M/plan" ] && [ -z "$MI_AGENT_HOME" ] && old_left; then
    found=1
    # 有数据要迁移的，从这里起就算在迁移：下面还要运行几份程序，那时被打断也要说数据还没有迁移。
    if [ ! -e "$NEW/config/config.toml" ] && is_new "$1"; then to_migrate; fi
  fi
  others_on_path "$1"
  if is_new "$1"; then
    # PATH 上排在前面的那一份还是旧版的：数据搬走以后它就找不到了，先不迁移。
    first=$(command -v litemiyu 2>/dev/null || true)
    if [ -x "$first" ] && ! is_new "$first"; then
      printf '\n'
      msg "  没有迁移数据。PATH 里排在前面的是旧版，它需要原来位置的数据：" "  The data was not migrated: the first copy on PATH is old and still needs it:"
      printf '    %s\n' "$(tilde "$first")"
      hint_cmd "请先更新或者移走它，然后再运行：" "Update it or move it away, then run:" "$(later migrate)"
      ENDED=1
      return 0
    fi
    if [ ! -f "$M/plan" ]; then
      # 设了 MI_AGENT_HOME 的，新旧用同一个目录，退回旧版以后还会写进去：每次都看有没有要转换的。
      if [ -z "$MI_AGENT_HOME" ]; then
        [ "$found" = 1 ] || return 0
        # 新位置已经在用：两边合并由人自己决定。
        if [ -e "$NEW/config/config.toml" ]; then
          printf '\n'
          hint_cmd "旧版的位置还有没有迁移的数据。需要时请运行：" "The old version's locations still hold data that was not migrated. To migrate it, run:" "$(later migrate)"
          return 0
        fi
      fi
    fi
    printf '\n'
    to_migrate
    scrap "$tmp"
    do_migrate 1; ENDED=1
  elif [ -z "$MI_AGENT_HOME" ] && { [ -e "$NEW/config/config.toml" ] || holds "$NEW/data/sessions"; }; then
    printf '\n'
    hint_cmd "这个版本不使用 $(tilde "$NEW")。如需将数据移回原来的位置，请运行：" "This version does not use $(tilde "$NEW"). To move the data back to where it was, run:" "$(later "migrate back")"
  fi
}

# ---- 卸载 ----

# data_dirs：这台机器上有的配置和数据，新旧两版的都算，一行一个。MI_AGENT_HOME 指的目录可能放着别的东西，只列里面自己的几样。
# 备份在 ~/.mi-agent 里面的（上一级不能写时）也只列这几样，备份才不会跟着删。
data_dirs() {
  if [ -n "$MI_AGENT_HOME" ] || ls -d "$NEW"/backup-* >/dev/null 2>&1; then
    for d in config data state cache .migrate config.migrating data.migrating state.migrating config.migrating-2 data.migrating-2 state.migrating-2; do printf '%s\n' "$NEW/$d"; done
    [ -n "$MI_AGENT_HOME" ] || for d in config data state cache; do old_dirs "$d"; done
  else printf '%s\n' "$NEW"; for d in config data state cache; do old_dirs "$d"; done; fi | while IFS= read -r d; do
    if [ -e "$d" ] || [ -L "$d" ]; then printf '%s\n' "$d"; fi
  done
}
# backups：迁移留下的备份。
backups() { for d in "$NEW"-backup-* "$NEW"/backup-*; do if [ -d "$d" ]; then printf '%s\n' "$d"; fi; done; }
items() { printf '%s\n' "$1" | while IFS= read -r d; do item "$d"; done; }

# 当前用户的 mi 进程：一行一个，进程号在前。shell 集成留在各终端后面的那个进程单列（workers），别的是 windows。
procs() {
  procs_here | while IFS="$TAB" read -r pid _; do
    a=$(args_of "$pid"); [ -z "$a" ] || printf '%s %s\n' "$pid" "$a"
  done
}
# 旧版的叫 worker，新版的就是在 shell 里说话的那一个。只看头两个参数：问的话里也可能有这几个字。
workers() { procs | awk '$3 == "shellhook" && $4 ~ /^(worker|say|report)$/ { print $1 }'; }
windows() { procs | awk '!($3 == "shellhook" && $4 ~ /^(worker|say|report)$/)'; }

# 装了 shell 集成的启动文件：一行一个「shell 名 文件」。认的是 `mi shellhook install` 写的那一行记号，改名以前的也认。
HOOK_MARK="# >>> mi-agent shellhook >>>"
HOOK_END="# <<< mi-agent shellhook <<<"
WAS_HOOK_MARK="# >>> litemiyu shellhook >>>"
WAS_HOOK_END="# <<< litemiyu shellhook <<<"
FISH_HOOK="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/mi-agent-shellhook.fish"
WAS_FISH_HOOK="${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/litemiyu-shellhook.fish"
hooked() { grep -qF -e "$HOOK_MARK" -e "$WAS_HOOK_MARK" "$1" 2>/dev/null; }
# block <文件> <开头> <结尾> [<另一种开头> <另一种结尾>]：文件里这样一段，一行一个「行号:内容」。
# 人照着它删，所以缺了结尾的只列开头那一行，后面的是人自己写的。
block() {
  awk -v b="$2" -v e="$3" -v b2="${4:-$2}" -v e2="${5:-$3}" '
    { line = sprintf("    %d:%s\n", NR, $0) }
    $0 == b || $0 == b2 { printf "%s", head; head = got = line; end = $0 == b ? e : e2; next }
    head != "" { got = got line; if ($0 == end) { printf "%s", got; head = "" } }
    END { printf "%s", head }' "$1"
}
# left_hooks：卸载以后启动文件里还在的 shell 集成（没能移除的，或者找不到程序、没有去移除的），印出要删的确切的行。
left_hooks() {
  for f in "$HOME/.bashrc" "${ZDOTDIR:-$HOME}/.zshrc"; do
    if hooked "$f"; then
      printf '\n'
      msg "  $(tilde "$f") 里还有 mi 的 shell 集成。请打开这个文件，" \
          "  $(tilde "$f") still has mi's shell integration. Open the file and"
      msg "  删除下面这几行（冒号前面是行号）：" "  delete these lines (line number before the colon):"
      block "$f" "$HOOK_MARK" "$HOOK_END" "$WAS_HOOK_MARK" "$WAS_HOOK_END"
    fi
  done
  for f in "$FISH_HOOK" "$WAS_FISH_HOOK"; do
    hooked "$f" || continue
    printf '\n'
    hint_cmd "mi 的 fish 集成还在，请删除它的文件：" \
             "mi's fish integration is still there; delete its file:" "rm $(show_path "$f")"
  done
}
# left_path：安装时加进 PATH 的那几行。那个目录别的程序也会用，不替人删，只说在哪里。
left_path() {
  for f in "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.zprofile" "${ZDOTDIR:-$HOME}/.zshrc" "$HOME/.profile" \
           "${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/local-bin-path.fish"; do
    path_marked "$f" || continue
    printf '\n'
    msg "  安装时在 $(tilde "$f") 里加的 PATH 设置没有删除，" "  The PATH lines added to $(tilde "$f") at installation"
    msg "  其他程序可能也要用它。不需要时可以自行删除下面这几行（冒号前面是行号）：" \
        "  are kept, as other programs may use them. Delete them if not needed:"
    block "$f" "$MARK_BEGIN" "$MARK_END" "$WAS_MARK_BEGIN" "$WAS_MARK_END"
  done
}
hook_files() {
  for pair in "bash:$HOME/.bashrc" "zsh:${ZDOTDIR:-$HOME}/.zshrc" "fish:$FISH_HOOK" "fish:$WAS_FISH_HOOK"; do
    if hooked "${pair#*:}"; then printf '%s %s\n' "${pair%%:*}" "${pair#*:}"; fi
  done
}

# shell 配置文件里提到 litemiyu、mi-agent 的行（安装脚本加的 PATH 那一段、shell 集成那一段不算，由 left_path、left_hooks 单列）：
# 脚本不动，只提醒。只写着 mi 的不列：那可能是别的词、别的程序。
leftover_lines() {
  awk -v b="$MARK_BEGIN" -v e="$MARK_END" -v hb="$HOOK_MARK" -v he="$HOOK_END" \
      -v b2="$WAS_MARK_BEGIN" -v e2="$WAS_MARK_END" -v hb2="$WAS_HOOK_MARK" -v he2="$WAS_HOOK_END" '
    $0 == b || $0 == b2 { skip = 1; next }
    skip { if ($0 == e || $0 == e2) skip = 0; next }
    $0 == hb || $0 == hb2 { hook = 1; next }
    hook { if ($0 == he || $0 == he2) hook = 0; next }
    /litemiyu|LITEMIYU_|mi-agent|MI_AGENT_/ { printf "    %d:%s\n", NR, $0 }' "$1"
}

item() { printf '    %s\n' "$(tilde "$1")"; }

# sudo_note：用 sudo 卸载时没有碰的：各个用户的配置、数据和 shell 集成。印出那个用户自己删除它们的命令（不带 sudo）。
sudo_note() {
  printf '\n'
  msg "  用 sudo 运行时脚本不动家目录：各个用户的配置、数据和 shell 集成都还在。" \
      "  Run with sudo, the script leaves every home directory alone: each user's"
  [ "$ZH" = 1 ] || printf '  %s\n' "configuration, data and shell integration are still there."
  hint_cmd "如果要删除 ${SUDO_USER} 的配置和数据，请用 ${SUDO_USER} 运行以下命令（不加 sudo）：" \
           "To delete them for $SUDO_USER, run this as $SUDO_USER (without sudo):" "$(later "$(args purge "" 0)" 0)"
}

# look_purge：MI_AGENT_HOME 是相对路径、家目录或者它的上级时，里面的 data、config 多半不是我们的，不替人删。
look_purge() {
  [ -n "$MI_AGENT_HOME" ] || return 0
  case "$NEW" in /*) ;; *) refuse "$HOME_VAR 是相对路径，请改成绝对路径" "$HOME_VAR is a relative path; change it to an absolute path" ;; esac
  if garbles && ! plain_names; then need_bash "$(same_args)" >&2; exit 1; fi
  up=$(phys "$NEW"); up="${up%/}"   # 在 bash 里，直接写在 case 里的空的 "${up%/}" 对不上
  case "$(phys "$HOME")/" in "$up"/*) ;; *) return 0 ;; esac
  {
    refuse_line "$HOME_VAR 是家目录或者它的上级" "$HOME_VAR is your home directory or a parent of it"
    msg "  以下目录中可能有其他程序的文件，请自行删除 mi 的部分：" "  These directories may hold files of other programs; delete mi's yourself:"
    data_dirs | while IFS= read -r d; do item "$d"; done
    hint_cmd "只卸载程序，请运行：" "To remove only the program, run:" "$(again uninstall)"
  } >&2
  exit 1
}

do_uninstall() { # do_uninstall <purge: 0|1>
  purge="$1"
  abs_dirs
  if [ "$purge" = 1 ] && [ "$SUDOED" = 0 ]; then look_purge; fi
  kind=none
  # 没有收据的是断在半路的（placed）：系统包装着的，两样一起卸载。
  half=0; if [ ! -f "$RECEIPT" ] && placed "$HAVE_LIB"; then half=1; fi
  if [ -f "$RECEIPT" ]; then kind=local
  elif command -v pacman >/dev/null 2>&1 && [ -n "$(aur_installed)" ]; then kind=aur
  elif brew_installed; then kind=brew
  elif [ "$half" = 1 ]; then kind=local
  fi
  # 上一次断在删掉收据以后的，只剩空的目录：接着收掉。
  swept=0
  if [ "$kind" = none ]; then for d in "$LIB_DIR" "$WAS_LIB"; do if sweep_lib "$d"; then swept=1; fi; done; fi
  other=0
  if [ "$kind" = none ]; then
    if [ "$purge" = 0 ]; then
      if [ "$swept" = 1 ]; then conclude ok "已卸载 mi" "Uninstalled mi"; exit 0; fi
      other_install || conclude note "${NOT_ZH}：没有找到用这个脚本安装的 mi" "$NOT_EN: no mi installed by this script was found"
      exit 0
    fi
    if other_install; then other=1; fi
  fi
  # 用 sudo 运行的：HOME、XDG_* 可能还是原来那个用户的，配置、数据、shell 集成一律不碰，只删程序（结尾说明怎么删别的）。
  keep_homes=0
  if [ "$SUDOED" = 1 ]; then
    keep_homes=1
    if [ "$kind" = none ]; then
      [ "$other" = 1 ] || other_install || conclude note "${NOT_ZH}：没有找到用这个脚本安装的 mi" "$NOT_EN: no mi installed by this script was found"
      sudo_note
      exit 0
    fi
  fi
  if [ "$purge" = 1 ] && [ "$keep_homes" = 0 ] && windows | grep -q .; then
    {
      refuse_line "mi 正在运行，请先退出它，再删除数据" "mi is running; quit it before deleting its data"
      msg "  请在 mi 的窗口中输入 /exit 并按回车，" "  To quit, type /exit in mi and press Enter,"
      msg "  或者在输入框为空时按 Ctrl+D。" "  or press Ctrl+D while the input box is empty."
      login_hint
      printf '\n'
      msg "  还在运行的 mi（进程号、命令）：" "  mi processes still running (process ID, command):"
      windows | awk '{ $1 = $1; print "    " $0 }'
      pids=$(windows | awk '{ printf "%s%s", s, $1; s = " " }')
      # shellcheck disable=SC2086
      procs_here | unsure $pids
      hint_cmd "找不到它的窗口的，可以用下面这一条结束它们：" "If you cannot find its window, end them with:" "kill $pids"
      printf '\n'
      hint_cmd "退出以后再运行：" "Then run:" "$(again "$(same_args)")"
    } >&2
    exit 1
  fi

  existing=""
  if [ "$keep_homes" = 0 ]; then existing=$(data_dirs); fi
  if [ "$kind" = none ] && [ -z "$existing" ]; then
    if [ "$swept" = 1 ]; then conclude ok "已卸载 mi" "Uninstalled mi"
    elif [ "$other" = 0 ]; then
      conclude note "${NOT_ZH}：没有找到用这个脚本安装的 mi，也没有它的配置和数据" \
                    "$NOT_EN: no mi installed by this script, and no configuration or data, was found"
    fi
    exit 0
  fi
  if [ "$other" = 1 ]; then printf '\n'; fi

  # shell 集成要趁程序还在的时候让它自己撤：找得到程序的才列出来。
  case "$kind" in
    local) prog="$HAVE_LIB/current/litemiyu" ;;
    *) prog=$(command -v litemiyu 2>/dev/null || true) ;;
  esac
  hooks=""
  if [ "$keep_homes" = 0 ] && [ -n "$prog" ] && [ -x "$prog" ] && ! foreign "$prog"; then hooks=$(hook_files); fi

  msg "  将要删除" "  Will delete"
  if [ "$kind" = local ] || [ "$half" = 1 ]; then
    bin=$(receipt_get bin); bin=$(dirname "${bin:-$BIN_DIR/litemiyu}")
    for c in $COMMANDS; do ! into_lib "$bin/$c" || item "$bin/$c"; done
    for d in "$LIB_DIR" "$WAS_LIB"; do if [ -f "$d/receipt" ] || placed "$d"; then item "$d"; fi; done
  fi
  case "$kind" in
    aur) PKG=$(pac_names "$(aur_name)"); msg "    pacman 包 ${PKG}（sudo pacman -R ${PKG}）" "    the pacman package $PKG (sudo pacman -R $PKG)" ;;
    brew) PKG=$(brew_name); msg "    Homebrew 安装的 ${PKG}（$(brew_rm)）" "    $PKG from Homebrew ($(brew_rm))" ;;
  esac
  if [ "$purge" = 1 ]; then
    items "$existing"
  elif [ -n "$existing" ]; then
    msg "  将会保留（配置、会话、记忆）" "  Will keep (configuration, sessions, memory)"
    items "$existing"
  fi
  if [ -n "$hooks" ]; then
    msg "  将要修改（移除 mi 的 shell 集成）" "  Will edit (to remove mi's shell integration)"
    printf '%s\n' "$hooks" | while read -r _ file; do item "$file"; done
  fi
  printf '\n'
  confirm "$(t '确定要继续吗？[y/N]' 'Proceed? [y/N]')" || {
    conclude note "已取消，没有删除任何东西" "Cancelled; nothing was deleted"
    exit 1
  }

  if [ -n "$hooks" ]; then
    set -f; old_ifs="$IFS"; IFS='
'
    for line in $hooks; do
      IFS="$old_ifs"
      sh_name="${line%% *}"; file="${line#* }"
      hooked "$file" || continue   # fish 新旧两个文件，去掉前一个时一起去掉了
      step "$(t "移除 $sh_name 的 shell 集成（$(tilde "$file")）" "Remove the $sh_name shell integration ($(tilde "$file"))")"
      CHANGED=1
      if run "$prog" shellhook uninstall --shell "$sh_name" </dev/null; then
        ok
      else
        step_failed
        msg "    无法移除。需要删除的行列在最后。" "    Could not remove it. The lines to delete are listed at the end."
      fi
    done
    IFS="$old_ifs"; set +f
  fi
  # shell 集成留在各终端后面的进程：程序都要删了，让它们退出（ps -u 只列这个用户的：用 sudo 时是 root 自己的）。
  for pid in $(workers); do kill "$pid" 2>/dev/null || true; done

  if [ "$kind" = local ] || [ "$half" = 1 ]; then
    step "$(t "删除程序（$(tilde "$HAVE_LIB")）" "Delete the program ($(tilde "$HAVE_LIB"))")"
    CHANGED=1
    for c in $COMMANDS; do drop_link "$bin/$c"; drop_link "$bin/$c.new"; done
    # 两个都有的是断在更新的中途。记着装过的那一个最后删，断了再运行一次还认得出来。
    for d in "$LIB_DIR" "$WAS_LIB" "$HAVE_LIB"; do if [ -f "$d/receipt" ] || placed "$d"; then clear_lib "$d"; fi; done
    ok
  fi
  case "$kind" in
    aur)
      # shellcheck disable=SC2086 # 可能是两个包
      as_root "$(t "用 pacman 卸载 $PKG" "Remove $PKG with pacman")" pacman -R --noconfirm $PKG || die "pacman -R 没有成功" "pacman -R failed"
      CHANGED=1
      ok ;;
    brew)
      step "$(t "用 Homebrew 卸载 $PKG" "Remove $PKG with Homebrew")"
      run brew uninstall --force "$PKG" || die "brew uninstall 没有成功" "brew uninstall failed"
      CHANGED=1
      ok ;;
  esac
  # 换名字断在中途的，另一个目录里没有收据，只有空的 releases。
  for d in "$LIB_DIR" "$WAS_LIB"; do sweep_lib "$d" || true; done
  if [ "$purge" = 1 ] && [ -n "$existing" ]; then
    step "$(t "删除配置和数据" "Delete the configuration and data")"
    CHANGED=1
    old_ifs="$IFS"; IFS='
'
    set -f
    # 链接只删链接，内容还在原处：最后说出来。
    kept=$(for dir in $existing; do for l in "$dir" "$dir/config" "$dir/data" "$dir/state"; do if [ -L "$l" ] && [ -d "$l" ]; then phys "$l"; fi; done; done)
    for dir in $existing; do scrap "$dir" 2>>"$LOG" || true; done
    set +f; IFS="$old_ifs"
    rmdir "$NEW" 2>/dev/null || true
    left=$(data_dirs)
    [ -z "$left" ] || die "无法删除 $(tilde "$(printf '%s\n' "$left" | head -n 1)")" "could not delete $(tilde "$(printf '%s\n' "$left" | head -n 1)")"
    ok
  fi

  if [ "$kind" = none ]; then conclude ok "已删除 mi 的配置和数据" "Deleted mi's configuration and data"
  elif [ "$purge" = 1 ] && [ "$keep_homes" = 0 ]; then conclude ok "已卸载 mi，并删除了配置和数据" "Uninstalled mi and deleted its configuration and data"
  else conclude ok "已卸载 mi" "Uninstalled mi"; fi
  if [ -n "$hooks" ]; then
    msg "  已经打开的终端要重新打开，shell 集成才会去掉。" "  Open terminals keep the shell integration until you reopen them."
  fi
  if [ "$purge" = 0 ] && [ -n "$existing" ]; then
    hint_cmd "配置和数据仍然保留。如果要删除它们，请运行：" "The configuration and data are kept. To delete them too, run:" \
             "$(later "$(args purge "" "$YES")")"
  fi
  if [ "$keep_homes" = 1 ]; then sudo_note; return 0; fi
  if [ -n "${kept:-}" ]; then
    msg "  以下目录由符号链接指向，只删除了链接，内容没有删除：" "  Only the symbolic links to these directories were deleted, not their content:"
    items "$kept"
  fi
  if [ "$purge" = 1 ] && [ -n "$(backups)" ]; then
    msg "  迁移时的备份没有删除，不需要时请自行删除：" "  The backups made by the migration are kept; delete them if you do not need them:"
    items "$(backups)"
  fi

  left_hooks
  left_path
  for rc in "$HOME/.bashrc" "$HOME/.bash_profile" "$HOME/.zshrc" "$HOME/.zprofile" "$HOME/.profile" \
            "${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish" "$FISH_HOOK" "$WAS_FISH_HOOK"; do
    [ -f "$rc" ] || continue
    case "$rc" in "$FISH_HOOK" | "$WAS_FISH_HOOK") ! hooked "$rc" || continue ;; esac   # 整个文件都是 shell 集成，上面列过了
    lines=$(leftover_lines "$rc")
    if [ -n "$lines" ]; then
      printf '\n'
      msg "  $(tilde "$rc") 里还有提到这个程序的行，程序卸载以后这些行可能会报错。" \
          "  $(tilde "$rc") still mentions this program; these lines may fail now."
      msg "  请打开这个文件，删除下面这几行（冒号前面是行号）：" \
          "  Open the file and delete these lines (line number before the colon):"
      printf '%s\n' "$lines"
    fi
  done
}

# ---- 开始 ----

case "$ACTION" in
  install) title=$(t "mi 安装程序" "mi installer") ;;
  migrate) title=$(t "mi 迁移程序" "mi migration") ;;
  *) title=$(t "mi 卸载程序" "mi uninstaller") ;;
esac
printf '%s%s%s\n\n' "$BOLD" "$title" "$RESET"

d="${TMPDIR:-/tmp}"
(exec 3>&2) || exec 2>/dev/null; exec 3>&2   # 标准错误可能是关着的
trap on_exit EXIT
set_traps
LOG=$(mktemp "${d%/}/mi-agent-install.XXXXXX" 2>/dev/null) || LOG=/dev/null

[ -n "$HOME" ] || refuse "没有设置环境变量 HOME，无法确定家目录的位置" "HOME is not set, so the home directory is unknown"
[ -z "$WANT" ] || clean "$WANT" || refuse "版本号 $(shq "$WANT") 不正确" "$(shq "$WANT") is not a version number"
case "$ACTION" in
  install) do_install ;;
  uninstall) do_uninstall 0 ;;
  purge) do_uninstall 1 ;;
  migrate) do_migrate 0 ;;
esac
