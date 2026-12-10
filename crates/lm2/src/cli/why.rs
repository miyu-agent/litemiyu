//! 原因换成给人看的句子（照 litemiyu `human/why.rs`，LM-39）：系统错误（`Permission denied (os error 13)`）、引擎那一层的
//! 英文原话（`session not created on disk: {why}`）。字在 `resources/tui/text/<语言>.json` 的 `why` 一节：整句对得上的
//! （`exact`）、带占位的（`patterns`）、系统错误的种类（`os`、`os_at`）。认不出的照原话。只在要报错时读。

use lm2_json::Reader;

use super::words::pairs;

/// 界面上的字：和全屏界面读的是同一份（[`lm2_ui::embedded::TEXT`]）。
const TEXTS: [(&str, &str); 2] = lm2_ui::embedded::TEXT;

/// `why` 一节。
#[derive(Default)]
pub struct Why {
    exact: Vec<(String, String)>,
    patterns: Vec<(String, String)>,
    os: Vec<(String, String)>,
    os_at: String,
}

/// 「没有可用的模型」那一句（`ask`、ACP 共用，RM-2）：写着 `driver = "acp"` 的那一家停用了的（RM-1，
/// [`lm2_core::setup::usable::is_retired`]）照分类名接原因，说明白怎么办；别的照「尚未配置模型」。
pub fn no_model(words: &super::words::Words, detail: Option<&str>) -> String {
    // 用着模型分级的一档、那一档没填模型（MP-1）：只说那一句（哪一档、到哪里填）。
    if let Some(detail) = detail.filter(|d| lm2_core::setup::usable::is_tier_unset(d.trim())) {
        return Why::load(words.code()).say(detail.trim());
    }
    match detail.filter(|d| lm2_core::setup::usable::is_retired(d.trim())) {
        Some(detail) => format!(
            "{}{}{}",
            words.get("class.no_model"),
            words.get("colon"),
            Why::load(words.code()).say(detail.trim())
        ),
        None => words.get("no_model").to_owned(),
    }
}

/// 经 ACP 说原因（MP-3）：会话用着的一档没填模型时，手机上没有「模型分级」那一页（项目主人定 ACP 不做模型分级），只说
/// 换一个模型；别的照 [`Why::say`]。终端、`ask` 照旧用 [`Why::say`]，说到填写的位置。
pub fn remote(words: &super::words::Words, detail: &str) -> String {
    let detail = detail.trim();
    // 没有默认的聊天模型、会话也没换过（DP-1b，`usable::unset_model`）：同样只说换一个模型，不说「运行 'litemiyu config'」。
    if detail == lm2_core::setup::usable::NOT_CONFIGURED {
        return words.get("unset_switch").to_owned();
    }
    if let Some(tier) = lm2_core::setup::usable::unset_tier(detail) {
        let key = format!("tier.{tier}");
        let name = words.get(&key).to_owned();
        return words.say("tier_unset_switch", &[("tier", name.as_str())]);
    }
    Why::load(words.code()).say(detail)
}

impl Why {
    /// 读 `code` 那一种（没有的照英文）。编进程序的读不懂的当没有：说话时照原话。
    pub fn load(code: &str) -> Why {
        let json = TEXTS
            .iter()
            .find(|(c, _)| *c == code)
            .unwrap_or(&TEXTS[1])
            .1;
        let mut why = Why::default();
        let mut src = json.as_bytes();
        let mut r = Reader::new(&mut src);
        let _ = r.object(&mut |k, r| {
            if k != "why" {
                return r.skip();
            }
            r.object(&mut |k, r| match k {
                "exact" => pairs(r, &mut why.exact),
                "os" => pairs(r, &mut why.os),
                "os_at" => r.string_into(&mut why.os_at),
                "patterns" => r.array(&mut |r| {
                    let mut two = Vec::new();
                    r.array(&mut |r| r.string().map(|s| two.push(s)))?;
                    if let Ok([from, to]) = <[String; 2]>::try_from(two) {
                        why.patterns.push((from, to));
                    }
                    Ok(())
                }),
                _ => r.skip(),
            })
        });
        why
    }

