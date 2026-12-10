#!/bin/sh
# Search the web through free services that need no account or key (Exa, Parallel, Firecrawl, AnySearch).
# POSIX sh; needs curl. Usage: sh web-search.sh [-n COUNT] WORDS...
# Exit codes: 0 results (or none found), 1 bad arguments, 2 curl missing, 3 every service failed.

LC_ALL=C
export LC_ALL
NAME0=web-search

# --- shared core: begin (the same in web-search.sh and web-fetch.sh) ---
UA='litemiyu-web/1'
MCPV='2025-06-18'

# Answers and requests go through files in a private temporary folder, removed on exit: some shells change bytes
# of non-ASCII text that passes through $(...).
tmp=''
trap 'if [ -n "$tmp" ]; then rm -rf "$tmp"; fi' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
open_tmp() {
  tmp=${TMPDIR:-/tmp}/litemiyu-web.$$.$(awk 'BEGIN { srand(); print srand() }')
  (umask 077 && mkdir "$tmp") 2>/dev/null || {
    tmp=''
    echo "$NAME0: cannot create a temporary folder in ${TMPDIR:-/tmp}." >&2
    exit 3
  }
}

# Text on stdin as the inside of a JSON string: line breaks and tabs become spaces, other control bytes go, spaces
# at both ends go.
json_text() {
  tr '\n\r\t' '   ' | tr -d '\000-\037' | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g' -e 's/^ *//' -e 's/ *$//'
}

# The ASCII template $1 with every @Q@ replaced by the first line of the file $2.
fill() {
  awk -v t="$1" 'NR == 1 { q = $0 }
    END { while ((i = index(t, "@Q@")) > 0) { printf "%s%s", substr(t, 1, i - 1), q; t = substr(t, i + 3) } printf "%s", t }' "$2"
}

# One curl error code as a short reason.
curl_why() {
  case $1 in
    6) echo 'could not resolve the host' ;;
    7) echo 'could not connect' ;;
    28) echo 'timed out' ;;
    35 | 60) echo 'TLS failed' ;;
    63) echo 'the answer was too large' ;;
    *) echo "curl failed with code $1" ;;
  esac
}

# POST the data $3 (a string, or @file) to $1 with the MCP headers and session $2 (may be empty), at most $4 seconds.
# Writes the response headers, the body and, on a last line of its own, the HTTP status to the file $5.
mcp_post() {
  curl -sS --connect-timeout 10 -m "$4" --max-filesize 4194304 -A "$UA" -D - \
    -H 'Accept: application/json, text/event-stream' -H "MCP-Protocol-Version: $MCPV" \
    -H 'Content-Type: application/json' -H "Mcp-Session-Id:$2" \
    --data-binary "$3" -w '\n%{http_code}' "$1" >"$5" 2>/dev/null
}

# Call a tool at the MCP server $1 with the tools/call request in the file $2, at most $3 seconds a request: the
# handshake, then the call. The answer goes to $tmp/said. On failure writes a reason to $tmp/out and returns 3, or 4
# when rate limited.
mcp_call() {
  mcp_post "$1" '' "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"$MCPV\",\"capabilities\":{},\"clientInfo\":{\"name\":\"litemiyu-web\",\"version\":\"1\"}}}" "$3" "$tmp/said"
  rc=$?
  if [ "$rc" != 0 ]; then curl_why "$rc" >"$tmp/out"; return 3; fi
  meta=$(awk '
    { sub(/\r$/, "") }
    tolower(substr($0, 1, 15)) == "mcp-session-id:" { s = substr($0, 16); gsub(/[^A-Za-z0-9._:-]/, "", s) }
    { last = $0 }
    END { gsub(/[^0-9]/, "", last); print last " " s }' "$tmp/said")
  code=${meta%% *}
  session=${meta#* }
  case $code in
    2??) ;;
    429 | 402) echo "HTTP $code" >"$tmp/out"; return 4 ;;
    *) echo "HTTP $code at the handshake" >"$tmp/out"; return 3 ;;
  esac
  mcp_post "$1" "$session" '{"jsonrpc":"2.0","method":"notifications/initialized"}' "$3" "$tmp/ready"
  mcp_post "$1" "$session" "@$2" "$3" "$tmp/said"
  rc=$?
  if [ "$rc" != 0 ]; then curl_why "$rc" >"$tmp/out"; return 3; fi
  return 0
}

