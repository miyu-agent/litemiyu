#!/usr/bin/env python3
"""把 `long.py` 的 JSON 写成表（Markdown）：每 10 轮的曲线摘要、到哪一轮不再涨、最后稳在多少、最高多少、哪种操作涨得最多、
描述符/线程/子进程有没有只增不减、闲着时的唤醒。给了两份的（新、发行版）并排。

用法：long_report.py <新.json> [<发行版.json>]
"""

import json
import sys


def load(path):
    with open(path) as f:
        return json.load(f)


def plateau(rows, key, tol=0.05):
    """从哪个量点起，后面所有的值都不超过「最后一个值 × (1+tol)」、也不再比那一点高出 tol：交回那一点的轮数。"""
    vals = [(r["talks"], r[key]) for r in rows if r.get(key) is not None]
    if not vals:
        return None
    final = vals[-1][1]
    for i, (t, v) in enumerate(vals):
        rest = [x for _, x in vals[i:]]
        if max(rest) <= max(v, final) * (1 + tol) and v >= final * (1 - tol):
            return t
    return vals[-1][0]


def monotonic(rows, key):
    vals = [r[key] for r in rows if r.get(key) is not None]
    if len(vals) < 3:
        return "量点太少"
    drops = sum(1 for a, b in zip(vals, vals[1:]) if b < a)
    rises = sum(1 for a, b in zip(vals, vals[1:]) if b > a)
    return f"{vals[0]} → 最高 {max(vals)} → {vals[-1]}（涨 {rises} 次、降 {drops} 次）"


def curve(r, label):
    rows = r["rows"]
    out = [f"#### {label}：`{r['binary']['path']}`（{r['binary']['bytes']} 字节），种子 {r['seed']}", "",
           "| 量点 | 步 | t (s) | RSS | PSS | 匿名 | VmHWM | 2 ms 采到的最高 | 线程 | 描述符 | 子进程（僵尸） | 数据目录 | CPU (ms) | 写盘 | 请求 | 压缩 |",
           "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|---:|---:|"]
    for x in rows:
        out.append(f"| {x['tag']} | {x['step']} | {x['t']} | {x['rss_kb']} | {x['pss_kb']} | {x['anon_kb']} | {x['hwm_kb']} | {x['peak_2ms_kb']} | {x['threads']} | {x['fds']} | {x['children']}（{x['zombies']}） | {x['data_kb']} | {x['cpu_ms']} | {x['write_bytes_kb']} | {x['requests']} | {x['summaries']} |")
    out.append("")
    out.append("单位：内存、数据目录、写盘都是 kB。")
    return out


def summary(r):
    rows = r["rows"]
    last = rows[-1]
    return {
        "最后的 RSS": last["rss_kb"], "最后的 PSS": last["pss_kb"], "最后的匿名": last["anon_kb"],
        "RSS 不再涨的轮数": plateau(rows, "rss_kb"), "匿名不再涨的轮数": plateau(rows, "anon_kb"),
        "VmHWM": max(x["hwm_kb"] for x in rows), "2 ms 采到的最高": r["peak_2ms"]["kb"], "最高那一下在": r["peak_2ms"]["at"],
        "线程": monotonic(rows, "threads"), "描述符": monotonic(rows, "fds"), "子进程": monotonic(rows, "children"),
        "僵尸最多": max(x["zombies"] for x in rows), "数据目录": monotonic(rows, "data_kb"),
        "CPU (ms)": last["cpu_ms"], "写盘 (kB)": last["write_bytes_kb"], "说话轮数": last["talks"], "步数": last["step"],
        "请求": r["requests"], "压缩": r["summaries"], "崩了": r["crashed"] or "没有", "毛病": len(r["findings"]),
    }


