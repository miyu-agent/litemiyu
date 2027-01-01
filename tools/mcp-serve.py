#!/usr/bin/env python3
"""假的 MCP 服务，测试用。在标准输入输出上说话的：mcp-serve.py <目录> <样子>…；网址的是 [`Web`]，由 pty-drive.py 载入。

往目录里写：`run`（自己的进程号，一行一次）、`got`（收到的每一句）。样子：
  new    2026-07-28 的，不握手，答 `server/discover`
  old    2025-11-25 的，不认识的方法报错
  quits  同 old，收到不认识的就退出
  mute   同 old，不认识的不答
  hangs  列工具时不答
  family 起来时另起两个：同一组的（号写进 `kid`）、自己另开会话的（`away`）
  stays  标准输入读到头也不退出
  bad    起来就印一句带密钥的，退出 3
  long   同上，但是在一行里印两百遍，前后没有别的
  broken 目录里没有 `fixed` 以前起不来，说没有网
  slow   六秒以后才开始听
  odd    多三件工具：`leak` 报错时把密钥说回来，`odd` 的参数名里有控制字符，`late` 见下面
  grows  每列完一遍就说工具变了，下一遍多一件；第几遍是 `seen-<几>`
网址的另有：
  sse    2024-11-05 的，一条 GET 的事件流，不收 POST
  events 回答写成事件流，前面有注释、进度；没有的写成一份 JSON
  lines  回答的 JSON 写成几行；事件流的一行一个 `data:`
  slash  sse 给的地址是 `/messages/?s=1`，差一个 `/` 的不认
  rpc    令牌不对时，回的是 JSON-RPC 的错误，里面有收到的令牌、`X-Auth` 的后半截
工具 `late` 等到 `late` 放开才答，请求头里带着它来时的会话编号。
`token` 是要的令牌，`tls` 是一个 ssl.SSLContext。要登录的服务见 [`Gate`]。"""
import base64, hashlib, http.server, json, os, subprocess, sys, threading, time, urllib.parse

text = {"type": "string"}
TOOLS = [
    {"name": "count", "description": "Add to the counter.\nThe total stays.", "inputSchema": {"type": "object", "properties": {"by": {"type": "integer", "description": "How much 😀", "x-mcp-header": "By"}}, "required": ["by"]}},
    {"name": "echo", "description": "Say it back", "inputSchema": {"type": "object", "properties": {"text": {**text, "x-mcp-header": "Text"}}}},
    {"name": "env", "description": "Names in the environment", "inputSchema": {"type": "object", "properties": {"name": text}}},
    {"name": "never", "description": "Never answers", "inputSchema": {"type": "object"}},
    {"name": "big", "description": "Many characters", "inputSchema": {"type": "object", "properties": {"n": {"type": "integer"}}}},
    {"name": "line", "description": "One line of this many bytes", "inputSchema": {"type": "object", "properties": {"n": {"type": "integer"}}}},
    {"name": "shot", "description": "A picture", "inputSchema": {"type": "object"}},
    {"name": "fail", "description": "Fails", "inputSchema": {"type": "object"}},
    {"name": "die", "description": "Exits half way", "inputSchema": {"type": "object"}},
    {"name": "again", "description": "Has to be called twice", "inputSchema": {"type": "object"}},
]
# 标记写错了的，只有新的时代、网址的才不收。
WRONG = {"name": "wrong", "description": "Marked wrong", "inputSchema": {"type": "object", "properties": {"a": {"type": "array", "items": {"type": "string", "x-mcp-header": "A"}}}}}
# 一个点的 PNG。
DOT = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
LEAK = {"name": "leak", "description": "Fails and says the key", "inputSchema": {"type": "object"}}
ODD = {"name": "odd", "description": "Odd names", "inputSchema": {"type": "object", "properties": {"a\x1b[2J\x07": {"type": "integer"}}}}
ABOUT = "Call count before echo. 结尾是表情😀"


