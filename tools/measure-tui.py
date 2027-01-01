#!/usr/bin/env python3
"""量界面跑鹈鹕场景：110×40 的伪终端，真模型。报峰值内存（VmHWM）、体积、smaps 分类、CPU 时间、
空闲 10 秒里被叫醒的次数、回答期间每秒往终端写几帧；最终屏幕的文字存进 run<i>/screen.txt。

用法：timeout 1500 tools/measure.sh [次数=3] tui
      timeout 120 tools/measure.sh 1 tui-fake     假模型：空闲唤醒、长输出命令和流式回答期间的 CPU 和帧数（要 MI_AGENT_TEST_TMP）
环境：MI_AGENT_HOME（数据目录，配置在它的 config/ 里）、MI_AGENT_WORK（模型干活的目录）、MI_AGENT_KEY_FILE（里面有一行 key = "…" 的文件）、
      MI_AGENT_MEASURE_DIR（放结果的目录）、MI_AGENT_BUDGET（真模型请求的总预算，默认 40；用掉的记在
      $MI_AGENT_MEASURE_DIR/requests.count）、MI_AGENT_MAX_REQUESTS（一次最多几个请求，默认 12）、MI_AGENT_TURN_SECS（一个回合最多等多久，
      默认 300）；到了哪一个上限就用 Esc Esc 打断并照实印出来。屏幕上出现 429 就不再跑后面的。
密钥只进子进程的环境变量。"""
import glob, importlib.util, os, re, sys, time

sys.dont_write_bytecode = True

spec = importlib.util.spec_from_file_location("drive", os.path.join(os.path.dirname(__file__), "pty-drive.py"))
drive = importlib.util.module_from_spec(spec)
spec.loader.exec_module(drive)

exe = os.path.abspath(sys.argv[1])
PULSE = re.compile(r"\.{1,3} +\d+(s|m \d\ds)\s*$", re.M)


def cpu(pid):
    stat = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return (int(stat[11]) + int(stat[12])) * 1000 // os.sysconf("SC_CLK_TCK")


def switches(pid):
    return sum(int(l.split()[1]) for l in open(f"/proc/{pid}/status") if "ctxt_switches" in l)


def fake():
    import json
    os.environ["MI_AGENT_STATS"] = "1"
    drive.EXE = exe
    slow_cmd = "i=0; while [ $i -lt 30 ]; do seq 1 20000; sleep 0.1; i=$((i+1)); done"
    call = lambda k, cmd: drive.reply(drive.call(0, json.dumps({"description": "count", "command": cmd}), f"c{k}", "shell"), finish="tool_calls")
    words = [x for i in range(150) for x in (drive.said(f"第 {i} 句话，慢慢地流出来。\n\n"), 0.02)]
    import threading
    gate = threading.Event()
    t = drive.start("measure", [drive.reply(gate, drive.said("零")), call(1, "seq 1 200000"), drive.reply(drive.said("一")), call(2, slow_cmd), drive.reply(drive.said("二")), drive.reply(*words)])
    t.pump(1.0)
    s0 = switches(t.pid)
    t.pump(10.0)
    print(f"idle 10 s context switches (wakeups): {switches(t.pid) - s0}; VmHWM {t.status('VmHWM')} kB")
    t.type("等")
    t.wait(lambda s: PULSE.search(s))
    f0, c0, s0 = t.screen.frames, cpu(t.pid), switches(t.pid)
    t.pump(5.0)
    print(f"waiting for the model, nothing arriving, 5 s: frames {t.screen.frames - f0} ({(t.screen.frames - f0) / 5:.1f}/s), cpu {cpu(t.pid) - c0} ms, context switches {switches(t.pid) - s0}")
    gate.set()
    t.wait("▣ ")
    for name, text, until in [("seq 1 200000", "数数", lambda s: s.count("▣ ") == 2), (slow_cmd, "再数", lambda s: s.count("▣ ") == 3),
                              ("streaming reply (150 chunks, 20 ms apart)", "说话", lambda s: "第 0 句" in s and not PULSE.search(s))]:
        c0, f0, t0 = cpu(t.pid), t.screen.frames, time.time()
        t.type(text)
        t.wait(until, 30)
        secs = time.time() - t0
        print(f"{name}: {secs:.2f} s wall, cpu {cpu(t.pid) - c0} ms, frames {t.screen.frames - f0} ({(t.screen.frames - f0) / secs:.1f}/s)")
    print(f"VmHWM {t.status('VmHWM')} kB")
    print(t.close().decode("utf-8", "replace").strip().splitlines()[-1][-60:])


if sys.argv[2:] == ["fake"]:
    fake()
    sys.exit(0)
