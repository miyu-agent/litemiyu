//! 输入历史放在哪（帮手五十八，2026-11-27；红线 7、9）：内存里只留最近 [`IN_MEMORY`] 句，更早的只记它在 `history.jsonl`
//! 里的位置（[`Spot`]），翻到、找到它的时候照位置读回来（`saved.rs` 记的那一行，读回来和记进去的一模一样）。翻的范围、
//! 先后、翻回来的内容和整份留在内存里时一样：每一句还在原来的位置上，只是更早的那几句的字在文件里。
//!
//! 没有文件的（应急模式、单元测试）、写不进文件的那几句照旧整份留在内存里。输入历史列表（`Ctrl+R`）开着时整份读进来
//! （[`InputBox::open_list`]，每一帧都要列），关上就放掉。

use std::borrow::Cow;
use std::hash::BuildHasher;

use super::saved::{self, Saved};
use super::{Draft, InputBox, Sent};

/// 内存里留最近几句。依据（2026-11-27 帮手五十八）：按 `↑` 一般只往回翻几句，撤销放回、
/// 被退回的排队消息找的是最近那几句，这几样都不用读文件；读回一句约几微秒到几十微秒，翻得再远也不卡。一句平均几百字节，
/// 16 句不到 10 kB。
pub const IN_MEMORY: usize = 16;

/// 一句在 `history.jsonl` 里的位置：留着的第几份文件（[`Saved`] 的 `files`）、从第几个字节起、多长（不带换行），和这一段
/// 字节的指纹（读回来时认文件有没有被别的程序在原地改过）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    offset: u64,
    len: u32,
    check: u16,
    file: u16,
}

impl Spot {
    /// 第 `file` 份文件里从 `offset` 起的这一行 `line`。
    pub(super) fn new(file: usize, offset: usize, line: &[u8]) -> Self {
        Self {
            offset: offset as u64,
            len: u32::try_from(line.len()).unwrap_or(u32::MAX),
            check: check(line),
            file: u16::try_from(file).unwrap_or(u16::MAX),
        }
    }

    pub(super) fn file(self) -> usize {
        usize::from(self.file)
    }

    pub(super) fn offset(self) -> u64 {
        self.offset
    }

    pub(super) fn len(self) -> usize {
        self.len as usize
    }

    /// 读到的这一段和记下时的一样。
    pub(super) fn matches(self, line: &[u8]) -> bool {
        line.len() == self.len() && check(line) == self.check
    }

    /// 整份文件的字 `text` 里的这一行。
    pub(super) fn of(self, text: &str) -> Option<&str> {
        let start = usize::try_from(self.offset).ok()?;
        text.get(start..start.checked_add(self.len())?)
    }
}

/// 输入历史里的一句拿出来：发的字和粘贴块、是不是 `!` 打头的话（[`Sent::words`]）。
fn owned(sent: Cow<'_, Sent>) -> (Draft, bool) {
    let sent = sent.into_owned();
    (sent.draft, sent.words)
}

fn check(line: &[u8]) -> u16 {
    (foldhash::fast::FixedState::with_seed(0).hash_one(line) >> 48) as u16
}

/// 输入历史的一句：整份在内存里（记进了文件的另记着位置，挪出内存时用），或者只记着位置。在内存里的那几句放在盒子里，
/// 只记位置的一句只占 24 字节（读过文件以后最多一千句，[`saved::KEEP`]）。
#[derive(Debug)]
enum Slot {
    Here(Box<(Sent, Option<Spot>)>),
    There(Spot),
}

/// 发过的话和命令，从旧到新。
#[derive(Debug, Default)]
pub(super) struct Past {
    slots: Vec<Slot>,
}

