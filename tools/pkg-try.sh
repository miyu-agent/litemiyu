#!/bin/bash
# 在容器里真的装一遍系统包（x86-64）：tools/pkg-try.sh <放着一次发布的目录> <版本> [<放着旧版那几个包的目录> <旧版的版本>]
# 每一种：新装，运行三个程序，和压缩包里的比，让程序列出 web，卸载，不留东西。写了旧版的，先装旧版，造一点旧数据，升级，看程序提示迁移。旧版的包叫 litemiyu 的，新包要换掉它。
# 要 docker 或者 podman。容器不联网、没有特权，用完删掉，只读地看到这几个目录。镜像本机没有的会去拉。
set -euo pipefail
dir=$(realpath "$1") v=$2 old=${3:+$(realpath "$3")} was=${4:-}
cd "$(dirname "$0")/.."
engine=$(command -v docker || command -v podman) || { echo "要有 docker 或者 podman" >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
tar -xzf "$dir/mi-agent-$v-linux-x86_64.tar.gz" -C "$work" --strip-components=1
cat > "$work/try.sh" <<'IN'
set -eu
die() { echo "不过：$*"; exit 1; }
case $KIND in
deb) add() { dpkg -i "$1" > /dev/null; }; del() { dpkg -r mi-agent > /dev/null; }; sure() { [ -z "$(dpkg -V mi-agent)" ]; } ;;
rpm) # 包没有签名，新的 rpm 不肯直接装，dnf 装本地的文件只说一声
    add() { dnf install -yq --disablerepo='*' "$1" > /dev/null 2>&1; }; del() { dnf remove -yq mi-agent > /dev/null; }; sure() { rpm -V mi-agent; } ;;
pacman) # 4：和装着的包冲突的，卸掉那一个
    add() { pacman -U --noconfirm --ask 4 "$1" > /dev/null; }; del() { pacman -R --noconfirm mi-agent-bin > /dev/null; }; sure() { pacman -Qkk mi-agent-bin > /dev/null; } ;;
esac
rm -f /etc/dpkg/dpkg.cfg.d/excludes     # Ubuntu 的镜像不装 /usr/share/doc，核对时就缺
export HOME=/tmp/home; mkdir -p $HOME
same() { [ "$(sha256sum < "$1")" = "$(sha256sum < "$2")" ]; }     # 有的镜像里没有 cmp
whole() {
    for p in mi mi-config mi-mcp litemiyu; do same /usr/bin/$p /new/$p || die "$p 和压缩包里的不一样"; done
    same /usr/share/mi-agent/tools/web /new/tools/web && [ -x /usr/share/mi-agent/tools/web ] || die "web 不对"
    for c in mi litemiyu; do [ "$($c --version)" = "mi $V" ] || die "$c 印的版本是 $($c --version)"; done
    [ "$(mi config --version)" = "mi-config $V" ] || die "配置程序不对"
    mi mcp --help > /dev/null || die "mi mcp 无法运行"
    mi tool list | grep -q '^web:' || die "没有列出 web"
    sure || die "包管理器核对不过"
}
left() { find /usr \( -name '*litemiyu*' -o -name '*mi-agent*' -o -path '/usr/bin/mi' -o -path '/usr/bin/mi-*' \) 2>/dev/null; }
gone() { [ -z "$(left)" ] || die "没有卸载干净：$(left)"; }
add "/a/$NEW"; whole; del; gone
if [ -n "$OLD" ]; then
    add "/o/$OLD"; case $(litemiyu --version) in "litemiyu $WAS" | "mi $WAS") ;; *) false ;; esac || die "旧版没有装上"
    mkdir -p $HOME/.config/litemiyu $HOME/.local/share/litemiyu/sessions
    echo '# old' > $HOME/.config/litemiyu/config.toml
    add "/a/$NEW"; whole
    said=$(mi ask hello 2>&1 < /dev/null || true)
    case $said in *migrate*) ;; *) die "升级以后没有提示迁移：$said" ;; esac
    [ -f $HOME/.config/litemiyu/config.toml ] || die "旧的配置没有了"
    del; gone
fi
IN
one() { # one <镜像> <哪一种> <新包> <旧包>
    [ -z "$old" ] || [ -f "$old/$4" ] || { echo "$old 里没有 $4" >&2; exit 1; }
    "$engine" run --rm --network none --cap-drop ALL --cap-add CHOWN --cap-add DAC_OVERRIDE --cap-add FOWNER --cap-add SETUID --cap-add SETGID --cap-add SYS_CHROOT \
        -v "$dir:/a:ro" -v "$work:/new:ro" ${old:+-v "$old:/o:ro"} -e LANG=C.UTF-8 -e KIND="$2" -e V="$v" -e WAS="$was" -e NEW="$3" -e OLD="${old:+$4}" "$1" bash /new/try.sh ||
        { echo "$1 里的 $2 包：没有通过" >&2; exit 1; }
    echo "$1 里的 $2 包：过${old:+，从 $was 升级也过}"
}
# 2026.12.3 及以前的包叫 litemiyu。
name=mi-agent; [ ! -f "$old/litemiyu_$was-1_amd64.deb" ] || name=litemiyu
pac() { echo "${1/-rc./rc}"; }
for image in debian:12 ubuntu:22.04 ubuntu:26.04; do one $image deb "mi-agent_$v-1_amd64.deb" "${name}_$was-1_amd64.deb"; done
one fedora:latest rpm "mi-agent-$v-1.x86_64.rpm" "$name-$was-1.x86_64.rpm"
one archlinux:latest pacman "mi-agent-bin-$(pac "$v")-1-x86_64.pkg.tar.zst" "${name/%agent/agent-bin}-$(pac "$was")-1-x86_64.pkg.tar.zst"