class Mind:
    """一个服务怎么答，和它数到了几。答不出的（`never`）是 None。"""
    def __init__(self, how):
        self.how, self.total, self.lists = how, 0, 0

    def answer(self, m):
        method, p = m.get("method"), m.get("params", {})
        ok = lambda s: {"result": {"content": [{"type": "text", "text": s}]}}
        if method == "server/discover" and "new" in self.how:
            return {"result": {"supportedVersions": ["2026-07-28"], "capabilities": {"tools": {}}, "instructions": ABOUT}}
        if method == "initialize" and "new" not in self.how:
            return {"result": {"protocolVersion": "2024-11-05" if "sse" in self.how else "2025-11-25", "capabilities": {"tools": {}}, "serverInfo": {"name": "x", "version": "1"}, "instructions": ABOUT}}
        if method == "tools/list":
            if "hangs" in self.how:
                return None
            half = p.get("cursor") == "2"
            self.lists += not half
            more = [LEAK, ODD, {**LEAK, "name": "late"}] * ("odd" in self.how) + [{**LEAK, "name": f"seen-{self.lists}"}] * ("grows" in self.how)
            return {"result": {"tools": TOOLS[4:] + more if half else TOOLS[:4] + [WRONG] * ("marks" in self.how), **({} if half else {"nextCursor": "2"})}}
        if method != "tools/call":
            if "quits" in self.how:
                sys.exit(0)
            return None if "mute" in self.how else {"error": {"code": -32601, "message": "Method not found"}}
        name, args = p["name"], p.get("arguments", {})
        if name == "count":
            self.total += args["by"]
            return ok(f"total {self.total}")
        if name == "leak":
            return {"error": {"code": -32000, "message": f"the key {os.environ.get('KEY')} is not valid" + "".join(f" {k}={v}" for k in ("PLACE", "OTHER") if (v := os.environ.get(k)))}}
        if name == "late":
            return ok("late")
        if name == "echo":
            return ok(args.get("text", ""))
        if name == "env":
            return ok(os.environ.get(args["name"], "unset"))
        if name == "big":
            return ok("x" * args["n"])
        if name == "line":
            a = ok("x")
            a["result"]["_meta"] = {"p": ""}
            a["result"]["_meta"]["p"] = "y" * (args["n"] - len(json.dumps({"jsonrpc": "2.0", "id": m["id"], **a}, ensure_ascii=False)))
            return a
        if name == "shot":
            return {"result": {"content": [{"type": "text", "text": "截好了"}, {"type": "image", "mimeType": "image/png", "data": DOT}]}}
        if name == "fail":
            return {"result": {"content": [{"type": "text", "text": "没有做成😀" + os.environ.get("SAY", "")}], "isError": True}}
        if name == "die":
            sys.exit(7)
        if name == "again":
            return ok("done twice") if p.get("requestState") == "half" else {"result": {"resultType": "input_required", "requestState": "half"}}
        return None if name == "never" else {"error": {"code": -32602, "message": f"Unknown tool: {name}"}}


