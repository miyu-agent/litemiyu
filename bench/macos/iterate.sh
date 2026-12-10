#!/bin/sh
# 一轮轮补清单。2026-12-01 帮手一百三十一改写成 iterate.py（加了今天给 Linux 加的那几类走法、照 Linux 的分层排）；这里只是调它，
# 照原来的用法：起点清单放在 $LM_MAC_LAB/ord/order-r0.txt（可以是空的），ROUNDS=最多几轮（默认 12），MODES=只跑哪几段（不设的跑全部），
# JOBS=同时几件（默认 6）。说明见 iterate.py 开头。
L=${LM_MAC_LAB:-$HOME/litemiyu-lab}; S=$(cd "$(dirname "$0")/../.." && pwd)
cp "$L/ord/order-r0.txt" "$L/ord/start.txt"
set -- --start "$L/ord/start.txt" --rounds "${ROUNDS:-12}" --jobs "${JOBS:-6}"
[ -n "$MODES" ] && set -- "$@" --only "$(echo $MODES | tr ' ' ',')"
exec python3 -I "$S/bench/macos/iterate.py" "$@"
