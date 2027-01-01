#!/usr/bin/env python3
"""把 LiteMiyu 2026.12.3 和 mi 的对比画成一张条形图，发布说明用。

用法：versions_chart.py <输出目录>

数据是同一个目录里的 `versions.json`。七个项目各占一块，每块里旧版和新版用同一把从 0 起的尺子，块和块之间不能比长短；右边写新版少了
百分之几。安装所需硬盘多一条：加上可选的 `mi-config`（配置界面）和 `mi-mcp`（MCP）。颜色、字体、出图的做法照 `light_use_chart.py`。
中文、英文各有浅色、深色，文件名是 `perf-versions-<语言>-<配色>.webp`。
"""

import html
import json
import sys
from pathlib import Path

import light_use_chart as base

DATA = Path(__file__).resolve().parent / "versions.json"
HEAD = {
    "zh": ("mi 和 LiteMiyu", "同一台机器，照同一段真实的使用记录工作 30 分钟。越少越好。"),
    "en": ("mi and LiteMiyu", "The same machine, replaying the same 30 minutes of real use. Less is better."),
}
FULL = {"zh": "mi（加配置界面和 MCP）", "en": "mi (with settings and MCP)"}
TITLE, LABEL, VALUE, LESS = 170, 176, 76, 56
ROW, GAP, TOP = 22, 17, 64


def page(metrics, lang, theme):
    c, (title, subtitle) = base.THEMES[theme], HEAD[lang]
    track = base.WIDTH - 2 * base.PAD - TITLE - LABEL - VALUE - LESS
    blocks, height = [], 2 * base.PAD + TOP
    for m in metrics:
        raw = m.get("raw", m)
        rows = [("mi", m["new"], raw["new"], c["accent"], True)]
        if "full" in m:
            rows.append((FULL[lang], m["full"], raw["full"], c["accent"], True))
        rows.append(("LiteMiyu", m["old"], raw["old"], c["bar"], False))
        old, cells = float(raw["old"]), []
        for name, text, value, color, ours in rows:
            ink, weight = (c["ink"], 600) if ours else (c["ink2"], 400)
            less = f"−{round((1 - float(value) / old) * 100)}%" if ours else ""
            cells.append(
                f'<div class="row" style="color:{ink};font-weight:{weight}"><div class="name">{html.escape(name)}</div>'
                f'<div class="track"><div class="bar" style="width:{round(track * float(value) / old)}px;background:{color}"></div>'
                f'<div class="value">{html.escape(m["form"].format(text))}</div></div><div class="less">{less}</div></div>'
            )
        blocks.append(f'<div class="block"><div class="ptitle">{html.escape(m["title"][lang])}</div><div>{"".join(cells)}</div></div>')
        height += len(rows) * ROW + GAP
    css = f"""
html,body{{margin:0;background:{c['bg']}}}
body{{width:{base.WIDTH}px;height:{height}px;font-family:"Noto Sans CJK SC","Noto Sans","Segoe UI",sans-serif;color:{c['ink']}}}
.wrap{{padding:{base.PAD}px}}
h1{{margin:0;font-size:20px;line-height:28px;font-weight:600}}
.sub{{font-size:13px;line-height:20px;color:{c['muted']};height:{TOP - 28}px}}
.block{{display:flex;border-top:1px solid {c['rule']};padding:8px 0}}
.ptitle{{width:{TITLE}px;flex:none;font-size:13.5px;line-height:{ROW}px;font-weight:600}}
.row{{display:flex;align-items:center;height:{ROW}px;font-size:12.5px;white-space:nowrap}}
.name{{width:{LABEL}px;flex:none}}
.track{{display:flex;align-items:center;width:{track + VALUE}px;flex:none}}
.bar{{height:12px;border-radius:0 3px 3px 0;flex:none}}
.value{{margin-left:6px}}
.less{{width:{LESS}px;text-align:right}}
.value,.less{{font-variant-numeric:tabular-nums}}
"""
    return (
        f'<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><title>{html.escape(title)}</title><style>{css}</style></head>'
        f'<body><div class="wrap"><h1>{html.escape(title)}</h1><div class="sub">{html.escape(subtitle)}</div>{"".join(blocks)}</div></body></html>'
    ), height


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    metrics = json.loads(DATA.read_text())["metrics"]
    base.shoot([(f"perf-versions-{lang}-{theme}", *page(metrics, lang, theme)) for lang in HEAD for theme in base.THEMES], Path(sys.argv[1]))


if __name__ == "__main__":
    main()
