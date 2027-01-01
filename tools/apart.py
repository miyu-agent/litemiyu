#!/usr/bin/env python3
"""第二遍链接用的脚本：apart.py <第一遍链接的程序（带着重定位和符号）> <它的 map> > <链接脚本>。tools/link.sh 叫它。

第一遍照 cold.ld 分出了少用的代码和起来时才走的代码。这里照重定位再分三样，不照名字猜，加了功能、加了库、换了工具链都不用改：
一、只有 TLS 用得到的代码和表单独一段。从程序的入口出发，一处一处走，不许经过 `net::tls::open`：走不到的就是只有它用的。平常也用得到的公共
   小函数自然留在平常那一段。只为算一个摘要走进去的（`net::crypto::digest`）不算平常用得到：给了令牌的终端才走。没有 `net::tls::open` 的（不带 TLS 编的）没有这一段。
二、只有少用的代码叫得到的公共小函数（标准库的、泛型给它单独生成的一份），跟着头一个叫它的放。办法和上一样相同：从入口走，不许经过少用的代码。
三、只有少用的（或者只有起来时才走的）代码用得到的字和表，挨着用它的函数放，跟着它载入，不在平常的只读数据里占地方。"""
import bisect, collections, os, re, subprocess, sys

exe, mapfile = sys.argv[1:]
# 输入的小节：开头、长度、名字、归到哪一个输出的小节。名字长的，地址换行写。cold.ld 里记位置的那种（`mouse_end = .`）算长度是零的。
# lld 的清单一行一个：地址、装载地址、长度、对齐，然后是输出的小节（顶格）、输入的小节（缩进八格，`文件:(名字)`）或者记位置的那种。
parts, out, name, lld = [], "", None, {}     # lld：输出的小节各从哪里起。GNU ld 的清单，它是空的
for line in open(mapfile):
    if m := re.match(r"(\.\w[\w.]*)", line):
        out, name = m[1], None
    elif m := re.match(r" (\.[^\s*]+)(?:\s+0x(\w+)\s+0x(\w+) \S+)?\s*$", line):
        name = m[1]
        if m[2]:
            parts.append((int(m[2], 16), int(m[3], 16), name, out))
    elif name and (m := re.match(r"\s+0x(\w+)\s+0x(\w+) \S+\s*$", line)):
        parts.append((int(m[1], 16), int(m[2], 16), name, out))
        name = None
    elif m := re.match(r"\s+0x(\w+)\s+(\w+ = \.)$", line):
        parts.append((int(m[1], 16), 0, m[2] + ";", out))
    elif m := re.match(r" *([0-9a-f]+) +[0-9a-f]+ +([0-9a-f]+) +\d+ (?:(\.\S+)| {8}(?:\S.*:\((\..*)\)|(\w+ = \.);?))$", line):
        addr, size = int(m[1], 16), int(m[2], 16)
        if m[3]:
            lld[m[3]], out = addr, m[3] if addr else ".debug"     # 不载入的，地址从 0 起
        else:
            parts.append((addr, size, m[4] or m[5] + ";", out))
# 调试用的不载入，地址从 0 起；全是零的线程变量不占地方，写着的地址和排在它后面的别的小节（起来时要叫的函数的表）是重的。
parts = sorted(p for p in parts if p[0] and (p[1] or "=" in p[2]) and not p[3].startswith((".debug", ".tbss")))
starts = [p[0] for p in parts]


def at(addr):
    i = bisect.bisect_right(starts, addr) - 1
    return i if i >= 0 and addr < parts[i][0] + parts[i][1] else None


