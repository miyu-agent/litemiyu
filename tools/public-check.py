#!/usr/bin/env python3
"""查仓库里有没有不该公开的字：这个仓库就是公开的开发仓库，提交进来的每一个字都会被人看到。

用法（在仓库里的任何目录都可以跑，只用标准库）：

    python3 -I tools/public-check.py
        查 git 管着的全部文件（`git ls-files`，读工作区里的内容）。文件名也查；二进制文件（含零字节的）只查文件名。
        另外核对链接：README、`docs/` 顶层文档里的相对链接，工作流里写的仓库路径，都要在仓库里。
    python3 -I tools/public-check.py --rev <提交>
        查那个提交的树（不读工作区），规则和链接的核对同上。
    python3 -I tools/public-check.py --commits <范围>
        逐个提交查提交说明和补丁里新加的行（连同新文件的名字）：中间某个提交加了、后面的提交又删掉的字也查得到。
        <范围> 是 `git rev-list` 认的写法，可以是 `A..B`，也可以是 `B --not --remotes=origin` 这样的多个词，
        所以 `--commits` 要放在最后。作者、提交者的名字和邮箱不查；提交说明里另外放行 Anthropic 的 noreply 地址
        （`Co-Authored-By` 那一行）。合并提交照它和第一个父提交的差别查。
    --require-deny
        没有私有的名字清单就算不过（推送前的钩子 `tools/hooks/pre-push` 带这个）。

查的东西：
- 通用的规则（`RULES`）：私网地址、真名字的家目录、个人目录、邮箱、秘密（私钥、各家平台的令牌）、像 key 的字。
  家目录、邮箱各有一份一看就是编的样例名单（`SAMPLE_USERS`、`SAMPLE_MAIL`），照样例写的不算。正当保留的样例按文件放行（`ALLOW`）；
  测试里编出来的假 key 所在的文件列在 `KEY_SAMPLES`。
- 私有的名字清单：内网机器、内部的会话这类名字本身就不能公开，所以清单不进仓库。先读环境变量 `LITEMIYU_DENY_FILE` 指的文件，
  没设就读 `<git 公共目录>/info/public-deny`（`git rev-parse --git-common-dir`，几个工作树共用一份）。一行一条：
  `名字<TAB>正则<TAB>放行的文件（正则，对整个相对路径，可以空）`，`#` 开头的是注释。两处都没有时印一行说明，只查通用规则。

命中的印出规则名、位置（文件:行号，或者提交号和文件:行号、提交说明:行号）和原文；「秘密」「像 key 的字」不印原文。
有命中或者断掉的链接，退出码是 1；都没有是 0；参数不对、git 出错是 2。
"""

import argparse
import os
import re
import subprocess
import sys

# 家目录样例里可以用的名字：一看就是编的。
SAMPLE_USERS = {"me", "user", "u", "a", "s", "x", "alice", "alicex", "someone", "person"}
# 邮箱可以用的域名：平台给的免打扰地址、保留给示例的域名。
SAMPLE_MAIL = ("users.noreply.github.com", "example.com", "example.org", "example.net")
# 提交说明里另外放行的地址：`Co-Authored-By` 那一行（拼起来写，免得这个文件自己命中邮箱的规则）。
MESSAGE_MAIL = ("noreply" + "@" + "anthropic.com",)


def home(m):
    return m.group(1) not in SAMPLE_USERS


def mail(m):
    return not m.group(1).lower().endswith(SAMPLE_MAIL)


# 通用的规则：名字、正则、要不要再判一下（None 是命中就算）、命中时印不印原文。
RULES = [
    ("私网地址", r"(?<![0-9.])(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}(?![0-9])", None, True),
    ("家目录", r"/(?:home|Users)/([A-Za-z0-9_][A-Za-z0-9_.-]*)", home, True),
    ("家目录", r"-home-([a-z0-9_]+)-", home, True),
    ("个人目录", r"~/Docu[m]ents|/tmp/clau[d]e-", None, True),
    ("邮箱", r"[A-Za-z0-9._%+-]+@((?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,})\b", mail, True),
    ("秘密", r"-----BEGIN [A-Z ]*PRIVATE KEY|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}"
             r"|xox[baprs]-[A-Za-z0-9-]{10,}|AIza[0-9A-Za-z_-]{30,}|eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}", None, False),
    ("像 key 的字", r"sk-[A-Za-z0-9_-]{16,}|Bearer [A-Za-z0-9._-]{20,}", None, False),
]

