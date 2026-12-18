#!/usr/bin/env python3
"""litemiyu2 的门禁：只在本机跑，不靠 CI。

    python3 -I tools/gate.py            全部
    python3 -I tools/gate.py --quick    只查不用编译的几样（行数、禁用的宏、resources 的指纹、冷的模块按大小编、安装脚本、
                                        工具 web、不该公开的字）

查的东西：
1. 格式：`cargo fmt --all --check`。
2. clippy：`--workspace --all-targets`，警告算错。
3. 测试：`cargo test --workspace`。`tools/pending.txt` 里列的测试（暂时不该过的，写明等哪个阶段、为什么）跳过，每次都印出来；
   测试文件本身不改、不加 `#[ignore]`。
4. 行数：每个 `.rs` 文件不超过 500 行，测试也算在内（同 Miyu 核心）。
5. 禁用的写法：`todo!`、`unimplemented!`、`dbg!` 一处都不许有（注释里的不算）；程序里（`crates/lm2/src`、`crates/lm2-ui/src`、
   `crates/lm2-core/src`，测试也算）不许用
   `std::thread::spawn` 起线程，要用 `std::thread::Builder` 给小的栈：默认的 2 MB 栈碰上透明大页（`always`）会整块进内存
   （2026-11-24 量到运行中最高多出 2 MB，第 8 条红线）。暂时关掉的单元测试（`#[cfg(any())]`）上面三行或者下面两行要写明
   等哪个阶段、哪一块、为什么，每次都印出一共几处。
6. 依赖：程序的正式依赖（`cargo tree -e normal`）只许 `tools/deps.txt` 里列的。加依赖要改这份名单，名单的每一行写明为什么要它。
7. 给模型看的字：`resources/` 下每个文件的 SHA-256 要和 `tools/resources.sha256` 一致。这份指纹照 litemiyu `02f0b081` 的
   `resources/` 定（给模型看的字一个不改）。真要改，先写明为什么，再 `--bless-resources` 重写指纹。
8. 许可证（2026-11-27 从旧 CI 搬回来，旧版在 `cargo xtask check` 里查）：依赖的许可证都能和本项目的（`Cargo.toml` 的
   `license`）一起发（`cargo xtask licenses`）；仓库里的第三方许可证清单 `THIRD-PARTY-LICENSES.txt` 是照现在的依赖图生成的
   （`cargo xtask notices --check`，不是最新的跑 `cargo xtask notices` 重写）。
9. `unsafe`（2026-11-27 帮手四十八）：工作区的 lint 禁 `unsafe`，例外只有 `crates/lm2-macmem`（macOS 上把放掉的堆还给系统，
   全局分配器和调 libSystem 非用不可，那个 crate 开头写着为什么）。别处的 `.rs` 里出现 `unsafe`（注释里的不算）就报；那个 crate 里
   每一处 `unsafe {`、`unsafe impl`、`unsafe extern` 上面四行以内要有 `SAFETY:` 写明为什么安全。
10. 安装脚本（2026-12-01 帮手一百二十五）：`tools/install-test.sh` 在沙箱里用假的 curl、pacman、makepkg、sudo、brew 把
   `install.sh` 的三路、成功和失败、卸载走一遍（不联网、不动真系统，几秒；`--quick` 也跑）。
11. 冷的模块按大小编（2026-12-04 帮手一百三十九，研究见帮手一百四十一的报告 3.2）：[`COLD`] 里的模块（`x.rs` 和 `x/` 下面的全部
   文件，单独的测试文件、文件末尾的测试模块和 `COLD_SKIP` 里标上就超过 500 行的不算）每一个带函数体的 `fn` 前面要有 `#[optimize(size)]`，少了的报出来；
   `--mark-cold` 照这条规矩补上。rustc 的这个属性只能标在函数上（标在 `mod` 上编不过，钉的这一版实测），所以逐个函数标。
12. 工具 `web` 的 sh 脚本（2026-12-07 帮手一百五十三，WS-1 起是技能 `web` 的两个脚本；CT-10 起合成一件工具 `assets/tools/web`，
   不编进程序、随安装放在程序旁边的 `tools/`）：`tools/web-tool-test.sh` 用假的 curl 照录下来的回答，在找得到的每一种 sh 里
   把搜索、读网页、换下一家、都不通、特殊的字、参数不对、说明、子命令的分发走一遍（不联网，几秒；`--quick` 也跑）。
13. 不该公开的字：这个仓库就是公开的开发仓库，`tools/public-check.py` 查 git 管着的全部文件（私网地址、真名字的家目录、
   邮箱、秘密、像 key 的字，有私有的名字清单时连同清单里的名字），再核对 README、`docs/` 顶层文档的相对链接和工作流里写的
   仓库路径都在（不联网，几秒；`--quick` 也跑）。推送前的钩子 `tools/hooks/pre-push` 另外逐个提交查新加的行和提交说明。

端到端测试（`crates/lm2/tests/pty`）在忙的机器上偶尔有一两条整套跑时红、单跑绿（2026-11-27 帮手四十六）。两个开关帮合并的人分辨，
默认都不开，不开时和原来一样：
- `--recheck N`：测试那一步红了的话，端到端里红的每一条单独再跑 N 遍（`cargo test -p lm2 --test pty -- --exact <名字>`），
  分成「整套里红、单跑 N 遍都绿」（像是时机）和「单跑也红」两类印出来。两类都照样算门禁没过。
- `--test-threads N`：测试那一步每个测试程序同时跑几条（设 `RUST_TEST_THREADS`）；不给的照测试程序自己定（看得到的核数）。

cargo 套 `systemd-run --user --scope` 的内存上限（20 GB，不许换出）和 `taskset`。2026-11-24 项目主人准本会话编译不排共用的编译锁。
CI 上没有用户的 systemd 会话、核也少：`--no-cap` 或者环境变量 `LM2_NO_CAP=1` 关掉这一层（`tools/order.py`、`tools/cross.py` 认
同一个环境变量）。
"""

