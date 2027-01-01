#!/bin/bash
# 发版的几步，步骤见 docs/发版.md。工作流和人用的是同一份。
#   tools/release.sh have                      Cargo.toml 里的版本。只写在那一处
#   tools/release.sh version <标签>            标签和 Cargo.toml 的版本对得上，印出版本
#   tools/release.sh stage <版本>              把这棵树的版本改成这个（发布预发布版的机器上用，不提交）
#   tools/release.sh runs <压缩包>             解开，三个程序各运行一次，看印的版本；别的 CPU 的经 qemu-user
#   tools/release.sh sums <目录> <版本>        文件不多不少，写 SHA256SUMS
#   tools/release.sh draft <标签> <目录>       建一个没有说明的草稿；已经有草稿的只换附件，说明不动；已经公开的不动，停下
#   tools/release.sh verify <标签>             下载核对：文件、校验和、构建出处、程序印的版本
#   tools/release.sh made <标签> <文件…>       构建出处：是这个仓库的 release.yml 在这个标签上做的
#   tools/release.sh publish <标签>            公开。说明是空的、附件不是 verify 核对过的那些、版本比现在的旧，就停下
#   tools/release.sh ready <标签>              已经公开，有说明，不比最新的正式版旧。推到软件源以前查
#   tools/release.sh channel <标签> <homebrew|aur|npm> [--publish]     推到一个软件源，等它跑完；不写 --publish 的是演练
#   tools/release.sh wait <仓库> <运行编号>    等一趟工作流跑完，不是绿的以非零退出
set -euo pipefail
export LC_ALL=C      # 文件名的先后到哪台机器上都一样
REPO=miyu-agent/mi
cd "$(dirname "$0")/.."
die() { echo "release.sh：$*" >&2; exit 1; }
have() { sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml; }
# state <标签>：draft、public 或者 none。查询失败的不能当成没有：再建一个，同一个标签就有两个草稿。
state() {
    local said
    if said=$(gh release view "$1" -R "$REPO" --json isDraft --jq 'if .isDraft then "draft" else "public" end' 2>&1); then echo "$said"
    elif [[ $said == *"release not found"* ]]; then echo none
    else die "查询 $1 的发布失败：$said"; fi
}
# told <标签>：有发布说明。
told() { [[ $(gh release view "$1" -R "$REPO" --json body --jq .body) =~ [^[:space:]] ]] || die "$1 的发布说明是空的，请先写好"; }
# newest <标签>：正式版不比现在的 Latest 旧，预发布版不查。查询失败的不能当成还没有 Latest。
newest() {
    [[ $1 != *-rc.* ]] || return 0
    local last
    if last=$(gh release view -R "$REPO" --json tagName --jq .tagName 2>&1); then
        [ "$(printf '%s\n' "$last" "$1" | sort -V | tail -n 1)" = "$1" ] || die "$1 比现在最新的正式版 $last 旧"
    else [[ $last == *"release not found"* ]] || die "查询最新的正式版失败：$last"; fi
}
# whole <目录> <版本>：里面正好是一次发布该有的文件，SHA256SUMS 不算。
whole() {
    diff <(tools/pkg.py names "$2") <(cd "$1" && find . -mindepth 1 -maxdepth 1 ! -name SHA256SUMS -printf '%f\n' | sort) >&2 ||
        die "$1 里的文件和该有的不一样（< 是缺少的，> 是多出来的）"
}

what=${1:-}; [ $# = 0 ] || shift
case $what:$# in
have:0) have ;;
runs:1)
    name=${1##*/}; name=${name%.tar.gz} work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
    tar -xzf "$1" -C "$work"
    v=${name#mi-agent-}; v=${v%-*-*} cpu=${name##*-} q=()
    # Mac 上的 aarch64 叫 arm64。
    [[ $name == *-macos-* || $cpu = "$(uname -m)" ]] || q=("qemu-$cpu")
    run() { local p=$1; shift; env -i PATH="$PATH" HOME="$work" ${q[@]+"${q[@]}"} "$work/$name/$p" "$@"; }
    for want in "mi $v|mi" "mi $v|litemiyu" "mi-config $v|mi-config"; do
        got=$(run "${want#*|}" --version); [ "$got" = "${want%|*}" ] || die "$name 的 ${want#*|} 印的是 $got"
    done
    run mi --help > /dev/null
    run mi-mcp mcp --help > /dev/null
    echo "$name：能够运行" ;;
version:1)
    v=${1#v}
    [ "v$v" = "$1" ] || die "标签 $1 应当是 v<版本>"
    tools/pkg.py names "$v" > /dev/null
    [ "${v%-rc.*}" = "$(have)" ] || die "标签是 $1，Cargo.toml 里是 $(have)"
    echo "$v" ;;
stage:1)
    tools/pkg.py names "$1" > /dev/null
    [ "$1" != "$(have)" ] || exit 0
    # 两种 sed（GNU、macOS）都认 -i 后面紧跟后缀。
    sed -i.was '/^\[workspace\.package\]/,/^\[/s/^version = ".*"$/version = "'"$1"'"/' Cargo.toml
    rm Cargo.toml.was
    [ "$(have)" = "$1" ] || die "版本没有改成 $1"
    cargo update --workspace --quiet ;;   # Cargo.lock 里自己的版本跟着改
sums:2)
    whole "$1" "$2"
    (cd "$1" && rm -f SHA256SUMS && sha256sum -- * > .sums && mv .sums SHA256SUMS && cat SHA256SUMS) ;;