    /// 界面的拒绝提示（同一份字的 `refusal_hints` 一节，`litemiyu acp` 的斜杠命令被拒时说，阶段 3）里 `reason` 那一句；没有的照
    /// 原因码原样。
    pub fn refusal(code: &str, reason: &str) -> String {
        let json = TEXTS
            .iter()
            .find(|(c, _)| *c == code)
            .unwrap_or(&TEXTS[1])
            .1;
        let mut found = None;
        let mut src = json.as_bytes();
        let mut r = Reader::new(&mut src);
        let _ = r.object(&mut |k, r| {
            if k != "refusal_hints" {
                return r.skip();
            }
            r.object(&mut |k, r| match k == reason {
                true => r.string().map(|s| found = Some(s)),
                false => r.skip(),
            })
        });
        found.unwrap_or_else(|| reason.to_owned())
    }

    /// 原因 `raw` 给人看的句子；认不出的照原话。
    pub fn say(&self, raw: &str) -> String {
        self.said(raw.trim(), 0).unwrap_or_else(|| raw.to_owned())
    }

    fn said(&self, raw: &str, depth: u8) -> Option<String> {
        if raw.is_empty() {
            return None;
        }
        if let Some((_, text)) = self.exact.iter().find(|(k, _)| k == raw) {
            return Some(text.clone());
        }
        if depth < 3 {
            for (from, to) in &self.patterns {
                if let Some(fields) = matched(from, raw) {
                    let mut text = to.clone();
                    for (name, value) in fields {
                        let value = match name {
                            "why" => self
                                .said(value, depth + 1)
                                .unwrap_or_else(|| value.to_owned()),
                            _ => value.to_owned(),
                        };
                        text = text.replace(&format!("{{{name}}}"), &value);
                    }
                    return Some(text);
                }
            }
        }
        self.system(raw)
    }

    /// 系统错误：认出种类的换成那一种的句子；前面带的是文件名这一类（没有空格）的接上它。
    fn system(&self, raw: &str) -> Option<String> {
        let (prefix, kind) = os_error(raw)?;
        let why = &self.os.iter().find(|(k, _)| k == kind)?.1;
        // 本程序自己的原话是中文的（`连不上：…：`）：全角的冒号也去掉。
        let what = prefix.trim_end().trim_end_matches([':', '：']).trim_end();
        Some(match what {
            "" => why.clone(),
            what if !what.contains(' ') => self.os_at.replace("{what}", what).replace("{why}", why),
            _ => why.clone(),
        })
    }
}

/// `raw` 照 `pattern` 对：字面的几段按先后对上，`{名字}` 那几段取出来（不能是空的）。对不上的是 `None`。
fn matched<'p, 'a>(pattern: &'p str, raw: &'a str) -> Option<Vec<(&'p str, &'a str)>> {
    let mut fields = Vec::new();
    let lead = pattern.find('{').unwrap_or(pattern.len());
    let mut rest = raw.strip_prefix(&pattern[..lead])?;
    let mut pattern = &pattern[lead..];
    while let Some(after) = pattern.strip_prefix('{') {
        let close = after.find('}')?;
        let name = &after[..close];
        pattern = &after[close + 1..];
        let next = pattern.find('{').unwrap_or(pattern.len());
        let literal = &pattern[..next];
        pattern = &pattern[next..];
        let value = match (literal.is_empty(), pattern.is_empty()) {
            (true, true) => std::mem::take(&mut rest),
            (true, false) => return None,
            (false, true) => {
                let value = rest.strip_suffix(literal)?;
                rest = "";
                value
            }
            (false, false) => {
                let at = rest.find(literal)?;
                let value = &rest[..at];
                rest = &rest[at + literal.len()..];
                value
            }
        };
        if value.is_empty() {
            return None;
        }
        fields.push((name, value));
    }
    rest.is_empty().then_some(fields)
}

