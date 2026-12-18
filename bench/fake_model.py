"""本机的假模型服务器：照 OpenAI Chat 的流式写法回一句话（量尺、排函数的「发第一句话」那一段用，docs/00-设计.md 第七节）。

只用标准库。起在 127.0.0.1 的一个空端口上，在自己的线程里跑；每个请求都回同一句话。
不连外网：数据目录、配置都在调用方给的临时目录里（`config`）。

也能起成 HTTPS 的（`start_tls`，占用 四）：真用的人连供应商走的都是 HTTPS，TLS 那一路的代码、证书库、留着的加密连接量尺里
没有。证书是现造的：临时目录里一个只活两天的 CA，签一张 `127.0.0.1` 的证书（要 `openssl` 命令）；程序照 `SSL_CERT_FILE` 信任
「系统的证书库 + 这个 CA」（`rustls-native-certs` 认这个环境变量，webpki 自带的那一份照旧），和真用的人一样系统的那一批根都要读。

数据目录有两种（LM-9补，`home`）：
- 没有目录（`catalog` 不给）：供应商 `fake` 指向 `127.0.0.1` 的假服务器，地址在本机，程序照「本机的服务」算（价格当 0、不取目录），
  缓存里没有模型目录。首次使用还没取到目录、只用本机模型的人是这个样子。
- 缓存里有目录（`catalog` 给目录的原文，量尺、排函数用 `catalog.py` 造的那一份）：用户平常的样子。2026-12-01（帮手一百一十八）起
  程序的缓存里不放原文，只放用得到的几样（清单、认出的那一家的资料、答案、`meta`）：照这份配置用仓库里的 `catalog_seed`（`lm2-core`
  的例子程序，和程序取到目录以后走的同一段代码，[`_seed`]）写好，量的时候程序不再去取。另外照旧放一份 `models/models-dev.json`
  和它的 `models-dev.meta.json`（刚取过），给 2026.11 和以前的程序（`--release /usr/bin/litemiyu` 那一份）读；新程序开第一个会话时
  当旧版本留下的缓存删掉（几个 `unlink`，算在它的第一个会话里）。供应商写目录里认得的那一家（`catalog.BENCH_PROVIDER`，模型
  `catalog.BENCH_MODEL`），地址指向 `127.0.0.2` 的假服务器：在本机的回环上、但不是程序认的「本机地址」（`127.0.0.1`、`localhost`、
  `::1`），照网上的供应商走——认目录里的那一家、查窗口和价格、底栏写花费，同真用的人。`[models.catalog]` 的地址指到 `127.0.0.1:9`
  （没人听）：缓存是刚取的，不到点不取；万一取了也连不出本机。
"""

import http.server
import json
import os
import shlex
import ssl
import subprocess
import threading
import time

import catalog as fake_catalog

# 仓库的根（`bench/` 的上一层）：备缓存的 `catalog_seed` 从这里编。
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
_SEEDER = []


def _seeder():
    """编 `catalog_seed`（`crates/lm2-core/examples/catalog_seed.rs`，这个进程里只编一次），交回程序的路径。没有 cargo 的机器上
    （在龙芯的机器上录排函数的清单，`bench/loongarch64_order.py`）照环境变量 `LM2_CATALOG_SEED` 用事先交叉编好的那一份。"""
    if not _SEEDER and os.environ.get("LM2_CATALOG_SEED"):
        _SEEDER.append(os.environ["LM2_CATALOG_SEED"])
    if not _SEEDER:
        out = subprocess.run(
            ["cargo", "build", "-q", "--example", "catalog_seed", "-p", "lm2-core", "--message-format=json"],
            cwd=REPO,
            check=True,
            stdout=subprocess.PIPE,
        ).stdout
        exe = None
        for line in out.decode().splitlines():
            item = json.loads(line)
            if item.get("reason") == "compiler-artifact" and item.get("target", {}).get("name") == "catalog_seed":
                exe = item.get("executable") or exe
        if not exe:
            raise RuntimeError("catalog_seed 没编出来")
        _SEEDER.append(exe)
    return _SEEDER[0]


