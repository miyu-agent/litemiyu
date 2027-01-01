#!/bin/sh
# 最小构建。用法：tools/build-min.sh [给 cargo 的参数，例如 --no-default-features]。要换一个 cargo 时写在环境变量 CARGO 里。
# 产物：target/<目标>/release/ 里的 mi、mi-config、mi-mcp，旁边的 mi.map 是链接的清单。怎么链接见 link.sh。要有 python3 和 binutils。
# 目标默认是 x86-64。别的 CPU：TARGET=aarch64-unknown-linux-musl tools/build-min.sh，另外要有 clang，和 rustup target add <目标> 装的 musl。
# macOS 在 Mac 上编：TARGET=aarch64-apple-darwin tools/build-min.sh，要有 Xcode 的命令行工具。
# MIPS64 小端（龙芯 3A4000 及更早的）：TARGET=mips64el-unknown-linux-muslabi64，要的东西和步骤见 experiments/mips64el/README.md。
set -e
cd "$(dirname "$0")/.."
export TARGET="${TARGET:-x86_64-unknown-linux-musl}"
exe=${CARGO_TARGET_DIR:-target}/$TARGET/release/mi
small="-Zlocation-detail=none -Zfmt-debug=none -Cforce-unwind-tables=no -Cpanic=immediate-abort -Zunstable-options"
build() { "${CARGO:-cargo}" build --release --target "$TARGET" -Zbuild-std=std,panic_abort -Zbuild-std-features=optimize_for_size "$@"; }
# macOS 用系统的链接器，不分段、不排先后：那里看的占用不算没有改过的文件页，做了也不变（DESIGN.md「macOS 上的占用」）。三个上限也因此不查。
case $TARGET in *-apple-darwin)
    export RUSTFLAGS="$small"
    build "$@"
    ls -l "$exe" "$exe-config" "$exe-mcp"; exit ;;
# MIPS64：apart.py 不认它的重定位，所以只链一遍，不分段，也不查上限。rustup 没有它的 C 库，用自己编的。dynamic-undefined-weak：没有链进来的
# 弱引用（标准库的 getrandom），地址是 0；不加的话链接器把它和自己的地址记在一起，启动时都加上程序的位置，就不是 0 了，叫了就崩溃。
mips64el-*)
    export LINK_ONCE=1 RUSTFLAGS="$small -Clinker-flavor=gcc -Clinker=$PWD/tools/link.sh -Ctarget-feature=+crt-static -Lnative=${MUSL_HOME:?要设成放着 musl 的目录，见 experiments/mips64el/README.md}/lib -Clink-arg=-Wl,-z,dynamic-undefined-weak"
    build "$@"
    ls -l "$exe" "$exe-config" "$exe-mcp"; exit ;;
esac
# 最后用它们查上限：没有的话什么也查不出来，看着像没有超过。
for c in readelf size; do command -v $c > /dev/null || { echo "build-min.sh：要有 binutils 的 $c" >&2; exit 1; }; done
# cargo 不知道程序还依赖这几个文件：改过就让它重新链接。
for f in tools/cold.ld tools/link.sh tools/apart.py tools/tls.txt; do
    if [ "$f" -nt "$exe" ]; then touch src/main.rs src/config/main.rs src/mcp/main.rs; fi
