//! 会话在编辑器里能调的两项（模型、思考强度，
//! <https://agentclientprotocol.com/protocol/v1/session-config-options>），和输入框里认的两条命令。属于 head 层。

use super::{Desk, Server, kv, rpc, text, tx, wire, words};
use crate::base::fmt::{self, Arg::S};
use crate::base::json::Raw;
use crate::base::opt::index;
use crate::base::split::{apart, lean};
use crate::core::{Core, SessionId};

/// 思考强度不另外指定，用默认的。
const DEFAULT: &str = "default";

/// `configOptions` 那一格，写到收尾的方括号。模型分级的几档在最前，后面是各家的模型，都只列用得了的；现在用的不在里面，照样排在各家的前面，编辑器才显示得出来。
#[lean]
pub fn options(core: &Core, sid: SessionId, out: &mut Vec<u8>) {
    let (now, effort) = core.chosen(sid);
    let all = words::models(core);
    let open = #[cold] |out: &mut Vec<u8>, id: &str, name: &str, category: &str, now: &str| {
        let form = "\"id\":\"%\",\"name\":\"@\",\"category\":\"%\",\"type\":\"select\",\"currentValue\":\"@\",\"options\":[";
        out.extend_from_slice(fmt::fill(form, &[S(id), S(name), S(category), S(now)]).as_bytes());
    };
    let item = #[cold] |out: &mut Vec<u8>, value: &str, name: &str, more: &str| {
        rpc::item(out);
        kv(out, "value", value);
        kv(out, "name", name);
        if !more.is_empty() {
            kv(out, "description", more);
        }
        out.extend_from_slice(b"}");
    };
    out.extend_from_slice(b"\"configOptions\":[{");
    open(out, "model", tx::WHAT_MODEL.get(), "model", now);
    let mut listed = offers(&all, now);
    // 一档的说明是它现在的模型。写着一家没有的供应商的也用不了：各家的模型里同样没有它。
    core.tiers(sid, &mut #[cold] |name, real, lack, strange| {
        if lack.is_empty() && !strange {
            item(out, name, words::tier(Core::tier(name)), real);
            listed |= name == now;
        }
    });
    if !listed {
        let tier = Core::tier(now);
        item(out, now, if now.is_empty() { tx::NO_MODEL_SET.get() } else if tier > 0 { words::tier(tier) } else { now }, "");
    }
    for (full, id, ..) in all.split('\0').filter_map(words::model).filter(#[cold] |m| m.3.is_none()) {
        item(out, full, &full[id + 1..], &full[..id]);
    }
    let levels = core.levels(sid);
    if !levels.is_empty() {
        out.extend_from_slice(apart!("cold", "]},{").as_bytes());
        // 会话定的那一档，换了的模型没有：用的是默认的。
        open(out, "effort", tx::EFFORT.get(), apart!("cold", "thought_level"), if index(levels, b' ', effort).is_some() { effort } else { DEFAULT });
        item(out, DEFAULT, tx::DEFAULT.get(), "");
        levels.split_ascii_whitespace().for_each(#[cold] |l| item(out, l, l, ""));
    }
    out.extend_from_slice(b"]}]");
}

/// `all`（[`words::models`]）里有 `model`，用得了。
#[cold]
fn offers(all: &str, model: &str) -> bool {
    all.split('\0').filter_map(words::model).any(#[cold] |m| m.0 == model && m.3.is_none())
}

/// 编辑器认的两条命令；说明在 [`tx::ABOUT`] 里是第几句，测试照着字核对。
#[lean]
pub fn commands(session: &str, out: &mut Vec<u8>) {
    wire::update(session, "available_commands_update", out);
    out.extend_from_slice(b",\"availableCommands\":[{\"name\":\"compact\"");
    kv(out, "description", tx::ABOUT.at(9).get());
    out.extend_from_slice(b",\"input\":{");
    kv(out, apart!("cold", "hint"), tx::COMPACT_HINT.get());
    out.extend_from_slice(b"}},{\"name\":\"clear\"");
    kv(out, "description", tx::ABOUT.at(8).get());
    out.extend_from_slice(b"}]}}}\n");
}

/// 一句话是不是命令：清空的是 `None`，压缩的是对摘要的要求。别的照平常的话发给模型。
#[lean]
pub fn command(said: &str) -> Option<Option<&str>> {
    let said = said.trim();
    if said == "/clear" {
        return Some(None);
    }
    let rest = said.strip_prefix(apart!("cold", "/compact"))?;
    let asked = rest.trim_start();
    (rest.is_empty() || asked.len() < rest.len()).then_some(Some(asked))
}

impl Server {
    /// `session/set_config_option`：从下一次请求起换。回答里是整份配置项。
    #[lean]
    pub fn choose(&mut self, id: &str, p: Raw) {
        let Some(k) = self.find(p) else { return self.missing(id, p) };
        let (sid, value) = (self.desk.chats[k].sid, text(p, "value"));
        let mut why = String::from(tx::BAD_OPTION.get());
        match &*text(p, apart!("cold", "configId")) {
            "model" if value == self.core.chosen(sid).0 => why.clear(),
            // 一档缺了什么，换的时候说。
            "model" if Core::tier(&value) > 0 || offers(&words::models(&self.core), &value) => {
                why = words::told(&self.core.set_model(sid, &value));
                self.core.hurry(sid, &mut self.lp);
                self.core.learn(sid, &mut self.lp);
                // 窗口、占用都照新的模型，界面当场就变。
                {
                    self.desk.chats[k].due |= super::phone::on();
                }
            }
            "effort" if !self.core.levels(sid).is_empty() && (value == DEFAULT || index(self.core.levels(sid), b' ', &value).is_some()) => {
                self.core.set_effort(sid, if value == DEFAULT { "" } else { &value });
                why.clear();
            }
            _ => {}
        }
        let out = &mut self.desk.out;
        if !why.is_empty() {
            return rpc::fault(id, rpc::PARAMS, &why, "", out);
        }
        rpc::reply(id, out);
        out.extend_from_slice(b"{");
        options(&self.core, sid, out);
        out.extend_from_slice(b"}}\n");
        if super::phone::on() {
            self.settle();
        }
    }

    /// 配置改了，或者模型的资料取来了：开着的几个会话重新报一次配置项。还在打开的，回答里就有。
    #[lean]
    pub fn renew(&mut self) {
        let Desk { out, chats, .. } = &mut self.desk;
        for c in chats.iter().filter(#[cold] |c| !c.opening()) {
            wire::update(&c.id, "config_option_update", out);
            out.extend_from_slice(b",");
            options(&self.core, c.sid, out);
            out.extend_from_slice(wire::SHUT.as_bytes());
        }
    }
}
