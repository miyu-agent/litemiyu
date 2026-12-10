"""真实用法那一路（2026-12-07 RL-2，帮手一百四十八）：照项目主人在真终端（alacritty）里的一段平常用法走 22 步，排函数第 3e 步照它录
位图（`layout.py` 的 `real`），几个检查点各拍一张当目标。

**为什么。** 帮手一百四十八在真 alacritty 里照这 22 步量过：走完
执行过 870 kB 代码，常驻却是 3556 kB（56 片 64 kB）；原来进目标的实验室场景都没走这几步（选择框、贴字、`!`、后台面板、提问、子代理），
它们用到的函数散在几十片里。走法和那一次一样，键照真终端发（`pty_run.key`：程序开了 kitty 键盘协议以后 `Esc`、`Ctrl+C` 照协议发），
伪终端照真终端回话（`pty_run.answer`）。

**步子**（[`STEPS`]，每一步做完等这一轮回完、屏幕静下来）：起来、说一句（`〔S3〕`）、一轮带工具（`〔S4〕`：`read`、`edit`、`shell`）、
一段 Markdown（`〔RM〕`）、开关 `/model`、翻页、鼠标划过滚动点一下、开关 `/sessions`、`/effort`、贴一段 21 行的字再清空、`!` 跑一条命令、
起一条后台命令（`〔RB〕`）、开关后台面板、模型提问在抽屉里答（`〔RA〕`）、派一个子代理等它报回（`〔RG〕`）、`/undo`、开关 `/help`、
`/status`、`/preset`、闲一会儿。检查点（[`MARKS`]）：起来、说了一句、带过工具、开过几种选择框（`/sessions`、`/effort` 以后）、走完。

假模型是 `bench/pace.py` 的那一份（照真模型的节奏，HTTPS）。"""

import os
import time

import pace
import pty_run

# 检查点：走完这一步以后拍一张（名字是 `layout.SCENES["real"]` 里的）。
MARKS = {"start": "真实用法 起来", "say": "真实用法 说一句", "tool": "真实用法 一轮带工具", "effort": "真实用法 开过选择框",
         "idle": "真实用法 走完"}
STEPS = ("start", "say", "tool", "md", "mcp", "model", "page", "mouse", "sessions", "effort", "paste", "bang", "bg", "jobs", "ask", "agent",
         "undo", "help", "status", "preset", "idle")
# 贴进来的那一段（21 行，中文、英文、表情结尾）。
PASTE = "贴一段字：\n" + "第一行 hello 世界\n" * 20 + "完 😀"


