"""在伪终端里跑一个全屏程序：给它一个 160×45 的终端，按剧本敲键，量它或者等它退出。

量尺和排函数都用它（docs/00-设计.md 第七节）。只用标准库。
"""

import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import tempfile
import termios
import time

import noclip

COLS, ROWS = 160, 45

# 伪终端照哪一种真终端回话（2026-12-07 RL-1/RL-2，帮手一百四十八）。原来量尺的伪终端什么都不回、`TERM=xterm-256color`、没有
# `COLORTERM`：程序问颜色（OSC 4、10、11）、DA1、kitty 键盘协议（`CSI ? u`）都没人答，「认颜色、比颜色、问键盘协议、真彩色出颜色」
# 那一路（约 11 kB）排函数从来没录到，真终端里起来就因此多常驻 576 kB（实验室 804 kB，项目主人的 alacritty 1380 kB）。三种真终端
# 都答这几句（本机 alacritty 0.17、kitty、foot 当场录的原样，帮手一百四十八 `tprobe`）。照 alacritty 回的伪终端量到 1380 kB，
# 和真 alacritty 一样（各 3 遍）；窗口 160×45 和 110×34 一样（3 遍），所以大小照旧。环境变量 `LM2_PTY_TERMINAL` 换一种：
# `kitty`、`foot` 当对照（真的分别是 1444、1572 kB），`silent` 是原来不回话的样子（只当对照，不进排函数的目标）。
# 颜色照各自出厂（alacritty 那一份是项目主人的配置）：(字色, 底色, 16 色)，`rrggbb`。
TERMINALS = {
    "alacritty": {"TERM": "alacritty", "da1": b"\x1b[?6c", "colors": (
        "d8d8d8", "181818", ("181818", "ac4242", "90a959", "f4bf75", "6a9fb5", "aa759f", "75b5aa", "d8d8d8",
                             "6b6b6b", "c55555", "aac474", "feca88", "82b8c8", "c28cb8", "93d3c3", "f8f8f8"))},
    "kitty": {"TERM": "xterm-kitty", "da1": b"\x1b[?62;52;c", "colors": (
        "dddddd", "000000", ("000000", "cc0403", "19cb00", "cecb00", "0d73cc", "cb1ed1", "0dcdcd", "dddddd",
                             "767676", "f2201f", "23fd00", "fffd00", "1a8fff", "fd28ff", "14ffff", "ffffff"))},
    "foot": {"TERM": "foot", "da1": b"\x1b[?62;4;22;28;52c", "colors": (
        "ffffff", "242424", ("242424", "f62b5a", "47b413", "e3c401", "24acd4", "f2affd", "13c299", "e6e6e6",
                             "616161", "ff4d51", "35d450", "e9e836", "5dc5f8", "feabf2", "24dfc4", "ffffff"))},
    "silent": {"TERM": "xterm-256color", "da1": None, "colors": None},
}
TERMINAL = os.environ.get("LM2_PTY_TERMINAL", "alacritty")
# 真终端报窗口大小时连像素一起报（一格 9×18 像素上下），程序照它开像素坐标的鼠标（`pixel_mouse.rs`）；原来的伪终端报 0。
CELL = (9, 18)


def pixels():
    """`TIOCSWINSZ` 里的宽、高像素（照 [`TERMINAL`]：真终端报，`silent` 报 0）。"""
    if TERMINALS[TERMINAL]["colors"] is None:
        return (0, 0)
    return (COLS * CELL[0], ROWS * CELL[1])

if TERMINAL not in TERMINALS:
    raise SystemExit(f"LM2_PTY_TERMINAL={TERMINAL!r}：只认 {', '.join(TERMINALS)}")

