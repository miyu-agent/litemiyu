"""输入框里打字和编辑的一段按键（2026-12-01 帮手一百一十九，照帮手一百一十四的原型）：排函数录「打字和编辑」那一段走法
（`tools/walks.py`）、自检里「说一轮再打几个字」（`tools/selfcheck.py`）用。

一个字一个字地敲（隔几十毫秒，像人打字），中间夹着退格、按词删（`Ctrl+W`、`Alt+退格`）、左右挪、按词挪（`Ctrl+←→`）、
`Home`/`End`、`Ctrl+A`、`Delete`、换行（`Alt+Enter`、`Ctrl+J`）、多行里上下挪、斜杠命令的列表（筛、上下挑、`Tab` 补全、`Esc`
关上）、上下翻输入历史、`Ctrl+R` 开历史列表。打的字有英文、中文、全角标点，结尾是中文和表情。只发按键、读伪终端，不认屏幕上
画了什么（录函数的走法只要走到，量的一方另外核对）。只用标准库。
"""

import os
import random

import realuse

KEYS = {
    "left": b"\x1b[D", "right": b"\x1b[C", "up": b"\x1b[A", "down": b"\x1b[B", "word_left": b"\x1b[1;5D",
    "word_right": b"\x1b[1;5C", "home": b"\x1b[H", "end": b"\x1b[F", "delete": b"\x1b[3~", "backspace": b"\x7f",
    "ctrl_w": b"\x17", "alt_backspace": b"\x1b\x7f", "alt_enter": b"\x1b\r", "ctrl_j": b"\n", "ctrl_a": b"\x01",
    "tab": b"\t", "ctrl_end": b"\x1b[1;5F", "ctrl_r": b"\x12", "esc": b"\x1b",
}


def press(fd, pump, *names, gap=0.08):
    """依次按这几个键，每按一个读 `gap` 秒。"""
    for name in names:
        os.write(fd, KEYS[name])
        pump(fd, gap)


def type_text(fd, pump, text, gap=0.03):
    """一个字一个字地敲 `text`。"""
    for ch in text:
        os.write(fd, ch.encode())
        pump(fd, gap)


def clear(fd, pump):
    """光标挪到最后，按词删、再退格到空（几行的也删得干净）。"""
    press(fd, pump, "end", "ctrl_end")
    for _ in range(4):
        press(fd, pump, "ctrl_w", "ctrl_w", "ctrl_w", "ctrl_w", "ctrl_w", gap=0.03)
    for _ in range(40):
        os.write(fd, KEYS["backspace"])
    pump(fd, 0.5)


def edit(fd, pump, seed=3):
    """打两百字上下（中英文、全角标点）并编辑：退格、按词删、左右挪、按词挪、Home/End、Ctrl+A、Delete、两种换行、多行里
    上下挪；最后删空。"""
    rng = random.Random(seed)
    type_text(fd, pump, "hello world, this is a test of typing in the box ")
    type_text(fd, pump, realuse.chinese(rng, 50))
    type_text(fd, pump, " mixed 中英文 text 和标点，。！")
    press(fd, pump, "backspace", "backspace", "backspace", "backspace", "backspace")
    press(fd, pump, "ctrl_w", "alt_backspace")
    press(fd, pump, "left", "left", "left", "left", "left", "right", "right")
    press(fd, pump, "word_left", "word_left", "word_left", "word_right")
    press(fd, pump, "home", "end", "ctrl_a", "end", "delete", "left", "delete")
    press(fd, pump, "alt_enter")
    type_text(fd, pump, "第二行 second line")
    press(fd, pump, "ctrl_j")
    type_text(fd, pump, "第三行")
    press(fd, pump, "up", "up", "down", "home", "end")
    type_text(fd, pump, realuse.chinese(rng, 40) + " more words here 结尾🙂")
    pump(fd, 1.0)
    clear(fd, pump)


def slash(fd, pump):
    """斜杠命令的列表：敲 `/mo` 筛、上下挑、`Tab` 补全；`/new d` 补全；只敲 `/` 再 `Esc` 关上。每样做完删空。"""
    type_text(fd, pump, "/mo")
    pump(fd, 0.5)
    press(fd, pump, "down", "up", "tab")
    pump(fd, 0.5)
    clear(fd, pump)
    type_text(fd, pump, "/new d")
    press(fd, pump, "tab")
    pump(fd, 0.5)
    clear(fd, pump)
    type_text(fd, pump, "/")
    pump(fd, 0.5)
    press(fd, pump, "esc")
    pump(fd, 0.5)
    clear(fd, pump)


def history(fd, pump):
    """说过话以后：↑↓ 翻输入历史，删空；`Ctrl+R` 开历史列表、上下挑、`Esc` 关上；再打几个字。"""
    press(fd, pump, "up", gap=0.4)
    press(fd, pump, "up", "down", "down", gap=0.4)
    clear(fd, pump)
    press(fd, pump, "ctrl_r", gap=0.8)
    press(fd, pump, "up", "down", gap=0.4)
    press(fd, pump, "esc", gap=0.8)
    clear(fd, pump)
    type_text(fd, pump, "再打几个字 again 🙂")
    pump(fd, 2.0)


def few(fd, pump, seed=5):
    """打几十个字（英文、中文）、退格几下、左右挪、按词挪、Home/End，再一个个退格删空（不发出去）：自检里「再打几个字」。"""
    rng = random.Random(seed)
    text = realuse.words(rng, 6)[:40] + realuse.chinese(rng, 30)[:30]
    type_text(fd, pump, text)
    press(fd, pump, *(["backspace"] * 5 + ["left"] * 6 + ["right"] * 3 + ["word_left"] * 2 + ["word_right", "home", "end"]),
          gap=0.05)
    for _ in range(len(text) + 5):
        os.write(fd, KEYS["backspace"])
        pump(fd, 0.01)
    pump(fd, 1.0)