import argparse
import hashlib
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MAX_LINES = 500
BANNED = re.compile(r"\b(todo|unimplemented|dbg)!\s*\(")
BARE_SPAWN = re.compile(r"\bthread::spawn\s*\(")
# 第 5 条查起线程的写法的地方：程序、全屏界面、主干（阶段 2 块一 1a 起，界面和主干都在程序里跑）。
SPAWN_CHECKED = ("crates/lm2/src/", "crates/lm2-ui/src/", "crates/lm2-core/src/")
# 第 9 条：`unsafe` 只许出现在这里（macOS 上的全局分配器、`malloc_zone_pressure_relief`，见 `crates/lm2-macmem/src/lib.rs` 开头）。
UNSAFE = re.compile(r"\bunsafe\b")
UNSAFE_BLOCK = re.compile(r"\bunsafe\s*(\{|impl\b|extern\b)")
UNSAFE_ALLOWED = ("crates/lm2-macmem/",)


# 第 11 条：平常对话、出字、拼请求都不走的模块，里面的函数照「尽量小」编（`#[optimize(size)]`）。名单照帮手一百四十一量过的
# 那一份（程序文件小约 65 kB，拟真 80 轮、流式出字、拼请求的指令数在起伏以内）：再往里加要先量热路径（它试过再加高危命令的
# 判断、模型目录、探测，拟真 80 轮多约 0.8%，没有放进来）。
COLD = {
    "crates/lm2-ui/src": ("settings", "compat", "shellhook", "herdr", "rescue", "session_list", "diff", "open", "clipboard",
                          "ui/settings"),
    "crates/lm2-core/src": ("mcp", "picture", "migrate", "rescue", "schedule", "leftovers"),
}
# 名单里不标的文件：标上就超过 500 行（第 4 条）。原来有 `crates/lm2-core/src/agent/pipe.rs`，随「把别的 agent 当模型」
# 2026-12-05 去掉了（RM-1），现在没有。
COLD_SKIP = ()
COLD_FN = re.compile(r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?(?:extern\s+\"C\"\s+)?fn\s+\w+")
COLD_MARK = "#[optimize(size)]"


def cold_files():
    """[`COLD`] 里的模块的文件：`x.rs` 和 `x/` 下面的；单独的测试文件（`tests.rs`、`*_tests.rs`、`tests/` 下面的）不算。"""
    for base, mods in COLD.items():
        for mod in mods:
            top = os.path.join(ROOT, base, mod)
            found = [top + ".rs"] if os.path.isfile(top + ".rs") else []
            for d, _dirs, files in os.walk(top):
                found += [os.path.join(d, f) for f in files if f.endswith(".rs")]
            for path in sorted(found):
                rel = os.path.relpath(path, top)
                name = os.path.basename(path)
                if name == "tests.rs" or name.endswith("_tests.rs") or "tests" in rel.split(os.sep)[:-1]:
                    continue
                if os.path.relpath(path, ROOT) in COLD_SKIP:
                    continue
                yield path


def cold_unmarked(lines):
    """`lines` 里带函数体、前面没标 `#[optimize(size)]` 的 `fn`（行号从 0 数）。文件末尾的 `#[cfg(test)] mod … {` 那一块不算。"""
    end = len(lines)
    for n, line in enumerate(lines):
        if line.strip() == "#[cfg(test)]" and n + 1 < len(lines) and re.match(r"^mod \w+ \{$", lines[n + 1]):
            end = n
            break
    out = []
    for n in range(end):
        m = COLD_FN.match(lines[n])
        if not m:
            continue
        body = False
        for t in lines[n : n + 40]:
            if "{" in t:
                body = True
                break
            if t.rstrip().endswith(";"):
                break
        k = n - 1
        marked = False
        while k >= 0 and lines[k].strip().startswith(("#[", "///", "//", "#![")):
            marked |= COLD_MARK in lines[k]
            k -= 1
        if body and not marked:
            out.append((n, m.group(1)))
    return out


def check_cold(mark):
    """第 11 条：冷的模块里没标的函数；`mark` 的照规矩补上。"""
    problems = []
    added = 0
    for path in cold_files():
        with open(path, encoding="utf-8") as f:
            lines = f.read().split("\n")
        missing = cold_unmarked(lines)
        if not missing:
            continue
        if mark:
            for n, indent in reversed(missing):
                lines.insert(n, indent + COLD_MARK)
            with open(path, "w", encoding="utf-8") as f:
                f.write("\n".join(lines))
            added += len(missing)
            continue
        rel = os.path.relpath(path, ROOT)
        problems += [f"{rel}:{n + 1}：冷的模块里的函数要标 {COLD_MARK}（`--mark-cold` 补上）：{lines[n].strip()}"
                     for n, _ in missing]
    if mark:
        print(f"  冷的模块：补上了 {added} 处 {COLD_MARK}")
    return problems


def cap():
    """cargo 前面套的那一层：本机是内存上限和 `taskset`，`LM2_NO_CAP=1`（`--no-cap`）时什么都不套。"""
    if os.environ.get("LM2_NO_CAP") == "1":
        return []
    return ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=20G", "-p", "MemorySwapMax=0",
            "env", "CARGO_BUILD_JOBS=12", "taskset", "-c", "0-11"]