# 测试里编出来的假 key 在哪几个文件（2026-11-27 逐条核对过：都是测试里现编的样例，不是谁的真 key）。
# 2026-12-10 加了两个：`unbracketed/tests.rs` 测没有括号粘贴时一长串单行的字（密钥）一口气到算粘贴，要一串够长的；
# `opening_paste.rs` 测开头设置里贴进一个带 `j`、`k` 的长密钥（Vim 键位下是上下）、存下以后屏幕上的圆点个数和原文一样长。
KEY_SAMPLES = (r"crates/lm2-core/src/(secrets|probe|rescue)/tests\.rs"
               r"|crates/lm2-ui/src/settings/((models|import|opening)/tests|probe/tests/mod)\.rs"
               r"|crates/lm2-ui/src/unbracketed/tests\.rs"
               r"|crates/lm2/tests/pty/(import|rescue|opening|opening_paste|settings_narrow)\.rs"
               # 2026-12-17 加（发 2026.12.2 时核对过）：自定义请求头的测试拿一串编出来的假 key 当值，
               # 核对报错里不带出这个值。
               r"|crates/lm2-core/src/models/headers/tests/(request|written)\.rs")

# 例外：正当保留的样例。每条写明哪条规则、哪个文件（正则，对整个相对路径）、为什么。
# 加例外之前先看能不能把那一处改成样例名单里的写法；例外只按文件放行，同一个文件里新出现的也会被放过，所以要少。
ALLOW = [
    ("私网地址", r"crates/lm2-net/src/proxy/tests\.rs", "代理的测试拿私网地址、网段当 NO_PROXY 的样例和反例"),
    ("邮箱", r"THIRD-PARTY-LICENSES\.txt|resources/licenses/.*|xtask/src/notices/.*\.txt|LICENSE",
     "第三方的许可证原文和版权声明，作者的邮箱照原样留"),
    ("邮箱", r"packaging/homebrew/litemiyu\.rb\.in",
     "配方模板的下载地址里，版本的占位后面紧跟一个横线和平台名，长得像邮箱"),
    ("像 key 的字", KEY_SAMPLES, "测试里编出来的假 key（存取密钥、导入、试通、应急模式、打码的测试要一个长得像的）"),
]

# 链接核对：工作流里写的这几个目录下的路径要在仓库里。
FLOW_PATH = re.compile(r"(?<![\w./-])((?:bench|crates|docs|packaging|resources|tools|xtask)/[\w./-]*\w)")
# 提交说明在命中里的「文件名」：不对任何例外的文件名生效。
MESSAGE = "提交说明"

rules = [(name, re.compile(rx), judge, show) for name, rx, judge, show in RULES]
allow = [(name, re.compile(rx)) for name, rx, _ in ALLOW]


def die(text, code=2):
    print(f"public-check: {text}", file=sys.stderr)
    sys.exit(code)


def git(root, *args, data=None):
    out = subprocess.run(["git", "-C", root, "-c", "core.quotepath=off", *args], input=data, capture_output=True)
    if out.returncode != 0:
        die(f"git {' '.join(args)} 出错：{out.stderr.decode('utf-8', 'replace').strip()}")
    return out.stdout


def load_deny(root):
    """私有的名字清单：（名字、正则、放行的文件）。没有清单时交回 None。"""
    path = os.environ.get("LITEMIYU_DENY_FILE")
    if path:
        if not os.path.isfile(path):
            die(f"环境变量 LITEMIYU_DENY_FILE 指的 {path} 不是一个文件")
    else:
        common = git(root, "rev-parse", "--git-common-dir").decode().strip()
        path = os.path.join(root, common, "info", "public-deny")
        if not os.path.isfile(path):
            return None
    private = []
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            line = line.rstrip("\n")
            if not line.strip() or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) < 2:
                die(f"私有的名字清单第 {n} 行读不懂（要的是：名字<TAB>正则<TAB>放行的文件）")
            try:
                private.append((parts[0], re.compile(parts[1]),
                                re.compile(parts[2]) if len(parts) > 2 and parts[2] else None))
            except re.error as e:
                die(f"私有的名字清单第 {n} 行的正则写错了：{e}")
    return private


