#!/usr/bin/env python3
"""把 `perf record` 的样本照函数名分成几大块（帮手三十二，2026-11-26；第 7 项「CPU 花在哪」）。

    perfsplit.py <perf.data> [--children]

不带 `--children`：每个样本算给它正在跑的那个函数（自身），照函数名分块；内存拷贝、分配器这些公用的单列一块（谁调的看
`--children`）。带 `--children`（录的时候要 `--call-graph dwarf`）：照调用栈，样本算给栈上最靠近叶子的、认得出是哪一块的那一层
（例如 `memcpy` 在 `Body::encode` 底下就算拼请求体），各块之和是 100%。

块（照函数名里的片段认，先认先得）：拼请求体和读日志、TLS、解析流式回答、界面重画和 Markdown 排版、写日志、子代理和会话间传话、
内核、内存拷贝和分配器、别的。
"""

import collections
import re
import subprocess
import sys

BLOCKS = [
    ("拼请求体、读日志（JSON 转写、估用量）", re.compile(r"lm2_json|lm2_core::record|lm2_core::turn::body|turn::estimate|turn::compact::used|fill_lens|lm_kernel::.*(assemble|render|history|estimate)|lm_engine::.*(assemble|wire|body)|serde_json::ser|BufReader<std::fs::File>")),
    ("TLS 加密解密", re.compile(r"ring_core|rustls|aes_gcm|gcm_|chacha")),
    ("解析流式回答（SSE、增量）", re.compile(r"lm2_net::sse|lm2_core::drivers|decode|lm2_core::openai|lm_kernel::.*stream|eventsource|lm2_ui::core::engine::relay")),
    ("界面重画、Markdown 排版", re.compile(r"lm2_ui::(markdown|ui|run::frame|screen|theme|linebreak|cells|transcript|human)|litemiyu::(ui|markdown|screen|render|app)|ratatui|unicode_width|unicode_segmentation|pulldown_cmark|tui::")),
    ("写日志", re.compile(r"lm2_core::store::log|Log>::append|store::write|lm_engine::.*store")),
    ("子代理、会话间传话", re.compile(r"agents|children|mpmc|mpsc|Channel<")),
    ("内存拷贝、分配器", re.compile(r"^(memcpy|memmove|memset|__libc_malloc_impl|__libc_free|__libc_realloc|alloc_slot|malloc|free|realloc|__lock|__unlock|enframe|get_meta)")),
]


def classify(name):
    for label, pattern in BLOCKS:
        if pattern.search(name):
            return label
    return None


def flat(path):
    out = subprocess.run(["perf", "report", "-i", path, "--no-children", "--sort", "sym", "--stdio", "-q"],
                         capture_output=True, text=True, check=True).stdout
    total = collections.Counter()
    for line in out.splitlines():
        m = re.match(r"\s*([\d.]+)%\s+\[(.)\]\s+(.*)$", line)
        if not m:
            continue
        pct, kind, name = float(m.group(1)), m.group(2), m.group(3).strip()
        label = "内核" if kind == "k" else (classify(name) or "别的")
        total[label] += pct
    return total


def stacks(path):
    """`perf script` 的调用栈：每个样本照最靠近叶子的认得出的那一层分块；内核的叶子照它上面用户态的那一层分。"""
    out = subprocess.Popen(["perf", "script", "-i", path, "-F", "ip,sym"], stdout=subprocess.PIPE, text=True,
                           errors="replace")
    total = collections.Counter()
    frames = []

    def flush():
        if not frames:
            return
        kernel = frames[0][1]
        label = None
        for name, _ in frames:
            label = classify(name)
            if label and label != "内存拷贝、分配器":
                break
            label = None
        if label is None:
            label = "内核" if kernel else (classify(frames[0][0]) or "别的")
        total[label] += 1

    for line in out.stdout:
        line = line.rstrip("\n")
        if not line.strip():
            flush()
            frames = []
            continue
        parts = line.strip().split(None, 1)
        name = parts[1] if len(parts) > 1 else "?"
        kernel = parts[0].startswith("ffff")
        frames.append((name, kernel))
    flush()
    out.wait()
    n = sum(total.values()) or 1
    return collections.Counter({k: 100.0 * v / n for k, v in total.items()})


def main():
    path = sys.argv[1]
    total = stacks(path) if "--children" in sys.argv else flat(path)
    for label, pct in total.most_common():
        print(f"{pct:6.1f}%  {label}")


if __name__ == "__main__":
    main()
