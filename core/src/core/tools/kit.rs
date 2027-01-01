//! 宿主自己的工具：登记，开始一次调用，等它的结果。只给 [`crate::Agent`] 用，没有打开特性 `agent` 的不编。
//!
//! 处理的函数在开着 `Agent` 的那个线程里叫。当场答的、把 [`Call`] 交给别的线程以后再答的，走同一条路：结果放进一格，叫醒循环，会话照先后来取。
//! 会话不要了（打断、丢掉 `Agent`），那一格就没有了，[`Call::cancelled`] 看的就是它：不用另外通知，也不会有晚到的结果写错地方。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use super::shell::Capture;
use super::{Done, join, object, say};
use crate::base::{ev, json};
use crate::core::SessionId;

/// 一件工具写进请求的两截：名字和说明那两格；参数的 JSON Schema。
pub struct Def {
    pub head: Vec<u8>,
    pub schema: String,
}

/// 登记的一件：名字、说明、参数的 JSON Schema、处理的函数。
pub type Listed = (String, String, String, Box<dyn FnMut(Call)>);

/// 一次调用的结果：成了没有，给模型看的字。没有答的是 `None`。
type Slot = Mutex<Option<(bool, String)>>;

#[derive(Default)]
pub struct Kit {
    /// 照登记的先后，开着的时候不变：它们排在请求的最前面，变了缓存就断了。
    pub defs: Rc<[Def]>,
    tools: Vec<(String, Box<dyn FnMut(Call)>)>,
    /// 开始了、会话还没有取走结果的，照开始的先后。
    asked: Vec<(SessionId, Arc<Slot>)>,
}

/// 自带的几件。没有打开也不让出来：日志里只有名字，压缩、界面照名字认它们。
const OWN: [&str; 3] = ["shell", "view", "schedule_wakeup"];

impl Kit {
    /// 名字的写法照几家里最严的：OpenAI 的 chat 至多 64 个字符，别的至多 128 个。`type` 是 `object`，Anthropic 要求写着。
    pub fn new(all: Vec<Listed>) -> Result<Kit, String> {
        let (mut defs, mut tools) = (Vec::new(), Vec::<(String, _)>::new());
        for (name, about, mut schema, run) in all {
            if schema.trim().is_empty() {
                schema = r#"{"type":"object","properties":{}}"#.into();
            }
            let fits = (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            let typed = object(&schema).and_then(|s| s.child("type")).is_some_and(|t| t.as_str_raw() == Some("object"));
            let wrong = |what, why| Err(join(&[what, " \"", &name, "\"", why]));
            if !fits {
                return wrong("the tool name", " must be 1 to 64 ASCII letters, digits, _ or -");
            }
            if OWN.contains(&&*name) {
                return wrong("the tool name", " belongs to a built-in tool");
            }
            if tools.iter().any(|t| t.0 == name) {
                return wrong("two tools have the name", "");
            }
            // 字符串里直接换行、`\d` 少写一个反斜杠：自己读得懂，模型服务每一次都拒绝整个请求。
            if !json::legal(&schema) {
                return wrong("the parameters of the tool", " are not valid JSON");
            }
            if !typed {
                return wrong("the parameters of the tool", " must be a JSON Schema with \"type\": \"object\"");
            }
            let mut head = Vec::from("\"name\":");
            json::esc(&name, &mut head);
            head.extend_from_slice(b",\"description\":");
            json::esc(&about, &mut head);
            defs.push(Def { head, schema });
            tools.push((name, run));
        }
        Ok(Kit { defs: defs.into(), tools, asked: Vec::new() })
    }

    pub fn has(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.0 == name)
    }

    /// 会话 `chat` 有没有开始了、还没有取走结果的。
    pub fn waits(&self, chat: SessionId) -> bool {
        self.asked.iter().any(|a| a.0 == chat)
    }

