#!/bin/bash
# shellcheck disable=SC2016,SC2088 # 单引号里的 $ 是写给假工具、沙箱里的 sh 的；~ 只是印出来的字
# 不联网、不动真系统地把 install.sh 走一遍：装到 ~/.local、AUR、Homebrew 三路，已经用 npm、deb 等别的方式装过的，成功的和失败的，卸载、purge，
# 每一种核对退出码、结尾那一行、文件系统的结果、假工具收到的调用。tools/pty-drive.py 里跑。migrate 的测试在 tools/migrate-test.py。
#
#   tools/install-test.sh                  用找得到的每一种 sh 各跑一遍整套（dash、bash --posix、busybox sh、zsh 的 sh 模式）
#   tools/install-test.sh --shell bash     只用其中一种（dash、bash、busybox、zsh）
#   tools/install-test.sh --every 4        断在中途的几组每 4 处断一次，默认每一处都断
#
# 怎么保证不碰真的系统：
# - 每一种情形一个沙箱（target/install-test/<sh>/<情形>/），HOME、TMPDIR 都指到沙箱里，环境用 env -i 清空。
# - PATH 里只有沙箱的目录：假的 curl、uname、id、ps、sudo、sysctl、pacman、makepkg、fakeroot、brew（只记下被怎么调，
#   照夹具答），加上 install.sh 要用的几个基本命令的链接。真的 sudo、pacman、makepkg、brew、curl、wget、su 都不在 PATH 里，
#   每一种 sh 开跑以前用 command -v 核对一遍，不对就停。ps 也是假的。脚本只认 HOME 和自己一样的
#   litemiyu，沙箱里的 HOME 是沙箱的，这台机器上真在跑的不会被当成它的。
# - 有 bwrap 时整个套在里面：根目录只读、只有 target/install-test 可写、断网（--unshare-net）、没有控制终端（--new-session）。
#   假工具放在仓库的 target/ 下，不放 /tmp（bwrap 后挂的 /tmp 会盖掉放在那里的东西）。没有 bwrap 的照样跑，印一句没断网。
set -u
D=$(cd "$(dirname "$0")/.." && pwd)
W=$D/target/install-test
V_OLD=2026.11.2
V_NEW=2027.0.1
V_SHOWN=2026.12.3   # 说明里举例的那一版，改名以前的最后一版
# 程序旁边带着随程序装的工具（tools/web）的两版：只用 --version 装（最新版的跳转还是 V_NEW，那一版和以前的版本一样不带工具）。
V_SK1=2027.0.2
V_SK2=2027.0.3
# 改名以后的版本：包叫 mi-agent，三个程序 mi、mi-config、mi-mcp，另有一个链接 litemiyu -> mi。漏了配置程序的，
V_TWO=2027.1.0
V_TORN=2027.1.1
# 漏了 mi-mcp 的，和它在这台机器上运行不了的。
V_THREE=2027.2.0
V_LOST=2027.2.1
V_DEAD=2027.2.2
V_MI=2027.3.0
ONLY=""; EVERY=1
while [ $# -gt 0 ]; do
  case "$1" in
    --shell) ONLY=$2; shift ;;
    --every) EVERY=$2; shift ;;
    *) echo "用法：tools/install-test.sh [--shell dash|bash|busybox|zsh] [--every <N>]" >&2; exit 2 ;;
  esac
  shift
done

rm -rf "$W"
mkdir -p "$W/fixtures" "$W/bin" "$W/bin-busybox" "$W/tools-arch" "$W/tools-brew"
ENV_BIN=$(command -v env)
# 拷去改了名字当 litemiyu 的。新的 Ubuntu 上几个基本命令是同一个程序，照自己的名字办事，改了名字就不能用，GNU 的那一个另叫 gnusleep（cat 也是，叫 gnucat）。
SLEEP=$(type -P gnusleep || type -P sleep)

# ---- 假工具 ----
fake() { # fake <目录> <名字>，内容从标准输入来
  cat >"$1/$2"
  chmod +x "$1/$2"
}
fake "$W/bin" curl <<'EOF'
#!/bin/sh
# 假 curl：记下调用；照地址从 $FAKE/web 里给文件。-I 的（查最新版的跳转）答 <路径>.redirect 里写的地址。
# 有 -o 的存到那里；带 O 的（-fLO）存成当前目录下地址的最后一段；都没有的写到标准输出（curl … | sh 取脚本）。
echo "curl $*" >>"$FAKE/calls"
out=""; url=""; head=0; remote=0
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out=$2; shift ;;
    -w|--proto) shift ;;
    -*I*) head=1 ;;
    -*O*) remote=1 ;;
    -*) ;;
    *) url=$1 ;;
  esac
  shift
done
path=${url#https://}
if [ "$head" = 1 ]; then
  if [ -f "$FAKE/web/$path.redirect" ]; then cat "$FAKE/web/$path.redirect"; exit 0; fi
  echo "curl: (6) Could not resolve host: ${path%%/*}" >&2; exit 6
fi
if [ "$remote" = 1 ]; then out=${url##*/}; fi
if [ -f "$FAKE/web/$path" ]; then
  if [ -n "$out" ]; then cp "$FAKE/web/$path" "$out"; else cat "$FAKE/web/$path"; fi
  exit 0
fi
echo "curl: (22) The requested URL returned error: 404" >&2
exit 22
EOF
fake "$W/bin" uname <<'EOF'
#!/bin/sh
case "$1" in
  -s) cat "$FAKE/os" ;;
  -m) cat "$FAKE/arch" ;;
  -o) if [ -f "$FAKE/osname" ]; then cat "$FAKE/osname"; else echo GNU/Linux; fi ;;
  *) cat "$FAKE/os" ;;
esac
EOF
fake "$W/bin" id <<'EOF'
#!/bin/sh
# 假 id：假 sudo 起的（FAKE_SUDO）和夹具写了 uid 的照它答，别的是普通用户 1000。
if [ -n "${FAKE_SUDO:-}" ]; then echo 0; elif [ -f "$FAKE/uid" ]; then cat "$FAKE/uid"; else echo 1000; fi
EOF
fake "$W/bin" ps <<'EOF'
#!/bin/sh
# 假 ps：有 /proc 的机器上脚本不用它。$FAKE/ps 里一行一个「进程号 终端 ucomm comm」：macOS 的 ucomm 是真的文件名，comm 是启动时写的那个字。
echo "ps $*" >>"$FAKE/calls"
[ -f "$FAKE/ps" ] || exit 0
case "$*" in
  *"-o pid=,tty=,ucomm=,comm=") cat "$FAKE/ps" ;;
  "-o args= -p "*) sed -n "s/^$4 [^ ]* [^ ]* //p" "$FAKE/ps" ;;
esac
EOF
# 假 lsof：$FAKE/lsof 里一行一个「进程号 程序的文件」，没有写的什么都不印；文件写成 - 的像已经删掉的，只有系统的库。
# 不是 UTF-8 的什么都不印（真的会把汉字印成编码）。
mkdir -p "$W/tools-lsof"
fake "$W/tools-lsof" lsof <<'EOF'
#!/bin/sh
echo "lsof $*" >>"$FAKE/calls"
[ "$1 $2 $4 $5 $6" = "-a -p -d txt -Fn" ] || exit 1
case "${LC_ALL:-}" in *.UTF-8) ;; *) exit 1 ;; esac
f=$(sed -n "s/^$3 //p" "$FAKE/lsof" 2>/dev/null); [ -n "$f" ] || exit 1
printf 'p%s\n' "$3"; [ "$f" = - ] || printf 'ftxt\nn%s\n' "$f"; printf 'ftxt\nn/usr/lib/dyld\n'
EOF
mkdir -p "$W/tools-su" "$W/tools-owner" "$W/tools-wget" "$W/tools-apt" "$W/tools-termux" "$W/tools-js" "$W/tools-deb" "$W/tools-rpm"
# 假的包管理器共用。put <版本> <目录>：把那一版发行包里的程序放进目录，先删旧的再放新的，中间断了就两头都没有。
# 系统的根目录是 $SYSROOT，没有设的是 $FAKE/root。$FAKE/locked 有时像被别的程序占着。$FAKE/breaks 有时装到一半失败：
# 空的，删了旧的就失败；写着字的，照那一种断法（各个包管理器断在哪里不一样，见各自的说明）。
fake "$W/bin" put <<'EOF'
#!/bin/sh
mkdir -p "$2"
at=$FAKE/web/github.com/miyu-agent/mi/releases/download/v$1
if [ -f "$at/mi-agent-$1-linux-x86_64.tar.gz" ]; then n=mi-agent-$1-linux-x86_64; set -- "$1" "$2" litemiyu mi mi-config mi-mcp
else n=litemiyu-$1-linux-x86_64; set -- "$1" "$2" litemiyu litemiyu-config litemiyu-mcp; fi
to=$2; shift 2
for f; do rm -f "$to/$f"; done
if [ -f "$FAKE/breaks" ] && [ ! -s "$FAKE/breaks" ]; then exit 1; fi
tar -xzof "$at/$n.tar.gz" -C "$to" || exit 1
# 主程序最后放。
for f in litemiyu-mcp litemiyu-config mi-mcp mi-config litemiyu mi; do [ ! -e "$to/$n/$f" ] || mv "$to/$n/$f" "$to/$f"; done
rm -r "$to/$n"
EOF
# pkgdb：假 dpkg、rpm、pacman 的账本，$R/db 里一行一个「包 版本」，程序都在 $R/usr/bin。
#   ver <包>      印版本，没有装的失败       owner <文件>    印它是哪个包的
#   add <包> <版本>  放程序、记一笔           del <包>        删掉它的程序和那一笔
fake "$W/bin" pkgdb <<'EOF'
#!/bin/sh
R=${SYSROOT:-$FAKE/root}; at=$R/usr/bin
# 每个包有哪几个程序。AUR 上占名字的 mi-agent 2026.12.3 只有 mi；以后 pacman 的 mi-agent 是只依赖 mi-agent-bin 的空包。
files() {
  case "$1 $2" in
    litemiyu*) echo litemiyu litemiyu-config litemiyu-mcp ;;
    "mi-agent 2026.12.3"*) echo mi ;;
    "mi-agent "*) [ -n "${META:-}" ] || echo mi mi-config mi-mcp litemiyu ;;
    mi-agent-bin*) echo mi mi-config mi-mcp litemiyu ;;
    *) echo mi ;;
  esac
}
ver() { while read -r n v; do [ "$n" != "$1" ] || { echo "$v"; return 0; }; done 2>/dev/null <"$R/db"; return 1; }
case "$1" in
  ver) ver "$2" ;;
  owner)
    [ "$(readlink -f "$(dirname "$2")")" = "$(readlink -f "$at")" ] || exit 1
    while read -r n v; do for f in $(files "$n" "$v"); do [ "$f" != "${2##*/}" ] || { echo "$n"; exit 0; }; done; done 2>/dev/null <"$R/db"
    exit 1 ;;
  add)
    mkdir -p "$at"; pkgdb forget "$2"; echo "$2 $3" >>"$R/db"
    case "$2 $3" in
      "mi-agent 2026.12.3"*) ln -sf litemiyu "$at/mi" ;;
      litemiyu* | mi-agent-bin* | mi-agent*) [ -z "$(files "$2" "$3")" ] || put "${3%-*}" "$at" ;;
      *) printf '#!/bin/sh\necho "mi 0.4 (%s)"\n' "$2" >"$at/mi"; chmod +x "$at/mi" ;;
    esac ;;
  del) v=$(ver "$2") || exit 1; for f in $(files "$2" "$v"); do rm -f "$at/$f"; done; pkgdb forget "$2" ;;
  forget) [ ! -f "$R/db" ] || { grep -v "^$2 " "$R/db" >"$R/db.new"; mv "$R/db.new" "$R/db"; } ;;
esac
EOF
fake "$W/tools-deb" dpkg-query <<'EOF'
#!/bin/sh
# 真的在找不到时印「no path found matching pattern」，退出 1。
if [ "$1" = -W ]; then if [ -f "$FAKE/held" ]; then printf hold; else printf install; fi; exit; fi
[ "$1" = -S ] || exit 2
if p=$(pkgdb owner "$2"); then echo "$p: $2"; exit 0; fi
echo "dpkg-query: no path found matching pattern $2" >&2; exit 1
EOF
fake "$W/tools-deb" dpkg <<'EOF'
#!/bin/sh
# 实测（dpkg 1.21、1.23）：mi-agent 换掉 litemiyu 一步做完，断在哪里都至少有一个命令，再装一次就走完；litemiyu 换不回来，要先卸载；
# 固定住的、别的包有 /usr/bin/mi 的，都拒绝，什么都不动。
echo "dpkg $*" >>"$FAKE/calls"
case "$1" in --version) exit 0 ;; -r) if pkgdb del "$2"; then exit 0; fi; echo "dpkg: warning: ignoring request to remove $2 which isn't installed" >&2; exit 0 ;; -i) ;; *) exit 2 ;; esac
if [ -f "$FAKE/locked" ]; then echo "dpkg: error: dpkg frontend lock was locked by another process with pid 4242" >&2; exit 2; fi
read -r n v <"$2"
clash() { echo "dpkg: regarding $2 containing $n:" >&2; echo " $1 conflicts with $n" >&2; echo "dpkg: error processing archive $2 (--install): conflicting packages - not installing $n" >&2; exit 1; }
if [ $n = mi-agent ]; then
  o=$(pkgdb owner "${SYSROOT:-$FAKE/root}/usr/bin/mi"); [ -z "$o" ] || [ "$o" = mi-agent ] || clash "$o" "$2"
  if pkgdb ver litemiyu >/dev/null; then [ ! -f "$FAKE/held" ] || clash litemiyu "$2"; pkgdb forget litemiyu; fi
elif pkgdb ver mi-agent >/dev/null; then clash mi-agent "$2"; fi
pkgdb add "$n" "$v" || exit 1
[ ! -s "$FAKE/breaks" ] || { echo "dpkg: error processing package $n (--install): interrupted" >&2; exit 1; }
EOF
fake "$W/tools-rpm" dnf <<'EOF'
#!/bin/sh
[ "$*" = "-q -C versionlock list" ] || exit 1
if [ -f "$FAKE/held" ]; then echo "Package name: litemiyu"; echo "evr = 2026.12.3-1"; fi
EOF
fake "$W/tools-arch" pacman-conf <<'EOF'
#!/bin/sh
if [ "$1" = IgnorePkg ] && [ -f "$FAKE/held" ]; then echo linux; cat "$FAKE/held"; fi
if [ "$1" = DBPath ]; then echo "${SYSROOT:-$FAKE/root}/"; fi
EOF
fake "$W/tools-rpm" rpm <<'EOF'
#!/bin/sh
# 真的 rpm 6：没有签名的包不带 --nosignature 时退出 1；锁被占着时，标准输入是终端才等。
# 换掉 litemiyu 一步做完；$FAKE/breaks 里写 kill 的，断在旧命令已经是链接、mi 还没有放好的那一处，两个都用不了，再装一次先失败、第二次才成。
R=${SYSROOT:-$FAKE/root}
case "$1" in
  --version) exit 0 ;;
  -qf) for f; do :; done
       pkgdb owner "$f" && exit 0
       echo "file $f is not owned by any package"; exit 1 ;;
  -e) echo "rpm $*" >>"$FAKE/calls"; pkgdb del "$2" && exit 0; echo "error: package $2 is not installed" >&2; exit 1 ;;
  -U) echo "rpm $*" >>"$FAKE/calls"
      case "$*" in *--nosignature*) ;; *) echo "	package litemiyu does not verify: no signature" >&2; exit 1 ;; esac
      if [ -f "$FAKE/locked" ]; then echo "error: can't create transaction lock on /usr/lib/sysimage/rpm/.rpm.lock (Resource temporarily unavailable)" >&2; exit 1; fi
      for f; do case "$f" in *.rpm)
        read -r n v <"$f"
        # 装着同一版的，不带 --replacepkgs 时退出 1。
        case "$*" in *--replacepkgs*) ;; *) [ "$(pkgdb ver "$n")" != "$v" ] || { echo "	package $n is already installed" >&2; exit 1; } ;; esac
        if [ "$n" = mi-agent ]; then
          o=$(pkgdb owner "$R/usr/bin/mi")
          [ -z "$o" ] || [ "$o" = mi-agent ] || { echo "	file /usr/bin/mi from install of mi-agent-$v.x86_64 conflicts with file from package $o" >&2; exit 1; }
          if [ -f "$R/torn" ]; then
            rm "$R/torn" "$R/usr/bin/litemiyu"
            echo "error: unpacking of archive failed on file /usr/bin/litemiyu;6b364378: cpio: symlink failed - No data available" >&2
            echo "error: mi-agent-$v.x86_64: install failed" >&2; exit 1
          fi
          if [ -s "$FAKE/breaks" ] && pkgdb ver litemiyu >/dev/null; then ln -sf mi "$R/usr/bin/litemiyu"; : >"$R/torn"; exit 137; fi
          pkgdb forget litemiyu
        elif pkgdb ver mi-agent >/dev/null; then echo "	package $n-$v.x86_64 is obsoleted by (installed) mi-agent" >&2; exit 1; fi
        pkgdb add "$n" "$v"; exit ;; esac; done ;;
esac
exit 1
EOF
# npm、pnpm、yarn 1、bun：软件源里有哪些写在 $FAKE/registry，一行一个「包@版本」；$FAKE/optional-fails 有时取不到平台包也算成功。
# 假的全局目录照真的摆：npm 在 <prefix>/lib/node_modules，pnpm 的命令是 sh 脚本，yarn、bun 的命令是链接。
# 包里有哪几个命令（bins）：旧的只有 litemiyu，占名字的 mi-agent 0.0.1 和别人的 @avcodes/mi 只有 mi，新的 mi-agent 四个。
# 换名字时四种不一样，照实测的做（npm 11.21.3、pnpm 12.31.0、yarn 1.22.22、bun 1.5.0）：
#   别的包已经有同名的命令：npm 报 EEXIST，加 --force 直接盖掉；pnpm 碰到 mi 拒绝，碰到 litemiyu 留给和它同名的那个包；yarn、bun 不问，直接盖掉
#   卸掉旧包：npm 照名字删，新包的 litemiyu 命令也没有了；pnpm 只删程序，命令还在、运行报错；yarn、bun 不动新包的命令
fake "$W/bin" has-package <<'EOF'
#!/bin/sh
while read -r l; do [ "$l" != "$1" ] || exit 0; done <"$FAKE/registry"
exit 1
EOF
fake "$W/bin" bins <<'EOF'
#!/bin/sh
case "$1" in mi-agent@0.0.1 | @avcodes/mi@*) echo mi ;; mi-agent@*) echo mi mi-config mi-mcp litemiyu ;; *) echo litemiyu ;; esac
EOF
# js-put <包@版本> <node_modules>：把包放进去。
fake "$W/bin" js-put <<'EOF'
#!/bin/sh
d=$2/${1%@*}/bin; mkdir -p "$d"
case "$1" in
  mi-agent@0.0.1 | @avcodes/mi@*) printf '#!/bin/sh\necho "%s"\n' "$1" >"$d/mi"; chmod +x "$d/mi" ;;
  *) put "${1##*@}" "$d" || exit 1 ;;
esac
echo "$1" >"$2/${1%@*}/version"
EOF
fake "$W/tools-js" npm <<'EOF'
#!/bin/sh
echo "npm $*" >>"$FAKE/calls"
[ "$1" != --version ] || { echo 11; exit; }
echo "npm HOME=$HOME cache=${npm_config_cache:-} XDG=${XDG_CACHE_HOME:-}${SUDO_USER:-}" >>"$FAKE/calls"
[ ! -f .npmrc ] || { echo "npm error read the .npmrc of $PWD" >&2; exit 1; }
none() { echo "npm error code ETARGET" >&2; echo "npm error notarget No matching version found for $1." >&2; exit 1; }
case "$1 $2" in
  "cache add") has-package "$3" || none "$3" ;;
  "install -g")
    [ "$3" = --prefix ] || exit 1
    p=$4; force=0; for a; do [ "$a" != --force ] || force=1; done
    has-package "$a" || none "$a"
    if [ ! -w "$p/bin" ]; then
      [ -n "${FAKE_SUDO:-}" ] || { echo "npm error code EACCES" >&2; exit 243; }
      chmod u+w "$p/bin" "$p/lib/node_modules"
    fi
    n=${a%@*}
    for c in $(bins "$a"); do
      if [ $force = 0 ] && { [ -e "$p/bin/$c" ] || [ -L "$p/bin/$c" ]; } && [ "$(readlink "$p/bin/$c")" != "../lib/node_modules/$n/bin/$c" ]; then
        echo "npm error code EEXIST" >&2; echo "npm error EEXIST: file already exists" >&2; echo "npm error File exists: $p/bin/$c" >&2; exit 239; fi
    done
    for c in $(bins "$a"); do rm -f "$p/bin/$c"; done
    js-put "$a" "$p/lib/node_modules" || exit 1
    for c in $(bins "$a"); do ln -s "../lib/node_modules/$n/bin/$c" "$p/bin/$c"; done ;;
  "uninstall -g" | "rm -g")
    [ "$3" = --prefix ] || exit 1
    d=$4/lib/node_modules/$5; [ -d "$d" ] || exit 0
    for c in $(bins "$(cat "$d/version")"); do rm -f "$4/bin/$c"; done
    rm -r "$d" ;;
  *) echo "npm error Unknown command" >&2; exit 1 ;;
esac
EOF
fake "$W/tools-js" pnpm <<'EOF'
#!/bin/sh
echo "pnpm $*" >>"$FAKE/calls"
case "$1 $2" in
  "--version ") echo 12 ;;
  "bin -g") echo "$PNPM_HOME" ;;
  "store add") has-package "$3" || { echo " ERR_PNPM_NO_MATCHING_VERSION  No matching version found for $3" >&2; exit 1; } ;;
  "add -g")
    has-package "$3" || exit 1
    n=${3%@*}; g=global/5/node_modules; at=$g/$n/bin
    # 命令现在是哪个包的；那个包已经卸掉的、命令和正在装的包同名的，不算。
    of() { o=$(sed -n "s|^exec .*/$g/\(.*\)/bin/$1\" .*|\1|p" "$PNPM_HOME/$1" 2>/dev/null); [ -d "$PNPM_HOME/$g/${o:-none}" ] || o=""; [ "$o" != "$n" ] && [ "$1" != "$n" ] || o=""; }
    of mi
    if [ -n "$o" ] && [ "$n" != litemiyu ]; then echo "Error: ERR_PNPM_GLOBAL_BIN_CONFLICT" >&2; echo "  × Cannot install: binary \"mi\" would conflict with \"$o\" that is already installed globally" >&2; exit 1; fi
    for c in $(bins "$3"); do of $c; [ -n "$o" ] || rm -f "$PNPM_HOME/$c"; done
    js-put "$3" "$PNPM_HOME/$g" || exit 1
    for c in $(bins "$3"); do
      of $c; [ -z "$o" ] || continue
      printf '#!/bin/sh\nbasedir=%s\nexec "$basedir/%s/%s" "$@"\n' "$PNPM_HOME" "$at" $c >"$PNPM_HOME/$c.new"
      chmod +x "$PNPM_HOME/$c.new"; mv "$PNPM_HOME/$c.new" "$PNPM_HOME/$c"
    done ;;
  "remove -g")
    g=$PNPM_HOME/global/5/node_modules; [ -d "$g/$3" ] || exit 1
    # 还装着 mi-agent 的，旧包的命令留着。
    [ "$3" = litemiyu ] && [ -d "$g/mi-agent" ] || for c in $(bins "$(cat "$g/$3/version")"); do rm -f "$PNPM_HOME/$c"; done
    rm -r "$g/$3" ;;
  *) exit 1 ;;
esac
EOF
fake "$W/tools-js" yarn <<'EOF'
#!/bin/sh
echo "yarn $*" >>"$FAKE/calls"
g=$HOME/.config/yarn/global/node_modules
case "$1 $2" in
  "--version ") echo 1 ;;
  "global bin") echo "$HOME/.yarn/bin" ;;
  # 没有这一版时，真的 yarn 问 version 照样印问的那个版本，问别的印 undefined，都退出 0。
  "--silent info") if [ "$4" = version ]; then echo "${3##*@}"; elif has-package "$3"; then echo "https://registry.yarnpkg.com/x/-/x-${3##*@}.tgz"; else echo undefined; fi ;;
  "global add")
    has-package "$3" || exit 1
    n=${3%@*}
    # 装着新的再装旧的，命令仍是新的。
    [ "$n" != litemiyu ] || [ ! -d "$g/mi-agent" ] || { js-put "$3" "$g"; exit; }
    for c in $(bins "$3"); do rm -f "$HOME/.yarn/bin/$c"; done
    js-put "$3" "$g" || exit 1
    mkdir -p "$g/.bin" "$HOME/.yarn/bin"
    for c in $(bins "$3"); do
      ln -sfn "../$n/bin/$c" "$g/.bin/$c"
      ln -s "../../.config/yarn/global/node_modules/.bin/$c" "$HOME/.yarn/bin/$c"
    done ;;
  "global remove")
    [ -d "$g/$3" ] || exit 1
    for c in $(bins "$(cat "$g/$3/version")"); do case "$(readlink "$g/.bin/$c")" in "../$3/"*) rm -f "$g/.bin/$c" "$HOME/.yarn/bin/$c" ;; esac; done
    rm -r "$g/$3" ;;
  *) exit 1 ;;
