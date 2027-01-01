#!/usr/bin/env python3
"""一个最小的图形界面后端：只照 docs/接口.md 写，只用标准库。从没有配置走到添加供应商、对话、撤回、后台命令、子代理、换预设、退出。

用法：acp-example.py <mi 的路径> <工作目录> <接口地址> [密钥]
它会修改 MI_AGENT_HOME（没有设置时是 ~/.mi-agent）里的配置，请先把这个变量设成一个空的目录。伪终端场景 the_example_in_the_document_works 用假的模型服务器运行它。
"""
import json, os, subprocess, sys

EXT = "_litemiyu/"


class Failed(Exception):
    """一个请求的错误。"""
    def __init__(self, error):
        super().__init__(error["message"])
        self.code, self.data = error["code"], error.get("data") or {}


class Client:
    def __init__(self, program):
        # 标准错误是给人看的，直接接到自己的标准错误。
        self.p = subprocess.Popen([program, "acp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
        self.n, self.rest, self.answers = 0, b"", {}
        self.jobs, self.woken, self.text, self.usage = {}, [], {}, {}
        hello = self.call("initialize", protocolVersion=1, clientCapabilities={"session": {"notices": {}, "compaction": {}}, "_meta": {"litemiyu": {}}}, clientInfo={"name": "acp-example", "version": "1"})
        self.can = hello["agentCapabilities"].get("_meta", {}).get("litemiyu", {})

    def send(self, method, **params):
        self.n += 1
        self.p.stdin.write((json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}, ensure_ascii=False) + "\n").encode())
        return self.n

    def read(self):
        """处理收到的一条消息。没有的时候一直等。"""
        while b"\n" not in self.rest:
            got = os.read(self.p.stdout.fileno(), 65536)
            if not got:
                raise EOFError("mi 退出了")
            self.rest += got
        line, self.rest = self.rest.split(b"\n", 1)
        m = json.loads(line)
        if "method" not in m:
            self.answers[m["id"]] = m
        elif "id" in m:
            # mi 不会反过来请求我们；协议以后有了，照规矩回答不支持。
            self.p.stdin.write((json.dumps({"jsonrpc": "2.0", "id": m["id"], "error": {"code": -32601, "message": "Method not found"}}) + "\n").encode())
        else:
            self.told(m["method"], m.get("params", {}))

    def told(self, method, p):
        sid = p.get("sessionId")
        if method == "session/update":
            u = p["update"]
            ours = u.get("_meta", {}).get("litemiyu", {})
            if u["sessionUpdate"] == "agent_message_chunk" and "notice" not in ours:
                self.text[sid] = self.text.get(sid, "") + u["content"].get("text", "")
            elif u["sessionUpdate"] == "usage_update" and "session" in ours:
                self.usage[sid] = ours["session"]
        elif method == EXT + "session/jobs":
            self.jobs[sid] = p["jobs"]
        elif method == EXT + "session/woke":
            self.woken.append(p)

    def wait(self, id):
        # 回答的先后不一定和请求相同，所以照编号等。
        while id not in self.answers:
            self.read()
        m = self.answers.pop(id)
        if "error" in m:
            raise Failed(m["error"])
        return m["result"]

    def call(self, method, **params):
        return self.wait(self.send(method, **params))

    def until(self, done):
        while not done():
            self.read()

    def ask(self, sid, text):
        self.text[sid] = ""
        got = self.call("session/prompt", sessionId=sid, prompt=[{"type": "text", "text": text}])
        return self.text[sid], got["_meta"]["litemiyu"]["turn"]

    def started(self, sid, kind):
        """AI 刚刚开始的后台命令（`command`）或者子代理（`agent`）。它不一定照我们说的做，所以没有的时候不能一直等。"""
        self.jobs[sid] = self.call(EXT + "session/jobs/list", sessionId=sid)["jobs"]
        return next((j for j in reversed(self.jobs[sid]) if j["kind"] == kind), None) or sys.exit("AI 没有照做：" + self.text[sid])

    def close(self):
        """关闭标准输入，读到它退出。"""
        self.p.stdin.close()
        while os.read(self.p.stdout.fileno(), 65536):
            pass
        return self.p.wait()


def main(program, work, url, key=None):
    c = Client(program)
    if c.can.get("settings", 0) < 1:
        sys.exit("不能修改设置：" + c.can.get("settingsError", {}).get("message", "这个版本不支持"))
    try:
        c.call("session/new", cwd=work, mcpServers=[])
        sys.exit("已经有配置了，请把 MI_AGENT_HOME 设成一个空的目录")
    except Failed as e:
        print("没有配置：", e)

    vendor = c.call(EXT + "providers/add", custom={"name": "example", "baseUrl": url, "driver": "openai-chat", **({"key": key} if key else {})})
    if vendor["modelsError"]:
        sys.exit(vendor["modelsError"])
    model = f"{vendor['id']}/{next(m['id'] for m in vendor['models'] if m['selectable'])}"
    c.call(EXT + "models/default", chat=model)
    print("测试连接：", c.call(EXT + "providers/test", id=vendor["id"])["detail"])

    sid = c.call("session/new", cwd=work, mcpServers=[])["sessionId"]
    said, turn = c.ask(sid, "你好")
    print("回答：", said)
    back = c.call(EXT + "session/undo", sessionId=sid)
    assert back["turns"] == [turn] and back["prompt"][0]["text"] == "你好", back
    print("撤回了第", turn, "轮：", back["prompt"][0]["text"])

    c.ask(sid, "请在后台运行 sleep 1000，然后告诉我已经开始。")
    job = c.started(sid, "command")
    # 命令可能还没有输出，也可能一直没有，这时显示 `note`。输出增加时没有通知，要显示新的输出，请隔一会儿再取一次。
    out = c.call(EXT + "session/jobs/output", sessionId=sid, job=job["job"])
    print("后台命令：", job["command"], "·", out["text"].strip() or out["note"])
    c.woken.clear()
    print("停止：", c.call(EXT + "session/jobs/stop", sessionId=sid, job=job["job"])["state"])
    # 停止以后 AI 会收到回报，自己开始一轮。
    c.until(lambda: any(w["state"] == "ended" for w in c.woken))

    c.ask(sid, "请派一个子代理数一数这个目录里有几个文件，不要等它。")
    kid = c.started(sid, "agent")
    seen = c.call(EXT + "session/agents/view", sessionId=sid, job=kid["job"])
    c.until(lambda: next(j for j in c.jobs[sid] if j["job"] == kid["job"])["state"] != "running")
    print(seen["tag"], "：", c.text.get(seen["session"], ""))
    c.call(EXT + "session/agents/unview", sessionId=sid, job=kid["job"])
    # 报告可能在上一轮的中途就交给了 AI，也可能使它自己开始了一轮。两种情况都可以照常发送下一条消息。
    print("AI 看过了报告：", c.ask(sid, "它说了什么？")[0])

    other = next(p for p in c.call(EXT + "presets/list")["presets"] if not p["default"])
    got = c.call(EXT + "session/preset", sessionId=sid, preset=other["id"])
    if "ask" in got:
        print("询问：", got["ask"]["text"])
        got = c.call(EXT + "session/preset", sessionId=sid, preset=other["id"], how="now")
    assert got["changed"] and got["preset"]["id"] == other["id"], got
    print(got["said"], "· 累计", c.usage[sid]["total"], "token")

    print("退出码：", c.close())


if __name__ == "__main__":
    main(*sys.argv[1:])
