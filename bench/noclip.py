"""在 macOS 上起被测程序以前，`PATH` 里放假的剪贴板命令（2026-11-27 帮手四十八）。

程序在 macOS 本机复制时除了 OSC 52 还另交一份给 `pbcopy`，`Ctrl+V` 问 `pbpaste`、`osascript`（`lm2-ui/src/clipboard/`），都照
`PATH` 找；量尺、对照脚本的 `PATH` 里有 `/usr/bin`，不挡的话会写、读那台机器真的剪贴板（借来的 Mac 上出过一次）。[`guard`] 在
`PATH` 里第一个系统目录（`/usr/…`、`/bin`、`/sbin`）前面插一个目录：假的 `pbcopy` 收下就扔，假的 `pbpaste`、`osascript` 什么都不交、
以 1 退出（同 Linux 上没有桌面时读不到剪贴板）。调的一方自己放的假剪贴板目录排在系统目录前面的，照旧在它前面、照旧用它的。
别的系统上原样交回。端到端测试另有一份同样的（`crates/lm2/tests/pty/support/start.rs` 的 `keep_off_the_clipboard`）。

量尺、对照脚本起程序的地方都经这里：`pty_run.environment`（`pty_run.spawn`、`scene.py`、`acp.py`、`bench/macos/` 的几份）、
`toolcmp.py` 的 `Ctx.env`、`profiles.py`。新加的起程序的地方要照样经它。
"""

import os
import sys
import tempfile

FAKES = {
    "pbcopy": "#!/bin/sh\ncat >/dev/null\n",
    "pbpaste": "#!/bin/sh\nexit 1\n",
    "osascript": "#!/bin/sh\nexit 1\n",
}


def directory():
    """放假命令的目录（临时目录下，每个用户一个），没有的现造。"""
    d = os.path.join(tempfile.gettempdir(), f"lm-noclip-{os.getuid()}")
    os.makedirs(d, mode=0o700, exist_ok=True)
    for name, body in FAKES.items():
        path = os.path.join(d, name)
        if not os.path.exists(path):
            part = f"{path}.{os.getpid()}"
            with open(part, "w") as f:
                f.write(body)
            os.chmod(part, 0o755)
            os.replace(part, path)
    return d


def guard(path, darwin=None):
    """macOS 上把 [`directory`] 插进 `path`（冒号分开的）里第一个系统目录前面，交回新的；别的系统原样交回。"""
    if not (sys.platform == "darwin" if darwin is None else darwin):
        return path
    d = directory()
    parts = [p for p in (path or "").split(":") if p]
    if d in parts:
        return path
    at = next((i for i, p in enumerate(parts) if p.startswith(("/usr/", "/bin", "/sbin"))), 0)
    parts.insert(at, d)
    return ":".join(parts)


def env(environ):
    """`environ`（给被测程序的整份环境）的 `PATH` 换成 [`guard`] 过的，就地改，交回它。"""
    environ["PATH"] = guard(environ.get("PATH", "/usr/bin:/bin"))
    return environ
