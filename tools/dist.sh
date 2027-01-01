#!/bin/sh
# 出一个发行包：tools/dist.sh <目标> <版本> <输出目录>。编的办法在 build-min.sh，要的东西也写在那里；打包另要 GNU tar（macOS 上叫 gtar）和 gzip。
# 得到 <输出目录>/mi-agent-<版本>-<平台>.tar.gz，最后印它的 SHA-256 和大小。install.sh 照这个名字下载，照里面的位置安装：
#   mi-agent-<版本>-<平台>/
#     mi  mi-config  mi-mcp                             三个程序，要在同一个目录里
#     litemiyu -> mi                                    以前的命令
#     tools/web                                         程序在自己旁边的 tools/ 里找它
#     LICENSE  THIRD-PARTY-LICENSES.txt  core/LICENSE   许可，第三方许可里写着 core/LICENSE 的位置
# 版本要和 Cargo.toml 里的一样：程序照那里回答 --version。
# 同一份源码在同一台机器的同一个目录里编，出来的包每次都一样：文件照名字排，时间、属主都写 0，权限写明。
set -eu
export LC_ALL=C
usage() {
    echo "用法：tools/dist.sh <目标> <版本> <输出目录>
目标：x86_64-unknown-linux-musl aarch64-unknown-linux-musl loongarch64-unknown-linux-musl riscv64gc-unknown-linux-musl
      aarch64-linux-android x86_64-linux-android aarch64-apple-darwin（在 Mac 上）" >&2
    exit 2
}
die() { echo "dist.sh：$*" >&2; exit 1; }
[ $# = 3 ] || usage
target=$1 version=$2 tar=tar
case $target in
x86_64-unknown-linux-musl) platform=linux-x86_64 ;;
aarch64-unknown-linux-musl) platform=linux-aarch64 ;;
loongarch64-unknown-linux-musl) platform=linux-loongarch64 ;;
riscv64gc-unknown-linux-musl) platform=linux-riscv64 ;;
aarch64-linux-android) platform=android-aarch64 ;;
x86_64-linux-android) platform=android-x86_64 ;;
aarch64-apple-darwin) platform=macos-aarch64 tar=gtar ;;
*) usage ;;
esac
command -v "$tar" > /dev/null || die "要有 GNU tar，命令是 $tar"
case $platform in macos-*) ;; *) for c in readelf size; do command -v $c > /dev/null || die "要有 binutils 的 $c"; done ;; esac
mkdir -p "$3"; out=$(cd "$3" && pwd)
cd "$(dirname "$0")/.."
have=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ "$version" = "$have" ] || die "版本是 $version，Cargo.toml 里是 $have，请先改成一样的"

name=mi-agent-$version-$platform
# 没有做成的，不留下以前的同名的包。
rm -f "$out/$name.tar.gz"
# 超过上限的只在标准输出里说一声，编译照样算成功：那样的不出包。
said=$(TARGET=$target tools/build-min.sh --locked)
printf '%s\n' "$said"
case $said in *超过了上限*) die "程序超过了上限，没有打包" ;; esac
from=${CARGO_TARGET_DIR:-target}/$target/release

work=$(mktemp -d "$out/.dist.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
top=$work/$name
install -d -m 755 "$top" "$top/core" "$top/tools"
install -m 755 "$from/mi" "$from/mi-config" "$from/mi-mcp" "$top/"
ln -s mi "$top/litemiyu"
install -m 755 assets/tools/web "$top/tools/"
install -m 644 LICENSE THIRD-PARTY-LICENSES.txt "$top/"
install -m 644 core/LICENSE "$top/core/"

# 编的这台机器上的位置不能带出去。
for at in "$PWD" "${CARGO_HOME:-$HOME/.cargo}" "$(rustc --print sysroot)"; do
    for p in mi mi-config mi-mcp; do
        ! grep -qF "$at" "$top/$p" || die "$p 里写着这台机器上的位置 $at"
    done
done
# Linux 的要在任何发行版上都能运行：不要动态链接器。少写一个参数就会编成要的。
case $platform in linux-*)
    for p in mi mi-config mi-mcp; do
        ! readelf -lW "$top/$p" | grep -q INTERP || die "$p 不是静态链接的"
    done ;;
esac

unset TAR_OPTIONS GZIP
"$tar" --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 --format=gnu -C "$work" -cf "$work/tar" "$name"
gzip -n -9 "$work/tar"
mv "$work/tar.gz" "$out/$name.tar.gz"
chmod 644 "$out/$name.tar.gz"
cd "$out"
if command -v sha256sum > /dev/null; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi
ls -l "$name.tar.gz"