def rust_files():
    for base in ("crates", "tools", "xtask"):
        top = os.path.join(ROOT, base)
        for d, dirs, files in os.walk(top):
            dirs[:] = [x for x in dirs if x != "target"]
            for f in files:
                if f.endswith(".rs"):
                    yield os.path.join(d, f)


def strip_comment(line):
    """去掉 `//` 之后的注释（字符串里的 `//` 不算，粗略：数引号）。"""
    quote = False
    i = 0
    while i < len(line):
        c = line[i]
        if c == "\\" and quote:
            i += 2
            continue
        if c == '"':
            quote = not quote
        elif not quote and line.startswith("//", i):
            return line[:i]
        i += 1
    return line


def check_files():
    problems = []
    disabled = 0
    for path in sorted(rust_files()):
        rel = os.path.relpath(path, ROOT)
        with open(path, encoding="utf-8") as f:
            lines = f.read().split("\n")
        if lines and lines[-1] == "":
            lines.pop()
        if len(lines) > MAX_LINES:
            problems.append(f"{rel}：{len(lines)} 行，超过 {MAX_LINES} 行")
        for n, line in enumerate(lines, 1):
            if line.strip() == "#[cfg(any())]":
                disabled += 1
                near = " ".join(lines[max(n - 4, 0) : n + 2])
                if not re.search(r"阶段|块[一二三四五]", near):
                    problems.append(f"{rel}:{n}：关掉的测试要在上面三行或者下面两行写明等哪个阶段、哪一块、为什么")
            if BANNED.search(strip_comment(line)):
                problems.append(f"{rel}:{n}：有禁用的宏：{line.strip()}")
            code = strip_comment(line)
            if UNSAFE.search(code):
                if not rel.startswith(UNSAFE_ALLOWED):
                    problems.append(f"{rel}:{n}：只有 crates/lm2-macmem 许用 unsafe：{line.strip()}")
                elif UNSAFE_BLOCK.search(code) and not any("SAFETY:" in x for x in lines[max(n - 5, 0) : n - 1]):
                    problems.append(f"{rel}:{n}：unsafe 上面四行以内要有 SAFETY: 写明为什么安全：{line.strip()}")
            if rel.startswith(SPAWN_CHECKED) and BARE_SPAWN.search(strip_comment(line)):
                problems.append(f"{rel}:{n}：起线程要用 std::thread::Builder 给小的栈：{line.strip()}")
    if disabled:
        print(f"  暂时关掉的单元测试（#[cfg(any())]）：{disabled} 处，各自写明了等哪个阶段")
    return problems


