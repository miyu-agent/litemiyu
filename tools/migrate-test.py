#!/usr/bin/env python3
"""install.sh 的 migrate：把旧版的数据搬到 ~/.mi-agent、再退回去。全部用造的数据，在草稿目录里的家目录跑，不联网。

用法：migrate-test.py [--sh "<命令>"] [--path <放在最前面的目录>] [--every <N>] [测试名…]
  --sh     用哪一种 sh，默认 sh；例如 "bash --posix"、"busybox sh"
  --path   先从这个目录找命令：放别的 awk、sed 进去，换着跑
  --every  中途断开的那一条，每 N 个断点试一个，默认 5；1 是全部

对照是这里另外算的一份：旧日志里哪些行算撤回，照旧版的规则一条条算；转换以后，照新版只认 withdraw 的规则算，两边要一样。"""
import concurrent.futures, json, os, pathlib, random, re, shutil, signal, socket, stat, subprocess, sys, time, unicodedata

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "install.sh"
AT = pathlib.Path(os.environ.get("MI_AGENT_TEST_TMP") or ROOT / "target/test-tmp") / f"migrate-{os.getpid()}"
SH, FIRST, EVERY = ["sh"], "", 5
# 拷去改了名字当 litemiyu 的。新的 Ubuntu 上几个基本命令是同一个程序，照自己的名字办事，改了名字就不能用，GNU 的那一个另叫 gnusleep。
SLEEP = shutil.which("gnusleep") or shutil.which("sleep")
# 会改这台机器的命令，沙箱里一律是假的、当成没有装：purge 会用 sudo 和包管理器卸载程序，PATH 里留着真的就卸掉了人自己装的。
SYSTEM = "sudo su doas pacman makepkg brew npm apt apt-get dpkg dnf rpm zypper apk".split()
CONF = """# 我的配置😀
[ui]
language = "zh"

[tui]
timeline_expand_edit = true   # 展开
timeline_expand_thought = true # 照原样😀
timeline_thought_rows = 4

[features]
web = false
mcp-docs = true

[presets."我的 预设"]
features = { shell = true, view = false }

[providers.relay]
driver = "openai-chat"
base_url = { env = "RELAY" }
local = true
[providers.relay.models."m.1"]
window = 32_000
price = { input = 1.0, output = 2.0 }  # 价钱

[mcp.docs]
command = [
  "npx",
  "-y",
  "docs", # ] 不算
]
env = { TOKEN = { secret = "docs" }, MODE = "a, b" }
timeout_ms = 60_000

[mcp.lines]
command = [
  "sh", '-c', # \"\"\" 不算
  \"\"\"
echo "甲😀"
\techo ""乙\"\"\"\", \'\'\'
第一行 \\t
[ # 也是字 ]\'\'\',
]

[profile]
about = \"\"\"
第一行 "引号"
第二行\\t完
\"\"\"

[models]
chat = "relay/m.1"
"""
CONF_NEW = CONF.replace("timeline_expand_edit", "#old# timeline_expand_edit").replace("features = { shell = true, view = false }", "features.shell = true\nfeatures.view = false") \
    .replace("local = true", "#old# local = true").replace("32_000", "32000").replace("60_000", "60000").replace('env = { TOKEN = { secret = "docs" }, MODE = "a, b" }', 'env.TOKEN.secret = "docs"\nenv.MODE = "a, b"').replace("price = { input = 1.0, output = 2.0 }  # 价钱", "price.input = 1.0  # 价钱\nprice.output = 2.0") \
    .replace('"""\necho "甲😀"\n\techo ""乙""""', '"echo \\"甲😀\\"\\n\techo \\"\\"乙\\""').replace("\'\'\'\n第一行 \\t\n[ # 也是字 ]\'\'\'", '"第一行 \\\\t\\n[ # 也是字 ]"') \
    .replace('"""\n第一行 "引号"\n第二行\\t完\n"""', '"第一行 \\"引号\\"\\n第二行\\t完\\n"')
LOG = b'{"k":"user","text":"\xe4\xb8\x80\xe5\x8f\xa5"}\n{"k":"assistant","text":"b"}\n{"k":"revert","turn":1,"skip":[[0,2]]}\n{"k":"user","text":"c"}\n'
LOG_NEW = LOG.replace(b'{"k":"revert"', b'{"k":"withdraw"')


def skips(raw, old):
    out = []
    for line in raw.split(b"\n"):
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if r.get("k") == "withdraw" or old and r.get("k") == "revert":
            out += [tuple(x) for x in r["skip"]]
        elif old and r.get("k") == "unrevert":
            for x in r["skip"]:
                for j in range(len(out) - 1, -1, -1):
                    if out[j] == tuple(x):
                        del out[j]
                        break
    return {i for a, b in out for i in range(a, b)}


def random_log(rnd):
    lines, undone = [], []
    for _ in range(rnd.randint(3, 40)):
        text = rnd.choice(["一句话😀", '里面有 {"k":"revert","turn":1,"skip":[[0,1]]} 这样的字', "x" * rnd.choice([1, 9000]), '反斜杠 \\ % & 引号 "'])
        k = rnd.random()
        if k < .55 or not lines:
            lines.append({"k": rnd.choice(["user", "assistant", "tool"]), "text": text, "at": 1})
        elif k < .75:
            a = rnd.randrange(len(lines))
            b = rnd.randint(a + 1, len(lines))
            seg = [[a, b]] + ([[b, b + 1]] if rnd.random() < .3 else [])
            lines.append({"k": "revert", "turn": 1, "skip": seg, **({"cause": "/redo"} if rnd.random() < .3 else {})})
            undone.append(seg)
        elif k < .9 and undone:
            lines.append({"k": "unrevert", "turn": 1, "skip": undone.pop()})
        else:
            a = rnd.randrange(len(lines))
            lines.append({"k": "withdraw", "skip": [[a, a + 1]]})
    raw = [json.dumps(l, ensure_ascii=False, separators=(",", ":")).encode() for l in lines]
    if rnd.random() < .2:
        raw.append(b"\xff\xfe not json")
    if rnd.random() < .8:
        return b"\n".join(raw) + b"\n"
    return b"\n".join(raw + [b'{"k":"user","text":"\xe5\x86\x99\xe5\x88'])   # 写到一半


