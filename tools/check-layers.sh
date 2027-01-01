#!/bin/sh
# 层的检查：依赖只许向下（base → net → core → head → config、mcp）。下面三层在库里（core/，包 yujian），config 是配置程序，mcp 是起 MCP 服务的帮手，都在最上面。
# 库碰不到上面两层，上面两层只碰得到库公开的（core/src/front.rs），这两样由编译器管；这里管库里的三层之间，head 不碰 config，
# 和 head 不碰只公开给配置程序的那几样（conf、route 等，编译器分不出是谁用的）。
# 看的是 src、core/src 下每个文件里不在注释里的 `crate::<层>` 引用，经 `front` 写的也算；发现一处就印「文件:行: 说明」，最后以非零退出。
#
# 平台的检查（DESIGN.md「分层」）：`libc`、`std::os::…` 只许出现在 core/src/base/、src/head/tui/term.rs 和 crash.rs；
# 写死的 /proc、/dev、/etc 路径也一样。测试文件（*tests.rs、testkit.rs）照样查前一样；路径那一样不查它们，
# 因为那里的路径是喂给被测代码的数据（一段 Markdown、一个要 view 的文件名），不是程序自己去碰系统。
#
# 库（core/）要放进别人的程序：不结束进程，不往标准输出、标准错误写，不看环境变量，不写程序的名字（见 core/src/core/prompt.rs 的 words）。例外只有时区、代理、另外写的根证书（Termux 的在 `$PREFIX` 下面）、宿主说了要用的共用配置在哪里（`fsx::shared_dirs`）、测试；
# 不结束进程的例外是 Android 上刚分出来、还没有换成要跑的程序的子进程；往标准输出写的例外是 macOS 上取根证书的那个子进程，它就为交这一份才起来，别的进程走不到。
#
# 给图形界面用的方法：代码里的和 docs/接口.md 里写的一样多；`_meta` 里的那一格、字段也是代码里的名字。
#
# 少用的代码：超过 15 行的函数不许只标 `#[cold]`，要标 `#[lean]`（DESIGN.md「少用的代码」）。只数行数，不看编出来多大。
cd "$(dirname "$0")/.." || exit 2
# 顺带看一件事：改过依赖、它们的特性、写明的工具链的，第三方许可也要跟着重写。`check-layers.sh deps` 只印这个数，给 licenses.py。
# 自己的两个包的版本不算：发版时只改 Cargo.toml、core/Cargo.toml 里的那一行，依赖没有变。
deps=$({ awk '!(own && /^version = /); { own = /^name = "(app|yujian)"$/ }' Cargo.lock; cat rust-toolchain.toml
    awk '/^\[/ { off = /^\[(profile|\[(test|bin)\])/; own = /^\[(workspace\.)?package\]/ } !off && !(own && /^version = /)' Cargo.toml core/Cargo.toml; } | sha256sum | cut -d' ' -f1)
if [ "$1" = deps ]; then echo "$deps"; exit; fi
grep -q "$deps" THIRD-PARTY-LICENSES.txt || { echo '依赖变了，请运行 tools/licenses.py 重写 THIRD-PARTY-LICENSES.txt。'; exit 1; }
# 给测试用的一套（特性 testing）只有测试打开：写在别处，发出去的程序里就带着它。最小构建里打开了，编译也会报错（core/src/lib.rs）。
awk '/^\[/ { part = FILENAME " " $0 } { sub(/#.*/, "") } /testing/ && part != "Cargo.toml [dev-dependencies]" && !(part == "core/Cargo.toml [features]" && /^testing = \[\]/) {
    printf "%s:%d: the testing feature is for [dev-dependencies] only\n", FILENAME, FNR; bad = 1 } END { exit bad }' Cargo.toml core/Cargo.toml || exit 1