def _seed(root, text):
    """照 `root`（`LITEMIYU_HOME`）里的配置，把目录原文 `text` 抽好写进它的缓存（新程序的格式）。"""
    subprocess.run([_seeder(), root], input=text.encode(), check=True)

ANSWER = ["好的，", "这是本机假服务器的回答。"]

# 说这句话的（排函数录「起一个后台命令、等它回报」那一段用，`tools/order.py` 第 ⑨ 段）：回一次工具调用，让程序把一条命令放到
# 后台跑；别的请求（连同工具的结果、命令结束的通知）照旧回 [`ANSWER`]。命令要在「开始了」那一轮说完以后才结束，回报才是另起
# 一轮叫醒她；先结束的话回报并进那一轮的下一次请求，一共只有两次。挂着 gdb 录的机器上那一轮要几十秒（`bench/loongarch64_order.py`
# 实测过），所以睡几秒照环境变量 `LM2_BACKGROUND_SECONDS` 盖，默认 3。
BACKGROUND = "放到后台跑一下"
BACKGROUND_COMMAND = f"sleep {int(os.environ.get('LM2_BACKGROUND_SECONDS', '3'))}; echo done"

# 说这句话的（排函数录「派一个子代理、等它报回来」那一段用，`tools/order.py` 第 ⑧ 段）：主会话回一次放到后台的 `shell` 调用，
# 跑 [`SUBAGENT_RUN`]（`litemiyu tool agent`，交代的事是 [`SUBAGENT_TASK`]；CT-3 起子代理只经命令派，2026-12-14 CT-3d）；子会话
# 收到这件事回一次 `shell` 调用（跑 [`SUBAGENT_COMMAND`]），拿到结果以后说 [`ANSWER`] 那一句，这一句就是它的报告。主会话拿到
# 「放到后台了」的结果、被那条后台命令结束的回报（里面是报告）叫醒的那两次都照旧回 [`ANSWER`]。认子会话的头一次请求只认「唯一
# 的一条用户的话带着这件事」：主会话被叫醒的那一条回报里也有这件事（命令的原文），不能认成子会话。
SUBAGENT = "派个子代理跑一下"
SUBAGENT_TASK = "子代理：跑一下命令再说一句"
SUBAGENT_COMMAND = "echo child-bench"
# 经命令调会话的工具（CT-3 起除了 `shell`、`view`、`schedule_wakeup` 都只经命令调，2026-12-14 CT-3d）：命令的开头，和几样拼法。
TOOL = '"$LITEMIYU_BIN" tool'


def tool_command(name, *words):
    """`"$LITEMIYU_BIN" tool <name> <words>…`，每个词照 shell 的规矩加引号（中文、空格、`$` 原样交到）。"""
    return " ".join([TOOL, name, *(shlex.quote(w) for w in words)])


def patch_command(patch):
    """`apply_patch` 从标准输入读 `patch`（引号括起来的 here-doc，补丁里的字原样，不展开）。"""
    return f"{TOOL} apply_patch <<'PATCH'\n{patch}\nPATCH"


SUBAGENT_RUN = f'"$LITEMIYU_BIN" tool agent --description bench "{SUBAGENT_TASK}"'

# 说这句话的（排函数的「MCP 说一句、调一次」那一段、`mcp.py` 用）：回一次 `shell` 调用，跑 [`MCP_RUN`]，经命令调配置里的假
# MCP 服务 `bench`（`fake_mcp.sh`）的 `echo`（CT-3 起 MCP 的工具只经命令调，2026-12-14 CT-3d）。[`MCP_TOOL`] 是它在会话记录里
# 的名字。
MCP_CALL = "调一下 MCP 的工具"
MCP_TOOL = "mcp__bench__echo"
MCP_TEXT = "从服务回来的字"
MCP_RUN = f'"$LITEMIYU_BIN" tool bench.echo --text "{MCP_TEXT}"'

