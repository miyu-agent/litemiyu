#!/usr/bin/env bash
# 把一次已经公开的发布推到三个软件源：Homebrew（miyu-agent/homebrew-tap）、AUR（litemiyu-bin）、npm（litemiyu）。
# 做法是触发三个工作流、等它们跑完、印结果：Homebrew 的在 homebrew-tap 仓库，AUR 的在 packaging 仓库，npm 的在这个仓库
# 自己身上（npm 用可信发布，不用密钥，认的就是这个仓库里的 .github/workflows/npm.yml）。三个工作流自己会先核对压缩包的哈希和
# 构建出处证明、真装一遍，不过就不推。要的工具：gh（已经登录，有触发这三个仓库的工作流的权限）。
#
# 用法：tools/release-channels.sh <标签> --dry-run   只演练，不往外推（改过模板、工作流以后先跑这个）
#       tools/release-channels.sh <标签> --publish   真的推
#   可以在后面加要做的那几个，不加就是三个都做：homebrew aur npm
#   例如 tools/release-channels.sh v2026.11.0 --publish npm
#
# 前提：这个标签的 Release 已经公开（草稿下载不到）。同一个版本可以重复跑：已经推过的那一处不会再推一遍。
set -euo pipefail

die() { echo "release-channels: $*" >&2; exit 1; }

tag="${1:-}"
mode="${2:-}"
[[ "${tag}" =~ ^v[0-9]{4}\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "用法：tools/release-channels.sh <标签> --dry-run|--publish [homebrew] [aur] [npm]"
case "${mode}" in
  --dry-run) dry=true ;;
  --publish) dry=false ;;
  *) die "第二个参数要写 --dry-run 或者 --publish" ;;
esac
shift 2
channels=("$@")
[ ${#channels[@]} -gt 0 ] || channels=(homebrew aur npm)

cd "$(git rev-parse --show-toplevel)"
draft=$(gh release view "${tag}" -R miyu-agent/litemiyu --json isDraft -q .isDraft 2> /dev/null) || die "没有 ${tag} 这个 Release"
[ "${draft}" = "false" ] || die "${tag} 的 Release 还是草稿：先公开它"

failed=()
for channel in "${channels[@]}"; do
  case "${channel}" in
    homebrew) repo="miyu-agent/homebrew-tap"; workflow="litemiyu.yml" ;;
    aur) repo="miyu-agent/packaging"; workflow="aur.yml" ;;
    npm) repo="miyu-agent/litemiyu"; workflow="npm.yml" ;;
    *) die "不认识 ${channel}：只有 homebrew、aur、npm" ;;
  esac
  echo "── ${channel}：触发 ${repo} 的 ${workflow}（标签 ${tag}，演练=${dry}）"
  url=$(gh workflow run "${workflow}" -R "${repo}" -f "tag=${tag}" -f "dry_run=${dry}" | grep -o 'https://github.com/[^ ]*/actions/runs/[0-9]*' | tail -n 1)
  [ -n "${url}" ] || die "触发了，但是没有拿到这一趟的地址：到 https://github.com/${repo}/actions 看"
  echo "${url}"
  if tools/release-wait.sh "${repo}" "${url##*/}"; then
    echo "${channel}：过"
  else
    echo "${channel}：没过，日志：gh run view ${url##*/} -R ${repo} --log-failed"
    failed+=("${channel}")
  fi
done

if [ ${#failed[@]} -gt 0 ]; then
  die "没过的：${failed[*]}。别的已经做完，修好以后只重跑没过的那几个"
fi
echo "── 都过了（演练=${dry}）"