# 被测的程序从空环境起，宿主的环境里只带这几样（审计 #070：原来在宿主的整份环境上改，宿主的 key、代理、`XDG_*`、
# `TERM_PROGRAM` 都带了进去）：找程序的路径、语言、颜色、时区。别的由调的一方在 `env` 里给（数据目录、家目录、假的 key）。
PASSED = ("PATH", "COLORTERM", "NO_COLOR", "TZ")
# 被测程序的语言钉死成中文（2026-11-28 帮手七十一），不从宿主带 `LANG`、`LANGUAGE`、`LC_*`：程序照 `LC_ALL`、`LC_MESSAGES`、`LANG`
# 里第一个不空的定界面语言（`crates/lm2-ui/src/language.rs`），原来照宿主的走，英文环境的机器上（GitHub 的机器、另一台测试机都是
# `C.UTF-8` 或者没设）界面是英文：排函数录到的是另一套界面的路，冷热次序跟着机器变；第 ⑮ 段等设置页里的中文等满 600 秒、整个排函数
# 停下。钉的就是原来在开发机上带过去的那两样，在开发机上量出来的数不变。调的一方在 `env` 里另给的照 `env`。
LOCALE = {"LANG": "zh_CN.UTF-8", "LANGUAGE": "zh_CN:en"}

# 被测程序的 `XDG_RUNTIME_DIR`（窗口之间的门铃绑在这里）：每起一个进程，量尺在 `SHORT` 下新建一个短名字的 0700 目录给它，
# 收尸以后连同里面的套接字一起删掉（[`kill`]）。不给宿主真的运行时目录：量完程序是被杀掉的，绑在那里的套接字文件会一直留着。
# 也不放进数据目录：门铃的地址最多 103 字节，数据目录的路径长了程序会退到系统的 `/tmp/litemiyu-<uid>/`，同样是往真实的位置写。
SHORT = "/dev/shm" if os.path.isdir("/dev/shm") and os.access("/dev/shm", os.W_OK) else "/tmp"
# 要宿主环境的启动器（`spawn` 的 `host`，例如套内存上限的 `systemd-run --user`）从宿主带这几样：它要连用户的 systemd。
# 被测程序拿到的照旧是量尺的运行时目录、没有会话总线。
HOST = ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")
_RUNTIMES = {}


def runtime_dir():
    """新建一个给被测程序当 `XDG_RUNTIME_DIR` 的目录（0700，`/dev/shm/lm-run-xxxxxxxx` 这样短的名字），交回路径。用完由调的
    一方删掉；[`spawn`] 起的进程由 [`kill`] 删。"""
    return tempfile.mkdtemp(prefix="lm-run-", dir=SHORT)


def environment(env=None):
    """给被测程序的环境：宿主的 [`PASSED`]、钉死的语言 [`LOCALE`]、`TERM`，再加 `env`。"""
    out = {key: value for key, value in os.environ.items() if key in PASSED}
    out.update(LOCALE)
    out["TERM"] = TERMINALS[TERMINAL]["TERM"]
    if TERMINALS[TERMINAL]["colors"]:
        out["COLORTERM"] = "truecolor"
    else:
        out.pop("COLORTERM", None)
    out.update(env or {})
    # macOS 上挡住真的剪贴板（`noclip.py`）。
    return noclip.env(out)


# 记颜色、记配色以后的样子（[`steady`]）：{(程序, 终端): (颜色那一行, 配色那两行)}，一个进程里每份程序只现跑一次。
_STEADY = {}


def _program(argv):
    """`argv` 里被测的那一份程序（名字以 litemiyu 开头的 ELF）：直接写着的，或者包在一段 sh 里的（`layout.py` 套 qemu 的那一段）。"""
    for arg in argv:
        if not isinstance(arg, str) or not os.path.isfile(arg):
            continue
        with open(arg, "rb") as f:
            head = f.read(4096)
        if head[:4] == b"\x7fELF" and os.path.basename(arg).startswith("litemiyu"):
            return arg
        if head[:2] == b"#!":
            for found in re.findall(rb"'(/[^']+)'", head):
                path = found.decode()
                # 照真名认：`layout.py` 那一段里 qemu 也叫 litemiyu（指向 qemu 的符号链接，进程名才认得）
                if os.path.basename(os.path.realpath(path)).startswith("litemiyu") and os.path.isfile(path):
                    with open(path, "rb") as f:
                        if f.read(4) == b"\x7fELF":
                            return path
    return None