# 说这句话的（排函数排只读数据的「调一次 shell」那一段用）：回一次 `shell` 调用，跑 [`SHELL_COMMAND`]（不是高危命令，但每次调
# `shell` 都先认一遍高危：认高危那一路读的只读数据要排进热区）。几样常见的写法（管道、`&&`、重定向、引号、`$` 变量）都带上。
SHELL_CALL = "跑一下命令看看"
SHELL_COMMAND = "ls -la . && find . -name '*.rs' | sort | head -n 20; grep -rn \"fn main\" . 2>/dev/null | wc -l; echo \"$HOME\" > /dev/null"

# 收到请求以后等几秒再回（排函数的剧本设，量尺不设）：模型真回话总要等一会儿，等着的那几帧（转圈、计时、闪的字）才画得出来；
# 立刻回的话，模拟器里有时一帧都没画就回完了，那几个函数时录时不录，清单跟着变（占用 四）。
DELAY = [0.0]

# 收到过几个请求（这个进程里所有假服务器合计）：等回答的一方照它认出「回车以后才来的」回答。
_SERVED = [0]
_SERVED_LOCK = threading.Lock()


def served():
    """到这一刻收到过几个请求。"""
    with _SERVED_LOCK:
        return _SERVED[0]


def _last_said(request, words):
    """这个请求的最后一条是不是用户说的、带着 `words` 的话。读不懂的请求不是。"""
    try:
        last = json.loads(request)["messages"][-1]
    except (ValueError, KeyError, IndexError, TypeError):
        return False
    return last.get("role") == "user" and words in json.dumps(last.get("content"), ensure_ascii=False)


def _first_said(request, words):
    """这个请求里只有一条用户的话，是最后一条、带着 `words`（子会话的头一次请求）。读不懂的请求不是。"""
    try:
        messages = json.loads(request)["messages"]
    except (ValueError, KeyError, TypeError):
        return False
    users = [m for m in messages if isinstance(m, dict) and m.get("role") == "user"]
    return len(users) == 1 and _last_said(request, words)


def _background(request):
    """这个请求的最后一条是不是用户说的 [`BACKGROUND`]。"""
    return _last_said(request, BACKGROUND)


def _call(name, arguments):
    """一次工具调用的那几段 SSE 事件。"""
    usage = {"prompt_tokens": 120, "completion_tokens": 12, "total_tokens": 132}
    call = {"index": 0, "id": "call_bench", "type": "function",
            "function": {"name": name, "arguments": json.dumps(arguments, ensure_ascii=False)}}
    return [
        {"choices": [{"index": 0, "delta": {"role": "assistant", "tool_calls": [call]}, "finish_reason": None}]},
        {"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}], "usage": usage},
    ]


def _stream(request=b""):
    """一次回答的 SSE：几段字，最后报用量、`[DONE]`。`request` 的最后一条是用户说的 [`BACKGROUND`] 时，回的是一次工具调用
    （`shell`，放到后台跑 [`BACKGROUND_COMMAND`]）；是 [`SUBAGENT`] 时在后台跑 [`SUBAGENT_RUN`] 派一个子代理去办 [`SUBAGENT_TASK`]，
    是这件事（子会话的头一次请求，[`_first_said`]）时跑 [`SUBAGENT_COMMAND`]；是 [`MCP_CALL`] 时跑 [`MCP_RUN`]；是 [`SHELL_CALL`] 时
    跑 [`SHELL_COMMAND`]。"""
    usage = {"prompt_tokens": 120, "completion_tokens": 12, "total_tokens": 132}
    if _background(request):
        arguments = {"command": BACKGROUND_COMMAND, "description": "bench", "run_in_background": True}
        events = _call("shell", arguments)
    elif _last_said(request, SUBAGENT):
        events = _call("shell", {"command": SUBAGENT_RUN, "description": "bench", "run_in_background": True})
    elif _first_said(request, SUBAGENT_TASK):
        events = _call("shell", {"command": SUBAGENT_COMMAND, "description": "bench"})
    elif _last_said(request, MCP_CALL):
        events = _call("shell", {"command": MCP_RUN, "description": "bench"})
    elif _last_said(request, SHELL_CALL):
        events = _call("shell", {"command": SHELL_COMMAND, "description": "bench"})
    else:
        events = [
            {"choices": [{"index": 0, "delta": {"role": "assistant", "content": piece}, "finish_reason": None}]}
            for piece in ANSWER
        ]
        events.append({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}], "usage": usage})
    body = "".join(f"data: {json.dumps(event, ensure_ascii=False)}\n\n" for event in events)
    return (body + "data: [DONE]\n\n").encode()