class Checker:
    def __init__(self, private):
        self.private = private or []
        self.hits = []  # （规则、位置、原文）
        self.used = set()

    def line(self, where, path, number, text, extra_mail=()):
        """查一行。`path` 是例外按文件放行时对的相对路径（提交说明是 [`MESSAGE`]）；`number` 是 0 时查的是文件名。"""
        spot = f"{where}{path}:{number}" if number else f"{where}文件名 {path}"
        for rule, rx, judge, show in rules:
            if rule == "邮箱" and "@" not in text:
                continue  # 邮箱的正则在没有 @ 的长行上要回溯很久（全仓多花二十多秒），先看一眼
            for m in rx.finditer(text):
                if judge and not judge(m):
                    continue
                if rule == "邮箱" and m.group(0).lower() in extra_mail:
                    continue
                if path != MESSAGE and any(rule == n and a.fullmatch(path) for n, a in allow):
                    self.used.add((rule, path))
                    continue
                self.hits.append((rule, spot, m.group(0) if show else "（不印）"))
        for rule, rx, ok in self.private:
            for m in rx.finditer(text):
                if ok and path != MESSAGE and ok.fullmatch(path):
                    continue
                self.hits.append((rule, spot, m.group(0)))

    def file(self, where, path, data):
        self.line(where, path, 0, path)
        if data is None or b"\0" in data:
            return
        for number, text in enumerate(data.decode("utf-8", "replace").split("\n"), 1):
            self.line(where, path, number, text)


def worktree_files(root):
    """git 管着的文件：路径和工作区里的内容（符号链接是它指着的路径；工作区里删掉了的不读）。"""
    out = {}
    for path in git(root, "ls-files", "-z").decode("utf-8", "replace").split("\0"):
        if not path or path in out:
            continue
        full = os.path.join(root, path)
        if os.path.islink(full):
            out[path] = os.readlink(full).encode()
        elif os.path.isfile(full):
            with open(full, "rb") as f:
                out[path] = f.read()
    return out


def rev_files(root, rev):
    """那个提交的树里的文件：路径和内容（子模块跳过）。"""
    entries = []
    for item in git(root, "ls-tree", "-r", "-z", "--full-tree", rev).split(b"\0"):
        if not item:
            continue
        meta, path = item.split(b"\t", 1)
        _mode, kind, sha = meta.split(b" ")
        if kind == b"blob":
            entries.append((path.decode("utf-8", "replace"), sha))
    blob = git(root, "cat-file", "--batch", data=b"".join(sha + b"\n" for _, sha in entries))
    out, at = {}, 0
    for path, _sha in entries:
        end = blob.index(b"\n", at)
        size = int(blob[at:end].split(b" ")[2])
        out[path] = blob[end + 1:end + 1 + size]
        at = end + 1 + size + 1
    return out


def check_links(files):
    """README、`docs/` 顶层文档里的相对链接，工作流里写的仓库路径，都要在 `files` 里。"""
    present = set(files)
    dirs = {"/".join(f.split("/")[:i]) for f in present for i in range(1, f.count("/") + 1)}

    def exists(path):
        path = os.path.normpath(path)
        return path in present or path in dirs

    broken = []
    docs = [f for f in sorted(present)
            if f in ("README.md", "README.en.md") or (f.startswith("docs/") and f.count("/") == 1 and f.endswith(".md"))]
    for doc in docs:
        for number, line in enumerate(files[doc].decode("utf-8", "replace").split("\n"), 1):
            for target in re.findall(r"\]\(([^)\s]+)\)", line):
                if re.match(r"[a-z][a-z0-9+.-]*:|#", target):
                    continue
                target = os.path.join(os.path.dirname(doc), target.split("#")[0])
                if not exists(target):
                    broken.append(f"{doc}:{number}: 链接指向的 {target} 不在仓库里")
    for flow in [f for f in sorted(present) if f.startswith(".github/workflows/")]:
        for number, line in enumerate(files[flow].decode("utf-8", "replace").split("\n"), 1):
            for target in FLOW_PATH.findall(line.split("#")[0]):
                if not exists(target):
                    broken.append(f"{flow}:{number}: 用到的 {target} 不在仓库里")
    return broken


def unquote(name):
    """git 补丁头里带引号的路径（有控制字符、引号、反斜杠时）还原成原样。"""
    if not (len(name) >= 2 and name.startswith('"') and name.endswith('"')):
        return name
    plain = {"a": 7, "b": 8, "t": 9, "n": 10, "v": 11, "f": 12, "r": 13, '"': 34, "\\": 92}
    body, raw, i = name[1:-1], bytearray(), 0
    while i < len(body):
        c = body[i]
        if c == "\\" and i + 1 < len(body):
            if body[i + 1] in plain:
                raw.append(plain[body[i + 1]])
                i += 2
                continue
            if re.fullmatch(r"[0-7]{3}", body[i + 1:i + 4]):
                raw.append(int(body[i + 1:i + 4], 8))
                i += 4
                continue
        raw += c.encode("utf-8")
        i += 1
    return raw.decode("utf-8", "replace")


HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def check_commit(root, checker, commit):
    where = f"提交 {commit[:12]} "
    raw = git(root, "cat-file", "commit", commit).decode("utf-8", "replace")
    message = raw.split("\n\n", 1)[1] if "\n\n" in raw else ""
    for number, text in enumerate(message.split("\n"), 1):
        checker.line(where, MESSAGE, number, text, extra_mail=MESSAGE_MAIL)
    base = ["diff-tree", "-r", "--root", "-m", "--first-parent", "--no-renames", "--no-commit-id", "--no-color",
            "--no-ext-diff"]
    status = git(root, *base, "--name-status", "-z", commit).decode("utf-8", "replace").split("\0")
    for kind, path in zip(status[0::2], status[1::2]):
        if kind == "A":
            checker.line(where, path, 0, path)
    patch = git(root, *base, "-p", "-U0", "--no-textconv", commit).decode("utf-8", "replace").split("\n")
    path, i = None, 0
    while i < len(patch):
        text = patch[i]
        i += 1
        if text.startswith("+++ "):
            name = unquote(text[4:])
            path = name[2:] if name.startswith("b/") else None
            continue
        m = HUNK.match(text)
        if not m or path is None:
            continue
        old = int(m.group(1)) if m.group(1) is not None else 1
        new = int(m.group(3)) if m.group(3) is not None else 1
        start = int(m.group(2))
        added = 0
        while (old > 0 or new > 0) and i < len(patch):
            body = patch[i]
            i += 1
            if body.startswith("\\"):  # 「\ No newline at end of file」
                continue
            if body.startswith("-"):
                old -= 1
            elif body.startswith("+"):
                checker.line(where, path, start + added, body[1:])
                added += 1
                new -= 1
            else:
                break


def main():
    parser = argparse.ArgumentParser(description="查仓库里有没有不该公开的字（用法见文件开头）。")
    parser.add_argument("--require-deny", action="store_true", help="没有私有的名字清单就算不过")
    parser.add_argument("--rev", metavar="提交", help="查那个提交的树，不读工作区")
    parser.add_argument("--commits", nargs=argparse.REMAINDER, metavar="范围",
                        help="逐个提交查提交说明和新加的行；git rev-list 认的写法，放在最后")
    args = parser.parse_args()
    if args.rev and args.commits is not None:
        die("--rev 和 --commits 只能用一个")
    if args.commits is not None and not args.commits:
        die("--commits 后面要写范围")

    try:
        root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True,
                              check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        die("要在 git 仓库里跑")

    private = load_deny(root)
    if private is None:
        if args.require_deny:
            die("没有私有的名字清单（LITEMIYU_DENY_FILE，或者 <git 公共目录>/info/public-deny）：带了 --require-deny，不过", 1)
        print("── 没有私有的名字清单（LITEMIYU_DENY_FILE，或者 <git 公共目录>/info/public-deny），只查通用规则")
    else:
        print(f"── 私有的名字清单：{len(private)} 条")
    checker = Checker(private)

    broken = []
    if args.commits is not None:
        commits = git(root, "rev-list", *args.commits, "--").decode().split()
        for commit in reversed(commits):
            check_commit(root, checker, commit)
        print(f"── 查了 {len(commits)} 个提交的说明和新加的行")
    else:
        if args.rev:
            rev = git(root, "rev-parse", "--verify", "--end-of-options", args.rev + "^{commit}").decode().strip()
            files = rev_files(root, rev)
            label = f"提交 {rev[:12]} 的树"
        else:
            files = worktree_files(root)
            label = "工作区里 git 管着的文件"
        for path in sorted(files):
            checker.file("", path, files[path])
        broken = check_links(files)
        print(f"── 查了{label}：{len(files)} 个")
        for rule, rx in allow:
            if not any(u[0] == rule and rx.fullmatch(u[1]) for u in checker.used):
                print(f"   提醒：例外「{rule}：{rx.pattern}」这一次没有用上，可以删掉")

    for rule, spot, what in checker.hits:
        print(f"不许出现（{rule}）：{spot}: {what}", file=sys.stderr)
    for line in broken:
        print(f"断了：{line}", file=sys.stderr)
    if checker.hits or broken:
        die(f"{len(checker.hits)} 处不许出现的字，{len(broken)} 处断掉的引用", 1)
    print("── 不许出现的字一处都没有" + ("" if args.commits is not None else "，链接和工作流用到的路径都在"))


if __name__ == "__main__":
    main()
