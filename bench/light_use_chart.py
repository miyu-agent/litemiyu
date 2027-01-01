#!/usr/bin/env python3
"""把 README 的「轻度使用」测试结果画成一张条形图。

用法：light_use_chart.py <输出目录> [--html-only]

数据是同一个目录里的 `light-use.json`（照 `docs/性能测试.md` 那张表原样抄的数字）。图里有三个小图：内存（PSS
中位数）、CPU 占整机、安装占用。每张图有中文、英文两种文字和浅色、深色两种配色，一共四张，文件名是
`perf-light-use-<语言>-<配色>.webp`，README 用的那一份放在 `docs/assets/`：

    python3 -I bench/light_use_chart.py docs/assets

做法：先写成一份不依赖外部资源的 HTML，再用无头的 Chromium（或 Chrome）截成 PNG，最后用 `cwebp` 无损转成
WebP。中间文件放在输出目录下一个临时目录里，做完删掉。加 `--html-only` 只把四份 HTML 写进输出目录，不截图。

画法：横向条形，线性刻度，从 0 起；条的右边直接写数值，写法和表里一样；每个小图里从小到大排。mi 的条用强调色（紫），
Miyu 用第二种强调色（青绿），这两家的名字和数值加粗（JSON 里的 `mark`）；其余的用同一种中性灰。图是实底（浅色白底，
深色用 GitHub 深色页面的底色），四周留边距，在看图软件里单独打开也看得清。表里没有数的（hermes agent 的安装占用）在那个
小图里不画，也不另写说明。最下面一行写明 mi 的数据来自哪个版本（JSON 里的 `note`）。这个脚本不改数。
"""

import html
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

DATA = Path(__file__).resolve().parent / "light-use.json"

HEAD = {
    "zh": ("轻度使用", "14 款 Harness 在同一台机器、同一套条件下，各自照同一段真实的使用记录干 30 分钟活。越少越好。"),
    "en": (
        "Light use",
        "14 harnesses on the same machine under the same conditions, each replaying the same 30 minutes of real use. "
        "Less is better.",
    ),
}

# 小图：(JSON 里的键, {语言: 标题}, 数值的写法)
PANELS = [
    ("memory_mib", {"zh": "内存（PSS 中位数）", "en": "Memory (median PSS)"}, "{} MiB"),
    ("cpu_percent", {"zh": "CPU 占整机", "en": "CPU (share of machine)"}, "{}%"),
    ("install_mib", {"zh": "安装占用（含需要的运行时）", "en": "Install size (with any runtime it needs)"}, "{} MiB"),
]

THEMES = {
    "light": {
        "bg": "#ffffff",
        "ink": "#0b0b0b",
        "ink2": "#52514e",
        "muted": "#6f6d68",
        "bar": "#a8a69e",
        "accent": "#6250d6",
        "accent2": "#12877a",
        "rule": "#d8d6cf",
    },
    "dark": {
        "bg": "#0d1117",  # GitHub 深色页面的底色
        "ink": "#f0efec",
        "ink2": "#c3c2b7",
        "muted": "#9a9891",
        "bar": "#6f6d68",
        "accent": "#9085e9",
        "accent2": "#45c1ae",
        "rule": "#3a3a3f",
    },
}

WIDTH = 860  # CSS 像素；截图时放大两倍。
PAD = 20
TOP = 64  # 标题和副标题
FOOT = 34  # 最下面的说明
ROW = 22
PANEL_HEAD = 30
PANEL_GAP = 26
LABEL = 120
VALUE = 96


def name_of(app, lang):
    name = app["name"]
    return name[lang] if isinstance(name, dict) else name


def number(text):
    """表里的写法（带千分位的逗号）换成数，只用来排序和定条的长短。"""
    return float(text.replace(",", ""))


def panel(key, titles, form, apps, lang, theme):
    """一个小图，交回 (HTML, 高度)。"""
    rows = sorted(
        ((name_of(a, lang), number(a[key]), a.get(key + "_text") or form.format(a[key]), a.get("mark")) for a in apps if a[key] is not None),
        key=lambda row: row[1],
    )
    width = WIDTH - 2 * PAD
    track = width - LABEL - VALUE
    top = max(value for _, value, _, _ in rows) or 1
    out = [f'<div class="panel"><div class="ptitle">{html.escape(titles[lang])}</div>']
    for name, value, text, mark in rows:
        # 条从 0 起、照比例；不是 0 的至少画 2 像素，看得见这一条在。
        length = 0 if value == 0 else max(2, round(track * value / top))
        color = theme[mark] if mark else theme["bar"]
        weight = "600" if mark else "400"
        ink = theme["ink"] if mark else theme["ink2"]
        out.append(
            f'<div class="row"><div class="name" style="font-weight:{weight};color:{ink}">{html.escape(name)}</div>'
            f'<div class="track" style="width:{track}px"><div class="bar" style="width:{length}px;background:{color}"></div>'
            f'<div class="value" style="font-weight:{weight};color:{ink}">{html.escape(text)}</div></div></div>'
        )
    height = PANEL_HEAD + len(rows) * ROW
    out.append("</div>")
    return "".join(out), height