def per_op(r):
    ev = r["events"]
    stats = {}
    for e in ev:
        if e["anon_before"] is None or e["anon_after"] is None:
            continue
        s = stats.setdefault(e["op"], {"n": 0, "grow": [], "kept": [], "secs": []})
        s["n"] += 1
        s["grow"].append(e["anon_after"] - e["anon_before"])
        s["secs"].append(e["secs"])
        if e.get("anon_10_later") is not None:
            s["kept"].append(e["anon_10_later"] - e["anon_before"])
    rows = []
    for op, s in stats.items():
        g = sorted(s["grow"])
        rows.append((sum(g) / len(g), op, s["n"], g[len(g) // 2], g[-1], (sum(s["kept"]) / len(s["kept"])) if s["kept"] else None, sum(s["secs"]) / len(s["secs"])))
    rows.sort(reverse=True)
    out = ["| 操作 | 次数 | 匿名涨（平均） | 中位数 | 最多 | 十步以后比这一步之前（平均） | 一步用时 (s) |", "|---|---:|---:|---:|---:|---:|---:|"]
    for mean, op, n, med, mx, kept, secs in rows:
        out.append(f"| {op} | {n} | {mean:.0f} | {med} | {mx} | {'—' if kept is None else f'{kept:.0f}'} | {secs:.2f} |")
    return out


def idle(r):
    i = r.get("idle")
    if not i:
        return ["闲着时没有采 strace。"]
    if "error" in i:
        return [f"strace 没采成：{i['error']}"]
    out = []
    if i.get("voluntary_switches") is not None:
        out += [f"闲着 {i['seconds']} 秒里每条线程自愿让出 CPU 的次数（`/proc/<pid>/task/*/status`，醒一次、再睡下算一次）：", "",
                "| 线程 | 次数 |", "|---|---:|"]
        out += [f"| {k} | {v} |" for k, v in sorted(i["voluntary_switches"].items(), key=lambda x: -x[1])]
        out.append("")
    if not i["per_thread"]:
        out.append(f"strace 没采到（{i.get('strace_stderr', '').strip()[:200] or '没有输出'}）。")
        return out
    out += [f"闲着采了 {i['seconds']} 秒（`strace -f`）。每条线程的系统调用次数：", "", "| 线程 | 次数 |", "|---|---:|"]
    for k, v in sorted(i["per_thread"].items(), key=lambda x: -x[1]):
        out.append(f"| {k} | {v} |")
    out += ["", "| 线程:调用 | 次数 |", "|---|---:|"]
    for k, v in sorted(i["calls"].items(), key=lambda x: -x[1])[:20]:
        out.append(f"| {k} | {v} |")
    return out


def main():
    rs = [load(p) for p in sys.argv[1:]]
    labels = ["新程序", "发行版"][: len(rs)]
    print("### 摘要\n")
    sums = [summary(r) for r in rs]
    print("| 项 | " + " | ".join(labels) + " |")
    print("|---|" + "---|" * len(rs))
    for key in sums[0]:
        print(f"| {key} | " + " | ".join(str(s.get(key)) for s in sums) + " |")
    print()
    for r, label in zip(rs, labels):
        print("\n".join(curve(r, label)))
        print()
        print(f"#### {label}：每种操作让匿名内存涨了多少（kB，这一步前后各读一次 smaps_rollup）\n")
        print("\n".join(per_op(r)))
        print()
        print(f"#### {label}：闲着时\n")
        print("\n".join(idle(r)))
        print()
        print(f"#### {label}：打字（输入框打两个字到画出来，ms）\n")
        t = r["typing_ms"]
        if t:
            print(f"样本 {len(t)}，中位数 {t[len(t) // 2]}，p90 {t[int(len(t) * 0.9)]}，最慢 {t[-1]}。")
        print()
        if r["findings"]:
            print(f"#### {label}：剧本里记下的毛病\n")
            print("| 步 | 操作 | 严重 | 什么 | 细节 |\n|---:|---|---|---|---|")
            for f in r["findings"]:
                print(f"| {f['step']} | {f['op']} | {f['severity']} | {f['what']} | {str(f['detail'])[:160].replace('|', '/').replace(chr(10), ' ')} |")
            print()


if __name__ == "__main__":
    main()