runs = int(sys.argv[2]) if len(sys.argv) > 2 else 3
home, work, out = os.environ["MI_AGENT_HOME"], os.environ["MI_AGENT_WORK"], os.environ["MI_AGENT_MEASURE_DIR"]
budget = int(os.environ.get("MI_AGENT_BUDGET", "40"))
per_run = int(os.environ.get("MI_AGENT_MAX_REQUESTS", "12"))
turn_secs = int(os.environ.get("MI_AGENT_TURN_SECS", "300"))
key = re.search(r'^key *= *"(.*)"', open(os.environ["MI_AGENT_KEY_FILE"]).read(), re.M).group(1)
prompt = f"绘制一张鹈鹕骑自行车的SVG，保存到 {work}/pelican.svg"
count_file = os.path.join(out, "requests.count")
os.makedirs(out, exist_ok=True)


def used():
    return int(open(count_file).read() or 0) if os.path.exists(count_file) else 0


def requests_in(log):
    return sum(1 for l in open(log) if l.startswith('{"k":"assistant"')) if os.path.exists(log) else 0


def smaps(pid):
    rss, cls = {}, ""
    for l in open(f"/proc/{pid}/smaps"):
        m = re.match(r"[0-9a-f]+-[0-9a-f]+ (\S+) \S+ \S+ \S+\s*(.*)", l)
        if m:
            perm, name = m.groups()
            cls = ("code" if "x" in perm else "data+bss" if "w" in perm else "rodata") if name == exe else {"[heap]": "heap", "[stack]": "stack", "": "anon (heap by mmap)"}.get(name, name)
        elif l.startswith("Rss:"):
            rss[cls] = rss.get(cls, 0) + int(l.split()[1])
    return rss


print(f"binary: {os.path.getsize(exe)} bytes  ({exe})")
for i in range(1, runs + 1):
    left = min(budget - used(), per_run)
    if left <= 0:
        print(f"--- run {i}: 请求预算用完了，没有跑")
        break
    d = os.path.join(out, f"run{i}")
    os.makedirs(d, exist_ok=True)
    for f in glob.glob(work + "/*"):
        os.remove(f)
    before = set(glob.glob(home + "/data/sessions/*"))
    t = drive.Tui(exe, home, work, {"MI_AGENT_KEY": key, "MI_AGENT_STATS": "1"})
    t.wait("❯")
    t.pump(1.0)
    s0 = switches(t.pid)
    t.pump(10.0)
    idle_wakes = switches(t.pid) - s0
    session = (set(glob.glob(home + "/data/sessions/*")) - before).pop()
    log = session + "/log.jsonl"
    t.send(b"\x1b[200~" + prompt.encode() + b"\x1b[201~")
    t.wait("pelican.svg")
    t.send("\r")
    t0, f0, peak, quiet, cut, shot = time.time(), t.screen.frames, 0, None, "", 30
    while True:
        alive = t.pump(0.05)
        peak = max(peak, t.status("VmHWM"))
        now = time.time()
        if now - t0 > shot:      # 中途的画面，隔一阵存一张
            open(f"{d}/screen-{shot}s.txt", "w").write(t.screen.text() + "\n")
            shot += 45
        if not alive:
            cut = "进程没了"
            break
        if PULSE.search(t.screen.text()):
            quiet = None
        elif now - t0 > 2:
            quiet = quiet or now
            if now - quiet > 1.0:
                break
        if not cut and (now - t0 > turn_secs or requests_in(log) >= left):
            cut = f"打断：{'到了时限' if now - t0 > turn_secs else '到了请求上限'}"
            t.send("\x1b")
            t.pump(0.3)
            t.send("\x1b")
    busy_secs, frames = time.time() - t0 - 1.0, t.screen.frames - f0
    n = requests_in(log)
    open(count_file, "w").write(str(used() + n))
    cpu_ms = cpu(t.pid)
    t.pump(2.5)
    rss = smaps(t.pid)
    open(d + "/screen.txt", "w").write(t.screen.text() + "\n")
    limited = "429" in t.screen.text()
    tail = t.close().decode("utf-8", "replace")
    stats = re.search(r"wakes (\d+) frames (\d+)", tail)
    svg = work + "/pelican.svg"
    print(f"--- run {i}: {cut or '回合走完'}；{n} 次请求，{busy_secs:.0f} s")
    print(f"VmHWM peak: {peak} kB")
    print(f"cpu (utime+stime): {cpu_ms} ms")
    print(f"idle 10 s context switches (wakeups): {idle_wakes}")
    print(f"frames while busy: {frames} ({frames / max(busy_secs, 1):.1f}/s); poll wakes, frames (whole run): {stats.groups() if stats else '?'}")
    print(f"pelican.svg: {os.path.getsize(svg) if os.path.exists(svg) else 'MISSING'}")
    print("smaps Rss kB: " + ", ".join(f"{k} {v}" for k, v in sorted(rss.items())) + f", total {sum(rss.values())}")
    if limited:
        print("屏幕上有 429：停")
        break