own = lambda i: i is not None and parts[i][2].startswith(".rodata..L")      # 编译器给一段字、一张表单独起的小节
# rustc 叫链接器时本来就带着 LC_ALL=C；手动跑的时候也要，不然中文环境里 readelf 的标题是翻译过的。
run = lambda *a: subprocess.run(["readelf", "-W", *a, exe], capture_output=True, text=True, check=True, env={**os.environ, "LC_ALL": "C"}).stdout
uses = collections.defaultdict(set)
# 认得的重定位。漏掉一种，脚本照样写得出来，只是用得到的东西当成了没有人用，放错了段，占用悄悄变多，所以碰到别的就停下。
# NEAR 记着两处相差多远；FULL 是那个地址，或者它的一截（页、页里的位置、从地址表里取）；NONE 说的不是程序里的地址：线程变量，别的库里的函数的地址表（装载时填），和告诉
# 链接器哪里要对齐、哪里可以改短的。
# riscv64 的一个地址分两句算，低的一半（PCREL_LO12）写的是高的一半那一句在哪里，要去哪里只写在高的一半上。它的相对表一格记两条：ADD32 是指着的地方，
# SUB32 是表头。
NEAR = set("""R_X86_64_PC32 R_X86_64_PLT32 R_AARCH64_PREL32 R_LARCH_32_PCREL""".split())
FULL = set("""R_X86_64_64 R_X86_64_32S R_X86_64_GOTPCREL R_X86_64_GOTPCRELX R_X86_64_REX_GOTPCRELX
    R_AARCH64_ABS64 R_AARCH64_ADR_PREL_PG_HI21 R_AARCH64_ADD_ABS_LO12_NC R_AARCH64_LDST8_ABS_LO12_NC R_AARCH64_LDST16_ABS_LO12_NC
    R_AARCH64_LDST32_ABS_LO12_NC R_AARCH64_LDST64_ABS_LO12_NC R_AARCH64_LDST128_ABS_LO12_NC R_AARCH64_ADR_GOT_PAGE R_AARCH64_LD64_GOT_LO12_NC
    R_AARCH64_CALL26 R_AARCH64_JUMP26
    R_LARCH_64 R_LARCH_ADD64 R_LARCH_SUB64 R_LARCH_B16 R_LARCH_B21 R_LARCH_B26 R_LARCH_PCALA_HI20 R_LARCH_PCALA_LO12 R_LARCH_PCREL20_S2
    R_LARCH_GOT_PC_HI20 R_LARCH_GOT_PC_LO12
    R_RISCV_64 R_RISCV_ADD32 R_RISCV_BRANCH R_RISCV_JAL R_RISCV_RVC_BRANCH R_RISCV_RVC_JUMP R_RISCV_CALL_PLT R_RISCV_PCREL_HI20 R_RISCV_GOT_HI20""".split())
NONE = set("""R_X86_64_TPOFF32 R_X86_64_JUMP_SLOT R_AARCH64_JUMP_SLOT R_AARCH64_TLSLE_ADD_TPREL_HI12 R_AARCH64_TLSLE_ADD_TPREL_LO12_NC R_LARCH_TLS_LE_LO12_R R_LARCH_RELAX R_LARCH_ALIGN
    R_RISCV_TPREL_LO12_I R_RISCV_RELAX R_RISCV_PCREL_LO12_I R_RISCV_PCREL_LO12_S R_RISCV_SUB32""".split())
odd = collections.defaultdict(list)
for table in run("-r").split("Relocation section '")[1:]:
    if table.startswith(".rela.debug"):
        continue
    for line in table.split("\n"):
        kind = re.match(r"[0-9a-f]+\s+([0-9a-f]+)\s+(R_\S+|unrecognized: \S+)(\s+0$)?", line)
        # `readelf` 自己不认得的印成 `unrecognized: 9f`，也算没见过的（下面的 `m` 对不上），报错。
        # 没有写符号、只写着 0 的：弱引用的名字没有链进来，没有指着什么。
        if not kind or kind[2] in NONE or kind[3] and int(kind[1], 16) >> 32 == 0:
            continue
        # riscv64 起来时放进 gp 的一个数，不指着什么：没有 .sdata 的，它是 0x800，那里正好是别的函数的表。
        if " __global_pointer$ " in line:
            continue
        # 龙芯的局部标签，名字的末尾有一个控制字符。
        m = re.match(r"([0-9a-f]+)\s+[0-9a-f]+\s+(\S+)\s+([0-9a-f]+) (\S+?)[\0-\x20]* ([+-]) ([0-9a-f]+)$", line)
        if not m or m[2] not in NEAR | FULL:
            odd[kind[2]].append(line)
            continue
        a, to, near = at(int(m[1], 16)), int(m[3], 16), m[2] in NEAR
        # 函数的跳转表（`.rodata.` 后面是函数的名字）：每一格写的是离表头多远，加数里多着这一格排在哪里，照着算会落到排在后面的别的函数里。它只跳回
        # 这个函数自己，不用看。
        if near and a is not None and parts[a][2].startswith(".rodata") and not own(a):
            continue
        if m[4].startswith("."):
            # 只说了在哪一个输出的小节里，具体在哪要看加数；x86 的相对地址从指令末尾算起，加数里预先减了 4。
            # 小节从哪里起照清单：aarch64 的 Android 带着绕开 Cortex-A53 毛病的补丁，补丁的一小节在最后，符号表里记的 .text 是它那里。
            to = lld.get(m[4], to) + int(m[5] + m[6], 16)
            if near and a is not None and re.search(r"\.rel(\.\d+)?$", parts[a][2]):
                # 一串字的相对表：每一格写的是离表头多远，不从指令算，加数里多着这一格排在表里哪里。
                to -= int(m[1], 16) - parts[a][0]
            elif near and m[2].startswith("R_X86_64"):
                to += 4
        b = at(to)
        # 编译器排的表，每一格指着一段字的开头（和别的合在一个小节里的除外）。指到了中间，就是这种表没有认对：照着它分，平常用的字会放进
        # TLS 那一段，用到那几个字时才多载入一片，很难看出来。所以停下来。
        if own(a) and (b is None or own(b) and to != parts[b][0]):
            sys.exit(f"apart.py：表 {parts[a][2]} 里有一格没有指着一段字的开头。这种表没有认对，或者它本来就指着一段字的中间，请看上面算 to 的几行。")
        if a is not None and b is not None:
            uses[a].add(b)


