//! JSON-RPC 2.0 的那一层（照 litemiyu `cli/acp/rpc.rs`）：标准输入上一行一条读进来，标准输出上一行一条写出去；规范的错误码；
//! 向编辑器发的请求等回答的那张表。
//!
//! 写标准输出的是一把锁：主线程回请求，各会话的线程报更新、回它办完的请求、向编辑器问权限，一行一行不会搅在一起。问编辑器的
//! 那一头在自己的线程上等（[`Rpc::ask`]）；主线程读到回答照编号交过去（[`Rpc::answered`]）。

use lm2_core::mpsc;
use lm2_core::turn::Cancel;
use lm2_ui::json::{Map, Value};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::pages::Pages;

/// 不是合法的 JSON。
pub const PARSE: i64 = -32700;
/// 不是一条请求；握手以前来了别的请求。
pub const INVALID_REQUEST: i64 = -32600;
/// 没有这个方法。
pub const NO_METHOD: i64 = -32601;
/// 参数不对，或者写了不支持的值。
pub const INVALID_PARAMS: i64 = -32602;
/// 办的时候出了错。
pub const INTERNAL: i64 = -32603;
/// 说的那个会话不在。
pub const NOT_FOUND: i64 = -32002;

/// 写一行用的那一块最多留多大（字节）：大过它的写完就放掉。
const KEPT_LINE: usize = 64 * 1024;

/// 读标准输入那条线程的栈：只读一行、交出去。
const STDIN_STACK: usize = 64 * 1024;

/// 主线程等的一样。
pub enum Event {
    /// 标准输入上读到的一行。
    Line(String),
    /// 标准输入读到头了：编辑器关了管道。
    Closed,
}

/// 另起一条线程读标准输入：一行交一次，读到头交 [`Event::Closed`]。起不来的当成读到头。
pub fn read_stdin(tx: mpsc::Sender<Event>) {
    let closed = tx.clone();
    let spawned = std::thread::Builder::new()
        .name("acp-stdin".into())
        .stack_size(STDIN_STACK)
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if tx.send(Event::Line(line)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Closed);
        });
    if spawned.is_err() {
        let _ = closed.send(Event::Closed);
    }
}

/// 照 `[(键, 值)]` 造一个对象。
pub fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut map = Map::new();
    for (k, v) in pairs {
        map.insert(k.to_owned(), v);
    }
    Value::Object(map)
}

/// 往对象里添一格（不是对象的不动）。
pub fn put(value: &mut Value, key: &str, item: Value) {
    if let Some(map) = value.as_object_mut() {
        map.insert(key.to_owned(), item);
    }
}

/// 问了编辑器、还没等到回答的一个请求：编号、哪个会话问的、问的是什么、交回答的那一头。
struct Waiting {
    id: u64,
    session: String,
    method: &'static str,
    back: mpsc::Sender<Value>,
    /// 已经发过 `$/cancel_request` 了（[`Rpc::stop_session`]），放下时不再发。
    told: bool,
}

/// 标准输出和等回答的那张表，几条线程共用。
pub struct Rpc {
    /// 标准输出，和写一行用的那一块（一直用同一块：重放几万条时不一条一条地分配、放掉，PG-1 量到放掉的那几页又被要回来）。
    out: Mutex<(Box<dyn Write + Send>, String)>,
    next: AtomicU64,
    waiting: Mutex<Vec<Waiting>>,
    /// 建了每轮起点小表的会话（PG-1，`pages.rs`）：取一段、列你说的话照它办，带 `replay` 打开的现场更新照它带轮号。
    pages: Mutex<Vec<(String, Arc<Pages>)>>,
}

impl Rpc {
    pub fn new() -> Rpc {
        Rpc::writing_to(Box::new(std::io::stdout()))
    }

    /// 写到 `out` 的（测试看写出去的先后用；`wire.rs` 的测试也用）。
    pub(super) fn writing_to(out: Box<dyn Write + Send>) -> Rpc {
        Rpc {
            out: Mutex::new((out, String::new())),
            next: AtomicU64::new(0),
            waiting: Mutex::new(Vec::new()),
            pages: Mutex::new(Vec::new()),
        }
    }