/// 末尾是 `(os error <号>)` 的系统错误：交回系统的说法前面那一段、种类在 `why.os` 里的名字。
fn os_error(raw: &str) -> Option<(&str, &'static str)> {
    let Some((before, code)) = raw.rsplit_once("(os error ") else {
        // 没有错误号、整句就是一种错误的说法（`io::Error::from(kind)` 印的，例如 `permission denied`）的也认，前面是空的（同
        // litemiyu 的 `human/why.rs`、全屏界面的那一份；2026-11-27 帮手四十一补，替换文件时没权限的那一句是这样的）。
        return bare(raw).map(|kind| ("", kind));
    };
    let code: i32 = code.strip_suffix(')')?.parse().ok()?;
    let error = std::io::Error::from_raw_os_error(code);
    let kind = kind(error.kind())?;
    let said = error.to_string();
    let said = said
        .rsplit_once(" (os error ")
        .map_or(said.as_str(), |(text, _)| text);
    let prefix = before.trim_end().strip_suffix(said).unwrap_or(before);
    Some((prefix, kind))
}

/// 整句就是一种系统错误的说法的，交回它在 `why.os` 里的名字。
fn bare(raw: &str) -> Option<&'static str> {
    use std::io::ErrorKind as K;
    [
        K::NotFound,
        K::PermissionDenied,
        K::ConnectionRefused,
        K::ConnectionReset,
        K::ConnectionAborted,
        K::NotConnected,
        K::AddrInUse,
        K::AddrNotAvailable,
        K::NetworkUnreachable,
        K::HostUnreachable,
        K::NetworkDown,
        K::BrokenPipe,
        K::AlreadyExists,
        K::NotADirectory,
        K::IsADirectory,
        K::DirectoryNotEmpty,
        K::ReadOnlyFilesystem,
        K::StorageFull,
        K::QuotaExceeded,
        K::FileTooLarge,
        K::TimedOut,
        K::OutOfMemory,
    ]
    .into_iter()
    .find(|k| std::io::Error::from(*k).to_string() == raw)
    .and_then(kind)
}