impl Past {
    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }

    /// 整份在内存里的有几句。
    #[cfg(test)]
    pub(super) fn in_memory(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Here(..)))
            .count()
    }

    /// 只记位置的一句占几个字节。
    #[cfg(test)]
    pub(super) fn slot_size() -> usize {
        std::mem::size_of::<Slot>()
    }

    /// 第 `i` 句：在内存里的直接借，在文件里的读回来；读不回来的（文件被别的程序在原地改了）是 `None`。
    pub(super) fn get<'a>(&'a self, saved: &Saved, i: usize) -> Option<Cow<'a, Sent>> {
        match self.slots.get(i)? {
            Slot::Here(here) => Some(Cow::Borrowed(&here.0)),
            Slot::There(spot) => saved.read(*spot).map(Cow::Owned),
        }
    }

    /// 接在最新的后面；记进了文件的（`spot`）以后挪出内存。最近 [`IN_MEMORY`] 句以前的挪出去。
    fn push(&mut self, sent: Sent, spot: Option<Spot>) {
        self.slots.push(Slot::Here(Box::new((sent, spot))));
        let Some(k) = self.slots.len().checked_sub(IN_MEMORY + 1) else {
            return;
        };
        if let Slot::Here(here) = &self.slots[k]
            && let Some(spot) = here.1
        {
            self.slots[k] = Slot::There(spot);
        }
    }

    /// 文件里更早的几句接在最前面（只记位置）。
    fn prepend(&mut self, spots: Vec<Spot>) {
        let mut slots: Vec<Slot> = Vec::with_capacity(spots.len() + self.slots.len());
        slots.extend(spots.into_iter().map(Slot::There));
        slots.append(&mut self.slots);
        self.slots = slots;
    }
}

impl Saved {
    /// 读回最近的 `keep` 条在文件里的位置，旧的在前；连着一样的只留一条。行数多过两倍的重写一遍，只留这几条。另交回最后
    /// 一条和 `same` 一样（字、块、时刻都一样）的是交回的第几条（这一次发的已经追加进文件了，照它认出从哪里起是这一次的）。
    /// 一行一行读成发过的一句、比完就放掉，不整份留着。
    pub fn spots(&self, keep: usize, same: Option<&Sent>) -> (Vec<Spot>, Option<usize>) {
        let Some(path) = &self.path else {
            return (Vec::new(), None);
        };
        let Ok(mut file) = std::fs::File::open(path) else {
            return (Vec::new(), None);
        };
        let mut text = String::new();
        if std::io::Read::read_to_string(&mut file, &mut text).is_err() {
            return (Vec::new(), None);
        }
        // 读到的整行为止（别的窗口正写着一行时读到的半行算读完以后追加的，重写时照尾巴接上，`saved/rewrite.rs`）。
        let read = saved::Read::of(&file, text.rfind('\n').map_or(0, |i| i + 1));
        let index = self.keep_open(file);
        let mut lines = 0usize;
        let mut spots: Vec<Spot> = Vec::new();
        let mut last: Option<Draft> = None;
        let mut matched = None;
        let mut at = 0usize;
        for piece in text.split_inclusive('\n') {
            let offset = at;
            at += piece.len();
            // 同 `str::lines`：去掉末尾的 `\n`，再去掉它前面的一个 `\r`。
            let line = match piece.strip_suffix('\n') {
                Some(line) => line.strip_suffix('\r').unwrap_or(line),
                None => piece,
            };
            if line.trim().is_empty() {
                continue;
            }
            lines += 1;
            let Some(one) = saved::parse(line) else {
                continue;
            };
            let repeat = last.as_ref().is_some_and(|last| *last == one.draft);
            // 这一次头一句发的和文件里它前面那一句一样（连着一样的并成一条）：从并成的那一条起算这一次的，不然认不出来，
            // 这一次发的几句会在输入历史里出现两遍。
            if same.is_some_and(|same| same.draft == one.draft && same.at == one.at) {
                matched = Some(spots.len() - usize::from(repeat));
            }
            if repeat {
                continue;
            }
            spots.push(Spot::new(index, offset, line.as_bytes()));
            last = Some(one.draft);
        }
        drop(last);
        let cut = spots.len().saturating_sub(keep);
        spots.drain(..cut);
        let matched = matched.and_then(|i| i.checked_sub(cut));
        if lines > keep.saturating_mul(2) {
            let sent: Vec<Sent> = spots
                .iter()
                .filter_map(|spot| saved::parse(spot.of(&text)?))
                .collect();
            self.rewrite(path, &sent, read);
        }
        (spots, matched)
    }

    /// 照位置读回一句：文件里那一段对不上记下时的样子（别的程序在原地改了这个文件）的是 `None`。
    pub fn read(&self, spot: Spot) -> Option<Sent> {
        use std::os::unix::fs::FileExt;
        let files = self.files.borrow();
        let file = files.get(spot.file())?;
        let mut bytes = vec![0; spot.len()];
        file.read_exact_at(&mut bytes, spot.offset()).ok()?;
        if !spot.matches(&bytes) {
            return None;
        }
        saved::parse(std::str::from_utf8(&bytes).ok()?)
    }