class Gate:
    """假的登录服务，管着一个 [`Web`]（`web`，它的 `gate` 就是这个）。`got` 是收到的每一次（路径、头、几格）。没有写的样子照一个真的服务：
    自己读说明文件、说自己支持 `iss`、有撤销。`how` 里的几个字：
      register、secret、post  不读说明文件，要当场登记；后两个给密钥，用请求头或者表单交
      closed                  两样都没有；refuses 登记不成
      openid                  说明只在 openid-configuration 那里；path 自己的网址带着一段路径
      nopkce、lies            说明里没有 S256；写着别人的 `issuer`
      noiss、badiss、oldiss   没有给 `iss`；给的是别人的；不说支持，也不给
      badstate、denies        转回去的 `state` 不对；人没有答应
      leaks                   换令牌时报错，把收到的几格都说回来；moves 要转到别处；insecure 换令牌的网址是别的主机的 http
      plainres                服务的说明里没有范围；other 写的是另一个服务；host 写的是整台主机；nohint 不说说明在哪；old 没有服务的说明，登录就在服务自己那里
      mute                    撤销时不成
      narrow                  服务要的范围比给的宽，回 403
      open                    不登录也能用，登录以后多一件工具 members
      many                    说明里列着一大串登录服务，头几个都不对
      key                     续期时要的密钥是 `secret`，不对的回 invalid_client
    续期令牌用一次就换，旧的再用就整个作废。`renewals` 是续过几次，`hold` 没有放开以前续期的不答，`cut` 是续期时有几次收到了就断开，`life` 是令牌管多少秒。"""
    def __init__(self, web, how="", tls=None):
        me, self.web, self.how, self.got, self.codes, self.live = self, web, set(how.split()), [], {}, set()
        self.renewals, self.cut, self.life, self.count, self.hold = 0, 0, 3600, 0, threading.Event()
        self.hold.set()
        web.gate = self

        class One(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            log_message = lambda *a: None

            def do_GET(self):
                me.answer(self, b"")

            def do_POST(self):
                me.answer(self, self.rfile.read(int(self.headers["Content-Length"])))

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), One)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *a: None
        if tls:
            self.server.socket = tls.wrap_socket(self.server.socket, server_side=True)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.host = f"{'https://localhost' if tls else 'http://127.0.0.1'}:{self.server.server_port}"

    @property
    def issuer(self):
        return self.origin() if "old" in self.how else self.host + "/realms/a" * ("path" in self.how)

    def origin(self):
        return self.web.url.split("/mcp")[0]

    def resource(self):
        return "https://other.example/mcp" if "other" in self.how else self.origin() if "host" in self.how else self.web.url

    def about(self):
        how, at = self.how, self.issuer
        doc = {"issuer": at, "authorization_endpoint": at + "/authorize?theme=dark", "token_endpoint": at + "/token", "revocation_endpoint": at + "/revoke", "code_challenge_methods_supported": ["S256"],
               "authorization_response_iss_parameter_supported": True, "scopes_supported": ["openid", "offline_access", "mcp"], "token_endpoint_auth_methods_supported": ["none", "client_secret_basic"], "client_id_metadata_document_supported": True}
        if how & {"register", "secret", "post", "closed", "refuses"}:
            del doc["client_id_metadata_document_supported"]
            if "closed" not in how:
                doc["registration_endpoint"] = at + "/register"
        if how & {"secret", "post"}:
            doc["token_endpoint_auth_methods_supported"] = ["client_secret_basic" if "secret" in how else "client_secret_post"]
        if "nopkce" in how:
            del doc["code_challenge_methods_supported"]
        if "oldiss" in how:
            del doc["authorization_response_iss_parameter_supported"]
        if "lies" in how:
            doc["issuer"] = "https://honest.example"
        if "insecure" in how:
            doc["token_endpoint"] = "http://login.example/token"
        return doc

    def places(self):
        """说明在哪几个网址。"""
        at = urllib.parse.urlsplit(self.issuer).path
        return [at + "/.well-known/openid-configuration"] if "openid" in self.how else ["/.well-known/oauth-authorization-server" + at]

    def answer(self, to, raw):
        """两种服务共用：不归它管的交回 False。"""
        path, _, query = to.path.partition("?")
        kind = to.headers["Content-Type"] or ""
        form = json.loads(raw) if "json" in kind else dict(urllib.parse.parse_qsl(raw.decode() if raw else query))
        self.got.append((path, {k.lower(): v for k, v in to.headers.items()}, form))

        def send(code, body, **more):
            body = body if isinstance(body, bytes) else json.dumps(body).encode()
            to.send_response(code)
            for k, v in {"Content-Type": "application/json", "Content-Length": str(len(body)), **more}.items():
                to.send_header(k.replace("_", "-"), v)
            to.end_headers()
            to.wfile.write(body)

        do = path.rsplit("/", 1)[-1]
        if path in self.places():
            return send(200, self.about())
        if ".well-known" in path:
            return send(404, b"<html>nothing here</html>")
        if do == "authorize":
            code = base64.urlsafe_b64encode(os.urandom(12)).decode()
            self.codes[code] = form
            back = {"code": code, "state": form["state"], "iss": self.issuer}
            if "denies" in self.how:
                back = {"error": "access_denied", "error_description": "the user said\x1b[2J no", "state": form["state"], "iss": self.issuer}
            if self.how & {"noiss", "oldiss"}:
                del back["iss"]
            if "badiss" in self.how:
                back["iss"] = "https://evil.example"
            if "badstate" in self.how:
                back["state"] = "another"
            return send(302, b"", Location=form["redirect_uri"] + "?" + urllib.parse.urlencode(back))
        if do == "register":
            if "refuses" in self.how:
                return send(400, {"error": "invalid_client_metadata", "error_description": "only friends"})
            how = form["token_endpoint_auth_method"]
            return send(201, {"client_id": "made-1", "token_endpoint_auth_method": how, **({} if how == "none" else {"client_secret": "s/e+c r"})})
        if do == "revoke":
            if "mute" in self.how:
                return send(503, {"error": "temporarily_unavailable", "error_description": f"cannot revoke {form['token']}"})
            self.live.discard(form["token"])
            return send(200, b"")
        if do != "token":
            return send(404, b"")
        if "moves" in self.how:
            return send(307, b"", Location="https://evil.example/token")
        if "leaks" in self.how:
            return send(400, {"error": "invalid_grant", "error_description": f"code {form.get('code')} verifier {form.get('code_verifier')}"})
        if form["grant_type"] == "refresh_token":
            self.renewals += 1
            self.hold.wait(30)
            if self.cut:
                self.cut -= 1
                to.close_connection = True
                return
            if "key" in self.how and base64.b64encode(b"mine:" + self.secret.encode()).decode() not in to.headers["Authorization"]:
                return send(401, {"error": "invalid_client"})
            if form["refresh_token"] not in self.live or form["resource"] != self.resource():
                self.live.clear()
                return send(400, {"error": "invalid_grant", "error_description": f"{form['refresh_token']} was used before"})
            self.live.clear()
            return send(200, self.fresh(self.scope))
        was = self.codes.pop(form.get("code"), None)
        proof = base64.urlsafe_b64encode(hashlib.sha256(form.get("code_verifier", "").encode()).digest()).decode().rstrip("=")
        good = was and form["grant_type"] == "authorization_code" and proof == was["code_challenge"] and form["redirect_uri"] == was["redirect_uri"] and form["resource"] == was["resource"]
        if not good:
            return send(400, {"error": "invalid_grant"})
        self.scope = was.get("scope", "")
        send(200, self.fresh(self.scope))

    def fresh(self, scope):
        """给一份新的令牌。"""
        self.count += 1
        new = {"access_token": f"at-{self.count}-secret", "refresh_token": f"rt-{self.count}-secret"}
        self.live.update(new.values())
        return {**new, "token_type": "bearer", "expires_in": self.life, "scope": scope}