def resource_hashes():
    """`resources/`（编进程序的）和 `assets/`（不编进程序、随安装带上的，CT-10 起有工具 `web`）下面每个文件的指纹。"""
    out = {}
    for top in ("resources", "assets"):
        for d, _dirs, files in os.walk(os.path.join(ROOT, top)):
            for f in files:
                path = os.path.join(d, f)
                with open(path, "rb") as fh:
                    out[os.path.relpath(path, ROOT)] = hashlib.sha256(fh.read()).hexdigest()
    return out


def check_resources(bless):
    listed = os.path.join(ROOT, "tools", "resources.sha256")
    now = resource_hashes()
    if bless:
        with open(listed, "w") as f:
            for rel in sorted(now):
                f.write(f"{now[rel]}  {rel}\n")
        print(f"重写了 {os.path.relpath(listed, ROOT)}（{len(now)} 个文件）")
        return []
    want = {}
    with open(listed) as f:
        for line in f:
            digest, rel = line.rstrip("\n").split("  ", 1)
            want[rel] = digest
    problems = [f"resources 多了 {r}" for r in sorted(set(now) - set(want))]
    problems += [f"resources 少了 {r}" for r in sorted(set(want) - set(now))]
    problems += [f"resources 改了 {r}" for r in sorted(set(now) & set(want)) if now[r] != want[r]]
    return problems