esac
EOF
fake "$W/tools-js" bun <<'EOF'
#!/bin/sh
echo "bun $*" >>"$FAKE/calls"
b=${BUN_INSTALL:-$HOME/.bun}; g=$b/install/global/node_modules
case "$1 $2" in
  "--version ") echo 1 ;;
  "pm bin") echo "$b/bin" ;;
  "pm view") has-package "$3" || { echo "error: No matching version found" >&2; exit 1; }; echo "${3##*@}" ;;
  # 平台包下载坏了的，全局装主包时不算失败，命令却不能用（实测）；自己单独装它才报。
  "add --ignore-scripts") if [ -f "$FAKE/corrupt" ]; then case "$3" in @miyu-agent/*) echo "error: Fail extracting tarball" >&2; exit 1 ;; esac; fi; has-package "$3" ;;
  "add -g")
    has-package "$3" || exit 1
    n=${3%@*}
    for c in $(bins "$3"); do rm -f "$b/bin/$c"; done
    js-put "$3" "$g" || exit 1
    mkdir -p "$b/bin"
    for c in $(bins "$3"); do ln -s "../install/global/node_modules/$n/bin/$c" "$b/bin/$c"; done ;;
  "remove -g")
    [ -d "$g/$3" ] || exit 1
    for c in $(bins "$(cat "$g/$3/version")"); do case "$(readlink "$b/bin/$c")" in *"/node_modules/$3/"*) rm -f "$b/bin/$c" ;; esac; done
    rm -r "$g/$3" ;;
  *) exit 1 ;;
esac
EOF
fake "$W/tools-brew" git <<'EOF'
#!/bin/sh
echo "git $*" >>"$FAKE/calls"
case "$3" in
  fetch) [ ! -f "$FAKE/git-fails" ] || { echo "fatal: unable to access 'https://github.com/': Could not resolve host" >&2; exit 128; } ;;
  merge) [ ! -f "$FAKE/tap-dirty" ] || { echo "fatal: Not possible to fast-forward, aborting." >&2; exit 128; }
         if [ -f "$FAKE/brew-remote" ]; then cat "$FAKE/brew-remote" >"$FAKE/brew-latest"; fi ;;
  show)
    v=$(cat "$FAKE/brew-remote" 2>/dev/null || cat "$FAKE/brew-latest"); n=litemiyu
    [ ! -f "$FAKE/web/github.com/miyu-agent/mi/releases/download/v$v/mi-agent-$v-linux-x86_64.tar.gz" ] || n=mi-agent
    [ "$4" = "origin/HEAD:Formula/$n.rb" ] || { echo "fatal: path '${4#*:}' does not exist in 'origin/HEAD'" >&2; exit 128; }
    printf '  version "%s"\n' "$v" ;;
  rev-parse) cat "$FAKE/brew-stash" 2>/dev/null ;;
esac
EOF
fake "$W/tools-wget" wget <<'EOF'
#!/bin/sh
# 假 wget（busybox 那样不认 --https-only）：-O <文件> 存到文件，-O- / -qO- 写到标准输出，--spider -S 在标准错误上印跳转。
echo "wget $*" >>"$FAKE/calls"
out=""; url=""; spider=0
while [ $# -gt 0 ]; do
  case "$1" in
    --help) exit 0 ;;
    -O) out=$2; shift ;;
    -qO-|-O-) out=- ;;
    --spider) spider=1 ;;
    -*) ;;
    *) url=$1 ;;
  esac
  shift
done
path=${url#https://}
if [ "$spider" = 1 ]; then
  if [ -f "$FAKE/web/$path.redirect" ]; then echo "  Location: $(cat "$FAKE/web/$path.redirect")" >&2; exit 0; fi
  echo "wget: bad address '${path%%/*}'" >&2; exit 1
fi
[ -f "$FAKE/web/$path" ] || { echo "wget: server returned error: HTTP/1.1 404 Not Found" >&2; exit 1; }
if [ "$out" = - ]; then cat "$FAKE/web/$path"; else cp "$FAKE/web/$path" "$out"; fi
EOF
fake "$W/tools-apt" apt-get <<'EOF'
#!/bin/sh
# 假 apt-get：install <包> 把 $FAKE/pkg-<包> 里写的那个程序链进 $FAKE/bin（这个沙箱的 PATH 里的基本命令目录）。
echo "apt-get $*" >>"$FAKE/calls"
[ "$1" = install ] || exit 100
shift
for p in "$@"; do
  [ -f "$FAKE/pkg-$p" ] || { echo "E: Unable to locate package $p" >&2; exit 100; }
  ln -sf "$(cat "$FAKE/pkg-$p")" "$FAKE/bin/"
done
EOF
# Termux 的两样：getprop 照夹具答系统属性（Android 的版本号），pkg install 同假 apt-get（Termux 的 pkg 是包着 apt 的）。
fake "$W/tools-termux" getprop <<'EOF'
#!/bin/sh
echo "getprop $*" >>"$FAKE/calls"
case "$1" in
  ro.build.version.release) cat "$FAKE/android-release" 2>/dev/null ;;
esac
EOF
fake "$W/tools-termux" pkg <<'EOF'
#!/bin/sh
echo "pkg $*" >>"$FAKE/calls"
[ "$1" = install ] || exit 1
shift
for p in "$@"; do
  [ -f "$FAKE/pkg-$p" ] || { echo "E: Unable to locate package $p" >&2; exit 100; }
  ln -sf "$(cat "$FAKE/pkg-$p")" "$FAKE/bin/"
done
EOF
cp -P "$W/tools-apt/apt-get" "$W/tools-termux/"
fake "$W/bin" sysctl <<'EOF'
#!/bin/sh
echo 0
EOF
fake "$W/bin" sudo <<'EOF'
#!/bin/sh
# 假 sudo：记下调用，-n（不问密码）在夹具说要问密码时失败；别的照原样跑后面的命令（PATH 里只有假工具），
# 像真的 sudo 那样设上 SUDO_USER，假 id 答 0。
echo "sudo $*" >>"$FAKE/calls"
if [ "$1" = -n ]; then
  if [ -f "$FAKE/sudo-asks" ]; then exit 1; fi
  shift
  if [ "$1" = -l ]; then [ ! -f "$FAKE/sudo-only" ] || [ "$2" != setsid ]; exit; fi
elif [ "$1" = -V ]; then echo "Sudo version 1.9"; exit 0
elif [ "$1" = -v ]; then [ ! -f "$FAKE/sudo-refuses" ]; exit
elif [ "$(readlink /proc/$$/fd/0)" != /dev/null ]; then echo "sudo: stdin is open" >>"$FAKE/calls"
fi
# 指到 doas 的 sudo 不认 -H。
if [ "$1" = -H ]; then echo "sudo: invalid option -- 'H'" >&2; exit 1; fi
# sudo-only：只许运行 pacman 的，拒绝 setsid。
if [ -f "$FAKE/sudo-only" ] && [ "$1" = setsid ]; then echo "Sorry, user tester is not allowed to execute '$*' as root on this machine." >&2; exit 1; fi
export FAKE_SUDO=1 SUDO_USER=tester
# sudo-private：root 建立的文件，别的用户没有读的权限的，用户自己就读不了。
if [ -f "$FAKE/sudo-private" ]; then "$@"; rc=$?; find "$TMPDIR" -type f \( -name at -o -name rc \) ! -perm -004 -exec chmod 000 {} +; exit $rc; fi
exec "$@"
EOF
# 假 su：-c 后面的一行交给 sh。
fake "$W/tools-su" su <<'EOF'
#!/bin/sh
echo "su $*" >>"$FAKE/calls"
printf 'Password: ' >&2   # 真的 su 在标准错误上问
if [ -f "$FAKE/su-refuses" ]; then echo "su: Authentication failure" >&2; exit 1; fi
export FAKE_SUDO=1
exec sh -c "$3"
EOF
# 假 ls：$FAKE/foreign 里写的目录和它下面的，属主说成是用户 amy（1234）；$FAKE/of-root 里写的那个目录说成是 root 的。
fake "$W/tools-owner" ls <<EOF
#!/bin/sh
at=\$(cat "\$FAKE/foreign" 2>/dev/null || echo none)
case "\$1 \$2/" in
  "-ldn \$(cat "\$FAKE/of-root" 2>/dev/null)/./") echo "drwxr-xr-x 1 0 0 0 Jan 1 00:00 x" ;;
  "-ldn \$at/"*) echo "drwxr-xr-x 1 1234 1234 0 Jan 1 00:00 x" ;;
  "-ld \$at/"*) echo "drwxr-xr-x 1 amy amy 0 Jan 1 00:00 x" ;;
  *) exec $(type -P ls) "\$@" ;;
esac
EOF
fake "$W/tools-arch" pacman <<'EOF'
#!/bin/sh
# 假 pacman：账本和程序在 $R（没有设 SYSROOT 的是 $FAKE/root，它的 usr/bin 在 PATH 里）。实测（pacman 7）：
# - 有冲突的，--noconfirm 答否，退出 1；加 --ask 4 就卸掉，别人的包也一样。先卸旧的，再装新的。
# - $FAKE/breaks 里写 int：卸完就停，两头都没有，退出 0；kill：同上，锁还留着；half：另留半份记录，half-files：文件也放好了。
#   有半份记录的装不了，-Rdd 清掉它；文件已经放好的，再装要带 --overwrite。
echo "pacman $*" >>"$FAKE/calls"
export META=1
R=${SYSROOT:-$FAKE/root}; mkdir -p "$R"
half() { echo "error: could not open file /var/lib/pacman/local/mi-agent-bin-$(cat "$R/half")/desc: No such file or directory" >&2; }
case "$1" in
  --version) ;;
  -Q) # 没有装的，答提供它的那个包（实测）
    for p in "$2" $(case "$2" in mi-agent | litemiyu) echo mi-agent-bin litemiyu-bin ;; esac); do
      if v=$(pkgdb ver "$p"); then echo "$p $v"; exit 0; fi
    done
    echo "error: package '$2' was not found" >&2; exit 1 ;;
  -Qqo) pkgdb owner "$2" && exit 0
    echo "error: No package owns $2" >&2; exit 1 ;;
  -Qlq)
    v=$(pkgdb ver "$2") || exit 1
    echo "$R/usr/bin/"
    for c in mi mi-config mi-mcp litemiyu; do [ "$(pkgdb owner "$R/usr/bin/$c")" != "$2" ] || echo "$R/usr/bin/$c"; done ;;
  -U)
    shift; ask=0; over=0
    if [ -f "$FAKE/locked" ] || [ -f "$R/db.lck" ]; then echo "error: failed to init transaction (unable to lock database)" >&2; exit 1; fi
    for f; do case "$f" in --ask=4 | 4) ask=1 ;; --overwrite*) over=1 ;; -* | "/usr/*") ;; *) read -r n v <"$f" ;; esac; done
    if [ -f "$R/half" ]; then half; echo "error: failed to commit transaction (conflicting files)" >&2; exit 1; fi
    # 和它冲突的。
    del=""
    while read -r p pv; do case "$n>$p $pv" in
      "$n>$n "*) ;;
      "mi-agent-bin>litemiyu"* | "mi-agent-bin>mi-agent 2026.12.3"* | "mi-agent-bin>python-model-index"* | litemiyu*">litemiyu"* | "litemiyu"*">mi-agent-bin"*) del="$del $p" ;;
    esac; done 2>/dev/null <"$R/db"
    if [ -n "$del" ] && [ $ask = 0 ]; then
      for p in $del; do echo ":: $n-$v and $p are in conflict. Remove $p? [y/N] "; done
      echo "error: unresolvable package conflicts detected" >&2; echo "error: failed to prepare transaction (conflicting dependencies)" >&2; exit 1
    fi
    if [ "$n" = mi-agent-bin ] && [ $over = 0 ] && [ -e "$R/usr/bin/mi" ]; then
      o=$(pkgdb owner "$R/usr/bin/mi")
      case " $del $n " in *" ${o:-/} "*) ;; *) echo "error: failed to commit transaction (conflicting files)" >&2; echo "$n: /usr/bin/mi exists in filesystem${o:+ (owned by $o)}" >&2; exit 1 ;; esac
    fi
    echo "loading packages..."
    for p in $del; do echo "removing $p..."; pkgdb del "$p"; done
    if [ -s "$FAKE/breaks" ]; then case "$(cat "$FAKE/breaks")" in
      int) exit 0 ;;
      kill) : >"$R/db.lck"; exit 137 ;;
      half) echo "$v" >"$R/half"; mkdir -p "$R/local/mi-agent-bin-$v"; : >"$R/db.lck"; exit 137 ;;
      half-files) put "${v%-*}" "$R/usr/bin"; echo "$v" >"$R/half"; mkdir -p "$R/local/mi-agent-bin-$v"; : >"$R/db.lck"; exit 137 ;;
    esac; fi
    echo "installing $n..."
    pkgdb add "$n" "$v" ;;
  -R | -Rdd)
    dd=$1; for p; do :; done
    if [ -f "$R/db.lck" ]; then echo "error: failed to init transaction (unable to lock database)" >&2; exit 1; fi
    if [ "$dd" = -Rdd ] && [ "$p" = mi-agent-bin ] && [ -f "$R/half" ]; then half; rm "$R/half"; rm -r "$R/local/mi-agent-bin-"*; exit 0; fi
    echo "removing $p..."
    pkgdb del "$p" || { echo "error: target not found: $p" >&2; exit 1; } ;;
  *) echo "fake pacman: unknown $*" >&2; exit 1 ;;
esac
EOF
fake "$W/tools-arch" makepkg <<'EOF'
#!/bin/sh
# 假 makepkg：照当前目录的 PKGBUILD 打一个「包」（文件里写着包名和版本），印一大屏没用的字；夹具里有 makepkg-fails 的失败。
echo "makepkg $*" >>"$FAKE/calls"
name=$(sed -n 's/^pkgname=//p' PKGBUILD)
ver="$(sed -n 's/^pkgver=//p' PKGBUILD)-$(sed -n 's/^pkgrel=//p' PKGBUILD)"
pkg="$PWD/$name-$ver-x86_64.pkg.tar.zst"
if [ "$1" = --packagelist ]; then echo "$pkg"; exit 0; fi
i=0
while [ $i -lt 40 ]; do echo "==> makepkg noise line $i"; i=$((i + 1)); done
if [ -f "$FAKE/makepkg-fails" ]; then
  echo "==> ERROR: A failure occurred in package()."
  echo "    Aborting..."
  exit 4
fi
printf '%s %s\n' "$name" "$ver" >"$pkg"
echo "==> Finished making: $name $ver"
EOF
fake "$W/tools-arch" fakeroot <<'EOF'
#!/bin/sh
exec "$@"
EOF
# 照真的 Homebrew 7.0.25 摆：程序在 Cellar/<名字>/<版本>/bin，bin/ 里是链接，tap 是一个 git 仓库。$FAKE/brew-latest 是 tap 里的
# 最新版，$FAKE/brew-remote 是还没有取回来的；这一版的发行包叫 mi-agent 的，配方也叫 mi-agent（formula_renames.json 已经写了改名）。
# $FAKE/brew/var/homebrew/pinned/litemiyu、$FAKE/brew-unlinked、brew-keeps 有时：固定住、没有链接、旧的一份留着。改名以后（实测）：
#   upgrade 新的全名，先把 Cellar 里的目录改名、留一个旧名字的链接，再更新；upgrade 旧的全名拒绝；install 新名只警告，不换，退出 0；
#   断在换链接的中途（$FAKE/breaks 里写着字），两个命令都没有，再 upgrade 一次退出 0，还是没有，要 brew link。
#   写 stale 的，断在新的链接还没有放：litemiyu 的旧链接留着；再 upgrade，新的装好、旧的清理掉，它挡着，退出 1，brew link 也不行。
fake "$W/tools-brew" brew <<'EOF'
#!/bin/sh
echo "brew $*" >>"$FAKE/calls"
cellar=$FAKE/brew/Cellar; tap=$FAKE/brew/Taps/miyu-agent/tap; full=miyu-agent/tap
# 版本 $1 的配方叫什么。
called() { if [ -f "$FAKE/web/github.com/miyu-agent/mi/releases/download/v$1/mi-agent-$1-linux-x86_64.tar.gz" ]; then echo mi-agent; else echo litemiyu; fi; }
look() { # 装着的叫什么、有哪几版、最后一版
  me=""; have=""
  for n in litemiyu mi-agent; do
    if [ -d "$cellar/$n" ] && [ ! -L "$cellar/$n" ]; then for d in "$cellar/$n"/*; do if [ -d "$d" ]; then me=$n; have="$have ${d##*/}"; fi; done; fi
  done
  last=${have##* }
}
unlink() { for c in litemiyu mi mi-config mi-mcp; do rm -f "$FAKE/brew/bin/$c"; done; }
link() {
  mkdir -p "$FAKE/brew/bin"; unlink
  for c in litemiyu mi mi-config mi-mcp; do [ ! -e "$cellar/$me/$last/bin/$c" ] || ln -s "../Cellar/$me/$last/bin/$c" "$FAKE/brew/bin/$c"; done
}
# 装着的是不是 $1 说的那一个：改名以后旧名字也认，没有改以前不认新名字。
mine() { [ -n "$me" ] && { [ "$1" = "$me" ] || [ "$me $1" = "mi-agent litemiyu" ]; }; }
look
case "$1" in
  list)
    for x; do :; done
    case "$2" in
      --pinned) if [ -f "$FAKE/brew/var/homebrew/pinned/litemiyu" ]; then echo "$me"; else echo "Warning: $x not pinned" >&2; fi; exit ;;
    esac
    mine "$x" || { echo "Error: No such keg: $cellar/$x" >&2; exit 1; }
    [ "$2" != --versions ] || echo "$me$have" ;;
  --version) echo "Homebrew 7.0.25" ;;
  --prefix) echo "$FAKE/brew" ;;
  --cellar) echo "$cellar" ;;
  --repository) echo "$FAKE/brew/Taps/$2" ;;
  link) mine "$2" || exit 1
    if [ -f "$FAKE/brew-stale" ] && [ -L "$FAKE/brew/bin/litemiyu" ]; then echo "Error: Could not symlink bin/litemiyu" >&2; exit 1; fi
    rm -f "$FAKE/brew-unlinked"; link ;;
  unpin) echo "Warning: mi-agent not pinned" >&2 ;;   # 实测：配方改名以后，旧名字下面的记号去不掉
  install|upgrade)
    [ "$1" = upgrade ] || mkdir -p "$tap/.git"
    # 没有关掉自动更新的，先更新全部的 tap；连不上网时只警告。
    if [ -z "${HOMEBREW_NO_AUTO_UPDATE:-}" ] && [ -f "$FAKE/brew-remote" ] && [ ! -f "$FAKE/git-fails" ] && [ -d "$tap/.git" ]; then
      cat "$FAKE/brew-remote" >"$FAKE/brew-latest"
      if [ -f "$FAKE/tap-edits" ]; then rm "$FAKE/tap-edits"; echo 1234567 >"$FAKE/brew-stash"; echo "To restore the stashed changes to $tap, run:" >&2; fi
    fi
    latest=$(cat "$FAKE/brew-latest"); now=$(called "$latest")
    case "$2" in
      "$full/$now") ;;
      "$full/litemiyu")
        # 没有装过的，用旧的全名照样装上新的。
        [ "$1" = install ] || { echo "Error: Invalid usage: $full/litemiyu resolves to $full/$now." >&2; echo "Trust the canonical formula explicitly:" >&2; echo "  brew trust --formula $full/$now" >&2; exit 1; } ;;
      "$full/"*) echo "Error: No available formula with the name \"$2\"." >&2; exit 1 ;;
      *) echo "Error: Refusing to load formula $full/$2 from untrusted tap $full." >&2; exit 1 ;;
    esac
    if [ "$1" = install ] && [ "$me" = litemiyu ] && [ $now = mi-agent ]; then echo "Warning: litemiyu is already installed, it's just not migrated." >&2; exit 0; fi
    if [ "$last" = "$latest" ]; then echo "Warning: $full/$now $latest already installed" >&2; exit 0; fi
    if [ "$1" = upgrade ] && [ -f "$FAKE/brew/var/homebrew/pinned/litemiyu" ]; then echo "Error: Not upgrading 1 pinned package:" >&2; echo "$full/$now $latest"; exit 1; fi
    if [ -f "$FAKE/fills" ]; then cat /dev/zero >"$TMPDIR/fill" 2>/dev/null; echo "Error: No space left on device" >&2; exit 1; fi
    # 坏了的下载留在缓存里，不删掉一直失败。
    if [ -f "$FAKE/brew-cache" ]; then printf 'Error: Formula reports different checksum: 1234\n        Actual: 5678\n        File: %s\n' "$FAKE/brew-cache" >&2; exit 1; fi
    if [ "$me" = litemiyu ] && [ $now = mi-agent ]; then
      echo "==> Migrating formula litemiyu to mi-agent"
      mv "$cellar/litemiyu" "$cellar/mi-agent"; ln -s mi-agent "$cellar/litemiyu"; me=mi-agent; [ -f "$FAKE/brew-unlinked" ] || link
    fi
    me=$now; c=$cellar/$now
    echo "==> Fetching $full/$now"; echo "==> Pouring $now--$latest.arm64_sequoia.bottle.tar.gz"
    if grep -q stale "$FAKE/breaks" 2>/dev/null; then unlink; ln -s "../Cellar/mi-agent/$last/bin/litemiyu" "$FAKE/brew/bin/litemiyu"; : >"$FAKE/brew-stale"; exit 137; fi
    if [ -s "$FAKE/breaks" ]; then unlink; : >"$FAKE/brew-unlinked"; exit 137; fi
    if [ $now = mi-agent ]; then put "$latest" "$c/$latest/bin"
    else
      mkdir -p "$c/$latest/bin"
      printf '#!/bin/sh\necho "litemiyu %s"\n' "$latest" >"$c/$latest/bin/litemiyu"
      chmod +x "$c/$latest/bin/litemiyu"
    fi
    if [ -n "$last" ] && [ ! -f "$FAKE/brew-keeps" ]; then rm -rf "${c:?}/$last"; fi
    last=$latest
    if [ -f "$FAKE/brew-stale" ]; then echo "Error: The brew link step did not complete successfully" >&2; exit 1; fi
    [ -f "$FAKE/brew-unlinked" ] || link ;;
  uninstall)
    for x; do :; done
    mine "$x" || { echo "Error: No such keg: $cellar/$x" >&2; exit 1; }
    echo "Uninstalling $me..."; unlink
    if [ "$2" = --force ]; then rm -rf "${cellar:?}/$me"; [ ! -L "$cellar/litemiyu" ] || rm "$cellar/litemiyu"; else rm -rf "${cellar:?}/$me/$last"; fi ;;
  *) echo "fake brew: unknown $*" >&2; exit 1 ;;
esac
EOF

# install.sh 和假工具要用的基本命令：一份链到这台机器的，一份链到 busybox 的（busybox sh 那一遍用，像 Alpine）。
BASICS="sh sed awk tar gzip mktemp find ls sort cksum date df du touch sync rmdir ln rm mv mkdir cat cp chmod head tail grep cut tr wc basename dirname readlink sha256sum true env sleep"
for c in $BASICS; do
  p=$(type -P "$c") || { echo "这台机器上没有 $c" >&2; exit 1; }
  ln -s "$p" "$W/bin/$c"
done
BUSYBOX=$(command -v busybox || { [ -x /usr/lib/initcpio/busybox ] && echo /usr/lib/initcpio/busybox; } || true)
cp -P "$W"/bin/{curl,uname,id,ps,sysctl,sudo,put,has-package,pkgdb,bins,js-put} "$W/bin-busybox/"
# 只有 pacman 那一段用，Arch 上总有 util-linux 的；busybox 的没有 -w。
for d in "$W/bin" "$W/bin-busybox"; do [ -z "$(type -P setsid)" ] || ln -s "$(type -P setsid)" "$d/setsid"; done
FROM_HOST=""
if [ -n "$BUSYBOX" ]; then
  # 精简的 busybox（例如 mkinitcpio 带的那一份没有 tr）缺的 applet 用这台机器的，印出来是哪几个。
  for c in $BASICS; do
    if "$BUSYBOX" --list | grep -qx "$c"; then ln -s "$BUSYBOX" "$W/bin-busybox/$c"
    else ln -s "$(type -P "$c")" "$W/bin-busybox/$c"; FROM_HOST="$FROM_HOST $c"; fi
  done
fi

# ---- 夹具：两版发行包、校验文件、最新版的跳转、AUR 的 info 和快照 ----
F=$W/fixtures
GH=github.com/miyu-agent/mi/releases
prog() { # prog <版本> <好的: 1|0>：压缩包里的 litemiyu，一个答 --version、会撤 shell 集成的小脚本
  if [ "$2" = 1 ]; then
    printf '#!/bin/sh\ncase "$1" in\n  --version) echo "litemiyu %s" ;;\n' "$1"
    printf '  config) echo "usage: litemiyu config" ;;\n'
    printf '  shellhook) echo "shellhook $*" >>"$FAKE/calls"; [ ! -f "$FAKE/hook-fails" ] || exit 1; f="$HOME/.bashrc"\n    awk '"'"'/# >>> litemiyu shellhook >>>/{s=1;next} /# <<< litemiyu shellhook <<</{s=0;next} !s'"'"' "$f" >"$f.new" && mv "$f.new" "$f" ;;\nesac\n'
  else
    printf '#!/bin/sh\necho "litemiyu: cannot execute binary file: Exec format error" >&2\nexit 126\n'
  fi
}
# tool_file <目录> <记号>：一件假的随程序装的工具 web（照记号区分版本，权限 0755）；记号是 real 的放真的那一件。
tool_file() {
  mkdir -p "$1"
  if [ "$2" = real ]; then cp "$D/assets/tools/web" "$1/web"; chmod 755 "$1/web"; return; fi
  printf '#!/bin/sh\necho "web %s"\n' "$2" >"$1/web"
  chmod 755 "$1/web"
}
# mi_prog <版本>：改名以后的主程序，config、mcp 换成旁边的那个程序去做，照自己的真实位置找。
mi_prog() {
  prog "$1" 1 | sed 's/echo "litemiyu /echo "mi /; s/usage: litemiyu/usage: mi/; s/# \(>>>\|<<<\) litemiyu shellhook/# \1 \\(litemiyu\\|mi-agent\\) shellhook/g' |
    sed '1a # mi-agent\ncase "$1" in config | mcp) p=$1; shift; exec "$(dirname "$(readlink -f "$0")")/mi-$p" "$@" ;; esac'
}
release() { # release <web 根> <版本> <好的> [平台] [带工具：记号]
  local b p a=litemiyu
  case "$2" in "$V_OLD" | "$V_SHOWN") ;; *) a=mi-agent ;; esac
  r=$1/$GH/download/v$2; n=$a-$2-${4:-linux-x86_64}; b=$F/build/$n
  mkdir -p "$r" "$b"
  if [ $a = litemiyu ]; then prog "$2" "$3" >"$b/litemiyu"; chmod +x "$b/litemiyu"
  else
    if [ "$3" = 1 ]; then mi_prog "$2"; else prog "$2" 0; fi >"$b/mi"; ln -s mi "$b/litemiyu"
    for p in config mcp; do printf '#!/bin/sh\necho "usage: mi-%s"\n' $p >"$b/mi-$p"; done
    case "$2" in "$V_TORN") rm "$b/mi-config" ;; "$V_LOST") rm "$b/mi-mcp" ;; "$V_DEAD") prog "$2" 0 >"$b/mi-mcp" ;; esac
    chmod +x "$b"/mi*
    # 另有第三方许可，和核心那个库的许可（第三方许可里写的位置是 core/LICENSE）。
    mkdir "$b/core"; echo agpl >"$b/core/LICENSE"; echo third >"$b/THIRD-PARTY-LICENSES.txt"
  fi
  echo license >"$b/LICENSE"
  if [ -n "${5:-}" ]; then tool_file "$b/tools" "$5"; fi
  tar -czf "$r/$n.tar.gz" -C "$F/build" "$n"
  rm -rf "$F/build"
  (cd "$r" && sha256sum $a-*.tar.gz >SHA256SUMS)
}
mkdir -p "$F/web/$GH" "$F/web-bad/$GH"
release "$F/web" "$V_OLD" 1
release "$F/web" "$V_OLD" 1 macos-aarch64
release "$F/web" "$V_SHOWN" 1
release "$F/web" "$V_NEW" 1
release "$F/web" "$V_NEW" 1 android-aarch64
release "$F/web" "$V_NEW" 1 android-x86_64
release "$F/web" "$V_NEW" 1 linux-loongarch64
release "$F/web" "$V_NEW" 1 linux-riscv64
release "$F/web-bad" "$V_NEW" 0
release "$F/web" "$V_SK1" 1 linux-x86_64 one
release "$F/web" "$V_SK2" 1 linux-x86_64 two
release "$F/web" "$V_TWO" 1 linux-x86_64 real
release "$F/web" "$V_TORN" 1
release "$F/web" "$V_THREE" 1 linux-x86_64 real
release "$F/web" "$V_LOST" 1
release "$F/web" "$V_DEAD" 1
release "$F/web" "$V_MI" 1
# 发行版页面上的 deb、rpm、pacman 包：假的包管理器认的是文件里写的包名和版本。改名以后 pacman 的叫 mi-agent-bin。
for v in "$V_OLD" "$V_NEW" "$V_THREE" "$V_MI"; do
  p=mi-agent; a=mi-agent-bin; [ "$v" != "$V_OLD" ] || { p=litemiyu; a=litemiyu; }
  (cd "$F/web/$GH/download/v$v" && echo "$p $v-1" >"${p}_$v-1_amd64.deb" && echo "$p $v-1" >"$p-$v-1.x86_64.rpm" &&
    echo "$a $v-1" >"$a-$v-1-x86_64.pkg.tar.zst" && sha256sum "${p}"_* "$p"-*.rpm "$a"-*.zst >>SHA256SUMS)
done
# 短链给的脚本本身（curl … | sh 时取的那一份）。
mkdir -p "$(dirname "$F/web/shorin.xyz/misetup")"
cp "$D/install.sh" "$F/web/shorin.xyz/misetup"
for web in "$F/web" "$F/web-bad"; do
  echo "https://github.com/miyu-agent/mi/releases/tag/v$V_NEW" >"$web/$GH/latest.redirect"
done
# aur_put <web 根> <版本> [打包文件里的版本]：AUR 上的 mi-agent-bin。
aur_put() {
  local at=$1/aur.archlinux.org w; w=$(mktemp -d "$W/aur.XXXXXX")
  mkdir -p "$at/rpc/v5" "$at/cgit/aur.git/snapshot" "$w/mi-agent-bin"
  printf '{"resultcount":1,"results":[{"Name":"mi-agent-bin","Version":"%s-1"}]}\n' "$2" >"$at/rpc/v5/info?arg[]=mi-agent-bin"
  printf 'pkgname=mi-agent-bin\npkgver=%s\npkgrel=1\n' "${3:-$2}" >"$w/mi-agent-bin/PKGBUILD"
  printf 'pkgbase = mi-agent-bin\n\tpkgver = %s\n\tpkgrel = 1\n' "${3:-$2}" >"$w/mi-agent-bin/.SRCINFO"
  tar -czf "$at/cgit/aur.git/snapshot/mi-agent-bin.tar.gz" -C "$w" mi-agent-bin; rm -r "$w"
}
aur_put "$F/web" "$V_NEW"

# ---- 沙箱 ----
WRAP=()
NET="断网（bwrap --unshare-net）"
if command -v bwrap >/dev/null 2>&1 &&
   bwrap --ro-bind / / --bind "$W" "$W" --dev /dev --proc /proc --unshare-net --new-session --die-with-parent true 2>/dev/null; then
  WRAP=(bwrap --ro-bind / / --bind "$W" "$W" --dev /dev --proc /proc --unshare-net --new-session --die-with-parent --)
elif command -v setsid >/dev/null 2>&1; then
  WRAP=(setsid -w); NET="没有 bwrap（或者用不了），没有断网；PATH 里没有真的 curl、wget"
else
  NET="没有 bwrap、setsid，没有断网；没有终端可确认的那一条跳过"
fi

