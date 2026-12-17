#!/bin/bash
# shellcheck disable=SC2016 # 单引号里的 $、反引号是故意原样交给被测脚本的查询
# 不联网地测随程序安装的工具 web（assets/tools/web；CT-10 以前是技能 web 的两个脚本 web-search.sh、web-fetch.sh）：假的 curl 排在 PATH 里，
# 照录下来的真回答（tools/web-tool-test/，2026-12-07 用 curl 真调各家录的，裁短了）答。每一种 sh 各跑一遍整套，核对印出来的字（期望的字在
# tools/web-tool-test/expected/，是另用一份独立的程序照约定的格式从夹具算的）、退出码、假 curl 收到的请求。门禁（tools/gate.py）里跑。
#
#   tools/web-tool-test.sh                   找得到的每一种 sh 各跑一遍（dash、bash --posix、busybox sh、zsh 的 sh 模式、mksh；
#                                            有 nawk 的另用 dash 配 nawk 跑一遍，nawk 是 macOS 的 awk 那一支）
#   tools/web-tool-test.sh --shell dash      只跑其中一种（dash、bash、busybox、zsh、mksh、nawk）
#
# 环境用 env -i 清空，PATH 里只有沙箱的目录（假 curl 和脚本要用的几个基本命令的链接），HOME、TMPDIR 指到沙箱（target/web-tool-test/）。
set -u
D=$(cd "$(dirname "$0")/.." && pwd)
W=$D/target/web-tool-test
FX=$D/tools/web-tool-test
TOOL=$D/assets/tools/web
ONLY=""
while [ $# -gt 0 ]; do
  case "$1" in
    --shell) ONLY=$2; shift ;;
    *) echo "用法：tools/web-tool-test.sh [--shell dash|bash|busybox|zsh|mksh|nawk]" >&2; exit 2 ;;
  esac
  shift
done

rm -rf "$W"
mkdir -p "$W/fake"

# ---- 假 curl：记下每一次调用（地址的主机、哪一步、-m 的秒数、带的头、请求的正文），照 $FAKE/web/<主机>/<步>.* 答 ----
# <步> 是 init（initialize）、ready（notifications/initialized）、call（别的）。<步>.exit 有的照它退出（模拟超时、连不上）；
# 没有这个主机的目录的照「解析不了主机」退出 6。答的样子同真 curl 带 -D - 和 -w '\n%{http_code}'：头、正文、最后一行状态码。
cat >"$W/fake/curl" <<'EOF'
#!/bin/sh
data=''; url=''; m=''; w=''; heads=''
while [ $# -gt 0 ]; do
  case $1 in
    --data-binary) data=$2; shift ;;
    -m) m=$2; shift ;;
    -w) w=$2; shift ;;
    -H) heads="$heads[$2]"; shift ;;
    -A | -D | --connect-timeout | --max-filesize) shift ;;
    -*) ;;
    *) url=$1 ;;
  esac
  shift