if odd:
    sys.exit("apart.py：有几种重定位不认得，不能照着分段。请查清它们记的是什么，写进上面的 NEAR、FULL 或者 NONE：\n" + "\n".join(f"  {k}，{len(v)} 处，例如：{v[0]}" for k, v in odd.items()))


def reach(todo, seen, through=lambda i: True):
    """从 todo 出发，只经过 through 认的，走得到哪些。seen 里的不走。"""
    while todo:
        i = todo.pop()
        if i not in seen and through(i):
            seen.add(i)
            todo += uses[i]
    return seen


every = range(len(parts))
gate = {i for i in every if re.search(r"3net3tls2on4open$", parts[i][2])}
hash_ = {i for i in every if gate and re.search(r"3net6crypto6digest$", parts[i][2])}
entry = at(int(re.search(r"Entry point address:\s+0x(\w+)", run("-h"))[1], 16))
if entry is None:
    sys.exit("apart.py：在链接的清单里找不到程序的入口，清单没有读对。")
if not gate and sum("_6rustls" in p[2] for p in parts) > 20:
    sys.exit("apart.py：程序里有 rustls，却找不到 `net::tls::open`。它改了名字的话，这里跟着改；被内联了的话，标上 #[inline(never)]。")
# 标了 #[cold]、#[boot] 的，编译器放在这两种名字的小节里，cold.ld 应当全部收走。
marked = re.compile(r"\.text\.(unlikely\.\S*_(6yujian\d|3app\d|10app_config\d|7app_mcp3mcp5(login|oauth|renew))|boot\.)")
if left := [p[2] for p in parts if p[3] == ".text" and marked.match(p[2])]:
    sys.exit(f"apart.py：标了 #[cold]、#[boot] 的有 {len(left)} 个小节还在平常的一段里，tools/cold.ld 里收它们的式样没有写对，例如：\n  " + "\n  ".join(left[:5]))
# 起来、退出时要叫的都写在这几张表里，一格都看不出指着哪里的，就是表认错了：那样它叫的函数会当成只有 TLS 用的放走，每个进程起来时都载入 64 kB。
if lost := [parts[i][2] for i in every if parts[i][3] in (".preinit_array", ".init_array", ".fini_array") and not uses[i]]:
    sys.exit(f"apart.py：起来、退出时要叫哪些函数，{'、'.join(lost)} 里看不出来。请看上面读清单、算 to 的几行。")
seen = reach([entry, *(i for i in every if parts[i][3].startswith((".init", ".fini")))], gate | hash_)
tls = {i for i in every if gate and parts[i][1] and (i not in seen or i in gate)}
# 不经过少用的代码就走不到的。TLS 也用得到的除外：说一句话就会带进来一片。脚本照名字收，所以同名的有一份平常也用，就都不挪。
seldom = {i for i in every if parts[i][3] == ".text_cold"}
usual = reach([entry, *(i for i in every if parts[i][3].startswith((".init", ".fini")))], gate | seldom) | reach([k for i in gate for k in uses[i]], gate | seldom)
kept = {parts[i][2] for i in every if i in usual or i in tls}
helps = {i for i in every if parts[i][3] == ".text" and parts[i][1] and i not in usual and i not in tls and parts[i][2] not in kept and parts[i][2].startswith(".text.")}
# 好多处都叫的几个（共约 2 kB）也留着：不管用哪一样少用的功能，都会为它们多载入一两片。
callers = collections.Counter(k for i in every if parts[i][3].startswith(".text") for k in uses[i] & helps)
helps -= {k for k in helps if callers[k] >= 6}
for i in helps:
    parts[i] = (*parts[i][:3], ".text_cold")
