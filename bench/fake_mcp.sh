#!/bin/sh
# 本机的假 MCP 服务（排函数的「MCP 说一句、调一次」那一段、bench/mcp.py 用；照帮手十八的 h18/compare/fake.sh 简化）：标准输入
# 输出上一行一条 JSON-RPC。只认旧时代的握手（`server/discover` 回「没有这个方法」，程序接着照 `initialize` 握手），有一件只读
# 的工具 `echo`，把 `text` 原样回。给了第一个参数的，收到的每一行记进那个文件（核对程序真的调到了）。
log=$1
while IFS= read -r line; do
  [ -n "$log" ] && printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"bench","version":"1"}}}\n' "$id" ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"echo","description":"Says it back.","inputSchema":{"type":"object","required":["text"],"properties":{"text":{"type":"string"}}},"annotations":{"readOnlyHint":true}}]}}\n' "$id" ;;
    *'"method":"tools/call"'*)
      text=$(printf '%s\n' "$line" | sed -n 's/.*"text":"\([^"]*\)".*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s"}]}}\n' "$id" "$text" ;;
    *'"id"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id" ;;
  esac
done
