#!/bin/sh
# 量鹈鹕场景：真模型，最小构建的 mi ask。每 50 ms 读一次 /proc/<pid>/status 的 VmHWM，顺手留下最后一份
# smaps 和 stat；结束后打印峰值、体积、smaps 按映射的汇总、CPU 时间、poll 醒来的次数。
#
# 用法：timeout 900 tools/measure.sh [次数=3] [strace]
#   第二个参数写 strace 时，改成在 strace -c -e trace=poll 下面跑一次，只看 poll 的次数。
#   第二个参数写 tui 时量全屏界面（伪终端里跑，见 tools/measure-tui.py）；写 tui-fake 时用假模型量界面的空闲唤醒、
#   长输出命令和流式回答期间的 CPU 和帧数（不要密钥，要 MI_AGENT_TEST_TMP）。
#   MI_AGENT_MAX_REQUESTS（默认 6）：模型的请求数到了这么多还没完，就发 SIGINT 打断（省请求额度；照实印出来）。
# 环境：MI_AGENT_HOME（数据目录，配置在它的 config/ 里）、MI_AGENT_WORK（模型干活的目录）、MI_AGENT_KEY_FILE（里面有一行 key = "…" 的文件）、
#       MI_AGENT_MEASURE_DIR（放中间文件的目录）。密钥只进环境变量。
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=${MI_AGENT_BIN:-$ROOT/target/x86_64-unknown-linux-musl/release/mi}
case ${2:-} in
    tui) exec python3 "$ROOT/tools/measure-tui.py" "$BIN" "${1:-3}" ;;
    tui-fake) exec python3 "$ROOT/tools/measure-tui.py" "$BIN" fake ;;
esac
: "${MI_AGENT_HOME:?}" "${MI_AGENT_WORK:?}" "${MI_AGENT_KEY_FILE:?}" "${MI_AGENT_MEASURE_DIR:?}"
N=${1:-3}
MODE=${2:-}
MAXREQ=${MI_AGENT_MAX_REQUESTS:-6}
PROMPT="绘制一张鹈鹕骑自行车的SVG，保存到 $MI_AGENT_WORK/pelican.svg"
MI_AGENT_KEY=$(sed -n 's/^key *= *"\(.*\)"/\1/p' "$MI_AGENT_KEY_FILE")
[ -n "$MI_AGENT_KEY" ] || { echo "no key" >&2; exit 2; }
export MI_AGENT_KEY MI_AGENT_HOME MI_AGENT_STATS=1
mkdir -p "$MI_AGENT_MEASURE_DIR"
cd "$MI_AGENT_WORK" || exit 2
TICK=$(getconf CLK_TCK)
echo "binary: $(stat -c %s "$BIN") bytes  ($BIN)"

if [ "$MODE" = strace ]; then
    rm -f "$MI_AGENT_WORK/pelican.svg"
    strace -f -c -e trace=poll -o "$MI_AGENT_MEASURE_DIR/strace.txt" "$BIN" ask --format jsonl "$PROMPT" > "$MI_AGENT_MEASURE_DIR/strace.out" 2> "$MI_AGENT_MEASURE_DIR/strace.err"
    echo "exit $?  $(tail -1 "$MI_AGENT_MEASURE_DIR/strace.err")"
    cat "$MI_AGENT_MEASURE_DIR/strace.txt"
    grep -c . "$MI_AGENT_MEASURE_DIR/strace.out" | sed 's/^/update lines: /'
    exit 0
fi

i=1
while [ "$i" -le "$N" ]; do
    D="$MI_AGENT_MEASURE_DIR/run$i"
    mkdir -p "$D"
    rm -f "$D/smaps" "$D/stat"
    find "$MI_AGENT_WORK" -mindepth 1 -delete      # 上一次模型留下的东西
    "$BIN" ask --format jsonl "$PROMPT" > "$D/out.jsonl" 2> "$D/err.txt" &
    pid=$!
    peak=0
    cut=
    while [ -r "/proc/$pid/status" ]; do
        hwm=$(sed -n 's/^VmHWM:[^0-9]*\([0-9]*\) kB/\1/p' "/proc/$pid/status" 2>/dev/null)
        [ -n "$hwm" ] && [ "$hwm" -gt "$peak" ] && peak=$hwm
        cat "/proc/$pid/smaps" > "$D/smaps.new" 2>/dev/null && [ -s "$D/smaps.new" ] && mv "$D/smaps.new" "$D/smaps"
        cat "/proc/$pid/stat" > "$D/stat.new" 2>/dev/null && [ -s "$D/stat.new" ] && mv "$D/stat.new" "$D/stat"
        if [ -z "$cut" ] && [ "$(grep -c '_yujian/turn_meta' "$D/out.jsonl")" -ge "$MAXREQ" ]; then
            cut=1
            kill -INT "$pid"
        fi
        sleep 0.05
    done
    wait "$pid"
    code=$?
    # stat 的第 14、15 格是 utime、stime（程序名里没有空格）。
    cpu=$(awk -v t="$TICK" '{printf "%d", ($14 + $15) * 1000 / t}' "$D/stat")
    echo "--- run $i: exit $code${cut:+ (interrupted after $MAXREQ requests)}"
    echo "VmHWM peak: $peak kB"
    echo "cpu (utime+stime, last sample): $cpu ms"
    echo "stderr: $(tail -1 "$D/err.txt")"
    echo "updates: $(grep -c . "$D/out.jsonl") lines; tool calls: $(grep -c '"sessionUpdate":"tool_call"' "$D/out.jsonl"); requests: $(grep -c '_yujian/turn_meta' "$D/out.jsonl")"
    grep '_yujian/turn_meta' "$D/out.jsonl" | sed 's/.*"params"://'
    [ -s "$MI_AGENT_WORK/pelican.svg" ] && echo "pelican.svg: $(stat -c %s "$MI_AGENT_WORK/pelican.svg") bytes" || echo "pelican.svg: MISSING"
    echo "smaps (last sample before exit), Rss kB by mapping:"
    awk -v bin="$BIN" '
        /^[0-9a-f]+-[0-9a-f]+ / { perm = $2; name = $6;
            if (name == bin) cls = (perm ~ /x/) ? "code" : (perm ~ /w/) ? "data+bss" : "rodata";
            else if (name == "[heap]") cls = "heap";
            else if (name == "[stack]") cls = "stack";
            else if (name == "") cls = "anon (heap by mmap)";
            else cls = name }
        /^Rss:/ { rss[cls] += $2; total += $2 }
        END { for (k in rss) printf "  %5d  %s\n", rss[k], k; printf "  %5d  total\n", total }' "$D/smaps" | sort -k2
    i=$((i + 1))
done