def check_deps():
    out = subprocess.run(["cargo", "tree", "-p", "lm2", "-e", "normal", "--prefix", "none", "--format", "{p}", "--offline"],
                         cwd=ROOT, capture_output=True, text=True)
    if out.returncode != 0:
        return [f"cargo tree 没成：{out.stderr.strip()}"]
    names = {line.split()[0] for line in out.stdout.splitlines() if line.strip()}
    # lm2-macmem 只在 macOS 上被依赖（在 Mac 上跑门禁时才列得出来）。
    names -= {"lm2", "lm2-net", "lm2-json", "lm2-core", "lm2-ui", "lm2-macmem"}
    allowed = set()
    with open(os.path.join(ROOT, "tools", "deps.txt")) as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                allowed.add(line)
    return [f"不在 tools/deps.txt 里的依赖：{n}" for n in sorted(names - allowed)]


def check_install():
    """第 10 条：安装脚本（仓库根的 `install.sh`）的测试 `tools/install-test.sh`：不联网、不动真系统，几秒。"""
    out = subprocess.run(["bash", os.path.join(ROOT, "tools", "install-test.sh")], cwd=ROOT, capture_output=True,
                         text=True, errors="replace")
    lines = out.stdout.splitlines() + out.stderr.splitlines()
    if out.returncode == 0:
        print("  " + (lines[-1] if lines else "安装脚本：过"))
        return []
    return [line for line in lines if not line.startswith("  过 ")] or [f"tools/install-test.sh 退出码 {out.returncode}"]


def check_web_tool():
    """第 12 条：工具 `web`（`assets/tools/web`）的测试 `tools/web-tool-test.sh`：不联网，几秒。"""
    out = subprocess.run(["bash", os.path.join(ROOT, "tools", "web-tool-test.sh")], cwd=ROOT, capture_output=True,
                         text=True, errors="replace")
    lines = out.stdout.splitlines() + out.stderr.splitlines()
    if out.returncode == 0:
        print("  " + (lines[-1] if lines else "工具 web：过"))
        return []
    return [line for line in lines if not line.startswith("  过 ")] or [f"tools/web-tool-test.sh 退出码 {out.returncode}"]


def check_public():
    """第 13 条：不该公开的字和断掉的链接（`tools/public-check.py`，查工作区里 git 管着的文件）：不联网，几秒。"""
    out = subprocess.run([sys.executable, "-I", os.path.join(ROOT, "tools", "public-check.py")], cwd=ROOT,
                         capture_output=True, text=True, errors="replace")
    lines = out.stdout.splitlines() + out.stderr.splitlines()
    if out.returncode == 0:
        print("  " + (lines[-1] if lines else "不该公开的字：过"))
        return []
    return [line for line in lines if not line.startswith("── ")] or [f"tools/public-check.py 退出码 {out.returncode}"]


def pending():
    out = []
    with open(os.path.join(ROOT, "tools", "pending.txt")) as f:
        for line in f:
            line = line.strip()
            if line and not line.startswith("#"):
                out.append(line.split(" ", 2))
    return out


def cargo(*args):
    print("$ cargo " + " ".join(args), flush=True)
    return subprocess.run(cap() + ["cargo", *args], cwd=ROOT).returncode == 0


def cargo_kept(*args):
    """同 [`cargo`]，输出照旧印出来，另外一行行留着交回（`--recheck` 要从里面认出红了的测试）。"""
    print("$ cargo " + " ".join(args), flush=True)
    kept = []
    with subprocess.Popen(cap() + ["cargo", *args], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True, errors="replace") as run:
        for line in run.stdout:
            sys.stdout.write(line)
            sys.stdout.flush()
            kept.append(line.rstrip("\n"))
    return run.returncode == 0, kept


PTY_RUNNING = re.compile(r"^\s*Running tests/pty/main\.rs ")
OTHER_RUNNING = re.compile(r"^\s*(Running|Doc-tests) ")
FAILED_TEST = re.compile(r"^test (\S+) \.\.\. FAILED$")


def pty_failures(lines):
    """`cargo test` 的输出里，端到端测试程序（`tests/pty/main.rs`）里红了的测试的名字，照先后、不重复。"""
    names, in_pty = [], False
    for line in lines:
        if PTY_RUNNING.match(line):
            in_pty = True
        elif OTHER_RUNNING.match(line):
            in_pty = False
        found = FAILED_TEST.match(line)
        if in_pty and found and found.group(1) not in names:
            names.append(found.group(1))
    return names