# 分得开的字和表。留在原处的有两样：
# - 合并过的字、小常数（.rodata.str、.rodata.cst，约 3.5 kB）：编译器把全部的合在一个小节里，链接时分不开。
# - 虚表、指针表（.data.rel.ro）：里面是地址，启动时都要照程序的位置改写，改过的页就占着。TLS 的约 5 kB 单独放、用到再改写，连 http 少一页，
#   连 https 却多一页，还要自己改重定位表。
loose = {i for i in every if parts[i][2].startswith(".rodata.") and not parts[i][2].startswith((".rodata.cst", ".rodata.str"))}
code = {i for i in every if parts[i][3].startswith((".text", ".init", ".fini", ".plt"))} - loose
# 每一样数据用在哪几段代码里，经过别的表用的也算；每个函数用哪几样。脚本里只能写名字，所以照名字记：同名的有一份平常也用，就都不挪。
where, has = collections.defaultdict(set), {}
for i in code:
    has[i] = reach(list(uses[i]), set(), lambda k: k not in code)
    for k in has[i]:
        where[parts[k][2]].add(".tls_text" if i in tls else parts[i][3])


def lay(section):
    """这一段照第一遍的先后放，每个函数后面跟着只有这一段用的字和表，和它头一个叫到的 `helps`。"""
    names = {}      # 当有先后的集合用

    def add(i):
        if parts[i][2] not in names:
            names.update(dict.fromkeys([parts[i][2], *(parts[k][2] for k in sorted(has.get(i, ())) if k in loose and where[parts[k][2]] == {section})]))
            for k in sorted(set().union(uses[i], *(uses[d] for d in has.get(i, ()))) & helps):
                add(k)

    for i in every:
        if parts[i][3] == section and i not in tls and i not in helps:
            add(i)
    return names


def tls_only():
    # 表和代码放在同一段：关连接的时候一次放掉（core/src/base/split.rs）。
    # 先照名字排一遍：集合的先后每次不一样，去掉修饰以后同名的会跟着变，同样的代码就编不出同样的程序。
    names = sorted({parts[i][2] for i in tls if i in loose or parts[i][2].startswith(".text.")})
    # 照模块挨着放：一条连接握完手，接着只用得到加密、解密那几个模块，占的片就少。
    plain = subprocess.run(["c++filt"], input="\n".join(n.split(".", 2)[2] for n in names), capture_output=True, text=True, check=True).stdout.split("\n")
    path = lambda x: (x[0].startswith(".rodata"), re.sub(r"^\W*(dyn |mut )?", "", x[1]))
    names = [n for n, _ in sorted(zip(names, plain), key=path)]
    # 一起走到的挨着放，名单在 tls.txt；只有这一段用的表跟着头一个用它的函数。名单里没有的照上面的排在后面。
    wild = lambda name: re.sub(r"B[0-9A-Za-z]*_", "B*_", re.sub(r"Cs[0-9A-Za-z]+_", "Cs*_", re.sub(r"^\.text\.(unlikely\.)?", "", name)))
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "tls.txt"), encoding="utf-8") as f:
        rank = {l: k for k, l in enumerate(f.read().split("\n"))}
    tables = collections.defaultdict(list)
    for i in tls & has.keys():
        tables[parts[i][2]] += sorted({parts[k][2] for k in has[i] & tls & loose})
    listed = sorted((n for n in names if wild(n) in rank), key=lambda n: rank[wild(n)])
    return [*dict.fromkeys([*(x for n in listed for x in [n, *tables[n]]), *names])]


# 少用的一段从一页的开头起，见 cold.ld。别的 CPU 照 16 kB 的页：龙芯都是，aarch64 有一部分是。
PAGE = 16384 if lld else 4096
PIECE = 8192
# lld 把挨着的可执行的小节并成一段载入，地址跳开了也并：每段后面垫一个只读的字节。
pad = lambda section: [f"  .after_{section} : {{ BYTE(0) }}"] * bool(lld)