draft:2)
    tag=$1 dir=$2
    whole "$dir" "${tag#v}"
    (cd "$dir" && sha256sum -c --quiet --strict SHA256SUMS) || die "校验和不一致"
    pre=(); [[ $tag != *-rc.* ]] || pre=(--prerelease)
    case $(state "$tag") in
    public) die "$tag 已经公开，不能再改" ;;
    draft) gh release upload "$tag" -R "$REPO" --clobber "$dir"/* ;;
    none) gh release create "$tag" -R "$REPO" --draft --verify-tag --title "mi $tag" --notes '' "${pre[@]}" "$dir"/* ;;
    *) exit 1 ;;
    esac ;;
verify:1)
    tag=$1 v=${1#v} dir=target/release/$1
    rm -f "$dir.sums"
    mkdir -p "$dir"; find "$dir" -mindepth 1 -maxdepth 1 -type f -delete
    gh release download "$tag" -R "$REPO" -D "$dir"
    whole "$dir" "$v"
    diff <(cd "$dir" && sed 's/^[0-9a-f]*  //' SHA256SUMS) <(tools/pkg.py names "$v") >&2 || die "SHA256SUMS 里的文件不全"
    (cd "$dir" && sha256sum -c --quiet --strict SHA256SUMS) || die "校验和不一致"
    tools/release.sh made "$tag" "$dir"/*
    tools/release.sh runs "$dir/mi-agent-$v-linux-$(uname -m).tar.gz"
    (cd "$dir" && sha256sum -- *) > "$dir.sums"     # publish 照它核对：公开的就是这一份
    echo "$tag：文件、校验和、构建出处都对，放在 $dir" ;;
made:*)
    [ $# -ge 2 ] || die "要写标签和文件"
    tag=$1; shift
    for f; do
        gh attestation verify "$f" -R "$REPO" --signer-workflow "$REPO/.github/workflows/release.yml" --source-ref "refs/tags/$tag" > /dev/null || die "$f 的构建出处没有通过"
    done ;;
publish:1)
    tag=$1
    [ "$(state "$tag")" = draft ] || die "$tag 没有草稿，或者已经公开"
    told "$tag"
    newest "$tag"
    [ -s "target/release/$tag.sums" ] || die "请先运行 tools/release.sh verify $tag"
    now=$(gh release view "$tag" -R "$REPO" --json assets --jq '.assets[] | "\(.digest | ltrimstr("sha256:"))  \(.name)"') || die "查询 $tag 的附件失败"
    diff <(sort "target/release/$tag.sums") <(sort <<< "$now") >&2 ||
        die "草稿里的附件和核对过的不一样，请重新运行 tools/release.sh verify $tag"
    if [[ $tag == *-rc.* ]]; then gh release edit "$tag" -R "$REPO" --verify-tag --draft=false --prerelease
    else gh release edit "$tag" -R "$REPO" --verify-tag --draft=false --prerelease=false --latest; fi ;;
ready:1)
    [ "$(state "$1")" = public ] || die "$1 还没有公开"
    told "$1"
    newest "$1" ;;
channel:2 | channel:3)
    dry=true
    if [ $# = 3 ]; then [ "$3" = --publish ] || die "第三个参数只能是 --publish"; dry=false; fi
    case $2 in
    homebrew) at=miyu-agent/homebrew-tap flow=mi-agent.yml ;;
    aur) at=miyu-agent/packaging flow=aur.yml ;;
    npm) at=$REPO flow=npm.yml ;;
    *) die "没有 $2 这个软件源" ;;
    esac
    # 只有 npm 有单独的预发布渠道，另外两个推上去就是给所有人更新。
    [[ $dry = true || $2 = npm || $1 != *-rc.* ]] || die "$1 是预发布版，只能推到 npm"
    tools/release.sh ready "$1"
    said=$(gh workflow run "$flow" -R "$at" -f "tag=$1" -f "dry_run=$dry" 2>&1) || die "没有启动：$said"
    url=$(grep -o 'https://github.com/[^ ]*/actions/runs/[0-9]*' <<< "$said" | tail -n 1) || true
    [ -n "$url" ] || die "已经启动，但是没有得到这一趟的地址，请到 https://github.com/$at/actions 查看"
    echo "$url"
    tools/release.sh wait "$at" "${url##*/}" ;;
wait:2)
    # 刚启动的，几秒以后才查得到。
    for ((miss = 0; ; )); do
        if s=$(gh run view "$2" -R "$1" --json status --jq .status 2> /dev/null); then
            [ "$s" != completed ] || break
            sleep 30
        else
            miss=$((miss + 1)); [ $miss -le 12 ] || die "查不到 $1 的 $2"
            sleep 10
        fi
    done
    gh run view "$2" -R "$1" --json conclusion,jobs --jq '"结果：\(.conclusion)", (.jobs[] | "  \(.name)：\(.conclusion)")'
    [ "$(gh run view "$2" -R "$1" --json conclusion --jq .conclusion)" = success ] ;;
*) sed -n '2,/^set /s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
