//! JSON-RPC 2.0 的那一层（照 litemiyu `cli/acp/rpc.rs`）：标准输入上一行一条读进来，标准输出上一行一条写出去；规范的错误码。
//!
//! 写标准输出的是一把锁：主线程回请求，各会话的线程报更新、回它办完的请求，一行一行不会搅在一起。以前还向编辑器发请求、等它
//! 回答（问权限、问人的表单），2026-12-05、2026-12-14 先后去掉了（RM-1、CT-3b）。

use lm2_core::mpsc;
use lm2_ui::json::{Map, Value};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex, PoisonError};

use super::pages::Pages;
#[cfg(target_os = "android")]
use super::pages::resumed::Kit;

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

/// 标准输出，几条线程共用。
pub struct Rpc {
    /// 标准输出，和写一行用的那一块（一直用同一块：重放几万条时不一条一条地分配、放掉，PG-1 量到放掉的那几页又被要回来）。
    out: Mutex<(Box<dyn Write + Send>, String)>,
    /// 建了每轮起点小表的会话（PG-1，`pages.rs`）：取一段、列你说的话照它办，带 `replay` 打开的现场更新照它带轮号。
    pages: Mutex<Vec<(String, Arc<Pages>)>>,
    /// 照 Android 的读法重放一段要的（`pages/resumed.rs`），同每轮起点小表一起放（2026-12-10 帮手一百三十八）。
    #[cfg(target_os = "android")]
    kits: Mutex<Vec<(String, Arc<Kit>)>>,
}

impl Rpc {
    pub fn new() -> Rpc {
        Rpc::writing_to(Box::new(std::io::stdout()))
    }

    /// 写到 `out` 的（测试看写出去的先后用；`wire.rs` 的测试也用）。
    pub(super) fn writing_to(out: Box<dyn Write + Send>) -> Rpc {
        Rpc {
            out: Mutex::new((out, String::new())),
            pages: Mutex::new(Vec::new()),
            #[cfg(target_os = "android")]
            kits: Mutex::new(Vec::new()),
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
        // Android 上 `usage_update` 的 `_meta.litemiyu.turn` 本来是这一轮的明细（约定「用量明细」），不带轮号（2026-12-10
        // 帮手一百三十八）。
        #[cfg(target_os = "android")]
        let pages = (self.pages(session))
            .filter(|_| update["sessionUpdate"].as_str() != Some("usage_update"));
        #[cfg(not(target_os = "android"))]
        let pages = self.pages(session);
        if let Some(pages) = pages {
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
        #[cfg(target_os = "android")]
        if table.is_none() {
            self.set_kit(session, None);
        }
        if let Some(table) = table {
            pages.push((session.to_owned(), table));
        }
    }

    /// 会话 `session` 照 Android 的读法重放一段要的（没记的是 `None`）。
    #[cfg(target_os = "android")]
    pub fn kit(&self, session: &str) -> Option<Arc<Kit>> {
        let kits = self.kits.lock().unwrap_or_else(PoisonError::into_inner);
        let found = kits.iter().find(|(id, _)| id == session);
        found.map(|(_, k)| Arc::clone(k))
    }

    /// 换上（`None` 是放掉）会话 `session` 的 `Kit`。
    #[cfg(target_os = "android")]
    pub fn set_kit(&self, session: &str, kit: Option<Arc<Kit>>) {
        let mut kits = self.kits.lock().unwrap_or_else(PoisonError::into_inner);
        kits.retain(|(id, _)| id != session);
        if let Some(kit) = kit {
            kits.push((session.to_owned(), kit));
        }
    }

    /// 发一条扩展通知（`_litemiyu/…`，只在 Android 上，`live.rs`、`session/woken.rs`）。
    #[cfg(target_os = "android")]
    pub fn notify(&self, method: &str, params: Value) {
        self.line(&obj([
            ("jsonrpc", "2.0".into()),
            ("method", method.into()),
            ("params", params),
        ]));
    }
}