    /// 开始一次调用。参数不是 JSON 对象的（`args` 是 `None`）不交给宿主，说一声就算答了。
    pub fn start(&mut self, chat: SessionId, name: &str, args: Option<String>) {
        let Some((_, run)) = self.tools.iter_mut().find(|t| t.0 == name) else { return };
        let slot = Arc::new(Slot::default());
        let mut call = Call { chat, args: args.unwrap_or_default(), slot: Arc::downgrade(&slot) };
        self.asked.push((chat, slot));
        if call.args.is_empty() {
            return call.answer(false, say(&["The arguments for \"", name, "\" are not a JSON object."]));
        }
        // 函数崩了，`call` 跟着丢掉，就算答了（见它的 `drop`）；别的会话、这一轮后面的照常。
        let _ = catch_unwind(AssertUnwindSafe(|| run(call)));
    }

    /// 会话 `chat` 最早开始的那一次：一次都没有的是 `None`，还没有答的是 `Some(None)`。取到了就拿掉；`stop` 是不等了，没有答的也拿掉。
    pub fn next(&mut self, chat: SessionId, stop: bool) -> Option<Option<Done>> {
        let k = self.asked.iter().position(|a| a.0 == chat)?;
        let got = self.asked[k].1.lock().unwrap_or_else(PoisonError::into_inner).take();
        if stop || got.is_some() {
            self.asked.remove(k);
        }
        // 太长的和命令的输出一样截。在这里截，不在答的那个线程里：至多多少字是会话这边的配置。
        Some(got.map(|(ok, text)| {
            let mut cap = Capture::new();
            cap.push(text.as_bytes(), &mut None);
            Done { ok, output: cap.body(), image: None }
        }))
    }
}

/// AI 调用了一次宿主的工具，见 [`Setup::tool`](crate::Setup::tool)。
///
/// 用 [`Call::reply`] 或者 [`Call::fail`] 回答，当场答、交给别的线程以后再答都可以，答了才接着往下走。没有答就丢掉的，算这次调用失败。
pub struct Call {
    chat: SessionId,
    args: String,
    slot: Weak<Slot>,
}

impl Call {
    /// 是哪个会话的。
    pub fn session(&self) -> SessionId {
        self.chat
    }

    /// 参数，一个 JSON 对象的原文。只保证是对象：模型不一定照登记的 JSON Schema 写。
    pub fn args(&self) -> &str {
        &self.args
    }

    /// 参数里叫 `name` 的一项：字符串的内容，别的种类（数、数组等）的 JSON 原文。没有写、写了 `null` 的是 `None`。
    pub fn arg(&self, name: &str) -> Option<String> {
        let (v, mut text) = (object(&self.args)?.child(name)?, String::new());
        if !v.unescape_into(&mut text) {
            text.push_str(v.0);
        }
        (!v.is_null()).then_some(text)
    }

    /// 不用做了：这一轮被打断，或者 `Agent` 已经丢掉。以后答的没有人看。
    pub fn cancelled(&self) -> bool {
        self.slot.strong_count() == 0
    }

    /// 做成了，`text` 是给 AI 看的结果。太长的只留头尾，同命令的输出（`tool.output_chars`）。
    pub fn reply(mut self, text: impl Into<String>) {
        self.answer(true, text.into());
    }

    /// 没有做成，`why` 告诉 AI 为什么。
    pub fn fail(mut self, why: impl Into<String>) {
        self.answer(false, why.into());
    }

    /// 只有头一次算数。
    fn answer(&mut self, ok: bool, text: String) {
        if let Some(slot) = std::mem::take(&mut self.slot).upgrade() {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((ok, text));
            ev::poke();
        }
    }
}

impl Drop for Call {
    /// 没有答就丢掉了：不说一声，会话会一直等下去。
    fn drop(&mut self) {
        let how = if std::thread::panicking() { "crashed" } else { "ended without a result" };
        self.answer(false, say(&["The tool ", how, ". The call may have been partly done."]));
    }
}
