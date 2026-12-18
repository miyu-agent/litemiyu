#!/usr/bin/env bash
# 等 GitHub Actions 的一趟工作流跑完，印出每个任务的结果。绿的退出码是 0，不是绿的是 1。
# （gh run watch 有时候会提前回来，所以这里自己每 30 秒问一次状态，直到它是 completed。）要的工具：gh（已经登录）。
#
# 用法：tools/release-wait.sh <仓库> <运行编号>
#   例如 tools/release-wait.sh miyu-agent/litemiyu 45027827387
set -euo pipefail

repo="${1:-}"
run="${2:-}"
[[ "${repo}" =~ ^miyu-agent/[a-z-]+$ ]] && [[ "${run}" =~ ^[0-9]+$ ]] \
  || { echo "用法：tools/release-wait.sh <仓库> <运行编号>" >&2; exit 2; }

# 刚触发的一趟，GitHub 要过几秒才查得到（查早了回 404）：头两分钟里查不到的当成还没登记好，接着等；两分钟以后还查不到才算错。
missing=0
while :; do
  if status=$(gh run view "${run}" -R "${repo}" --json status -q .status 2> /dev/null); then
    [ "${status}" = "completed" ] && break
    sleep 30
  else
    missing=$((missing + 1))
    [ "${missing}" -le 12 ] || { echo "release-wait: 两分钟了还查不到 ${repo} 的 ${run} 这一趟" >&2; exit 2; }
    sleep 10
  fi
done
gh run view "${run}" -R "${repo}" --json conclusion,jobs -q '"结果：\(.conclusion)", (.jobs[] | "  \(.name)：\(.conclusion)")'
[ "$(gh run view "${run}" -R "${repo}" --json conclusion -q .conclusion)" = "success" ]