C=""; CASE=""; BAD=0; FAILS=0; RUNS=0; RC=0
LOCALE=(LANG=zh_CN.UTF-8); EXTRA=(); TOOLS=""; BARE=0
# new_case <名字> [arch|brew]：新的沙箱。第二个参数决定 PATH 里有没有 pacman/makepkg/fakeroot、brew。
new_case() {
  finish_case
  CASE=$1; C=$W/$SHN/$1; BAD=0
  mkdir -p "$C/home" "$C/tmp" "$C/state"
  cp -r "$F/web" "$C/state/web"
  echo Linux >"$C/state/os"; echo x86_64 >"$C/state/arch"
  case "${2:-}" in
    arch) TOOLS=$W/tools-arch: ;;
    brew) TOOLS=$W/tools-brew:; echo Darwin >"$C/state/os"; echo arm64 >"$C/state/arch"; echo "$V_NEW" >"$C/state/brew-latest" ;;
    *) TOOLS="" ;;
  esac
  LOCALE=(LANG=zh_CN.UTF-8); EXTRA=(); RUNS_IN_CASE=0; CBIN=""; BARE=0; CASE_BINDS=()
}
# as_root_case：这一组当 root 跑（用 bwrap 时另加 --unshare-user --uid 0）：/usr/local 换成沙箱里的 $C/usr-local
# （bwrap 的 --bind，真的 /usr/local 不动）。没有 bwrap 的交回 1，这一组不跑（那时脚本会去写真的 /usr/local）。
as_root_case() {
  [ "${WRAP[0]:-}" = bwrap ] || { echo "  跳过  ${SHN}：${CASE}（没有 bwrap，不能把 /usr/local 换成沙箱里的）"; CASE=""; return 1; }
  mkdir -p "$C/usr-local"
  CASE_BINDS=(--unshare-user --uid 0 --gid 0 --bind "$C/usr-local" /usr/local)
  echo 0 >"$C/state/uid"
}
# set_wrap：这一次用的外壳，放进 RUNWRAP（这一组要另挂的加在 bwrap 的 -- 前面）。
set_wrap() {
  RUNWRAP=("${WRAP[@]}")
  if [ "$BARE" = 1 ]; then RUNWRAP=(setsid -w); fi
  if [ ${#CASE_BINDS[@]} -gt 0 ]; then RUNWRAP=("${WRAP[@]:0:${#WRAP[@]}-1}" "${CASE_BINDS[@]}" --); fi
}
# running <命令行>：起一个名叫 litemiyu 的进程（拷来的 sleep），HOME 是沙箱的，进程号在 $! 里。
# bwrap 里另有一个用户空间，看不到外面的进程运行的是哪个程序：这一组从这里起不套 bwrap（PATH 里照样只有假工具）。
running() {
  mkdir -p "$C/x"
  cp "$SLEEP" "$C/x/litemiyu"
  BARE=1
  (HOME=$C/home exec -a "$1" "$C/x/litemiyu" 300) & sleep 0.3
}
# case_bin <不要的命令…>：这一组用自己的基本命令目录（$C/state/bin，假 apt-get 往这里装），去掉列出的几个。
case_bin() {
  mkdir -p "$C/state/bin"
  for f in "$SBIN"/*; do
    n=${f##*/}
    for x in "$@"; do [ "$n" = "$x" ] && continue 2; done
    cp -P "$f" "$C/state/bin/"
  done
  CBIN=$C/state/bin
}
# termux_case <名字> [arch|""] [不要的命令…]：Termux 那样的沙箱：uname -o 是 Android、有 getprop 和 pkg（还有 apt-get）、
# 设了 TERMUX_VERSION 和 PREFIX、没有 sudo；/etc/os-release 不读（Android 那一支不看它）。
termux_case() {
  local name=$1 kind=${2:-}
  shift; [ $# -gt 0 ] && shift
  new_case "$name" "$kind"
  echo Android >"$C/state/osname"; echo aarch64 >"$C/state/arch"; echo 14 >"$C/state/android-release"
  case_bin sudo "$@"
  TOOLS="$W/tools-termux:$TOOLS"
  mkdir -p "$C/usr"
  EXTRA=(TERMUX_VERSION=0.118.3 PREFIX="$C/usr")
}
finish_case() {
  [ -n "$CASE" ] || return 0
  RUNS=$((RUNS + 1))
  if [ "$BAD" = 0 ]; then echo "  过    ${SHN}：$CASE"; else FAILS=$((FAILS + 1)); fi
  CASE=""
}
sandbox_env() {
  printf '%s\n' HOME="$C/home" PATH="$TOOLS${CBIN:-$SBIN}:$C/state/root/usr/bin:$C/state/brew/bin" TMPDIR="$C/tmp" \
    FAKE="$C/state" SHELL=/bin/bash TERM=dumb "${LOCALE[@]}" "${EXTRA[@]}"
}
# inst <参数…>：在沙箱里从文件跑一次 install.sh（sh <文件> <参数>）。输出在 $C/out（标准输出和标准错误合在一起），
# 退出码在 RC，假工具收到的调用在 $C/state/calls。
inst() {
  : >"$C/state/calls"
  mapfile -t envs < <(sandbox_env)
  set_wrap
  "${RUNWRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh" "$@" >"$C/out" 2>&1 </dev/null
  RC=$?
  keep_out
}
keep_out() { RUNS_IN_CASE=$((${RUNS_IN_CASE:-0} + 1)); cp "$C/out" "$C/out.$RUNS_IN_CASE"; }
# inst_pipe <参数…>：像 curl … | sh -s -- <参数> 那样从管道跑一次（cat install.sh | sh -s -- <参数>）。
inst_pipe() {
  : >"$C/state/calls"
  mapfile -t envs < <(sandbox_env)
  set_wrap
  cat "$D/install.sh" | "${RUNWRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" -s -- "$@" >"$C/out" 2>&1
  RC=$?
  keep_out
}
# run_line <一行命令>：把屏幕上印出来的那一行原样交给沙箱里的 sh -c，在 $C/work 里跑，像人把它复制到终端里。
# PATH 里的 sh 是这一套正在测的那一种 sh，curl 是假的（短链给的是 install.sh 本身）。输出、退出码照 inst。
run_line() {
  : >"$C/state/calls"
  mkdir -p "$C/work"
  mapfile -t envs < <(sandbox_env)
  set_wrap
  (cd "$C/work" && "${RUNWRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" -c "$1") >"$C/out" 2>&1 </dev/null
  RC=$?
  keep_out
}
# printed <字>：印出来的命令：输出里含这段字的那一行的下一行，必须正好缩进四格、只有 ASCII（能整行复制，行里不夹中文的
# 标点），去掉缩进放进 CMD。
printed() {
  CMD=$(awk -v h="$1" 'f { print; exit } index($0, h) { f = 1 }' "$C/out")
  case "$CMD" in
    "    "[!\ ]*) CMD=${CMD#    } ;;
    *) no "「$1」下一行不是缩进四格的命令：「${CMD}」"; CMD=""; return 1 ;;
  esac
  if [ "$(LC_ALL=C tr -d '\000-\177' <<<"$CMD" | wc -c)" != 0 ]; then no "印出来的命令里有非 ASCII 的字：$CMD"; fi
  return 0
}
# label_cmd <标签>：成功的结尾「更新」「卸载」那一列后面的命令，放进 CMD。
label_cmd() {
  CMD=$(sed -n "s/^  $1  *//p" "$C/out" | head -n 1)
  [ -n "$CMD" ] || no "没有「$1」那一行"
}
# check_listed_lines <文件> <说明那一行里的字>：说明下面印的「    行号:内容」每一行都和文件里的那一行一样；然后照着把这几行
# 从文件里删掉（像人照提示去删）。
check_listed_lines() {
  local file=$1 nums="" l n text
  while IFS= read -r l; do
    n=${l%%:*}; n=${n#    }; text=${l#*:}
    [ "$(sed -n "${n}p" "$file")" = "$text" ] || no "印出来的第 $n 行「${text}」和文件里的「$(sed -n "${n}p" "$file")」不一样"
    nums="$nums $n"
  done < <(awk -v h="$2" 'f && /^    [0-9]+:/ { print; next } f { exit } index($0, h) { f = 1 }' "$C/out")
  [ -n "$nums" ] || { no "「$2」下面没有列出行"; return; }
  awk -v list="$nums" 'BEGIN { split(list, a, " "); for (i in a) d[a[i]] = 1 } !(FNR in d)' "$file" >"$file.new" && mv "$file.new" "$file"
}
# cmd_is <应该是的命令>：CMD 就是这一条。
cmd_is() { [ "$CMD" = "$1" ] || no "印出来的命令是「${CMD}」，应该是「$1」"; }
# no <说明>：这一组没过。头一次没过时印出这一次的输出。
no() {
  echo "  没过  ${SHN}：${CASE}：$1"
  if [ "$BAD" = 0 ]; then sed 's/^/        | /' "$C/out" | head -n 60; fi
  BAD=1
}
rc_is() { [ "$RC" = "$1" ] || no "退出码是 ${RC}，应该是 $1"; }
has() { grep -Fxq -- "$1" "$C/out" || no "输出里没有这一行：$1"; }
has_text() { grep -Fq -- "$1" "$C/out" || no "输出里没有：$1"; }
lacks() { if grep -Fq -- "$1" "$C/out"; then no "输出里不该有：$1"; fi; }
# end_is <一行>：结尾那一行（顶格、以符号开头的行）只有一行，就是这一行。
end_is() {
  ends=$(grep -E '^(✓|✗|!|\[ok\]|\[failed\]) ' "$C/out")
  [ "$ends" = "$1" ] || no "结尾那一行是「${ends}」，应该是「$1」"
}
# in_order <一行>…：这几行都在，而且照这个次序。
in_order() {
  last=0
  for l in "$@"; do
    n=$(grep -Fxn -- "$l" "$C/out" | head -n 1 | cut -d: -f1)
    if [ -z "$n" ]; then no "输出里没有这一行：$l"; return; fi
    if [ "$n" -le "$last" ]; then no "次序不对：$l"; return; fi
    last=$n
  done
}
called() { grep -Fq -- "$1" "$C/state/calls" || { no "假工具没有收到：$1"; sed 's/^/        calls| /' "$C/state/calls"; }; }
not_called() { if grep -Fq -- "$1" "$C/state/calls"; then no "假工具不该收到：$1"; fi; }
# called_before <甲> <乙>：调用记录里甲在乙前面。
called_before() {
  a=$(grep -Fn -- "$1" "$C/state/calls" | head -n 1 | cut -d: -f1)
  b=$(grep -Fn -- "$2" "$C/state/calls" | head -n 1 | cut -d: -f1)
  if [ -z "$a" ] || [ -z "$b" ] || [ "$a" -ge "$b" ]; then no "调用的次序不对：「$1」应该在「$2」前面"; fi
}
is_file() { [ -f "$1" ] || no "应该有文件 ${1#"$C"/}"; }
is_gone() { if [ -e "$1" ] || [ -L "$1" ]; then no "不该有 ${1#"$C"/}"; fi; }
link_is() { [ "$(readlink "$1")" = "$2" ] || no "${1#"$C"/} 指向 $(readlink "$1")，应该指向 $2"; }
same() { [ "$1" = "$2" ] || no "$3：是「$1」，应该是「$2」"; }
no_ctrl() {
  if grep -q $'\033' "$C/out"; then no "不是终端，输出里却有 ESC"; fi
  if grep -q $'\r' "$C/out"; then no "不是终端，输出里却有回车"; fi
}
logs_left() { find "$C/tmp" -maxdepth 1 -name 'mi-agent-install.*' | wc -l; }
# kept_log：失败的结尾印了记录文件的路径，那个文件还在，里面有 $1。
kept_log() {
  p=$(sed -n 's/^  \(完整的输出\|Full output\)  //p' "$C/out")
  if [ -z "$p" ]; then no "结尾没有印记录文件的路径"; return; fi
  [ -f "$p" ] || { no "记录文件 $p 不在了"; return; }
  grep -Fq -- "$1" "$p" || no "记录文件里没有：$1"
}

H_BIN='~/.local/bin/mi'
OK='✓'; NO='✗'

# arch_has <包> <版本>：pacman 装着它（换掉以前的）；没有参数的，什么都没有装。arch_ver <包>：装着的版本，没有装的是空的。
arch_has() { rm -rf "$C/state/root"; [ $# = 0 ] || run_line "pkgdb add $1 $2-1"; }
arch_ver() { sed -n "s/^$1 //p" "$C/state/root/db" 2>/dev/null; }
# put_old <目录>：放一个旧版的程序。
put_old() { mkdir -p "$1"; printf '#!/bin/sh\necho "litemiyu %s"\n' "$V_OLD" >"$1/litemiyu"; chmod +x "$1/litemiyu"; }
# brew_old：用 Homebrew 装着旧版，tap 也在。
brew_old() {
  rm -rf "$C/state/brew"; put_old "$C/state/brew/Cellar/litemiyu/$V_OLD/bin"
  mkdir -p "$C/state/brew/bin" "$C/state/brew/Taps/miyu-agent/tap/.git"
  ln -s "../Cellar/litemiyu/$V_OLD/bin/litemiyu" "$C/state/brew/bin/litemiyu"
}
latest_is() { echo "https://github.com/miyu-agent/mi/releases/tag/v$1" >"$C/state/web/$GH/latest.redirect"; }
# way_case <方式> <旧版的版本> [沙箱的名字]：已经用这种方式装着旧版的沙箱，最新版是 V_THREE。装着 V_THREE 的是改名以后的包。
# MINE 是命令的位置，SHOWN 是印出来的方式，NEW_SHOWN 是换好以后的，TOOL 是换程序的调用。
way_case() {
  local way=$1 pkg=litemiyu tool=$1
  new_case "${3:-way-$1}"
  latest_is "$V_THREE"
  SYS=$C/home/sys
  case "$way" in *-scoped) pkg=@miyu-agent/litemiyu; tool=${way%-scoped} ;; esac
  [ "$2" = "$V_OLD" ] || pkg=mi-agent
  printf '%s\n' litemiyu@$V_OLD "@miyu-agent/litemiyu@$V_OLD" "@miyu-agent/litemiyu-linux-x64@$V_OLD" "mi-agent@$V_THREE" "@miyu-agent/mi-agent-linux-x64@$V_THREE" >"$C/state/registry"
  case "$tool" in
    npm) d=$C/home/.nvm/versions/node/v24/bin; mkdir -p "$d" "${d%/bin}/lib/node_modules" ;;
    pnpm) d=$C/home/.pnpm ;; yarn) d=$C/home/.yarn/bin ;; bun) d=$C/home/.bun/bin ;;
    *) d=$SYS/usr/bin ;;
  esac
  case "$tool" in
    deb | rpm) TOOLS=$W/tools-$tool: ;;
    pacman) TOOLS=$W/tools-arch: ;;
    *) TOOLS=$W/tools-js: ;;
  esac
  mkdir -p "$d"
  EXTRA=(SYSROOT="$SYS" PNPM_HOME="$C/home/.pnpm" PATH="$TOOLS$SBIN:$d")
  MINE=$d/litemiyu; SHOWN="$tool 包 $pkg"; NEW_SHOWN="$tool 包 mi-agent"
  case "$tool" in
    npm) run_line "npm install -g --prefix ${d%/bin} $pkg@$2"; TOOL="npm install -g --prefix ${d%/bin} --include=optional --force mi-agent@$V_THREE" ;;
    pnpm) run_line "pnpm add -g $pkg@$2"; TOOL="pnpm add -g mi-agent@$V_THREE" ;;
    yarn) run_line "yarn global add $pkg@$2"; TOOL="yarn global add mi-agent@$V_THREE" ;;
    bun) run_line "bun add -g $pkg@$2"; TOOL="bun add -g mi-agent@$V_THREE" ;;
    *) if [ "$tool" = pacman ]; then NEW_SHOWN="pacman 包 mi-agent-bin"; [ "$2" = "$V_OLD" ] || pkg=mi-agent-bin SHOWN=$NEW_SHOWN; fi
       run_line "$([ "$tool" != pacman ] || echo META=1) pkgdb add $pkg $2-1"
       case "$tool" in deb) TOOL="dpkg -i " ;; rpm) TOOL="rpm -U --nosignature --replacepkgs " ;; *) TOOL="pacman -U " ;; esac ;;
  esac
  rc_is 0
}
old_data() {
  mkdir -p "$C/home/.config/litemiyu" "$C/home/.local/share/litemiyu/sessions/a"
  printf '[tui]\ntimeline_expand_edit = true\n' >"$C/home/.config/litemiyu/config.toml"
  echo '{"k":"revert","skip":[[0,1]]}' >"$C/home/.local/share/litemiyu/sessions/a/log.jsonl"
}
runs_is() { # 不动 $C/out 和记下的调用
  cp "$C/out" "$C/out.was"; cp "$C/state/calls" "$C/calls.was"; run_line "$MINE --version"; same "$(cat "$C/out")" "$([ "$1" = "$V_OLD" ] && echo litemiyu || echo mi) $1" "$MINE 的版本"
  mv "$C/out.was" "$C/out"; mv "$C/calls.was" "$C/state/calls"
}

# 假的包管理器自己：换名字时和真的一样做（都是在容器里用真的试出来的）。两个命令现在各是哪一版，照 now_is 对。
now_is() { # now_is <mi 的回答> <litemiyu 的回答>，没有的写 none
  local c a want
  for c in mi litemiyu; do
    if [ $c = mi ]; then want=$1; else want=$2; fi
    run_line "command -v $c >/dev/null || { echo none; exit; }; $c --version 2>/dev/null || echo broken"
    a=$(cat "$C/out"); same "$a" "$want" "$c 现在"
  done
}
do_is() { run_line "$1"; rc_is "$2"; }
fakes_ok() {
  local web=web/$GH/download way add rm_ pre old="litemiyu $V_OLD" new="mi $V_MI" deb rpm zst olddeb oldrpm oldzst
  deb=$web/v$V_MI/mi-agent_$V_MI-1_amd64.deb rpm=$web/v$V_MI/mi-agent-$V_MI-1.x86_64.rpm zst=$web/v$V_MI/mi-agent-bin-$V_MI-1-x86_64.pkg.tar.zst
  olddeb=$web/v$V_OLD/litemiyu_$V_OLD-1_amd64.deb oldrpm=$web/v$V_OLD/litemiyu-$V_OLD-1.x86_64.rpm oldzst=$web/v$V_OLD/litemiyu-$V_OLD-1-x86_64.pkg.tar.zst
  for way in npm pnpm yarn bun; do
    way_case $way "$V_OLD" fake-$way
    printf '%s\n' "mi-agent@$V_MI" mi-agent@0.0.1 @avcodes/mi@1.0.0 >>"$C/state/registry"
    case $way in
      npm) pre=${MINE%/bin/litemiyu}; add="npm install -g --prefix $pre --force" rm_="npm uninstall -g --prefix $pre" ;;
      yarn) add="yarn global add" rm_="yarn global remove" ;;
      *) add="$way add -g" rm_="$way remove -g" ;;
    esac
    # 三步：mi 从第一步起一直能用
    now_is none "$old"
    if [ $way = npm ]; then do_is "${add% --force} mi-agent@$V_MI" 239; has_text EEXIST; now_is none "$old"; fi
    do_is "$add mi-agent@$V_MI" 0; if [ $way = pnpm ]; then now_is "$new" "$old"; else now_is "$new" "$new"; fi
    do_is "$rm_ litemiyu" 0
    case $way in npm) now_is "$new" none ;; pnpm) now_is "$new" broken ;; *) now_is "$new" "$new" ;; esac
    do_is "${add% --force} mi-agent@$V_MI" 0; now_is "$new" "$new"
    # 退回：先卸再装；不卸直接装的，yarn 仍是新的
    do_is "$rm_ mi-agent" 0; now_is none none
    do_is "$add litemiyu@$V_OLD" 0; now_is none "$old"
    do_is "$rm_ litemiyu" 0; do_is "$add mi-agent@$V_MI" 0; do_is "$add litemiyu@$V_OLD" 0
    if [ $way = yarn ]; then now_is "$new" "$new"; else now_is "$new" "$old"; fi
    do_is "$rm_ litemiyu" 0; do_is "$rm_ mi-agent" 0
    # 占名字的那一版直接换；别人的 mi：pnpm 拒绝，别的都不声不响盖掉
    do_is "$add mi-agent@0.0.1" 0; now_is mi-agent@0.0.1 none; do_is "$add mi-agent@$V_MI" 0; now_is "$new" "$new"
    do_is "$rm_ mi-agent" 0; do_is "$add @avcodes/mi@1.0.0" 0; do_is "$add litemiyu@$V_OLD" 0
    if [ $way = pnpm ]; then do_is "$add mi-agent@$V_MI" 1; has_text ERR_PNPM_GLOBAL_BIN_CONFLICT; now_is @avcodes/mi@1.0.0 "$old"
    else do_is "$add mi-agent@$V_MI" 0; now_is "$new" "$new"; fi
  done
  for way in deb rpm; do
    way_case $way "$V_OLD" fake-$way
    if [ $way = deb ]; then add="dpkg -i $C/state/" rm_="dpkg -r" new_pkg=$deb old_pkg=$olddeb
    else add="rpm -U --nosignature --replacepkgs $C/state/" rm_="rpm -e" new_pkg=$rpm old_pkg=$oldrpm; fi
    now_is none "$old"; do_is "$add$new_pkg" 0; now_is "$new" "$new"
    do_is "$add$old_pkg" 1; now_is "$new" "$new"
    do_is "$rm_ mi-agent" 0; now_is none none; do_is "$add$old_pkg" 0; now_is none "$old"
    # 断在中途：dpkg 一直有命令；rpm 有一处两个都用不了，再装一次先失败、第二次才成
    echo kill >"$C/state/breaks"
    if [ $way = deb ]; then do_is "$add$new_pkg" 1; now_is "$new" "$new"
    else do_is "$add$new_pkg" 137; now_is none none; rm "$C/state/breaks"; do_is "$add$new_pkg" 1; has_text "symlink failed"; fi
    rm -f "$C/state/breaks"; do_is "$add$new_pkg" 0; now_is "$new" "$new"
    do_is "$rm_ mi-agent; pkgdb add other 1; $add$old_pkg" 0; do_is "$add$new_pkg" 1; now_is "mi 0.4 (other)" "$old"
  done
  way_case pacman "$V_OLD" fake-pacman
  add="pacman -U --noconfirm"
  now_is none "$old"; do_is "$add $C/state/$zst" 1; has_text "are in conflict"; now_is none "$old"
  do_is "$add --ask 4 $C/state/$zst" 0; now_is "$new" "$new"
  do_is "$add $C/state/$oldzst" 1; do_is "$add --ask 4 $C/state/$oldzst" 0; now_is none "$old"
  # 占名字的包和旧包都在；占着 mi 的 python-model-index 也会被卸掉；别的包占着的拒绝
  do_is "pkgdb add mi-agent 2026.12.3-1" 0; now_is "$old" "$old"; do_is "$add --ask 4 $C/state/$zst" 0; now_is "$new" "$new"
  do_is "pkgdb del mi-agent-bin; pkgdb add python-model-index 1-1; $add --ask 4 $C/state/$zst" 0; now_is "$new" "$new"
  do_is "pkgdb del mi-agent-bin; pkgdb add other 1-1; $add --ask 4 $C/state/$zst" 1; has_text "exists in filesystem (owned by other)"; do_is "pkgdb del other" 0
  # 断在卸旧和装新之间：两头都没有
  for pre in int kill half half-files; do
    do_is "$add --ask 4 $C/state/$oldzst" 0; now_is none "$old"; echo $pre >"$C/state/breaks"
    run_line "$add --ask 4 $C/state/$zst"; rm "$C/state/breaks"
    if [ $pre = int ]; then rc_is 0; else rc_is 137; do_is "$add $C/state/$zst" 1; has_text "unable to lock"; rm "$C/home/sys/db.lck"; fi
    if [ $pre = half-files ]; then now_is "$new" "$new"; else now_is none none; fi
    case $pre in half*) do_is "$add $C/state/$zst" 1; do_is "pacman -Rdd --noconfirm mi-agent-bin" 0 ;; esac
    if [ $pre = half-files ]; then do_is "$add $C/state/$zst" 1; has_text "exists in filesystem"; fi
    do_is "$add --overwrite /usr/* $C/state/$zst" 0; now_is "$new" "$new"
  done
  # Homebrew
  new_case fake-brew brew; brew_old; echo "$V_MI" >"$C/state/brew-latest"; pre=miyu-agent/tap; old="litemiyu $V_OLD"
  do_is "brew install $pre/mi-agent" 0; has_text "just not migrated"; now_is none "$old"
  do_is "brew upgrade $pre/litemiyu" 1; has_text "resolves to"; now_is none "$old"
  mkdir -p "$C/state/brew/var/homebrew/pinned"; : >"$C/state/brew/var/homebrew/pinned/litemiyu"; do_is "brew upgrade $pre/mi-agent" 1; now_is none "$old"; rm "$C/state/brew/var/homebrew/pinned/litemiyu"
  do_is "brew upgrade $pre/mi-agent" 0; now_is "$new" "$new"
  do_is "brew list --versions litemiyu" 0; has "mi-agent $V_MI"
  do_is "brew uninstall --force litemiyu" 0; now_is none none; is_gone "$C/state/brew/Cellar/mi-agent"
  brew_old; echo kill >"$C/state/breaks"; do_is "brew upgrade $pre/mi-agent" 137; now_is none none; rm "$C/state/breaks"
  do_is "brew upgrade $pre/mi-agent" 0; now_is none none; do_is "brew link mi-agent" 0; now_is "$new" "$new"
}