def _state(env):
    """程序照 `env` 找的状态目录（`lm2-core` 的 `Paths`：设了 `LITEMIYU_HOME` 的在它下面，没设的照 XDG）。"""
    if env.get("LITEMIYU_HOME"):
        return os.path.join(env["LITEMIYU_HOME"], "state")
    base = env.get("XDG_STATE_HOME") or (os.path.join(env["HOME"], ".local", "state") if env.get("HOME") else None)
    return os.path.join(base, "litemiyu") if base else None


def _config(env):
    if env.get("LITEMIYU_HOME"):
        return os.path.join(env["LITEMIYU_HOME"], "config", "config.toml")
    base = env.get("XDG_CONFIG_HOME") or (os.path.join(env["HOME"], ".config") if env.get("HOME") else None)
    return os.path.join(base, "litemiyu", "config.toml") if base else None


def steady(env, program):
    """在 `env` 的状态目录里放好「在这一种终端里用过」的样子：程序记下的终端颜色（`terminal-colors`）和照它生成的配色
    （`terminal-palette`，`theme/memo.rs`）。真用的人每次起来都是这样；什么都没放的数据目录，程序每次起来都要整套现算配色
    （51 kB 代码，真用时一次都不走），排函数就会把它当成起来时的路。配色要程序自己算：在另一个临时数据目录里（同一份配置）
    原生起一次，等它答完颜色、打开键盘协议，拿它写下的两份。已经有记录的、不回颜色的终端不放。"""
    state = _state(env)
    line = record_line()
    conf = _config(env)
    # 没有配置文件的是第一次运行（开头的引导），真用的人那时还没有记录：不放。
    if not state or not line or not conf or not os.path.exists(conf) or os.path.exists(os.path.join(state, "terminal-colors")):
        return
    key = (os.path.realpath(program), TERMINAL)
    if key not in _STEADY:
        base = env.get("TMPDIR") if env.get("TMPDIR") and os.path.isdir(env["TMPDIR"]) else SHORT
        warm = tempfile.mkdtemp(prefix="lm-steady-", dir=base)
        seen = b""
        try:
            data = os.path.join(warm, "data")
            os.makedirs(os.path.join(data, "state"))
            os.makedirs(os.path.join(data, "config"))
            shutil.copy(conf, os.path.join(data, "config", "config.toml"))
            with open(os.path.join(data, "state", "terminal-colors"), "w") as f:
                f.write(line)
            sub = {k: v for k, v in env.items() if not k.startswith("XDG_") and k not in ("HOME", "LITEMIYU_HOME")}
            sub.update({"LITEMIYU_HOME": data, "HOME": warm, "TMPDIR": warm})
            # 用这个模块自己的那几个（走法、量具会把 `pty_run.spawn` 这些换成自己的，例如 `walks.Recorder` 在 gdb 里起）
            pid, fd = _ORIGINAL["spawn"]([program], sub, cwd=warm, settle=False)
            try:
                end = time.monotonic() + 60
                while b"\x1b[>1u" not in seen and time.monotonic() < end:
                    seen += _ORIGINAL["pump"](fd, 0.2)
                seen += _ORIGINAL["pump"](fd, 0.5)
            finally:
                _ORIGINAL["kill"](pid, fd)
            with open(os.path.join(data, "state", "terminal-palette")) as f:
                _STEADY[key] = (line, f.read())
        except OSError as error:
            shown = re.sub(rb"\x1b\[[0-9;?<>=]*[a-zA-Z~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)", b" ", seen[-3000:]).decode(errors="replace")
            raise SystemExit(f"在 {warm} 里没放成用过的样子（终端颜色、配色）：{error}；程序最后画的：{' '.join(shown.split())[-600:]}") from error
        finally:
            shutil.rmtree(warm, ignore_errors=True)
    os.makedirs(state, mode=0o700, exist_ok=True)
    line, palette = _STEADY[key]
    for name, text in (("terminal-colors", line), ("terminal-palette", palette)):
        with open(os.path.join(state, name), "w") as f:
            f.write(text)