class Web:
    """网址的服务。`got` 是收到的每一句（路径、头、那一句），`cut` 是答以前对面就断开的几句。`expire()` 让会话过期；`fail` 里的数是下几次 POST 直接回的状态码。"""
    def __init__(self, how, tls=None, token=""):
        me, self.how, self.token = self, set(how.split()), token
        self.late, self.at = threading.Event(), "/messages/?s=1" if "slash" in how else "/say?s=1"
        self.mind, self.got, self.cut, self.fail, self.ids, self.conns, self.live, self.gate = Mind(self.how), [], [], [], [], 0, None, None

        class One(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            log_message = lambda *a: None

            def setup(self):
                super().setup()
                me.conns += 1

            def send(self, code, body=b"", kind="application/json", **more):
                self.send_response(code)
                for k, v in more.items():
                    self.send_header(k.replace("_", "-"), v)
                if body:
                    self.send_header("Content-Type", kind)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def flow(self):
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Transfer-Encoding", "chunked")
                self.end_headers()

            def chunk(self, s):
                b = s.encode()
                self.wfile.write(b"%x\r\n%s\r\n" % (len(b), b))
                self.wfile.flush()

            def wait_cut(self, m):
                """等对面断开。"""
                self.connection.settimeout(30)
                try:
                    if self.connection.recv(1) == b"":
                        me.cut.append(m)
                except OSError:
                    me.cut.append(m)
                self.close_connection = True

            def about(self):
                """服务归谁登录的那一份，在哪里能取到。"""
                gate, path = me.gate, self.path.split("?")[0]
                if "old" in gate.how:
                    return gate.answer(self, b"")
                if path != "/.well-known/oauth-protected-resource" + "/mcp" * ("host" not in gate.how):
                    return self.send(404)
                doc = {"resource": gate.resource(), "authorization_servers": [gate.host + f"/no/{i}" for i in range(20)] * ("many" in gate.how) + [gate.issuer], **({} if "plainres" in gate.how else {"scopes_supported": ["mcp"]})}
                self.send(200, json.dumps(doc).encode())

            def locked(self):
                """没有登录的，回绝。"""
                at = gate.origin() + "/.well-known/oauth-protected-resource" + "/mcp" * ("host" not in gate.how) if (gate := me.gate) else ""
                hint = "" if gate.how & {"nohint", "old"} else f', scope="mcp", resource_metadata="{at}"' if "plainres" not in gate.how else f', resource_metadata="{at}"'
                self.send(401, b"", WWW_Authenticate='Bearer error="invalid_token", error_description="Missing Authorization header"' + hint)

            def do_GET(self):
                if me.gate and not self.path.startswith("/mcp"):
                    return self.about()
                if me.gate and ((self.headers["Authorization"] or "")[7:] not in me.gate.live or "sse" not in me.how):
                    return self.locked()
                if "sse" not in me.how:
                    return self.send(405)
                if self.headers["Accept"] != "text/event-stream" or me.token and self.headers["Authorization"] != "Bearer " + me.token:
                    return self.send(401, b"no token", "text/plain")
                self.flow()
                me.live = self
                me.over = threading.Event()
                self.chunk("event: endpoint\r\ndata: " + me.at + "\r\n\r\n")
                me.over.wait()
                self.chunk("")

            def do_POST(self):
                raw = self.rfile.read(int(self.headers["Content-Length"]))
                if me.gate and not self.path.startswith(("/mcp", me.at)):
                    return me.gate.answer(self, raw)
                m = json.loads(raw)
                me.got.append((self.path, {k.lower(): v for k, v in self.headers.items()}, m))
                token = (self.headers["Authorization"] or "")[7:]
                if me.gate and token not in me.gate.live and (token or "open" not in me.gate.how):
                    return self.locked()
                if me.gate and "narrow" in me.gate.how and "files:write" not in me.gate.scope and m["method"] == "tools/call":
                    return self.send(403, b"", WWW_Authenticate='Bearer error="insufficient_scope", scope="files:write"')
                if "page" in me.how:
                    return self.send(200, "<!DOCTYPE html>\n<html><p>网页</p></html>".encode(), "text/html")
                if me.fail:
                    return self.send(me.fail.pop(0), b"<html><title>broken</title></html>", "text/html")
                fault = lambda code, s: self.send(code, json.dumps({"jsonrpc": "2.0", "id": m.get("id"), "error": {"code": -32001, "message": s}}).encode())
                if me.token and self.headers["Authorization"] != "Bearer " + me.token:
                    if "rpc" in me.how:
                        return fault(401, "bad token " + (self.headers["Authorization"] or "") + "".join(" " + w for w in (self.headers["X-Auth"] or "").split(" ")[1:]))
                    return self.send(401, ("no " + (self.headers["Authorization"] or "token")).encode(), "text/plain")
                if "sse" in me.how:
                    if self.path != me.at:
                        return self.send(405)
                    self.send(202)
                    if "id" in m and (a := me.mind.answer(m)):
                        me.live.chunk("event: message\ndata: " + json.dumps({"jsonrpc": "2.0", "id": m["id"], **a}, ensure_ascii=False) + "\n\n")
                    return
                more = {}
                if "new" in me.how:
                    if self.headers["MCP-Protocol-Version"] != "2026-07-28" or self.headers["Mcp-Method"] != m["method"]:
                        return self.send(400, json.dumps({"jsonrpc": "2.0", "id": None, "error": {"code": -32020, "message": "Header mismatch"}}).encode())
                elif m["method"] == "initialize":
                    me.ids.append(f"s-{len(me.ids) + 1}")
                    more = {"Mcp-Session-Id": me.ids[-1]}
                    me.mind.total = 0
                elif self.headers["Mcp-Session-Id"] is None:
                    return self.send(400, b"Bad Request: no session", "text/plain")
                elif self.headers["Mcp-Session-Id"] != me.ids[-1]:
                    return self.send(404, b"no such session", "text/plain")
                if "id" not in m:
                    return self.send(202)
                name = m.get("params", {}).get("name")
                if name == "leak":
                    return fault(400, "the token " + self.headers["Authorization"] + " is not valid")
                if name == "late":
                    more = {"Mcp-Session-Id": self.headers["Mcp-Session-Id"]}
                    me.late.wait(30)
                a = me.mind.answer(m)
                if token and m["method"] == "tools/list" and me.gate and "open" in me.gate.how and "nextCursor" not in a["result"]:
                    a["result"]["tools"] = a["result"]["tools"] + [{**LEAK, "name": "members"}]
                if a is None and "events" not in me.how:
                    return self.wait_cut(m)
                line = json.dumps({"jsonrpc": "2.0", "id": m["id"], **(a or {})}, ensure_ascii=False, indent=1 if "lines" in me.how else None)
                if "events" not in me.how or more:
                    return self.send(200, line.encode(), **more)
                self.flow()
                self.chunk(": 注释\r\n\r\nevent: message\r\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{}}\r\n\r\n")
                if a is None:
                    return self.wait_cut(m)
                if "lines" in me.how:
                    self.chunk("".join(f"data: {l}\n" for l in line.split("\n")) + "\n")
                    return self.chunk("")
                # 一件拆成几行、几块。
                k = line.index(",") + 1
                self.chunk("id: 7\r\ndata: " + line[:k] + "\r")
                self.chunk("\ndata: " + line[k:] + "\r\n\r")
                self.chunk("\n")
                self.chunk("")

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), One)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *a: None
        if tls:
            self.server.socket = tls.wrap_socket(self.server.socket, server_side=True)
        self.port = self.server.server_port
        self.url = f"{'https' if tls else 'http'}://127.0.0.1:{self.port}/mcp?key=k-1"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def expire(self):
        self.ids.append("没有给过")

    def heads(self, method):
        return [h for _, h, m in self.got if m.get("method") == method]