done
case $data in @*) data=$(cat "${data#@}") ;; esac
host=${url#https://}
host=${host%%/*}
case $data in
  *'"method":"initialize"'*) step=init ;;
  *'"method":"notifications/initialized"'*) step=ready ;;
  *) step=call ;;
esac
n=0
[ -f "$FAKE/n" ] && n=$(cat "$FAKE/n")
n=$((n + 1))
echo "$n" >"$FAKE/n"
printf '%s %s m=%s\n' "$host" "$step" "$m" >>"$FAKE/calls"
printf '%s' "$data" >"$FAKE/req-$n"
printf '%s' "$heads" >"$FAKE/heads-$n"
dir=$FAKE/web/$host
[ -d "$dir" ] || exit 6
if [ -f "$dir/$step.exit" ]; then exit "$(cat "$dir/$step.exit")"; fi
code=202
if [ -f "$dir/$step.hdr" ]; then cat "$dir/$step.hdr"; code=200; else printf 'HTTP/1.1 202 Accepted\r\n\r\n'; fi
[ -f "$dir/$step.code" ] && code=$(cat "$dir/$step.code")
[ -f "$dir/$step.body" ] && cat "$dir/$step.body"
[ -n "$w" ] && printf '\n%s' "$code"
exit 0
EOF
chmod +x "$W/fake/curl"

# 脚本和假 curl 要用的基本命令。
TOOLS="awk sed tr cat printf mkdir rm"
BUSYBOX=$(command -v busybox || { [ -x /usr/lib/initcpio/busybox ] && echo /usr/lib/initcpio/busybox; } || true)
mkbin() { # mkbin <目录> <awk 用哪个> <busybox 的或者空>
  local dir=$1 awk=$2 bb=$3 c
  mkdir -p "$dir"
  for c in $TOOLS; do
    if [ -n "$bb" ] && "$bb" --list | grep -qx "$c"; then ln -s "$bb" "$dir/$c"
    else ln -s "$(type -P "$c")" "$dir/$c"; fi
  done
  ln -sfn "$awk" "$dir/awk"
}

# ---- 一组：一个沙箱 ----
FAILS=0
RUNS=0
C=""
fresh() { # fresh <名字>：新的沙箱
  C=$W/$SHN/$1
  mkdir -p "$C/web"
}
serve() { # serve <主机> <步> <头的夹具或 -> <正文的夹具或 -> [状态码]
  local dir=$C/web/$1
  mkdir -p "$dir"
  [ "$3" != - ] && cp "$FX/$3" "$dir/$2.hdr"
  [ "$4" != - ] && cp "$FX/$4" "$dir/$2.body"
  if [ $# -ge 5 ]; then echo "$5" >"$dir/$2.code"; fi
  return 0
}
raw() { # raw <主机> <步> <头> <正文>：现写的回答
  local dir=$C/web/$1
  mkdir -p "$dir"
  printf '%b' "$3" >"$dir/$2.hdr"
  printf '%s' "$4" >"$dir/$2.body"
}
quits() { # quits <主机> <步> <curl 的退出码>
  mkdir -p "$C/web/$1"
  echo "$3" >"$C/web/$1/$2.exit"
}
mcp() { # mcp <主机> <答 tools/call 的正文夹具> [头的夹具]：握手照录下来的答
  serve "$1" init init-sse.hdr init.body
  serve "$1" call "${3:-init-sse.hdr}" "$2"
}
run() { # run <参数…>：在沙箱里照 sh web <参数…> 跑，印出的字在 $C/out、$C/err，退出码在 $CODE
  (cd "$C" && env -i HOME="$C" TMPDIR="$C" PATH="$BIN" FAKE="$C" "${SHCMD[@]}" "$TOOL" "$@" >"$C/out" 2>"$C/err")
  CODE=$?
  if [ -n "$(find "$C" -maxdepth 1 -name 'litemiyu-web.*')" ]; then bad="$bad
    × web $1 留下了临时文件夹"; rm -rf "$C"/litemiyu-web.*; fi
}
bad=""
ok() { # ok <说明> <命令…>：命令不成功的记一条
  local what=$1
  shift
  if ! "$@"; then bad="$bad
    × $what"; fi
}
utf8() { iconv -f UTF-8 -t UTF-8 "$1" >/dev/null 2>&1; }
same() { # same <说明> <期望的文件> <实际的文件>
  if ! cmp -s "$2" "$3"; then bad="$bad
    × $1
$(diff "$2" "$3" | head -20 | sed 's/^/      /')"; fi
}
calls() { # calls <期望的调用，一行一个>
  printf '%s\n' "$@" >"$C/calls.want"
  [ -f "$C/calls" ] || : >"$C/calls"
  same "假 curl 收到的调用" "$C/calls.want" "$C/calls"
}
done_case() {
  RUNS=$((RUNS + 1))
  if [ -z "$bad" ]; then echo "  过 $SHN $1"
  else FAILS=$((FAILS + 1)); echo "  没过 $SHN $1：$bad"; fi
  bad=""
}

E3="mcp.exa.ai init m=20
mcp.exa.ai ready m=20
mcp.exa.ai call m=20"
P3="search.parallel.ai init m=20
search.parallel.ai ready m=20
search.parallel.ai call m=20"
F3="mcp.firecrawl.dev init m=20
mcp.firecrawl.dev ready m=20
mcp.firecrawl.dev call m=20"

run_suite() {
  # 1. 头一家答了：印出的字和期望的一样；三步请求；带上了握手给的会话编号；请求的正文照 Miyu 的形状。
  fresh search-exa
  mcp mcp.exa.ai exa-search.body
  run search arch linux installation guide
  ok "退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
  same "印出的字" "$FX/expected/search-exa.txt" "$C/out"
  calls "$E3"
  ok "调用带会话编号" grep -q '\[Mcp-Session-Id:fixture-session-1\]' "$C/heads-3"
  ok "握手不带会话编号" grep -q '\[Mcp-Session-Id:\]' "$C/heads-1"
  printf '%s' '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"web_search_exa","arguments":{"query":"arch linux installation guide","numResults":8,"objective":"arch linux installation guide"}}}' >"$C/req.want"
  same "搜索请求的正文" "$C/req.want" "$C/req-3"
  done_case "搜索：Exa 答了"

  # 2. 条数。
  fresh search-count
  mcp mcp.exa.ai exa-search.body
  run search -n 2 arch linux installation guide
  same "印出的字" "$FX/expected/search-exa-2.txt" "$C/out"
  ok "请求的条数是 2" grep -q '"numResults":2,' "$C/req-3"
  done_case "搜索：-n 2"

  # 3. 头一家限速（录下来的真的限速回答：isError + Rate limited；里面对方的客服邮箱换成了 example.com 的）：换 Parallel（回答是一段 JSON，不是 SSE）。
  fresh search-limited
  mcp mcp.exa.ai limited.body
  mcp search.parallel.ai parallel-search.body init-json.hdr
  run search arch linux installation guide
  ok "退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
  same "印出的字" "$FX/expected/search-parallel.txt" "$C/out"
  calls "$E3" "$P3"
  ok "Parallel 带 session_id" grep -q '"session_id":"[0-9a-f]\{16\}"' "$C/req-6"
  done_case "搜索：Exa 限速，换 Parallel"

  # 4. 握手就 429、调用回 500：再往下换，到 Firecrawl。
  fresh search-http
  raw mcp.exa.ai init 'HTTP/1.1 429 Too Many Requests\r\ncontent-type: text/plain\r\n\r\n' 'slow down'
  echo 429 >"$C/web/mcp.exa.ai/init.code"
  serve search.parallel.ai init init-json.hdr init.body
  raw search.parallel.ai call 'HTTP/1.1 500 Internal Server Error\r\n\r\n' 'oops'
  echo 500 >"$C/web/search.parallel.ai/call.code"
  mcp mcp.firecrawl.dev firecrawl-search.body init-none.hdr
  run search arch linux installation guide
  same "印出的字" "$FX/expected/search-firecrawl.txt" "$C/out"
  calls "mcp.exa.ai init m=20" "$P3" "$F3"
  done_case "搜索：429、500，换到 Firecrawl"

  # 5. 前三家都不通：AnySearch（REST，一次请求）。
  fresh search-anysearch
  serve api.anysearch.com call anysearch-search.hdr anysearch-search.body
  run search arch linux installation guide
  same "印出的字" "$FX/expected/search-anysearch.txt" "$C/out"
  calls "mcp.exa.ai init m=20" "search.parallel.ai init m=20" "mcp.firecrawl.dev init m=20" "api.anysearch.com call m=20"
  printf '%s' '{"query":"arch linux installation guide","max_results":8}' >"$C/req.want"
  same "AnySearch 请求的正文" "$C/req.want" "$C/req-4"
  done_case "搜索：只有 AnySearch 通"

  # 6. 都不通：每家一句原因，退出码 3，标准输出什么都没有。
  fresh search-none
  quits mcp.exa.ai init 28
  serve search.parallel.ai init init-json.hdr init.body
  raw search.parallel.ai call 'HTTP/1.1 200 OK\r\n\r\n' '<html>garbage "quoted"</html>'
  raw api.anysearch.com call 'HTTP/1.1 200 OK\r\n\r\n' '{"code":1001,"message":"Daily quota exceeded"}'
  run search arch linux installation guide
  ok "退出码 3（实际 $CODE）" [ "$CODE" = 3 ]
  ok "标准输出是空的" [ ! -s "$C/out" ]
  printf '%s\n' 'web search: no service answered.' '  Exa: timed out' '  Parallel: not an MCP answer: <html>garbage "quoted"</html>' \
    '  Firecrawl: could not resolve the host' '  AnySearch: rate limited' >"$C/err.want"
  same "标准错误" "$C/err.want" "$C/err"
  done_case "搜索：都不通"

  # 7. 回答里的引号、反斜杠、换行、制表、中文、表情（\u 转义的，表情是代理对）：一层（Exa）和两层（Parallel）。
  fresh search-special
  mcp mcp.exa.ai exa-special.body
  run search x
  same "印出的字（Exa）" "$FX/expected/search-exa-special.txt" "$C/out"
  done_case "搜索：特殊的字，Exa"
  fresh search-special2
  mcp search.parallel.ai parallel-special.body init-json.hdr
  run search x
  same "印出的字（Parallel）" "$FX/expected/search-parallel-special.txt" "$C/out"
  done_case "搜索：特殊的字，Parallel 两层转义"

  # 8. 查询里的引号、反斜杠、$()、反引号、分号、换行、制表、中文表情：只当数据，JSON 转义对，什么都不执行。
  fresh search-query
  mcp mcp.exa.ai exa-search.body
  run search 'a"b' '\c' '$(touch PWNED1)' '`touch PWNED2`' '; touch PWNED3' "line
break	中文😀" "\${HOME}" 'Català 日本語 ¿'
  ok "退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
  q='a\"b \\c $(touch PWNED1) `touch PWNED2` ; touch PWNED3 line break 中文😀 ${HOME} Català 日本語 ¿'
  printf '%s' "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"web_search_exa\",\"arguments\":{\"query\":\"$q\",\"numResults\":8,\"objective\":\"$q\"}}}" >"$C/req.want"
  same "请求的正文" "$C/req.want" "$C/req-3"
  ok "没有执行查询里的命令" [ -z "$(find "$C" "$D" -maxdepth 1 -name 'PWNED*')" ]
  done_case "搜索：查询里的特殊字"

  # 9. 参数不对：退出码 1，一个请求都不发。
  fresh search-args
  for args in "" "-n 0 x" "-n 11 x" "-n x y" "-n" "   "; do
    # shellcheck disable=SC2086 # 故意照空格拆开
    run search $args
    ok "「$args」退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  done
  run search -- "   "
  ok "只有空格的查询退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  ok "一个请求都没发" [ ! -f "$C/calls" ]
  done_case "搜索：参数不对"

  # 10. 抓页：Exa 答了；请求照 Miyu 的形状，时限 45 秒。
  U=https://wiki.archlinux.org/title/Installation_guide
  fresh fetch-exa
  mcp mcp.exa.ai exa-fetch.body
  run fetch "$U"
  ok "退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
  same "印出的字" "$FX/expected/fetch-exa.txt" "$C/out"
  calls "mcp.exa.ai init m=45" "mcp.exa.ai ready m=45" "mcp.exa.ai call m=45"
  printf '%s' "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"web_fetch_exa\",\"arguments\":{\"urls\":[\"$U\"],\"maxCharacters\":200000}}}" >"$C/req.want"
  same "抓页请求的正文" "$C/req.want" "$C/req-3"
  done_case "抓页：Exa 答了"

  # 11. Exa 抓到的太短（少于 200 字节，像登录墙）：换 Firecrawl。
  fresh fetch-short
  serve mcp.exa.ai init init-sse.hdr init.body
  raw mcp.exa.ai call 'HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n' 'event: message
data: {"result":{"content":[{"type":"text","text":"# Sign in\nURL: https://x\n\nPlease sign in."}]},"jsonrpc":"2.0","id":2}
'
  mcp mcp.firecrawl.dev firecrawl-fetch.body init-none.hdr
  run fetch "$U"
  same "印出的字" "$FX/expected/fetch-firecrawl.txt" "$C/out"
  done_case "抓页：太短，换 Firecrawl"

  # 12. 只有 Parallel 通（回答是 JSON，里面一层也是 JSON）。
  fresh fetch-parallel
  mcp search.parallel.ai parallel-fetch.body init-json.hdr
  run fetch "$U"
  same "印出的字" "$FX/expected/fetch-parallel.txt" "$C/out"
  calls "mcp.exa.ai init m=45" "mcp.firecrawl.dev init m=45" "search.parallel.ai init m=45" "search.parallel.ai ready m=45" "search.parallel.ai call m=45"
  done_case "抓页：只有 Parallel 通"

  # 13. 都抓不到：Parallel 回 errors。
  fresh fetch-none
  quits mcp.exa.ai call 7
  serve mcp.exa.ai init init-sse.hdr init.body
  serve search.parallel.ai init init-json.hdr init.body
  raw search.parallel.ai call 'HTTP/1.1 200 OK\r\n\r\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"{\"results\":[],\"errors\":[{\"url\":\"x\",\"error_type\":\"fetch_failed\"}]}"}]}}'
  run fetch "$U"
  ok "退出码 3（实际 $CODE）" [ "$CODE" = 3 ]
  printf '%s\n' "web fetch: no service could read $U." '  Exa: could not connect' '  Firecrawl: could not resolve the host' '  Parallel: fetch_failed' >"$C/err.want"
  same "标准错误" "$C/err.want" "$C/err"
  done_case "抓页：都抓不到"

  # 14. 不是 http、https 的网址、带空格的、多了参数的、页码不对的：退出码 1，一个请求都不发。
  fresh fetch-args
  for u in 'ftp://example.org/x' 'file:///etc/passwd' 'javascript:alert(1)' 'http://' 'HTTPS//x' '-n' 'https://a b' "https://a$(printf '\t')b"; do
    run fetch "$u"
    ok "「$u」退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  done
  run fetch "$U" 0
  ok "页码 0 退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  run fetch "$U" x
  ok "页码 x 退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  run fetch "$U" 1 2
  ok "三个参数退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  run fetch
  ok "没有参数退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  ok "一个请求都没发" [ ! -f "$C/calls" ]
  done_case "抓页：网址、参数不对"

  # 15. 长的页面分页：一页至多 30000 字节、截在字的边界上；几页接起来就是原文；没有的页码退出码 5。
  fresh fetch-pages
  serve mcp.exa.ai init init-sse.hdr init.body
  awk 'BEGIN {
    for (i = 1; i <= 1500; i++) { line = sprintf("第%d行 line %d 中文😀 \"q\" \\ end", i, i); t = t line "\n" }
    printf "%s", t > "'"$C/long.txt"'"
    gsub(/\\/, "\\\\", t); gsub(/"/, "\\\"", t); gsub(/\n/, "\\n", t)
    printf "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n" > "'"$C/web/mcp.exa.ai/call.hdr"'"
    printf "event: message\ndata: {\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"# Long\\nURL: https://x\\n\\n%s\"}]},\"jsonrpc\":\"2.0\",\"id\":2}\n", t > "'"$C/web/mcp.exa.ai/call.body"'"
  }'
  : >"$C/joined"
  pages=""
  for p in 1 2 3; do
    run fetch https://example.org/long "$p"
    ok "第 $p 页退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
    pages="$pages$(sed -n 4p "$C/out");"
    # 正文在头四行和一个空行以后；印的时候末尾多一个换行。
    tail -n +6 "$C/out" | head -c -1 >"$C/page-$p"
    ok "第 $p 页不超过 30000 字节" [ "$(wc -c <"$C/page-$p")" -le 30000 ]
    ok "第 $p 页是完整的 UTF-8" utf8 "$C/page-$p"
    cat "$C/page-$p" >>"$C/joined"
  done
  ok "页数那一行（$pages）" [ "$pages" = "Page 1 of 3.;Page 2 of 3.;Page 3 of 3.;" ]
  head -c -1 "$C/long.txt" >"$C/long.trim"
  same "三页接起来是原文" "$C/long.trim" "$C/joined"
  run fetch https://example.org/long 4
  ok "第 4 页退出码 5（实际 $CODE）" [ "$CODE" = 5 ]
  printf '%s\n' 'web fetch: There is no page 4. It has 3.' >"$C/err.want"
  same "没有的页" "$C/err.want" "$C/err"
  done_case "抓页：分页"

  # 16. 没有 curl：退出码 2，说一句。
  fresh no-curl
  BIN_SAVED=$BIN
  BIN=$BIN_NOCURL
  run search x
  ok "搜索退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  ok "搜索说没有 curl" grep -q 'curl is not installed' "$C/err"
  run fetch "$U"
  ok "抓页退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
  BIN=$BIN_SAVED
  done_case "没有 curl"

  fresh help
  HELP=$C/help.want
  printf '%s\n' 'Search the web and read web pages.' '' 'Usage: web search [-n COUNT] WORDS...' '       web fetch URL [PAGE]' '' \
    '-n COUNT: number of results, 1 to 10. Default: 8.' 'PAGE: part of a long page, from 1. Default: 1.' '' \
    'fetch prints the page as Markdown, up to 200000 bytes, in parts of 30000 bytes.' >"$C/help.want"
  for args in "--help" "-h" "search --help" "search -n 3 -h" "fetch --help" "fetch -h"; do
    run $args
    ok "「$args」退出码 0（实际 $CODE）" [ "$CODE" = 0 ]
    same "「$args」印出说明" "$HELP" "$C/out"
    ok "「$args」标准错误是空的" [ ! -s "$C/err" ]
  done
  ok "一个请求都没发" [ ! -f "$C/calls" ]
  done_case "说明：--help、-h，web 和两个子命令"

  fresh dispatch
  for args in "" "bogus x" "help" "SEARCH x" "-n 3 x" "--" "web-search x"; do
    run $args
    ok "「$args」退出码 2（实际 $CODE）" [ "$CODE" = 2 ]
    ok "「$args」标准输出是空的" [ ! -s "$C/out" ]
    same "「$args」标准错误是说明" "$HELP" "$C/err"
  done
  run search
  printf '%s\n' 'usage: web search [-n COUNT] WORDS...   (COUNT 1 to 10, default 8)' >"$C/err.want"
  same "search 用法错的那一行" "$C/err.want" "$C/err"
  run fetch
  printf '%s\n' 'usage: web fetch URL [PAGE]   (URL starts with http:// or https://, PAGE from 1, default 1)' >"$C/err.want"
  same "fetch 用法错的那一行" "$C/err.want" "$C/err"
  run fetch 'ftp://example.org/x'
  printf '%s\n' 'web fetch: ftp://example.org/x is not an http:// or https:// URL.' >"$C/err.want"
  same "不是 http 的网址" "$C/err.want" "$C/err"
  ok "一个请求都没发" [ ! -f "$C/calls" ]
  done_case "分发：没有子命令、不认识的子命令、用法错"
}

# 两个脚本里「shared core」那一段要一字不差。

echo "工具 web（不联网）"
SHELLS=0
try_shell() { # try_shell <名字> <awk> <busybox 或空> <命令…>
  local name=$1 awk=$2 bb=$3
  shift 3
  if [ -n "$ONLY" ] && [ "$ONLY" != "$name" ]; then return; fi
  if ! command -v "$1" >/dev/null 2>&1 || [ -z "$awk" ]; then echo "  没有 ${name}，这一种没有跑"; return; fi
  SHN=$name
  SHCMD=("$(command -v "$1")" "${@:2}")
  SHELLS=$((SHELLS + 1))
  BIN=$W/bin-$name
  BIN_NOCURL=$W/bin-$name-nocurl
  mkbin "$BIN_NOCURL" "$awk" "$bb"
  mkbin "$BIN" "$awk" "$bb"
  ln -s "$W/fake/curl" "$BIN/curl"
  run_suite
}
try_shell dash "$(type -P awk)" "" dash
try_shell bash "$(type -P awk)" "" bash --posix
if [ -n "$BUSYBOX" ] && "$BUSYBOX" --list | grep -qx awk; then try_shell busybox "$BUSYBOX" "$BUSYBOX" "$BUSYBOX" sh
else echo "  没有带 awk 的 busybox，这一种没有跑"; fi
try_shell zsh "$(type -P awk)" "" zsh --emulate sh
try_shell mksh "$(type -P awk)" "" mksh
try_shell nawk "$(type -P nawk)" "" dash

if [ "$SHELLS" = 0 ]; then echo "一种 sh 都没有跑"; exit 1; fi
if [ "$FAILS" = 0 ]; then echo "工具 web：都过了（$SHELLS 种，$RUNS 组）"; else echo "工具 web：$FAILS 组没过（共 $RUNS 组），沙箱在 $W"; exit 1; fi