# 库是给任何程序用的：core/ 里哪里都不写我们这个程序的名字，注释、测试、文件名也一样，拆开写、大小写不同的也算。来历写在 DESIGN.md。
if { grep -rniaE --exclude-dir=target 'lite[^a-z]*miyu|mi[-_]agent' core; find core -name target -prune -o \( -iname '*litemiyu*' -o -iname '*mi-agent*' \) -print; } | grep .; then echo 'core/ must not name a program that uses it, see DESIGN.md' >&2; exit 1; fi
# docs/接口.md 写给看不到代码的人：扩展的请求和通知，代码里有的它都写，它写的代码里都有。`METHODS` 那一段没有写开头。能力那一张表由单元测试看（acp/clerk_tests.rs）。
names() { grep -oE '_(litemiyu|mi)/[a-z_]+(/[a-z_]+)*' | sort -u; }
have=$({ find src -name '*.rs' ! -name '*tests.rs' -exec cat {} + | sed 's|^ *//.*||'
    sed -n 's/^const METHODS: &str = "\(.*\)\\n";$/\1/p' src/head/acp/phone/session.rs | sed 's/\\n/\n/g' | sed 's|^|_litemiyu/|'; } | names)
said=$(names < docs/接口.md)
if [ "$have" != "$said" ]; then
    { printf '%s\n' "$have" "$said" | sort | uniq -u; } | sed 's|.*|&: docs/接口.md and the code disagree on this method|' >&2; exit 1
