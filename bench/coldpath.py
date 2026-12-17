#!/usr/bin/env python3
"""排函数的剧本没盖到的界面头一次打开时，多进来多少代码页、只读数据页（2026-11-28 帮手六十二，照帮手五十七的 `coldpath.py` 改的）。

    python3 -I bench/coldpath.py <程序>… [--runs 2] [--steps config,help,…] [--json 文件]

每一步各起一个新的进程（同 `redlines.py` 的 `start`：新的数据目录、HTTPS 假服务器、说一句「你好」、闲下来），量一次代码页、只读
数据页的 RSS（`realuse.memory` 的 `parts_kb`）和缺页次数（`/proc/<pid>/stat` 的 minflt、majflt），做这一步，等画出来、闲 2 秒，
再量一次，交回两次的差。每一步各用自己的进程：前一步带进来的页不算到后一步头上。几个程序交替。

几步（[`STEPS`]）：
- `none`：什么都不做，闲 3 秒（对照：说完一句以后自己还会进来的页）；
- `menu`：敲一个 `/`，命令列表弹出来，按 Esc 关掉（下面几步都先敲命令，命令列表那一路算在它们头上，这一步单看它）；
- `config`：`/config` 开设置页，进第一页「通用」、往下挪十格，回主菜单，往下一格进第二页，回主菜单，关掉；
- `help`：`/help` 开帮助框，关掉；
- `model`：`/model` 开模型列表，关掉；
- `sessions`：`/sessions` 开会话列表，关掉；
- `files`：`/files` 开改过的文件那一页（这个会话里没改过文件，是空的那一页），关掉；
- `patch`：让假模型经命令 `litemiyu tool apply_patch` 改一次文件、再用 `view` 看一次，等她接着说完（`bench/fake_patch.py`；2026-12-14
  CT-3d 换掉原来在抽屉里答一次 `ask_user` 的 `ask`，CT-3 删了提问）。

假模型的回答照 `fake_model.py`，`patch` 那一步另认的一句话照 `fake_patch.py`。不连外网。
"""

import argparse
import json
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fake_patch  # noqa: E402
import pty_run  # noqa: E402
import realuse  # noqa: E402
import redlines  # noqa: E402
import vt  # noqa: E402

ROOT = os.path.expanduser("~/.cache/litemiyu-try/runs")
DOWN, ESC = b"\x1b[B", b"\x1b"
fake_patch.install()


class Term:
    """读伪终端、还原屏幕（`vt.Screen`），等屏幕上出现、消失某段字。"""

    def __init__(self, fd):
        self.fd = fd
        self.screen = vt.Screen(pty_run.ROWS, pty_run.COLS)

    def pump(self, seconds):
        self.screen.feed(pty_run.pump(self.fd, seconds))

    def text(self):
        return self.screen.text()

    def press(self, keys, settle=0.3):
        os.write(self.fd, keys)
        self.pump(settle)

    def wait(self, ok, what, seconds=20.0):
        for _ in range(int(seconds / 0.2)):
            if ok(self.text()):
                return
            self.pump(0.2)
        raise SystemExit(f"没等到{what}：\n{self.text()}")

    def command(self, name):
        os.write(self.fd, name.encode())
        self.pump(0.3)
        os.write(self.fd, b"\r")


def step_config(term):
    term.command("/config")
    term.wait(lambda s: "Enter 进入" in s, "设置页的主菜单")
    term.press(b"\r", 1.0)
    term.wait(lambda s: "◉ 通用" in s, "通用页")
    for _ in range(10):
        term.press(DOWN, 0.1)
    term.press(ESC, 1.0)
    term.wait(lambda s: "Enter 进入" in s, "回主菜单")
    term.press(DOWN, 0.3)
    term.press(b"\r", 1.5)
    term.press(ESC, 1.0)
    term.wait(lambda s: "Enter 进入" in s, "第二页回主菜单")
    term.press(ESC, 1.0)
    term.wait(lambda s: "● 配置" not in s, "关上设置页")


def step_overlay(name, mark=None):
    def run(term):
        term.command(name)
        if mark:
            term.wait(lambda s: mark in s, f"{name} 画出来")
        else:
            term.pump(1.5)
        term.press(ESC, 1.0)
    return run


def step_patch(term):
    # 三次请求（命令、`view`、说一句）都回完、最后那句画出来，补丁真的写成了（工作目录是 `redlines.start` 的 `work`）。两次工具
    # 调用在界面上收成一行，屏幕上更早的那句回答可能已经翻上去了，所以不照屏幕上的工具名、回答的句数认。
    served = fake_patch.fake_model.served()
    term.command(fake_patch.SAY)
    term.wait(lambda s: fake_patch.fake_model.served() >= served + 3 and "这是本机假服务器的回答。" in s, "改完、看完以后模型接着说")
    with open(os.path.join(term.root, "work", fake_patch.FILE), encoding="utf-8") as f:
        if f.read() != fake_patch.RESULT:
            raise SystemExit("补丁没照样写成")


def step_none(term):
    term.pump(3.0)


def step_menu(term):
    term.press(b"/", 1.5)
    term.press(ESC, 1.0)


STEPS = {
    "none": step_none,
    "menu": step_menu,
    "config": step_config,
    "help": step_overlay("/help", "滚动"),
    "model": step_overlay("/model"),
    "sessions": step_overlay("/sessions"),
    "files": step_overlay("/files"),
    "patch": step_patch,
}


def faults(pid):
    with open(f"/proc/{pid}/stat") as f:
        rest = f.read().rsplit(")", 1)[1].split()
    return int(rest[7]), int(rest[9])


def one(binary, step):
    os.makedirs(ROOT, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="lm2-coldpath-", dir=ROOT) as root:
        pid, fd = redlines.start(binary, root, True)
        try:
            prog = realuse.target_pid(pid, os.path.basename(binary))
            term = Term(fd)
            term.root = root
            term.pump(1.0)
            before, f0 = realuse.memory(prog, binary)["parts_kb"], faults(prog)
            STEPS[step](term)
            term.pump(2.0)
            after, f1 = realuse.memory(prog, binary)["parts_kb"], faults(prog)
            return {"code_kb": after["code"] - before["code"], "rodata_kb": after["rodata"] - before["rodata"],
                    "minflt": f1[0] - f0[0], "majflt": f1[1] - f0[1], "code_before_kb": before["code"]}
        finally:
            pty_run.kill(pid, fd)


def main():
    parser = argparse.ArgumentParser(description="没录到的界面头一次打开时多进来的页")
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--runs", type=int, default=2)
    parser.add_argument("--steps", default=",".join(STEPS))
    parser.add_argument("--json")
    args = parser.parse_args()
    binaries = [os.path.abspath(b) for b in args.binaries]
    steps = args.steps.split(",")
    results = {b: {s: [] for s in steps} for b in binaries}
    for n in range(args.runs):
        for step in steps:
            for binary in binaries:
                got = one(binary, step)
                results[binary][step].append(got)
                print(f"{n + 1} {step} {binary}：代码 +{got['code_kb']} kB，只读 +{got['rodata_kb']} kB，"
                      f"缺页 {got['minflt']}/{got['majflt']}", flush=True)
    if args.json:
        with open(args.json, "w") as out:
            json.dump(results, out, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