def spawn(argv, env=None, host=(), cwd=None, fds=None, settle=True):
    """起一个进程，交回 (pid, 伪终端的主端)。子进程起不来（`exec` 失败）的当场 `_exit(127)`：不能带着父进程的状态接着跑下去，
    走到父进程的收尾（删临时目录这些）里去（审计 #070）。

    `XDG_RUNTIME_DIR` 是这一次新建的目录（[`runtime_dir`]），`env` 里写了的照 `env`。`host` 是要宿主环境的启动器（例如
    `["systemd-run", "--user", "--scope", …]`），放在程序前面：它拿宿主的 [`HOST`] 那几样，程序拿量尺的运行时目录。
    `cwd` 是子进程的工作目录（不给的同这个进程）；`fds` 是 {子进程里的文件描述符: 这个进程里的}，子进程起来以前照它换掉
    （排函数录「在 shell 里说一句」时，标准输入换成那句话的管道、标准错误换成控制线）。"""
    runtime = runtime_dir()
    environ = environment({"XDG_RUNTIME_DIR": runtime, **(env or {})})
    # 起来以前放好「在这一种终端里用过」的样子（[`steady`]）；`settle=False` 的不放（`steady` 自己现跑的那一次）。
    program = _program(argv) if settle else None
    if program:
        steady(environ, program)
    if host:
        outer = [f"{key}={os.environ[key]}" for key in HOST if key in os.environ]
        inner = ["env", "-u", "DBUS_SESSION_BUS_ADDRESS", f"XDG_RUNTIME_DIR={environ['XDG_RUNTIME_DIR']}"]
        argv = ["env", *outer, *host, *inner, *argv]
    pid, fd = pty.fork()
    if pid == 0:
        try:
            if cwd:
                os.chdir(cwd)
            for target, source in (fds or {}).items():
                os.dup2(source, target)
            os.execvpe(argv[0], argv, environ)
        finally:
            os._exit(127)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, *pixels()))
    _RUNTIMES[pid] = runtime
    return pid, fd


def runtime_of(pid):
    """[`spawn`] 给进程 `pid` 建的运行时目录（它的 `XDG_RUNTIME_DIR`）。"""
    return _RUNTIMES[pid]


# 每个伪终端读到的末尾一截（问句可能落在两次读之间）和程序开没开 kitty 键盘协议。
_TAILS = {}
_KEYBOARD = {}
_QUERY = re.compile(rb"\x1b\](?:4;(\d+)|(10)|(11));\?(?:\x1b\\|\x07)|\x1b\[\?u|\x1b\[0?c|\x1b\[>1u|\x1b\[<u")


def record_line(name=None):
    """这一种终端答的颜色写成程序记颜色的那一行（`theme/record.rs`：字色、底色、16 色），走法预先放进状态目录、同用过的人。
    不答颜色的是 `None`。"""
    colors = TERMINALS[name or TERMINAL]["colors"]
    if not colors:
        return None
    fg, bg, sixteen = colors
    return " ".join(f"#{c}" for c in (fg, bg, *sixteen)) + "\n"


