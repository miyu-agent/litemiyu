"""假模型另认一句话：经命令改一次文件、再看一次（2026-12-14 CT-3d，替掉原来回一次 `ask_user` 的 `fake_ask.py`；`tools/order.py`
第 ⑰ 段、`bench/coldpath.py` 的 `patch` 用）。

    import fake_patch; fake_patch.install()

装上以后，这个进程里的假服务器（`fake_model.py`）这样回：
1. 最后一条是用户说的 [`SAY`]：回一次 `shell` 调用，跑 [`COMMAND`]（`litemiyu tool apply_patch` 从标准输入读补丁：新增一个
   中文、表情结尾的文件，同一个补丁里接着改它的一行，经会话的通道办、记一条内层调用），再印 [`MARK`]；
2. 最后一条是带着 [`MARK`] 的工具结果：回一次原生的 `view` 调用，看那个文件；
3. 别的（连同看完以后带着结果的那一次）照旧，回 `fake_model.ANSWER`。一共三次请求。
CT-3 起 `ask_user` 删了，原来那一段录的抽屉那一路也删了；这一段改录 CT-3 新加的通道、内层调用、补丁和 `view` 那几路。
只改这个进程里的 `fake_model._stream`，不改 `fake_model.py`，别的量具不受影响。
"""

import json

import fake_model

SAY = "改一下笔记再看看"
FILE = "笔记.txt"
MARK = "PATCHED-BENCH"
PATCH = f"""*** Begin Patch
*** Add File: {FILE}
+第一行：颜色 🎨
+第二行：紫色
+第三行：完 🙂
*** Update File: {FILE}
@@
 第一行：颜色 🎨
-第二行：紫色
+第二行：绿色 🌿
*** End Patch"""
COMMAND = f"\"$LITEMIYU_BIN\" tool apply_patch <<'PATCH'\n{PATCH}\nPATCH\necho {MARK}"
# 改好以后文件里的字（`coldpath.py`、`order.py` 核对补丁真的写成了）。
RESULT = "第一行：颜色 🎨\n第二行：绿色 🌿\n第三行：完 🙂\n"


def _last_tool(request, words):
    """这个请求的最后一条是不是带着 `words` 的工具结果。读不懂的请求不是。"""
    try:
        last = json.loads(request)["messages"][-1]
    except (ValueError, KeyError, IndexError, TypeError):
        return False
    return last.get("role") == "tool" and words in json.dumps(last.get("content"), ensure_ascii=False)


def install():
    """装上（装过的不再装）。"""
    plain = fake_model._stream
    if getattr(plain, "patches", False):
        return

    def stream(request=b""):
        if fake_model._last_said(request, SAY):
            events = fake_model._call("shell", {"command": COMMAND, "description": "bench"})
        elif _last_tool(request, MARK):
            events = fake_model._call("view", {"path": FILE})
        else:
            return plain(request)
        body = "".join(f"data: {json.dumps(event, ensure_ascii=False)}\n\n" for event in events)
        return (body + "data: [DONE]\n\n").encode()

    stream.patches = True
    fake_model._stream = stream
