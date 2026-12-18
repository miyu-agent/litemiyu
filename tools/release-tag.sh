#!/usr/bin/env bash
# 给这个仓库打发版的标签并推上去。推标签会触发发版的工作流（.github/workflows/release.yml），标签推上去以后不能改、不能删，
# 所以打之前把该查的都查一遍，有一项不过就停下，什么都不做。
#
# 用法：tools/release-tag.sh <标签> [--dry-run]
#   例如 tools/release-tag.sh v2026.11.0-rc.3 --dry-run   （只查，不打）
#        tools/release-tag.sh v2026.11.0-rc.3             （查过以后真的打、推）
#
# 查的：
#   一、标签的样子对，和 Cargo.toml 的版本对得上（v<版本> 或者 v<版本>-rc.N）；
#   二、工作区干净，origin 是 GitHub 上的 miyu-agent/litemiyu，取过远端以后 HEAD 就是 origin/main；
#   三、这个标签本地、远端都还没有；预发布的号是接着上一个的；
#   四、CI（.github/workflows/ci.yml）在这个提交上跑完了，而且是绿的。
# 要的工具：git、gh（已经登录，第四项问 GitHub 上 CI 的结果）。
set -euo pipefail

die() { echo "release-tag: 不过：$*" >&2; exit 1; }

repo="miyu-agent/litemiyu"
tag="${1:-}"
mode="${2:-}"
[[ "${tag}" =~ ^v[0-9]{4}\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "用法：tools/release-tag.sh <标签> [--dry-run]，标签是 v<年>.<月>.<序号> 或者带 -rc.N 的"
[ -z "${mode}" ] || [ "${mode}" = "--dry-run" ] || die "第二个参数只能是 --dry-run"

cd "$(git rev-parse --show-toplevel)"

echo "── 一、标签和版本"
version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
case "${tag}" in
  "v${version}") kind="正式版" ;;
  "v${version}-rc."*) kind="预发布版" ;;
  *) die "标签 ${tag} 和 Cargo.toml 的版本 ${version} 对不上（要 v${version} 或者 v${version}-rc.N）。要发新的版本号，先改 Cargo.toml 的 [workspace.package] version、提交、推上 main" ;;
esac
echo "${tag}：${kind}，Cargo.toml 的版本是 ${version}"

echo "── 二、工作区和 origin/main"
[ -z "$(git status --porcelain)" ] || die "工作区有没提交的改动（没进 git 的文件也算）"
url=$(git remote get-url origin 2> /dev/null) || die "没有叫 origin 的远端"
# ssh 的两种写法（scp 式的「用户@主机:路径」和 ssh:// 开头的）、https 的写法都认，末尾的 .git 可有可无。
[[ "${url}" =~ ^(git@github\.com:|ssh://git@github\.com/|https://github\.com/)${repo}(\.git)?$ ]] \
  || die "origin 是 ${url}，不是 GitHub 上的 ${repo}"
git fetch -q --tags origin
commit=$(git rev-parse HEAD)
[ "${commit}" = "$(git rev-parse origin/main)" ] || die "HEAD（${commit}）和 origin/main 不一样：先把要发的提交推上 main，再切到 origin/main"
echo "HEAD 就是 origin/main：${commit}"

echo "── 三、标签还没有"
[ -z "$(git tag -l "${tag}")" ] || die "标签 ${tag} 已经在了。标签不能重打：要再发一次就用下一个号"
[ -z "$(git ls-remote --tags origin "refs/tags/${tag}")" ] || die "远端已经有标签 ${tag}"
if [[ "${tag}" =~ -rc\.([0-9]+)$ ]]; then
  number="${BASH_REMATCH[1]}"
  if [ "${number}" -gt 1 ]; then
    before="v${version}-rc.$((number - 1))"
    [ -n "$(git tag -l "${before}")" ] || die "上一个预发布 ${before} 不存在，号跳了"
  fi
  [ -z "$(git tag -l "v${version}")" ] || die "正式版 v${version} 已经发过了，不能再发它的预发布"
fi
echo "本地、远端都没有 ${tag}"

echo "── 四、CI"
runs=$(gh run list -R "${repo}" --workflow ci.yml --commit "${commit}" --json status,conclusion -q '.[] | "\(.status) \(.conclusion)"')
[ -n "${runs}" ] || die "CI 没有在 ${commit} 上跑过"
grep -qx "completed success" <<< "${runs}" || die "CI 在 ${commit} 上还没有跑完，或者不是绿的（现在是：${runs//$'\n'/；}）。等它跑完、是绿的再打"
echo "CI 在这个提交上是绿的"

if [ "${mode}" = "--dry-run" ]; then
  echo "── 都过了。这是 --dry-run，没有打标签"
  exit 0
fi

echo "── 打标签、推上去"
git tag -a "${tag}" -m "LiteMiyu ${tag#v}"
git push -q origin "${tag}"
echo "── 好了：${tag} 推上去了（${commit}）。发版的工作流已经开始，用下面这条看它的编号："
echo "   gh run list -R ${repo} --workflow release.yml -L 1"