# Reads an answer as mcp_post writes it and prints text for people. Variables: kind (exa, parallel, firecrawl,
# anysearch), mode (search, fetch), NAME (the service); for search want (results) and excerpt (bytes of an
# excerpt); for fetch page, size (bytes a page), most (bytes in all), least (shorter is a miss), and the URL in the
# environment as WEB_URL. Exits 0 printed, 3 failed (reason printed), 4 rate limited, 5 no such page (reason printed).
READ='
BEGIN {
  UM = (sprintf("%c", 233) != "\351")
  if (!UM) for (i = 1; i < 256; i++) B[i] = sprintf("%c", i)
  head = 1
}
{ sub(/\r$/, "") }
head && $0 == "" { head = 0; fresh = 1; next }
head { next }
fresh && /^HTTP\// { head = 1; fresh = 0; next }
{ fresh = 0; L[++nl] = $0 }

function fail(why) { printf "%s\n", why; GONE = 1; exit (limited(why) ? 4 : 3) }
function limited(s,   w, n, i) {
  s = tolower(s)
  n = split("rate limit|rate-limit|ratelimit|too many requests|quota|credit|usage limit|limit reached|http 429|http 402|insufficient balance", w, "|")
  for (i = 1; i <= n; i++) if (index(s, w[i])) return 1
  return 0
}
function squash(s) { gsub(/[ \t\r\n]+/, " ", s); sub(/^ /, "", s); sub(/ $/, "", s); return s }
function cont(c) { return c >= "\200" && c < "\300" }
# The byte offset at or before n where a character starts.
function edge(s, n) { while (n > 0 && cont(substr(s, n + 1, 1))) n--; return n }
function clip(s, n) { if (length(s) <= n) return s; return substr(s, 1, edge(s, n)) "\342\200\246" }