class Box:
    """一个空的家目录，和装在里面的程序。`new` 是装着的是不是新版。"""

    def __init__(self, name, new=True):
        self.dir = AT / name
        self.home = self.dir / "家 目录"
        (self.dir / "tmp").mkdir(parents=True)
        (self.dir / "bin").mkdir()
        self.home.mkdir()
        self.env = {"HOME": str(self.home), "PATH": f"{self.dir}/bin:{FIRST + ':' if FIRST else ''}{os.environ['PATH']}", "LANG": "zh_CN.UTF-8", "TMPDIR": str(self.dir / "tmp"), "TZ": "Asia/Tokyo"}
        self.program(new)
        self.tool("sync", "#!/bin/sh\n")   # 真的 sync 等整台机器的盘；先后另有一条测试
        for n in SYSTEM:
            self.tool(n, f"#!/bin/sh\nprintf '%s\\n' '{n} '\"$*\" >>'{self.dir}/system'\nexit 1\n")
            assert shutil.which(n, path=self.env["PATH"]) == str(self.dir / "bin" / n), f"{n} 不是假的"
        self.new, self.dirs = self.home / ".mi-agent", {"config": self.home / ".config/litemiyu", "data": self.home / ".local/share/litemiyu", "state": self.home / ".local/state/litemiyu"}

    def program(self, new):
        self.tool("litemiyu", f"#!/bin/sh\ncase $1 in config) echo '用法：litemiyu{'-' if new else ' '}config' ;; *) echo litemiyu 9 ;; esac\n")

    def tool(self, name, text):
        (self.dir / "bin" / name).write_text(text)
        (self.dir / "bin" / name).chmod(0o755)

    def run(self, *args, yes=True, rc=0, script=SCRIPT, **env):
        p = subprocess.run([*SH, str(script), *(args or ["migrate"]), *(["--yes"] if yes else [])], env={**self.env, **env}, cwd=self.home, stdin=subprocess.DEVNULL, capture_output=True, text=True, start_new_session=True, timeout=120)
        out = p.stdout + p.stderr
        assert p.returncode == rc, f"退出码 {p.returncode}，应是 {rc}：\n{out}"
        assert not list((self.dir / "tmp").iterdir()), "临时文件没有删"
        used = (self.dir / "system").read_text().split("\n") if (self.dir / "system").exists() else []
        assert not [l for l in used if l and not l.startswith(("pacman -Q", "rpm -q", "dpkg -S", "apk info", "brew list", "brew --cellar"))], f"不只是查，动了这台机器的包：{used}"
        # 每一行不超过 78 列；缩进四格的是路径、命令，不折行。
        for line in out.split("\n"):
            assert line.startswith("    ") or str(ROOT) in line or "| sh" in line or sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in line) <= 78 or str(self.dir) in line, f"超过 78 列：{line}"
        return out

    def fill(self, **dirs):
        """造一份旧数据。"""
        d = self.dirs = {**self.dirs, **dirs}
        s = d["data"] / "sessions/0190-a"
        put(d["config"] / "config.toml", CONF, 0o600)
        put(d["config"] / "secrets.toml", 'relay = "k"\n', 0o600)
        put(d["config"] / "prompt.md", "提示词😀\n")
        put(d["config"] / "skills/写 作/SKILL.md", "---\nname: x\n---\n")
        put(d["config"] / "tools/-工具 'a'", "#!/bin/sh\n", 0o755)
        put(d["config"] / "tools/sub/lib.sh", "x\n", 0o444)
        (d["config"] / "tools/link").symlink_to("sub/lib.sh")
        put(s / "log.jsonl", LOG, 0o600)
        put(s / "meta.json", '{"title":"会话"}\n')
        put(s / "attachments/图😀.png", b"\x89PNG\0\xff")
        put(s / "jobs/j1.out", "输出\n")
        put(s / "inbox/1.json", "{}\n")
        (d["data"] / "sessions/empty").mkdir()
        put(d["data"] / "blobs/ab", b"\0\1\2")
        put(d["data"] / "memory/全局.md", "记忆\n")
        put(d["data"] / "projects/p/memory/a.md", "项目\n")
        put(d["state"] / "history.jsonl", '"说过的😀"\n', 0o600)
        put(d["state"] / "models/learned.json", "{}\n")
        return self

    def backup(self):
        found = sorted(self.new.parent.glob(self.new.name + "-backup-*"))
        assert len(found) == 1, found
        return found[0]


