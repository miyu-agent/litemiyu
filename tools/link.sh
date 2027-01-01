#!/bin/sh
# 最小构建的链接器，rustc 把它当 cc 叫（见 build-min.sh）。同样的东西链两遍：第一遍照 cold.ld 分出少用的代码，留着重定位；apart.py 看着它写出
# 第二遍用的脚本：只有 TLS 用得到的代码和表单独一段，连 http 的会话一点 TLS 都不载入，占用和不带 TLS 编的差不多；只有少用的代码用得到的
# 字和表挨着用它的函数放。重定位表用紧凑的写法（DT_RELR）：程序在内存里的位置每次随机，启动时要改写约 380 个指针，原来一个占
# 24 字节，现在一个约一位。改写由程序自己带的 musl 做（1.2.4 起认得），和内核的版本无关。
# 链接的清单放在程序旁边，tools/cold.py 照它认函数的名字。
set -e
here=$(dirname "$0"); prev=
for a; do
    if [ "$prev" = -o ]; then out=$a; fi
    prev=$a
done
both="-Wl,-z,pack-relative-relocs"
case $TARGET in
# 不在 .dynamic 里给装好以后改程序的工具留空格。只有 GNU ld 认这个参数。
x86_64-unknown-linux-*) ld="cc -Wl,--spare-dynamic-tags=0" ;;
# Android：同下，C 库的桩、启动代码、libunwind 用 NDK 里的（API 24，Android 7 起；手机应用也是它）。重定位表用 Android 自己的紧凑写法：DT_RELR 要到 Android 11 才认。
*-linux-android) ndk=$(echo "${ANDROID_NDK_HOME:?要设成 NDK 的目录，用的是 r30}"/toolchains/llvm/prebuilt/*)
   ld="clang --target=${TARGET}24 --sysroot=$ndk/sysroot -L$(echo "$ndk"/lib/clang/*/lib/linux/"${TARGET%%-*}") -fuse-ld=lld -B$(echo "$(rustc --print sysroot)"/lib/rustlib/*/bin/gcc-ld) -Wno-unused-command-line-argument"
   both="-Wl,--rosegment,-z,max-page-size=16384,--pack-dyn-relocs=android" ;;
# 别的 CPU 用 clang 和工具链自带的 lld：每一种都认，不用各装一份 gcc 和 binutils。rustc 给龙芯写了 --no-rosegment，只读的和代码会并成一段，改回来。
# riscv64 的目标名，rustc 带着指令扩展（riscv64gc-…），clang 不带。
*) ld="clang --target=$(echo "$TARGET" | sed 's/^riscv64gc-/riscv64-/') -fuse-ld=lld -B$(echo "$(rustc --print sysroot)"/lib/rustlib/*/bin/gcc-ld) -Wno-unused-command-line-argument"
   both="-Wl,--rosegment,-z,pack-relative-relocs" ;;
esac
# 测试用的那些只链一遍，不分段（other-cpu.sh）。
[ -z "$LINK_ONCE" ] || exec $ld "$@"
# 第一遍不去符号。
( for a; do shift; [ "$a" = -Wl,--strip-all ] || set -- "$@" "$a"; done; $ld "$@" "$both,-T,$here/cold.ld" -Wl,-q,-Map="$out.1.map" -o "$out.1" )
# 弱引用的名字没有链进来的，地址是 0，叫了就崩溃，链接器却不说。标准库自己的几处会先看是不是 0，我们写的不会。
weak=$(nm "$out.1")
for f in $(echo "$weak" | sed -n 's/^ *w //p'); do
    if grep -rnE "libc::(\{[^}]*)?\<$f\>|^ *(pub )?(safe |unsafe )?fn $f\(.*;" "$here/../src" "$here/../core/src" --include=*.rs | grep -vE '^[^:]*:[0-9]+:[[:space:]]*//' >&2; then
        echo "link.sh：$f 没有链进来（标准库里是弱引用），上面几处叫到它会崩溃。请改用 libc::syscall。" >&2; exit 1
    fi
done
python3 "$here/apart.py" "$out.1" "$out.1.map" > "$out.ld"
$ld "$@" "$both,-T,$out.ld" -Wl,-Map="$out.map"
# split.rs 照载入的段认这几样：脚本里写了的每一样都要自己占一段。没有的、和别的并成一段的，不影响对错，只是一直多占内存，所以在这里停下。
for s in $(sed -n 's/^  \.\(text_cold\|tls_text\|text_boot\) : .*{$/\1/p' "$out.ld"); do
    readelf -lW "$out" | grep -qE "^ +[0-9]+ +\.$s *$" || { echo "link.sh：.$s 应当单独一段载入，现在没有，或者和别的并成了一段：" >&2; readelf -lW "$out" | sed -n '/Segment Sections/,$p' >&2; exit 1; }
done
# 少用的一段切成片载入，cold.ld 里挨着放的几组照片的边界排：开头不在一页的开头，每一组都会多载入一片。
case $TARGET in x86_64-*) page='.' ;; *) page='[048c]' ;; esac
readelf -SW "$out" | grep -qE " \.text_cold +PROGBITS +[0-9a-f]+${page}000 " || { echo "link.sh：.text_cold 应当从一页的开头起，现在不是。" >&2; exit 1; }
rm "$out.1" "$out.1.map"
# lld 总会在动态段里写「位置随机的程序」这一位（DF_1_PIE）。Android 7 的装载器不认它，每次运行都在标准错误上说一句，所以抹掉；没有别的程序看它。
case $TARGET in *-android) python3 -I - "$out" <<'PY'
import struct, sys
f = open(sys.argv[1], "r+b"); b = f.read()
at, n = struct.unpack_from("<Q", b, 32)[0], struct.unpack_from("<H", b, 56)[0]
[(off, size)] = [struct.unpack_from("<Q24xQ", b, at + 56 * i + 8)[:2] for i in range(n) if struct.unpack_from("<I", b, at + 56 * i)[0] == 2]     # PT_DYNAMIC
[flags] = [i for i in range(off, off + size, 16) if struct.unpack_from("<Q", b, i)[0] == 0x6ffffffb]     # DT_FLAGS_1
f.seek(flags + 8); f.write(struct.pack("<Q", struct.unpack_from("<Q", b, flags + 8)[0] & ~0x08000000))
PY
esac