class Walk:
    def __init__(self, server, fd, slow=1.0):
        self.server, self.fd, self.slow = server, fd, slow

    def quiet(self, settle=1.0, cap=15.0):
        """读到 `settle` 秒（模拟器里乘 `slow`）没有新的输出为止，最多 `cap` 秒（乘 `slow`）：起了后台命令以后底栏的计时一直在跳，
        屏幕不会静下来。"""
        end = time.monotonic() + cap * self.slow
        while time.monotonic() < end:
            if not pty_run.pump(self.fd, settle * self.slow):
                return

    def type(self, text):
        """一个键一个键地打（人敲键的样子，RL-3）：一口气写进去的一串程序当成没括起来的粘贴（`unbracketed.rs`），真打字不走那一路；
        真的粘贴另有一步（[`PASTE`]，括起来的）。"""
        for ch in text:
            os.write(self.fd, ch.encode())
            pty_run.pump(self.fd, 0.03 * self.slow)
        pty_run.pump(self.fd, 0.3 * self.slow)

    def key(self, name, settle=0.5):
        """敲一个键，读 `settle` 秒（乘 `slow`）。"""
        pty_run.key(self.fd, name)
        pty_run.pump(self.fd, settle * self.slow)

    def done(self, n, cap=900.0):
        """等假模型又回完 `n` 轮（这一轮的最后一个回答写完），再等屏幕静下来。"""
        want = len(self.server.finished) + n
        end = time.monotonic() + cap * self.slow
        while len(self.server.finished) < want:
            if time.monotonic() > end:
                raise SystemExit(f"真实用法：等了 {cap * self.slow:.0f} 秒没回完（{self.server.finished[-3:]}）")
            pty_run.pump(self.fd, 0.2)
        self.quiet(1.0)

    def say(self, tag, n=1, words="请看一下"):
        self.type(f"〔{tag}〕{words}")
        self.key("Return", 0.1)
        self.done(n)

    def panel(self, command):
        self.type(command)
        self.key("Return", 1.0)
        self.key("Escape", 0.5)

    def mouse(self):
        # SGR 鼠标（程序开着 1006）：划过、往上滚、往下滚、点一下（按下、松开）。
        for seq in (b"\x1b[<35;30;10M", b"\x1b[<35;32;14M", b"\x1b[<64;30;10M", b"\x1b[<65;30;10M", b"\x1b[<0;30;30M",
                    b"\x1b[<0;30;30m"):
            os.write(self.fd, seq)
            pty_run.pump(self.fd, 0.1 * self.slow)
        self.quiet(1.0)

    def step(self, name):
        if name == "start":
            self.quiet(2.0)
        elif name == "say":
            self.say("S3")
        elif name == "tool":
            self.say("S4")
        elif name == "md":
            self.say("RM")
        elif name == "mcp":
            self.say("RC")
        elif name in ("model", "sessions", "effort", "help", "status", "preset"):
            self.panel("/" + name)
        elif name == "page":
            for k in ("Page_Up", "Page_Up", "Page_Down"):
                self.key(k, 0.3)
        elif name == "mouse":
            self.mouse()
        elif name == "paste":
            os.write(self.fd, b"\x1b[200~" + PASTE.encode() + b"\x1b[201~")
            self.quiet(1.0)
            self.key("ctrl+c", 1.0)
        elif name == "bang":
            os.write(self.fd, b"!")
            pty_run.pump(self.fd, 0.3 * self.slow)
            self.type("echo 你好-bang")
            self.key("Return", 0.1)
            self.done(1)
        elif name == "bg":
            self.say("RB")
        elif name == "jobs":
            self.key("Down", 0.5)
            self.key("Return", 1.0)
            self.key("Escape", 0.5)
            self.key("Escape", 0.5)
        elif name == "ask":
            self.type("〔RA〕问我一个问题")
            want = self.server.requests + 1
            self.key("Return", 0.1)
            end = time.monotonic() + 600 * self.slow
            while self.server.requests < want and time.monotonic() < end:
                pty_run.pump(self.fd, 0.2)
            self.quiet(2.0)
            # 抽屉开着：回车选头一个、再回车交上去，直到这一轮回完
            before = len(self.server.finished)
            for _ in range(4):
                self.key("Return", 1.0)
                if len(self.server.finished) > before:
                    break
            self.done(0 if len(self.server.finished) > before else 1)
        elif name == "agent":
            self.say("RG", n=3, words="派一个子代理")
        elif name == "undo":
            self.type("/undo")
            self.key("Return", 1.5)
            self.key("Escape", 0.5)
        elif name == "idle":
            self.quiet(3.0)


def run(server, fd, mark, slow=1.0):
    """走一遍；每到一个检查点调 `mark(名字)`。`slow` 是等待的倍数（模拟器里慢）。"""
    walk = Walk(server, fd, slow)
    for name in STEPS:
        walk.step(name)
        if name in MARKS:
            mark(MARKS[name])
    return walk


# 头一次起来以前先用过几次（RL-3）：几个旧会话、输入历史，同用了一阵的人（会话列表、回放那一路）。
PRIOR = 3


def project(root):
    """同 `pace.project`（`〔S4〕` 读、改的 `src/main.rs`）。"""
    return pace.project(root)