# 已经用别的方式装过的：用原来的方式更新、接着迁移，不另装第二份；换不成的旧的照样能用。
other_ways() {
  local way
  for way in npm npm-scoped pnpm yarn bun deb rpm pacman; do
    way_case "$way" "$V_OLD"; old_data
    inst --yes
    rc_is 0
    in_order "  方式    ${SHOWN}（$(sed "s|^$C/home|~|" <<<"$MINE")）" "  版本    $V_OLD → $V_THREE" "  $OK 试运行：mi $V_THREE" \
      "$OK 已更新：$V_OLD → ${V_THREE}（${NEW_SHOWN}）" "$OK 迁移完成"
    grep -q "^  命令    " "$C/out" || no "没有印出要运行的命令"
    called "$TOOL"
    is_gone "$C/home/.local/bin"; is_gone "$C/home/.local/lib/mi-agent"; is_gone "$C/home/.mi-agent.updating"
    is_file "$C/home/.mi-agent/config/config.toml"
    runs_is "$V_THREE"
    inst
    rc_is 0
    end_is "$OK 已经是最新版：mi ${V_THREE}（${NEW_SHOWN}）"
    not_called "$TOOL"

    # 已经是新版、还没有迁移的，直接迁移
    way_case "$way" "$V_THREE" "way-$way-new"; old_data
    inst --yes
    rc_is 0
    in_order "$OK 已经是最新版：mi ${V_THREE}（${NEW_SHOWN}）" "$OK 迁移完成"
    not_called "$TOOL"

    # 换到一半失败的：说程序不能用了，再运行一次照原来的方式装好，不另装一份
    way_case "$way" "$V_OLD" "way-$way-breaks"
    : >"$C/state/breaks"
    inst
    rc_is 1
    # pnpm 的旧包这时还没有动。
    if [ $way = pnpm ]; then has "  仍然是原来的 ${V_OLD}，可以继续使用。"; end="已更新：$V_OLD → $V_THREE"
    else has "  原来的程序现在无法运行，请重新运行，继续完成更新。"; is_file "$C/home/.mi-agent.updating"; end="安装成功：mi $V_THREE"; fi
    rm "$C/state/breaks"
    inst
    rc_is 0
    end_is "$OK $end（${NEW_SHOWN}）"
    called "$TOOL"
    runs_is "$V_THREE"; is_gone "$C/home/.mi-agent.updating"; is_gone "$C/home/.local/bin"
  done

  # 软件源里还没有新版，或者只有主包、没有平台包：什么都不换
  for way in npm pnpm yarn bun; do
    for gone in "mi-agent@$V_THREE" "@miyu-agent/mi-agent-linux-x64@$V_THREE"; do
      way_case "$way" "$V_OLD" "way-$way-missing-${gone%%/*}"; old_data
      grep -Fxv "$gone" "$C/state/registry" >"$C/state/registry.new"; mv "$C/state/registry.new" "$C/state/registry"
      inst --yes
      rc_is 1
      end_is "$NO 更新没有完成：$way 取不到 ${gone%@*} $V_THREE"
      has "  没有改动你的系统。"
      not_called "$TOOL"
      runs_is "$V_OLD"; is_file "$C/home/.config/litemiyu/config.toml"
    done
  done

  # 锁被别的程序占着：不等，旧的照样能用，数据不动；换开以后再运行一次就好
  for way in deb rpm pacman; do
    way_case "$way" "$V_OLD" "way-$way-locked"; old_data
    : >"$C/state/locked"
    inst --yes
    rc_is 1
    has "  仍然是原来的 ${V_OLD}，可以继续使用。"
    kept_log "lock"
    printed "出错的原因在上面最后的输出里，解决以后再运行一次："; cmd_is "$FILE_CMD --yes"; again_cmd=$CMD
    is_file "$C/home/.config/litemiyu/config.toml"
    runs_is "$V_OLD"
    rm "$C/state/locked"
    run_line "$again_cmd"
    rc_is 0
    has "$OK 迁移完成"
    # 下载的包不对：不交给包管理器
    way_case "$way" "$V_OLD" "way-$way-badsum"
    for f in "$C/state/web/$GH/download/v$V_THREE"/mi-agent*"$V_THREE"-1[_.-]*; do echo x >>"$f"; done
    inst
    rc_is 1
    end_is "$NO 更新没有完成：下载的文件和校验和不一致"
    not_called "$TOOL"
    # sudo 要密码而没有终端
    way_case "$way" "$V_OLD" "way-$way-password"
    : >"$C/state/sudo-asks"
    if [ ${#WRAP[@]} -gt 0 ]; then
      inst
      rc_is 1
      end_is "$NO 没有更新：需要 root 的密码，但是没有可以输入的终端"
      printed "解决以后再运行一次："; cmd_is "$FILE_CMD"
      not_called "$TOOL"
    fi
  done

  # npm 的目录要 root 才能写：用 sudo，用的还是那一个 npm
  way_case npm "$V_OLD" way-npm-root
  chmod a-w "$C/home/.nvm/versions/node/v24/bin" "$C/home/.nvm/versions/node/v24/lib/node_modules"
  if [ -w "$C/home/.nvm/versions/node/v24/bin" ]; then chmod u+w "$C/home/.nvm/versions/node/v24/bin"; else
    inst
    rc_is 0
    grep -Fq "  命令    sudo env HOME=/root $TOOL && " "$C/out" || no "没有印出带 sudo 的命令"
    called "sudo env PATH="; called "npm HOME=/root"
    runs_is "$V_THREE"
  fi
  # 装它的工具不在了，或者它的全局目录是另一个：不装第二份
  way_case bun "$V_OLD" way-bun-gone
  EXTRA[2]="PATH=$SBIN:$C/home/.bun/bin"
  inst
  rc_is 1
  end_is "$NO 没有更新：找不到 bun，mi 是用它安装的"
  way_case bun "$V_OLD" way-bun-elsewhere
  mkdir -p "$C/fake"; printf '#!/bin/sh\necho /opt/bun/bin\n' >"$C/fake/bun"; chmod +x "$C/fake/bun"
  EXTRA[2]="PATH=$C/fake:$SBIN:$C/home/.bun/bin"
  inst
  rc_is 1
  end_is "$NO 没有更新：bun 的全局目录不是 ~/.bun/bin"
  # 那个目录是 root 的（用 sudo 装给整台机器的）：请他用 sudo 再运行，找得到同一个目录
  for way in pnpm bun; do
    way_case $way "$V_OLD" way-$way-of-root
    mkdir -p "$C/fake"; printf '#!/bin/sh\necho /else/bin\n' >"$C/fake/$way"; chmod +x "$C/fake/$way"
    echo "${MINE%/litemiyu}" >"$C/state/of-root"
    EXTRA[2]="PATH=$C/fake:$W/tools-owner:$SBIN:${MINE%/litemiyu}"
    inst --yes
    rc_is 1
    end_is "$NO 没有更新：$way 的全局目录不是 $(sed "s|^$C/home|~|" <<<"${MINE%/litemiyu}")"
    if [ $way = pnpm ]; then dir=PNPM_HOME=$C/home/.pnpm; else dir=BUN_INSTALL=$C/home/.bun; fi
    printed "它是用 root 安装的，请用 sudo 运行："; cmd_is "sudo env \"PATH=\$PATH\" $dir $FILE_CMD --yes"
  done
  # pnpm 的目录没有设在环境里：认不准，不动
  way_case pnpm "$V_OLD" way-pnpm-unsure
  EXTRA[1]=PNPM_HOME=
  inst
  rc_is 1
  end_is "$NO 没有更新：无法确定 ~/.pnpm/litemiyu 是怎样安装的"
  not_called pnpm

  # 装着的比最新的正式版新：不退回去
  way_case npm "$V_THREE" way-newer
  latest_is "$V_TWO"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_THREE}（npm 包 mi-agent）"
  not_called "npm"

  # 手动解开的：旧的不动，照印出来的命令改名以后装上；新的照样迁移
  new_case way-by-hand
  latest_is "$V_THREE"
  EXTRA=(PATH="$SBIN:$C/home/opt/bin:$C/home/.local/bin"); MINE=$C/home/opt/bin/litemiyu
  run_line "put $V_OLD $C/home/opt/bin"; old_data
  inst --yes
  rc_is 1
  end_is "$NO 没有更新：无法确定 ~/opt/bin/litemiyu 是怎样安装的"
  runs_is "$V_OLD"; is_gone "$C/home/.local/bin"; is_file "$C/home/.config/litemiyu/config.toml"
  inst --yes
  printed "请先把它改名移走，例如改成 litemiyu.bak："; cmd_is "mv ~/opt/bin/litemiyu ~/opt/bin/litemiyu.bak"; mv_cmd=$CMD
  printed "然后再运行一次："; again_cmd=$CMD
  run_line "$mv_cmd"; rc_is 0
  run_line "$again_cmd"; rc_is 0
  has "$OK 安装成功：mi $V_THREE"; has "$OK 迁移完成"
  new_case way-by-hand-new
  EXTRA=(PATH="$SBIN:$C/home/opt/bin")
  run_line "put $V_THREE $C/home/opt/bin"; old_data
  inst --yes
  rc_is 0
  in_order "! 没有更新：无法确定 ~/opt/bin/litemiyu 是怎样安装的" "$OK 迁移完成"

  # PATH 里两份：更新在用的那一份，另一份列出来、不动
  way_case npm "$V_OLD" way-two-copies
  EXTRA+=(); inst_local=$C/home/.local/bin
  EXTRA[2]="PATH=$TOOLS$SBIN:$inst_local"
  inst --version "$V_OLD"; rc_is 0
  EXTRA[2]="PATH=$TOOLS$SBIN:${MINE%/litemiyu}:$inst_local"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_THREE}（npm 包 mi-agent）"
  has "  还有其他的 mi，没有改动："
  has "    ~/.local/bin/litemiyu  ${V_OLD}（由这个脚本安装）"
  lacks "在这个终端中运行 litemiyu"
  EXTRA[2]="PATH=$TOOLS$SBIN:$inst_local:${MINE%/litemiyu}"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → $V_THREE"
  has "    ~/.nvm/versions/node/v24/bin/litemiyu  ${V_THREE}（npm 包 mi-agent）"

  # 临时目录不许运行程序（noexec）：那里的程序都不算可执行，移走以后才是。用假的 tar、mv 照着做
  new_case tmp-noexec
  case_bin; rm "$C/state/bin/tar" "$C/state/bin/mv"
  printf '#!/bin/sh\n%s "$@" || exit\nfor d; do :; done\n[ ! -d "$d" ] || chmod -x "$d"/*/mi* 2>/dev/null; exit 0\n' "$SBIN/tar" >"$C/state/bin/tar"
  printf '#!/bin/sh\n%s "$@" || exit\nfor d; do :; done\n[ ! -f "$d/mi" ] || chmod +x "$d"/mi*; exit 0\n' "$SBIN/mv" >"$C/state/bin/mv"
  chmod +x "$C/state/bin/tar" "$C/state/bin/mv"
  inst
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  # 临时目录满了：说明满了，不让人去查网络
  if [ "${WRAP[0]}" = bwrap ] && bwrap --help 2>&1 | grep -q -- --size; then
    new_case tmp-full
    CASE_BINDS=(--size 4096 --tmpfs "$C/tmp")
    inst
    rc_is 1
    has "  临时目录 $C/tmp 没有空间，请清理它，或者用 TMPDIR 指定另一个目录。"
    printed "然后再运行一次："; lacks "请确认这台机器能打开"
    # 一个字节都不剩
    run_line 'head -c 4096 /dev/zero >"$TMPDIR/fill"; '"$FILE_CMD"
    rc_is 1
    has "  临时目录 $C/tmp 没有空间，请清理它，或者用 TMPDIR 指定另一个目录。"
    printed "然后再运行一次："; lacks "意外中止"; lacks "I/O error"
  fi

  # 在用的是自己放的旧版，后面还有一份：不动，说明怎样移走，也列出后面那一份；移走以后再运行，更新的就是它
  way_case npm "$V_OLD" way-by-hand-in-front; old_data
  EXTRA[2]="PATH=$C/home/opt/bin:$TOOLS$SBIN:${MINE%/litemiyu}"; npm_at=$MINE; MINE=$C/home/opt/bin/litemiyu
  run_line "put $V_OLD $C/home/opt/bin"
  inst --yes
  rc_is 1
  has "    ~/.nvm/versions/node/v24/bin/litemiyu  ${V_OLD}（npm 包 litemiyu）"
  printed "请先把它改名移走，例如改成 litemiyu.bak："; run_line "$CMD"; rc_is 0
  MINE=$npm_at; inst --yes; rc_is 0; runs_is "$V_THREE"

  # ~/.local/bin 写进了配置文件、这个终端里还没有，PATH 上是另一份旧版：新终端启动的是 ~/.local 那一份，更新它，数据不搬走
  way_case npm "$V_OLD" way-old-in-front; old_data
  EXTRA[2]="PATH=$TOOLS$SBIN"; inst --version "$V_OLD"; rc_is 0
  EXTRA[2]="PATH=$TOOLS$SBIN:${MINE%/litemiyu}"
  inst --yes
  rc_is 0
  has "$OK 已更新：$V_OLD → $V_THREE"
  in_order "  没有迁移数据。PATH 里排在前面的是旧版，它需要原来位置的数据：" "    ~/.nvm/versions/node/v24/bin/litemiyu"
  printed "请先更新或者移走它，然后再运行："; cmd_is "$PIPE_CMD -s -- migrate"
  is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"
  runs_is "$V_OLD"

  # 断在中途，装它的工具或者那个目录后来没有了：说一句，照没有装过的装，不停住
  for way in npm bun deb; do
    way_case $way "$V_OLD" way-$way-gone; old_data
    : >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; is_file "$C/home/.mi-agent.updating"
    [ $way != npm ] || rm -r "$C/home/.nvm"
    EXTRA[2]="PATH=$SBIN"
    inst --yes
    rc_is 0
    has "  上一次的更新没有做完，原来的安装方式已经不能使用，现在重新安装。"
    in_order "$OK 安装成功：mi $V_THREE" "$OK 迁移完成"
    is_gone "$C/home/.mi-agent.updating"; is_file "$C/home/.local/bin/litemiyu"
  done
  for act in uninstall purge; do
    way_case npm "$V_OLD" way-npm-gone-$act
    : >"$C/state/breaks"; inst; rm "$C/state/breaks"; is_file "$C/home/.mi-agent.updating"
    inst $act --yes; rc_is 0; is_gone "$C/home/.mi-agent.updating"
  done

  # bun 下载坏了的，旧的不动
  way_case bun "$V_OLD" way-bun-corrupt; : >"$C/state/corrupt"
  inst; rc_is 1; end_is "$NO 更新没有完成：bun 取不到 @miyu-agent/mi-agent-linux-x64 $V_THREE"; not_called "$TOOL"; runs_is "$V_OLD"

  # 用 root 更新 npm 的：缓存、日志不进那个用户的家目录，不迁移他的数据，也不看当前目录里的 .npmrc
  for who in sudo su-p; do
    way_case npm "$V_OLD" way-npm-$who; old_data
    if as_root_case; then
      if [ $who = sudo ]; then EXTRA+=(SUDO_USER=tester XDG_CACHE_HOME="$C/home/.cache")
      else echo "$C/home" >"$C/state/foreign"; mkdir "$C/opt"; mv "$C/home/.nvm" "$C/opt/"; MINE=$C/opt/.nvm/versions/node/v24/bin/litemiyu
        EXTRA[2]="PATH=$W/tools-owner:$TOOLS$SBIN:${MINE%/litemiyu}"; fi
      mkdir -p "$C/work"; echo "registry=https://example.invalid" >"$C/work/.npmrc"
      if [ $who = sudo ]; then
        : >"$C/state/breaks"; run_line "$FILE_CMD --yes"; rc_is 1; rm "$C/state/breaks"; is_file "$C/usr-local/lib/mi-agent.updating"
      fi
      run_line "$FILE_CMD --yes"
      rc_is 0; runs_is "$V_THREE"; is_gone "$C/usr-local/lib/mi-agent.updating"
      called "npm HOME=/root cache=$C/tmp/"; not_called "npm HOME=$C/home"; not_called "XDG=$C"; not_called "XDG=tester"
      printed "旧版的数据由各个用户自己迁移，请不加 sudo 运行："; cmd_is "$PIPE_CMD -s -- migrate"
      is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"
      for act in migrate "migrate back"; do
        run_line "$FILE_CMD $act --yes"; rc_is 1
        end_is "$NO 没有迁移：请用 $([ $who = sudo ] && echo tester || echo amy) 运行，前面不要加 sudo"
      done
      run_line "$FILE_CMD purge --yes"; label_cmd "卸载"; cmd_is "sudo env HOME=/root npm uninstall -g --prefix ${MINE%/bin/litemiyu} mi-agent"
      same "$(grep -c "没有卸载：" "$C/out")" 1 "「没有卸载」印了几遍"; is_file "$C/home/.config/litemiyu/config.toml"
      # HOME 就是 root 自己的家，只是挂进来的目录属于别人（容器）：照常迁移
      if [ $who = su-p ]; then
        echo "root:x:0:0::$C/home:/bin/sh" >"$C/passwd"; CASE_BINDS+=(--ro-bind "$C/passwd" /etc/passwd)
        inst --yes; rc_is 0; has "$OK 迁移完成"; is_file "$C/home/.mi-agent/config/config.toml"
      fi
    fi
  done

  # root 的 PATH 里有别的用户的一份：查清属主以前一次也不运行它
  new_case root-foreign
  if as_root_case; then
    mkdir -p "$C/home/amy/bin"; echo "$C/home/amy" >"$C/state/foreign"
    printf '#!/bin/sh\necho "$*" >>"$FAKE/ran"\necho "litemiyu %s"\n' "$V_OLD" >"$C/home/amy/bin/litemiyu"; chmod +x "$C/home/amy/bin/litemiyu"
    EXTRA=(PATH="$W/tools-owner:$SBIN:$C/home/amy/bin")
    for act in "" "--version $V_OLD" migrate; do
      run_line "$FILE_CMD $act --yes"
      rc_is 1; has_text "：$C/home/amy/bin/litemiyu 属于其他用户"
      printed "请用那个用户运行，前面不要加 sudo："; cmd_is "$PIPE_CMD -s -- ${act:+$act }--yes"
    done
    EXTRA=(PATH="$W/tools-owner:$SBIN:/usr/local/bin"); inst; rc_is 0
    EXTRA=(PATH="$W/tools-owner:$SBIN:/usr/local/bin:$C/home/amy/bin"); inst; rc_is 0
    has "    ~/amy/bin/litemiyu  ?（安装方式未知）"
    # 链接指到系统里 root 的另一个程序（mise、volta 就是这样）：它照名字运行那个用户的程序，也不运行
    mkdir "$C/home/mise"; mv "$C/home/amy/bin/litemiyu" "$C/home/mise/mise"; ln -s "$C/home/mise/mise" "$C/home/amy/bin/litemiyu"
    EXTRA=(PATH="$W/tools-owner:$SBIN:$C/home/amy/bin")
    inst --yes; rc_is 1; has_text "：$C/home/amy/bin/litemiyu 属于其他用户"
    rm -r "$C"/usr-local/*; inst uninstall --yes; rc_is 0; end_is "! 没有卸载：$C/home/amy/bin/litemiyu 属于 amy"
    is_gone "$C/state/ran"
  fi

  # root 登录，/usr/local/bin 是别的用户的（把 Node.js 的压缩包解到 /usr/local）：装的是 root 的，照常迁移
  new_case root-bin-owner
  if as_root_case; then
    old_data; echo /usr/local/bin >"$C/state/foreign"; latest_is "$V_THREE"
    EXTRA=(PATH="$W/tools-owner:$SBIN:/usr/local/bin")
    inst --yes; rc_is 0; in_order "$OK 安装成功：mi $V_THREE" "$OK 迁移完成"
    inst; rc_is 0; end_is "$OK 已经是最新版：mi $V_THREE"; lacks "没有迁移数据"
    inst migrate; rc_is 0; end_is "$OK 没有需要迁移的数据"
  fi

  # su -p：更新 /usr/local 以后说数据由各人自己迁移；那个用户自己的一份不用 root 卸载，说是谁的，不印 rm
  new_case su-p; latest_is "$V_THREE"
  EXTRA=(PATH="$SBIN"); inst --version "$V_OLD"; rc_is 0
  if as_root_case; then
    echo "$C/home" >"$C/state/foreign"
    EXTRA=(PATH="$W/tools-owner:$SBIN:/usr/local/bin"); inst; rc_is 0
    has "$OK 安装成功：mi $V_THREE"
    printed "旧版的数据由各个用户自己迁移，请不加 sudo 运行："; cmd_is "$PIPE_CMD -s -- migrate"
    rm -r "$C/usr-local/bin" "$C/usr-local/lib"
    EXTRA=(PATH="$W/tools-owner:$SBIN:$C/home/.local/bin")
    for act in uninstall purge; do
      inst $act --yes; rc_is 0
      end_is "! 没有卸载：$C/home/.local/bin/litemiyu 属于 amy"
      printed "请用 amy 运行以下命令卸载（不加 sudo）："; cmd_is "$PIPE_CMD -s -- $act"
      lacks "安装方式未知"; lacks "    rm "; is_file "$C/home/.local/bin/litemiyu"
    done
  fi

  # 用 sudo 更新 root 装的 pnpm、bun 那一份：卸载、更新的命令都带着它的目录。sudo 会换掉环境，照印的再运行一次，不会又装一份
  for way in pnpm bun; do
    way_case $way "$V_OLD" way-$way-sudo
    if as_root_case; then
      if [ $way = pnpm ]; then dir=PNPM_HOME=$C/home/.pnpm; more="-u SUDO_USER "; else dir=BUN_INSTALL=$C/home/.bun; more=""; fi
      EXTRA+=(SUDO_USER=tester "$dir"); inst --yes; rc_is 0; has "$OK 已更新：$V_OLD → ${V_THREE}（$way 包 mi-agent）"
      label_cmd "卸载"; cmd_is "sudo env $more\"PATH=\$PATH\" $dir HOME=/root $way remove -g mi-agent"
      label_cmd "更新"; cmd_is "curl -fsSL https://shorin.xyz/misetup | sudo env \"PATH=\$PATH\" $dir sh"
      mkdir -p "$C/fake"; printf '#!/bin/sh\nunset PNPM_HOME BUN_INSTALL\nexport PATH=%s SUDO_USER=tester\nexec "$@"\n' "$SBIN" >"$C/fake/sudo"; chmod +x "$C/fake/sudo"
      EXTRA=(PATH="$C/fake:$TOOLS$SBIN:${MINE%/litemiyu}"); run_line "$CMD"
      rc_is 0; end_is "$OK 已经是最新版：mi ${V_THREE}（$way 包 mi-agent）"
      is_gone "$C/usr-local/bin/litemiyu"
    fi
  done

  # sudo 装 /usr/local：那个用户自己的 ~/.local 里还有一份的，列出来，不动它
  way_case npm "$V_OLD" sudo-two; rm -r "$C/home/.nvm"; TOOLS=""
  EXTRA=(PATH="$SBIN"); inst; rc_is 0
  if as_root_case; then
    { cat /etc/passwd; echo "tester:x:1234:1234::$C/home:/bin/sh"; } >"$C/passwd"; CASE_BINDS+=(--ro-bind "$C/passwd" /etc/passwd)
    EXTRA+=(SUDO_USER=tester HOME=/root)
    inst
    rc_is 0
    in_order "$OK 安装成功：mi $V_THREE" "  tester 自己还有一份，是用这个脚本安装的，没有改动：" "    $C/home/.local/bin/litemiyu"
    printed "如果不需要它，请用 tester 运行以下命令卸载（不加 sudo）："; cmd_is "$PIPE_CMD -s -- uninstall"
    CASE_BINDS=(); rm "$C/state/uid"; EXTRA=(PATH="$SBIN")
    run_line "$CMD --yes"; rc_is 0; is_gone "$C/home/.local/bin/litemiyu"
    CASE_BINDS=(--unshare-user --uid 0 --gid 0 --bind "$C/usr-local" /usr/local --ro-bind "$C/passwd" /etc/passwd); echo 0 >"$C/state/uid"
    EXTRA+=(SUDO_USER=tester HOME=/root)
    inst; rc_is 0; lacks "自己还有一份"
  fi

  # 没有 sudo 的用 su：参数里有单引号的目录照样装得好
  if [ -n "${WRAP[0]:-}" ]; then
    way_case npm "$V_OLD" way-npm-su
    p="$C/home/it's"; mv "$C/home/.nvm/versions/node/v24" "$p"; chmod a-w "$p/bin" "$p/lib/node_modules"; MINE=$p/bin/litemiyu
    case_bin sudo; EXTRA[2]="PATH=$W/tools-su:$TOOLS$CBIN:$p/bin"; mapfile -t envs < <(sandbox_env); : >"$C/state/calls"
    python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 0; called "su root -c "
    has "$OK 已更新：$V_OLD → ${V_THREE}（npm 包 mi-agent）"
  fi

  # 版本号里有别的字符：查来的当成没有查到，自己写的说不对；都不进要运行的命令
  way_case deb "$V_OLD" way-odd-version
  latest_is "$V_THREE;touch\${IFS}x"
  inst; rc_is 1; end_is "$NO 更新没有完成：无法取得最新的版本号"; lacks touch
  inst --version "$V_THREE;x"; rc_is 1; end_is "$NO 没有安装：版本号 '$V_THREE;x' 不正确"
  # 指定的版本正好装着
  inst --version "$V_OLD"; rc_is 0; end_is "$OK 已经是这一版：LiteMiyu ${V_OLD}（deb 包 litemiyu）"

  # 这个脚本以前装的一份不在 PATH 里、配置文件里也没有写（--no-modify-path），在用的是 deb 那一份：更新在用的，接着迁移，再把另一份列出来
  way_case deb "$V_OLD" way-local-unused; old_data
  p=${EXTRA[2]}; EXTRA[2]="PATH=$SBIN"; inst --version "$V_OLD" --no-modify-path; rc_is 0; EXTRA[2]=$p
  is_gone "$C/home/.mi-agent"
  inst --yes; rc_is 0
  in_order "$OK 已更新：$V_OLD → ${V_THREE}（deb 包 mi-agent）" "  还有其他的 mi，没有改动：" \
    "    ~/.local/bin/litemiyu  ${V_OLD}（由这个脚本安装）" "      卸载：$PIPE_CMD -s -- uninstall" "$OK 迁移完成"
  runs_is "$V_THREE"
  run_line "$C/home/.local/bin/litemiyu --version"; has "litemiyu $V_OLD"
  EXTRA[2]="PATH=$SBIN"; inst; rc_is 0; has "$OK 已更新：$V_OLD → $V_THREE"; lacks "还有其他的"

  # 从管道跑时，sudo 起的命令读不到脚本剩下的部分
  way_case deb "$V_OLD" way-deb-pipe
  inst_pipe; rc_is 0; called "sudo dpkg -i"; not_called "stdin is open"

  # 更新好了，没有空间迁移：说腾出空间以后运行什么
  way_case deb "$V_OLD" way-no-space; old_data
  mkdir "$C/fake"; printf '#!/bin/sh\necho Filesystem 1024-blocks Used Available Capacity Mounted on\necho disk 100 100 0 100%% /\n' >"$C/fake/df"; chmod +x "$C/fake/df"
  EXTRA[2]="PATH=$C/fake:${EXTRA[2]#PATH=}"
  inst --yes; rc_is 1; has_text "$NO 没有迁移：磁盘空间不足"
  printed "处理以后，请运行以下命令迁移："; cmd_is "$FILE_CMD migrate --yes"
  is_file "$C/home/.config/litemiyu/config.toml"

  # 环境里碰巧有同名的变量：和迁移无关的错误不提迁移
  new_case env-auto; EXTRA=(auto=1)
  inst --version 'a;b'; [ "$RC" != 0 ] || no "应当失败"
  lacks "迁移"

  # 标准错误关着的，照样装
  new_case no-stderr
  mapfile -t envs < <(sandbox_env)
  "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh" >"$C/out" 2>&-; RC=$?
  rc_is 0; end_is "$OK 安装成功：mi $V_NEW"

  # 装回旧版以后，新位置只有会话、没有配置文件的，也说明怎样退回
  new_case way-back-no-config; inst; rc_is 0
  mkdir -p "$C/home/.mi-agent/data/sessions/a"; echo '{}' >"$C/home/.mi-agent/data/sessions/a/log.jsonl"
  inst --version "$V_OLD" --yes; rc_is 0
  printed "这个版本不使用 ~/.mi-agent。如需将数据移回原来的位置，请运行："; cmd_is "$PIPE_CMD -s -- migrate back"

  # 设了 MI_AGENT_HOME：新旧用同一个目录。换回旧版又撤回过消息，再更新时照样转换；没有要转换的不出声
  way_case npm "$V_OLD" way-home-again
  EXTRA+=(MI_AGENT_HOME="$C/home/x"); log=$C/home/x/data/sessions/a/log.jsonl
  mkdir -p "${log%/*}" "$C/home/x/config"; echo '{"k":"revert","skip":[[0,1]]}' >"$log"
  printf '[tui]\ntimeline_expand_edit = true\n' >"$C/home/x/config/config.toml"
  inst --yes; rc_is 0; has "$OK 迁移完成"
  has "    config.toml 中 1 个不再使用的配置项，在行首加上 #old# 注释掉："
  grep -qx '#old# timeline_expand_edit = true' "$C/home/x/config/config.toml" || no "不用的项没有注释掉"
  # 改名以后的包不能直接换回去，照印出来的先卸载，再由人用 npm 装旧版
  inst --version "$V_OLD" --yes; rc_is 1; end_is "$NO 没有更新：$V_OLD 是改名以前的版本，不能直接换回去"; runs_is "$V_THREE"
  inst --version "$V_OLD" --yes; printed "如果要安装它，请先卸载现在的版本："; cmd_is "npm uninstall -g --prefix ${MINE%/bin/litemiyu} mi-agent"
  run_line "$CMD && npm install -g --prefix ${MINE%/bin/litemiyu} litemiyu@$V_OLD"; rc_is 0; runs_is "$V_OLD"
  echo '{"k":"revert","skip":[[2,3]]}' >>"$log"
  inst --yes; rc_is 0; has "$OK 迁移完成"
  ! grep -q '"revert"' "$log" || no "再更新时没有转换"
  inst --yes; rc_is 0; lacks "迁移"

  # 版本被人固定住的：不更新，说明怎样取消，退出 1；已经是最新版的照常
  for way in deb rpm pacman; do
    way_case $way "$V_OLD" way-$way-held; echo litemiyu >"$C/state/held"
    inst --yes
    rc_is 1; runs_is "$V_OLD"; not_called "$TOOL"
    inst --yes
    case $way in
      deb) end_is "$NO 没有更新：litemiyu 用 apt-mark hold 固定住了"; printed "如果要更新，请先取消固定："; cmd_is "sudo apt-mark unhold litemiyu" ;;
      rpm) end_is "$NO 没有更新：litemiyu 用 dnf versionlock 固定住了"; printed "如果要更新，请先取消固定："; cmd_is "sudo dnf versionlock delete litemiyu" ;;
      *) end_is "$NO 没有更新：litemiyu 用 IgnorePkg 固定住了"; printed "如果要更新，请先取消固定："; cmd_is "sudoedit /etc/pacman.conf" ;;
    esac
    rm "$C/state/held"
    inst --yes; rc_is 0; runs_is "$V_THREE"
    echo litemiyu >"$C/state/held"
    inst --yes; rc_is 0
  done

  # 自己放的文件，卸载时说明怎样删，照着做就删掉了
  for at in opt/bin .local/bin; do
    new_case "way-by-hand-rm-${at%%/*}"
    EXTRA=(PATH="$SBIN:$C/home/$at"); run_line "put $V_THREE $C/home/$at"
    printf '# >>> mi-agent shellhook >>>\nx\n# <<< mi-agent shellhook <<<\n' >"$C/home/.bashrc"
    inst uninstall --yes
    rc_is 0
    printed "请先移除 shell 集成："; cmd_is "litemiyu shellhook uninstall"
    printed "如果它是自己下载以后放在这里的，请运行："; cmd_is "rm ~/$at/mi ~/$at/mi-config ~/$at/mi-mcp ~/$at/litemiyu"
    run_line "$CMD"; rc_is 0; is_gone "$C/home/$at/litemiyu"
  done

  # 命令是指到别的程序的链接（volta、mise）：只删链接，不列那个程序
  new_case way-shim
  mkdir -p "$C/home/.volta/bin"; printf '#!/bin/sh\necho "litemiyu %s"\n' "$V_OLD" >"$C/home/.volta/bin/volta-shim"; chmod +x "$C/home/.volta/bin/volta-shim"
  ln -s volta-shim "$C/home/.volta/bin/litemiyu"; EXTRA=(PATH="$SBIN:$C/home/.volta/bin")
  inst uninstall --yes
  printed "如果它是自己下载以后放在这里的，请运行："; cmd_is "rm ~/.volta/bin/litemiyu"

  # 新旧两处都有数据的：不合并，印出迁移的命令
  way_case npm "$V_THREE" way-both-places; old_data
  mkdir -p "$C/home/.mi-agent/config"; echo '# new' >"$C/home/.mi-agent/config/config.toml"
  inst --yes
  rc_is 0
  printed "旧版的位置还有没有迁移的数据。需要时请运行："; cmd_is "$PIPE_CMD -s -- migrate"
  is_file "$C/home/.config/litemiyu/config.toml"

  # 没有 find 的精简系统（openSUSE 的容器）：核对不了，程序照样更新，数据不动，说明要装什么
  way_case deb "$V_OLD" way-no-find; old_data
  case_bin find; EXTRA[2]="PATH=$TOOLS$CBIN:$SYS/usr/bin"
  inst --yes
  rc_is 1
  in_order "$OK 已更新：$V_OLD → ${V_THREE}（deb 包 mi-agent）" "$NO 没有迁移：需要 find"
  is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"

  # 2026.11 的会话：迁移完成以后印出转换的命令；没有转换工具的平台说明没有
  for cpu in x86_64 riscv64; do
    new_case "ancient-$cpu"
    echo $cpu >"$C/state/arch"
    EXTRA=(PATH="$SBIN:$C/home/opt/bin")
    run_line "put $V_THREE $C/home/opt/bin"; old_data
    mkdir -p "$C/home/.local/share/litemiyu/sessions/b"; echo '{}' >"$C/home/.local/share/litemiyu/sessions/b/000000000001.jsonl"
    inst migrate --yes
    rc_is 0
    if [ $cpu = riscv64 ]; then has "  1 个会话是 2026.11 或更早的格式，没有适合这台机器的转换工具。"; continue; fi
    printed "如果要在新版中打开，请运行以下命令转换："
    cmd_is "curl -fLO https://$GH/download/v2026.12.3/litemiyu-migrate-2026.12.3-linux-x86_64.tar.gz"
    has "    tar -xzf litemiyu-migrate-2026.12.3-linux-x86_64.tar.gz"
    has "    LITEMIYU_HOME=$C/home/.mi-agent ./litemiyu-migrate-2026.12.3-linux-x86_64/litemiyu-migrate"
    has "    $PIPE_CMD -s -- migrate"
  done
}

# old_local：2026.12.3 及以前的安装脚本装的样子：程序目录叫 litemiyu，PATH 那一段的记号也是旧的。
old_local() {
  local lib=$C/home/.local/lib/litemiyu n=litemiyu-$V_OLD-linux-x86_64
  mkdir -p "$lib/releases" "$C/home/.local/bin"
  tar -xzf "$F/web/$GH/download/v$V_OLD/$n.tar.gz" -C "$lib/releases"
  ln -s "releases/$n" "$lib/current"; ln -s "$lib/current/litemiyu" "$C/home/.local/bin/litemiyu"
  printf 'version=%s\nrelease=%s\nbin=%s\n' "$V_OLD" "$n" "$C/home/.local/bin/litemiyu" >"$lib/receipt"
  printf 'alias a=b\n\n# >>> added by the litemiyu installer: put %s on PATH >>>\nexport PATH="%s:$PATH"\n# <<< added by the litemiyu installer <<<\n' "~/.local/bin" "$C/home/.local/bin" >"$C/home/.bashrc"
}
# 没有 /proc 的系统上，认正在运行的程序。进程是真的，它是哪个程序由假的 ps、lsof 说。
# mac_case <名字>：装着 mi、有旧版的数据，$p 是一个正在运行的进程，$at 是装好的 mi 的真位置。
mac_case() {
  new_case "$1"; latest_is "$V_THREE"; CASE_BINDS=(--tmpfs /proc); TOOLS=$W/tools-lsof:
  inst; rc_is 0; old_data; mkdir -p "$C/x"; at=$(readlink -f "$C/home/.local/bin/mi")
  "$SLEEP" 300 & p=$!
}
# stops <迁移时印的那一行>：迁移、purge 都停下，数据都在。no_purge：只看 purge。goes：purge 做完，数据没有了。
stops() {
  inst migrate --yes; rc_is 1; end_is "$NO 没有迁移：mi 正在运行"; has "$1"; is_file "$C/home/.config/litemiyu/config.toml"
  no_purge
}
no_purge() {
  inst purge --yes; rc_is 1; end_is "$NO 没有卸载：mi 正在运行，请先退出它，再删除数据"; is_file "$C/home/.config/litemiyu/config.toml"
  printed "找不到它的窗口的，可以用下面这一条结束它们："; cmd_is "kill $p"
}
goes() { inst purge --yes; rc_is 0; lacks "正在运行"; is_gone "$C/home/.config/litemiyu"; }
theirs() { mkdir -p "$(dirname "$1")"; printf '#!/bin/sh\necho theirs\n' >"$1"; chmod +x "$1"; }
# ps_says <ucomm> <comm> [lsof 说的文件]：$p 现在是这样的。
ps_says() { echo "$p ttys001 $1 $2" >"$C/state/ps"; : >"$C/state/lsof"; [ -z "${3:-}" ] || echo "$p $3" >"$C/state/lsof"; }
ends() { : >"$C/state/ps"; kill "$p"; wait "$p" 2>/dev/null; }
renamed_no_proc() {
  local p q at far to maybe="可能不是 mi，请先确认，再结束它。"
  # 在终端里打名字启动的：印真的位置、版本
  mac_case renamed-mac-by-name
  for q in mi litemiyu; do ps_says mi $q "$at"; stops "    $p  ttys001  mi $V_THREE  $at"; lacks "$maybe"; done
  # mi-mcp：人打名字启动的算，主程序启动的（命令行写着目录、没有参数）不算，问不到文件时也不算
  echo "# mi-agent" >>"${at%/*}/mi-mcp"   # 我们的程序里都有这几个字
  ps_says mi-mcp mi-mcp "${at%/*}/mi-mcp"; stops "    $p  ttys001  $("${at%/*}/mi-mcp" --version 2>/dev/null | head -n 1)  ${at%/*}/mi-mcp"
  ps_says mi-mcp "${at%/*}/mi-mcp" "${at%/*}/mi-mcp"; goes
  old_data; ps_says mi-mcp "$C/x/gone/mi-mcp"; goes; ends

  # 启动时写的字和文件名不一样：别的名字的链接、exec -a、登录 shell 的写法、读不到参数的、硬盘不分大小写时打的 MI
  mac_case renamed-mac-argv; cp "$at" "$C/x/MI"; ln -s "$at" "$C/x/yj"
  for q in ./yj "$C/x/yj" foo -mi "(mi)"; do ps_says mi "$q" "$at"; stops "    $p  ttys001  mi $V_THREE  $at"; done
  ps_says MI ./MI "$C/x/MI"; stops "    $p  ttys001  mi $V_THREE  $C/x/MI"
  # 问不到文件的，也不照这些字去猜
  for q in ./yj foo -mi; do ps_says mi "$q"; theirs "$C/home/.local/bin/${q##*/}"; stops "    $p  ttys001  ?  $q"; done
  # 已经退出、还没有人收的不算
  ps_says mi "<defunct>"; goes; ends

  # 照相对路径启动的；目录名里有汉字、空格、表情（dash 弄坏汉字，用英文的）
  mac_case renamed-mac-relative
  far="$C/home/程 序😀"; [ "$SHN" != dash ] || far="$C/home/pro gram"
  mkdir -p "$far"; cp "$at" "$far/mi"; ps_says mi ./mi "$far/mi"
  stops "    $p  ttys001  mi $V_THREE  $far/mi"; ends; goes

  # 别人的同名程序：和我们的一起在运行，只说我们的；只剩它，照样做完
  mac_case renamed-mac-other; theirs "$C/x/mi"; "$SLEEP" 300 & q=$!
  printf '%s ttys001 mi mi\n%s ttys002 mi mi\n%s ttys003 mi ./mi\n' "$q" "$p" "$q" >"$C/state/ps"; printf '%s\n' "$q $C/x/mi" "$p $at" >"$C/state/lsof"
  stops "    $p  ttys002  mi $V_THREE  $at"; lacks "$C/x/mi"
  printf '%s ttys001 mi mi\n%s ttys003 mi ./mi\n' "$q" "$q" >"$C/state/ps"; goes; kill "$p" "$q"; wait "$p" "$q" 2>/dev/null

  # 问不到是哪个文件：没有 lsof、它什么都不说、文件已经删掉。不能确定的当作正在运行，位置照 ps 说的印，请人先确认
  for far in no-lsof silent deleted; do
    mac_case renamed-mac-$far; q=""
    case $far in
      no-lsof) TOOLS=""; [ ! -e /usr/sbin/lsof ] || CASE_BINDS+=(--ro-bind /dev/null "$(readlink -f /usr/sbin/lsof)") ;;
      deleted) q=- ;;
    esac
    ps_says mi ./mi "$q"; stops "    $p  ttys001  ?  ./mi"; has "  进程 $p $maybe"
    # PATH 里是别人的，~/.local/bin 里是我们的
    theirs "$C/x/mi"; EXTRA=(PATH="$TOOLS$SBIN:$C/x")
    ps_says mi mi "$q"; stops "    $p  ttys001  ?  mi"
    # 卸载了程序，它还在运行，两个地方都成了别人的：lsof 还说原来的位置的、写着目录的、打 litemiyu 的，都不猜
    EXTRA=(); inst uninstall --yes; rc_is 0; theirs "$C/home/.local/bin/mi"; theirs "$C/home/.local/bin/litemiyu"; EXTRA=(PATH="$TOOLS$SBIN:$C/x")
    [ $far = no-lsof ] || { ps_says mi mi "$at"; no_purge; }
    for to in ./mi litemiyu; do ps_says mi $to "$q"; no_purge; has "  进程 $p $maybe"; done
    LOCALE=(LANG=C.UTF-8); inst purge --yes; rc_is 1; has "  Process $p may not be mi. Check it before ending it."; LOCALE=(LANG=zh_CN.UTF-8)
    # 光是一个名字，找得到的都是别人的：放过
    ps_says mi mi "$q"; goes; old_data
    # 它已经退出了：放过
    EXTRA=(); ps_says mi ./mi "$q"; kill "$p"; wait "$p" 2>/dev/null; goes
  done
}
# renamed：改名以前装的换成 mi：各种装法、名字被别人占着、从占名字的包换、断在中途。
renamed() {
  local way B=.local/bin lib p kind end new="mi $V_THREE" old="litemiyu $V_OLD"
  new_case renamed-local; latest_is "$V_THREE"; old_local; old_data; lib=$C/home/.local/lib/mi-agent
  EXTRA=(PATH="$SBIN:$C/home/$B")
  inst --yes; rc_is 0
  in_order "  版本    $V_OLD → $V_THREE" "  $OK 建立命令 $H_BIN" "$OK 已更新：$V_OLD → $V_THREE" "  LiteMiyu 已改名为 mi，命令 litemiyu 仍然可以使用。" "  开始使用    mi" "$OK 迁移完成"
  now_is "$new" "$new"; for p in litemiyu mi mi-config mi-mcp; do link_is "$C/home/$B/$p" "$lib/current/$p"; done
  is_gone "$C/home/.local/lib/litemiyu"
  # 旧的那一段还在、还有用，不加第二段
  EXTRA=(PATH="$SBIN"); inst; rc_is 0; end_is "$OK 已经是最新版：$new"
  same "$(grep -c 'export PATH' "$C/home/.bashrc")" 1 ".bashrc 里加 PATH 的段数"
  inst uninstall --yes; rc_is 0; is_gone "$lib"; for p in litemiyu mi mi-config mi-mcp; do is_gone "$C/home/$B/$p"; done
  has "  安装时在 ~/.bashrc 里加的 PATH 设置没有删除，"; check_listed_lines "$C/home/.bashrc" "自行删除下面这几行"
  same "$(cat "$C/home/.bashrc")" "alias a=b" "照着删完以后的 .bashrc"
  LOCALE=(LANG=C.UTF-8); old_local; inst uninstall --yes; rc_is 0; is_gone "$C/home/.local/lib/litemiyu"; is_gone "$C/home/$B/litemiyu"
  has "  The PATH lines added to ~/.bashrc at installation"; check_listed_lines "$C/home/.bashrc" "Delete them if not needed"
  same "$(cat "$C/home/.bashrc")" "alias a=b" "照着删完以后的 .bashrc"
  # 结尾那一行没有了的，只列开头，不把人写的列进去
  LOCALE=(LANG=C); EXTRA=(PATH="$SBIN"); old_local; printf '# >>> added by the litemiyu installer: put ~/.local/bin on PATH >>>\nexport EDITOR=vi\n# >>> mi-agent shellhook >>>\nalias c=d\n' >"$C/home/.bashrc"
  inst uninstall --yes; rc_is 0; has "    1:# >>> added by the litemiyu installer: put ~/.local/bin on PATH >>>"; lacks "EDITOR"; lacks "alias c=d"
  # 没有加过的不提
  new_case renamed-no-path; EXTRA=(PATH="$SBIN:$C/home/$B"); inst; inst uninstall --yes; rc_is 0; lacks "PATH 设置"

  # 旧的变量名照样认
  new_case renamed-vars; EXTRA=(LITEMIYU_BIN_DIR="$C/home/b" LITEMIYU_LIB_DIR="$C/home/l"); inst; rc_is 0
  link_is "$C/home/b/mi" "$C/home/l/current/mi"; is_gone "$C/home/.local"; inst uninstall --yes; rc_is 0; is_gone "$C/home/l"; is_gone "$C/home/b/mi"

  # 别的程序叫 mi 的在运行，不拦；我们的拦住
  new_case renamed-running; latest_is "$V_THREE"; old_local; old_data; EXTRA=(PATH="$SBIN:$C/home/$B"); mkdir "$C/x"; cp "$SLEEP" "$C/x/mi"; BARE=1
  (HOME=$C/home exec "$C/x/mi" 300) & p=$!; sleep 0.3
  inst --yes; rc_is 0; has "$OK 迁移完成"; kill "$p"; wait "$p" 2>/dev/null
  cp "$SLEEP" "$C/x/mi"; echo mi-agent >>"$C/x/mi"; (HOME=$C/home exec "$C/x/mi" 300) & p=$!; sleep 0.3
  inst purge --yes; rc_is 1; end_is "$NO 没有卸载：mi 正在运行，请先退出它，再删除数据"; kill "$p"; wait "$p" 2>/dev/null

  # 没有 /proc 的（macOS）：ps 只印启动时写的那个字。没有 bwrap 就遮不住 /proc，不跑。
  if [ "${WRAP[0]:-}" = bwrap ]; then renamed_no_proc; else echo "  跳过  ${SHN}：renamed-mac-*（没有 bwrap，遮不住 /proc）"; fi

  # 换名字断在刚建好、刚删空目录的时候，接着就卸载：空的目录也收掉，里面有别的东西的不动
  new_case renamed-empty-dirs; latest_is "$V_THREE"; inst; mkdir -p "$C/home/.local/lib/litemiyu/releases"
  inst uninstall --yes; rc_is 0; end_is "$OK 已卸载 mi"; is_gone "$C/home/.local/lib/litemiyu"; is_gone "$C/home/.local/lib/mi-agent"
  old_local; old_data; mkdir -p "$C/home/.local/lib/mi-agent/releases"
  inst purge --yes; rc_is 0; is_gone "$C/home/.local/lib/litemiyu"; is_gone "$C/home/.local/lib/mi-agent"
  old_local; mkdir -p "$C/home/.local/lib/mi-agent/releases"; echo 别的 >"$C/home/.local/lib/mi-agent/mine"
  inst uninstall --yes; rc_is 0; is_gone "$C/home/.local/lib/litemiyu"; is_file "$C/home/.local/lib/mi-agent/mine"

  # 改名以前的脚本断在中途留下的记号：照它接着做，做完去掉
  way_case npm "$V_OLD" renamed-old-mark; old_data; : >"$C/state/breaks"; inst --yes; rc_is 1; rm "$C/state/breaks"
  mv "$C/home/.mi-agent.updating" "$C/home/.litemiyu.updating"
  inst --yes; rc_is 0; has "$OK 迁移完成"; now_is "$new" "$new"; is_gone "$C/home/.litemiyu.updating"; is_gone "$C/home/.mi-agent.updating"; is_gone "$C/home/$B"

  # ~/.local/bin/mi 是别人的：照样更新，不动它，说请用 litemiyu；移走以后再运行就补上
  new_case renamed-taken; latest_is "$V_THREE"; old_local; EXTRA=(PATH="$SBIN:$C/home/$B"); lib=$C/home/.local/lib/mi-agent
  printf '#!/bin/sh\necho theirs\n' >"$C/home/$B/mi"; chmod +x "$C/home/$B/mi"
  inst; rc_is 0; end_is "$OK 已更新：$V_OLD → $V_THREE"; has "  $OK 建立命令 ~/.local/bin/litemiyu"; has "  开始使用    litemiyu"
  has "  没有建立命令 mi：~/.local/bin/mi 是别的程序的。"; printed "请继续使用 litemiyu，或者移走那个文件，再运行一次："; cmd_is "$PIPE_CMD"
  now_is theirs "$new"
  inst; rc_is 0; now_is theirs "$new"
  mv "$C/home/$B/mi" "$C/home/$B/mi.bak"; run_line "$PIPE_CMD"; rc_is 0; has "  已补上缺少的命令，可以使用 mi。"; now_is "$new" "$new"
  # 换成了别人的以后卸载：不删它，也不列它
  rm "$C/home/$B/mi"; mv "$C/home/$B/mi.bak" "$C/home/$B/mi"; inst uninstall --yes; rc_is 0; ! grep -qxF "    $H_BIN" "$C/out" || no "别人的 mi 列进了要删除的"; is_file "$C/home/$B/mi"; is_gone "$C/home/$B/litemiyu"

  # 别人的 mi 在 PATH 的前面：照样装，结尾说明
  new_case renamed-behind; latest_is "$V_THREE"; old_local; mkdir "$C/home/first"; printf '#!/bin/sh\necho theirs\n' >"$C/home/first/mi"; chmod +x "$C/home/first/mi"
  EXTRA=(PATH="$C/home/first:$SBIN:$C/home/$B"); inst; rc_is 0; end_is "$OK 已更新：$V_OLD → $V_THREE"
  in_order "  在这个终端中运行 mi，启动的是 ~/first/mi。" "  请使用命令 litemiyu 启动这一份。"; now_is theirs "$new"

  # 包管理器装的：mi 是别人的，不更新，两边都不动；照印出来的让开以后再运行就好
  for way in npm pnpm yarn bun deb rpm pacman; do
    way_case "$way" "$V_OLD" "renamed-taken-$way"; p=${MINE%/litemiyu}; printf '#!/bin/sh\necho theirs\n' >"$p/mi"; chmod +x "$p/mi"
    inst; rc_is 1; end_is "$NO 没有更新：$(sed "s|^$C/home|~|" <<<"$p")/mi 已经存在，是别的程序"; not_called "$TOOL"; now_is theirs "$old"
    inst; printed "请先把它改名移走，例如改成 mi.bak："; run_line "$CMD"; rc_is 0; is_file "$p/mi.bak"
    inst; rc_is 0; end_is "$OK 已更新：$V_OLD → ${V_THREE}（${NEW_SHOWN}）"; now_is "$new" "$new"
  done
  # 是另一个包的：说是哪个包、怎样卸载
  for way in deb rpm pacman; do
    way_case "$way" "$V_OLD" "renamed-taken-by-$way"; run_line "pkgdb add other 1-1"
    inst; rc_is 1; end_is "$NO 没有更新：~/sys/usr/bin/mi 属于另一个包 other"; not_called "$TOOL"; now_is "mi 0.4 (other)" "$old"
    inst; printed "如果不需要它，请先卸载："; case $way in deb) cmd_is "sudo apt remove other" ;; rpm) cmd_is "sudo dnf remove other" ;; *) cmd_is "sudo pacman -R other" ;; esac
  done
  new_case renamed-taken-brew brew; brew_old; printf '#!/bin/sh\necho theirs\n' >"$C/state/brew/bin/mi"; chmod +x "$C/state/brew/bin/mi"
  inst; rc_is 1; end_is "$NO 没有更新：$C/state/brew/bin/mi 已经存在，是别的程序"; not_called "brew upgrade"; now_is theirs "$old"

  # 占名字的那一版：npm 上的只有 mi，没有 litemiyu；AUR 上的 mi-agent 和旧包装在一起
  for way in npm pnpm yarn bun; do
    way_case "$way" "$V_OLD" "renamed-holder-$way"; echo mi-agent@0.0.1 >>"$C/state/registry"
    case $way in npm) p="--prefix ${MINE%/bin/litemiyu} "; run_line "npm uninstall -g ${p}litemiyu; npm install -g ${p}mi-agent@0.0.1" ;;
      yarn) run_line "yarn global remove litemiyu; yarn global add mi-agent@0.0.1" ;; *) run_line "$way remove -g litemiyu; $way add -g mi-agent@0.0.1" ;; esac
    rc_is 0; now_is mi-agent@0.0.1 none
    inst; rc_is 0; has "  $OK 试运行：$new"; now_is "$new" "$new"; is_gone "$C/home/.local/bin"
    inst; rc_is 0; end_is "$OK 已经是最新版：mi ${V_THREE}（$way 包 mi-agent）"
  done
  way_case pacman "$V_OLD" renamed-holder-pacman; run_line "pkgdb add mi-agent 2026.12.3-1"; now_is "$old" "$old"
  inst; rc_is 0; end_is "$OK 已更新：$V_OLD → ${V_THREE}（pacman 包 mi-agent-bin）"; now_is "$new" "$new"

  # 包管理器断在换的中途，再运行一次就好
  for kind in int kill half half-files; do
    way_case pacman "$V_OLD" "renamed-torn-pacman-$kind"; old_data; echo $kind >"$C/state/breaks"; inst --yes; rc_is 1; rm "$C/state/breaks"
    is_file "$C/home/.mi-agent.updating"
    # 新程序已经能运行的，照样迁移，它才看得到以前的数据
    if [ $kind = half-files ]; then has "$OK 迁移完成"; else is_file "$C/home/.config/litemiyu/config.toml"; now_is none none; fi
    if [ -f "$C/home/sys/db.lck" ]; then
      inst --yes; rc_is 1; printed "请删除它的锁："; run_line "$CMD"; rc_is 0; [ ! -e "$C/home/sys/db.lck" ] || no "照印的命令没有删掉锁"
    fi
    inst --yes; rc_is 0; [ $kind = half-files ] || has "$OK 迁移完成"; now_is "$new" "$new"; is_gone "$C/home/.mi-agent.updating"
  done
  for way in deb rpm; do
    way_case $way "$V_OLD" renamed-torn-$way; echo kill >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; is_file "$C/home/.mi-agent.updating"
    if [ $way = deb ]; then now_is "$new" "$new"; else now_is none none; fi
    inst; rc_is 0; now_is "$new" "$new"; is_gone "$C/home/.mi-agent.updating"
  done
  # 用户的 umask 是 077：root 写的退出码、npm 用 sudo 装的程序，用户自己都要读得了
  way_case pacman "$V_OLD" renamed-umask-pacman; : >"$C/state/sudo-private"
  run_line "umask 077; $FILE_CMD"; rc_is 0; end_is "$OK 已更新：$V_OLD → ${V_THREE}（pacman 包 mi-agent-bin）"; now_is "$new" "$new"
  way_case npm "$V_OLD" renamed-umask-npm; p=${MINE%/bin/litemiyu}
  if [ -n "${WRAP[0]:-}" ]; then
    chmod a-w "$p/bin" "$p/lib/node_modules"; run_line "umask 077; $FILE_CMD"; chmod u+w "$p/bin" "$p/lib/node_modules"; called "sudo env PATH="
    [ -z "$(find "$p/lib/node_modules/mi-agent" ! -perm -004)" ] || no "用 sudo 装的程序别的用户读不了"
  fi

  # PATH 里的 litemiyu 是人自己放的链接：看的是真正装着的那个目录，不是链接所在的目录
  for who in other mine; do
    way_case pacman "$V_OLD" "renamed-linked-$who"; mkdir "$C/home/bin"; ln -s "$MINE" "$C/home/bin/litemiyu"; EXTRA[2]="PATH=$TOOLS$SBIN:$C/home/bin:${MINE%/litemiyu}"
    if [ $who = other ]; then
      run_line "pkgdb add python-model-index 0.4-1"; inst; rc_is 1; end_is "$NO 没有更新：~/sys/usr/bin/mi 属于另一个包 python-model-index"; not_called "pacman -U"
      printed "如果不需要它，请先卸载："; cmd_is "sudo pacman -R python-model-index"; grep -q "^python-model-index " "$C/home/sys/db" || no "别人的包卸掉了"
    else
      printf '#!/bin/sh\necho theirs\n' >"$C/home/bin/mi"; chmod +x "$C/home/bin/mi"; inst; rc_is 0; end_is "$OK 已更新：$V_OLD → ${V_THREE}（pacman 包 mi-agent-bin）"; now_is theirs "$new"
    fi
  done

  # 断过一次、留着记号的：另一个 Node.js 里的不照它，隔了一段时间才再运行的照样看 mi 是谁的
  way_case npm "$V_OLD" renamed-mark-other-node; p=$C/home/.nvm/versions/node/v26; mkdir -p "$p/bin" "$p/lib/node_modules"; echo "@avcodes/mi@1.0" >>"$C/state/registry"
  run_line "npm install -g --prefix $p litemiyu@$V_OLD; npm install -g --prefix $p @avcodes/mi@1.0"
  : >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; is_file "$C/home/.mi-agent.updating"
  EXTRA[2]="PATH=$TOOLS$SBIN:$p/bin"; inst; rc_is 1; end_is "$NO 没有更新：~/.nvm/versions/node/v26/bin/mi 已经存在，是别的程序"; not_called "npm install"
  now_is "@avcodes/mi@1.0" "$old"
  way_case npm "$V_OLD" renamed-mark-taken-npm; p=${MINE%/bin/litemiyu}; echo "@avcodes/mi@1.0" >>"$C/state/registry"
  : >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"
  run_line "npm uninstall -g --prefix $p litemiyu; npm uninstall -g --prefix $p mi-agent; npm install -g --prefix $p @avcodes/mi@1.0"
  inst; rc_is 1; not_called "npm install"; has_text "/bin/mi 已经存在，是别的程序"; now_is "@avcodes/mi@1.0" none
  way_case pacman "$V_OLD" renamed-mark-taken-pacman; echo int >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; run_line "pkgdb add python-model-index 0.4-1"
  inst; rc_is 1; not_called "pacman -U"; has_text "/usr/bin/mi 属于另一个包 python-model-index"; grep -q "^python-model-index " "$C/home/sys/db" || no "别人的包卸掉了"

  # yarn 断了电，命令只剩外面的一层链接：不当成别人的，再运行就补好
  way_case yarn "$V_OLD" renamed-torn-yarn-link; p=${MINE%/litemiyu}; : >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; rm -f "$p"/*; ln -s ../../gone/node_modules/.bin/mi "$p/mi"
  inst; rc_is 0; now_is "$new" "$new"; is_gone "$C/home/.mi-agent.updating"

  # 旧脚本留下的记号，新脚本接着做时又断一次：记号还在，再运行照样接得上
  way_case pacman "$V_OLD" renamed-old-mark-torn; echo int >"$C/state/breaks"; inst; mv "$C/home/.mi-agent.updating" "$C/home/.litemiyu.updating"
  inst; rc_is 1; is_file "$C/home/.mi-agent.updating"; is_gone "$C/home/.litemiyu.updating"; rm "$C/state/breaks"
  inst; rc_is 0; now_is "$new" "$new"; is_gone "$C/home/.mi-agent.updating"; is_gone "$C/home/.local/lib/mi-agent"

  # 断在半份记录，pacman 说不出命令是哪个包的；再运行时 PATH 里先找到的是同一个目录的另一个名字（/usr/sbin）：照样接得上
  way_case pacman "$V_OLD" renamed-half-other-path; echo half-files >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks" "$C/home/sys/db.lck"
  ln -s bin "$SYS/usr/sbin"; EXTRA[2]="PATH=$TOOLS$SBIN:$SYS/usr/sbin:$SYS/usr/bin"
  inst; rc_is 0; called "pacman -Rdd"; lacks "无法确定"; now_is "$new" "$new"; is_gone "$C/home/.mi-agent.updating"

  # sudo 只许运行 pacman、以前没有装过的：什么也没有动，不留断点；照印的命令装好以后，再运行一次就好，不再重装
  new_case renamed-only-pacman-new arch; latest_is "$V_THREE"; : >"$C/state/sudo-only"
  inst --yes; rc_is 1; is_gone "$C/home/.mi-agent.updating"; printed "请自行安装已经下载的包："; keep=$CMD
  run_line "META=1 $keep --noconfirm"; rc_is 0; inst --yes; rc_is 0; not_called "pacman -U"; is_gone "$C/home/.mi-agent.updating"

  # sudo 只许运行 pacman 的：旧的还在，说明原因；照印的命令装好以后，再运行就接着迁移
  way_case pacman "$V_OLD" renamed-only-pacman; old_data; : >"$C/state/sudo-only"
  inst --yes; rc_is 1; end_is "$NO 更新没有完成：pacman 包没有装好"; now_is none "$old"
  inst --yes; has "  这台电脑的 sudo 只允许运行 pacman，不允许运行安装脚本使用的 setsid。"; printed "请自行安装已经下载的包："
  case "$CMD" in "sudo pacman -U $C/tmp/mi-agent-pkg."*"/mi-agent-bin-$V_THREE-1-x86_64.pkg.tar.zst") ;; *) no "印出来的命令是「$CMD」" ;; esac
  keep=$CMD; LOCALE=(LANG=C); inst --yes; printed "Install the downloaded package yourself:"; LOCALE=(LANG=zh_CN.UTF-8); inst --yes; printed "然后再运行一次："; cmd_is "$FILE_CMD --yes"; run_line "META=1 $keep --noconfirm --ask 4"; rc_is 0; now_is "$new" "$new"
  inst --yes; rc_is 0; has "$OK 迁移完成"; is_gone "$C/home/.mi-agent.updating"

  new_case renamed-torn-brew-stale brew; brew_old; echo stale >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"
  inst; rc_is 0; end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"; now_is "mi $V_NEW" "mi $V_NEW"
  new_case renamed-torn-brew brew; brew_old; echo kill >"$C/state/breaks"; inst; rc_is 1; rm "$C/state/breaks"; now_is none none
  inst; rc_is 0; has "  $OK 建立命令"; now_is "mi $V_NEW" "mi $V_NEW"
}

run_suite() {
  # 开跑以前：沙箱里找到的 sudo、makepkg、pacman、brew、curl 等必须是假的（或者没有）。
  C=$W/$SHN/check; mkdir -p "$C/state"; TOOLS="$W/tools-arch:$W/tools-brew:"; LOCALE=(LANG=C); EXTRA=()
  mapfile -t envs < <(sandbox_env)
  found=$("$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" -c \
    'for c in sudo su makepkg pacman fakeroot brew curl wget uname id ps sysctl doas; do command -v "$c" || true; done')
  while read -r p; do
    case "$p" in "$W"/*) ;; *) echo "  停：沙箱里的 $p 不是假的，不跑 $SHN 这一套" >&2; FAILS=$((FAILS + 1)); return ;; esac
  done <<<"$found"
  [ "$(grep -c . <<<"$found")" = 10 ] || { echo "  停：沙箱里少了假工具：$found" >&2; FAILS=$((FAILS + 1)); return; }

  FILE_CMD="sh $D/install.sh"
  PIPE_CMD="curl -fsSL https://shorin.xyz/misetup | sh"

  # ---- 装到 ~/.local ----
  new_case local-ok
  inst
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  in_order "mi 安装程序" "  方式    下载发行包，安装到 ~/.local" "  版本    $V_NEW" \
    "  $OK 核对校验和" "  $OK 安装到 ~/.local/lib/mi-agent" "  $OK 建立命令 $H_BIN" \
    "  $OK 把 ~/.local/bin 加进 PATH（~/.bashrc）" "  $OK 试运行：mi $V_NEW" "$OK 安装成功：mi $V_NEW" \
    "  开始使用    mi" "              （PATH 在新打开的终端里才生效，请先打开一个新的终端）" \
    "  更新        $PIPE_CMD" "  卸载        $PIPE_CMD -s -- uninstall"
  grep -Eq "^  $OK 下载 mi-agent-$V_NEW-linux-x86_64\.tar\.gz（[0-9.]+ (B|kB|MB)）$" "$C/out" || no "没有下载那一步（带大小）"
  no_ctrl
  link_is "$C/home/.local/bin/litemiyu" "$C/home/.local/lib/mi-agent/current/litemiyu"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-linux-x86_64"
  same "$(cat "$C/home/.local/lib/mi-agent/receipt" 2>&1)" \
    "$(printf 'version=%s\nrelease=mi-agent-%s-linux-x86_64\nbin=%s' "$V_NEW" "$V_NEW" "$C/home/.local/bin/litemiyu")" "收据"
  same "$(grep -c 'added by the mi-agent installer: put' "$C/home/.bashrc" 2>&1)" 1 ".bashrc 里加 PATH 的段数"
  grep -Fxq "export PATH=\"$C/home/.local/bin:\$PATH\"" "$C/home/.bashrc" || no ".bashrc 里没有 export PATH 那一行"
  called "releases/latest"; called "SHA256SUMS"
  same "$(logs_left)" 0 "成功以后留下的记录文件"
  lacks "litemiyu-install."

  # 结尾的「更新」「卸载」是留给以后用的：从文件跑的也印短链的那一种（那个文件以后可能不在了）。原样拿去跑（假 curl 给的是
  # 这一份脚本）：更新的说已经是最新版；卸载的在没有终端时要 --yes，印出来的带 --yes 的（这时是从管道跑的）真的卸掉。
  label_cmd "更新"; cmd_is "$PIPE_CMD"; up=$CMD
  label_cmd "卸载"; cmd_is "$PIPE_CMD -s -- uninstall"; un=$CMD
  lacks "  更新        sh "; lacks "  卸载        sh "
  run_line "$up"
  rc_is 0
  end_is "$OK 已经是最新版：mi $V_NEW"
  not_called ".tar.gz"
  same "$(grep -c 'added by the mi-agent installer: put' "$C/home/.bashrc")" 1 "再跑一次以后 .bashrc 里加 PATH 的段数"
  same "$(logs_left)" 0 "已经是最新版以后留下的记录文件"
  if [ ${#WRAP[@]} -gt 0 ]; then
    run_line "$un"
    rc_is 1
    end_is "$NO 没有卸载：没有可以用来确认的终端"
    printed "请加上 --yes 运行"; cmd_is "$PIPE_CMD -s -- uninstall --yes"
    called "curl -fsSL https://shorin.xyz/misetup"
    is_file "$C/home/.local/lib/mi-agent/receipt"
    run_line "$CMD"
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$C/home/.local/lib/mi-agent"; is_gone "$C/home/.local/bin/litemiyu"
  fi

  # ---- 从管道跑（curl … | sh）：印出来的是 curl … | sh -s -- … 那一种，原样跑（假 curl 给的是脚本本身）也做成了 ----
  new_case pipe
  inst_pipe
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  label_cmd "更新"; cmd_is "$PIPE_CMD"; up=$CMD
  label_cmd "卸载"; cmd_is "$PIPE_CMD -s -- uninstall"; un=$CMD
  lacks "install.sh"
  run_line "$up"
  rc_is 0
  end_is "$OK 已经是最新版：mi $V_NEW"
  called "curl -fsSL https://shorin.xyz/misetup"
  if [ ${#WRAP[@]} -gt 0 ]; then
    run_line "$un"
    rc_is 1
    printed "请加上 --yes 运行"; cmd_is "$PIPE_CMD -s -- uninstall --yes"
    run_line "$CMD"
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$C/home/.local/lib/mi-agent"
  fi
  # 用法错时的例子也是管道的那一种；第一条（安装）原样跑能装上
  inst_pipe --bogus
  rc_is 2
  has "错误：不认识的参数 --bogus"
  printed "安装；已经安装过时，更新到最新版："; cmd_is "$PIPE_CMD"
  run_line "$CMD"
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  # ---- 没有 curl、只有 wget 的机器从管道跑：印出来的是 wget -qO- … | sh ----
  new_case pipe-wget
  case_bin curl; TOOLS=$W/tools-wget:
  inst_pipe
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  label_cmd "卸载"; cmd_is "wget -qO- https://shorin.xyz/misetup | sh -s -- uninstall"
  if [ ${#WRAP[@]} -gt 0 ]; then
    run_line "$CMD"
    rc_is 1
    printed "请加上 --yes 运行"; cmd_is "wget -qO- https://shorin.xyz/misetup | sh -s -- uninstall --yes"
    run_line "$CMD"
    rc_is 0
    end_is "$OK 已卸载 mi"
    called "wget -qO- https://shorin.xyz/misetup"
    is_gone "$C/home/.local/lib/mi-agent"
  fi

  # ---- --no-modify-path：印出把 ~/.local/bin 加进 PATH 的那一条，照 shell 选文件；原样跑以后新的 shell 找得到 litemiyu ----
  for shell_case in bash zsh sh fish; do
    new_case "no-modify-path-$shell_case"
    case "$shell_case" in
      bash) EXTRA=(SHELL=/bin/bash); rcf=.bashrc ;;
      zsh) EXTRA=(SHELL=/usr/bin/zsh); rcf=.zshrc ;;
      sh) EXTRA=(SHELL=/bin/sh); rcf=.profile ;;
      fish) EXTRA=(SHELL=/usr/bin/fish); rcf="" ;;
    esac
    inst --no-modify-path
    rc_is 0
    end_is "$OK 安装成功：mi $V_NEW"
    has "  开始使用    $H_BIN"
    label_cmd "更新"; cmd_is "$PIPE_CMD -s -- --no-modify-path"
    lacks "加进 PATH"
    is_gone "$C/home/.bashrc"; is_gone "$C/home/.config/fish"
    if [ "$shell_case" = fish ]; then
      printed "它把 PATH 的设置写进 fish 的配置，加完以后重新打开终端："
      cmd_is "mkdir -p ~/.config/fish/conf.d && echo 'fish_add_path -g \"\$HOME/.local/bin\"' >> ~/.config/fish/conf.d/local-bin-path.fish"
      run_line "$CMD"
      rc_is 0
      if command -v fish >/dev/null 2>&1; then
        # 照印出来的命令加好以后，新开的 fish 里找得到 litemiyu（这台机器的系统配置也照常读）
        mapfile -t envs < <(sandbox_env)
        found=$("${WRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "$(command -v fish)" -c 'command -v litemiyu' 2>&1)
        same "$found" "$C/home/.local/bin/litemiyu" "新开的 fish 里找到的 litemiyu"
      else
        echo "  （没有 fish，没有核对新开的 fish 里找不找得到）"
      fi
    else
      if [ "$shell_case" = sh ]; then hint="加完以后重新登录："; else hint="加完以后重新打开终端："; fi
      has "  它在 ~/$rcf 的末尾加一行 PATH 的设置，$hint"
      printed "$hint"; cmd_is "echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/$rcf"
      run_line "$CMD"
      rc_is 0
      same "$(cat "$C/home/$rcf")" 'export PATH="$HOME/.local/bin:$PATH"' "照印出来的命令加进 ~/$rcf 的内容"
      # 新开的 shell 读这个文件以后找得到 litemiyu（只用沙箱的 HOME 和 PATH）
      found=$("$ENV_BIN" -i HOME="$C/home" PATH="${CBIN:-$SBIN}" "${SHCMD[@]}" -c ". ~/$rcf; command -v litemiyu" 2>&1)
      same "$found" "$C/home/.local/bin/litemiyu" "读过 ~/$rcf 的 shell 找到的 litemiyu"
    fi
  done

  # ---- 写错了参数：用法后面是几条常用的完整命令，原样跑都做成了 ----
  new_case usage
  inst --bogus
  rc_is 2
  has "错误：不认识的参数 --bogus"
  has_text "用法：install.sh"
  printed "安装；已经安装过时，更新到最新版："; cmd_is "$FILE_CMD"; c_install=$CMD
  printed "安装指定的版本（把 2026.12.3 换成你要的版本号）："; cmd_is "$FILE_CMD --version 2026.12.3"; c_version=$CMD
  printed "卸载，保留配置和数据："; cmd_is "$FILE_CMD uninstall"
  printed "卸载，并删除配置和数据："; cmd_is "$FILE_CMD purge"
  has "                      https://github.com/miyu-agent/mi/releases"
  run_line "$c_version"
  rc_is 0
  end_is "$OK 安装成功：LiteMiyu 2026.12.3"
  not_called "releases/latest"
  run_line "$c_install"
  rc_is 0
  end_is "$OK 已更新：2026.12.3 → $V_NEW"
  inst --help
  rc_is 0
  printed "卸载，保留配置和数据："; cmd_is "$FILE_CMD uninstall"

  # ---- --version 后面没有跟版本号：印出带例子的完整命令和发行版页面；原样跑能装上 ----
  new_case version-missing
  inst --version
  rc_is 1
  printed "错误：--version 后面要跟版本号，例如："; cmd_is "$FILE_CMD --version 2026.12.3"
  has "  请把 2026.12.3 换成你要的版本号。版本号在发行版页面上："
  has "    https://github.com/miyu-agent/mi/releases"
  run_line "$CMD"
  rc_is 0
  end_is "$OK 安装成功：LiteMiyu 2026.12.3"

  # ---- 指定的版本下载不了：指到发行版页面，再运行的命令带着这个版本号 ----
  new_case version-not-found
  inst --version 2099.1.1
  rc_is 1
  end_is "$NO 安装没有完成：无法下载 mi-agent-2099.1.1-linux-x86_64.tar.gz"
  printed "请确认发行版页面上有 2099.1.1 这一版："; cmd_is "https://github.com/miyu-agent/mi/releases"
  printed "如果版本号正确，请确认这台机器能打开 https://github.com，然后再运行一次："; cmd_is "$FILE_CMD --version 2099.1.1"
  in_order "  没有改动你的系统。" "  请确认发行版页面上有 2099.1.1 这一版："

  # ---- ~/.local/bin/litemiyu 是别的文件：印出改名的 mv 和再运行的命令，原样跑以后装上了 ----
  for p in litemiyu mi; do
    new_case bin-exists-$p
    mkdir -p "$C/home/.local/bin"; echo 'not ours' >"$C/home/.local/bin/$p"; echo old >"$C/home/.local/bin/$p.bak"
    inst --no-modify-path
    rc_is 1
    end_is "$NO 没有安装：~/.local/bin/$p 已经存在，而且不是这个脚本安装的"
    printed "请先把它改名移走，例如改成 $p.bak2："; cmd_is "mv ~/.local/bin/$p ~/.local/bin/$p.bak2"
    mv_cmd=$CMD
    printed "再运行一次："; cmd_is "$FILE_CMD --no-modify-path"; again_cmd=$CMD
    run_line "$mv_cmd"
    rc_is 0
    same "$(cat "$C/home/.local/bin/$p.bak2" 2>&1)" "not ours" "改名以后的文件"
    same "$(cat "$C/home/.local/bin/$p.bak" 2>&1)" "old" "原来的 .bak 没有被盖掉"
    run_line "$again_cmd"
    rc_is 0
    end_is "$OK 安装成功：mi $V_NEW"
    for p in litemiyu mi; do link_is "$C/home/.local/bin/$p" "$C/home/.local/lib/mi-agent/current/$p"; done
  done

  # ---- 命令的位置上是符号链接：别人的挡住、不动；这个脚本以前建立的，装在哪里、目标还在不在，都照常换掉 ----
  new_case bin-links
  B=$C/home/.local/bin O=$C/home/old; mkdir -p "$B" "$C/home/dev"
  echo mine >"$C/home/dev/litemiyu"
  for p in litemiyu mi mi-config mi-mcp; do
    # 别人的：能用的，死的，有 current 但不是这个脚本的布局，相对的。
    mkdir -p "$C/home/app/current"; echo mine >"$C/home/app/current/$p"
    for to in "$C/home/dev/litemiyu" "$C/home/gone/$p" "$C/home/app/current/$p" "../../dev/litemiyu"; do
      ln -s "$to" "$B/$p"
      inst --version "$V_THREE"
      rc_is 1
      end_is "$NO 没有安装：~/.local/bin/$p 已经存在，而且不是这个脚本安装的"
      case "$to" in "$C/home"/*) has "  它是一个符号链接，指向 ~${to#"$C/home"}" ;; *) has "  它是一个符号链接，指向 $to" ;; esac
      printed "请先把它改名移走"; cmd_is "mv ~/.local/bin/$p ~/.local/bin/$p.bak"
      link_is "$B/$p" "$to"
      is_gone "$C/home/.local/lib/mi-agent"
      rm "$B/$p"
    done
  done
  is_file "$C/home/dev/litemiyu"
  # 照印出来的改名以后就装得上。
  ln -s "$C/home/dev/litemiyu" "$B/litemiyu"
  inst --version "$V_THREE"
  printed "请先把它改名移走"; run_line "$CMD"; rc_is 0
  inst --version "$V_THREE"
  rc_is 0
  link_is "$B/litemiyu.bak" "$C/home/dev/litemiyu"
  link_is "$B/litemiyu" "$C/home/.local/lib/mi-agent/current/litemiyu"
  # 装好以后 mi-mcp 换成了别人的：照样更新，不动它（主程序找的是自己旁边的那一个）；命令 litemiyu 换成了别人的才挡住。卸载不列它们、不删它们。
  rm "$B/mi-mcp"; ln -s "$C/home/dev/litemiyu" "$B/mi-mcp"
  inst --version "$V_TWO"
  rc_is 0; link_is "$B/mi-mcp" "$C/home/dev/litemiyu"
  rm "$B/litemiyu"; ln -s "$C/home/dev/litemiyu" "$B/litemiyu"
  inst --version "$V_THREE"
  rc_is 1; link_is "$B/litemiyu" "$C/home/dev/litemiyu"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_TWO-linux-x86_64"
  rm "$B/litemiyu"; ln -s "$C/home/.local/lib/mi-agent/current/litemiyu" "$B/litemiyu"
  inst uninstall --yes
  rc_is 0
  lacks "    ~/.local/bin/mi-mcp"
  link_is "$B/mi-mcp" "$C/home/dev/litemiyu"
  rm "$B/mi-mcp" "$B/litemiyu.bak"
  # 自己的：以前装在别处的，断在写收据以前的，目录已经删掉的。
  for left in whole no-receipt gone; do
    EXTRA=(MI_AGENT_LIB_DIR="$O")
    inst --version "$V_NEW"
    rc_is 0
    link_is "$B/litemiyu" "$O/current/litemiyu"
    case $left in no-receipt) rm "$O/receipt" ;; gone) rm -r "$O" ;; esac
    EXTRA=()
    inst --version "$V_THREE"
    rc_is 0
    for p in litemiyu mi-config mi-mcp; do link_is "$B/$p" "$C/home/.local/lib/mi-agent/current/$p"; done
    inst uninstall --yes
    rc_is 0
    rm -rf "$O"
  done
  # 链接还在、程序目录没有了：再装就好。
  inst --version "$V_THREE"
  rm -r "$C/home/.local/lib/mi-agent"
  inst --version "$V_THREE"
  rc_is 0

  # ---- 换过位置的（MI_AGENT_BIN_DIR、MI_AGENT_LIB_DIR）：印出来的卸载命令带着这两个变量，在没设它们的终端里也卸得掉 ----
  new_case custom-dirs
  EXTRA=(MI_AGENT_BIN_DIR="$C/apps/bin" MI_AGENT_LIB_DIR="$C/apps/lib")
  inst --no-modify-path
  rc_is 0
  label_cmd "卸载"; cmd_is "curl -fsSL https://shorin.xyz/misetup | MI_AGENT_BIN_DIR=$C/apps/bin MI_AGENT_LIB_DIR=$C/apps/lib sh -s -- uninstall"
  EXTRA=()
  if [ ${#WRAP[@]} -gt 0 ]; then
    run_line "$CMD"
    rc_is 1
    printed "请加上 --yes 运行"; cmd_is "curl -fsSL https://shorin.xyz/misetup | MI_AGENT_BIN_DIR=$C/apps/bin MI_AGENT_LIB_DIR=$C/apps/lib sh -s -- uninstall --yes"
    run_line "$CMD"
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$C/apps/lib"; is_gone "$C/apps/bin/litemiyu"
  fi

  # ---- 没有 curl、wget：印出这台机器的包管理器装 curl 的命令和再运行的命令，原样跑以后装上了 ----
  new_case no-fetch
  case_bin curl; TOOLS=$W/tools-apt:; echo "$W/bin/curl" >"$C/state/pkg-curl"
  inst
  rc_is 1
  end_is "$NO 没有安装：需要 curl 或 wget"
  printed "请先运行以下命令安装 curl："; cmd_is "sudo apt-get install curl"; pkg=$CMD
  printed "安装以后再运行："; cmd_is "$FILE_CMD"; again_cmd=$CMD
  run_line "$pkg"
  rc_is 0
  called "sudo apt-get install curl"
  run_line "$again_cmd"
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  new_case no-sha
  case_bin sha256sum; TOOLS=$W/tools-apt:; echo "$(type -P sha256sum)" >"$C/state/pkg-coreutils"
  inst
  rc_is 1
  end_is "$NO 没有安装：需要 sha256sum 或 shasum 来核对下载的文件"
  printed "安装以后再运行："; cmd_is "$FILE_CMD"; again_cmd=$CMD
  printed "请先运行以下命令安装 coreutils："; cmd_is "sudo apt-get install coreutils"
  run_line "$CMD"
  rc_is 0
  run_line "$again_cmd"
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  # ---- 更新：先装旧版，再跑一次 ----
  new_case local-update
  inst --version "$V_OLD"
  rc_is 0
  end_is "$OK 安装成功：LiteMiyu $V_OLD"
  not_called "releases/latest"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → $V_NEW"
  has "  版本    $V_OLD → $V_NEW"
  has "  $OK 试运行：mi $V_NEW"
  lacks "加进 PATH"   # 第一次已经加过了（标记在），这一次不再印那一步
  same "$(grep -c 'added by the mi-agent installer: put' "$C/home/.bashrc")" 1 "更新以后 .bashrc 里加 PATH 的段数"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-linux-x86_64"
  is_file "$C/home/.local/lib/mi-agent/releases/litemiyu-$V_OLD-linux-x86_64/litemiyu"
  grep -qx "version=$V_NEW" "$C/home/.local/lib/mi-agent/receipt" || no "收据里不是新版"

  # ---- 校验和不对 ----
  new_case local-badsum
  echo "0000000000000000000000000000000000000000000000000000000000000000  mi-agent-$V_NEW-linux-x86_64.tar.gz" \
    >"$C/state/web/$GH/download/v$V_NEW/SHA256SUMS"
  inst
  rc_is 1
  end_is "$NO 安装没有完成：下载的文件和校验和不一致"
  in_order "  $NO 核对校验和" "$NO 安装没有完成：下载的文件和校验和不一致" "  没有改动你的系统。"
  is_gone "$C/home/.local/lib/mi-agent"; is_gone "$C/home/.local/bin/litemiyu"; is_gone "$C/home/.bashrc"
  kept_log "SHA256SUMS"
  no_ctrl
  # 结尾最后是再运行的命令；校验文件好了以后，原样跑能装上
  in_order "  没有改动你的系统。" "  下载的文件可能不完整，请再运行一次："
  printed "下载的文件可能不完整，请再运行一次："; cmd_is "$FILE_CMD"
  cp "$F/web/$GH/download/v$V_NEW/SHA256SUMS" "$C/state/web/$GH/download/v$V_NEW/SHA256SUMS"
  run_line "$CMD"
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  # ---- 下载失败 ----
  new_case local-download-fails
  rm "$C/state/web/$GH/download/v$V_NEW/mi-agent-$V_NEW-linux-x86_64.tar.gz"
  inst --no-modify-path
  rc_is 1
  end_is "$NO 安装没有完成：无法下载 mi-agent-$V_NEW-linux-x86_64.tar.gz"
  has "  $NO 下载 mi-agent-$V_NEW-linux-x86_64.tar.gz"
  has "    curl: (22) The requested URL returned error: 404"
  has "  没有改动你的系统。"
  kept_log "404"
  is_gone "$C/home/.local/lib/mi-agent"
  printed "请确认这台机器能打开 https://github.com，然后再运行一次："; cmd_is "$FILE_CMD --no-modify-path"

  # ---- 查不到最新版（连不上 GitHub）----
  new_case local-offline
  rm "$C/state/web/$GH/latest.redirect"
  inst
  rc_is 1
  end_is "$NO 安装没有完成：无法连接 GitHub"
  has "  $NO 查询最新的版本"
  has "  没有改动你的系统。"
  printed "请确认这台机器能打开 https://github.com，然后再运行一次："; cmd_is "$FILE_CMD"
  cp "$F/web/$GH/latest.redirect" "$C/state/web/$GH/latest.redirect"   # 网通了
  run_line "$CMD"
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  # ---- 试运行失败 ----
  new_case local-run-fails
  rm -rf "$C/state/web"; cp -r "$F/web-bad" "$C/state/web"
  inst
  rc_is 1
  end_is "$NO 安装没有完成：程序无法在这台机器上运行"
  has "    litemiyu: cannot execute binary file: Exec format error"
  has "  没有改动你的系统。"
  printed "请确认发行版页面上有适合这台机器的版本："; cmd_is "https://$GH"
  lacks "再运行一次"   # 再运行一次也一样运行不了
  is_gone "$C/home/.local"   # 新建的目录都收掉
  mkdir -p "$C/home/.local/bin" "$C/home/.local/lib/mi-agent"
  inst   # 再运行也不能说已经装好
  rc_is 1
  end_is "$NO 安装没有完成：程序无法在这台机器上运行"
  same "$(cd "$C/home" && find .local | LC_ALL=C sort | tr '\n' ' ')" ".local .local/bin .local/lib .local/lib/mi-agent " "原来就有的空目录"

  # ---- 英文、不是 UTF-8：只有 ASCII ----
  new_case local-english-ascii
  LOCALE=(LC_ALL=C)
  inst
  rc_is 0
  end_is "[ok] Installed: mi $V_NEW"
  in_order "mi installer" "  Method   release archive, installed into ~/.local" "  Version  $V_NEW" \
    "  [ok] Verify the checksum" "  [ok] Test run: mi $V_NEW" "[ok] Installed: mi $V_NEW" \
    "  Update      $PIPE_CMD" "  Uninstall   $PIPE_CMD -s -- uninstall"
  [ "$(LC_ALL=C tr -d '\000-\177' <"$C/out" | wc -c)" = 0 ] || no "LC_ALL=C 时输出里有非 ASCII 的字符"
  no_ctrl
  mkdir -p "$C/home/.config/litemiyu"
  if [ ${#WRAP[@]} -gt 0 ]; then
    inst uninstall
    rc_is 1
    end_is "[failed] Not uninstalled: no terminal to confirm on"
    printed "run it again with --yes:"; cmd_is "$FILE_CMD uninstall --yes"
  fi
  inst uninstall --yes
  rc_is 0
  end_is "[ok] Uninstalled mi"
  [ "$(LC_ALL=C tr -d '\000-\177' <"$C/out" | wc -c)" = 0 ] || no "LC_ALL=C 时卸载的输出里有非 ASCII 的字符"
  printed "The configuration and data are kept. To delete them too, run:"; cmd_is "$PIPE_CMD -s -- purge --yes"
  inst --bogus
  rc_is 2
  has "error: unknown argument --bogus"
  printed "Install a given version (replace 2026.12.3 with the version you want):"; cmd_is "$FILE_CMD --version 2026.12.3"
  [ "$(LC_ALL=C tr -d '\000-\177' <"$C/out" | wc -c)" = 0 ] || no "LC_ALL=C 时用法里有非 ASCII 的字符"

  # ---- 终端上：有颜色，步骤那一行被改写；NO_COLOR 时没有颜色 ----
  if command -v python3 >/dev/null 2>&1; then
    new_case pty
    mapfile -t envs < <(sandbox_env | sed 's/^TERM=dumb$/TERM=xterm-256color/')
    python3 -I "$W/pty.py" "$C/out" "${WRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    rc_is 0
    grep -q $'\033\\[32m✓\033\\[0m \033\\[1m安装成功' "$C/out" || no "终端上结尾的 ✓ 不是绿的"
    grep -q $'\033\\[1mmi 安装程序' "$C/out" || no "终端上标题没有加粗"
    grep -q $'  … 核对校验和\r\033\\[K  \033\\[32m✓\033\\[0m 核对校验和' "$C/out" || no "终端上「… 核对校验和」没有被改写成 ✓"
    new_case pty-no-color
    mapfile -t envs < <(sandbox_env | sed 's/^TERM=dumb$/TERM=xterm-256color/'; echo NO_COLOR=1)
    python3 -I "$W/pty.py" "$C/out" "${WRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    rc_is 0
    if grep -Eq $'\033\\[[0-9;]*m' "$C/out"; then no "设了 NO_COLOR，输出里还有颜色"; fi
    grep -q $'  … 核对校验和\r\033\\[K  ✓ 核对校验和' "$C/out" || no "NO_COLOR 时步骤那一行也该改写"
    # 更新完了，迁移问话时按 Ctrl+C：说明数据还没有迁移和接着做的命令，数据不动
    new_case pty-stop
    inst --version "$V_NEW"; old_data; latest_is "$V_THREE"
    mapfile -t envs < <(sandbox_env)
    # 不套 bwrap：要有控制终端才问，Ctrl+C 又会先结束 bwrap。和 BARE 的几组一样，PATH 里只有假的。
    PTY_STOP_AT='[y/N]' python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 130
    in_order "$OK 已更新：$V_NEW → ${V_THREE}" "$NO 数据还没有迁移：被中断"; printed "请再运行一次，继续完成："
    cmd_is "$FILE_CMD migrate"
    is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"
    # 答 n：程序已经更新了，不说「没有改动任何文件」
    PTY_STOP_AT='[y/N]' PTY_KEYS=$'n\n' python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 0
    has "! 程序已经是新版，数据还没有迁移"; printed "以后可以运行以下命令迁移："; cmd_is "$PIPE_CMD -s -- migrate"
    is_gone "$C/home/.mi-agent"
    # 问话以前、列出 PATH 里另一份的时候就按 Ctrl+C，说的一样
    new_case pty-stop-early
    inst --version "$V_NEW"; old_data; latest_is "$V_THREE"
    mkdir "$C/other"; printf '#!/bin/sh\n%s 2\n' "$(command -v sleep)" >"$C/other/litemiyu"; chmod +x "$C/other/litemiyu"
    EXTRA=(PATH="$TOOLS$SBIN:$C/home/.local/bin:$C/other")
    mapfile -t envs < <(sandbox_env)
    PTY_STOP_AT='没有改动：' python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 130
    in_order "$OK 已更新：$V_NEW → ${V_THREE}" "$NO 数据还没有迁移：被中断"; printed "请再运行一次，继续完成："
    cmd_is "$FILE_CMD migrate"
    is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"
    # 包管理器正在换程序时按 Ctrl+C，它自己收拾完、交回失败：结尾只印一遍，说的是被中断；再运行一次接着做完
    local way slow
    for way in brew npm deb; do
      case $way in
        brew) new_case pty-stop-brew brew; brew_old; EXTRA=(PATH="$TOOLS$SBIN:$C/state/brew/bin"); slow=(brew upgrade) ;;
        npm) way_case npm "$V_OLD" pty-stop-npm; slow=(npm install) ;;
        deb) way_case deb "$V_OLD" pty-stop-deb; slow=(dpkg -i) ;;
      esac
      old_data
      mkdir "$C/slow"
      printf '#!/bin/sh\nPATH=%s\nif [ "$1" = %s ]; then trap "exit 1" INT; echo replacing >/dev/tty; %s 5; fi\nexec %s "$@"\n' "$TOOLS$SBIN" "${slow[1]}" "$(command -v sleep)" "${TOOLS%:}/${slow[0]}" >"$C/slow/${slow[0]}"
      chmod +x "$C/slow/${slow[0]}"
      mapfile -t envs < <(sandbox_env | sed "s|^PATH=|PATH=$C/slow:|")
      PTY_STOP_AT=replacing python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
      tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
      rc_is 130
      same "$(grep -c "^$NO " "$C/out")" 1 "结尾的遍数"
      has "$NO 更新没有完成：被中断"; printed "请再运行一次，继续完成："; cmd_is "$FILE_CMD"
      inst --yes; rc_is 0; grep -q "^$OK 已更新：$V_NEW → \|^$OK 已更新：$V_OLD → \|^$OK 已经是最新版：mi $V_NEW（Homebrew）" "$C/out" || no "没有更新完"; [ $way = brew ] || has "$OK 迁移完成"
    done
    # ~/.local 那一种，下载、核对校验和、解开时按的：结尾印在屏幕上，只有一遍。留给结尾的 3 不漏给起的程序
    for way in curl sha256sum tar; do
      new_case pty-stop-local-$way
      mkdir "$C/slow"
      printf '#!/bin/sh\ncase "$*" in *.tar.gz*) [ ! -e /proc/$$/fd/3 ] || : >"$FAKE/leaked"; echo replacing >/dev/tty; %s 5 ;; esac\nexec %s "$@"\n' "$(command -v sleep)" "$SBIN/$way" >"$C/slow/$way"; chmod +x "$C/slow/$way"
      mapfile -t envs < <(sandbox_env | sed "s|^PATH=|PATH=$C/slow:|")
      PTY_STOP_AT=replacing python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
      tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
      rc_is 130; end_is "$NO 安装没有完成：被中断"; printed "请再运行一次，继续完成："; cmd_is "$FILE_CMD"
      [ $way = sha256sum ] || is_gone "$C/state/leaked"
      inst; rc_is 0
    done
    # 程序换了，包管理器还没有退出时按的：没有做完，再运行一次走完。都做完了才按的（这里停在印结尾以前问是怎样装的那一步）：
    # 有旧数据的说还没有迁移，没有的说装好了。被人打断的不印最后的输出
    for way in npm-data dpkg-data dpkg-query-data dpkg-query-none; do
      left=${way##*-}; way=${way%-*}
      case $way in
        npm) way_case npm "$V_OLD" pty-stop-npm-swapped; when='"$1" = install' ;;
        dpkg) way_case deb "$V_OLD" pty-stop-deb-swapped; when='"$1" = -i' ;;
        *) way_case deb "$V_OLD" pty-stop-deb-landed-$left; when='"$1" = -S ] && grep -q "dpkg -i" "$FAKE/calls" && [ ! -e "$HOME/.mi-agent.updating"' ;;
      esac
      [ $left = none ] || old_data
      mkdir "$C/slow"
      printf '#!/bin/sh\nPATH=%s\n%s "$@" || exit\nif [ %s ]; then trap "exit 1" INT; echo replacing >/dev/tty; %s 5; fi\n' "$TOOLS$SBIN" "${TOOLS%:}/$way" "$when" "$(command -v sleep)" >"$C/slow/$way"
      chmod +x "$C/slow/$way"
      mapfile -t envs < <(sandbox_env | sed "s|^PATH=|PATH=$C/slow:|")
      : >"$C/state/calls"
      PTY_STOP_AT=replacing python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
      tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
      rc_is 130; lacks "  最后的输出："
      case $way-$left in
        dpkg-query-none) end_is "! mi $V_THREE 已经装好：被中断" ;;
        dpkg-query-data)
          has "$NO 数据还没有迁移：被中断"; printed "请再运行一次，继续完成："; cmd_is "$FILE_CMD migrate"
          inst migrate --yes; rc_is 0; has "$OK 迁移完成" ;;
        *) has "$NO 更新没有完成：被中断"; printed "请再运行一次，继续完成："; cmd_is "$FILE_CMD"
           inst --yes; rc_is 0; has "$OK 迁移完成" ;;
      esac
      runs_is "$V_THREE"
    done
    # ~/.local 换好链接、还没有写收据时按的：没有做完，再运行一次走完
    new_case pty-stop-local-half; latest_is "$V_THREE"
    mkdir "$C/slow"
    printf '#!/bin/sh\ncase "$2" in */receipt) echo replacing >/dev/tty; %s 5 ;; esac\nexec %s "$@"\n' "$(command -v sleep)" "$SBIN/mv" >"$C/slow/mv"
    chmod +x "$C/slow/mv"
    mapfile -t envs < <(sandbox_env | sed "s|^PATH=|PATH=$C/slow:|")
    PTY_STOP_AT=replacing python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 130; end_is "$NO 安装没有完成：被中断"; printed "请再运行一次，继续完成："; cmd_is "$FILE_CMD"
    inst --yes; rc_is 0; is_file "$C/home/.local/lib/mi-agent/receipt"
    # 装好的程序卡住了：试运行时按一次就停，结尾印得出来
    new_case pty-stop-hangs
    mkdir -p "$C/pack/mi-agent-$V_NEW-linux-x86_64"
    printf '#!/bin/sh\ncase "$0" in */bin/litemiyu) echo replacing >/dev/tty; exec %s 60 ;; esac\necho "mi %s"\n' "$(command -v sleep)" "$V_NEW" >"$C/pack/mi-agent-$V_NEW-linux-x86_64/mi"
    for p in config mcp; do echo '#!/bin/sh' >"$C/pack/mi-agent-$V_NEW-linux-x86_64/mi-$p"; done; ln -s mi "$C/pack/mi-agent-$V_NEW-linux-x86_64/litemiyu"
    chmod +x "$C/pack/mi-agent-$V_NEW-linux-x86_64"/mi*
    at=$C/state/web/github.com/miyu-agent/mi/releases/download/v$V_NEW
    tar -czf "$at/mi-agent-$V_NEW-linux-x86_64.tar.gz" -C "$C/pack" "mi-agent-$V_NEW-linux-x86_64"
    (cd "$at" && sha256sum ./*.tar.gz | sed 's|\./||' >SHA256SUMS)
    mapfile -t envs < <(sandbox_env)
    began=$SECONDS
    PTY_STOP_AT=replacing timeout 20 python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh" --version "$V_NEW"; RC=$?
    [ $((SECONDS - began)) -lt 5 ] || no "按了 Ctrl+C，$((SECONDS - began)) 秒才停"
    tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
    rc_is 130; end_is "$NO 安装没有完成：被中断"
  else
    echo "  跳过  ${SHN}：pty（没有 python3）"
  fi

  # ---- 卸载：shell 集成、留在终端后面的进程、提醒的行、保留数据 ----
  new_case uninstall
  inst
  mkdir -p "$C/home/.config/litemiyu"
  printf '# >>> mi-agent shellhook >>>\neval hook\n# <<< mi-agent shellhook <<<\nalias lm=litemiyu\n' >>"$C/home/.bashrc"
  running "litemiyu shellhook worker"; worker=$!
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  in_order "mi 卸载程序" "  将要删除" "    $H_BIN" "    ~/.local/lib/mi-agent" \
    "  将会保留（配置、会话、记忆）" "    ~/.config/litemiyu" \
    "  将要修改（移除 mi 的 shell 集成）" "    ~/.bashrc" \
    "  $OK 移除 bash 的 shell 集成（~/.bashrc）" "  $OK 删除程序（~/.local/lib/mi-agent）" "$OK 已卸载 mi" \
    "  已经打开的终端要重新打开，shell 集成才会去掉。" \
    "  配置和数据仍然保留。如果要删除它们，请运行：" \
    "  ~/.bashrc 里还有提到这个程序的行，程序卸载以后这些行可能会报错。" \
    "  请打开这个文件，删除下面这几行（冒号前面是行号）："
  called "shellhook uninstall --shell bash"
  is_gone "$C/home/.local/bin/litemiyu"; is_gone "$C/home/.local/lib/mi-agent"
  [ -d "$C/home/.config/litemiyu" ] || no "配置目录不该删"
  if grep -q 'litemiyu shellhook' "$C/home/.bashrc"; then no "shell 集成那一段还在"; fi
  st=$(cut -d' ' -f3 "/proc/$worker/stat" 2>/dev/null)
  if [ "$st" != Z ] && [ -n "$st" ]; then no "shellhook worker（${worker}）没有被结束"; kill "$worker"; fi
  wait "$worker" 2>/dev/null
  no_ctrl
  # 提醒的那几行：印出来的行号和内容就是文件里的那几行；照着删掉以后，文件里不再提到 litemiyu（加 PATH 的那一段不算）
  check_listed_lines "$C/home/.bashrc" "请打开这个文件，删除下面这几行（冒号前面是行号）："
  same "$(grep -c alias "$C/home/.bashrc")" 0 "照提醒删掉以后 .bashrc 里的 alias"
  # 印出来的 purge 命令原样跑：配置和数据删掉了
  printed "配置和数据仍然保留。如果要删除它们，请运行："; cmd_is "$PIPE_CMD -s -- purge --yes"
  run_line "$CMD"
  rc_is 0
  end_is "$OK 已删除 mi 的配置和数据"
  is_gone "$C/home/.config/litemiyu"

  # ---- 没有终端，又没加 --yes：印出带 --yes 的完整命令，原样跑真的卸掉（purge 的也带着 purge）----
  if [ ${#WRAP[@]} -gt 0 ]; then
    inst; inst uninstall   # 上一步已经卸了：先重装再试
    rc_is 1
    end_is "$NO 没有卸载：没有可以用来确认的终端"
    in_order "$NO 没有卸载：没有可以用来确认的终端" "  确认以上内容以后，请加上 --yes 运行，不再询问："
    is_file "$C/home/.local/lib/mi-agent/receipt"
    printed "请加上 --yes 运行"; cmd_is "$FILE_CMD uninstall --yes"
    mkdir -p "$C/home/.local/share/litemiyu"
    inst purge
    rc_is 1
    printed "请加上 --yes 运行"; cmd_is "$FILE_CMD purge --yes"
    run_line "$CMD"
    rc_is 0
    end_is "$OK 已卸载 mi，并删除了配置和数据"
    is_gone "$C/home/.local/lib/mi-agent"; is_gone "$C/home/.local/share/litemiyu"
  fi

  # ---- shell 集成没能移除：在结尾以后列出要删的确切的行（bash）、要删的文件（fish），照着做以后集成不在了 ----
  new_case hook-fails
  inst
  printf 'export A=1\n# >>> mi-agent shellhook >>>\neval "$(x shellhook script bash)"\n# <<< mi-agent shellhook <<<\nexport B=2\n' >>"$C/home/.bashrc"
  mkdir -p "$C/home/.config/fish/conf.d"
  printf '# >>> mi-agent shellhook >>>\nx shellhook script fish | source\n' >"$C/home/.config/fish/conf.d/mi-agent-shellhook.fish"
  touch "$C/state/hook-fails"
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  in_order "  $NO 移除 bash 的 shell 集成（~/.bashrc）" "    无法移除。需要删除的行列在最后。" "$OK 已卸载 mi" \
    "  ~/.bashrc 里还有 mi 的 shell 集成。请打开这个文件，"
  lacks "还有提到这个程序的行"   # 集成那一段单列，不在「提到 litemiyu 的行」里重复
  check_listed_lines "$C/home/.bashrc" "  删除下面这几行（冒号前面是行号）："
  if grep -q 'litemiyu shellhook' "$C/home/.bashrc"; then no "照印出来的行删掉以后，集成那一段还在"; fi
  grep -qx 'export A=1' "$C/home/.bashrc" && grep -qx 'export B=2' "$C/home/.bashrc" || no "照印出来的行删掉了不该删的行"
  printed "mi 的 fish 集成还在，请删除它的文件："; cmd_is "rm ~/.config/fish/conf.d/mi-agent-shellhook.fish"
  run_line "$CMD"
  rc_is 0
  is_gone "$C/home/.config/fish/conf.d/mi-agent-shellhook.fish"

  # ---- purge ----
  new_case purge
  inst
  mkdir -p "$C/home/.config/litemiyu" "$C/home/.local/share/litemiyu"; echo x >"$C/home/.config/litemiyu/config.toml"
  inst purge --yes
  rc_is 0
  end_is "$OK 已卸载 mi，并删除了配置和数据"
  in_order "  将要删除" "    ~/.config/litemiyu" "    ~/.local/share/litemiyu" "  $OK 删除配置和数据"
  is_gone "$C/home/.config/litemiyu"; is_gone "$C/home/.local/share/litemiyu"; is_gone "$C/home/.local/lib/mi-agent"
  inst uninstall --yes
  rc_is 0
  end_is "! 没有卸载：没有找到用这个脚本安装的 mi"

  # ---- shell 的配置文件写不进：照样装好，印出命令并说明；再运行、卸载都正常 ----
  for shell_case in bash fish; do
    new_case "rc-readonly-$shell_case"
    lib=$C/home/.local/lib/mi-agent
    if [ "$shell_case" = bash ]; then file=$C/home/.bashrc; shown="~/.bashrc"; echo "# 我的" >"$file"; chmod 444 "$file"
    else file=$C/home/.config/fish/conf.d; shown="~/.config/fish/conf.d/local-bin-path.fish"; mkdir -p "$file"; chmod 555 "$file"; EXTRA=(SHELL=/usr/bin/fish); fi
    inst
    rc_is 0
    end_is "$OK 安装成功：mi $V_NEW"
    has "  开始使用    $H_BIN"
    has "  无法写入 ${shown}。"
    lacks "加进 PATH（"
    is_file "$lib/receipt"
    inst
    rc_is 0
    end_is "$OK 已经是最新版：mi $V_NEW"
    inst uninstall --yes
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$lib"
    chmod 755 "$file"
  done

  # ---- 更新断在写收据以前，又要原来那一版：真的换回去 ----
  new_case back-after-stop
  lib=$C/home/.local/lib/mi-agent
  inst --version "$V_NEW"; inst --version "$V_THREE"
  ln -sfn "releases/mi-agent-$V_NEW-linux-x86_64" "$lib/current"
  inst --version "$V_THREE"
  rc_is 0
  link_is "$lib/current" "releases/mi-agent-$V_THREE-linux-x86_64"

  # ---- 断在写收据以前的，也卸载得掉；命令换成别人的链接的，不列、不删 ----
  new_case uninstall-no-receipt
  lib=$C/home/.local/lib/mi-agent
  inst --version "$V_THREE"
  rm "$lib/receipt"; ln -sfn /nowhere/litemiyu "$C/home/.local/bin/litemiyu"
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  if grep -Fxq "    ~/.local/bin/litemiyu" "$C/out"; then no "列出了别人的链接"; fi
  has "    ~/.local/bin/mi-mcp"
  is_gone "$lib"; is_gone "$C/home/.local/bin/mi-mcp"
  link_is "$C/home/.local/bin/litemiyu" /nowhere/litemiyu

  # ---- 断在换上 current 以前的，只有版本目录，一样卸载得掉；没有放好的（.new）也是 ----
  for w in "" .new; do
    new_case "uninstall-no-current$w"
    lib=$C/home/.local/lib/mi-agent
    mkdir -p "$lib/releases/mi-agent-$V_NEW-linux-x86_64$w"; : >"$lib/releases/mi-agent-$V_NEW-linux-x86_64$w/litemiyu"
    inst uninstall --yes
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$lib"
  done

  # ---- MI_AGENT_LIB_DIR 指到放着别的东西的目录：停下，不换不删 ----
  for w in link dir; do
    new_case "lib-not-ours-$w"
    lib=$C/home/apps; EXTRA=(MI_AGENT_LIB_DIR="$lib"); mkdir -p "$lib/v1" "$lib/releases"; echo 我的 >"$lib/v1/keep"
    if [ $w = link ]; then ln -s v1 "$lib/current"; else mkdir "$lib/current"; echo 我的 >"$lib/current/keep"; fi
    (cd "$lib" && find . | LC_ALL=C sort) >"$C/was"
    inst
    rc_is 1
    end_is "$NO 没有安装：~/apps/current 已经存在，而且不是这个脚本建立的"
    has "  请将 MI_AGENT_LIB_DIR 改为另一个目录，然后再运行一次。"
    inst uninstall --yes
    rc_is 0
    end_is "! 没有卸载：没有找到用这个脚本安装的 mi"
    (cd "$lib" && find . | LC_ALL=C sort) | cmp -s "$C/was" - || no "动了别的东西"
    is_gone "$C/home/.local/bin/litemiyu"
  done

  # ---- 没有设 HOME ----
  new_case no-home
  mapfile -t envs < <(sandbox_env | grep -v '^HOME=')
  set_wrap
  "${RUNWRAP[@]}" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh" >"$C/out" 2>&1 </dev/null; RC=$?; keep_out
  rc_is 1
  end_is "$NO 没有安装：没有设置环境变量 HOME，无法确定家目录的位置"

  # ---- 上一次卸载断在删掉收据以后，只剩空目录：再运行就收掉；里面有别的东西的不动 ----
  new_case leftover-dirs
  lib=$C/home/.local/lib/mi-agent
  for w in uninstall purge; do
    mkdir -p "$lib/releases"
    inst $w --yes
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$lib"
  done
  mkdir -p "$lib/releases"; echo 别的 >"$lib/mine"
  inst uninstall --yes
  rc_is 0
  end_is "! 没有卸载：没有找到用这个脚本安装的 mi"
  [ -f "$lib/mine" ] || no "删掉了别的文件"

  # ---- purge 时 mi 还开着：说清怎么退出、列出进程号和 kill 的命令；照着结束以后，印出来的再运行的命令删掉了数据 ----
  new_case purge-running
  inst
  mkdir -p "$C/home/.config/litemiyu"
  running "litemiyu -s 3"; ui=$!
  inst purge --yes
  rc_is 1
  end_is "$NO 没有卸载：mi 正在运行，请先退出它，再删除数据"
  in_order "  请在 mi 的窗口中输入 /exit 并按回车，" "  或者在输入框为空时按 Ctrl+D。" "  正在登录 MCP 服务的，请在它的终端中按 Ctrl+C 取消登录。" \
    "  还在运行的 mi（进程号、命令）：" "    $ui litemiyu -s 3 300"
  printed "找不到它的窗口的，可以用下面这一条结束它们："; cmd_is "kill $ui"
  kill_cmd=$CMD
  printed "退出以后再运行："; cmd_is "$FILE_CMD purge --yes"; again_cmd=$CMD
  [ -d "$C/home/.config/litemiyu" ] || no "还开着的时候不该删数据"
  run_line "$kill_cmd"
  rc_is 0
  # 信号发出去以后，机器忙时它要过一会儿才退出：最多等 5 秒。
  for _ in $(seq 100); do
    st=$(cut -d' ' -f3 "/proc/$ui/stat" 2>/dev/null)
    if [ "$st" = Z ] || [ -z "$st" ]; then break; fi
    sleep 0.05
  done
  if [ "$st" != Z ] && [ -n "$st" ]; then no "照印出来的 kill 跑完，进程 $ui 还在"; kill "$ui"; fi
  wait "$ui" 2>/dev/null
  run_line "$again_cmd"
  rc_is 0
  end_is "$OK 已卸载 mi，并删除了配置和数据"
  is_gone "$C/home/.config/litemiyu"

  # ---- 以 root 登录跑（live 环境，没有 SUDO_USER）：装进 /usr/local，不碰家目录、不走 makepkg；root 的 umask 是 077 时
  # 别的用户照样能运行；再跑一次是最新版；purge 照常删 root 自己的配置和数据 ----
  U_BIN=/usr/local/bin/mi
  SUDO_PIPE="curl -fsSL https://shorin.xyz/misetup | sudo sh"
  for root_case in root root-arch; do
    if [ "$root_case" = root ]; then new_case root; else new_case root-arch arch; fi
    if as_root_case; then
      run_line "umask 077; $FILE_CMD"
      rc_is 0
      end_is "$OK 安装成功：mi $V_NEW"
      in_order "mi 安装程序" "  方式    下载发行包，安装到 /usr/local" "  $OK 安装到 /usr/local/lib/mi-agent" \
        "  $OK 建立命令 $U_BIN" "  $OK 试运行：mi $V_NEW" "$OK 安装成功：mi $V_NEW" \
        "  开始使用    $U_BIN" "  更新        $PIPE_CMD" "  卸载        $PIPE_CMD -s -- uninstall"
      # 沙箱的 PATH 里没有 /usr/local/bin：只印出加进 PATH 的那一条，不改配置文件
      lacks "加进 PATH（"
      has_text "/usr/local/bin 不在 PATH 里"
      not_called "makepkg"; not_called "sudo"; not_called "pacman"
      link_is "$C/usr-local/bin/litemiyu" "/usr/local/lib/mi-agent/current/litemiyu"
      same "$(cat "$C/usr-local/lib/mi-agent/receipt" 2>&1)" \
        "$(printf 'version=%s\nrelease=mi-agent-%s-linux-x86_64\nbin=%s' "$V_NEW" "$V_NEW" /usr/local/bin/litemiyu)" "收据"
      same "$(stat -c %a "$C/usr-local/lib/mi-agent" "$C/usr-local/lib/mi-agent/releases/mi-agent-$V_NEW-linux-x86_64" 2>&1 | tr '\n' ' ')" \
        "755 755 " "umask 077 时程序目录的权限"
      same "$(find "$C/home" -mindepth 1 | head -n 3)" "" "家目录里不该有东西"
      inst
      rc_is 0
      end_is "$OK 已经是最新版：mi $V_NEW"
      mkdir -p "$C/home/.config/litemiyu"
      inst purge --yes
      rc_is 0
      end_is "$OK 已卸载 mi，并删除了配置和数据"
      lacks "用 sudo 运行时"
      is_gone "$C/usr-local/lib/mi-agent"; is_gone "$C/usr-local/bin/litemiyu"; is_gone "$C/home/.config/litemiyu"
    fi
  done

  # ---- root 装的，普通用户再跑：不另装一份，印出带 sudo 的更新、卸载；照印出来的卸载（假 sudo）只删 /usr/local 里的程序，
  # 那个用户的配置、数据和 shell 集成不动，印出那个用户自己删的命令（不带 sudo），原样跑能删掉 ----
  new_case root-then-user
  if as_root_case; then
    inst
    rc_is 0
    rm "$C/state/uid"; CASE_BINDS=(--bind "$C/usr-local" /usr/local)
    EXTRA=(PATH="$SBIN:/usr/local/bin")
    mkdir -p "$C/home/.config/litemiyu"
    printf '# mine\n%s\nlitemiyu shellhook init bash\n%s\n' "# >>> mi-agent shellhook >>>" "# <<< mi-agent shellhook <<<" >"$C/home/.bashrc"
    cp "$C/home/.bashrc" "$C/bashrc.before"
    inst
    rc_is 0
    end_is "$OK 已经是最新版：mi ${V_NEW}（由 root 安装）"
    mkdir "$C/home/bin"; ln -s /usr/local/bin/litemiyu "$C/home/bin/litemiyu"
    for p in /usr/local/bin/ "$C/home/bin"; do
      EXTRA=(PATH="$SBIN:$p"); inst; rc_is 0; end_is "$OK 已经是最新版：mi ${V_NEW}（由 root 安装）"
    done
    rm -r "$C/home/bin"; EXTRA=(PATH="$SBIN:/usr/local/bin")
    if [ ${#WRAP[@]} -gt 0 ]; then
      inst --version "$V_OLD"
      rc_is 0
      end_is "$OK 已更新：$V_NEW → ${V_OLD}（由 root 安装）"
      has "  命令    $SUDO_PIPE -s -- --version $V_OLD"
      called "sudo env HOME=/root MI_AGENT_BIN_DIR= MI_AGENT_LIB_DIR= LITEMIYU_BIN_DIR= LITEMIYU_LIB_DIR= SUDO_USER="
      grep -qx "version=$V_OLD" "$C/usr-local/lib/mi-agent/receipt" || no "/usr/local 里的没有换"
    fi
    inst uninstall
    end_is "! 没有卸载：mi 由 root 装在 /usr/local/bin/litemiyu，"
    label_cmd "卸载"; cmd_is "$SUDO_PIPE -s -- uninstall"
    is_gone "$C/home/.local"
    if [ ${#WRAP[@]} -gt 0 ]; then
      run_line "$CMD --yes"
      rc_is 0
      called "sudo sh -s -- uninstall --yes"
      end_is "$OK 已卸载 mi"
      is_gone "$C/usr-local/lib/mi-agent"; is_gone "$C/usr-local/bin/litemiyu"
      [ -d "$C/home/.config/litemiyu" ] || no "用 sudo 卸载时不该删用户的数据"
      same "$(cat "$C/home/.bashrc")" "$(cat "$C/bashrc.before")" "用 sudo 卸载时用户的 .bashrc"
      has "  用 sudo 运行时脚本不动家目录：各个用户的配置、数据和 shell 集成都还在。"
      printed "如果要删除 tester 的配置和数据，请用 tester 运行以下命令（不加 sudo）："
      cmd_is "$PIPE_CMD -s -- purge"
      run_line "$CMD --yes"
      rc_is 0
      end_is "$OK 已删除 mi 的配置和数据"
      is_gone "$C/home/.config/litemiyu"
      has "  ~/.bashrc 里还有 mi 的 shell 集成。请打开这个文件，"
    fi
  fi

  # ---- sudo sh install.sh（SUDO_USER 有值、HOME 还是那个用户的）：装进 /usr/local，家目录里一个文件都不写，结尾的命令带
  # sudo；sudo 的 purge 不删那个用户的数据 ----
  new_case sudo
  if as_root_case; then
    EXTRA=(SUDO_USER=tester)
    inst
    rc_is 0
    end_is "$OK 安装成功：mi $V_NEW"
    has "  方式    下载发行包，安装到 /usr/local"
    has "  更新        $SUDO_PIPE"; has "  卸载        $SUDO_PIPE -s -- uninstall"
    same "$(find "$C/home" -mindepth 1 | head -n 3)" "" "用 sudo 装时家目录里不该有东西"
    mkdir -p "$C/home/.config/litemiyu"
    inst purge --yes
    rc_is 0
    end_is "$OK 已卸载 mi"
    is_gone "$C/usr-local/lib/mi-agent"
    [ -d "$C/home/.config/litemiyu" ] || no "用 sudo purge 时不该删 HOME 里的数据"
    printed "如果要删除 tester 的配置和数据，请用 tester 运行以下命令（不加 sudo）："
    cmd_is "$PIPE_CMD -s -- purge"
    # 从文件跑的：再运行的命令是 sudo sh <文件>
    inst --bogus
    printed "安装；已经安装过时，更新到最新版："; cmd_is "sudo $FILE_CMD"
  fi

  # ---- 不认识的架构 ----
  new_case unsupported
  echo armv7l >"$C/state/arch"
  inst
  rc_is 1
  end_is "$NO 没有安装：Linux 上暂时没有 armv7l 的包"
  has "  可以按照 https://github.com/miyu-agent/mi 的说明从源码编译。"

  # ---- 龙芯（新世界）、riscv64：下载各自的包，装到 ~/.local；有 pacman、makepkg 的（它们的 Arch 发行版）也不走 AUR ----
  for cpu in loongarch64 riscv64; do
    new_case $cpu arch
    echo $cpu >"$C/state/arch"
    inst
    rc_is 0
    end_is "$OK 安装成功：mi $V_NEW"
    has "  方式    下载发行包，安装到 ~/.local"
    grep -Eq "^  $OK 下载 mi-agent-$V_NEW-linux-$cpu\.tar\.gz（[0-9.]+ (B|kB|MB)）$" "$C/out" || no "下载的不是 $cpu 的包"
    link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-linux-$cpu"
  done

  # ---- Android（Termux 里）：下载 Android 的包，装到 ~/.local；缺的程序用 pkg 装；pacman 版的 Termux 也不走 AUR；
  # 在 Termux 里装过 Linux 的包的，同一版也换成 Android 的 ----
  termux_case termux-ok
  # 先核对沙箱：getprop、pkg、uname 是假的，没有 sudo。
  run_line 'for c in getprop pkg apt-get uname sudo; do command -v "$c" || echo "none:$c"; done'
  same "$(cat "$C/out")" "$W/tools-termux/getprop
$W/tools-termux/pkg
$W/tools-termux/apt-get
$C/state/bin/uname
none:sudo" "沙箱里找到的 getprop、pkg、apt-get、uname、sudo"
  inst
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  in_order "  系统    Android 14 (Termux) aarch64" "  方式    下载发行包，安装到 ~/.local" "  版本    $V_NEW"
  grep -Eq "^  $OK 下载 mi-agent-$V_NEW-android-aarch64\.tar\.gz（[0-9.]+ (B|kB|MB)）$" "$C/out" || no "下载的不是 Android 的包"
  link_is "$C/home/.local/bin/litemiyu" "$C/home/.local/lib/mi-agent/current/litemiyu"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-android-aarch64"
  is_file "$C/home/.local/lib/mi-agent/releases/mi-agent-$V_NEW-android-aarch64/LICENSE"
  grep -Fxq "export PATH=\"$C/home/.local/bin:\$PATH\"" "$C/home/.bashrc" || no ".bashrc 里没有 export PATH 那一行"
  called "getprop ro.build.version.release"; not_called "sudo"; not_called "linux-"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi $V_NEW"
  not_called ".tar.gz"
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  is_gone "$C/home/.local/lib/mi-agent"; is_gone "$C/home/.local/bin/litemiyu"

  # x86_64 的模拟器、取不到 Android 版本号的：从管道跑。
  termux_case termux-x86_64
  echo x86_64 >"$C/state/arch"; : >"$C/state/android-release"
  inst_pipe
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  has "  系统    Android (Termux) x86_64"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-android-x86_64"

  # pacman 版的 Termux（有 pacman、makepkg、fakeroot）也装到 ~/.local。
  termux_case termux-pm arch
  inst
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"
  has "  方式    下载发行包，安装到 ~/.local"
  not_called "makepkg"; not_called "pacman"; not_called "aur.archlinux.org"

  # 缺 sha256sum：印的是 pkg install（Termux 里有 apt-get，但没有 sudo），原样跑以后装得上。
  termux_case termux-no-sha "" sha256sum
  echo "$(type -P sha256sum)" >"$C/state/pkg-coreutils"
  inst
  rc_is 1
  end_is "$NO 没有安装：需要 sha256sum 或 shasum 来核对下载的文件"
  printed "请先运行以下命令安装 coreutils："; cmd_is "pkg install coreutils"
  run_line "$CMD"
  rc_is 0
  called "pkg install coreutils"
  inst
  rc_is 0
  end_is "$OK 安装成功：mi $V_NEW"

  # 在 Termux 里装过 Linux 的包（同一版）：再跑一次换成 Android 的包，不说「已经是最新版」。
  termux_case termux-from-linux
  echo GNU/Linux >"$C/state/osname"; echo x86_64 >"$C/state/arch"
  inst
  rc_is 0
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-linux-x86_64"
  echo Android >"$C/state/osname"
  inst
  rc_is 0
  end_is "$OK 已重新安装：mi ${V_NEW}（android-x86_64）"
  has "  版本    $V_NEW"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_NEW-android-x86_64"
  grep -qx "release=mi-agent-$V_NEW-android-x86_64" "$C/home/.local/lib/mi-agent/receipt" || no "收据里不是 Android 的包"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi $V_NEW"

  # 32 位的 Termux：没有包，指到从源码编译的说明。
  termux_case termux-32bit
  echo armv7l >"$C/state/arch"
  inst
  rc_is 1
  end_is "$NO 没有安装：Android 上暂时只有 aarch64 和 x86_64 的包，这台机器是 armv7l"
  has "  可以按照 https://github.com/miyu-agent/mi 的说明从源码编译。"
  not_called ".tar.gz"

  # ---- AUR ----
  new_case aur-ok arch
  inst
  rc_is 0
  end_is "$OK 安装成功：mi ${V_NEW}（pacman 包 mi-agent-bin）"
  in_order "mi 安装程序" "  方式    AUR 的 mi-agent-bin，用 makepkg 打包、pacman 安装" "  版本    $V_NEW" \
    "  $OK 下载打包文件" "  $OK 用 makepkg 打包" "  $OK 用 pacman 安装" "  $OK 试运行：mi $V_NEW" \
    "$OK 安装成功：mi ${V_NEW}（pacman 包 mi-agent-bin）" "  开始使用    mi"
  lacks "makepkg noise"; lacks "下一步要用 sudo"; lacks "加进 PATH"
  called "makepkg -s --noconfirm"
  called "makepkg --packagelist"
  called "sudo setsid -w sh -c "
  called "pacman -U --noconfirm --ask 4 $C/tmp/"
  called_before "makepkg -s --noconfirm" "pacman -U"
  not_called "makepkg -si"
  grep -q "^pacman -U --noconfirm --ask 4 .*/mi-agent-bin/mi-agent-bin-$V_NEW-1-x86_64.pkg.tar.zst$" "$C/state/calls" ||
    no "pacman -U 装的不是 makepkg --packagelist 列的那个包"
  same "$(arch_ver mi-agent-bin)" "$V_NEW-1" "装上的系统包"
  is_gone "$C/home/.local"
  no_ctrl
  same "$(logs_left)" 0 "成功以后留下的记录文件"

  inst   # 再跑一次
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_NEW}（pacman 包 mi-agent-bin）"
  not_called "makepkg"; not_called "snapshot"

  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  has "    pacman 包 mi-agent-bin（sudo pacman -R mi-agent-bin）"
  has "  $OK 用 pacman 卸载 mi-agent-bin"
  called "sudo pacman -R --noconfirm mi-agent-bin"
  same "$(arch_ver mi-agent-bin)" "" "装着的系统包"

  # ---- 以前用别的方式装到一半断了，留着版本目录（换上 current 以前、以后的）：一次都卸载掉 ----
  for w in early late; do
    new_case "aur-over-half-$w" arch
    lib=$C/home/.local/lib/mi-agent r=releases/mi-agent-$V_NEW-linux-x86_64
    arch_has mi-agent-bin "$V_NEW"; mkdir -p "$lib/$r"; : >"$lib/$r/litemiyu"
    [ $w = early ] || { ln -s "$r" "$lib/current"; mkdir -p "$C/home/.local/bin"; ln -s "$lib/current/litemiyu" "$C/home/.local/bin/litemiyu"; }
    inst uninstall --yes
    rc_is 0
    end_is "$OK 已卸载 mi"
    in_order "    ~/.local/lib/mi-agent" "    pacman 包 mi-agent-bin（sudo pacman -R mi-agent-bin）" "  $OK 删除程序（~/.local/lib/mi-agent）" "  $OK 用 pacman 卸载 mi-agent-bin"
    is_gone "$lib"; is_gone "$C/home/.local/bin/litemiyu"; same "$(arch_ver mi-agent-bin)" "" "装着的系统包"
  done

  new_case aur-update-sudo-asks arch
  arch_has mi-agent-bin "$V_OLD"; touch "$C/state/sudo-asks"
  inst; rc_is 1; end_is "$NO 没有更新：需要 root 的密码，但是没有可以输入的终端"; not_called makepkg
  mapfile -t envs < <(sandbox_env)
  python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
  tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"
  in_order "  版本    $V_OLD → $V_NEW" "  $OK 用 makepkg 打包" "  下一步需要 root 权限，sudo 会要求输入密码：" "  $OK 用 pacman 安装"
  called "sudo -n true"

  # 上一次 /usr 只读，pacman 记成了新版，程序还是旧的：再装一遍
  new_case aur-record-ahead arch
  arch_has mi-agent-bin "$V_NEW"; put_old "$C/state/root/usr/bin"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"

  # 没有 sudo 的用 su：没有终端的先停下；密码不对的不能说成装好了；对的，问密码的那几个字看得到
  if [ -n "${WRAP[0]:-}" ]; then
    new_case aur-su arch
    arch_has mi-agent-bin "$V_OLD"; case_bin sudo; EXTRA=(PATH="$W/tools-arch:$W/tools-su:$CBIN:$C/state/root/usr/bin")
    inst; rc_is 1; end_is "$NO 没有更新：需要 root 的密码，但是没有可以输入的终端"; not_called makepkg
    for refuses in yes no; do
      rm -f "$C/state/su-refuses" "$C/state/calls"; [ $refuses = no ] || : >"$C/state/su-refuses"
      mapfile -t envs < <(sandbox_env)
      python3 -I "$W/pty.py" "$C/out" "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh"; RC=$?
      tr -d '\r' <"$C/out" >"$C/out.tty"; mv "$C/out.tty" "$C/out"
      called "su root -c "; grep -q "^Password: " "$C/out" || no "没有看到 su 的提示"
      if [ $refuses = yes ]; then rc_is 1; has "$NO 更新没有完成：pacman 没有完成安装"; lacks "已更新"
      else rc_is 0; has "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"; fi
    done
  fi

  # IgnorePkg 里的：不越过它，也不打包
  new_case aur-ignored arch
  echo mi-agent-bin >"$C/state/held"; inst; rc_is 0   # 头一次安装不算
  arch_has mi-agent-bin "$V_OLD"; rm "$C/state/calls"
  inst
  rc_is 1
  end_is "$NO 没有更新：mi-agent-bin 用 IgnorePkg 固定住了"
  not_called makepkg; not_called "pacman -U"

  new_case aur-makepkg-fails arch
  touch "$C/state/makepkg-fails"
  inst
  rc_is 1
  end_is "$NO 安装没有完成：makepkg 打包失败"
  in_order "  $OK 下载打包文件" "  $NO 用 makepkg 打包" "$NO 安装没有完成：makepkg 打包失败" "  最后的输出：" \
    "    ==> ERROR: A failure occurred in package()." "        Aborting..." "  没有改动你的系统。"
  same "$(grep -c '^    ==> makepkg noise' "$C/out")" 13 "印出来的 makepkg 的行数（最后 15 行里的）"
  kept_log "==> makepkg noise line 0"
  not_called "pacman -U"
  same "$(arch_ver mi-agent-bin)" "" "装着的系统包"
  in_order "  没有改动你的系统。" "  出错的原因在上面最后的输出里，解决以后再运行一次："
  printed "出错的原因在上面最后的输出里，解决以后再运行一次："; cmd_is "$FILE_CMD"
  rm "$C/state/makepkg-fails"   # 解决了
  run_line "$CMD"
  rc_is 0
  end_is "$OK 安装成功：mi ${V_NEW}（pacman 包 mi-agent-bin）"

  # ---- AUR 上带了 --version（英文）：印出装最新版的命令，和一定要那一版时下载 Arch 包、pacman -U 的两条；原样跑都做成了 ----
  # ---- AUR 的打包文件还在同步：印出过几分钟再运行的命令；同步好了以后原样跑能更新 ----
  new_case aur-syncing arch
  arch_has mi-agent-bin "$V_OLD"
  mkdir -p "$C/aur/mi-agent-bin"
  printf 'pkgname=mi-agent-bin\npkgver=%s\npkgrel=1\n' "$V_OLD" >"$C/aur/mi-agent-bin/PKGBUILD"
  printf 'pkgbase = mi-agent-bin\n\tpkgver = %s\n\tpkgrel = 1\n' "$V_OLD" >"$C/aur/mi-agent-bin/.SRCINFO"
  tar -czf "$C/state/web/aur.archlinux.org/cgit/aur.git/snapshot/mi-agent-bin.tar.gz" -C "$C/aur" mi-agent-bin
  inst
  rc_is 0
  end_is "! 没有更新：AUR 上已经有 ${V_NEW}，但是它的打包文件还在同步"
  printed "现在安装的是 ${V_OLD}。请过几分钟再运行一次："; cmd_is "$FILE_CMD"
  cp "$F/web/aur.archlinux.org/cgit/aur.git/snapshot/mi-agent-bin.tar.gz" "$C/state/web/aur.archlinux.org/cgit/aur.git/snapshot/"
  run_line "$CMD"
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"

  # ---- 发行版页面的 pacman 包（包名 litemiyu）：更新用同一种包，不换成 AUR 的；卸载只说明；卸载以后再运行，装 AUR 的 ----
  new_case aur-other-install arch
  arch_has litemiyu "$V_OLD"
  inst uninstall --yes
  rc_is 0
  end_is "! 没有卸载：mi 已经装在 $C/state/root/usr/bin/litemiyu（pacman 包 litemiyu），"
  is_file "$C/state/root/usr/bin/litemiyu"
  label_cmd "卸载"; cmd_is "sudo pacman -R litemiyu"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"
  has "  命令    sudo pacman -U --noconfirm --ask 4 mi-agent-bin-$V_NEW-1-x86_64.pkg.tar.zst"
  not_called "makepkg"
  label_cmd "卸载"; cmd_is "sudo pacman -R mi-agent-bin"; run_line "$CMD"
  rc_is 0
  inst
  rc_is 0
  end_is "$OK 安装成功：mi ${V_NEW}（pacman 包 mi-agent-bin）"
  arch_has litemiyu-git "$V_OLD"
  inst
  rc_is 1
  end_is "$NO 没有更新：无法更新 pacman 包 litemiyu-git"
  printed "如果要改用这个脚本安装，请先卸载它："; cmd_is "sudo pacman -R litemiyu-git"
  # 没有 base-devel 的：AUR 的包打不了，换成发行版页面上同名的包
  arch_has mi-agent-bin "$V_OLD"; case_bin
  keep_tools=$TOOLS; mkdir -p "$C/only"; cp -P "$W/tools-arch/pacman" "$C/only/"; TOOLS="$C/only:"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（pacman 包 mi-agent-bin）"
  has "  命令    sudo pacman -U --noconfirm --ask 4 mi-agent-bin-$V_NEW-1-x86_64.pkg.tar.zst"
  TOOLS=$keep_tools

  fakes_ok
  other_ways
  renamed

  # ---- Homebrew ----
  new_case brew-ok brew
  inst
  rc_is 0
  end_is "$OK 安装成功：mi ${V_NEW}（Homebrew）"
  in_order "  方式    Homebrew（miyu-agent/tap/mi-agent）" "  版本    Homebrew 上的最新版" "  $OK 用 Homebrew 安装" \
    "  $OK 试运行：mi $V_NEW" "$OK 安装成功：mi ${V_NEW}（Homebrew）"
  called "brew install miyu-agent/tap/mi-agent"
  has "  命令    brew install miyu-agent/tap/mi-agent"
  lacks "Pouring"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_NEW}（Homebrew）"
  not_called "brew upgrade"
  # brew pin 固定住的：已经是最新版的照常；有新版的不更新，说明怎样取消固定
  mkdir -p "$C/state/brew/var/homebrew/pinned"; : >"$C/state/brew/var/homebrew/pinned/litemiyu"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_NEW}（Homebrew）"
  new_case brew-pinned brew
  brew_old; mkdir -p "$C/state/brew/var/homebrew/pinned"; : >"$C/state/brew/var/homebrew/pinned/litemiyu"
  inst
  rc_is 1
  end_is "$NO 没有更新：litemiyu 用 brew pin 固定住了"; not_called "brew upgrade"
  printed "如果要更新，请先取消固定："; cmd_is "rm $C/state/brew/var/homebrew/pinned/litemiyu"
  printed "然后再运行一次："; cmd_is "$FILE_CMD"
  is_file "$C/state/brew/Cellar/litemiyu/$V_OLD/bin/litemiyu"
  run_line "rm $C/state/brew/var/homebrew/pinned/litemiyu"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  called "brew uninstall --force mi-agent"

  # 换包的时候临时目录写满了：退出码记不下来，照 brew 自己的算，照常说完；清理以后再运行就好
  if [ -n "${WRAP[0]:-}" ] && [ "${WRAP[0]}" = bwrap ]; then
    new_case brew-tmp-full brew
    brew_old; : >"$C/state/fills"; CASE_BINDS=(--size 262144 --tmpfs "$C/tmp")
    inst
    rc_is 1
    end_is "$NO 更新没有完成：brew upgrade 没有成功"
    has "  临时目录 $C/tmp 没有空间，请清理它，或者用 TMPDIR 指定另一个目录。"
    ! grep -q "return:" "$C/out" || no "脚本自己报错了"
    is_file "$C/state/brew/Cellar/litemiyu/$V_OLD/bin/litemiyu"
    rm "$C/state/fills"; inst; rc_is 0
    end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"
  fi

  # ---- 下载的文件坏了，brew 一直用缓存里的：印出删掉它的命令，照着做完再运行就好 ----
  new_case brew-bad-cache brew
  : >"$C/state/brew-cache"
  for w in 安装 更新; do
    inst
    rc_is 1
    end_is "$NO ${w}没有完成：brew $([ $w = 安装 ] && echo install || echo upgrade) 没有成功"
    printed "下载的文件已经损坏，请先删除它："; rm_cmd=$CMD
    printed "然后再运行一次："; cmd_is "$FILE_CMD"
    run_line "$rm_cmd"; is_gone "$C/state/brew-cache"
    inst
    rc_is 0
    brew_old; : >"$C/state/brew-cache"
  done

  # ---- Linux 上的 Homebrew：先只刷新自己的 tap，再更新；取不到的不动 ----
  new_case brew-linux brew
  echo Linux >"$C/state/os"; echo x86_64 >"$C/state/arch"
  brew_old
  echo "$V_OLD" >"$C/state/brew-latest"; echo "$V_NEW" >"$C/state/brew-remote"
  : >"$C/state/git-fails"
  inst
  rc_is 1
  end_is "$NO 更新没有完成：无法更新 Homebrew 的 miyu-agent/tap"
  printed "请确认这台机器能打开 https://github.com，然后再运行一次："; cmd_is "$FILE_CMD"
  not_called "brew upgrade"
  rm "$C/state/git-fails"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"
  in_order "  版本    $V_OLD → $V_NEW" "  命令    env HOMEBREW_NO_AUTO_UPDATE=1 brew upgrade miyu-agent/tap/mi-agent" "  $OK 用 Homebrew 更新"
  called_before "git -C $C/state/brew/Taps/miyu-agent/tap merge" "brew upgrade miyu-agent/tap/mi-agent"
  lacks "所有的 tap"
  is_gone "$C/home/.local"

  # ---- tap 合不上（改过、换过分支）：先印命令，改用 brew 自己的更新；更新完版本没有变的照实说 ----
  new_case brew-tap-dirty brew
  brew_old
  echo "$V_OLD" >"$C/state/brew-latest"; echo "$V_NEW" >"$C/state/brew-remote"; : >"$C/state/tap-dirty"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"
  in_order "  版本    $V_OLD → $V_NEW" "  命令    env -u HOMEBREW_NO_AUTO_UPDATE HOMEBREW_AUTO_UPDATE_SECS=1 brew upgrade miyu-agent/tap/mi-agent" \
    "          （无法只更新 miyu-agent/tap，这条命令会更新所有的 tap）"
  lacks "git stash"
  inst   # 装着的就是网上最新的：不为它更新所有的 tap
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_NEW}（Homebrew）"
  lacks "所有的 tap"
  # 没有提交的改动被 brew 存进了 git stash：成功了也说一声在哪里
  brew_old; echo "$V_OLD" >"$C/state/brew-latest"; : >"$C/state/tap-edits"
  inst
  rc_is 0
  end_is "$OK 已更新：$V_OLD → ${V_NEW}（Homebrew）"
  printed "Homebrew 把 miyu-agent/tap 里没有提交的改动存进了 git stash，查看："
  cmd_is "git -C $C/state/brew/Taps/miyu-agent/tap stash list"
  # tap 目录没有 .git：不是最新版的更新不了，说明怎样重新添加；已经是最新版的照常
  rm -r "$C/state/brew/Taps/miyu-agent/tap/.git"
  inst
  rc_is 0
  end_is "$OK 已经是最新版：mi ${V_NEW}（Homebrew）"
  brew_old; rm -r "$C/state/brew/Taps/miyu-agent/tap/.git"; echo "$V_OLD" >"$C/state/brew-latest"
  inst
  rc_is 1
  end_is "$NO 没有更新：Homebrew 无法更新 miyu-agent/tap，仍然是 LiteMiyu $V_OLD"
  printed "请重新下载这个 tap，原来的文件会移动到 ~/homebrew-tap.bak："; cmd_is "mv $C/state/brew/Taps/miyu-agent/tap ~/homebrew-tap.bak && git clone https://github.com/miyu-agent/homebrew-tap $C/state/brew/Taps/miyu-agent/tap"

  # ---- brew unlink 过的：更新以后印 brew link，照着做完再运行就好；不另装一份 ----
  for os in Darwin Linux; do
    new_case "brew-unlinked-$os" brew
    echo $os >"$C/state/os"
    brew_old; rm "$C/state/brew/bin/litemiyu"; : >"$C/state/brew-unlinked"
    inst
    rc_is 1
    end_is "$NO 更新没有完成：Homebrew 没有建立命令 $C/state/brew/bin/litemiyu"
    printed "请先建立链接："; cmd_is "brew link mi-agent"
    run_line "$CMD"; rc_is 0
    inst
    rc_is 0
    end_is "$OK 已经是最新版：mi ${V_NEW}（Homebrew）"
    is_gone "$C/home/.local"
  done

  # ---- 旧的几份留在 Cellar 里的，卸载时一起删 ----
  new_case brew-keeps brew
  brew_old; : >"$C/state/brew-keeps"
  inst; rc_is 0
  is_file "$C/state/brew/Cellar/litemiyu/$V_OLD/bin/litemiyu"
  inst uninstall --yes; rc_is 0
  is_gone "$C/state/brew/Cellar/litemiyu"

  # ---- 带了 --version：装着 Homebrew、AUR 那一份的先说怎样卸载，照印出来的两条做就装上；没有装着的直接走发行包 ----
  for way in brew arch; do
    new_case "version-$way" $way
    case $way in brew) rm_cmd="brew uninstall --force mi-agent"; why="Homebrew 只装最新版，不能指定版本" ;;
      *) rm_cmd="sudo pacman -R mi-agent-bin"; why="AUR 上只有最新版，不能指定版本" ;; esac
    inst; rc_is 0
    inst --version "$V_OLD"
    rc_is 1
    end_is "$NO 没有更新：$why"
    printed "如果要安装 $V_OLD，请先卸载现在的版本："; cmd_is "$rm_cmd"
    printed "然后再运行一次："; cmd_is "$FILE_CMD --version $V_OLD"; again_cmd=$CMD
    run_line "$rm_cmd"; rc_is 0
    run_line "$again_cmd"; rc_is 0
    end_is "$OK 安装成功：LiteMiyu $V_OLD"
    is_file "$C/home/.local/lib/mi-agent/current/litemiyu"
  done

  # ---- 退回旧版：照 migrate back 印出来的做，数据不会又被搬到新位置，旧版装得上 ----
  for way in brew arch; do
    new_case "back-$way" $way
    case $way in brew) rm_cmd="brew uninstall --force litemiyu"; d=$C/state/brew/Cellar/litemiyu/$V_THREE/bin
        mkdir -p "$C/state/brew/bin" "$C/state/brew/Taps/miyu-agent/tap/.git"; ln -s "../Cellar/litemiyu/$V_THREE/bin/litemiyu" "$C/state/brew/bin/litemiyu" ;;
      *) rm_cmd="sudo pacman -R mi-agent-bin"; d=$C/state/root/usr/bin; arch_has mi-agent-bin "$V_THREE" ;; esac
    run_line "put $V_THREE $d"; rc_is 0
    old_data
    inst migrate --yes; rc_is 0
    inst migrate back --yes
    rc_is 0
    printed "先卸载现在的版本："; cmd_is "$rm_cmd"
    printed "安装旧版（把 2026.12.3 换成需要的版本）："; cmd_is "$PIPE_CMD -s -- --version 2026.12.3"
    inst --version "$V_OLD" --yes
    rc_is 1
    lacks "将要迁移"
    is_file "$C/home/.config/litemiyu/config.toml"
    run_line "$rm_cmd"; rc_is 0
    inst --version "$V_OLD" --yes
    rc_is 0
    end_is "$OK 安装成功：LiteMiyu $V_OLD"
    is_file "$C/home/.config/litemiyu/config.toml"
  done

  # ---- 随程序装的工具：发行包里程序旁边的 tools/web 跟着版本目录装好，原样、能执行；家目录里不多出东西；
  # 更新跟着新的版本目录换，卸载跟着程序删 ----
  # beside_is <版本目录> <记号>：那一版的工具在、和发行包里的一字不差、权限 0755，工具目录里没有别的文件。
  beside_is() {
    local dir=$1/tools
    [ -d "$dir" ] || { no "没有 ${dir#"$C"/}"; return; }
    same "$(cat "$dir/web")" "$(printf '#!/bin/sh\necho "web %s"' "$2")" "web"
    same "$(stat -c %a "$dir/web")" 755 "web 的权限"
    same "$(LC_ALL=C ls -A "$dir" | tr '\n' ' ')" "web " "工具目录里的文件"
  }
  new_case tools-beside
  inst --version "$V_SK1"
  rc_is 0
  end_is "$OK 安装成功：mi $V_SK1"
  lacks "工具"
  beside_is "$C/home/.local/lib/mi-agent/releases/mi-agent-$V_SK1-linux-x86_64" one
  same "$(cd "$C/home" && find . -mindepth 1 -maxdepth 1 | LC_ALL=C sort | tr '\n' ' ')" "./.bashrc ./.local " "家目录里只有 PATH 那一段和 ~/.local"
  inst --version "$V_SK2"
  rc_is 0
  end_is "$OK 已更新：$V_SK1 → $V_SK2"
  link_is "$C/home/.local/lib/mi-agent/current" "releases/mi-agent-$V_SK2-linux-x86_64"
  beside_is "$C/home/.local/lib/mi-agent/releases/mi-agent-$V_SK2-linux-x86_64" two
  beside_is "$C/home/.local/lib/mi-agent/releases/mi-agent-$V_SK1-linux-x86_64" one
  inst --version "$V_OLD"
  rc_is 0
  is_gone "$C/home/.local/lib/mi-agent/releases/litemiyu-$V_OLD-linux-x86_64/tools"
  inst uninstall --yes
  rc_is 0
  end_is "$OK 已卸载 mi"
  is_gone "$C/home/.local/lib/mi-agent"
  same "$(find "$C/home" -name 'web*' -o -name 'tools' | head -n 3)" "" "卸载以后家目录里没有工具"

  # ---- 库目录经过符号链接、名字里有 & | \ 这类字：工具照样放在版本目录里 ----
  new_case tools-odd-dir
  mkdir -p "$C/real/a&b|c\\d"
  ln -s "$C/real" "$C/link"
  EXTRA=(MI_AGENT_LIB_DIR="$C/link/a&b|c\\d/lib" MI_AGENT_BIN_DIR="$C/apps/bin")
  inst --version "$V_SK1"
  rc_is 0
  beside_is "$C/real/a&b|c\\d/lib/releases/mi-agent-$V_SK1-linux-x86_64" one

  # ---- root 直接登录（live 环境）、sudo 装到 /usr/local：程序旁边一样有、别的用户能执行，家目录里什么都不写 ----
  for who in tools-root tools-sudo; do
    new_case "$who"
    if as_root_case; then
      if [ "$who" = tools-sudo ]; then EXTRA=(SUDO_USER=tester); fi
      inst --version "$V_SK1"
      rc_is 0
      end_is "$OK 安装成功：mi $V_SK1"
      beside_is "$C/usr-local/lib/mi-agent/releases/mi-agent-$V_SK1-linux-x86_64" one
      same "$(find "$C/home" -mindepth 1 | head -n 3)" "" "家目录里不该有东西"
      inst uninstall --yes
      rc_is 0
      is_gone "$C/usr-local/lib/mi-agent"
    fi
  done

  # ---- 新版的两个程序：都放好、都有命令，一起换、一起删；装回旧版以后不留一个断了的命令 ----
  new_case two-programs
  inst --version "$V_SK1"
  inst --version "$V_TWO"
  rc_is 0
  end_is "$OK 已更新：$V_SK1 → $V_TWO"
  lib=$C/home/.local/lib/mi-agent
  for p in litemiyu mi-config; do
    link_is "$C/home/.local/bin/$p" "$lib/current/$p"
    [ -x "$C/home/.local/bin/$p" ] || no "$p 不能运行"
  done
  for p in LICENSE THIRD-PARTY-LICENSES.txt core/LICENSE; do is_file "$lib/current/$p"; done
  cmp -s "$lib/current/tools/web" "$D/assets/tools/web" && [ -x "$lib/current/tools/web" ] || no "tools/web 和仓库里的不一样，或者不能运行"
  # 包里漏了配置程序的：不换，装着的那一版照旧能用。
  inst --version "$V_TORN"
  rc_is 1
  end_is "$NO 安装没有完成：压缩包里没有 mi-config"
  has "  没有改动你的系统。"
  link_is "$lib/current" "releases/mi-agent-$V_TWO-linux-x86_64"
  inst --version "$V_OLD"
  rc_is 0
  for p in mi mi-config mi-mcp; do is_gone "$C/home/.local/bin/$p"; done
  inst --version "$V_TWO"
  inst uninstall --yes
  rc_is 0
  has "    ~/.local/bin/mi-config"
  is_gone "$C/home/.local/bin/litemiyu"; is_gone "$C/home/.local/bin/mi-config"; is_gone "$lib"
  # 不是这个脚本装的同名文件，不盖。
  echo mine >"$C/home/.local/bin/mi-config"
  inst --version "$V_TWO"
  rc_is 1
  end_is "$NO 没有安装：~/.local/bin/mi-config 已经存在，而且不是这个脚本安装的"

  # ---- 三个程序的：新装、从两个程序的和从旧版更新、退回、卸载，都跟着那一版有几个程序走 ----
  # programs_are <版本> <该有的程序…>：命令正好是这几个，都指到装着的那一版、能运行。
  programs_are() {
    local v=$1 p; shift
    link_is "$C/home/.local/lib/mi-agent/current" "releases/$([ "$v" = "$V_OLD" ] && echo litemiyu || echo mi-agent)-$v-linux-x86_64"
    same "$(cd "$C/home/.local/bin" && LC_ALL=C ls | tr '\n' ' ')" "$* " "命令"
    for p in "$@"; do
      link_is "$C/home/.local/bin/$p" "$C/home/.local/lib/mi-agent/current/$p"
      [ -x "$C/home/.local/bin/$p" ] || no "$p 不能运行"
    done
  }
  ONE=litemiyu; THREE="litemiyu mi mi-config mi-mcp"
  new_case three-programs
  inst --version "$V_THREE"
  rc_is 0
  end_is "$OK 安装成功：mi $V_THREE"
  programs_are "$V_THREE" $THREE
  lib=$C/home/.local/lib/mi-agent
  for p in LICENSE THIRD-PARTY-LICENSES.txt core/LICENSE; do is_file "$lib/current/$p"; done
  for old in "$V_TWO $THREE" "$V_OLD $ONE"; do
    inst --version ${old%% *}
    rc_is 0
    end_is "$OK 已更新：$V_THREE → ${old%% *}"
    programs_are $old
    inst --version "$V_THREE"
    rc_is 0
    end_is "$OK 已更新：${old%% *} → $V_THREE"
    programs_are "$V_THREE" $THREE
  done
  # 漏了 mi-mcp 的、它运行不了的：不换。
  inst --version "$V_LOST"
  rc_is 1
  end_is "$NO 安装没有完成：压缩包里没有 mi-mcp"
  has "  没有改动你的系统。"
  inst --version "$V_DEAD"
  rc_is 1
  end_is "$NO 安装没有完成：新的版本无法在这台机器上运行，仍然使用原来的版本"
  has "  没有改动你的系统。"
  programs_are "$V_THREE" $THREE
  inst uninstall --yes
  rc_is 0
  for p in $THREE; do has "    ~/.local/bin/$p"; is_gone "$C/home/.local/bin/$p"; done
  is_gone "$lib"
  inst --version "$V_DEAD"
  rc_is 1
  end_is "$NO 安装没有完成：程序无法在这台机器上运行"
  is_gone "$lib"
  echo mine >"$C/home/.local/bin/mi-mcp"
  inst --version "$V_THREE"
  rc_is 1
  end_is "$NO 没有安装：~/.local/bin/mi-mcp 已经存在，而且不是这个脚本安装的"
  printed "请先把它改名移走"; cmd_is "mv ~/.local/bin/mi-mcp ~/.local/bin/mi-mcp.bak"

  # ---- mi-mcp 在运行：人运行的（登录）拦住 purge；主程序启动的没有参数，跟着主程序退出，不拦 ----
  new_case mcp-running
  inst --version "$V_THREE"
  mkdir -p "$C/home/.mi-agent/data" "$C/x"
  cp "$SLEEP" "$C/x/mi-mcp"; echo mi-agent >>"$C/x/mi-mcp"   # 我们的程序里都有这几个字
  BARE=1
  (HOME=$C/home exec -a "mi-mcp mcp login" "$C/x/mi-mcp" 300) & login=$!
  sleep 0.3
  inst purge --yes
  rc_is 1
  end_is "$NO 没有卸载：mi 正在运行，请先退出它，再删除数据"
  has "    $login mi-mcp mcp login 300"
  has "  正在登录 MCP 服务的，请在它的终端中按 Ctrl+C 取消登录。"
  kill "$login"; wait "$login" 2>/dev/null
  # 拷来的 cat：没有参数，读一个没有人写的管道，一直等着。
  rm "$C/x/mi-mcp"; cp "$(type -P gnucat || type -P cat)" "$C/x/mi-mcp"; echo mi-agent >>"$C/x/mi-mcp"; mkfifo "$C/x/pipe"
  (HOME=$C/home exec "$C/x/mi-mcp" <>"$C/x/pipe") & aide=$!
  sleep 0.3
  [ "$(readlink "/proc/$aide/exe")" = "$C/x/mi-mcp" ] || no "假的 mi-mcp 没有在运行"
  inst purge --yes
  rc_is 0
  end_is "$OK 已卸载 mi，并删除了配置和数据"
  is_gone "$C/home/.mi-agent"
  kill "$aide"; wait "$aide" 2>/dev/null

  # ---- 断在任何一处，再运行一遍，都和没有断过一样；更新、退回时断在哪里，命令都还能用 ----
  # 在每一个会改动磁盘的命令（和 grep：它后面有直接写进文件的）以前强行结束一次。
  # snap：家目录里的文件和链接，程序目录里的空目录也算。
  snap() { (cd "$C/home" && find .local/lib -mindepth 1 -type d 2>/dev/null | LC_ALL=C sort; find . -type f -exec cksum {} + | LC_ALL=C sort -k3; find . -type l | LC_ALL=C sort | while IFS= read -r f; do echo "$f -> $(readlink "$f")"; done); }
  # stop_at <第几个> <参数…>：运行到那里强行结束；运行完了也没有到的交回 1。只结束自己起的那一组进程。
  stop_at() {
    echo "$1" >"$C/state/stop-at"; rm -f "$C/state/count" "$C/state/stopped"; shift
    : >"$C/state/calls"
    mapfile -t envs < <(TOOLS="$C/fake:$TOOLS"; sandbox_env)
    setsid "$ENV_BIN" -i "${envs[@]}" "${SHCMD[@]}" "$D/install.sh" "$@" >"$C/out" 2>&1 </dev/null & p=$!
    while [ ! -e "$C/state/stopped" ]; do
      if ! kill -0 $p 2>/dev/null; then wait $p; RC=$?; keep_out; return 1; fi
      sleep 0.01
    done
    [ "$(cut -d' ' -f5 "/proc/$p/stat")" = $p ] || { no "进程 $p 没有自己的进程组，不结束它"; wait $p; return 1; }
    kill -KILL -- -$p; wait $p 2>/dev/null
    return 0
  }
  # interruptible：会改动磁盘的命令都换成数着次数、到了那一处就停住的。
  interruptible() {
    mkdir -p "$C/fake"
    for f in mv ln rm rmdir mkdir tar sync grep; do
      printf '#!/bin/sh\nn=$(($(cat "$FAKE/count" 2>/dev/null || echo 0) + 1)); echo $n >"$FAKE/count"\nif [ $n = "$(cat "$FAKE/stop-at")" ]; then : >"$FAKE/stopped"; exec %s 60; fi\nexec %s "$@"\n' \
        "$(type -P sleep)" "$SBIN/$f" >"$C/fake/$f"
      chmod +x "$C/fake/$f"
    done
  }
  # stops <先装的版本，可以空> <参数…>
  stops() {
    local first=$1 k=1 f; shift
    case "$first" in "") ;; old_local) old_local ;; *) inst --version "$first"; rc_is 0 ;; esac
    rm -rf "$C/home.was"; cp -a "$C/home" "$C/home.was"
    inst "$@"; rc_is 0
    snap >"$C/want"
    while rm -rf "$C/home" && cp -a "$C/home.was" "$C/home" && stop_at $k "$@"; do
      if [ -n "$first" ] && [ "$1" != uninstall ]; then
        for f in --version "config --help" "mcp --help"; do
          mapfile -t envs < <(sandbox_env)
          "$ENV_BIN" -i "${envs[@]}" "$C/home/.local/bin/litemiyu" $f >/dev/null 2>&1 || no "断在第 $k 处：litemiyu $f 不能运行"
        done
      fi
      inst "$@"
      rc_is 0
      snap >"$C/got"
      cmp -s "$C/want" "$C/got" || no "断在第 $k 处，再运行一遍以后不一样：$(diff "$C/want" "$C/got")"
      [ "$BAD" = 0 ] || return
      k=$((k + EVERY))
    done
    rc_is 0
    [ $k -gt 8 ] || no "一共不到 8 处"
    cmp -s "$C/want" <(snap) || no "一直没有断，结果也不一样"
  }
  if command -v setsid >/dev/null 2>&1; then
    for way in "fresh  --version $V_THREE" "two $V_TWO --version $V_THREE" "old $V_OLD --version $V_THREE" "renamed old_local --version $V_THREE" "back $V_THREE --version $V_OLD" \
               "remove-old old_local uninstall --yes" \
               "remove $V_THREE uninstall --yes"; do
      new_case "stopped-${way%% *}"
      way=${way#* }
      interruptible
      stops "${way%% *}" ${way#* }
    done
    # 用别的方式更新时断在任何一处（包括包管理器换程序的中途），再运行一遍都用同一种方式做完。
    for way in npm pnpm yarn bun deb rpm; do
      way_case "$way" "$V_OLD" "stopped-$way"
      interruptible
      EXTRA[2]="PATH=$C/fake:${EXTRA[2]#PATH=}"
      stops ""
    done
  else
    echo "  跳过  ${SHN}：断在中途（没有 setsid）"
  fi

  # ---- 换不成的更新：装着的那一版照旧能用 ----
  new_case update-fails
  lib=$C/home/.local/lib/mi-agent
  inst --version "$V_SK1"
  rm -rf "$C/state/web"; cp -r "$F/web-bad" "$C/state/web"
  inst --version "$V_NEW"
  rc_is 1
  end_is "$NO 安装没有完成：新的版本无法在这台机器上运行，仍然使用原来的版本"
  link_is "$lib/current" "releases/mi-agent-$V_SK1-linux-x86_64"
  grep -qx "version=$V_SK1" "$lib/receipt" || no "收据改了"
  same "$(ls "$lib/releases")" "mi-agent-$V_SK1-linux-x86_64" "版本目录"
  # 同一版重新安装（收据写到一半断了的），放不下：原来的还在。
  rm -rf "$C/state/web"; cp -r "$F/web" "$C/state/web"
  sed -i 's/^version=.*/version=x/' "$lib/receipt"
  mkdir -p "$C/fake"; printf '#!/bin/sh\ncase "$*" in */tmp/*releases/*) mkdir -p "$2"; exit 1 ;; esac\nexec %s "$@"\n' "$(type -P mv)" >"$C/fake/mv"; chmod +x "$C/fake/mv"
  keep_tools=$TOOLS; TOOLS="$C/fake:$TOOLS"
  inst --version "$V_SK1"
  TOOLS=$keep_tools
  rc_is 1
  is_file "$lib/current/litemiyu"
  same "$(ls "$lib/releases")" "mi-agent-$V_SK1-linux-x86_64" "版本目录"
  inst --version "$V_SK1"
  rc_is 0

  # ---- MI_AGENT_LIB_DIR 指着放了别的东西的目录：只动自己放的；末尾有斜杠也一样；相对路径不收 ----
  new_case shared-lib-dir
  mkdir -p "$C/opt/releases/mine" "$C/opt/other"
  EXTRA=(MI_AGENT_LIB_DIR="$C/opt/")
  inst --version "$V_SK1"; inst --version "$V_SK2"
  rc_is 0
  inst uninstall --yes
  rc_is 0
  is_gone "$C/home/.local/bin/litemiyu"
  same "$(cd "$C/opt" && find . | sort | tr '\n' ' ')" ". ./other ./releases ./releases/mine " "剩下的"
  EXTRA=(MI_AGENT_LIB_DIR=opt)
  inst --version "$V_SK1"
  rc_is 1
  end_is "$NO 没有安装：MI_AGENT_LIB_DIR 应为绝对路径"

  # ---- 从旧版更新上来：接着迁移数据。没有终端的只印命令；换不成时旧版和它的数据都在；装回旧版时说怎样退回 ----
  new_case update-from-old
  lib=$C/home/.local/lib/mi-agent
  inst --version "$V_SK1"
  mkdir -p "$C/home/.config/litemiyu" "$C/home/.local/share/litemiyu/sessions/a"
  printf '[tui]\ntimeline_expand_edit = true\n' >"$C/home/.config/litemiyu/config.toml"
  echo '{"k":"revert","skip":[[0,1]]}' >"$C/home/.local/share/litemiyu/sessions/a/log.jsonl"
  inst --version "$V_TORN"
  rc_is 1
  link_is "$lib/current" "releases/mi-agent-$V_SK1-linux-x86_64"
  is_file "$C/home/.config/litemiyu/config.toml"
  running "litemiyu -s 3"; ui=$!
  inst --version "$V_TWO" --yes
  rc_is 1
  has "$OK 已更新：$V_SK1 → $V_TWO"
  has "$NO 没有迁移：mi 正在运行"
  is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent"
  kill "$ui"; wait "$ui" 2>/dev/null
  inst --version "$V_TWO"
  rc_is 0
  printed "旧版的数据还没有迁移。请运行以下命令："; cmd_is "curl -fsSL https://shorin.xyz/misetup | sh -s -- migrate"
  is_file "$C/home/.config/litemiyu/config.toml"
  inst --version "$V_TWO" --yes
  rc_is 0
  has "$OK 迁移完成"
  is_gone "$C/home/.config/litemiyu"
  same "$(cat "$C/home/.mi-agent/data/sessions/a/log.jsonl")" '{"k":"withdraw","skip":[[0,1]]}' "日志"
  inst --version "$V_TWO"
  lacks "迁移"
  inst --version "$V_OLD"
  rc_is 0
  printed "这个版本不使用 ~/.mi-agent。如需将数据移回原来的位置，请运行："; back_cmd=$CMD
  run_line "$back_cmd --yes"
  rc_is 0
  has "$OK 已退回旧版的位置"
  is_file "$C/home/.config/litemiyu/config.toml"; is_gone "$C/home/.mi-agent/config"

  # ---- 每一行不超过 78 列（中文一个字两列）----
  finish_case
  CASE=width; BAD=0
  while IFS= read -r wide; do no "$wide"; done < <(python3 -I - "$W/$SHN" <<'EOF' 2>&1
import glob, os, sys, unicodedata
for f in sorted(glob.glob(glob.escape(sys.argv[1]) + "/*/out.*")):
    if "/fake-" in f: continue   # 只有假的包管理器自己的话
    for l in open(f, encoding="utf-8", newline="\n"):
        l = l.rstrip("\n")
        # 别的程序的输出、缩进四格的命令、开头那一块的命令、记录文件和沙箱的路径、用法那一行（没改）、结尾那一列里再运行的命令都不算：
        # 命令比 78 列宽的不折行，折了就不能整行复制
        if l.startswith(("    ", "  命令    ", "  Command  ", "用法：", "usage:")) or "/tmp" in l or "target/install-test" in l: continue
        if "install.sh" in l or "misetup |" in l: continue
        w = sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in l)
        if w > 78: print(f"{os.path.relpath(f, sys.argv[1] + '/..')} 里有超过 78 列的行：{w} {l}")
EOF
)

  finish_case
}

