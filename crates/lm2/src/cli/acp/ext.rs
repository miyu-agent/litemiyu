//! 设置扩展（2026-12-03 帮手五，约定「LiteMiyu 的 ACP 扩展方法：设置」第 1 版）：`_litemiyu/…` 开头的请求，手机应用经它们配
//! 供应商、默认模型、一般的设置、提示词。不属于任何会话，握手以后随时能调；写进配置以后下一个新会话生效。
//!
//! 只有 Android 的程序编它（`mod.rs` 里 `cfg(target_os = "android")`，2026-12-03 帮手十一）：桌面的 ACP 不声明、不认这组方法。
//! 这里是薄壳：哪几个当场回、哪几个放到别的线程上，`$/cancel_request` 照编号叫停，把回答写到标准输出上。拆参数、拼回答、
//! 错误码都在 [`lm2_ui::remote::wire`]，规则在门面 [`lm2_ui::remote`]（和终端的设置界面是同一份代码），那两层由 `lm2-ui` 在
//! 本机的单元测试守着；这一层由手机应用那边换核心时在模拟器里的走查守着。密钥的值只进不出。

use std::sync::{Arc, Mutex, PoisonError};

use lm2_core::setup::Paths;
use lm2_core::turn::Cancel;
use lm2_ui::json::Value;
use lm2_ui::remote::Remote;
use lm2_ui::remote::wire::{self, Answer, Kind};

use super::rpc;
use super::session::Ctx;

pub use wire::PREFIX;

/// 联网的方法在自己的线程上办：栈 512 KiB（连 HTTPS、边读边解析，同会话线程）。
const STACK: usize = 512 * 1024;

/// 在别的线程上办着的请求：编号和叫停它的那一头（`$/cancel_request` 照编号找）。
#[derive(Clone, Default)]
pub struct Running(Arc<Mutex<Vec<(Value, Cancel)>>>);

impl Running {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Value, Cancel)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 编辑器要取消编号是 `id` 的请求：是在办着的设置扩展请求的叫停它，交回真；不是的交回假（照会话的办）。
    pub fn cancel(&self, id: &Value) -> bool {
        let running = self.lock();
        let Some((_, cancel)) = running.iter().find(|(one, _)| one == id) else {
            return false;
        };
        cancel.cancel();
        true
    }
}

/// 编辑预设写成了配置以后，会话正在用的预设（照会话的 `meta.json`）是动到的那几个的，告诉应用它这一刻的样子（帮手一百二十五）。
pub const PRESET_STATE: &str = "_litemiyu/session/preset/state";

/// 办一个 `_litemiyu/…` 请求：不联网的当场回，联网的起一条线程、办完由它回。认不得的回「没有这个方法」。交回编辑预设写成了的
/// 那几个预设名（[`wire::touched`]；别的、联网的、没写的是空的）。
pub fn request(
    ctx: &Arc<Ctx>,
    running: &Running,
    method: &str,
    id: &Value,
    params: &Value,
) -> Vec<String> {
    let name = &method[PREFIX.len()..];
    match wire::kind(name) {
        None => ctx.rpc.error(id, rpc::NO_METHOD, "Method not found", None),
        Some(Kind::AtOnce) => {
            let answer = run(ctx, name, params, &Cancel::new());
            let touched = wire::touched(name, params, &answer);
            reply(ctx, id, answer);
            return touched;
        }
        Some(Kind::Networked) => spawn(ctx, running, name, id, params),
    }
    Vec::new()
}

/// 只在 Android 上有的扩展方法（预设和 MCP、会话里换预设、改名这一类、设置扩展）认不认得（2026-12-10 帮手一百三十八从 `mod.rs`
/// 挪来腾行数，分派的先后同原来）。
pub(super) fn android(method: &str) -> bool {
    super::general::handles(method)
        || method == super::session::preset::METHOD
        || method.starts_with(super::rename::PREFIX)
        || method.starts_with(PREFIX)
}

