#!/bin/bash
# 把打好的 npm 包在草稿目录里装一遍（Linux x86-64）：tools/npm-try.sh <放 .tgz 的目录> <放压缩包的目录> <版本>
# 不运行安装脚本时，几个命令经 Node.js 的脚本启动；运行过以后，命令就是压缩包里的程序。两种都要列得出 web。要有 node、npm。
set -euo pipefail
tgz=$(realpath "$1") archive=$(realpath "$2/mi-agent-$3-linux-x86_64.tar.gz") v=$3
die() { echo "npm-try.sh：$*" >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir "$work/real" "$work/home"; tar -xzf "$archive" -C "$work/real" --strip-components=1
export HOME=$work/home npm_config_cache=$work/cache
cd "$work"
works() { # works <怎样启动的>
    for c in mi litemiyu; do
        [ "$(bin/$c --version)" = "mi $v" ] || die "$1：$c 印的是 $(bin/$c --version)"
        [ "$(bin/$c config --version)" = "mi-config $v" ] || die "$1：$c config 不对"
    done
    [ "$(bin/mi-config --version)" = "mi-config $v" ] || die "$1：mi-config 不对"
    bin/mi-mcp mcp --help > /dev/null || die "$1：mi-mcp 不对"
    [[ $'\n'$(bin/mi tool list) == *$'\nweb:'* ]] || die "$1：没有列出 web"
    if bin/mi --no-such-option 2> /dev/null; then die "$1：退出码没有传出来"; fi
}
echo '{"name":"try","private":true}' > package.json
# 另外两个平台的包这时候还不在 npm 上：它们是可选的，取不到不算错。
npm install --ignore-scripts "$tgz/mi-agent-$v.tgz" "$tgz/miyu-agent-mi-agent-linux-x64-$v.tgz"
ln -s node_modules/.bin bin
at=node_modules/mi-agent
[ "$(head -c 2 "$at/bin/mi")" = '#!' ] || die "没有运行安装脚本，命令却不是启动用的脚本"
works "经启动用的脚本"
(cd "$at" && node install.js)
for p in mi mi-config mi-mcp; do cmp "$at/bin/$p" "$work/real/$p"; done
cmp "$at/bin/litemiyu" "$work/real/mi"
cmp "$at/share/mi-agent/tools/web" "$work/real/tools/web"
works "直接是程序"
(cd "$at" && node install.js)     # 再运行一次也没有事
works "再运行一次安装脚本"
echo "npm 的包：装得上、能够运行"