def page(apps, note, lang, theme_name):
    theme = THEMES[theme_name]
    title, subtitle = HEAD[lang]
    parts = [panel(key, titles, form, apps, lang, theme) for key, titles, form in PANELS]
    height = PAD + TOP + sum(h for _, h in parts) + (len(parts) - 1) * PANEL_GAP + FOOT + PAD
    font = '"Noto Sans CJK SC", "Noto Sans", "Segoe UI", sans-serif'
    css = f"""
html,body{{margin:0;background:{theme['bg']}}}
body{{width:{WIDTH}px;height:{height}px;font-family:{font};color:{theme['ink']};-webkit-font-smoothing:antialiased}}
.wrap{{padding:{PAD}px}}
h1{{margin:0;font-size:20px;line-height:28px;font-weight:600}}
.sub{{font-size:13px;line-height:20px;color:{theme['muted']};height:{TOP - 28}px}}
.note{{font-size:12px;line-height:20px;margin-top:{FOOT - 20}px;color:{theme['muted']}}}
.panel+.panel{{margin-top:{PANEL_GAP}px}}
.ptitle{{font-size:13px;line-height:20px;height:{PANEL_HEAD - 7}px;margin-bottom:6px;font-weight:600;
border-bottom:1px solid {theme['rule']}}}
.row{{display:flex;align-items:center;height:{ROW}px;font-size:12.5px}}
.name{{width:{LABEL}px;flex:none;white-space:nowrap}}
.track{{position:relative;display:flex;align-items:center;height:{ROW}px}}
.bar{{height:12px;border-radius:0 3px 3px 0;flex:none}}
.value{{margin-left:6px;white-space:nowrap;font-variant-numeric:tabular-nums}}
"""
    doc = (
        f'<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><title>{html.escape(title)}</title>'
        f"<style>{css}</style></head><body><div class=\"wrap\"><h1>{html.escape(title)}</h1>"
        f'<div class="sub">{html.escape(subtitle)}</div>{"".join(h for h, _ in parts)}<div class="note">{html.escape(note[lang])}</div></div></body></html>'
    )
    return doc, height


def shoot(pages, out):
    """`pages` 是一组 (名字, HTML, 高度)：逐张截图，写成 `<名字>.webp` 放进 `out`。"""
    browser = shutil.which("chromium") or shutil.which("google-chrome-stable")
    cwebp = shutil.which("cwebp")
    if not browser or not cwebp:
        sys.exit("需要 chromium（或 google-chrome-stable）和 cwebp")
    # 中间文件和浏览器的用户目录都放在输出目录下的临时目录里；不连调试口，不会碰到机器上别的浏览器。
    with tempfile.TemporaryDirectory(prefix=".light-use-", dir=out) as work:
        work = Path(work)
        for name, doc, height in pages:
            source = work / f"{name}.html"
            source.write_text(doc)
            png = work / f"{name}.png"
            subprocess.run(
                [
                    browser,
                    "--headless=new",
                    "--no-sandbox",
                    "--disable-gpu",
                    "--hide-scrollbars",
                    f"--user-data-dir={work / 'profile'}",
                    "--force-device-scale-factor=2",
                    f"--window-size={WIDTH},{height}",
                    f"--screenshot={png}",
                    source.as_uri(),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            subprocess.run([cwebp, "-quiet", "-lossless", "-z", "9", str(png), "-o", str(out / f"{name}.webp")], check=True)
            print(name, height)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        sys.exit(__doc__)
    out = Path(args[0])
    out.mkdir(parents=True, exist_ok=True)
    data = json.loads(DATA.read_text())
    pages = [(f"perf-light-use-{lang}-{theme}", *page(data["apps"], data["note"], lang, theme)) for lang in ("zh", "en") for theme in THEMES]
    if "--html-only" in sys.argv:
        for name, doc, _ in pages:
            (out / f"{name}.html").write_text(doc)
        return
    shoot(pages, out)


if __name__ == "__main__":
    main()