def put(path, what, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(what if isinstance(what, bytes) else what.encode())
    path.chmod(mode)
    os.utime(path, (1.7e9 + len(what), 1.7e9 + len(what)))


def tree(d):
    """目录里每一样：权限、修改时间、内容。套接字、管道不算。"""
    out = {}
    for base, dirs, files in os.walk(d):
        for name in dirs + files:
            p = pathlib.Path(base) / name
            st, k = p.lstat(), str(p.relative_to(d))
            if stat.S_ISLNK(st.st_mode):
                out[k] = ("链接", os.readlink(p))
            elif stat.S_ISDIR(st.st_mode):
                out[k] = ("目录", oct(st.st_mode))
            elif stat.S_ISREG(st.st_mode):
                out[k] = (oct(st.st_mode), int(st.st_mtime), p.read_bytes())
    return out


def turned(old):
    """旧的一棵，搬完该是什么样。"""
    out = dict(old)
    for k, v in old.items():
        if k.endswith("log.jsonl"):
            out[k] = (*v[:2], v[2].replace(LOG, LOG_NEW))
        if k == "config.toml":
            out[k] = (v[0], None, v[2].replace(CONF.encode(), CONF_NEW.encode()))
    return out


def same(got, want, why=""):
    for k in sorted(set(got) | set(want)):
        a, b = got.get(k), want.get(k)
        if a and b and None in b:   # 改过的文件，时间不对
            a = tuple(None if y is None else x for x, y in zip(a, b))
        assert a == b, f"{why} {k}：\n现在 {a}\n应是 {b}"


def olds(box):
    return {k: tree(d) for k, d in box.dirs.items()}


def moved(box, was, out=""):
    """搬好了：新的都在、转换过，原来的整个在备份里。"""
    for k, t in was.items():
        same(tree(box.new / k), turned(t), "新位置 " + k)
        same(tree(box.backup() / k), t, "备份 " + k)
        assert not box.dirs[k].exists(), k
    assert sorted(p.name for p in (box.new / ".migrate").iterdir()) == ["from"], list((box.new / ".migrate").iterdir())
    assert not list(box.new.rglob("*.migrating*")), "有剩下的"


# ---- 测试 ----

def everything_moves_and_comes_back():
    box = Box("basic").fill()
    socket.socket(socket.AF_UNIX).bind(os.path.relpath(box.dirs["data"] / "s.sock"))
    os.mkfifo(box.dirs["state"] / "管道")
    put(box.home / ".cache/litemiyu/models/a", "x")
    was = olds(box)
    out = box.run()
    moved(box, was)
    for s in ["共 1 个会话", "1 个会话的撤回记录", "第 6 行  tui.timeline_expand_edit", "providers.relay.base_url", "✓ 迁移完成", "~/.cache/litemiyu"]:
        assert s in out, (s, out)
    assert '"k"' not in out and "npx" not in out, "印了配置的值"
    assert "没有需要迁移的数据" in box.run() and len(list(box.home.glob(".mi-agent-backup*"))) == 1
    # 另外转换出来的旧格式的会话（2026.11 的转换程序写的）：再运行一次，在原处转换。退回时仍然知道原来在哪。
    put(box.new / "data/sessions/0180-z/log.jsonl", LOG, 0o600)
    assert "1 个会话的撤回记录" in box.run() and (box.new / "data/sessions/0180-z/log.jsonl").read_bytes() == LOG_NEW
    shutil.rmtree(sorted(box.home.glob(".mi-agent-backup*"))[-1])
    # 新版里又说了一句，退回去也在。
    log = box.new / "data/sessions/0190-a/log.jsonl"
    log.write_bytes(log.read_bytes() + b'{"k":"user","text":"d"}\n')
    now = {k: tree(box.new / k) for k in was}
    shutil.rmtree(box.backup())
    out = box.run("migrate", "back", LANG="en_US.UTF-8")
    assert "--version 2026.12.3" in out and "Moved back" in out and not re.search("[\u4e00-\u9fff]", out.replace(str(box.home), "")), out
    for k, t in now.items():
        got = tree(box.dirs[k])
        if k == "config":
            want = CONF_NEW.replace("#old# ", "").encode()
            assert got.pop("config.toml")[2] == want
            t = {n: v for n, v in t.items() if n != "config.toml"}
        same(got, t, "退回 " + k)
    # 退回的旧数据再搬一次。
    shutil.rmtree(box.backup())
    box.run()
    assert log.read_bytes().endswith(b'"d"}\n') and (box.new / "config/config.toml").read_text() == CONF_NEW


def random_sessions_read_the_same():
    box, rnd, was = Box("random").fill(), random.Random(7), {}
    for i in range(80):
        was[f"s{i:03}"] = raw = random_log(rnd)
        put(box.dirs["data"] / f"sessions/s{i:03}/log.jsonl", raw)
    out = box.run()
    odd = set(re.findall(r"sessions/(s\d+)/log\.jsonl", out))
    turned_ = 0
    for name, raw in was.items():
        now = (box.new / f"data/sessions/{name}/log.jsonl").read_bytes()
        if name in odd:
            assert now == raw, name
            continue
        turned_ += now != raw
        assert now.count(b"\n") == raw.count(b"\n")
        for a, b in zip(raw.split(b"\n"), now.split(b"\n")):
            assert a == b or a.startswith(b'{"k":"revert"') and b == b'{"k":"withdraw"' + a[13:], (name, a, b)
        assert skips(raw, True) == skips(now, True) == skips(now, False), name
    assert turned_ > 20 and len(odd) < 20, (turned_, len(odd))


def every_way_of_setting_the_directories():
    """每一种环境变量：原来在哪、搬到哪。"""
    n = 0

    def box():
        nonlocal n
        n += 1
        return Box(f"env{n}")
    # 相对路径、空的 XDG 变量，旧版当成没有设。
    b = box().fill()
    was = olds(b)
    b.run(XDG_CONFIG_HOME="conf", XDG_DATA_HOME="")
    moved(b, was)
    # 都设了；末尾有斜杠。
    b = box()
    b.fill(config=b.home / "c/litemiyu", data=b.home / "d/litemiyu", state=b.home / "s/litemiyu")
    was = olds(b)
    b.run(XDG_CONFIG_HOME=f"{b.home}/c", XDG_DATA_HOME=f"{b.home}/d/", XDG_STATE_HOME=f"{b.home}/s", XDG_CACHE_HOME=f"{b.home}/x")
    moved(b, was)
    # 退回去，也回到那里，这时没有设也一样。
    b.run("migrate", "back")
    assert (b.home / "d/litemiyu/sessions/0190-a/log.jsonl").exists() and not (b.home / ".local").exists()
    # 只设了一个，默认的地方也有：两处合起来，这个环境里的为准。
    b = box().fill()
    other = b.home / "d/litemiyu"
    put(other / "sessions/0191-b/log.jsonl", LOG)
    put(other / "memory/全局.md", "记忆\n")
    b.run(XDG_DATA_HOME=f"{b.home}/d")
    assert {p.name for p in (b.new / "data/sessions").iterdir()} == {"0190-a", "0191-b", "empty"}
    assert (b.new / "data/sessions/0191-b/log.jsonl").read_bytes() == LOG_NEW
    assert {p.name for p in b.backup().iterdir()} == {"config", "data", "data-2", "state"}
    # 设了 LITEMIYU_HOME，数据本来就在那里：原地转换，别处的只说一声。
    b = box()
    b.new = b.home / "我的 数据"
    b.fill(**{k: b.new / k for k in b.dirs})
    put(b.home / ".config/litemiyu/config.toml", CONF)
    was = olds(b)
    out = b.run(LITEMIYU_HOME=str(b.new) + "/")
    assert "~/.config/litemiyu" in out and "不迁移" in out, out
    for k, t in was.items():
        same(tree(b.new / k), turned(t), k)
    assert (b.home / ".config/litemiyu/config.toml").read_text() == CONF
    assert (b.backup() / "changed/data/sessions/0190-a/log.jsonl").read_bytes() == LOG and (b.backup() / "changed/config/config.toml").read_text() == CONF
    # 新旧两个名字都设了，用新的。
    assert "没有需要迁移的数据" in b.run(MI_AGENT_HOME=str(b.new), LITEMIYU_HOME=str(b.home / "别处"))
    assert "没有需要迁移的数据" in b.run(LITEMIYU_HOME=str(b.new))
    b.run("migrate", "back", LITEMIYU_HOME=str(b.new))
    assert (b.new / "config/config.toml").read_text() == CONF_NEW.replace("#old# ", "") and (b.new / "data/sessions").exists()
    # 设了 LITEMIYU_HOME，那里还是空的：旧数据搬到那里。
    b = box().fill()
    b.new, was = b.home / "新", olds(b)
    b.run(LITEMIYU_HOME=str(b.new))
    moved(b, was)
    # 相对路径：新版不认，请人改。
    b = box().fill()
    was = olds(b)
    assert "export LITEMIYU_HOME=" in b.run(LITEMIYU_HOME="rel", rc=1)
    assert olds(b) == was
    # 写在启动文件里、这个终端里没有的，说出来；写着默认位置的不说。
    b = box().fill()
    put(b.home / ".zshrc", 'export XDG_CONFIG_HOME="$HOME/.config"\n# export LITEMIYU_HOME=/x\nexport LITEMIYU_HOME=/data/a\nalias lc="cat ~/.config/litemiyu/config.toml"\n')
    out = b.run()
    assert "~/.zshrc:3:export LITEMIYU_HOME=/data/a" in out and ":1:" not in out and ":2:" not in out and "~/.zshrc:4\n" in out, out
    # 几类放在同一个目录：分不开，不搬。
    b = box()
    b.fill(**{k: b.home / "x/litemiyu" for k in b.dirs})
    was = olds(b)
    e = {f"XDG_{k}_HOME": f"{b.home}/x" for k in ("CONFIG", "DATA", "STATE")}
    assert "同一个目录" in b.run(rc=1, **e)
    assert olds(b) == was and not b.new.exists()


def both_places_are_merged():
    box = Box("merge").fill()
    put(box.new / "config/config.toml", 'ui.language = "en"\n')
    put(box.new / "data/sessions/0199-n/log.jsonl", b'{"k":"user"}\n')
    put(box.new / "data/memory/全局.md", "记忆\n")
    put(box.new / "data/memory/新.md", "新\n")
    put(box.new / "data/recent", "0199-n 5\n0199-n\n")
    put(box.new / "state/history.jsonl", '"新的"\n')
    out = box.run()
    assert not (box.new / "data/recent").exists(), "新版照它列会话，搬进来的不在里面"
    assert "~/.config/litemiyu/config.toml" in out, out
    assert (box.new / "config/config.toml").read_text() == 'ui.language = "en"\n'
    assert (box.new / "config/prompt.md").exists() and (box.backup() / "config/config.toml").read_text() == CONF
    assert (box.new / "state/history.jsonl").read_text() == '"说过的😀"\n"新的"\n'
    assert {p.name for p in (box.new / "data/sessions").iterdir()} == {"0190-a", "0199-n", "empty"}
    assert (box.new / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG_NEW
    # 数据里同名、内容不同的：都不搬。
    box = Box("clash").fill()
    put(box.new / "data/memory/全局.md", "另一份\n")
    was, now = olds(box), tree(box.new)
    out = box.run(rc=1)
    assert "memory/全局.md" in out and "没有迁移" in out, out
    assert olds(box) == was and tree(box.new) == now


def links_still_lead_somewhere():
    box = Box("links").fill()
    d, dot = box.dirs, box.home / "dotfiles"
    dot.mkdir()
    # 配置文件是链接的：改本体，链接还是链接。
    (d["config"] / "config.toml").rename(dot / "config.toml")
    (d["config"] / "config.toml").symlink_to("../../dotfiles/config.toml")
    (d["config"] / "abs").symlink_to(d["data"] / "memory")
    (d["config"] / "gone").symlink_to("/没有/这里")
    (d["config"] / "up").symlink_to("../../.local/share/litemiyu/blobs/ab")
    box.run()
    c = box.new / "config"
    assert os.readlink(c / "config.toml") == str(dot / "config.toml") and (dot / "config.toml").read_text() == CONF_NEW
    assert (box.backup() / "changed/config/config.toml").read_text() == CONF
    assert os.readlink(c / "abs") == str(box.new / "data/memory") and os.readlink(c / "up") == str(box.new / "data/blobs/ab")
    assert os.readlink(c / "gone") == "/没有/这里" and os.readlink(c / "tools/link") == "sub/lib.sh"
    # 整个目录是链接的：新位置也放一个链接，文件不动。
    box = Box("whole").fill()
    far = box.home / "大盘/lm"
    far.parent.mkdir()
    box.dirs["data"].rename(far)
    box.dirs["data"].symlink_to("../../大盘/lm")
    was = tree(far)
    assert "符号链接" in box.run()
    assert os.readlink(box.new / "data") == str(far) and not os.path.lexists(box.dirs["data"])
    same(tree(far), turned(was))
    assert (box.backup() / "changed/data/sessions/0190-a/log.jsonl").read_bytes() == LOG
    box.run("migrate", "back")
    assert os.readlink(box.dirs["data"]) == str(far) and not os.path.lexists(box.new / "data")


def fakes():
    """能不能在 PATH 里放一个假的命令：有的 busybox 编成先用自带的。"""
    return subprocess.run([*SH, "-c", "command -v mv"], capture_output=True, text=True).stdout.startswith("/")


def nothing_moves_when_something_cannot():
    def refused(box, *words, **env):
        was = olds(box)
        out = box.run(rc=1, **env)
        for w in words + ("没有迁移",):
            assert w in out, (w, out)
        assert olds(box) == was and not box.new.exists() and not list(box.home.glob(".mi-agent*")), list(box.home.iterdir())
    # 正在运行：说是哪一个，不结束它。
    box = Box("running").fill()
    exe = box.dir / "x/litemiyu"
    exe.parent.mkdir()
    shutil.copy(SLEEP, exe)
    p = subprocess.Popen([exe, "60"], env=box.env)
    try:
        refused(box, str(p.pid), str(exe), "正在运行", "按 Ctrl+C 取消登录")
        assert p.poll() is None
    finally:
        p.kill()
        p.wait()
    # 别人家目录的不算。
    if sys.platform == "darwin":
        print("  macOS 上看不到别的进程的环境变量，别的家目录的也算正在运行，这一种没有跑")
    else:
        p = subprocess.Popen([exe, "60"], env={**box.env, "HOME": "/x"})
        try:
            box.run()
        finally:
            p.kill()
            p.wait()
    refused(Box("old", new=False).fill(), "是旧版")
    if not fakes():
        return print("  这一种 sh 先用自带的命令、不照 PATH 找，要换掉命令的几条没有跑")
    box = Box("space").fill()
    box.tool("df", "#!/bin/sh\necho Filesystem 1024-blocks Used Available Capacity Mounted\necho x 100 99 1 99% /\n")
    refused(box, "磁盘空间不足")
    if os.getuid():
        box = Box("secret").fill()
        f = box.dirs["data"] / "blobs/ab"
        f.chmod(0)
        out = box.run(rc=1)
        assert "blobs/ab" in out and not box.new.exists()
        f.chmod(0o600)
        box.home.joinpath(".config").chmod(0o500)
        refused(box, "~/.config")
        box.home.joinpath(".config").chmod(0o700)
    # 拷坏了的，核对得出来。
    for spoil in ("printf x >>", "chmod 640 "):
        box = Box("rot" + spoil[0]).fill()
        box.tool("cp", f"#!/bin/sh\nPATH={os.environ['PATH']}\ncp \"$@\" || exit\nfor a; do :; done\n[ ! -d \"$a/blobs\" ] || {spoil}\"$a/blobs/ab\"\n")
        was = olds(box)
        p = subprocess.run([*SH, SCRIPT, "migrate", "--yes"], env=box.env, capture_output=True, text=True, stdin=subprocess.DEVNULL, start_new_session=True)
        assert p.returncode == 1 and "不一致" in p.stderr and olds(box) == was and not box.new.exists(), p.stderr
    # 没有终端、没有加 --yes 的不做。
    box = Box("ask").fill()
    was = olds(box)
    assert "--yes" in box.run(yes=False, rc=1) and olds(box) == was and not box.new.exists()


def stopped_anywhere_it_goes_on():
    """每一个会改动磁盘的命令以前断一次、以后断一次，再运行一遍，都要和没有断过一样。"""
    if not fakes():
        return
    names, real = ["mv", "cp", "ln", "rm", "mkdir", "touch", "sync", "rmdir"], os.environ["PATH"]

    def one(k, after, back):
        box = Box(f"stop-{k}-{after}-{back}").fill()
        put(box.new / "state/history.jsonl", '"新的"\n')
        put(box.new / "data/memory/新.md", "新\n")
        dot = box.home / "dotfiles.toml"
        (box.dirs["config"] / "config.toml").rename(dot)
        (box.dirs["config"] / "config.toml").symlink_to("../../dotfiles.toml")
        args = ["migrate"]
        if back:
            box.run()
            shutil.rmtree(box.backup())
            args.append("back")
        for n in names:
            stop = f'if [ "$n" = {k} ]; then : >{box.dir}/stop; exec sleep 60; fi\n'
            box.tool(n, f"#!/bin/sh\nPATH='{real}'\nn=$(($(cat '{box.dir}/n' 2>/dev/null || echo 0) + 1)); echo $n >'{box.dir}/n'\n{'' if after else stop}{n} \"$@\"; r=$?\n{stop if after else ''}exit $r\n".replace(f">{box.dir}/stop", f">'{box.dir}/stop'"))
        was = olds(box) if not back else None
        p = subprocess.Popen([*SH, SCRIPT, *args, "--yes"], env=box.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True, cwd=box.home)
        while p.poll() is None and not (box.dir / "stop").exists():
            time.sleep(.004)
        done = p.poll() is not None
        if not done:
            os.killpg(p.pid, signal.SIGKILL)
        p.wait()
        assert not done or p.returncode == 0, (k, after, back, p.returncode)
        for n in names:
            (box.dir / "bin" / n).unlink()
        shutil.rmtree(box.dir / "tmp")
        (box.dir / "tmp").mkdir()
        # 新版看见配置在，就当成搬完了：配置在，会话就得都在。
        assert back or not os.path.lexists(box.new / "config/config.toml") or (box.new / "data/sessions/0190-a/log.jsonl").exists(), (k, after)
        if was and not (box.new / ".migrate/plan").exists() and not done and box.dirs["data"].exists():
            assert olds(box) == was, (k, after, "还没有开始换，原来的就变了")
        box.run(*args)
        at = {n: box.new / n for n in box.dirs} if not back else box.dirs
        end = {n: {q: v[:1] + v[2:] if len(v) == 3 else v for q, v in tree(d).items()} for n, d in at.items()}
        left = [str(x) for x in box.dir.rglob("*") if ".migrating" in x.name or x.name.endswith((".partial", "lock"))]
        assert not left, (k, after, back, left)
        end["config"]["config.toml"] = dot.read_bytes()
        if not back:
            for n, t in was.items():
                same(tree(box.backup() / n), t, f"备份 {k} {after} {n}")
        shutil.rmtree(box.dir)
        return done, end

    total = 0
    with concurrent.futures.ThreadPoolExecutor(int(os.environ.get("JOBS") or 8)) as pool:
        for back in (False, True):
            want = one(10 ** 9, False, back)[1]
            for after in (False, True):
                k, done = 1 + (3 if after else 0) % EVERY, False
                while not done:
                    tries = [pool.submit(one, k + i * EVERY, after, back) for i in range(8)]
                    k += 8 * EVERY
                    for t in tries:
                        d, end = t.result()
                        done |= d
                        total += not d
                        # 链接写着草稿目录的名字，各不相同。
                        assert json.dumps(end, default=repr, sort_keys=True).replace("stop-", "") and {n: sorted(v) for n, v in end.items()} == {n: sorted(v) for n, v in want.items()}, "断过的和没有断过的不一样"
                        for n in end:
                            for q, v in end[n].items():
                                w = want[n][q]
                                assert v == w or v[0] == w[0] == "链接", (back, after, n, q, v, w)
    assert total > 150 / EVERY, total
    print(f"  断了 {total} 处")


def two_at_once():
    box = Box("two").fill()
    was = olds(box)
    ps = [subprocess.Popen([*SH, SCRIPT, "migrate", "--yes"], env=box.env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True) for _ in range(3)]
    outs = [p.communicate()[0] for p in ps]
    assert sum("迁移完成" in o for o in outs) == 1, outs
    moved(box, was)


def another_partition():
    """不能直接改名过去的：拷过去，核对，再删原来的。"""
    box = Box("far").fill()
    box.tool("ln", f"#!/bin/sh\n[ \"$1\" = -s ] || exit 1\nPATH='{os.environ['PATH']}'\nexec ln \"$@\"\n")
    (box.dirs["config"] / "tools/sub").chmod(0o555)
    was = olds(box)
    box.run()
    moved(box, was)
    (box.new / "config/tools/sub").chmod(0o755)
    (box.backup() / "config/tools/sub").chmod(0o755)


def odd_touch_without_r():
    """有的 busybox 的 touch 没有 -r：照样换，只是转换过的用新的时间。"""
    box = Box("touch").fill()
    box.tool("touch", f"#!/bin/sh\ncase $1 in -r) echo \"touch: invalid option -- 'r'\" >&2; exit 1 ;; esac\nPATH='{os.environ['PATH']}'\nexec touch \"$@\"\n")
    was = olds(box)
    box.run()
    for k, t in was.items():
        want = {f: (v[0], None, v[2]) if f.endswith("log.jsonl") else v for f, v in turned(t).items()}
        same(tree(box.new / k), want, "新位置 " + k)
        same(tree(box.backup() / k), t, "备份 " + k)


def purge_takes_both():
    box = Box("purge").fill()
    box.run()
    put(box.home / ".cache/litemiyu/a", "x")
    put(box.home / ".local/share/别的", "x")
    out = box.run("purge")
    assert "-backup-" in out and box.backup().exists() and not box.new.exists() and not (box.home / ".cache/litemiyu").exists()
    # 自己指的目录里可能有别的东西。
    box.new = box.home / "混 着"
    put(box.new / "config/config.toml", "")
    put(box.new / "别的", "x")
    box.run("purge", LITEMIYU_HOME=str(box.new))
    assert [p.name for p in box.new.iterdir()] == ["别的"]


def stop_at(box, name, case, *args, **env):
    """运行到 `name` 这个命令、参数对得上 `case` 的那一次以前，强行结束。"""
    at = box.dir / "stop"
    box.tool(name, f"#!/bin/sh\ncase $* in {case}) : >'{at}'; exec sleep 60 ;; esac\nPATH='{os.environ['PATH']}'\nexec {name} \"$@\"\n")
    p = subprocess.Popen([*SH, SCRIPT, *(args or ["migrate"]), "--yes"], env={**box.env, **env}, cwd=box.home, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    end = time.time() + 60
    while p.poll() is None and not at.exists() and time.time() < end:
        time.sleep(.01)
    assert at.exists(), f"没有走到 {name} {case}"
    os.killpg(p.pid, signal.SIGKILL)
    p.wait()
    (box.dir / "bin" / name).unlink()
    shutil.rmtree(box.dir / "tmp")
    (box.dir / "tmp").mkdir()


def calls_of(box, *names):
    """记下这几个命令被叫的先后。"""
    for n in names:
        box.tool(n, f"#!/bin/sh\nprintf '%s\\n' '{n} '\"$*\" >>'{box.dir}/calls'\nPATH='{os.environ['PATH']}'\n[ {n} = sync ] || exec {n} \"$@\"\n")
    return lambda: (box.dir / "calls").read_text().split("\n")


def in_home(box):
    """数据本来就在 LITEMIYU_HOME 里的。"""
    box.new = box.home / "h"
    return box.fill(**{k: box.new / k for k in box.dirs})


def odd_files_move_too():
    names = ["-rf", " 空 格 ", "尾 ", "\\n\\c", "*", "$(touch 坏)", "`x`", "';x'", "a\tb", "&|/x"]
    box = Box("names").fill()
    for n in names:
        put(box.dirs["config"] / "skills" / n / "SKILL.md", n)
        put(box.dirs["data"] / "sessions" / n / "log.jsonl", LOG)
        (box.dirs["config"] / "tools" / ("l" + n.replace("/", ""))).symlink_to(box.dirs["data"] / "sessions" / n)
    if sys.platform == "darwin": print("  macOS 的 APFS 不收不是 UTF-8 的文件名，这一种没有跑")
    else: put(pathlib.Path(os.fsdecode(os.fsencode(str(box.dirs["data"])) + b"/memory/\xff\xfe")), "x")
    (box.dirs["config"] / "self").symlink_to("self")
    was = olds(box)
    box.run()
    for n in names:
        assert (box.new / "data/sessions" / n / "log.jsonl").read_bytes() == LOG_NEW, n
        assert os.readlink(box.new / "config/tools" / ("l" + n.replace("/", ""))) == str(box.new / "data/sessions" / n), n
    for k in was:
        same(tree(box.backup() / k), was[k])
        assert set(tree(box.new / k)) == set(was[k])
    assert not list(box.home.rglob("坏"))
    # 名字的头尾有空格的，合并时也对得上是哪一个。
    box = Box("trail").fill()
    put(box.dirs["config"] / "skills/尾 ", "旧")
    put(box.dirs["config"] / "skills/尾", "只在旧的")
    put(box.new / "config/skills/尾 ", "新")
    box.run()
    assert (box.new / "config/skills/尾 ").read_text() == "新" and (box.new / "config/skills/尾").read_text() == "只在旧的"
    # 配置文件是一个指回自己的链接：照样搬，不停在那里。
    box = Box("loop").fill()
    (box.dirs["config"] / "config.toml").unlink()
    (box.dirs["config"] / "config.toml").symlink_to("config.toml")
    box.run()
    assert (box.new / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG_NEW
    # 清单里一行一处、用制表符分开：目录名称里有这两样的，停下，不能漏掉一处。
    for i, bad in enumerate(("a\tb", "a\nb")):
        box = Box(f"sep{i}")
        box.fill(data=box.home / bad / "litemiyu")
        was = olds(box)
        assert "制表符或者换行符" in box.run(rc=1, XDG_DATA_HOME=str(box.home / bad)) and olds(box) == was and not box.new.exists()


def the_switch_of_the_web_tool_stays():
    """联网关着的，迁移以后还关着；以前的名字换成新的，两个都写了的照新的。"""
    off = "[features]\nweb = false\n"
    for i, (was, now) in enumerate([
        ("[features]\n\"skill-web\" = false # 关\nmcp = true\n", "[features]\n\"web\" = false # 关\n#old# mcp = true\n"),
        ("features.skill-web = false\n", "features.web = false\n"),
        ("features = { skill-web = false, mcp = true }\n", "features.web = false\n#old# features.mcp = true\n"),
        ("features = { web = false } # 关😀\n", "features.web = false # 关😀\n"),
        ("features = { skill-web = false }\n", "features.web = false\n"),
        (off + "skill-web = true\n", off + "#old# skill-web = true\n"),
        ("[features]\nskill-web = true\nweb = false\n", "[features]\n#old# skill-web = true\nweb = false\n"),
        ("[presets.a.features]\nweb = false\nskill-web = true\n[features]\nskill-web = false\n", "[presets.a.features]\nweb = false\nskill-web = true\n[features]\nweb = false\n"),
    ]):
        box = Box(f"web{i}").fill()
        put(box.dirs["config"] / "config.toml", was)
        box.run()
        got = (box.new / "config/config.toml").read_text()
        assert got == now, (was, got)


def lines_that_end_the_windows_way_keep_their_ends():
    """每行以 `\\r\\n` 结尾的配置：改写过的几行也还是这样结尾，不多出一个 `\\r`，标准的 TOML 读得懂。"""
    several = 'a = [ # 一\n  "x", """\n第一行\n第二行😀""", # 二\n] # 三\nb = { c = [1,\n 2], d = 3 } # 四\n'
    for i, (was, now) in enumerate([
        (CONF, CONF_NEW),
        (several, 'a = [ # 一 # 三\n  "x", "第一行\\n第二行😀", # 二\n]\nb.c = [1,  2] # 四\nb.d = 3\n'),
    ]):
        was, now = (t.replace("\n", "\r\n").encode() for t in (was, now))
        box = Box(f"crlf{i}").fill()
        (box.dirs["config"] / "config.toml").write_bytes(was)
        box.run()
        got = (box.new / "config/config.toml").read_bytes()
        assert got == now, got.decode()


def the_switches_of_the_skills_stay():
    """在旧版里关掉的技能、MCP 服务，迁移以后还关着；同一组里别的几项照旧标成不再使用。"""
    for i, (was, now) in enumerate([
        ("[features]\nskill-skill-creator = false # 关\n\"skill-pdf\" = true\nmcp = true\n", "[features]\nskill-skill-creator = false # 关\n\"skill-pdf\" = true\n#old# mcp = true\n"),
        ("features.skill-pdf = false\n", "features.skill-pdf = false\n"),
        ("features = { mcp-docs = false, mcp = true }\n[mcp]\ndocs = { url = \"https://e.com\", headers = { X-A = \"1\" } }\n", "features.mcp-docs = false\n#old# features.mcp = true\n[mcp]\ndocs.url = \"https://e.com\"\ndocs.headers.X-A = \"1\"\n"),
        ("features = { skill-web = false, skill-pdf = false, mcp = true }\n", "features.web = false\nfeatures.skill-pdf = false\n#old# features.mcp = true\n"),
        ("features = { skill-pdf = false }\n", "features.skill-pdf = false\n"),
        ("[presets.\"我的😀\"]\nfeatures = { \"skill-pdf\" = false }\nunlisted = \"on\"\n", "[presets.\"我的😀\"]\nfeatures.\"skill-pdf\" = false\nunlisted = \"on\"\n"),
        # 只有一项、写着字或者列表的，新版认得，一个字都不动。
        ("[providers.a]\nkey = { secret = \"a\" } # 密钥\nheaders = { 'x' = [\"1\", \"二😀\"] }\n", "[providers.a]\nkey = { secret = \"a\" } # 密钥\nheaders = { 'x' = [\"1\", \"二😀\"] }\n"),
        ("[providers.a]\nkey = { a = { b = \"x\" } }\nmodels = { m = { window = 32_000 } }\n", "[providers.a]\nkey.a.b = \"x\"\nmodels.m.window = 32000\n"),
        ("[features]\nskill- = false\nskills = false\n", "[features]\n#old# skill- = false\n#old# skills = false\n"),
    ]):
        box = Box(f"skill{i}").fill()
        put(box.dirs["config"] / "config.toml", was)
        box.run()
        got = (box.new / "config/config.toml").read_text()
        assert got == now, (was, got)


def the_tools_of_the_home_project_stay():
    """家目录自己就是一个项目：它的工具目录是 `~/.mi-agent/tools`，和 `config`、`data` 并排，迁移、退回都不动它；全部项目的那些照旧搬进 `config/tools`。"""
    box = Box("home-tools").fill()
    put(box.dirs["config"] / "tools/x", "到处用的", 0o755)
    put(box.new / "tools/x", "家里的😀", 0o755)
    for _ in range(2):
        box.run()
        assert [(box.new / d / "x").read_text() for d in ("tools", "config/tools")] == ["家里的😀", "到处用的"] and os.access(box.new / "config/tools/x", os.X_OK)
    box.run("migrate", "back")
    assert (box.new / "tools/x").read_text() == "家里的😀"


def garbles():
    """dash 0.5.13 的 $(…) 会往汉字里多塞字节。"""
    return subprocess.run([*SH, "-c", "x=$(printf '%0126d格' 0); printf %s \"$x\""], capture_output=True).stdout[-4:] != "0格".encode()


def a_shell_that_garbles_names_is_refused():
    """名称全是英文的照常迁移；有别的，不论在路径、文件名还是链接的指向里，都停下，给出用 bash 运行的命令。"""
    if not garbles():
        return
    for i, n in enumerate(("", "家", "名称", "指向")):
        box = Box(f"garble{i}")
        box.home = box.dir / ("家" if n == "家" else "home")
        box.home.mkdir()
        box.env["HOME"], box.new = str(box.home), box.home / ".mi-agent"
        box.dirs = {"config": box.home / ".config/litemiyu", "data": box.home / ".local/share/litemiyu", "state": box.home / ".local/state/litemiyu"}
        put(box.dirs["config"] / "config.toml", "")
        put(box.dirs["data"] / "sessions/0190-a/log.jsonl", LOG)
        if n == "名称":
            put(box.dirs["config"] / "skills/目录/SKILL.md", "x")
        if n == "指向":
            (box.dirs["config"] / "skills").symlink_to("../目录")
        out = box.run(rc=1 if n else 0)
        assert (not n or "bash " + str(SCRIPT) in out) and box.new.exists() == (not n), out


def names_that_differ_only_in_case():
    """不分大小写的文件系统（macOS 默认就是）：新位置的 notes.md 不能被旧的 Notes.md 盖掉。"""
    here = "mount -t tmpfs -o casefold tmpfs \"$1\" && mkdir \"$1/h\" && chattr +F \"$1/h\" && cp -R \"$2/.\" \"$1/h\" && [ -e \"$1/h/.MI-AGENT\" ] || exit 77\n" \
           "cd \"$1/h\"; shift 2; HOME=$PWD \"$@\"; echo \"[$?]\"; cat .mi-agent/data/memory/notes.md .local/share/litemiyu/memory/Notes.md; ls -d .local/share/litemiyu .mi-agent/.migrate 2>/dev/null"
    box = Box("case").fill()
    put(box.dirs["data"] / "memory/Notes.md", "旧的\n")
    put(box.new / "data/memory/notes.md", "新的\n")
    if (box.home / ".MI-AGENT").exists():   # 这里本来就不分大小写，不用另外建一个
        was, now = olds(box), tree(box.new)
        out = box.run(rc=1)
        assert "名称只有大小写不同" in out and olds(box) == was and tree(box.new) == now, out
        return
    (box.dir / "m").mkdir()
    p = subprocess.run(["unshare", "-Urm", "sh", "-c", here, "sh", box.dir / "m", box.home, *SH, SCRIPT, "migrate", "--yes"], env=box.env, stdin=subprocess.DEVNULL, capture_output=True, text=True, start_new_session=True) if shutil.which("unshare") else None
    if not p or p.returncode == 77:
        return print("  这台机器建不了不分大小写的文件系统，没有跑")
    assert "名称只有大小写不同" in p.stderr and p.stdout.endswith("[1]\n新的\n旧的\n.local/share/litemiyu\n"), p.stdout + p.stderr


def undone_lines_are_never_missed():
    # 最后一行是写到一半的撤回：两版都不算它，前面的照样转换。
    box = Box("half").fill()
    put(box.dirs["data"] / "sessions/0190-a/log.jsonl", LOG + b'{"k":"revert","turn":3,"skip":[[3,4]]')
    out = box.run()
    assert (box.new / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG_NEW + b'{"k":"revert","turn":3,"skip":[[3,4]]' and "无法识别" not in out, out
    # 认不出来的：不改，只说一次是哪一个。
    box = Box("odd").fill()
    bad = b'{"k":"user","text":"a"}\n{"k":"revert","skip":"x"}\n'
    put(box.dirs["data"] / "sessions/0191-b/log.jsonl", bad)
    out = box.run()
    assert out.count("~/.mi-agent/data/sessions/0191-b/log.jsonl") == 1 and (box.new / "data/sessions/0191-b/log.jsonl").read_bytes() == bad, out
    # 程序打不开它，又让人来运行这个命令：没有别的要迁移了，也照样说是哪一个。
    out = box.run()
    assert "没有需要迁移的数据" in out and "新版无法打开" in out and out.count("~/.mi-agent/data/sessions/0191-b/log.jsonl") == 1, out
    # awk 没有做完（磁盘满了）：停下，不能当成没有要转换的。
    if fakes():
        box = in_home(Box("awk"))
        box.tool("env", f"#!/bin/sh\ncase $* in *live_rows*) exit 2 ;; esac\nPATH='{os.environ['PATH']}'\nexec env \"$@\"\n")
        assert "迁移完成" not in box.run(rc=1, LITEMIYU_HOME=str(box.new)) and (box.new / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG


    # sed 写坏了的，核对得出来；末尾多补一个换行的（macOS 的），照原来的长度截掉。
    if fakes():
        for name, how, rc in (("sed", "| tr b c", 1), ("sed2", "; echo", 0)):
            box = Box(name).fill()
            put(box.dirs["data"] / "sessions/0190-a/log.jsonl", LOG[:-1])
            box.tool("env", f"#!/bin/sh\nPATH='{os.environ['PATH']}'\ncase $* in *there.sed*) env \"$@\" {how} ;; *) exec env \"$@\" ;; esac\n")
            p = subprocess.run([*SH, SCRIPT, "migrate", "--yes"], env=box.env, capture_output=True, stdin=subprocess.DEVNULL, start_new_session=True)
            assert p.returncode == rc and (not rc or (box.dirs["data"] / "sessions/0190-a/log.jsonl").read_bytes() == LOG[:-1] and not box.new.exists()), p
            assert rc or (box.new / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG_NEW[:-1]


def stopped_by_a_signal_leaves_nothing():
    """还没有开始换就被 Ctrl+C、kill、关掉终端停下的：像没有来过一样。"""
    if not fakes():
        return
    # wc 是停在算式里：dash 里算式空了会直接退出。
    for sig, name in ((signal.SIGINT, "cksum"), (signal.SIGTERM, "cksum"), (signal.SIGHUP, "cksum"), (signal.SIGINT, "wc"), (signal.SIGTERM, "wc")):
        box = Box(f"signal-{sig}-{name}").fill()
        was, at = olds(box), box.dir / "stop"
        box.tool(name, f"#!/bin/sh\n: >'{at}'; exec sleep 60\n")
        p = subprocess.Popen([*SH, SCRIPT, "migrate", "--yes"], env=box.env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True,
                             preexec_fn=lambda: signal.signal(sig, signal.SIG_DFL))   # 在后台跑这份测试时，SIGINT 是忽略的，会传下去
        try:
            while p.poll() is None and not at.exists():
                time.sleep(.01)
            assert at.exists() and (name == "wc" or (box.new / "data.migrating").exists())
            os.killpg(p.pid, sig)
            p.wait(30)
        finally:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
                p.wait()
        assert olds(box) == was and not box.new.exists() and not list((box.dir / "tmp").iterdir()), sig


def what_is_written_meanwhile_is_kept():
    if not fakes():
        return
    # 断在移动原来的目录中间，那里又有了新的会话：再运行一次做得完，新的在备份里，说出来。
    box = Box("later").fill()
    stop_at(box, "mv", "*backup*/state")
    put(box.dirs["data"] / "sessions/late/log.jsonl", b'{"k":"user","text":"late"}\n')
    out = box.run()
    assert "data-later/sessions/late/log.jsonl" in out and (box.backup() / "data-later/sessions/late/log.jsonl").exists(), out
    assert (box.backup() / "data/sessions/0190-a/log.jsonl").read_bytes() == LOG
    # 没有断过，复制以后、移走以前有人写了原来的。
    box = Box("meanwhile").fill()
    put(box.new / "state/history.jsonl", '"新的"\n')
    log = box.dirs["data"] / "sessions/0190-a/log.jsonl"
    box.tool("mv", f"#!/bin/sh\nPATH='{os.environ['PATH']}'\nmv \"$@\" || exit\ncase $* in *plan.new*) echo x >>'{log}'; touch -t 203001010000 '{log}' ;; esac\n")
    out = box.run()
    assert "只在备份中" in out and "data/sessions/0190-a/log.jsonl" in out, out
    # 要盖掉的（接起来以前的输入历史），原来的样子也在备份里。
    assert (box.backup() / "changed/state/history.jsonl").read_text() == '"新的"\n'


def nothing_is_dropped_before_it_is_on_disk():
    """断电时，改名可能比内容先落盘，两个分区的先后也不一定：换掉、删掉以前都要先 sync。"""
    if not fakes():
        return
    box = in_home(Box("place"))
    calls = calls_of(box, "sync", "mv")
    box.run(LITEMIYU_HOME=str(box.new))
    c = calls()
    for f in ("log.jsonl", "config.toml"):
        kept = [i for i, l in enumerate(c) if f"{f}.partial " in l][0]
        assert "sync " in c[kept:[i for i, l in enumerate(c) if f"{f}.migrating " in l][0]], (f, c)
    assert c[[i for i, l in enumerate(c) if "plan.new" in l][0] - 1] == "sync ", c   # 从这里起断了会接着做，备好的要已经在盘上
    box = Box("order")
    far = pathlib.Path("/dev/shm") / f"migrate-{os.getpid()}"
    if not os.access("/dev/shm", os.W_OK) or os.stat("/dev/shm").st_dev == os.stat(box.home).st_dev:
        return
    try:
        box.fill(data=far / "litemiyu")
        was, calls = olds(box), calls_of(box, "sync", "mv", "rm")
        box.run(XDG_DATA_HOME=str(far))
        moved(box, was)
        c = calls()
        kept = [i for i, l in enumerate(c) if "/data.partial " in l][0]
        assert "sync " in c[kept:c.index(f"rm -rf {far}/litemiyu")], c
        # 备份没有拷对的，原来的一个都不删；下一次接着做完。
        box = Box("torn")
        box.fill(data=far / "litemiyu")
        was = olds(box)
        box.tool("cp", f"#!/bin/sh\nPATH='{os.environ['PATH']}'\ncp \"$@\" || exit\ncase $* in */data.partial) rm \"$3/blobs/ab\" ;; esac\n")
        assert "无法将" in subprocess.run([*SH, SCRIPT, "migrate", "--yes"], env={**box.env, "XDG_DATA_HOME": str(far)}, capture_output=True, text=True, stdin=subprocess.DEVNULL, start_new_session=True).stderr
        assert tree(far / "litemiyu") == was["data"]
        (box.dir / "bin/cp").unlink()
        shutil.rmtree(box.dir / "tmp")
        (box.dir / "tmp").mkdir()
        box.run(XDG_DATA_HOME=str(far))
        moved(box, was)
    finally:
        shutil.rmtree(far)


def the_lock_says_who_has_it():
    # 断电留下的锁，那个进程号现在是别的程序。
    box = Box("reboot").fill()
    was = olds(box)
    (box.new / ".migrate").mkdir(parents=True)
    (box.new / ".migrate/lock").symlink_to(f"{os.getpid()}:1")
    box.run()
    moved(box, was)
    # 家目录的另一种写法，也是同一个家。
    box = Box("home").fill()
    was, exe = olds(box), box.dir / "x/litemiyu"
    exe.parent.mkdir()
    shutil.copy(SLEEP, exe)
    (box.dir / "home").symlink_to(box.home)
    for h in (f"{box.home}/", str(box.dir / "home")):
        p = subprocess.Popen([exe, "60"], env={**box.env, "HOME": h})
        try:
            assert str(p.pid) in box.run(rc=1) and olds(box) == was
        finally:
            p.kill()
            p.wait()


def two_old_places_are_joined():
    box = Box("joined").fill()
    s = box.home / "s"
    put(s / "litemiyu/history.jsonl", '"后来的"\n')
    box.run(XDG_STATE_HOME=str(s))
    assert (box.new / "state/history.jsonl").read_text() == '"说过的😀"\n"后来的"\n'


def purge_leaves_what_is_not_ours():
    def left(box, home, *words, rc=1):
        for d in ("data/照片", "config/x", "data/sessions/a/log.jsonl"):
            put(box.home / d, "x")
        out = box.run("purge", rc=rc, LITEMIYU_HOME=home)
        assert (box.home / "data/照片").exists() and (box.home / "config/x").exists() and all(w in out for w in words), out
    box = Box("mine")
    for home in (str(box.home), f"{box.home}/", str(box.dir), "/"):
        left(box, home, "家目录或者它的上级")
    for home in (".", "./", "data/.."):
        left(box, home, "相对路径")
    # 链接只删链接：内容还在哪里，说出来。
    box = Box("linked").fill()
    far = box.home / "大盘"
    box.dirs["data"].rename(far)
    box.dirs["data"].symlink_to(far)
    box.run()
    assert "~/大盘" in box.run("purge") and (far / "sessions/0190-a/log.jsonl").exists() and not box.new.exists()
    # 断在一半的，备着的那几份也删。
    if fakes():
        box = Box("halfway").fill()
        box.new = box.home / "h"
        stop_at(box, "mv", "*plan.new*", LITEMIYU_HOME=str(box.new))
        assert (box.new / "data.migrating").exists()
        box.run("purge", LITEMIYU_HOME=str(box.new))
        assert not list(box.new.glob("*"))
    # 上一级不能写，备份在新位置里面：不跟着删。
    if os.getuid():
        box = Box("inside").fill()
        box.new.mkdir()
        box.home.chmod(0o555)
        try:
            box.run()
            assert "backup-" in box.run("purge")
        finally:
            box.home.chmod(0o755)
        assert [p.name[:7] for p in box.new.iterdir()] == ["backup-"] and (next(box.new.iterdir()) / "data/sessions").exists()
    # 自己建的空目录，没有做成的迁移不删它。
    if fakes():
        box = Box("empty").fill()
        (box.home / "h").mkdir()
        box.tool("cp", "#!/bin/sh\nexit 1\n")
        p = subprocess.run([*SH, SCRIPT, "migrate", "--yes"], env={**box.env, "LITEMIYU_HOME": f"{box.home}/h"}, capture_output=True, stdin=subprocess.DEVNULL, start_new_session=True)
        assert p.returncode == 1 and (box.home / "h").exists() and not list((box.home / "h").iterdir())


TESTS = [a_shell_that_garbles_names_is_refused, lines_that_end_the_windows_way_keep_their_ends, the_switch_of_the_web_tool_stays, the_switches_of_the_skills_stay, the_tools_of_the_home_project_stay, odd_files_move_too, odd_touch_without_r, stopped_by_a_signal_leaves_nothing, names_that_differ_only_in_case, undone_lines_are_never_missed, what_is_written_meanwhile_is_kept, nothing_is_dropped_before_it_is_on_disk, the_lock_says_who_has_it, two_old_places_are_joined, purge_leaves_what_is_not_ours,
         everything_moves_and_comes_back, random_sessions_read_the_same, every_way_of_setting_the_directories, both_places_are_merged, links_still_lead_somewhere, nothing_moves_when_something_cannot, two_at_once, another_partition, purge_takes_both, stopped_anywhere_it_goes_on]


def main():
    global SH, FIRST, EVERY
    args, only = sys.argv[1:], []
    while args:
        a = args.pop(0)
        if a == "--sh":
            SH = args.pop(0).split()
        elif a == "--path":
            FIRST = args.pop(0)
        elif a == "--every":
            EVERY = int(args.pop(0))
        else:
            only.append(a)
    SH[0] = os.path.abspath(shutil.which(SH[0]) or SH[0])
    bad = 0
    if garbles():
        print("  这一种 sh 会弄坏汉字，只跑它停不停下")
        only = ["garbles"]
    AT.mkdir(parents=True)
    for t in TESTS:
        if only and not any(o in t.__name__ for o in only):
            continue
        t0 = time.time()
        try:
            t()
            print(f"过了 {t.__name__} {time.time() - t0:.1f} 秒", flush=True)
        except (AssertionError, OSError, KeyError, IndexError, subprocess.SubprocessError) as e:
            bad += 1
            print(f"没过 {t.__name__}：{type(e).__name__} {str(e)[:3000]}", flush=True)
    if not bad:
        subprocess.run(["chmod", "-R", "u+rwX", AT])
        shutil.rmtree(AT)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