def line(name, names):
    """脚本里的一行。cold.ld 里记位置的有两样成对的，数字是多少字节：`room_N`、`room_end` 中间的不到 N 也占这么多；`one_piece_N`、`one_piece_end` 中间的
    要在一片里（`split.rs` 的 `PIECE`，从这一段的开头数），跨着两片就从下一片的开头放起。先后是照 x86-64 的 Linux 仔细排的，别的目标上函数、表的长短不同，
    不留空位，超过了也不停：至多多载入一片。`pieces_x`、`pieces_x_end` 只管别的目标：中间的从这里起要多跨一片的，从下一片的开头放起。"""
    if "=" not in name:
        return f"    *({name})"
    if m := re.match(r"one_piece_(\d+) ", name):
        return f"    . = . + (. % {PIECE} + {m[1]} > {PIECE} ? {PIECE} - . % {PIECE} : 0);\n    {name}"
    if lld and (m := re.match(r"(pieces_\w+)(?<!_end) ", name)):
        # 多长要照放进去的算：跟着函数挪进来的字和表，第一遍链接时不在这里。
        row = list(names)
        inside = {*row[row.index(name):row.index(f"{m[1]}_end = .;")]}
        size = sum(-(-p[1] // 16) * 16 for p in parts if p[2] in inside)
        return f"    . = . + (. % {PIECE} + {size} > {max(-(-size // PIECE), 1) * PIECE} ? {PIECE} - . % {PIECE} : 0);\n    {name}"
    if not lld and (m := re.match(r"(room|one_piece)_end ", name)):
        start, first, size = next((p[0], *re.match(rf"({m[1]}_(\d+)) = ", p[2]).groups()) for p in parts if re.match(rf"{m[1]}_\d", p[2]))
        if m[1] == "room":
            # 配置程序的文案少，后面也没有排过先后的：差一片以上的不留。
            took, size = next(p[0] for p in parts if p[2] == name) - start, int(size)
            while took > size:      # 放不下了，多留整片，后面的在一片里的位置不变
                size += PIECE
            return f"    . = {first} + {size};" if took > size - PIECE else f"    {name}"
        return f"    {name}\n    ASSERT(one_piece_end - {first} <= {size}, \"cold.ld：one_piece 那一组放不进写着的长短\");"
    return f"    {name}"


def put(after, **sections):
    # 两头的地址怎么跳，见 cold.ld：少用的、启动的两段从一页的开头起。每一段的前后都跳：两段之间只跳一次的话，GNU ld 会把它们并成一段载入（link.sh 链完会查）。
    skip, whole = (f"  . = ALIGN(CONSTANT(MAXPAGESIZE)) + {rest};" for rest in ("(. & (CONSTANT(MAXPAGESIZE) - 1))", f"ALIGN(. & (CONSTANT(MAXPAGESIZE) - 1), {PAGE})"))
    # lld 不理 INSERT 里给 `.` 赋值的几行，它自己会让每一段的地址跳开；从一页的开头起要写在段上。
    print("SECTIONS\n{")
    for section, names in sections.items():
        if all("=" in n for n in names):
            sys.exit(f"apart.py：.{section} 是空的，链接的清单没有读对。")
        print(skip if section == "tls_text" else whole, f"  .{section} : {f'ALIGN({PAGE}) ' * (bool(lld) and section != 'tls_text')}{{", *(line(n, names) for n in names), "  }", *pad(section), skip, sep="\n")
    print(f"}}\nINSERT AFTER {after};")


tls_text = {"tls_text": tls_only()} if gate else {}
if lld:     # 它的 .text 排在 .rodata 后面，32 位的 arm 又没有 .eh_frame：三段放在一处
    put(".rodata", text_cold=lay(".text_cold"), **tls_text, text_boot=lay(".text_boot"))
    # 启动时要改写的那些（GNU_RELRO）排到正好在一页的末尾结束，变量从新的一页起，GNU ld 本来就这样排。不排的话两样各多占一页。
    # 头一个是哪个：Android 的没有 .tdata，线程变量由 C 库的函数存取。
    first = min({".tdata", ".preinit_array", ".init_array", ".fini_array", ".data.rel.ro"} & lld.keys(), key=lld.get)
    rest = (lld[".relro_padding"] - lld[first]) % PAGE
    print(f"SECTIONS\n{{\n  .before_tdata : {{ BYTE(0) . = ALIGN(. + {rest}, {PAGE}) - {rest}; }}\n}}\nINSERT BEFORE {first};")
else:
    put(".rodata", text_cold=lay(".text_cold"), **tls_text)
    put(".eh_frame", text_boot=lay(".text_boot"))
# 崩溃时用的栈（term.rs 的 `catch`）放在变量的最后面：留在里面的话，C 库的变量排在它后面，和前面的隔开 16 kB，每个进程多占一页。
print("SECTIONS\n{\n  .spare (NOLOAD) : { *(.bss.spare) }\n}\nINSERT AFTER .bss;")
