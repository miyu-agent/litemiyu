#!/usr/bin/env python3
"""交叉编译到嵌入式 Linux 常见的几种 CPU，在 qemu 的用户态模拟器里跑测试。

    python3 -I tools/cross.py headers <musl 的源码包>   从 musl 官方的源码包装各个架构的 C 头文件（ring 的 C 要 string.h）
    python3 -I tools/cross.py build <目标>              照发版的编法编，去了符号拷到 target/cross/<目标>/litemiyu
    python3 -I tools/cross.py test <目标> [cargo test 的参数…]   在 qemu 的用户态模拟器里跑测试
    python3 -I tools/cross.py env <目标>                印出编这个目标用的环境变量（自己敲 cargo 时用）

目标是 [`TARGETS`] 里的六个：`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`、
`riscv64gc-unknown-linux-musl` 三个是正式的；`loongarch64-unknown-linux-musl`（龙芯，只管新世界：上游内核和新版发行版的那一套
接口）在试；`x86_64-unknown-linux-musl` 只为照同一套编法比文件大小（发的照旧由
`tools/order.py` 编）；`mipsel-unknown-linux-musl`（老路由器）只是试过：rustup 没有现成的标准库和
musl 的 C 库（标准库跟着重编，C 库用 `libc` 从 musl 源码编），而且 mips32 没有 64 位的原子操作，现在的源码在 `lm2-core` 等处用
`AtomicU64`，`build` 编到那里就停（2026-11-26 帮手三十一记的，要不要改等项目主人定）；mips 上 rustix 另要一个编译参数
（[`EXTRA_RUSTFLAGS`]）。和发版是同一份代码：不为哪个架构另开功能
开关、另砍界面。

**怎么编**（不装交叉的 gcc，不用 sudo）：
- C 和汇编（ring）用本机的 clang，cc 这个 crate 见到 clang 自己加 `--target=…` 和这个架构的浮点、指令集参数；头文件用
  `headers` 从 musl 官方源码装到 `target/cross/sysroot/<musl 的架构名>/usr/include`，经 `--sysroot` 给 clang，不用本机
  `/usr/include` 里 glibc 的。
- 链接照 `tools/order.py`：链接器驱动用 clang（带 `--target=…`），链接器是工具链自带的 rust-lld（`-fuse-ld=lld`，`-B` 指工具链
  里 `gcc-ld` 那一层包装）。musl 的启动文件、`libc.a`、`libunwind.a` 用 rustup 给这个目标装的那一份（`self-contained`）。
- riscv64、loongarch64、mipsel 这三个目标默认是动态链接（目标说明里没有 `crt-static-default`），一律加 `-C target-feature=+crt-static`，
  同另外两个一样是全静态的单文件。

**`build` 的编法**照 `tools/order.py` 的 `rustflags`、`build`：标准库跟着重编（`order.BUILD_STD`：`std,panic_abort`、
`optimize_for_size`）、发行配置（`opt-level = "s"`、整个程序一起 LTO、`panic = "abort"`）、不编成位置无关的
（`-C relocation-model=static`）、去掉本机的源码路径前缀（`order.remap`）、`-z pack-relative-relocs`、`--icf=all`。**不排函数**：
排函数在 qemu 里照 x86_64 的剧本录，录的是 x86_64 的这一份，清单搬不到别的架构；`.init`、`.fini` 挪到前面那一步也是排函数的一部分，
一起不做。先不去符号编，再用 `llvm-strip --strip-all`（认得各个架构）去符号，同 `order.py` 最后一步。

**`test`**：`CARGO_TARGET_<目标>_RUNNER` 设成这个架构的 qemu 用户态模拟器，cargo 编出来的测试程序在模拟器里跑。测试里还要
直接起别的架构的程序（端到端测试起 `litemiyu`，几条单元测试经 `current_exe` 再起测试程序自己），这要内核的 binfmt_misc 认得这个
架构。宿主的 binfmt_misc 不动、不用 sudo：cargo 在一个只属于这一次的用户命名空间里跑，里面另挂一份私有的 binfmt_misc
（Linux 6.7 起每个用户命名空间能有自己的一份），只登记这个目标的模拟器（[`binfmt_rule`]，`F`：登记时就打开模拟器）；登记完再进
一层用户命名空间，把用户号、组号照回自己的（测试照常是普通用户，没有特权，读不了别人的文件）。命名空间随 cargo 退出没了，登记跟着没。
`tools/pending.txt` 照门禁（`tools/gate.py` 第 3 条）跳过。编测试用工具链带的标准库（平常的编法，同门禁），只有 mipsel 没有现成的、
要 `-Zbuild-std`（这样编的测试链不上，见 [`own_libc`]）。

编译套 `systemd-run --user --scope` 的内存上限（20 GB，不许换出），同 `tools/gate.py`；`--no-cap`（放在子命令前面）或者环境变量
`LM2_NO_CAP=1` 关掉这一层（CI 上用）。编译目录照 `CARGO_TARGET_DIR`，没设的是
`target/cross/cargo`（和平常的 `target/` 分开：`RUSTFLAGS` 不同，混用会互相重编）。
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gate  # noqa: E402
import order  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "target", "cross")
SYSROOT = os.path.join(OUT, "sysroot")
BINARY = "litemiyu"


def cap():
    """cargo 前面套的内存上限（同 `tools/gate.py`）；`LM2_NO_CAP=1`（`--no-cap`）时什么都不套（CI 上没有用户的 systemd 会话）。"""
    if os.environ.get("LM2_NO_CAP") == "1":
        return []
    return ["systemd-run", "--user", "--scope", "-q", "-p", "MemoryMax=20G", "-p", "MemorySwapMax=0",
            "env", "CARGO_BUILD_JOBS=8"]

# musl 官方的源码包（https://musl.libc.org/releases/musl-1.2.5.tar.gz），只取头文件。
MUSL = "musl-1.2.5"
MUSL_SHA256 = "a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4"

# 目标 → (qemu 的用户态模拟器, clang 的 --target, musl 的架构名, rustup 有没有现成的标准库和 musl 的 C 库, C 另加的参数)
# mipsel 的目标是软浮点（`+soft-float`），cc 这个 crate 不给 clang 加 `-msoft-float`，ring 的 C 照 clang 默认的 `-mfpxx` 编，
# 链接时 rust-lld 报「floating point ABI '-mfpxx' is incompatible with target floating point ABI '-msoft-float'」。
TARGETS = {
    # 本机的目标照同一套编法编一份（不排函数），只为和别的架构比文件大小；发的 x86_64 程序照旧由 `tools/order.py` 编。
    "x86_64-unknown-linux-musl": ("qemu-x86_64", "x86_64-unknown-linux-musl", "x86_64", True, ""),
    "aarch64-unknown-linux-musl": ("qemu-aarch64", "aarch64-unknown-linux-musl", "aarch64", True, ""),
    "armv7-unknown-linux-musleabihf": ("qemu-arm", "armv7-unknown-linux-musleabihf", "arm", True, ""),
    "riscv64gc-unknown-linux-musl": ("qemu-riscv64", "riscv64-unknown-linux-musl", "riscv64", True, ""),
    "loongarch64-unknown-linux-musl": ("qemu-loongarch64", "loongarch64-unknown-linux-musl", "loongarch64", True, ""),
    "mipsel-unknown-linux-musl": ("qemu-mipsel", "mipsel-unknown-linux-musl", "mips", False, " -march=mips32r2 -msoft-float"),
}


# 目标 → 另加的 `RUSTFLAGS`。mips 上 rustix 默认走 libc 那一套（mips 的内联汇编在 Rust 里还不稳定），那一套照 glibc 的习惯
# 以为 `TCSANOW` 等于 `TCSETS`，可 libc 这个 crate 给 musl 的 `TCSANOW` 是 0：`tcsetattr` 拼出的 ioctl 号不对（`0x8030001d`），
# 进不了原始模式，全屏界面报「Not a tty (os error 25)」（2026-11-26 在 OpenWrt malta 和 qemu-mipsel 里都重现了）。钉的是 nightly，
# 打开 rustix 的 `rustix_use_experimental_asm`，走直接发系统调用的那一套（常量来自 linux-raw-sys，`TCSANOW` 是 0x540e），就对了。
EXTRA_RUSTFLAGS = {
    "mipsel-unknown-linux-musl": " --cfg rustix_use_experimental_asm",
}

# 目标 → ELF 的位数（1 是 32 位、2 是 64 位）和机器号（`e_machine`）：在私有的 binfmt_misc 里登记模拟器用（[`binfmt_rule`]）。
ELF = {
    "x86_64-unknown-linux-musl": (2, 0x3E),
    "aarch64-unknown-linux-musl": (2, 0xB7),
    "armv7-unknown-linux-musleabihf": (1, 0x28),
    "riscv64gc-unknown-linux-musl": (2, 0xF3),
    "loongarch64-unknown-linux-musl": (2, 0x102),
    "mipsel-unknown-linux-musl": (1, 0x08),
}
BINFMT = "/proc/sys/fs/binfmt_misc"


def upper(target):
    return target.upper().replace("-", "_")


def target_dir():
    return os.environ.get("CARGO_TARGET_DIR") or os.path.join(OUT, "cargo")


def sysroot(target):
    path = os.path.join(SYSROOT, TARGETS[target][2])
    if not os.path.isfile(os.path.join(path, "usr", "include", "string.h")):
        raise SystemExit(f"没有 {path}/usr/include：先跑 `python3 -I tools/cross.py headers <{MUSL}.tar.gz>`")
    return path


def link_flags(target):
    """链接和静态链接的参数（`build`、`test` 都要）。"""
    return (f"-C target-feature=+crt-static -C link-arg=--target={TARGETS[target][1]}"
            f" -C link-arg=-fuse-ld=lld -C link-arg=-B{order.gcc_ld()}"
            # rustc 照 gcc 的习惯给 `-no-pie`，clang 带着 `-nostartfiles` 时用不上它、每次链接都警告一句，不印。
            " -C link-arg=-Wno-unused-command-line-argument")


def environment(target, rustflags):
    """编这个目标的环境变量：C 编译器、归档器、链接器、`RUSTFLAGS`。`RUSTFLAGS` 带 `--target` 时只给程序和标准库，不给构建脚本。"""
    under = target.replace("-", "_")
    return {
        f"CC_{under}": "clang",
        f"AR_{under}": "llvm-ar",
        f"CFLAGS_{under}": f"--sysroot={sysroot(target)}" + TARGETS[target][4],
        f"CARGO_TARGET_{upper(target)}_LINKER": "clang",
        "RUSTFLAGS": rustflags + own_libc(target) + EXTRA_RUSTFLAGS.get(target, ""),
    }


def own_libc(target):
    """rustup 没有现成的 musl C 库的目标（mipsel）：用 `libc` 从 musl 源码编的那一份（`target/cross/sysroot/<架构>/usr/lib`）。
    不用 rustc 的 `self-contained`（那个目录不存在），启动文件照链接的先后自己给；`libunwind.a` 是空的：发版的编法是
    `panic = "abort"`、标准库不带 `backtrace`，不调展开的函数（测试要展开，这样编的测试链不上）。"""
    if TARGETS[target][3]:
        return ""
    lib = os.path.join(sysroot(target), "usr", "lib")
    if not os.path.isfile(os.path.join(lib, "libc.a")):
        raise SystemExit(f"没有 {lib}/libc.a：先跑 `python3 -I tools/cross.py libc {target} <{MUSL}.tar.gz>`")
    return (f" -C link-self-contained=no -C link-arg=-nostartfiles -Z pre-link-arg={lib}/crt1.o"
            f" -Z pre-link-arg={lib}/crti.o -C link-arg={lib}/crtn.o -L {lib}")


def release_flags(target):
    """照 `order.rustflags` 的发版参数，去掉排函数的几样（排序文件、`hot.ld`、`.init` 挪前面的链接脚本、链接地图）。"""
    return ("-C relocation-model=static " + order.remap().lstrip() + " " + link_flags(target)
            + " -C link-arg=-Wl,-z,pack-relative-relocs -C link-arg=-Wl,--icf=all")


def need_tools(*tools):
    missing = [t for t in tools if shutil.which(t) is None]
    if missing:
        raise SystemExit("要装：" + "、".join(missing))


def headers(tarball):
    """从 musl 的源码包装头文件：每个架构一份（`bits/alltypes.h` 这些照架构生成，一个架构一棵解开的源码树，不共用 `obj/`）。"""
    need_tools("make", "sed")
    check_musl(tarball)
    for arch in sorted({t[2] for t in TARGETS.values()}):
        with tempfile.TemporaryDirectory(dir=OUT if os.path.isdir(OUT) else None) as work:
            with tarfile.open(tarball) as tar:
                tar.extractall(work, filter="data")
            prefix = os.path.join(SYSROOT, arch, "usr")
            subprocess.run(["make", "-s", "-C", os.path.join(work, MUSL), f"ARCH={arch}", f"prefix={prefix}",
                            "includedir=$(prefix)/include", "install-headers"], check=True, stdout=subprocess.DEVNULL)
        print(f"{arch}：{prefix}/include")


def libc(target, tarball):
    """rustup 没有现成 C 库的目标：用本机的 clang 从 musl 源码编 `libc.a` 和启动文件，放进这个目标的 sysroot。"""
    need_tools("make", "clang", "llvm-ar", "llvm-ranlib")
    check_musl(tarball)
    if TARGETS[target][3]:
        raise SystemExit(f"{target} 用 rustup 装的那一份 musl，不用自己编")
    lib = os.path.join(sysroot(target), "usr", "lib")
    with tempfile.TemporaryDirectory(dir=OUT) as work:
        with tarfile.open(tarball) as tar:
            tar.extractall(work, filter="data")
        tree = os.path.join(work, MUSL)
        cc = f"clang --target={TARGETS[target][1]}{TARGETS[target][4]}"
        subprocess.run(["./configure", f"--target={TARGETS[target][1]}", "--disable-shared"], cwd=tree, check=True,
                       stdout=subprocess.DEVNULL, env=dict(os.environ, CC=cc, AR="llvm-ar", RANLIB="llvm-ranlib"))
        made = ["lib/libc.a", "lib/crt1.o", "lib/crti.o", "lib/crtn.o"]
        subprocess.run(["make", "-s", "-j8", *made], cwd=tree, check=True, stdout=subprocess.DEVNULL)
        os.makedirs(lib, exist_ok=True)
        for name in made:
            shutil.copy(os.path.join(tree, name), lib)
    subprocess.run(["llvm-ar", "rcs", os.path.join(lib, "libunwind.a")], check=True)
    print(f"{target}：{lib}")


def check_musl(tarball):
    with open(tarball, "rb") as f:
        digest = hashlib.sha256(f.read()).hexdigest()
    if digest != MUSL_SHA256:
        raise SystemExit(f"{tarball} 的 SHA-256 是 {digest}，不是 {MUSL} 的 {MUSL_SHA256}")


def cargo(target, args, env, wrap=lambda argv: argv):
    full = dict(os.environ, CARGO_TARGET_DIR=target_dir(), **env)
    print("$ cargo " + " ".join(args), flush=True)
    return subprocess.run(wrap(cap() + ["cargo", *args]), cwd=ROOT, env=full).returncode


def build(target):
    need_tools("clang", "llvm-ar", "llvm-strip")
    env = environment(target, release_flags(target))
    env.update(order.BUILD_STD, CARGO_PROFILE_RELEASE_STRIP="false")
    if cargo(target, ["build", "--release", "--locked", "-p", "lm2", "--target", target], env) != 0:
        raise SystemExit(f"{target}：编不过（上面是 cargo 的报错）")
    built = os.path.join(target_dir(), target, "release", BINARY)
    os.makedirs(os.path.join(OUT, target), exist_ok=True)
    final = os.path.join(OUT, target, BINARY)
    shutil.copy2(built, final + ".tmp")
    subprocess.run(["llvm-strip", "--strip-all", final + ".tmp"], check=True)
    os.replace(final + ".tmp", final)
    kind = subprocess.run(["file", "-b", final], capture_output=True, text=True).stdout.strip() if shutil.which("file") else ""
    print(f"{final}：{os.path.getsize(final)} 字节（去了符号）{kind}")


def binfmt_rule(target):
    """binfmt_misc 的一条登记：小端、这个位数和机器号的 ELF（可执行的、位置无关的都认：`e_type` 的掩码是 `0xfe`）交给模拟器。
    `EI_OSABI`、`EI_ABIVERSION` 不看（mips 的程序 `EI_ABIVERSION` 是 1）。"""
    bits, machine = ELF[target]
    magic = b"\x7fELF" + bytes([bits, 1, 1]) + bytes(9) + b"\x02\x00" + machine.to_bytes(2, "little")
    mask = b"\xff" * 7 + b"\x00\x00" + b"\xff" * 7 + b"\xfe\xff\xff\xff"
    escape = lambda raw: "".join(f"\\x{b:02x}" for b in raw)  # noqa: E731
    return f":lm2-{TARGETS[target][0]}:M::{escape(magic)}:{escape(mask)}:{shutil.which(TARGETS[target][0])}:F"


def private_binfmt(target, argv):
    """`argv` 换成在私有的 binfmt_misc 里跑的命令（开头「`test`」）：外层用户命名空间里自己是 root，挂上、登记（[`enter`]）；
    再进一层，用户号、组号照回自己的。"""
    need_tools("unshare", "mount")
    return ["unshare", "--user", "--map-root-user", "--mount", sys.executable, "-I", os.path.abspath(__file__),
            "_binfmt", target, str(os.getuid()), str(os.getgid()), "--", *argv]


def enter(target, uid, gid, argv):
    subprocess.run(["mount", "-t", "binfmt_misc", "binfmt_misc", BINFMT], check=True)
    with open(os.path.join(BINFMT, "register"), "w") as f:
        f.write(binfmt_rule(target))
    os.execvp("unshare", ["unshare", "--user", f"--map-user={uid}", f"--map-group={gid}", "--", *argv])


def test(target, extra):
    qemu = TARGETS[target][0]
    need_tools("clang", "llvm-ar", qemu)
    env = environment(target, link_flags(target))
    env[f"CARGO_TARGET_{upper(target)}_RUNNER"] = shutil.which(qemu)
    if not TARGETS[target][3]:
        env.update(order.BUILD_STD)
    # cargo test 的参数和测试程序的参数照 `--` 分开；pending.txt 的跳过加在测试程序那一半（同 gate.py）。
    if "--" in extra:
        at = extra.index("--")
        cargo_args, test_args = extra[:at], extra[at + 1:]
    else:
        cargo_args, test_args = extra, []
    for name, stage, why in gate.pending():
        print(f"  跳过（等{stage}）：{name}：{why}")
    skips = [a for p in gate.pending() for a in ("--skip", p[0])]
    args = ["test", "--locked", "--target", target, *(cargo_args or ["--workspace"]), "--", *skips, *test_args]
    # 本机的架构不登记（登记了连 `unshare`、模拟器自己都交给模拟器，转不出来）：只有测试程序本身在模拟器里跑。
    native = target.split("-")[0] == os.uname().machine
    return cargo(target, args, env, wrap=(lambda argv: argv) if native else (lambda argv: private_binfmt(target, argv)))


def main():
    parser = argparse.ArgumentParser(description="交叉编译到嵌入式 Linux 的几种 CPU，在 qemu 里跑测试")
    parser.add_argument("--no-cap", action="store_true", help="cargo 不套 systemd-run（同 LM2_NO_CAP=1）")
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("headers", help="从 musl 的源码包装头文件").add_argument("tarball")
    own = sub.add_parser("libc", help="rustup 没有现成 C 库的目标（mipsel）：从 musl 的源码包编一份")
    own.add_argument("target", choices=sorted(t for t, v in TARGETS.items() if not v[3]))
    own.add_argument("tarball")
    for name in ("build", "env"):
        sub.add_parser(name).add_argument("target", choices=sorted(TARGETS))
    run = sub.add_parser("test")
    run.add_argument("target", choices=sorted(TARGETS))
    run.add_argument("rest", nargs=argparse.REMAINDER, help="交给 cargo test 的参数（`--` 后面的交给测试程序）")
    if sys.argv[1:2] == ["_binfmt"]:
        # [`private_binfmt`] 的外层命名空间里：挂上、登记，再进一层跑 cargo。
        target, uid, gid = sys.argv[2:5]
        enter(target, uid, gid, sys.argv[6:])
    args = parser.parse_args()
    if args.no_cap:
        os.environ["LM2_NO_CAP"] = "1"
    if args.command == "headers":
        os.makedirs(OUT, exist_ok=True)
        headers(os.path.abspath(args.tarball))
    elif args.command == "libc":
        libc(args.target, os.path.abspath(args.tarball))
    elif args.command == "build":
        build(args.target)
    elif args.command == "env":
        env = environment(args.target, release_flags(args.target))
        env.update(order.BUILD_STD)
        for key, value in env.items():
            print(f"{key}={value!r}")
    else:
        sys.exit(test(args.target, args.rest))


if __name__ == "__main__":
    main()