cat >"$W/pty.py" <<'EOF'
# pty.py <输出文件> <命令…>：在伪终端里跑命令，把它写到终端上的字节原样存下来，退出码照命令的。
# 设了 PTY_STOP_AT 时，它的输出里出现这几个字就按 PTY_KEYS（没有设的按 Ctrl+C）。
import os, pty, select, signal, sys
stop, keys = (os.environ.pop(k, d).encode() for k, d in (("PTY_STOP_AT", ""), ("PTY_KEYS", "\x03")))
pid, fd = pty.fork()
if pid == 0:
    signal.signal(signal.SIGINT, signal.SIG_DFL)   # 在后台跑这份测试时，SIGINT 是忽略的，会传下去
    os.execvp(sys.argv[2], sys.argv[2:])
data = b""
while True:
    # 问话刚印出来、sh 还没有开始读的那一瞬间按下去，dash 会漏掉：隔一会儿没有结束就再按。
    if stop and stop in data and not select.select([fd], [], [], .3)[0]:
        os.write(fd, keys)
        continue
    try:
        chunk = os.read(fd, 65536)
    except OSError:
        break
    if not chunk:
        break
    data += chunk
_, status = os.waitpid(pid, 0)
open(sys.argv[1], "wb").write(data)
sys.exit(os.waitstatus_to_exitcode(status))
EOF