impl super::Server {
    /// 办一个只在 Android 上有的扩展方法（[`android`] 认得的）。
    pub(super) fn android_request(&mut self, method: &str, id: &Value, params: &Value) {
        match method {
            m if super::general::handles(m) => super::general::request(&self.ctx, m, id, params),
            super::session::preset::METHOD => self.preset_switch(id, params),
            m if m.starts_with(super::rename::PREFIX) => self.session_ext(m, id, params),
            m => self.ext_request(m, id, params),
        }
    }

    /// `$/cancel_request` 取消的是设置扩展在别的线程上办着的请求的：办了交回真。
    pub(super) fn android_cancel(&mut self, params: &Value) -> bool {
        self.ext.cancel(&params["requestId"])
    }

    /// 办一个 `_litemiyu/…` 请求（[`request`]）；编辑预设写成了的，这条连接上开着的会话（醒着、歇下的）正在用动到的那几个预设的，
    /// 回答以后各发一条 [`PRESET_STATE`]：`{"sessionId", "preset": {"id", "name", "state"}}`（同开会话的回答里那一格）。照终端：
    /// 设置页存了以后侧边栏那一行跟着写「已改动」「已删除」，会话照旧用它开时的那一份。应急模式不说。
    pub(super) fn ext_request(&mut self, method: &str, id: &Value, params: &Value) {
        let touched = request(&self.ctx, &self.ext, method, id, params);
        if touched.is_empty() {
            return;
        }
        let (Ok(paths), Some(words)) = (Paths::from_env(), self.ctx.usage.as_deref()) else {
            return;
        };
        for handle in &self.sessions {
            let Ok((meta, _)) = lm2_core::store::view(&paths.data, &handle.id, 0) else {
                continue;
            };
            if !touched.iter().any(|name| name == meta.preset.name()) {
                continue;
            }
            if let Some(preset) = lm2_ui::remote::preset::shown(words, &paths, &meta.preset) {
                let note = rpc::obj([("sessionId", handle.id.as_str().into()), ("preset", preset)]);
                self.ctx.rpc.notify(PRESET_STATE, note);
            }
        }
    }
}

/// 起一条线程办联网的 `name`：办着的记进 `running`（取消照它找），办完回、从里面去掉。主线程接着读标准输入。
fn spawn(ctx: &Arc<Ctx>, running: &Running, name: &str, id: &Value, params: &Value) {
    let cancel = Cancel::new();
    running.lock().push((id.clone(), cancel.clone()));
    let (ctx2, running2, id2) = (Arc::clone(ctx), running.clone(), id.clone());
    let (name, params) = (name.to_string(), params.clone());
    let spawned = std::thread::Builder::new()
        .name("acp-settings".into())
        .stack_size(STACK)
        .spawn(move || {
            let answer = run(&ctx2, &name, &params, &cancel);
            running2.lock().retain(|(one, _)| *one != id2);
            reply(&ctx2, &id2, answer);
        });
    if let Err(error) = spawned {
        running.lock().retain(|(one, _)| one != id);
        reply(ctx, id, wire::internal(&error.to_string()));
    }
}

/// 照这一刻的数据目录、界面语言开门面，办 `name`。开不了的（读不了数据目录）回 `-32603`。
fn run(ctx: &Ctx, name: &str, params: &Value, cancel: &Cancel) -> Answer {
    match Paths::from_env().and_then(|paths| Remote::open(paths, ctx.words.code())) {
        Ok(remote) => wire::answer(&remote, name, params, cancel),
        Err(raw) => wire::internal(&raw),
    }
}

/// 把办完的写到标准输出上。
fn reply(ctx: &Ctx, id: &Value, answer: Answer) {
    match answer {
        Answer::Done(result) => ctx.rpc.result(id, result),
        Answer::Failed {
            code,
            message,
            data,
        } => ctx.rpc.error(id, code, &message, data),
    }
}
