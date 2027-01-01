#!/usr/bin/env python3
"""平常的代码有没有用到放在少用的几段里的字和表：reach.py <lld 链的 mi>，旁边要有 mi.map。tools/other-cpu.sh 叫它。

apart.py 照重定位分段。换了 CPU、换了工具链，有一种重定位它认不出来，平常要用的表就会当成少用的放走：程序照常，只是每个进程一直多载入几片，
没有别的检查看得出来。这里不看重定位，照反汇编把平常那一段里算出来的地址逐个数一遍。用得到的只许是 MEANT 里的，多一个就算失败。
一个寄存器后来换了用途的，会多认出几个地址，不会漏。"""
import bisect, collections, glob, re, subprocess, sys

# 平常也走的函数，少见的分支才读的字，源码里写着 `apart!("cold", …)`：函数，读的是什么。
MEANT = {
    r"3tui2tx\w*_1T2of$": "平常不显示的界面文案：tx.rs 清单里 `;` 后面的",
    r"4core6prompt6marked$": "转述图片的开头、结尾",
    r"4core6prompt5ended$": "到了步数上限",
    r"4core6prompt3due$": "人的资料没有了；改过摘要的提示",
    r"4Core13start_request$": "上一次回答断了，接着写",
    r"4core4body\w*4Plan3new$": "另一种接口的请求开头",
    r"4Core9reply_end$": "回答断了、到了长度上限、额度用完",
    r"4Core9run_calls$": "说明模型和环境变了的几个名字；到了步数上限",
    r"4Core10reply_over$": "一个字都没有写就到了长度上限",
    r"^\.text\.gai_strerror$": "C 库：域名查不到时的说法，cold.ld 里照名字收的",
}
exe = sys.argv[1]
parts, out = [], ""
for line in open(exe + ".map"):
    if m := re.match(r" *([0-9a-f]+) +[0-9a-f]+ +([0-9a-f]+) +\d+ (?:(\.\S+)| {8}\S.*:\((\..*)\))$", line):
        if m[3]:
            out = m[3] if int(m[1], 16) else ""     # 不载入的，地址从 0 起
        elif out and int(m[2], 16):
            parts.append((int(m[1], 16), int(m[2], 16), m[4], out))
parts.sort()
starts = [p[0] for p in parts]


def at(addr):
    i = bisect.bisect_right(starts, addr) - 1
    return parts[i] if i >= 0 and addr < sum(parts[i][:2]) else None


num = lambda s: int(s, 0)
[dump] = glob.glob(subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, check=True).stdout.strip() + "/lib/rustlib/*/bin/llvm-objdump") or ["llvm-objdump"]
code = subprocess.run([dump, "-d", "--no-show-raw-insn", "--section=.text", exe], capture_output=True, text=True, check=True).stdout
high, me, seen, bad = {}, None, 0, collections.Counter()
# 编译器从几个函数里抽出来共用的一小截（OUTLINED_FUNCTION_…），不管是谁的都放在平常的那一段。平常的代码一处都不叫它的，只有少用的代码走到。
called = {at(int(x, 16))[2] for x in re.findall(r"\t(?:bl|jal?|b(?:\.\w+)?|cbn?z|tbn?z)\b[^\n]*?[ \t]+0x([0-9a-f]+)", code) if at(int(x, 16))}
for m in re.finditer(r"^ *([0-9a-f]+):[ \t]+(\S+)[ \t]*(.*)$", code, re.M):
    pc, op, args, to = int(m[1], 16), m[2], m[3], None
    if me is not (now := at(pc)):
        high, me = {}, now
    # 一个地址分两句算：高的一半（4 kB 的整数倍）先放进寄存器，低的一半在后面的加法、读里。离得近的一句就够。
    if m := re.search(r"\(%rip\).*# (0x\w+)", args):     # x86-64 一句就够，反汇编算好了写在后面
        to = num(m[1])
    elif m := op == "adrp" and re.match(r"(x\d+), (0x\w+)", args):
        high[m[1]] = num(m[2])
    elif m := op == "pcalau12i" and re.match(r"\$(\w+), (-?\w+)", args):
        high[m[1]] = (pc & ~4095) + (num(m[2]) << 12)
    elif m := op == "adr" and re.search(r"0x\w+", args):
        to = num(m[0])
    elif m := op == "pcaddi" and re.match(r"\$\w+, (-?\w+)", args):
        to = pc + (num(m[1]) << 2)
    elif m := op == "auipc" and re.match(r"(\w+), (0x\w+)", args):     # riscv64：高的一半从这一句算起，20 位，带正负
        high[m[1]] = pc + ((num(m[2]) ^ 0x80000) - 0x80000 << 12)
    elif m := re.fullmatch(r"addi|f?l[bhwd]u?", op) and re.match(r"(\w+), (?:(\w+), (-?\w+)|(-?\w+)\((\w+)\))$", args):     # riscv64
        base = m[2] or m[5]
        to = high[base] + num(m[3] or m[4]) if base in high else None
        high.pop(m[1], None)     # 多半放回同一个寄存器，那里从此是别的数
    elif m := (op == "add" or op.startswith("ld")) and re.search(r"\b(x\d+)(?:, #(\w+))?\]?$", args) or re.match(r"addi\.d|f?ld\.|vld", op) and re.search(r", \$(\w+), (-?\w+)$", args):
        to = high[m[1]] + num(m[2] or "0") if m[1] in high else None
    there = to and at(to)
    seen += to is not None
    if there and there[3] in (".text_cold", ".tls_text", ".text_boot") and there[2].startswith(".rodata") and not any(re.search(f, me[2]) for f in MEANT) and not ("OUTLINED_FUNCTION_" in me[2] and me[2] not in called):
        bad[f"{me[2]} 用到 {there[3]} 里的 {there[2]}"] += 1
print(f"平常的代码里算了 {seen} 个地址，用到少用的几段而没有写明的 {len(bad)} 处", *bad, sep="\n  ")
sys.exit(bool(bad) or seen < 500)     # 数得太少是没有认出这种 CPU 的指令
