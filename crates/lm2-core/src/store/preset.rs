//! 会话的预设也记在日志里（2026-11-28 帮手八十四，审计清单丁 3）：`meta.json` 读坏了的时候照日志补出来的那一份知道预设，照常
//! 打得开。
//!
//! **记在哪**：建主会话时，日志头一行（不论是哪一种记录）写的时候在最后带上一格 `"preset":{"name":…}`（[`super::log::Log`]
//! 的 `tag_first`；全部功能的也写，写成 `{"name":"full"}`，补的时候才分得出「全部功能」和「这一步以前的日志，不知道」）。不另起
//! 一行：日志的行号在给模型看的字里（`history` 的第几条、压缩以后「第几条以前的可以照 `history` 取回」），多一行以后的编号就
//! 都变了，请求跟着变。拼请求、估用量、画都只读认得的那几格，多一格一个字节都不进请求。还没写头一行的时候换了预设（建带预设的
//! 会话：先建、再记预设）只换掉要带的那一格；头一行写过以后才换的另记一条 `{"k":"preset","preset":{…},"at":…}`（标记一类，不是
//! 消息），换成、换掉会让能力变少的那一个时当场刷一次日志。子会话不记（派它的会话、第几层这几格日志里也没有，补出来的照旧打
//! 不开）；只在内存里的不记。
//!
//! **会话当中换预设**（2026-11-30，`/preset`）：主会话改了 `meta.preset` 以后写 `meta.json`（[`super::Session::save_meta`]）时照上面
//! 的规矩另记一条，同换模型、换思考强度的记录一样是设置一类（[`super::Log::setting`]），不在哪一轮里，撤回不撤掉它。重开会话
//! 照最后一条（[`last_switch`]，`meta.json` 没写成的也对）；没有这种记录的旧日志照 `meta.json`。
//!
//! **补的时候**（[`super::meta::recover`]）：照日志里最后一次记的（头一行带的那一格、后来另记的那几条）。日志里一次都没记的
//! （这一步以前建的会话、子会话）照旧报读不懂、只能只读地看。

use std::io;

use lm2_json::{Reader, Writer};

use super::Session;
use crate::presets::{Chosen, FULL};

/// 另记的那一条的开头。
pub(super) const HEAD: &[u8] = br#"{"k":"preset""#;

/// `"preset":{…}` 这一格（不带外面的花括号）：全部功能的也写。
pub(super) fn field(p: &Chosen) -> Vec<u8> {
    let mut out = Vec::new();
    // 写进 Vec 不会出错。
    let _ = object(&mut Writer::new(&mut out), p, &mut |_| Ok(()));
    out.pop();
    out.remove(0);
    out
}

/// 头一行写过以后换了预设另记的那一条。
pub(super) fn record(p: &Chosen) -> Vec<u8> {
    let mut out = Vec::new();
    // 写进 Vec 不会出错。
    let _ = object(&mut Writer::new(&mut out), p, &mut |w| {
        w.key("at")?;
        w.u64(super::now_ms())
    });
    let mut kind = HEAD.to_vec();
    kind.push(b',');
    out.splice(..1, kind);
    out
}

/// `{"preset":{…}` 再接 `more` 写的几格，再 `}`。
fn object(
    w: &mut Writer<'_>,
    p: &Chosen,
    more: &mut dyn FnMut(&mut Writer<'_>) -> io::Result<()>,
) -> io::Result<()> {
    w.begin_object()?;
    match p {
        Chosen::Full => {
            w.key("preset")?;
            w.begin_object()?;
            w.key("name")?;
            w.string(FULL)?;
            w.end_object()?;
        }
        other => other.write(w)?,
    }
    more(w)?;
    w.end_object()
}

/// 一行记录顶层的 `preset` 那一格；没有的、读不懂的是 `None`。
pub fn of_line(line: &[u8]) -> Option<Chosen> {
    let mut found = None;
    let mut src = line;
    Reader::new(&mut src)
        .object(&mut |k, r| match k {
            "preset" => Chosen::read(r).map(|p| found = Some(p)),
            _ => r.skip(),
        })
        .ok()?;
    found
}

/// 写 `meta.json` 以前：预设和日志里记的不一样的记进日志（模块文档）。
pub(super) fn log(s: &mut Session) -> io::Result<()> {
    let Some(logged) = &s.saved.logged else {
        return Ok(());
    };
    if *logged == s.meta.preset {
        return Ok(());
    }
    if !s.log.tag_first(field(&s.meta.preset)) {
        let fewer = super::meta::restricts(logged) || super::meta::restricts(&s.meta.preset);
        s.log.append(&record(&s.meta.preset))?;
        if fewer {
            s.log.sync()?;
        }
    }
    s.saved.logged = Some(s.meta.preset.clone());
    Ok(())
}

/// 日志里最后一条另记的预设（会话当中换的，模块文档）；没有的是 `None`。头一行带的那一格不算（它和建会话时的 `meta.json` 一样）。
pub fn last_switch(log: &super::Log) -> Option<Chosen> {
    let line = log.setting("preset")?;
    let mut buf = Vec::new();
    log.read(line, &mut buf).ok()?;
    of_line(&buf)
}