echo "安装脚本的测试（${NET}）"
SHELLS=0
try_shell() { # try_shell <名字> <基本命令的目录> <命令…>
  local name=$1 bin=$2; shift 2
  if [ -n "$ONLY" ] && [ "$ONLY" != "$name" ]; then return; fi
  if ! command -v "$1" >/dev/null 2>&1; then echo "  没有 ${name}，这一种 sh 没有跑"; return; fi
  # 编的时候开了 FEATURE_SH_STANDALONE 的 busybox（例如 Ubuntu 的 busybox-static）：sh 里的命令先找它自带的 applet、不照 PATH，
  # 沙箱里的假工具（uname、id、ps、su 这些）盖不住，install.sh 会调到真的，同没有这种 sh。
  if [ "$name" = busybox ]; then
    applet=$("$ENV_BIN" -i PATH="$bin" "$@" -c 'command -v uname')
    case "$applet" in
      /*) ;;
      *) echo "  这个 busybox 的 sh 先用自带的 applet、不照 PATH 找（FEATURE_SH_STANDALONE），假工具盖不住，这一种 sh 没有跑"; return ;;
    esac
  fi
  if [ "$name" = busybox ] && [ -n "$FROM_HOST" ]; then echo "  （busybox 里没有的 applet 用这台机器的：${FROM_HOST}）"; fi
  SHN=$name; SHCMD=("$(command -v "$1")" "${@:2}"); SHELLS=$((SHELLS + 1))
  # 印出来的命令里的 sh（curl … | sh、sh <文件>）要是正在测的这一种：基本命令目录另拷一份，sh 链到它
  # （bash、zsh 照程序名是 sh 就按 POSIX sh 的样子跑；busybox 那一份本来就是）。
  SBIN=$W/sbin-$name
  mkdir -p "$SBIN"
  cp -P "$bin"/* "$SBIN/"
  ln -sfn "${SHCMD[0]}" "$SBIN/sh"
  run_suite
}
try_shell dash "$W/bin" dash
try_shell bash "$W/bin" bash --posix
if [ -n "$BUSYBOX" ]; then try_shell busybox "$W/bin-busybox" "$BUSYBOX" sh; else try_shell busybox "$W/bin-busybox" busybox sh; fi
try_shell zsh "$W/bin" zsh --emulate sh

if [ "$SHELLS" = 0 ]; then echo "一种 sh 都没有跑"; exit 1; fi
if [ "$FAILS" = 0 ]; then echo "安装脚本：都过了（$SHELLS 种 sh，$RUNS 组）"; else echo "安装脚本：$FAILS 组没过（共 $RUNS 组），沙箱在 $W"; exit 1; fi