class _Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_POST(self):  # noqa: N802（标准库的名字）
        with _SERVED_LOCK:
            _SERVED[0] += 1
        length = int(self.headers.get("Content-Length") or 0)
        request = self.rfile.read(length)
        time.sleep(DELAY[0])
        body = _stream(request)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        """不往终端打每个请求。"""


# 缓存里有目录的那种数据目录，假服务器听的地址：回环上，但不是程序认的「本机地址」（见开头）。
REMOTE = "127.0.0.2"


def start(host="127.0.0.1"):
    """起服务器（听 `host`），交回 `http://<host>:<端口>/v1`。进程退出时跟着停。"""
    server = http.server.ThreadingHTTPServer((host, 0), _Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://{host}:{server.server_address[1]}/v1"


# 系统的证书库（Arch、Debian 系、Fedora 系的合在一起的那一份放在这几处，有哪个用哪个）。
SYSTEM_BUNDLES = (
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
)


def _openssl(*args, cwd):
    subprocess.run(["openssl", *args], cwd=cwd, check=True, capture_output=True)


def certificates(root):
    """在 `root` 下现造一个临时 CA 和它签的 `127.0.0.1`、`127.0.0.2` 的证书（P-256，两天就过期），交回 (证书, 私钥, 信任的证书文件)：
    信任的那一份是系统的证书库再加这个 CA。"""
    os.makedirs(root, exist_ok=True)
    # 写成具名的曲线：macOS 自带的 LibreSSL 默认把曲线参数整份写进私钥，rustls 认不了（OpenSSL 3 默认就是具名的）。
    curve = ("-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-pkeyopt", "ec_param_enc:named_curve", "-nodes")
    _openssl(
        "req", "-x509", *curve, "-keyout", "ca.key", "-out", "ca.pem", "-days", "2",
        "-subj", "/CN=LiteMiyu bench CA",
        "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign",
        cwd=root,
    )
    _openssl("req", *curve, "-keyout", "server.key", "-out", "server.csr", "-subj", "/CN=127.0.0.1", cwd=root)
    with open(os.path.join(root, "server.ext"), "w") as out:
        out.write(f"basicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1,IP:{REMOTE}\n")
    _openssl(
        # -sha256：macOS 自带的 LibreSSL 签发时默认用 SHA-1，rustls 不认（OpenSSL 3 默认就是 SHA-256）。
        "x509", "-req", "-sha256", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial",
        "-out", "server.pem", "-days", "2", "-extfile", "server.ext",
        cwd=root,
    )
    trusted = os.path.join(root, "trusted.pem")
    with open(trusted, "w") as out:
        for bundle in SYSTEM_BUNDLES:
            if os.path.exists(bundle):
                with open(bundle) as system:
                    out.write(system.read().rstrip("\n") + "\n")
                break
        with open(os.path.join(root, "ca.pem")) as ca:
            out.write(ca.read())
    return os.path.join(root, "server.pem"), os.path.join(root, "server.key"), trusted


def start_tls(root, host="127.0.0.1"):
    """起 HTTPS 的服务器（听 `host`），证书现造在 `root` 下（[`certificates`]）。交回 (`https://<host>:<端口>/v1`, 给程序信任的
    证书文件)。进程退出时跟着停。"""
    cert, key, trusted = certificates(root)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    context.set_alpn_protocols(["http/1.1"])
    server = http.server.ThreadingHTTPServer((host, 0), _Handler)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"https://{host}:{server.server_address[1]}/v1", trusted


# 缓存里有目录时底栏的窗口那一段（`132/1M(0%)`：量尺那一家的模型窗口 1048576）。量尺、排函数说完一句以后等它画出来，认不出
# 目录里那一家（窗口、价格查不到）的当场报错，不悄悄量成没有目录的样子。
WINDOW = "/1M(".encode()

_CATALOG = []


def generated():
    """`catalog.py` 造的那一份目录的原文（这个进程里只造一次）。"""
    if not _CATALOG:
        _CATALOG.append(fake_catalog.text())
    return _CATALOG[0]


def home(root, base_url, trusted=None, catalog=None):
    """在 `root` 下面摆好一份数据目录（`LITEMIYU_HOME`）：供应商指向假服务器。交回要给程序的环境变量。连 HTTPS 的（`trusted`
    是 [`start_tls`] 交回的证书文件）照 `SSL_CERT_FILE` 信任它。`catalog` 是目录的原文：给了的缓存里放一份（刚取过），供应商写
    目录里认得的那一家（开头「数据目录有两种」）；地址要用 [`REMOTE`] 上的假服务器，不然照本机的服务算、查不到价格。"""
    config = os.path.join(root, "config")
    os.makedirs(config, exist_ok=True)
    with open(os.path.join(config, "config.toml"), "w") as out:
        if catalog is None:
            out.write(
                f'[providers.fake]\ndriver = "openai-chat"\nbase_url = "{base_url}"\nkey = {{ env = "LITEMIYU_BENCH_KEY" }}\n\n'
                '[providers.fake.models."m1"]\n\n[models]\nchat = "fake/m1"\n'
            )
        else:
            provider, model = fake_catalog.BENCH_PROVIDER, fake_catalog.BENCH_MODEL
            out.write(
                f'[providers.{provider}]\nbase_url = "{base_url}"\nkey = {{ env = "LITEMIYU_BENCH_KEY" }}\n\n'
                f'[providers.{provider}.models."{model}"]\n\n[models]\nchat = "{provider}/{model}"\n\n'
                '[models.catalog]\nurl = "http://127.0.0.1:9/api.json"\n'
            )
    if catalog is not None:
        # 先写新格式的（写的时候会把旧版本留下的原文当旧缓存删掉），再放给旧程序读的原文。
        _seed(root, catalog)
        # 照程序读缓存的路径：`<LITEMIYU_HOME>/cache/models/models-dev.json`（`Paths::model_cache`、`models::catalog::FILE`），
        # 旁边的 meta 记着刚取过（`fetched` 照程序的写法：UTC、毫秒、`Z`）。
        cache = os.path.join(root, "cache", "models")
        os.makedirs(cache, mode=0o700, exist_ok=True)
        with open(os.path.join(cache, "models-dev.json"), "w") as out:
            out.write(catalog)
        now = time.time()
        fetched = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(now)) + f".{int(now * 1000) % 1000:03d}Z"
        with open(os.path.join(cache, "models-dev.meta.json"), "w") as out:
            json.dump({"source": "https://models.dev/api.json", "fetched": fetched, "etag": '"bench"'}, out)
    # 家目录也放在临时目录里：被测程序不碰真的家目录（审计 #070，`pty_run.spawn` 不再带宿主的 `HOME`）。
    home = os.path.join(root, "home")
    os.makedirs(home, exist_ok=True)
    env = {"LITEMIYU_HOME": root, "LITEMIYU_BENCH_KEY": "sk-bench", "HOME": home}
    if trusted:
        env["SSL_CERT_FILE"] = trusted
    return env


# 假 MCP 服务（`fake_mcp.sh`）就在这个文件旁边。
FAKE_MCP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fake_mcp.sh")


def add_mcp(root, log=None):
    """往 [`home`] 摆好的数据目录 `root` 的配置里加一个标准输入输出的 MCP 服务 `bench`（[`FAKE_MCP`]，`/bin/sh` 起）。给了 `log` 的，
    服务把收到的每一行记进那个文件。"""
    words = ["/bin/sh", FAKE_MCP] + ([log] if log else [])
    with open(os.path.join(root, "config", "config.toml"), "a") as out:
        out.write(f"\n[mcp.bench]\ncommand = {json.dumps(words)}\n")
