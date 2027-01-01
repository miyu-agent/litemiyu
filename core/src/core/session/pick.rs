//! 会话里换模型、换思考强度，和 `/model` 要列的模型。换了的从下一次请求起算数，日志里各记一行，重开会话时照最后一行还原。

use crate::base::split::lean;
use std::io::Error;
use std::rc::Rc;
use std::sync::PoisonError;

use super::{Conf, Core, K_KICK, Session, SessionId, St, cell, meter, presets, refresh, stored, write_meta};
use crate::base::ev::Loop;
use crate::base::fmt;
use crate::base::opt::{index, split};
use crate::base::split::settled;
use crate::base::{disk, fsx, json};
use crate::core::conf::{self, elsewhere};
use crate::core::log::{self, Log};
use crate::core::route::{NO_KEY, Route};
use crate::core::tools::{Arg::{N, S}, fill, join};
use crate::core::{edit, meta, models, opt, preset, prompt, tier};
use crate::net::http::parse_url;

/// 人说的那句话里 `model` 这一格是空的：说的时候模型资料还没有取来，不知道有哪几档思考强度，所以没有指定。
pub(super) const UNSURE: &str = ",\"model\":\"\"";

/// 两种设置行，[`Session::due`] 里一样一位。
const KINDS: [&str; 2] = ["model", "effort"];

/// 日志里换模型、换强度的那种行（`{"k":"model"…}`、`{"k":"effort"…}`）最后一条各是第几行。它们在索引里是不算数的行，拼请求、撤回都不理；
/// 撤掉的几行也是，看行首才分得开。
#[cold]
#[inline(never)]
fn settings(log: &Log) -> [Option<usize>; 2] {
    let heads = KINDS.map(|kind| join(&["{\"k\":\"", kind, "\""]));
    let mut found = [None; 2];
    for (i, _) in log.entries().iter().enumerate().rev().filter(|x| x.1.kind == log::OTHER) {
        let near = log.near(i, false);
        for (at, head) in found.iter_mut().zip(&heads) {
            *at = at.or_else(|| near.after(head).map(|_| i));
        }
        if found.iter().all(Option::is_some) {
            break;
        }
    }
    found
}

