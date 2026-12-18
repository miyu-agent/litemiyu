#!/usr/bin/env bash
# 核对一次发布（草稿或者已经公开的都行）：文件齐不齐、校验和、构建出处证明、程序印的版本；加 --install 的另在容器里把
# 三种系统包各真装一遍。任何一项不过就停下并说明是哪一项。
#
# 用法：tools/release-verify.sh <标签> [--install] [--from <目录>]
#   例如 tools/release-verify.sh v2026.11.0-rc.2 --install
#   --from <目录>：不从 GitHub 下载，核对本机这个目录里的文件（发版以前在本机演练：`cargo xtask dist`、`pkg` 出的文件加一份
#   自己写的 SHA256SUMS）。这时跳过构建出处证明那一项（本机出的文件没有），别的照常。
#
# 要的工具：gh（已经登录，看得到这个仓库的 Release 草稿；--from 时不要）、sha256sum、tar；--install 另要 docker（或者 podman）和这四个镜像：
#   debian:trixie、ubuntu:24.04、fedora:latest、archlinux:latest（本机没有的会去拉）。容器不开特权、不联网，用完删掉。
# 下载的文件放在 target/release-verify/<标签>/，已经在的先删掉里面的旧文件再下（--from 的拷进来）。
#
# 要的文件：六个压缩包、Linux 三个架构各一个 deb、rpm、pacman 的包和 SHA256SUMS，一共十六个文件、SHA256SUMS 十五行；工作区里
# 有迁移工具（crates/lm2-migrate）的另要它的四个压缩包（litemiyu-migrate-<版本>-<平台>.tar.gz），一共二十个文件、十九行。
set -euo pipefail

die() { echo "release-verify: 不过：$*" >&2; exit 1; }

repo="miyu-agent/litemiyu"
tag="${1:-}"
shift || true
install=""
from=""
while [ $# -gt 0 ]; do
  case "$1" in
    --install) install=--install; shift ;;
    --from) [ $# -ge 2 ] || die "--from 后面要写目录"; from=$(realpath "$2"); shift 2 ;;
    *) die "不认识的参数：$1（用法：tools/release-verify.sh <标签> [--install] [--from <目录>]）" ;;
  esac