/// 一种系统错误在 `why.os` 里的名字（同 litemiyu 的那张表）。
fn kind(kind: std::io::ErrorKind) -> Option<&'static str> {
    use std::io::ErrorKind as K;
    Some(match kind {
        K::NotFound => "not_found",
        K::PermissionDenied => "permission_denied",
        K::ConnectionRefused => "connection_refused",
        K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe => "connection_reset",
        K::NotConnected => "not_connected",
        K::AddrInUse => "addr_in_use",
        K::AddrNotAvailable => "addr_not_available",
        K::NetworkUnreachable | K::NetworkDown => "network_unreachable",
        K::HostUnreachable => "host_unreachable",
        K::AlreadyExists => "already_exists",
        K::NotADirectory => "not_a_directory",
        K::IsADirectory => "is_a_directory",
        K::DirectoryNotEmpty => "directory_not_empty",
        K::ReadOnlyFilesystem => "read_only",
        K::StorageFull | K::QuotaExceeded => "storage_full",
        K::FileTooLarge => "file_too_large",
        K::TimedOut => "timed_out",
        K::OutOfMemory => "out_of_memory",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::Why;

    /// MP-3：经 ACP 时，档位没填模型只说换一个模型（手机上没有「模型分级」那一页）；终端那一句照旧说到填写的位置；别的原因两边一样。
    #[test]
    fn over_acp_an_unset_tier_only_says_to_switch_models() {
        let zh = super::super::words::Words::load("zh");
        let en = super::super::words::Words::load("en");
        let raw = lm2_core::setup::usable::tier_unset("flagship");
        assert_eq!(super::remote(&zh, &raw), "@旗舰 未设置模型：请换一个模型");
        assert_eq!(
            super::remote(&en, &format!(" {raw}\n")),
            "No model is set for @flagship: switch to another model"
        );
        let terminal = Why::load("zh").say(&raw);
        assert!(
            terminal.contains("模型分级"),
            "终端那一句照旧说到填写的位置：{terminal}"
        );
        let other = "session not created on disk: 磁盘满了😀";
        assert_eq!(super::remote(&zh, other), Why::load("zh").say(other));
        assert!(lm2_core::setup::usable::unset_tier("no model is set for the huge tier").is_none());
    }

    #[test]
    fn engine_and_system_errors_become_sentences() {
        let zh = Why::load("zh");
        let denied = std::io::Error::from_raw_os_error(13).to_string();
        assert_eq!(
            zh.say(&format!("session not created on disk: {denied}")),
            "无法在磁盘上创建会话：权限不足"
        );
        assert_eq!(zh.say("no such session"), "会话不存在");
        assert_eq!(zh.say("说不清的"), "说不清的");
    }

    /// 新主干自己写的原话（读回答、日志、证书库、连供应商那一层）在两种界面里都换成句子，不露开发时写的字（帮手四十五）。
    #[test]
    fn the_raw_words_of_the_new_trunk_become_sentences() {
        let (zh, en) = (Why::load("zh"), Why::load("en"));
        // 本机回环上一个没人听的口：系统照实报「连接被拒绝」（带着 `os error` 的号）。
        let refused = std::net::TcpStream::connect("127.0.0.1:1")
            .expect_err("没人听")
            .to_string();
        let raw = format!("连不上：127.0.0.1:9：{refused}");
        assert_eq!(zh.say(&raw), "连接被拒绝");
        assert_eq!(en.say(&raw), "Connection refused");
        assert_eq!(
            en.say("回答没说完，连接就断了"),
            "The reply stream ended early"
        );
        assert_eq!(zh.say("回答没说完，连接就断了"), "响应流中途断开");
        assert_eq!(en.say("超时了"), "Timed out");
        assert_eq!(
            en.say("写不进会话日志：磁盘满了"),
            "Couldn't write to the session log: 磁盘满了"
        );
        assert_eq!(
            en.say("回答里有读不懂的一段（第 3 个字节）"),
            "Part of the reply stream is not JSON"
        );
        assert_eq!(
            en.say("供应商的地址不对：网址不对：只认 http:// 和 https://"),
            "The provider address is not valid: The address is not a valid URL: only http:// and https:// addresses are supported"
        );
        assert_eq!(
            en.say("找不到系统的证书库"),
            "Couldn't find the system's root certificates: install ca-certificates, or set SSL_CERT_FILE to a root certificate file"
        );
    }

    /// 网络那一层的几种原话（M-18、M-19、C-404）：解析不了域名的照文档那一句，不露系统的英文原话；对着不说 TLS 的服务走 `https://`
    /// 的说握手失败、指向 `http://`，不说证书验证失败；证书真的验不过的才说证书；找不到根证书的说怎么办。
    #[test]
    fn network_words_say_what_went_wrong() {
        let (zh, en) = (Why::load("zh"), Why::load("en"));
        let dns = "连不上：解析不了 no-such-host.invalid：failed to lookup address information: Temporary failure in name resolution";
        assert_eq!(zh.say(dns), "无法解析域名，请检查网络和地址");
        assert_eq!(
            en.say(dns),
            "Couldn't resolve the host name. Check the network and the address"
        );
        assert_eq!(
            zh.say("连不上：例子.invalid 没有解析出地址"),
            "无法解析域名，请检查网络和地址"
        );
        let plain = "TLS 出错：received corrupt message of type InvalidContentType";
        assert_eq!(
            zh.say(plain),
            "TLS 握手失败：对方的回应不是 TLS，地址可能应以 http:// 开头"
        );
        assert!(en.say(plain).starts_with("The TLS handshake failed"));
        assert_eq!(
            zh.say("TLS 出错：invalid peer certificate: UnknownIssuer"),
            "TLS 证书验证失败"
        );
        assert_eq!(
            zh.say("TLS 出错：received fatal alert: HandshakeFailure"),
            "TLS 握手失败：received fatal alert: HandshakeFailure"
        );
        assert_eq!(
            zh.say("找不到系统的证书库"),
            "找不到系统的根证书：请安装 ca-certificates，或者设置 SSL_CERT_FILE 指向根证书文件"
        );
        // 连接被拒照旧（别的「连不上」不被解析那一句吃掉）。
        let refused = std::net::TcpStream::connect("127.0.0.1:1")
            .expect_err("没人听")
            .to_string();
        assert_eq!(
            zh.say(&format!("连不上：127.0.0.1:1：{refused}")),
            "连接被拒绝"
        );
    }

    #[test]
    fn refusals_read_the_hints_of_the_interface() {
        assert_eq!(Why::refusal("zh", "nothing_to_compact"), "没有可压缩的内容");
        assert_eq!(
            Why::refusal("en", "nothing_to_clear"),
            "The context is empty"
        );
        assert_eq!(Why::refusal("zh", "no_such_code"), "no_such_code");
    }
}
