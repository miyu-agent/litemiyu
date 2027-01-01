#!/usr/bin/env python3
"""带着 TLS 编的，在连 http 的会话里多占多少：tls-cost.py <mi> <不带 TLS 编的 mi> [遍数，默认 3]。要 MI_AGENT_TEST_TMP。
同一场平常的会话两个程序同时跑，看说完以后的 RSS，取中位数。多过 20 kB 就退出 1：多半是有什么 TLS 的东西放进了平常那一段（tools/apart.py）。"""
import importlib.util, os, statistics, subprocess, sys

if sys.argv[1] == "once":      # once <程序> <名字>：说一场，印出占了多少
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location("drive", os.path.join(os.path.dirname(os.path.abspath(__file__)), "pty-drive.py"))
    drive = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(drive)
    drive.EXE = sys.argv[2]
    t = drive.ordinary(sys.argv[3])
    print(t.status("VmRSS"))
    t.close()
    sys.exit()
both, got = [os.path.abspath(p) for p in sys.argv[1:3]], ([], [])
for n in range(int((sys.argv[3:] or [3])[0])):
    runs = [subprocess.Popen([sys.executable, __file__, "once", exe, f"tls-cost-{n}-{k}"], stdout=subprocess.PIPE, text=True) for k, exe in enumerate(both)]
    for r, all in zip(runs, got):
        all.append(int(r.communicate(timeout=100)[0]))
a, b = map(statistics.median, got)
print(f"连 http 的平常会话：带 TLS 的 {a} kB，不带的 {b} kB，差 {a - b} kB")
sys.exit(a - b > 20)