done
[[ "${tag}" =~ ^v[0-9]{4}\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "用法：tools/release-verify.sh <标签> [--install] [--from <目录>]，标签是 v<年>.<月>.<序号> 或者带 -rc.N 的"

cd "$(git rev-parse --show-toplevel)"
engine=""
if [ -n "${install}" ]; then
  if command -v docker > /dev/null; then engine=docker; elif command -v podman > /dev/null; then engine=podman; else die "--install 要 docker 或者 podman"; fi
fi
version="${tag#v}"
pkgver="${version/-rc./rc}"
dir="target/release-verify/${tag}"
mkdir -p "${dir}"
find "${dir}" -mindepth 1 -maxdepth 1 -type f -delete

wanted=$({ printf '%s\n' \
  "SHA256SUMS" \
  "litemiyu-${version}-android-aarch64.tar.gz" \
  "litemiyu-${version}-android-x86_64.tar.gz" \
  "litemiyu-${pkgver}-1-aarch64.pkg.tar.zst" \
  "litemiyu-${pkgver}-1-loong64.pkg.tar.zst" \
  "litemiyu-${pkgver}-1-x86_64.pkg.tar.zst" \
  "litemiyu-${version}-1.aarch64.rpm" \
  "litemiyu-${version}-1.loongarch64.rpm" \
  "litemiyu-${version}-1.x86_64.rpm" \
  "litemiyu-${version}-linux-aarch64.tar.gz" \
  "litemiyu-${version}-linux-loongarch64.tar.gz" \
  "litemiyu-${version}-linux-x86_64.tar.gz" \
  "litemiyu-${version}-macos-aarch64.tar.gz" \
  "litemiyu_${version}-1_amd64.deb" \
  "litemiyu_${version}-1_arm64.deb" \
  "litemiyu_${version}-1_loong64.deb"; if [ -f crates/lm2-migrate/Cargo.toml ]; then
    for platform in linux-aarch64 linux-loongarch64 linux-x86_64 macos-aarch64; do echo "litemiyu-migrate-${version}-${platform}.tar.gz"; done
  fi; } | LC_ALL=C sort)
count=$(wc -l <<< "${wanted}")

if [ -n "${from}" ]; then
  echo "── 一、拷 ${from} 里的文件（本机演练，不下载）"
  while read -r file; do
    if [ -f "${from}/${file}" ]; then cp "${from}/${file}" "${dir}/"; fi
  done <<< "${wanted}"
else
  echo "── 一、下载 ${tag} 的文件"
  gh release download "${tag}" -R "${repo}" -D "${dir}"
fi
got=$(find "${dir}" -mindepth 1 -maxdepth 1 -type f -printf '%f\n' | LC_ALL=C sort)
if [ "${got}" != "${wanted}" ]; then
  diff <(echo "${wanted}") <(echo "${got}") >&2 || true
  die "文件和该有的 ${count} 个不一样（上面 < 是该有而没有的，> 是多出来的）"
fi
echo "${count} 个文件都在"

echo "── 二、校验和"
[ "$(wc -l < "${dir}/SHA256SUMS")" -eq $((count - 1)) ] || die "SHA256SUMS 不是 $((count - 1)) 行"
(cd "${dir}" && sha256sum -c --strict SHA256SUMS) || die "校验和对不上"

echo "── 三、构建出处证明"
if [ -n "${from}" ]; then
  echo "本机演练（--from）：本机出的文件没有构建出处证明，跳过"
else
  while read -r file; do
    gh attestation verify "${dir}/${file}" -R "${repo}" > /dev/null 2>&1 || die "${file} 的构建出处证明没有通过"
    echo "${file}：过"
  done <<< "${wanted}"
fi

echo "── 四、程序印的版本"
program_hash=$(tar -xzOf "${dir}/litemiyu-${version}-linux-x86_64.tar.gz" "litemiyu-${version}-linux-x86_64/litemiyu" | sha256sum | cut -d' ' -f1)
if [ "$(uname -s)-$(uname -m)" = "Linux-x86_64" ]; then
  rm -rf "${dir}/unpacked"
  mkdir -p "${dir}/unpacked"
  tar -xzf "${dir}/litemiyu-${version}-linux-x86_64.tar.gz" -C "${dir}/unpacked"
  printed=$("${dir}/unpacked/litemiyu-${version}-linux-x86_64/litemiyu" --version)
  echo "${printed}"
  [ "${printed}" = "litemiyu ${version}" ] || die "程序印的是「${printed}」，应该是「litemiyu ${version}」"
  if [ -f "${dir}/litemiyu-migrate-${version}-linux-x86_64.tar.gz" ]; then
    tar -xzf "${dir}/litemiyu-migrate-${version}-linux-x86_64.tar.gz" -C "${dir}/unpacked"
    printed=$("${dir}/unpacked/litemiyu-migrate-${version}-linux-x86_64/litemiyu-migrate" --version)
    echo "${printed}"
    [ "${printed}" = "litemiyu-migrate ${version}" ] || die "迁移工具印的是「${printed}」，应该是「litemiyu-migrate ${version}」"
  fi
else
  echo "这台机器不是 Linux x86_64，没有跑程序"
fi

# CT-10：随程序装的工具 web 随主程序的六个压缩包发，在程序旁边（tools/web，程序照自己的位置认它）：
# 每个压缩包里都有、能执行，六份一字不差。
echo "── 四之二、压缩包里随程序装的工具 web"
sums=""
for platform in android-aarch64 android-x86_64 linux-aarch64 linux-loongarch64 linux-x86_64 macos-aarch64; do
  n="litemiyu-${version}-${platform}"
  mode=$(tar -tvzf "${dir}/${n}.tar.gz" "${n}/tools/web" | cut -c1-10) || die "${n}.tar.gz 里没有 tools/web"
  [ "${mode}" = "-rwxr-xr-x" ] || die "${n}.tar.gz 里的 tools/web 权限是 ${mode}，应该是 -rwxr-xr-x"
  s=$(tar -xzOf "${dir}/${n}.tar.gz" "${n}/tools/web" | sha256sum | cut -d' ' -f1) || die "${n}.tar.gz 里没有 tools/web"
  sums="${sums}${s}"$'\n'
done
[ "$(printf '%s' "${sums}" | sort -u | wc -l)" = 1 ] || die "六个压缩包里的 tools/web 不一样"
echo "tools/web：六个压缩包里都有、能执行，一样"

if [ "${install}" = "--install" ]; then
  echo "── 五、在容器里真装三种系统包（x86_64）"
  assets=$(realpath "${dir}")
  run() { "${engine}" run --rm --network none -e WANT="${program_hash}" -e VERSION="${version}" -v "${assets}:/a:ro" "$@"; }
  # 装上以后：印的版本对，装上的程序和压缩包里的一字不差，随程序装的工具 web 在 /usr/share/litemiyu/tools/web、能执行
  # （程序照 /usr/bin 旁边的 ../share/litemiyu/tools 认它），litemiyu tool list 列得出它；卸掉以后两样都不在。
  # shellcheck disable=SC2016
  check='printed=$(litemiyu --version); echo "$printed"; [ "$printed" = "litemiyu ${VERSION}" ]; [ "$(sha256sum /usr/bin/litemiyu | cut -d" " -f1)" = "$WANT" ]; echo "装上的程序和压缩包里的一样"; [ -f /usr/share/litemiyu/tools/web ] && [ -x /usr/share/litemiyu/tools/web ]; echo "工具 web 在 /usr/share/litemiyu/tools/web，能执行"'
  gone='[ ! -e /usr/bin/litemiyu ]; [ ! -e /usr/share/litemiyu ]; echo "卸干净了"'
  for image in debian:trixie ubuntu:24.04; do
    echo "· deb（${image}）"
    run "${image}" bash -euo pipefail -c "dpkg -i /a/litemiyu_${version}-1_amd64.deb > /dev/null; ${check}; dpkg -r litemiyu > /dev/null; ${gone}" \
      || die "deb 在 ${image} 里没有装成"
  done
  echo "· rpm（fedora:latest）"
  run fedora:latest bash -euo pipefail -c "rpm -i /a/litemiyu-${version}-1.x86_64.rpm; ${check}; rpm -V litemiyu; rpm -e litemiyu; ${gone}" \
    || die "rpm 在 fedora:latest 里没有装成"
  echo "· Arch 的包（archlinux:latest）"
  run archlinux:latest bash -euo pipefail -c "pacman -U --noconfirm /a/litemiyu-${pkgver}-1-x86_64.pkg.tar.zst > /dev/null; ${check}; pacman -Qkk litemiyu; pacman -R --noconfirm litemiyu > /dev/null; ${gone}" \
    || die "Arch 的包在 archlinux:latest 里没有装成"
fi

echo "── 全部通过：${tag}（文件在 ${dir}/）"