/// 会话最后一次用着 `r` 这个模型时是哪一档：从后往前，头一处写着它的。人说的每一句前面告诉 AI 的事实里有，关着这一样的写在自己那一格里；换模型、
/// 换强度的两行 `rows` 里也有。哪里都没有写着的是 `None`。`usual` 是最后选的强度是「默认」：再往前的不算。
#[cold]
#[inline(never)]
fn worn(s: &Session, c: &Conf, r: &Route, rows: [Option<usize>; 2], usual: bool, io: &mut [u8]) -> Option<String> {
    let mut last = &s.facts[prompt::MODEL][..];
    for (i, e) in s.log.entries().iter().enumerate().rev() {
        let set = rows.contains(&Some(i));
        if !set && e.kind != log::USER {
            continue;
        }
        let told = if !set && e.flags & log::JOB == 0 { core::mem::take(&mut last) } else { "" };
        let (mut raw, mut line) = (Vec::new(), String::from(told));
        if s.log.value(i, if set { "used" } else { KINDS[0] }, io, &mut raw) {
            line = json::into_string(raw).unwrap_or_default();
        } else if told.is_empty() && !set && e.n >> prompt::MODEL & 1 == 1 {
            prompt::seen(&cell(&s.log, i, "context", io), &mut #[cold] |k, l| if k == prompt::MODEL { line = l.into() });
        }
        match prompt::used(&line) {
            // 供应商写的是给人看的名字的（旧版写的），照模型的名字认；是另外一家的不是它。
            Some([via, name, was]) if name == r.name() && (via == r.id() || !via.is_empty() && !listed(c, via)) => return Some(was.into()),
            // 选了「默认」，用的是别的模型，或者没有写（以前的日志）：再往前的不算了，那可能是以前选的。
            _ if usual && rows[1] == Some(i) => return None,
            // 用着别的模型，没有变过，不知道有哪几档，退出时写下的回报，没有写的换模型的那一行：再往前找。
            _ => {}
        }
    }
    None
}

/// 日志扫完了：会话还用它原来的模型和思考强度，不是现在默认的。
///
/// 换过模型的照最后一条，没有换过的见 [`last`]。选过强度的照最后一条；没有选过的、选的是「默认」的、选的那一档现在的模型没有的，照最后一次用着
/// 这个模型时的那一档（见 [`worn`]），默认的后来改了也不跟着变。那时资料还没有取来、不知道有哪几档的，照现在的配置（见 [`UNSURE`]）。
#[cold]
#[inline(never)]
pub(super) fn restore(s: &mut Session, c: &Conf, io: &mut [u8]) {
    let rows = settings(&s.log);
    let [mut model, mut effort] = [0, 1].map(#[cold] |k| rows[k].map(|i| cell(&s.log, i, KINDS[k], io)).unwrap_or_default());
    if model.is_empty() {
        model = last(s, io);
    }
    // 这一次点名用别的：原来的留着，`meta.json` 里写的还是它，以后还用它。
    if c.once && !model.is_empty() && model != c.route.reference() {
        s.gone = join(&["=", &core::mem::take(&mut model)]);
    }
    if model.is_empty() && effort.is_empty() {
        return;
    }
    // 多半就是默认的，不用再找一遍。
    let same = effort.is_empty() && model == c.route.reference();
    let mut r = if same { c.route.clone() } else { c.open(if model.is_empty() { &c.chat } else { &model }, &effort) };
    if r.tier > 0 {
        // 选着一档的，模型和它默认的强度都跟着这一档。
    } else if !same && !c.once && !listed(c, r.id()) {
        // 配置里已经没有这一家了：用默认的，说一声；接着说了话的，这一轮结束时记下来，下次不用再说。选着一档的不换：填一个模型就又能用了。这一次点了名的
        // 照点的用：临时换了地址的，本来就没有哪一家。
        if c.chat.is_empty() {
            // 没有可以换的，也说一声；什么都没有变，不用记。
            s.gone = model;
            return;
        }
        r = c.open(&c.chat, &effort);
        if !model.is_empty() {
            (s.gone, s.due) = (model, 1);
        }
    } else if !model.is_empty()
        && (effort.is_empty() || r.effort != effort)
        && let Some(was) = worn(s, c, &r, rows, effort.is_empty(), io)
        && was != r.effort
    {
        let own = join(&[&effort, "=", &was]);
        let to = c.open(&model, &own);
        // 已经没有这一档的，照现在的配置。
        if to.effort == was {
            (r, effort) = (to, own);
        }
    }
    (s.own, s.effort) = (Some(r), effort);
}

/// 从来没有换过模型的会话用着的那一个：`meta.json` 里记着（用着一档的，记的是那一档），没有的照最后一条回答。
#[cold]
#[inline(never)]
fn last(s: &Session, io: &mut [u8]) -> String {
    let (text, mut model) = (std::fs::read_to_string(s.dir.join("meta.json")).unwrap_or_default(), String::new());
    if let Some(v) = json::get(&text, &[KINDS[0]]) {
        v.unescape_into(&mut model);
    }
    let said = s.log.entries().iter().rposition(#[cold] |e| e.kind == log::ASSISTANT);
    if model.is_empty() { said.map(#[cold] |i| cell(&s.log, i, KINDS[0], io)).unwrap_or_default() } else { model }
}

/// 配置里有 `id` 这一家。
#[lean]
fn listed(c: &Conf, id: &str) -> bool {
    index(&models::ids(c, &c.whole()), b'\n', id).is_some()
}

/// 第 `kind` 种设置行，换成了 `val`；强度回到默认的是空的，不写那一格。
#[cold]
fn row(kind: usize, val: &str) -> String {
    let form = if val.is_empty() { "{\"k\":\"@\"" } else { "{\"k\":\"@\",\"@\":\"@\"" };
    fill(form, &[S(KINDS[kind]), S(KINDS[kind]), S(val)])
}

/// [`Session::effort`] 里人选的那一档；没有选过的是空的。
#[cold]
fn picked(effort: &str) -> &str {
    split(effort, '=').map_or(effort, #[cold] |x| x.0)
}

/// 换过的记进日志。
#[lean]
pub(super) fn note(s: &mut Session, pen: &mut log::Pen) {
    let model = s.own.as_ref().map_or("", |r| r.reference());
    for (k, val) in [model, picked(&s.effort), presets::worn(&s.rest, s.cut), "", ""].into_iter().enumerate().filter(|x| s.due >> x.0 & 1 == 1) {
        let row = if k == Core::PRESET {
            fill("{\"k\":\"preset\",\"preset\":%", &[S(val)])
        } else if k == Core::PAUSED {
            fill("{\"k\":\"note\",\"said\":{\"key\":\"message/paused\",\"fields\":{\"hops\":%}}", &[N(opt::MESSAGE_HOPS.get() as u64)])
        } else {
            // 换了以后用的是哪个、哪一档：写法和告诉 AI 的那一行一样，重开时照它（见 [`worn`]）。不知道有哪几档、所以没有指定的不写。
            let used = s.own.as_ref().filter(#[cold] |r| !r.unsure()).map(#[cold] |r| fill(",\"used\":\"<model provider=\\\"@\\\" name=\\\"@\\\" effort=\\\"@\\\"/>\"", &[S(r.id()), S(r.name()), S(prompt::effort_name(&r.effort))])).unwrap_or_default();
            row(k, val) + &used
        };
        // 记不下的，这一次运行里照样换了。
        if s.log.append(pen, &mut meter(), &mut |o| log::whole(o, &row)).is_ok() && k >= Core::PRESET {
            s.log.mark(if k == Core::PRESET { log::PRESET } else { log::NOTE });
        }
    }
    s.due = 0;
}

impl Session {
    /// 还是那个模型、那一档，照现在的配置、现在选的强度再找一遍，见 [`Conf::again`]。那一档换了填的模型，自动压缩重新来过。
    #[cold]
    fn refind(&mut self, c: &Conf) {
        let r = self.conf(c).again(self.route(c), &self.effort);
        if !r.same(self.route(c)) {
            self.anew();
        }
        self.own = Some(r);
    }

    /// 换了模型：窗口可能更大，摘要也可能写得成了。不收图的是原来那个：图照发，新的收下了也不记成不收图。缓存各是各的，换过去的
    /// 头一次请求不算断。
    #[cold]
    pub(super) fn anew(&mut self) {
        (self.flops, self.dud, self.retry.bare, self.face.0) = (0, false, false, 0);
        self.stray.set((u32::MAX, 0, 0));
    }
}

/// 换好了，默认写成了没有；没有要写的是 `None`。
pub type Kept = Option<Result<(), Error>>;

impl Core {
    /// 换预设的那一种设置行，排在 [`KINDS`] 后面；索引里认得出来（见 [`log::PRESET`]），不用找。
    pub const PRESET: usize = KINDS.len();
    /// 不归会话管的一项，见 [`Core::store`]。
    pub const OTHER: usize = Core::PRESET + 1;
    /// 不是设置：给人看的一行「会话间消息已暂停」（见 [`super::mail`]），和换过的几样一样等这一轮结束时记。
    pub(super) const PAUSED: usize = Core::OTHER + 1;
    /// 选的就是会话正在用的那一张预设，只设了默认；从配置里删掉了一张预设，见 [`Core::drop_preset`]。
    pub const USUAL: usize = Core::PAUSED + 1;
    pub const DROPPED: usize = Core::USUAL + 1;
    /// 也不是设置：有一张预设等着这一轮结束再换。
    pub(super) const LATER: usize = Core::DROPPED + 1;
    /// 会话的名字，见 [`Core::rename`]。
    pub const NAME: usize = Core::LATER + 1;

    /// 会话换了 `kind` 这一样，从下一次请求起算数。空闲着当场记；不然等这一轮结束，还没说过话的也是。
    #[lean]
    pub(super) fn adopt(&mut self, i: usize, kind: usize) {
        let s = &mut self.sessions[i];
        s.due |= 1 << kind;
        if matches!(s.st, St::Idle) && s.log.len() > 0 && refresh(s, &mut self.io).is_ok() {
            note(s, &mut self.pen);
            write_meta(s, &self.conf);
        }
    }

    /// 会话从下一次请求起用 `model`（`供应商/模型`，或者一档）。它缺了什么、用不了的不换，交回缺什么；换了的交回空的。
    #[lean]
    pub fn set_model(&mut self, sid: SessionId, model: &str) -> String {
        let i = sid.0 as usize;
        // 不是人选的强度，是原来那个模型的：换了模型照新的那个默认的。
        let effort = String::from(picked(&self.sessions[i].effort));
        let r = self.sessions[i].conf(&self.conf).open(model, &effort);
        if !r.model.is_empty() && self.chosen(sid).0 == r.reference() {
            return String::new();
        }
        let lack = r.unready();
        if lack.is_empty() {
            let s = &mut self.sessions[i];
            (s.own, s.effort) = (Some(r), effort);
            s.gone.clear();
            s.anew();
            self.adopt(i, 0);
        }
        lack
    }

    /// 还没有说过话的会话选过的模型、思考强度、预设，设过窗口的还有窗口，各用制表符隔开：它们不在日志里，进程退出就没有了，由 shell 记着。说过话的是空的。
    #[lean]
    pub fn picked(&self, sid: SessionId) -> String {
        let s = &self.sessions[sid.0 as usize];
        let model = s.own.as_ref().map_or("", #[cold] |r| r.reference());
        // 和默认的一样，就是没有选过。
        let (own, usual) = (self.preset(sid), preset::name(&self.conf.preset));
        let all = join(&[model, "\t", picked(&s.effort), "\t", if own == usual || usual.is_empty() && own == preset::FULL { "" } else { &own }]);
        let all = if s.cap > 0 { all + &fill("\t%", &[N(s.cap as u64)]) } else { all };
        if s.log.len() > 0 || all.len() == 2 { String::new() } else { all }
    }

    /// 同 [`Core::resume`]。`id` 还没有说过话的，照 `picks` 选好（见 [`Core::picked`]）；后来删掉了的预设换成无功能：选它多半是为了关掉什么，
    /// 不能悄悄变回全部功能。
    #[lean]
    pub fn rejoin(&mut self, (id, picks): (&str, &str), cwd: &std::path::Path, lp: &mut Loop) -> Result<SessionId, &'static str> {
        let sid = self.resume(id, cwd, lp)?;
        // 日志还没有扫完的，是说过话的。
        if self.log(sid).len() == 0 && !self.loading(sid) {
            for (k, x) in picks.split('\t').enumerate().filter(#[cold] |x| !x.1.is_empty()) {
                match k {
                    0 => _ = self.set_model(sid, x),
                    1 => self.set_effort(sid, x),
                    3 => self.set_window(sid, fmt::parse_u64(x).filter(#[cold] |n| meta::WINDOWS.contains(n)).unwrap_or(0) as u32),
                    _ if self.wanted(x).is_none() => _ = self.set_preset(sid, crate::core::preset::BARE, false, lp),
                    _ => _ = self.set_preset(sid, x, false, lp),
                }
            }
        }
        Ok(sid)
    }

    /// 见 [`Conf::pin`]。
    #[cold]
    pub fn pin(&self) -> std::ffi::CString {
        self.conf.pin()
    }

    /// 正等着重试的当场再发：换了模型，前一家让等多久就不作数了。换成看得了图的，也不用等别的模型替它看完。
    #[cold]
    pub fn hurry(&mut self, sid: SessionId, lp: &mut Loop) {
        let i = sid.0 as usize;
        if self.sighting(sid) && self.vision(i) {
            self.unlook(i, lp);
        }
        if matches!(self.sessions[sid.0 as usize].st, St::Start) {
            lp.timer(0, K_KICK | sid.0);
        }
    }

    /// 会话选过的模型不能用了：原来的那个，已经换成了默认的（没有默认的就没有换）。用得了的是空的；只交回一次。
    #[cold]
    pub fn replaced(&mut self, sid: SessionId) -> String {
        let gone = &mut self.sessions[sid.0 as usize].gone;
        if gone.starts_with('=') { String::new() } else { core::mem::take(gone) }
    }

    /// 会话从下一次请求起用这一档思考强度（[`Core::levels`] 里的）；空的是回到默认。
    #[lean]
    pub fn set_effort(&mut self, sid: SessionId, level: &str) {
        let s = &mut self.sessions[sid.0 as usize];
        if s.effort != level {
            s.effort = level.into();
            s.refind(&self.conf);
            self.adopt(sid.0 as usize, 1);
        }
    }

    /// [`Core::set_window`] 能设多大。
    pub const WINDOWS: core::ops::RangeInclusive<u64> = meta::WINDOWS;

    /// 会话的上下文窗口当作有 `n` 个 token，从下一次请求起算数；0 是照模型的资料。随会话记在 `meta.json` 里，换模型以后也还是它。
    #[lean]
    pub fn set_window(&mut self, sid: SessionId, n: u32) {
        let s = &mut self.sessions[sid.0 as usize];
        let r = s.route(&self.conf);
        // 对方报过更小的：人要再试一次。又报了，还照对方的。
        if (1..n).contains(&r.limit.get()) {
            (r.limit.take(), r.most.take());
        }
        let (raw, mut rest) = (join(&["{\"k\":0", &s.rest[s.cut..], "}"]), String::from(&s.rest[..s.cut]));
        if let Some(root) = json::root(&raw) {
            root.fields(&mut #[cold] |k, v| if k != "k" && k != meta::WINDOW { fmt::put(&mut rest, &[",\"", k, "\":", v.0]) });
        }
        if n > 0 {
            rest += &fill(",\"@\":%", &[S(meta::WINDOW), N(n as u64)]);
        }
        // 窗口可能大了，摘要也可能写得成了。
        (s.rest, s.cap, s.flops, s.dud) = (rest, n, 0, false);
        if s.log.len() > 0 {
            write_meta(s, &self.conf);
        }
    }

    /// 人在会话里设的上下文窗口，和没有设的时候会用的（配置里写的 `context`、模型的资料，对方报过更小的照对方的）；0 是没有设、不知道。
    #[cold]
    pub fn windows(&self, sid: SessionId) -> (u64, u64) {
        (self.sessions[sid.0 as usize].cap as u64, self.route(sid).size(0))
    }

    /// 思考强度加一档（`up`）或者减一档，到头不动。没有指定的从对方平常用的那一档起算，不知道的从 `medium`。没有档位可选的交回 false。
    #[lean]
    pub fn step_effort(&mut self, sid: SessionId, up: bool) -> bool {
        let r = self.sessions[sid.0 as usize].route(&self.conf).clone();
        let (all, now) = (r.levels(), [&r.effort, r.usual()].into_iter().find(|l| !l.is_empty()).unwrap_or("medium"));
        // 没有 `medium` 的，它在比它低的几档后面。
        let (below, above) = match index(all, b' ', now) {
            Some(k) => (k.checked_sub(1), k + 1),
            None => {
                let low = all.split_ascii_whitespace().filter(|l| index("off\nminimal\nlow\n", b'\n', l).is_some()).count();
                (low.checked_sub(1), low)
            }
        };
        let to = if up { Some(above) } else { below };
        if let Some(level) = to.and_then(|k| all.split_ascii_whitespace().nth(k)) {
            self.set_effort(sid, level);
        }
        !all.is_empty()
    }

    /// 会话用的模型（`供应商/模型`，选着一档的是 `@flagship`），和人在这个会话里选的思考强度（没有选过的是空的）。默认的后来改了、这个会话还用着原来
    /// 那一档的，是那一档；原来没有指定的是 `=`。
    #[lean]
    pub fn chosen(&self, sid: SessionId) -> (&str, &str) {
        let s = &self.sessions[sid.0 as usize];
        let r = s.route(&self.conf);
        let held = split(&s.effort, '=').map(#[cold] |x| if !x.0.is_empty() && r.effort == x.0 { x.0 } else if x.1.is_empty() { "=" } else { x.1 });
        (r.reference(), held.unwrap_or(&s.effort))
    }

    /// 会话的模型有哪几档思考强度，从低到高，每一档后面一个空格。
    #[cold]
    pub fn levels(&self, sid: SessionId) -> &str {
        self.sessions[sid.0 as usize].route(&self.conf).levels()
    }

    /// 会话现在用的写进配置：模型的，以后新开的会话都用它；思考强度（`effort`）的，这个模型以后默认用它，选的是「默认」就去掉配置里写的。
    /// 写成了没有，看 [`Core::kept`]。临时换了地址的，配置里没有它，不写，交回 false。
    #[lean]
    pub fn keep(&mut self, sid: SessionId, effort: bool) -> bool {
        let s = &self.sessions[sid.0 as usize];
        let r = s.route(&self.conf).clone();
        if r.id().is_empty() {
            return false;
        }
        // 写不成 TOML 的名字（两种引号都有）进不了配置，也就到不了这里。
        let word = #[cold] |s| edit::word(s).unwrap_or_default();
        let (key, val) = if effort { (join(&["providers.", &word(r.id()), ".models.", &word(r.name()), ".effort"]), &s.effort[..]) } else { ("models.chat".into(), r.reference()) };
        // 选的是「默认」的去掉这一项。
        let val = if val.is_empty() { String::new() } else { edit::quote(val).unwrap_or_default() };
        // 用着默认的那几个会话先认住现在的，默认的变了不跟着变。
        for s in &mut self.sessions {
            s.own.get_or_insert_with(|| self.conf.route.clone());
        }
        self.saving.push((sid, effort as usize, Some(self.conf.save(key, val)), false));
        if !effort {
            self.conf.chat = r.reference().into();
            self.conf.reroute();
        }
        true
    }

    /// 头自己的一项 `key` 写进配置，值是 `val` 这段字，是在 `sid` 里换的；写成了没有，看 [`Core::kept`]。
    #[lean]
    pub fn store(&mut self, sid: SessionId, key: &str, val: &str) {
        self.saving.push((sid, Core::OTHER, Some(self.conf.save(key.into(), edit::quote(val).unwrap_or_default())), false));
    }

    /// 会话的名字改成 `name`（一行字），空的是不要名字了。当场算数，没有写成的换回去；写成了没有，看 [`Core::kept`]。会话不留在硬盘上的不写，交回 false。
    #[lean]
    pub fn rename(&mut self, sid: SessionId, name: &str) -> bool {
        let s = &mut self.sessions[sid.0 as usize];
        let new = meta::titled(name, &s.preview);
        let was = core::mem::replace(&mut s.preview, new);
        if s.dir.as_os_str().is_empty() {
            return false;
        }
        let (path, tmp, text, saving) = (s.dir.join("meta.json"), s.dir.join("meta.json.tmp"), stored(s, &self.conf), elsewhere(was));
        let mine = saving.clone();
        disk::task(Box::new(#[cold] move || {
            *mine.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(fsx::write_atomic(&path, &tmp, &text));
        }));
        // 还没有说过话的，目录还没有建，这时写不成：名字留着，说头一句时一起写。
        self.saving.push((sid, Core::NAME, Some(saving), s.log.len() > 0));
        true
    }

    /// 有换好了、还没有从 [`Core::kept`] 交回去的。
    pub fn keeping(&self) -> bool {
        !self.saving.is_empty()
    }

    /// 换好了、默认也写完了的，先换的先交，一次一样：哪个会话、哪一样（[`KINDS`]、[`Core::PRESET`]、[`Core::OTHER`]、[`Core::USUAL`]、[`Core::DROPPED`]、[`Core::NAME`]）、默认怎么样了；换的是模型、
    /// 强度的，那个会话照新的配置再找一遍，别的认住了原来的，不动。还有在写的，等都写完了再交，好一起说。
    #[lean]
    pub fn kept(&mut self) -> Option<(SessionId, usize, Kept)> {
        let mut busy = self.saving.iter().filter_map(#[cold] |x| x.2.as_ref()).map(#[cold] |s| s.done.lock().unwrap_or_else(PoisonError::into_inner).is_none());
        if self.saving.is_empty() || busy.any(#[cold] |b| b) {
            return None;
        }
        self.conf.writing.clear();
        let (sid, kind, saving, usual) = self.saving.remove(0);
        let kept = saving.as_ref().and_then(#[cold] |s| s.done.lock().unwrap_or_else(PoisonError::into_inner).take());
        let bad = matches!(kept, Some(Err(_)));
        // 删的是默认的：删掉了、没有删成，都照文件里的。那里的可能是别的：刚选它时没有写成。没有设成默认的也照文件里的，文件读不了的
        // 不知道原来是哪一张，这一次运行里就用新的。
        if usual && kind != Core::NAME || bad && matches!(kind, Core::PRESET | Core::USUAL) && self.conf.file("config.toml").is_some() {
            self.conf.preset = self.conf.usual();
        }
        // 名字没有写成的，换回文件里的（接着又改了一次、写成了的，是那一次的）；读不了的换回改以前的。改的时候还没有说过话的不换。
        if bad && kind == Core::NAME && usual {
            let s = &mut self.sessions[sid.0 as usize];
            let was = meta::read(&s.dir, false).map(#[cold] |x| x.0.title).filter(#[cold] |t| !t.is_empty());
            s.preview = was.or_else(#[cold] || (saving?.change)("")).unwrap_or_default();
        }
        if kind < Core::PRESET {
            self.moved(&self.conf.route.clone());
            self.sessions[sid.0 as usize].refind(&self.conf);
        }
        Some((sid, kind, kept))
    }

    /// 配置、模型资料变了：自己选过模型的几个会话再找一遍。
    #[cold]
    pub(super) fn reroute(&mut self) {
        for s in self.sessions.iter_mut().filter(|s| s.own.is_some()) {
            s.refind(&self.conf);
        }
    }

    /// 配置里的几家的每一个模型交给 `f`，见 [`models::each`]。
    #[cold]
    pub fn models(&self, f: &mut models::Each) {
        let why = #[cold] |id: &str| self.looks.iter().find(|l| l.id == id).map_or("", |l| &l.why);
        models::each(&self.conf, &self.conf.whole(), &why, f);
    }

    /// 模型分级的三档交给 `f`：写法（`@flagship`）、填的模型（没有填的是空的）、为什么用不了、说不出用不了，可是配置里和内置的都没有
    /// 这一家的（可能是名字写错了，也可能目录里有它，用的时候才去取）。一档都没有填的，不用让人看到有这回事：都不交，
    /// 除非会话 `sid` 正选着一档。临时换了地址的没有：那里没有配置里的几家。
    #[lean]
    pub fn tiers(&self, sid: SessionId, f: &mut dyn FnMut(&str, &str, &str, bool)) {
        if self.away() {
            return;
        }
        let text = self.conf.whole();
        // 先只看填了没有：没有用过它的人打开列表，不为它多做什么。
        if self.route(sid).tier == 0 && (1..=tier::COUNT).all(#[cold] |n| tier::model(&text, n).is_empty()) {
            return;
        }
        for n in 1..=tier::COUNT {
            let r = Route::open(&self.conf, &text, tier::name(n, tier::OWN), "");
            let lack = r.unready();
            let strange = lack.is_empty() && r.url.is_empty() && !listed(&self.conf, r.id());
            f(r.reference(), &r.model, if r.locked { NO_KEY } else { &lack }, strange);
        }
        settled();
    }

    /// `name` 是模型分级的第几档，0 是它说的不是一档。
    #[cold]
    pub fn tier(name: &str) -> u8 {
        tier::of(name)
    }

    /// 第 `n` 档（从 1 起）的写法：给人看的，是第 `lang` 种语言的；没有说的，是日志、配置里的。
    #[cold]
    pub fn tier_name(n: u8, lang: Option<usize>) -> &'static str {
        tier::name(n, lang.unwrap_or(tier::OWN))
    }

    /// 临时换了地址：配置里的几家、模型分级都用不上。
    #[cold]
    pub fn away(&self) -> bool {
        !self.conf.url.is_empty()
    }

    /// 会话选着一档的，它填的模型可能换了：新的一轮照现在的配置再找一遍。用着默认的几个会话共用一份：别的正在进行的那一轮还用原来的，它从此
    /// 自己认着这一档，到它的下一轮再找。
    #[lean]
    pub(super) fn retier(&mut self, i: usize) {
        let s = &mut self.sessions[i];
        if s.route(&self.conf).tier == 0 {
            return;
        }
        if s.own.is_some() {
            return s.refind(&self.conf);
        }
        let (was, new) = (self.conf.route.clone(), self.conf.again(&self.conf.route, ""));
        if new.model != was.model {
            for (k, s) in self.sessions.iter_mut().enumerate().filter(|(_, s)| s.own.is_none()) {
                if k == i || matches!(s.st, St::Idle) { s.anew() } else { s.own = Some(was.clone()) }
            }
        }
        self.conf.route = new;
    }

    /// 模型资料取来了：几个会话照它再找一遍。
    #[cold]
    pub(super) fn informed(&mut self) {
        let was = self.conf.route.clone();
        self.stay(&was);
        self.moved(&was);
        self.reroute();
    }

    /// 几个会话要照现在的配置再找一遍，原来默认的是 `was`：有过回答的还用原来的模型和强度，不跟着默认的变，选过的那一档这个模型没有、用着默认的也是。
    /// 用着默认的那一家去掉了的才换。刚选了「默认」、还没有记下的，用新的默认；不知道有哪几档、所以没有指定强度的，资料取来了也是。
    #[lean]
    pub(super) fn stay(&mut self, was: &Rc<Route>) {
        let Core { conf, sessions, .. } = self;
        let known = listed(conf, was.id());
        // 默认的模型没有换、强度也不用认的，照旧跟着默认的走，不记下来：记下了的，以后那一家去掉了也不换。
        let moved = conf.chat != was.reference();
        for s in sessions.iter_mut().filter(#[cold] |s| (known || s.own.is_some()) && s.log.entries().iter().any(#[cold] |e| e.kind == log::ASSISTANT)) {
            let own = s.own.as_ref().unwrap_or(was);
            // 选过的那一档现在有了的，[`Conf::open`] 自己会用它。
            let (want, now) = (picked(&s.effort), &own.effort);
            let held = (!want.is_empty() || s.due >> 1 & 1 == 0) && own.tier == 0 && !own.unsure() && s.conf(conf).open(&own.model, want).effort != *now;
            if held {
                s.effort = join(&[want, "=", now]);
            }
            if held || moved {
                s.own.get_or_insert_with(#[cold] || was.clone());
            }
        }
    }

    /// 默认的模型照现在的配置再找一遍；不是原来的 `was` 那个模型了，用着默认的几个会话也和自己换了一样。
    #[cold]
    pub(super) fn moved(&mut self, was: &Route) {
        self.conf.reroute();
        if !self.conf.route.same(was) {
            self.sessions.iter_mut().filter(|s| s.own.is_none()).for_each(Session::anew);
        }
    }

    /// 只给这一次运行的模型（应急模式的、临时的地址的，[`Core::lend`] 记下的）一个一个交给 `f`：写全的，名字，供应商（换了地址的是主机名）。
    /// 配置里多半没有它们。
    #[lean]
    pub fn given(&self, f: &mut dyn FnMut([&str; 3])) {
        let Conf { lent, url, rescue, .. } = &self.conf;
        if url.is_empty() && !rescue {
            return;
        }
        for full in join(&[self.conf.given(), "\n", lent]).lines().filter(|l| !matches!(*l, "" | conf::UNSURE)) {
            let own = split(full, '/').filter(|_| url.is_empty());
            let (via, name) = own.unwrap_or((parse_url(url).map_or("", |u| u.host), full));
            f([full, name, via]);
        }
    }

    /// 应急模式里，人在 `/model` 里打的字可以当作模型的名字，用在会话现在的这一家：名字前面要接上的（`供应商/`；临时换了地址的没有供应商，是空的）、
    /// 给人看的供应商，用制表符隔开。平常是空的。
    #[lean]
    pub fn typable(&self, sid: SessionId) -> String {
        let r = self.route(sid);
        if self.conf.rescue { join(&[&r.model[..r.model.len() - r.name().len()], "\t", r.via()]) } else { String::new() }
    }

    /// 人打的名字 `model`，会话现在用的是临时换的地址：也发到那里去，见 [`Conf::lent`]。用的是配置里的一家的，照它在配置里的地址和密钥，不用记。
    #[cold]
    pub fn lend(&mut self, sid: SessionId, model: &str) {
        if self.route(sid).id().is_empty() {
            fmt::put(&mut self.conf.lent, &[model, "\n"]);
        }
    }

    /// 还没有资料的、资料旧了的几家一起去取；[`Core::looked`] 取完一家报一次。
    #[lean]
    pub fn freshen(&mut self, lp: &mut Loop) {
        if self.conf.rescue {
            return;
        }
        self.looks.retain(|l| l.run.is_some() || l.none && !l.why.is_empty());
        self.lost.clear();
        let text = self.conf.whole();
        for id in models::ids(&self.conf, &text).lines() {
            if models::stale(&self.conf, &text, id) {
                self.look_up(id, false, lp);
            }
        }
    }

    /// 会话的模型还没有资料的，去取。
    #[cold]
    pub fn learn(&mut self, sid: SessionId, lp: &mut Loop) {
        let r = self.sessions[sid.0 as usize].route(&self.conf).clone();
        if r.want {
            self.look_up(r.id(), false, lp);
        }
    }

    /// 不知道会话的模型有没有档位：它的资料还没有取来。
    #[cold]
    pub fn unknown(&self, sid: SessionId) -> bool {
        self.sessions[sid.0 as usize].route(&self.conf).want
    }

    /// 正在取 `id` 那一家的模型资料。
    #[cold]
    pub(crate) fn fetching(&self, id: &str) -> bool {
        self.looks.iter().any(|l| l.run.is_some() && l.id == id)
    }

    /// 正在取会话 `sid` 的模型资料；没有给会话的，是随便哪一家的。
    #[lean]
    pub fn looking(&self, sid: Option<SessionId>) -> bool {
        self.looks.iter().any(|l| l.run.is_some() && sid.is_none_or(|s| self.route(s).id() == l.id))
    }
}