def answer(fd, chunk):
    """照 [`TERMINAL`] 那一种真终端回 `chunk` 里的问句（颜色、DA1、键盘协议），记下程序开没开键盘协议。读伪终端的地方读到一截
    就调它（[`pump`] 自己调；直接读主端的 `rodata.py` 也调）。交回写回去的字节。"""
    prof = TERMINALS[TERMINAL]
    text = _TAILS.get(fd, b"") + chunk
    out, end = b"", 0
    for m in _QUERY.finditer(text):
        end = m.end()
        q = m.group(0)
        if q == b"\x1b[>1u":
            _KEYBOARD[fd] = True
        elif q == b"\x1b[<u":
            _KEYBOARD[fd] = False
        elif prof["da1"] is None:
            continue
        elif q.endswith(b"c"):
            out += prof["da1"]
        elif q == b"\x1b[?u":
            out += b"\x1b[?0u"
        else:
            fg, bg, sixteen = prof["colors"]
            which = sixteen[int(m.group(1))] if m.group(1) else fg if m.group(2) else bg
            head = f"4;{int(m.group(1))}" if m.group(1) else "10" if m.group(2) else "11"
            r, g, b = which[0:2], which[2:4], which[4:6]
            out += f"\x1b]{head};rgb:{r}{r}/{g}{g}/{b}{b}\x1b\\".encode()
    _TAILS[fd] = text[end:][-64:]
    if out:
        try:
            os.write(fd, out)
        except OSError:
            pass
    return out


# 程序开了 kitty 键盘协议（标志 1，分得出有歧义的键）以后真终端发的那几个键（`key` 用）；没开的照老样子。
CSI_U = {"Escape": b"\x1b[27u", "ctrl+c": b"\x1b[99;5u", "ctrl+s": b"\x1b[115;5u", "ctrl+d": b"\x1b[100;5u"}
LEGACY = {"Escape": b"\x1b", "ctrl+c": b"\x03", "ctrl+s": b"\x13", "ctrl+d": b"\x04", "Return": b"\r", "BackSpace": b"\x7f",
          "Tab": b"\t", "Up": b"\x1b[A", "Down": b"\x1b[B", "Right": b"\x1b[C", "Left": b"\x1b[D",
          "Page_Up": b"\x1b[5~", "Page_Down": b"\x1b[6~"}


def key(fd, name):
    """照真终端的样子敲一个键：程序开了键盘协议的，`Esc`、`Ctrl+字母` 照 kitty 协议发（同 alacritty），别的同老样子。"""
    os.write(fd, CSI_U[name] if _KEYBOARD.get(fd) and name in CSI_U else LEGACY[name])


def pump(fd, seconds, typed=b"", type_at=1.0):
    """读它的输出读 seconds 秒，到 type_at 秒时敲 typed。交回读到的全部输出；进程自己退了就提前回。"""
    out = b""
    start = time.monotonic()
    sent = not typed
    while True:
        elapsed = time.monotonic() - start
        if elapsed >= seconds:
            return out
        if not sent and elapsed >= type_at:
            os.write(fd, typed)
            sent = True
        # 等到有输出、要敲字、或者到点，哪个先到算哪个：量启动时间时一步只有半毫秒。
        wait = seconds - elapsed
        if not sent:
            wait = min(wait, max(type_at - elapsed, 0.0))
        ready, _, _ = select.select([fd], [], [], min(wait, 0.02))
        if ready:
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                return out
            if not chunk:
                return out
            answer(fd, chunk)
            out += chunk


def kill(pid, fd):
    """杀掉进程、收尸、关掉伪终端，删掉 [`spawn`] 给它建的运行时目录。"""
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    # 等它退出时接着读伪终端（2026-11-28 帮手六十一在 Mac 上碰到）：macOS 上进程退出时关终端要等输出队列排空，没人读就一直停在
    # 「正在退出」，这里不读、光等 `waitpid` 就两头互等（量 `start` 时卡过十分钟）。Linux 上不等，读不读一样。
    while os.waitpid(pid, os.WNOHANG) == (0, 0):
        try:
            if select.select([fd], [], [], 0.05)[0]:
                os.read(fd, 65536)
        except OSError:
            os.waitpid(pid, 0)
            break
    os.close(fd)
    _TAILS.pop(fd, None)
    _KEYBOARD.pop(fd, None)
    runtime = _RUNTIMES.pop(pid, None)
    if runtime:
        shutil.rmtree(runtime, ignore_errors=True)


# 本模块原样的几个（[`steady`] 用；别的模块可能换掉 `pty_run.spawn`、`pump`、`kill`）。
_ORIGINAL = {"spawn": spawn, "pump": pump, "kill": kill}