    /// 留着这份打开的文件，交回它在 `files` 里的位置：和已经留着的是同一份（同一个设备上的同一个文件号）的用留着的。
    pub(super) fn keep_open(&self, file: std::fs::File) -> usize {
        use std::os::unix::fs::MetadataExt;
        let mut files = self.files.borrow_mut();
        let id = file.metadata().ok().map(|m| (m.dev(), m.ino()));
        if let Some(id) = id
            && let Some(i) = files
                .iter()
                .rposition(|f| f.metadata().ok().map(|m| (m.dev(), m.ino())) == Some(id))
        {
            return i;
        }
        files.push(file);
        files.len() - 1
    }
}

impl InputBox {
    /// 输入历史的第 `i` 句（从旧到新）。
    pub(super) fn past(&self, i: usize) -> Option<Cow<'_, Sent>> {
        self.history.get(&self.saved, i)
    }

    /// `range` 里最新的一句 `fits` 认的：交回第几句和它。
    pub(super) fn past_rfind(
        &self,
        range: std::ops::Range<usize>,
        fits: impl Fn(&Sent) -> bool,
    ) -> Option<(usize, Cow<'_, Sent>)> {
        range
            .rev()
            .find_map(|i| self.past(i).filter(|s| fits(s)).map(|s| (i, s)))
    }

    /// `range` 里最旧的一句 `fits` 认的（往新的翻）。
    fn past_find(
        &self,
        range: std::ops::Range<usize>,
        fits: impl Fn(&Sent) -> bool,
    ) -> Option<usize> {
        range
            .into_iter()
            .find(|&i| self.past(i).is_some_and(|s| fits(&s)))
    }

    /// 翻输入历史：`delta` 小于 0 往旧的翻。翻过最新一条，回到开始翻之前没发的那句。
    pub(super) fn browse(&mut self, delta: isize) {
        if delta < 0 {
            self.recall_saved();
        }
        // 空着、没在翻：`Ctrl+C` 刚清掉的那一句排在输入历史前面，先拿回它（「按键」`Ctrl+C`）。
        if delta < 0
            && self.browsing.is_none()
            && self.editor.is_empty()
            && let Some(draft) = self.cleared.take()
        {
            self.goal_col = None;
            self.editor.set_draft(draft);
            // 它排在输入历史最前面：再按 `↑` 接着往旧的翻，不照它开头筛；`↓` 回到空的框。
            self.browse_at(Some(self.history.len()), None);
            self.prefix.clear();
            self.draft = Draft::default();
            return;
        }
        if delta > 0 && self.browsing.is_none() {
            return;
        }
        if self.browsing.is_none() {
            self.prefix = self.editor.text().to_string();
        }
        let newest = self.history.len();
        let at = self.browsing.unwrap_or(newest);
        // 框里原来有字的，只翻以它开头的那几条（和它一模一样的跳过）；翻过最新一条回到原来的字。
        let prefix = self.prefix.as_str();
        let fits = |sent: &Sent| {
            let text = &sent.draft.text;
            prefix.is_empty() || (text.starts_with(prefix) && text != prefix)
        };
        let next = if delta < 0 {
            self.past_rfind(0..at, fits).map(|(i, s)| (i, owned(s)))
        } else {
            match self.past_find(at + 1..newest, fits) {
                Some(i) => self.past(i).map(|s| (i, owned(s))),
                None => Some((newest, (Draft::default(), false))),
            }
        };
        let Some((next, found)) = next else {
            return;
        };
        if self.browsing.is_none() {
            self.draft = self.as_typed(&self.editor.draft());
            self.draft_words = !self.shell && self.draft.text.starts_with(super::shell::BANG);
        }
        self.goal_col = None;
        if next == newest {
            self.browse_at(None, None);
            let draft = std::mem::take(&mut self.draft);
            self.load(draft, self.draft_words);
        } else {
            self.browse_at(Some(next), Some(found.0.clone()));
            self.load(found.0, found.1);
        }
    }

    /// 翻到第几句（`None` 是没在翻）和那一句的样子（`recalled` 每一帧都比，不为它读文件）。
    pub(super) fn browse_at(&mut self, at: Option<usize>, draft: Option<Draft>) {
        self.browsing = at;
        self.browsed = at.zip(draft);
    }

    /// 发过的话和命令，从旧到新（输入历史列表用）：列表开着时是读进来的那一份（[`InputBox::open_list`]），不然现读一份。
    pub fn sent(&self) -> Cow<'_, [Sent]> {
        match &self.listed {
            Some(all) => Cow::Borrowed(all),
            None => Cow::Owned(self.every()),
        }
    }

    /// 有没有发过的话（读过文件以后）。
    pub fn has_sent(&self) -> bool {
        self.history.len() > 0
    }

    /// 输入历史列表开了：整份读进来，开着时每一帧照它列。
    pub fn open_list(&mut self) {
        self.listed = Some(self.every());
    }

    /// 输入历史列表关了：读进来的那一份放掉。
    pub fn close_list(&mut self) {
        self.listed = None;
    }

    fn every(&self) -> Vec<Sent> {
        (0..self.history.len())
            .filter_map(|i| self.past(i).map(Cow::into_owned))
            .collect()
    }

    /// 从输入历史列表里挑了一条：放进输入框，光标在末尾。框里原来有字的先存进暂存；暂存里已经有字的，
    /// 原来的字记进输入历史（`↑` 翻得到），不丢（`tui.md`「输入历史列表」第 4 条）。
    pub fn pick(&mut self, text: &str) {
        let current = self.editor.draft();
        if !current.text.is_empty() && current.text != text {
            if self.stash.is_none() {
                self.stash = Some(current);
            } else {
                let words = !self.shell && current.text.starts_with(super::shell::BANG);
                self.record(current, words);
            }
        }
        self.browse_at(None, None);
        // 挑中的是记着的那一条：连同粘贴块放回来（同样的字记过几次的，取最近那次）。
        let picked = self
            .past_rfind(0..self.history.len(), |s| s.draft.text == text)
            .map(|(_, s)| s.into_owned());
        match picked {
            Some(sent) => self.load(sent.draft, sent.words),
            None => self.load(Draft::plain(text), false),
        }
    }

    /// 记下一句发出去的话或命令（跑命令的照 [`InputBox::as_typed`] 前面加了 `!`），连同粘贴块，翻历史用。和上一条一样的不重复记。
    pub fn remember(&mut self, sent: Draft) {
        self.record(sent, false);
    }

    /// 记下一句发出去的话（照话发的，不是命令、斜杠命令）：`!` 打头的记成「是话」（[`Sent::words`]），翻出来不进跑命令的模式。
    pub fn remember_said(&mut self, said: Draft) {
        let words = said.text.starts_with(super::shell::BANG);
        self.record(said, words);
    }

    fn record(&mut self, sent: Draft, words: bool) {
        let newest = self.history.len().checked_sub(1);
        if newest
            .and_then(|i| self.past(i))
            .is_none_or(|last| last.draft != sent || last.words != words)
        {
            let sent = Sent {
                draft: sent,
                at: saved::now(),
                words,
            };
            // 记进文件：重启以后、别的会话里都翻得到（Miyu 蓝图「输入历史列表」第 8 条）。
            let spot = self.saved.append(&sent);
            self.history.push(sent, spot);
            self.listed = None;
        }
    }

    /// 输入历史记在这个文件里：以后发的接着记，翻历史时读回最近的（[`InputBox::recall_saved`]）。起来时不读。
    pub fn keep_history(&mut self, saved: Saved) {
        self.saved = saved;
        self.saved_read = false;
    }

    /// 第一次翻历史（`↑`、`Ctrl+R`）：把文件里记着的接在这一次发过的前面；读过的不再读。
    pub fn recall_saved(&mut self) {
        if std::mem::replace(&mut self.saved_read, true) {
            return;
        }
        // 这一次发的已经追加进文件了：读回来的里面有它们，照文件的为准。
        let first = self.past(0).map(Cow::into_owned);
        let (mut earlier, matched) = self.saved.spots(saved::KEEP, first.as_ref());
        if earlier.is_empty() {
            return;
        }
        if let Some(i) = matched {
            earlier.truncate(i);
        }
        self.history.prepend(earlier);
        self.listed = None;
    }
}