    /// 写一行、冲掉（那头关了的不崩）。在锁里照同一块写好再写出去；特别长的一行写完放掉那一块，不留着。
    fn line(&self, value: &Value) {
        let mut guard = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        let (out, text) = &mut *guard;
        text.clear();
        lm2_ui::json::write_into(value, text);
        text.push('\n');
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
        if text.capacity() > KEPT_LINE {
            *text = String::new();
        }
    }

    /// 回一个请求：成了。
    pub fn result(&self, id: &Value, result: Value) {
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("id", id.clone()),
            ("result", result),
        ]));
    }

    /// 回一个请求：没成。`data` 有的带上。
    pub fn error(&self, id: &Value, code: i64, message: &str, data: Option<Value>) {
        let mut error = obj([("code", code.into()), ("message", message.into())]);
        if let Some(data) = data {
            put(&mut error, "data", data);
        }
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("id", id.clone()),
            ("error", error),
        ]));
    }

    /// 一个会话的一条更新（`session/update`，通知）。带 `replay` 打开的会话的带上这一轮的轮号（PG-1）。
    pub fn update(&self, session: &str, mut update: Value) {
        if let Some(pages) = self.pages(session) {
            pages.tag_live(&mut update);
        }
        let params = obj([("sessionId", session.into()), ("update", update)]);
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("method", "session/update".into()),
            ("params", params),
        ]));
    }

    /// 会话 `session` 的每轮起点小表（没建的是 `None`）。
    pub fn pages(&self, session: &str) -> Option<Arc<Pages>> {
        let pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let found = pages.iter().find(|(id, _)| id == session);
        found.map(|(_, p)| Arc::clone(p))
    }

    /// 换上（`None` 是放掉）会话 `session` 的每轮起点小表：会话关掉、歇下时放掉。
    pub fn set_pages(&self, session: &str, table: Option<Arc<Pages>>) {
        let mut pages = self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        pages.retain(|(id, _)| id != session);
        if let Some(table) = table {
            pages.push((session.to_owned(), table));
        }
    }

    /// 替会话 `session` 向编辑器发一个请求，交回等它回答的那一头：回答的整条消息（`result` 或 `error`）；会话关了、取消了、
    /// 程序在退出的，那一头断开（[`Rpc::drop_session`]）。
    pub fn ask(&self, session: &str, method: &'static str, params: Value) -> mpsc::Receiver<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (back, answer) = mpsc::channel();
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Waiting {
                id,
                session: session.to_owned(),
                method,
                back,
                told: false,
            });
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("id", id.into()),
            ("method", method.into()),
            ("params", params),
        ]));
        answer
    }

    /// 编辑器回了我们问的一个请求：交给等着的那一头。认不得的编号（取消以后才到的）不理。
    pub fn answered(&self, id: &Value, message: Value) {
        let Some(id) = id.as_u64() else {
            return;
        };
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = waiting.iter().position(|w| w.id == id) {
            let w = waiting.remove(at);
            let _ = w.back.send(message);
        }
    }

    /// 会话 `session` 问着、还没等到回答的都不要了（取消、关掉）：等着的那一头断开，照没答办。开着的表单（`elicitation/create`）
    /// 另发 `$/cancel_request` 告诉编辑器收起来（规范的「取消」一节：取消可以往下传给还没回的请求）。以前还有权限确认
    /// （`session/request_permission`，编辑器发 `session/cancel` 时自己回 `cancelled`，不用发），2026-12-05 随要人确认的那一套
    /// 去掉了（RM-1）。
    pub fn drop_session(&self, session: &str) {
        self.drop_where(
            |w| w.session == session,
            |w| w.method == "elicitation/create",
        );
    }

    /// 停下会话 `session` 在答的那一句（`cancel`）并放下它问着的（编辑器发了 `session/cancel`、关会话）。先后要紧
    /// （AF-1，2026-12-07 帮手一百四十六）：开着的表单先发 `$/cancel_request`，再取消。会话线程等表单时每 `POLL` 看一次取消，
    /// 看到了就收尾、回 `session/prompt`；以前先取消、后发通知，机器忙时主线程在两步之间被挤开，编辑器先收到这一句答完、后收到
    /// 收表单（偶尔还收不到）。等着的那一头仍连着，直到取消以后才断开（断开在前的话会话线程照「没答」接着跑一步）。
    pub fn stop_session(&self, session: &str, cancel: Option<&Cancel>) {
        let mut told = Vec::new();
        for w in self
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter_mut()
        {
            if w.session == session && w.method == "elicitation/create" && !w.told {
                w.told = true;
                told.push(w.id);
            }
        }
        for id in told {
            self.withdrawn(id);
        }
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
        self.drop_session(session);
    }

    /// 放下 `gone` 认的那几个，其中 `tell` 认的发 `$/cancel_request`（[`Rpc::stop_session`] 已经发过的不再发）。
    fn drop_where(&self, gone: impl Fn(&Waiting) -> bool, tell: impl Fn(&Waiting) -> bool) {
        let mut dropped = Vec::new();
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|w| {
                let keep = !gone(w);
                if !keep && tell(w) && !w.told {
                    dropped.push(w.id);
                }
                keep
            });
        for id in dropped {
            self.withdrawn(id);
        }
    }

    /// 告诉编辑器我们问的 `id` 不要了（`$/cancel_request`，通知）。
    fn withdrawn(&self, id: u64) {
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("method", "$/cancel_request".into()),
            ("params", obj([("requestId", id.into())])),
        ]));
    }

    /// 都不要了（程序在退出）。
    pub fn drop_all(&self) {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use lm2_core::mpsc;
    use lm2_core::turn::Cancel;
    use lm2_ui::json::{Value, from_str};
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::{Rpc, obj};

    /// 记下写出去的每一行，和写的那一刻取消是不是已经看得到（会话线程看得到取消就会收尾、回 `session/prompt`）。
    struct Seen {
        cancel: Cancel,
        lines: Arc<Mutex<Vec<(Value, bool)>>>,
    }

    impl Write for Seen {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let line = from_str(String::from_utf8_lossy(bytes).trim()).expect("一行一条 JSON");
            let cancelled = self.cancel.is_cancelled();
            self.lines.lock().expect("测试的锁").push((line, cancelled));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_open_form_is_withdrawn_before_the_turn_can_see_the_cancel() {
        let cancel = Cancel::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let rpc = Rpc::writing_to(Box::new(Seen {
            cancel: cancel.clone(),
            lines: Arc::clone(&seen),
        }));
        let form = || obj([("message", "叫什么名字？🙂".into())]);
        let mine = rpc.ask("会话一", "elicitation/create", form());
        let other = rpc.ask("会话二🙂", "elicitation/create", form());
        rpc.stop_session("会话一", Some(&cancel));
        assert!(cancel.is_cancelled());
        // 这一个会话问着的断开了，别的会话的还连着。
        assert!(matches!(
            mine.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
        assert!(matches!(other.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let lines = seen.lock().expect("测试的锁");
        let withdrawn: Vec<&(Value, bool)> = lines
            .iter()
            .filter(|(line, _)| line["method"] == "$/cancel_request")
            .collect();
        assert_eq!(withdrawn.len(), 1, "{lines:?}");
        let (line, cancelled) = withdrawn[0];
        assert_eq!(line["params"]["requestId"], 1, "{line}");
        assert!(line.get("id").is_none(), "是通知：{line}");
        assert!(!cancelled, "收表单的通知要在取消看得到以前写出去：{line}");
        drop(lines);
        // 再放下一次（关会话时还会放）不重发：两次提问加一条通知。
        rpc.drop_session("会话一");
        assert_eq!(seen.lock().expect("测试的锁").len(), 3);
    }
}