fi
# `_meta` 里我们的那一格叫什么：正文、例子里写的（`_meta.x`、`_meta` 里的 `x`、"_meta":{"x"），和代码读的、写的是同一个。它不跟着程序改名。
have=$(find src/head/acp src/head/acp.rs -name '*.rs' ! -name '*tests.rs' -exec grep -ohE '(_meta\\":\{\\"|child\("_meta"\)[^"]*child\(")[A-Za-z.-]+' {} + | sed 's/.*"//' | sort -u)
said=$(grep -oE '_meta(\.|":\{"|`[^`]*`)[A-Za-z-]+' docs/接口.md | sed 's/.*[."`]//' | sort -u)
if [ "$have" != "$said" ]; then echo "docs/接口.md 里 \`_meta\` 下面的名字是 $(echo $said)，代码里是 $(echo $have)" >&2; exit 1; fi
# 例子里的键、表格头一格里的名字，代码里都有这个词。拼出来的两个（phone.rs 的 `took`）除外，它们由单元测试看。
said=$({ grep -E '^(→|←) ' docs/接口.md | grep -oE '"[A-Za-z_]+":'; grep -oE '^\| `[^|]*' docs/接口.md | grep -oE '`[A-Za-z_]+`'; } | grep -oE '[A-Za-z_]+' | sort -u | grep -vxE 'ranAt|ranMs')
lost=$(find src core/src -name '*.rs' ! -name '*tests.rs' -exec cat {} + | sed 's|^ *//.*||; s|\\n| |g' | grep -oE '[A-Za-z_]+' | sort -u | { printf '%s\n' "$said" | grep -vxFf /dev/fd/3; } 3<&0)
if [ "$lost" ]; then echo "$lost" | sed 's|.*|&: docs/接口.md names it, the code does not|' >&2; exit 1; fi
find src core/src -name '*.rs' | sort | xargs awk '
    BEGIN { rank["base"] = 1; rank["net"] = 2; rank["core"] = 3; rank["head"] = 4; rank["config"] = 5; rank["mcp"] = 5
            split("Core common SessionId JobAt Doing Mate Ask Asked Fits Meta Uid Keeper script ASKED Conf Extra name words Live Listing NO_LAST NO_SUCH UNDONE CERTS_LATE acp log peers written", a, " "); for (i in a) open[a[i]] = 1 }
    FNR == 1 { path = FILENAME; sub(/^core\//, "", path); n = split(path, p, "/"); layer = (n > 2) ? p[2] : ""
               native = (layer == "base" || FILENAME ~ /^src\/head\/tui\/(term|crash)\.rs$/)
               test = (FILENAME ~ /tests\.rs$/ || FILENAME == "core/src/testkit.rs")
               lib = (FILENAME ~ /^core\//); only = 0 }
    # 写在同一个文件里的测试都在末尾。
    lib && only && /^(pub(\([a-z]*\))? )?mod [a-z]+ \{/ { lib = 0 }
    { only = (/^#\[cfg\((any\()?test/ || only && /^#\[/) }
    {
        line = $0
        sub(/^[ \t]*\/\/.*/, "", line); sub(/[ \t]\/\/ .*/, "", line)
        if (!native) {
            if (match(line, /(^|[^A-Za-z0-9_])libc(::|;)|(^|[^A-Za-z0-9_])os::(unix|fd|linux|raw)::/)) {
                printf "%s:%d: platform call outside base: %s\n", FILENAME, FNR, substr(line, RSTART, RLENGTH); bad = 1
            }
            # 命令外面套的那一句里的 $PPID 不是程序自己去碰，它也不能拆开写。
            if (!test && line !~ /\/proc\/\$PPID/ && match(line, /(^|[^A-Za-z0-9_.])\/(proc|dev|etc)\//)) {
                printf "%s:%d: fixed system path outside base: %s\n", FILENAME, FNR, substr(line, RSTART, RLENGTH); bad = 1
            }
        }
    }
    lib && !test && !(FILENAME == "core/src/base/sys.rs" && line ~ /^ +libc::_exit\(127\);$/) && \
        !(FILENAME == "core/src/base/roots.rs" && line ~ /^    sys::write_all\(sys::STDOUT, &all\);$/) {
        if (match(line, /(process::|libc::_?)(exit|abort)|(^|[^a-z_:.!])(e?print(ln)?|dbg)!|(io::)?std(out|err)\(\)|write_all\((sys::)?STD/) || \
            match(line, /env::(var|vars|set_var|remove_var)(_os)?\>|getenv/) && FILENAME != "core/src/net/proxy.rs" && line !~ /"(TZ|SSL_CERT_FILE|PREFIX|YUJIAN_TEST_TMP)"/ && !(FILENAME == "core/src/base/fsx.rs" && line ~ /"(XDG_CONFIG_HOME|HOME)"/)) {
            printf "%s:%d: a library must not do this: %s\n", FILENAME, FNR, substr(line, RSTART, RLENGTH); bad = 1
        }
    }
    # 少用的长函数只写了 `#[cold]`。写了 `#[inline(never)]` 的是有意的：它在 cold.ld 里挨着放。
    FNR == 1 { cold = keep = 0 }
    !test && line ~ /^ *#\[/ {
        if (line ~ /^ *#\[inline\(/) keep = 1
        if (line ~ /^ *#\[cold\]$/) cold = 1
        next
    }
    line != "" && !test {
        if (cold && !keep && line ~ /^ *(pub(\([a-z:() ]*\))? )?((const|unsafe|extern "C") )*fn / && line !~ /}$/) {
            match(line, /^ */); shut = substr(line, 1, RLENGTH) "}"; from = FNR
        } else if (from && line == shut) {
            if (FNR - from + 1 > 15) { printf "%s:%d: a cold function of %d lines: use #[lean], see DESIGN.md\n", FILENAME, from, FNR - from + 1; bad = 1 }
            from = 0
        }
        cold = keep = 0
    }
    # 编辑器用的一半只用界面的两份文字。
    FILENAME ~ /^src\/head\/(acp|wire)/ && !test && match(line, /tui::/) {
        names = substr(line, RSTART + 5); gsub(/[{}; ]/, "", names); m = split(names, q, ",")
        for (i = 1; i <= m; i++) { sub(/[^a-z_].*/, "", q[i]); if (q[i] != "tx" && q[i] != "words") { printf "%s:%d: acp uses tui::%s\n", FILENAME, FNR, q[i]; bad = 1 } }
    }
    layer == "" { next }                      # main.rs、lib.rs、agent.rs、front.rs、testkit.rs 不属于哪一层
    {
        rest = line; gsub(/(crate|yujian)::front::/, "crate::", rest)
        while (match(rest, /crate::(base|net|core|head|config|mcp)/)) {
            to = substr(rest, RSTART + 7, RLENGTH - 7)
            rest = substr(rest, RSTART + RLENGTH)
            if (rank[to] > rank[layer]) { printf "%s:%d: %s uses %s\n", FILENAME, FNR, layer, to; bad = 1 }
            if (layer == "head" && to == "core") {
                # crate::core:: 后面的名字（花括号里可以有几个；嵌套的花括号先去掉）
                names = rest; sub(/^::/, "", names); sub(/;.*/, "", names)
                while (sub(/::\{[^{}]*\}/, "", names)) {}
                gsub(/[{} \t]/, "", names)
                m = split(names, q, ",")
                for (i = 1; i <= m; i++) {
                    name = q[i]; sub(/[^A-Za-z0-9_].*/, "", name)
                    if (name != "" && !(name in open)) { printf "%s:%d: head uses core::%s (only for config)\n", FILENAME, FNR, name; bad = 1 }
                }
            }
        }
    }
    END { if (bad) exit 1; print "layers ok" }'