def recheck(names, times):
    """端到端里红了的每一条单独再跑 `times` 遍，印出哪些是「整套里红、单跑都绿」，哪些「单跑也红」。"""
    print(f"端到端红了 {len(names)} 条，各单独再跑 {times} 遍：", flush=True)
    timing, broken = [], []
    for name in names:
        red = 0
        for _ in range(times):
            run = subprocess.run(cap() + ["cargo", "test", "-q", "-p", "lm2", "--test", "pty", "--", "--exact", name],
                                 cwd=ROOT, capture_output=True, text=True, errors="replace")
            red += run.returncode != 0
        print(f"  {name}：单跑 {times} 遍红 {red} 遍", flush=True)
        (broken if red else timing).append((name, red))
    if timing:
        print(f"  整套里红、单跑 {times} 遍都绿（像是时机，照样算没过）：")
        for name, _ in timing:
            print(f"    {name}")
    if broken:
        print("  单跑也红（多半真坏了）：")
        for name, red in broken:
            print(f"    {name}（{times} 遍红 {red} 遍）")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--bless-resources", action="store_true")
    parser.add_argument("--mark-cold", action="store_true", help="冷的模块里没标 #[optimize(size)] 的函数补上（第 11 条）")
    parser.add_argument("--no-cap", action="store_true", help="cargo 不套 systemd-run、taskset（CI 上用，同 LM2_NO_CAP=1）")
    parser.add_argument("--skips", action="store_true",
                        help="只印出跳过 tools/pending.txt 里那几条的测试参数（`--skip <名字>`，CI 上别的 cargo test 用）")
    parser.add_argument("--recheck", type=int, metavar="N", default=0,
                        help="测试那一步红了时，端到端里红的每一条单独再跑 N 遍，分开印「单跑都绿」的和「单跑也红」的")
    parser.add_argument("--test-threads", type=int, metavar="N",
                        help="测试那一步每个测试程序同时跑几条（RUST_TEST_THREADS）")
    args = parser.parse_args()
    if args.skips:
        print(" ".join(a for p in pending() for a in ("--skip", p[0])))
        return
    if args.no_cap:
        os.environ["LM2_NO_CAP"] = "1"
    failed = []
    for name, problems in (("行数和禁用的宏", check_files()), ("给模型看的字", check_resources(args.bless_resources)),
                           ("冷的模块按大小编", check_cold(args.mark_cold)), ("安装脚本", check_install()),
                           ("工具 web", check_web_tool()), ("不该公开的字", check_public())):
        for p in problems:
            print(f"  {p}")
        if problems:
            failed.append(name)
    if not args.quick:
        steps = [
            ("格式", ("fmt", "--all", "--check")),
            ("clippy", ("clippy", "--workspace", "--all-targets", "--", "-D", "warnings")),
            ("测试", ("test", "--workspace", "--", *[a for p in pending() for a in ("--skip", p[0])])),
            ("许可证", ("xtask", "licenses")),
            ("第三方许可证清单", ("xtask", "notices", "--check")),
        ]
        for name, stage, why in pending():
            print(f"  跳过（等{stage}）：{name}：{why}")
        if args.test_threads:
            os.environ["RUST_TEST_THREADS"] = str(args.test_threads)
        for name, cmd in steps:
            if name == "测试" and args.recheck > 0:
                ok, lines = cargo_kept(*cmd)
                if not ok:
                    failed.append(name)
                    names = pty_failures(lines)
                    if names:
                        recheck(names, args.recheck)
            elif not cargo(*cmd):
                failed.append(name)
        problems = check_deps()
        for p in problems:
            print(f"  {p}")
        if problems:
            failed.append("依赖")
    print("门禁：" + ("过" if not failed else "没过：" + "、".join(failed)))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
