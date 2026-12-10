"""假模型另认一句话：回一次 `ask_user`（2026-11-28 帮手六十二；`tools/order.py` 第 ⑰ 段、`bench/coldpath.py` 的 `ask` 用）。

    import fake_ask; fake_ask.install()

装上以后，这个进程里的假服务器（`fake_model.py`）收到最后一条是用户说的 [`ASK`] 的请求时，回一次 `ask_user` 调用（问题同
`crates/lm2/tests/pty/drawer.rs`）；别的请求（连同答完以后带着结果的那一次）照旧。只改这个进程里的 `fake_model._stream`，
不改 `fake_model.py`，别的量具不受影响。
"""

import json

import fake_model

ASK = "挑个颜色"
QUESTION = "用哪种颜色？"
ARGUMENTS = {"questions": [{"question": QUESTION, "header": "颜色", "options": [{"label": "紫色"}, {"label": "绿色"}]}]}


def install():
    """装上（装过的不再装）。"""
    plain = fake_model._stream
    if getattr(plain, "asks", False):
        return

    def stream(request=b""):
        if fake_model._last_said(request, ASK):
            events = fake_model._call("ask_user", ARGUMENTS)
            body = "".join(f"data: {json.dumps(event, ensure_ascii=False)}\n\n" for event in events)
            return (body + "data: [DONE]\n\n").encode()
        return plain(request)

    stream.asks = True
    fake_model._stream = stream