function tokens(s,   n, i, p) {
  gsub(/"([^"\\]|\\.)*"|-?[0-9]+([.][0-9]+)?([eE][-+]?[0-9]+)?|true|false|null|[][{}:,]/, "\n&\n", s)
  n = split(s, p, "\n")
  for (i = 1; i <= n; i++) if (p[i] !~ /^[ \t\r]*$/) T[++NT] = p[i]
}
function reset() { split("", T); split("", V); split("", K); NT = 0; P = 0 }
function value(path,   t, k, i) {
  t = T[++P]
  if (t == "{") {
    K[path] = "o"
    if (T[P + 1] == "}") { P++; return 1 }
    for (;;) {
      k = T[++P]
      if (k !~ /^"/ || T[++P] != ":") return 0
      if (!value(path "/" substr(k, 2, length(k) - 2))) return 0
      t = T[++P]
      if (t == "}") return 1
      if (t != ",") return 0
    }
  }
  if (t == "[") {
    K[path] = "a"; i = 0
    if (T[P + 1] == "]") { P++; K[path "#"] = 0; return 1 }
    for (;;) {
      if (!value(path "/" i)) return 0
      i++; t = T[++P]
      if (t == "]") { K[path "#"] = i; return 1 }
      if (t != ",") return 0
    }
  }
  if (t ~ /^"/ || t ~ /^-?[0-9]/ || t == "true" || t == "false" || t == "null") { V[path] = t; return 1 }
  return 0
}
function parse(s) { reset(); tokens(s); return value("") && P == NT }
function has(path) { return (path in V) || (path in K) }
function count(path) { return (path "#") in K ? K[path "#"] + 0 : 0 }
function str(path) { return (path in V) ? unjson(V[path]) : "" }

function hex(h,   i, n, d) {
  n = 0; h = tolower(h)
  for (i = 1; i <= 4; i++) { d = index("0123456789abcdef", substr(h, i, 1)); if (!d) return 65533; n = n * 16 + d - 1 }
  return n
}
function utf8(c) {
  if (c <= 0) return ""
  if (c >= 55296 && c < 57344) c = 65533
  if (UM) return sprintf("%c", c)
  if (c < 128) return B[c]
  if (c < 2048) return B[192 + int(c / 64)] B[128 + c % 64]
  if (c < 65536) return B[224 + int(c / 4096)] B[128 + int(c / 64) % 64] B[128 + c % 64]
  return B[240 + int(c / 262144)] B[128 + int(c / 4096) % 64] B[128 + int(c / 64) % 64] B[128 + c % 64]
}
function unjson(t,   s, n, p, i, o, c, r, u, lo, esc) {
  if (t !~ /^"/) return t == "null" ? "" : t
  s = substr(t, 2, length(t) - 2)
  if (!index(s, "\\")) return s
  n = split(s, p, "\\")
  o = p[1]; esc = 1
  for (i = 2; i <= n; i++) {
    if (!esc) { o = o p[i]; esc = 1; continue }
    if (p[i] == "") { o = o "\\"; esc = 0; continue }
    c = substr(p[i], 1, 1); r = substr(p[i], 2)
    if (c == "n") o = o "\n" r
    else if (c == "t") o = o "\t" r
    else if (c == "r" || c == "b" || c == "f") o = o r
    else if (c == "u") {
      u = hex(substr(p[i], 2, 4)); r = substr(p[i], 6)
      if (u >= 55296 && u < 56320 && r == "" && i < n && substr(p[i + 1], 1, 1) == "u") {
        lo = hex(substr(p[i + 1], 2, 4))
        if (lo >= 56320 && lo < 57344) { u = 65536 + (u - 55296) * 1024 + lo - 56320; i++; r = substr(p[i], 6) }
      }
      o = o utf8(u) r
    } else o = o c r
  }
  return o
}

# The MCP answer: one JSON body, or the last SSE "data:" line that carries a result or an error. Sets TEXT.
function answer(   i, s, found) {
  for (i = 1; i < nl && L[i] ~ /^[ \t]*$/; i++) ;
  if (L[i] ~ /^[ \t]*[{[]/) {
    reset(); for (i = 1; i <= nl; i++) tokens(L[i])
    found = value("") && (has("/result") || has("/error"))
  } else for (i = nl; i >= 1 && !found; i--) {
    if (substr(L[i], 1, 5) != "data:") continue
    found = parse(substr(L[i], 6)) && (has("/result") || has("/error"))
  }
  if (!found) fail("not an MCP answer: " clip(squash(BODY), 200))
  if (has("/error")) fail("error: " clip(squash(str("/error/message")), 200))
  TEXT = ""
  for (i = 0; i < count("/result/content"); i++)
    if (str("/result/content/" i "/type") == "text") TEXT = TEXT (TEXT == "" ? "" : "\n") str("/result/content/" i "/text")
  if (str("/result/isError") == "true") fail("error: " clip(squash(TEXT), 200))
}

function hit(title, link, text) {
  link = squash(link)
  if (link == "" || (link in SEEN) || NH >= want) return
  SEEN[link] = 1; NH++
  HT[NH] = clip(squash(title), 300); HU[NH] = link; HS[NH] = clip(squash(text), excerpt)
}
function joined(path, sep,   i, o) {
  o = ""
  for (i = 0; i < count(path); i++) o = o (i ? sep : "") str(path "/" i)
  return o
}
function search(   n, i, j, x, at, e, s, base) {
  if (kind == "exa") {
    n = split(TEXT, x, "\n"); at = 0
    for (i = 1; i <= n; i++) if (substr(x[i], 1, 7) == "Title: " && substr(x[i + 1], 1, 5) == "URL: ") at = at " " i
    n = split(substr(at, 3), s, " "); s[n + 1] = split(TEXT, x, "\n") + 1
    for (i = 1; i <= n; i++) {
      e = ""
      for (j = s[i] + 2; j < s[i + 1]; j++) {
        if (x[j] == "---") continue
        if (e != "") e = e "\n" x[j]
        else if (squash(x[j]) == "Highlights:" || squash(x[j]) == "Text:") e = " "
      }
      hit(substr(x[s[i]], 8), substr(x[s[i] + 1], 6), e)
    }
    return
  }
  if (kind == "anysearch") {
    if (str("/code") != "0") fail(str("/message") == "" ? "not ok" : clip(squash(str("/message")), 200))
    for (i = 0; i < count("/data/results"); i++) {
      at = "/data/results/" i
      hit(str(at "/title"), str(at "/url"), str(at "/content") != "" ? str(at "/content") : str(at "/snippet"))
    }
    return
  }
  if (!parse(TEXT)) fail("unreadable answer: " clip(squash(TEXT), 200))
  if (kind == "parallel")
    for (i = 0; i < count("/results"); i++) { at = "/results/" i; hit(str(at "/title"), str(at "/url"), joined(at "/excerpts", "\n")) }
  if (kind == "firecrawl") {
    base = K["/data"] == "a" ? "/data" : "/data/web"
    for (i = 0; i < count(base); i++) { at = base "/" i; hit(str(at "/title"), str(at "/url"), str(at "/description")) }
  }
}

function fetch(   n, i, x, skip, name, text, title, len, pages, from, to, cut) {
  if (kind == "exa") {
    n = split(TEXT, x, "\n"); i = 1; skip = 0
    if (substr(x[1], 1, 2) == "# ") { title = substr(x[1], 3); skip = length(x[1]) + 1; i = 2 }
    for (; i <= n; i++) {
      name = x[i]; if (!sub(/: .*/, "", name) || name !~ /^[A-Za-z]+$/ || length(name) > 12) break
      skip += length(x[i]) + 1
    }
    text = substr(TEXT, skip + 1)
  } else {
    if (!parse(TEXT)) fail(limited(TEXT) ? "rate limited" : "unreadable answer: " clip(squash(TEXT), 200))
    if (kind == "firecrawl") { text = str("/markdown"); title = str("/metadata/title") }
    if (kind == "parallel") {
      if (!has("/results/0")) fail(str("/errors/0/error_type") == "" ? "nothing came back" : str("/errors/0/error_type"))
      title = str("/results/0/title")
      text = has("/results/0/full_content") ? str("/results/0/full_content") : joined("/results/0/excerpts", "\n\n")
    }
  }
  sub(/^[ \t\r\n]+/, "", text)
  while (text != "" && index(" \t\r\n", substr(text, length(text), 1))) text = substr(text, 1, length(text) - 1)
  if (length(text) < least) fail("only " length(text) " bytes came back")
  cut = length(text) > most
  if (cut) text = substr(text, 1, edge(text, most))
  len = length(text); pages = int((len + size - 1) / size)
  if (page > pages) { printf "There is no page %d. It has %d.\n", page, pages; GONE = 1; exit 5 }
  from = page == 1 ? 0 : edge(text, (page - 1) * size)
  to = page == pages ? len : edge(text, page * size)
  title = squash(title)
  if (title != "") printf "Title: %s\n", title
  printf "URL: %s\nSource: %s\n", ENVIRON["WEB_URL"], NAME
  if (pages > 1) printf "Page %d of %d.\n", page, pages
  printf "\n%s\n", substr(text, from + 1, to - from)
  if (cut && page == pages) printf "\n(The text stops here: the page is longer than %d bytes.)\n", most
}

END {
  if (GONE) exit
  code = L[nl]; nl--
  BODY = ""
  for (i = 1; i <= nl && length(BODY) < 400; i++) BODY = BODY " " L[i]
  if (code !~ /^2/) fail("HTTP " code ": " clip(squash(BODY), 200))
  if (nl == 0) fail("empty answer")
  if (kind == "anysearch") {
    reset(); for (i = 1; i <= nl; i++) tokens(L[i])
    if (!value("")) fail("unreadable answer: " clip(squash(BODY), 200))
  } else answer()
  if (mode == "fetch") { fetch(); exit 0 }
  search()
  printf "Source: %s\n", NAME
  if (!NH) { printf "No results.\n"; exit 0 }
  for (i = 1; i <= NH; i++) {
    printf "\n%d. %s\n   %s\n", i, HT[i], HU[i]
    if (HS[i] != "") printf "   %s\n", HS[i]
  }
}'
# --- shared core: end ---

usage() {
  echo 'usage: sh web-search.sh [-n COUNT] WORDS...   (COUNT 1 to 10, default 8)' >&2
  exit 1
}

want=8
while [ $# -gt 0 ]; do
  case $1 in
    -n) [ $# -ge 2 ] || usage; want=$2; shift 2 ;;
    -n*) want=${1#-n}; shift ;;
    --) shift; break ;;
    -h | --help) usage ;;
    *) break ;;
  esac
done
case $want in '' | *[!0-9]*) usage ;; esac
if [ "$want" -lt 1 ] || [ "$want" -gt 10 ]; then usage; fi
case $* in *[![:space:]]*) ;; *) usage ;; esac
command -v curl >/dev/null 2>&1 || { echo 'web-search: curl is not installed; install curl first.' >&2; exit 2; }