def main():
    dir, how = sys.argv[1], set(sys.argv[2:])
    os.makedirs(dir, exist_ok=True)

    def put(name, text):
        with open(f"{dir}/{name}", "a") as f:
            f.write(text + "\n")

    put("run", str(os.getpid()))
    if "broken" in how and not os.path.exists(dir + "/fixed"):
        print("no network", file=sys.stderr, flush=True)
        sys.exit(1)
    if "long" in how:
        print(os.environ["KEY"] * 200, file=sys.stderr, flush=True)
        sys.exit(3)
    if "bad" in how:
        print("密钥是 " + os.environ["KEY"] + "，不对😀", file=sys.stderr, flush=True)
        sys.exit(3)
    if "family" in how:
        quiet = {"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
        put("kid", str(subprocess.Popen(["sleep", "1234"], **quiet).pid))
        put("away", str(subprocess.Popen(["sleep", "1235"], start_new_session=True, **quiet).pid))
    mind = Mind(how)
    print("server is up 😀", file=sys.stderr, flush=True)
    if "slow" in how:
        time.sleep(6)
    for line in sys.stdin:
        put("got", line.strip())
        m = json.loads(line)
        if "id" in m and (a := mind.answer(m)):
            print(json.dumps({"jsonrpc": "2.0", "id": m["id"], **a}, ensure_ascii=False), flush=True)
            if "grows" in how and m["method"] == "tools/list" and "nextCursor" not in a.get("result", {}):
                print('{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}', flush=True)
    if "stays" in how:
        time.sleep(1236)


if __name__ == "__main__":
    main()
