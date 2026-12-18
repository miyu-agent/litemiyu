#!/usr/bin/env bash
# 量一次发布里 Linux x86_64 那个程序的红线（量尺是 bench/redlines.py，各条红线的定义写在它开头），印出表，写下发布说明要的几个数。
# 先跑过 tools/release-verify.sh <标签>（它把压缩包下载、解开在 target/release-verify/<标签>/unpacked/ 里）。
#
# 用法：tools/release-measure.sh <标签> [--full]
#   不加 --full：量第 1、2、3、6、8 条（几分钟）；加了另跑拟真剧本，量第 7～11 条（再多十几分钟，第 10 条要装好的旧发行版
#   /usr/bin/litemiyu 来比，见 bench/redlines.py 的 --release）。
#
# 量尺照项目主人那台机器的条件定（程序原地起、套 systemd-run 的 scope、不许换出），要在 Linux x86_64 上、有用户的 systemd 会话。
# 量之前、量之后各读一次负载（/proc/loadavg 的第一个数），高于 2 的印一句提醒：内存的几条不太受影响，CPU 那一条（第 10 条）受影响。
#
# 判法还没定（2026-11-27：发布照旧版的线判、还是照新的九条判，等项目主人定）：这里照 redlines.py 的
# 新线印「过」「超」，**不因为超了就退出码非零**；量成了就把数写进 target/release-verify/<标签>/measured.txt，写发布说明的脚本读它。
#
# 退出码：0 量成了；1 量尺没跑成。
set -euo pipefail

die() { echo "release-measure: $*" >&2; exit 1; }

tag="${1:-}"
full="${2:-}"
[[ "${tag}" =~ ^v[0-9]{4}\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "用法：tools/release-measure.sh <标签> [--full]"
[ -z "${full}" ] || [ "${full}" = "--full" ] || die "第二个参数只能是 --full"
[ "$(uname -s)-$(uname -m)" = "Linux-x86_64" ] || die "只能在 Linux x86_64 上量"

cd "$(git rev-parse --show-toplevel)"
version="${tag#v}"
dir="target/release-verify/${tag}"
program="${dir}/unpacked/litemiyu-${version}-linux-x86_64/litemiyu"
[ -x "${program}" ] || die "没有 ${program}：先跑 tools/release-verify.sh ${tag}"

before=$(cut -d' ' -f1 /proc/loadavg)
echo "量之前的负载：${before}"
skip=(--skip-realuse)
[ "${full}" = "--full" ] && skip=()
# redlines.py 有一条超了线时退出码是 1：这里照样往下走（判法没定，见开头），只有没写出 JSON 才算量尺没跑成。
python3 -I bench/redlines.py "${program}" "${skip[@]}" --json "${dir}/redlines.json" || true
[ -s "${dir}/redlines.json" ] || die "量尺没有跑成：单独跑 python3 -I bench/redlines.py ${program} --skip-realuse 看它说什么"
after=$(cut -d' ' -f1 /proc/loadavg)
echo "量之后的负载：${after}"

python3 -I - "${dir}/redlines.json" "${before}" "${after}" "${dir}/measured.txt" <<'PY'
import json
import sys

got = json.load(open(sys.argv[1]))
if max(float(sys.argv[2]), float(sys.argv[3])) > 2.0:
    print("提醒：量的时候这台机器的负载高于 2，CPU 那一条（第 10 条）不太准；内存的几条照旧作数。")


def megabytes(kb):
    return f"{kb / 1024:.1f} MB"


# 写发布说明的脚本（tools/release-notes.py）读这个文件：程序文件（第 6 条）、空闲（第 1 条，RSS）、说一句以后闲下来（第 2 条，RSS）。
# 启动时间（第 4 条）只在机器闲的时候量的才作数，这里不量（2026-11-25 项目主人：不用每次发布都在机器闲时量启动）。
lines = [f"file={megabytes(got['6'])}", f"idle={megabytes(got['1'])}", f"talked={megabytes(got['2'])}"]
with open(sys.argv[4], "w", encoding="utf-8") as out:
    out.write("\n".join(lines) + "\n")
print(f"量到的数写在 {sys.argv[4]}（表在上面，「超」的几条照实印着，判法等项目主人定）")
PY