open_tmp
printf '%s\n' "$*" | json_text >"$tmp/q"
echo >>"$tmp/q"
sid=$(printf '%08x%08x' "$$" "$(awk 'BEGIN { srand(); print srand() }')")
: >"$tmp/why"
for src in exa parallel firecrawl anysearch; do
  st=0
  case $src in
    exa)
      name=Exa
      fill '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"web_search_exa","arguments":{"query":"@Q@","numResults":'"$want"',"objective":"@Q@"}}}' "$tmp/q" >"$tmp/req"
      mcp_call https://mcp.exa.ai/mcp "$tmp/req" 20 || st=$?
      ;;
    parallel)
      name=Parallel
      fill '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"web_search","arguments":{"objective":"@Q@","search_queries":["@Q@"],"session_id":"'"$sid"'"}}}' "$tmp/q" >"$tmp/req"
      mcp_call https://search.parallel.ai/mcp "$tmp/req" 20 || st=$?
      ;;
    firecrawl)
      name=Firecrawl
      fill '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"firecrawl_search","arguments":{"query":"@Q@","limit":'"$want"'}}}' "$tmp/q" >"$tmp/req"
      mcp_call https://mcp.firecrawl.dev/v2/mcp "$tmp/req" 20 || st=$?
      ;;
    anysearch)
      name=AnySearch
      fill '{"query":"@Q@","max_results":'"$want"'}' "$tmp/q" >"$tmp/req"
      curl -sS --connect-timeout 10 -m 20 --max-filesize 4194304 -A "$UA" -D - -H 'Content-Type: application/json' \
        --data-binary "@$tmp/req" -w '\n%{http_code}' https://api.anysearch.com/v1/search >"$tmp/said" 2>/dev/null || {
        rc=$?
        curl_why "$rc" >"$tmp/out"
        st=3
      }
      ;;
  esac
  if [ "$st" = 0 ]; then
    awk -v kind="$src" -v mode=search -v want="$want" -v excerpt=1200 -v NAME="$name" "$READ" "$tmp/said" >"$tmp/out"
    st=$?
  fi
  if [ "$st" = 0 ]; then
    cat "$tmp/out"
    exit 0
  fi
  if [ "$st" = 4 ]; then echo 'rate limited' >"$tmp/out"; fi
  { printf '  %s: ' "$name"; cat "$tmp/out"; } >>"$tmp/why"
done
{ echo 'web-search: no service answered.'; cat "$tmp/why"; } >&2
exit 3