done
# relax：叫 C 库的函数时直接写地址。不加的话每个函数在一张地址表里占 8 字节，启动时都要改写，放在每个进程自己的内存里。
export RUSTFLAGS="-Zrelax-elf-relocations=yes $small -Clinker-flavor=gcc -Clinker=$PWD/tools/link.sh"
# 龙芯、riscv64 不写明就编成动态链接的。x86-64 的不加：参数变了，名字里的散列也变，编出来的程序就不一样了。
# Android 的 C 库只能动态链接。
case $TARGET in x86_64-unknown-linux-* | *-android) ;; *) RUSTFLAGS="$RUSTFLAGS -Ctarget-feature=+crt-static" ;; esac
# x86-64 以外的，编译器会把几个函数里一样的一小截抽出来共用（OUTLINED_FUNCTION_…）。抽出来的都放在平常的那一段，大多只有少用的代码走到，平常的反而多 7～11 kB。
case $TARGET in x86_64-*) ;; *) RUSTFLAGS="$RUSTFLAGS -Cllvm-args=-enable-machine-outliner=never" ;; esac
build "$@"
# 换着特性编的时候 cargo 会拿以前链好的来用，清单也要是那一次的：看它是哪一个文件的硬链接。
find "${exe%/*}" -samefile "$exe" ! -path "$exe" -exec cp {}.map "$exe.map" \;
# cold.ld 里照名字列的、自己写的类型的析构和闭包，没有编译器的标记可以认：改了类型、换了工具链就对不上，悄悄回到平常的那一段。
# 一个都没有对上的说出来；有警告的，改好再合并。
python3 -I - tools/cold.ld "$exe.map" <<'PY'
import fnmatch, os, re, sys
ld, have = (open(p).read() for p in sys.argv[1:])
have = re.findall(r"(?:^ |:\()\.text\.(?:unlikely\.)?([^\s)]+)", have.split("Linker script and memory map", 1)[-1], re.M)     # GNU ld 的清单，lld 的清单
names = re.findall(r"\.text\.(?:unlikely\.)?((?:_R\S*|\*)_(?:3app|6yujian)\d[^\s)]*)", ld)
gone = sorted({n for n in names if not fnmatch.filter(have, n)})
# 排先后的名单里写的都以 `*` 开头，标着 #[cold]：对不上只是没有挨着放，不算警告。
if apart := [n for n in gone if n[0] == "*"]:
    print(f"tools/cold.ld 里挨着放的名单有 {len(apart)} 个名字没有对上，用到它们时会多载入几片。多了就照那个文件开头写的重做：", *apart, sep="\n  ")
# Vec 变长的那个函数只看元素有多大：一样大的合成一份，留下哪一个类型的名字跟着版本号变，谁也没有改错。
if same := [n for n in gone if n[0] != "*" and "7raw_vec" in n]:
    print("tools/cold.ld 里的这几个名字和别的类型的合成了一份，留下的是另一个名字，各占几十字节：", *same, sep="\n  ")
if lost := [n for n in gone if n[0] != "*" and n not in same]:
    # 名单照 x86-64 的 Linux 写。别的目标上编译器多内联一两个的，去不掉，只说一声；改了类型的，编电脑上的时候会警告。
    print("warning: " * os.environ["TARGET"].startswith("x86_64-unknown-linux-") + "tools/cold.ld 里的这几个名字没有对上，它们的代码在平常的那一段里。改了类型的请改名字，被内联了的请去掉：", *lost, sep="\n  ")
PY
# 三个上限（DESIGN.md「构建」）：过了，每个进程就多占一页。龙芯的指令长一些，一页是 16 kB，前后两个另写。riscv64 的指令短，多半只占
# 2 字节；编译器不会在它上面把 `match` 换成的表写成相对地址，指针表多 0.7 kB，占四页。
text=348160 relro=0x003000
case $TARGET in
    loongarch64-*) text=376832 relro=0x004000 ;;
    riscv64gc-*) text=266240 relro=0x004000 ;;
    *-android) text=309248 relro=0x005d00 ;; # 照量到的加不到 1%：C 库在系统里，不在程序里；指针表里有证书的名单
esac
size -A "$exe" | awk -v text=$text '$1 == ".text" && $2 > text || $1 == ".rodata" && $2 > 32768 { print "warning: " $1 " 有 " $2 " 字节，超过了上限，每个进程会多占内存，见 DESIGN.md 的“构建”一节。" }'
readelf -lW "$exe" | awk -v relro=$relro '$1 == "GNU_RELRO" && $5 "" > relro "" { print "warning: GNU_RELRO 有 " $5 " 字节，超过了上限，每个进程会多占内存，见 DESIGN.md 的“构建”一节。" }'
ls -l "$exe" "$exe-config" "$exe-mcp"
