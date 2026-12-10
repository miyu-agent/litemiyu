//! 输入历史列表的状态（蓝图 `tui.md`「输入历史列表」）：开没开、搜索的字、选中哪一条。
//!
//! 列的是输入框记着的发过的话和命令（和 `↑`、`↓` 翻的是同一份）。对得上的照「最新的在前」排，
//! 选中的是其中第几条：0 是最新的，画的时候最新的贴着输入框。`/jump`（「跳到说过的话」）用同一个列表，列的是这个会话
//! 正文里你说的话，同样的字说了两次是两条。

use crate::input::Sent;

/// 列表的状态。
#[derive(Debug, Default)]
pub struct History {
    /// 开着。
    pub open: bool,
    /// 开的是 `/jump`：列这个会话里你说的话，`Enter` 跳过去（不是填进输入框）。
    pub jump: bool,
    /// 框里最下面搜索那一行打的字（「输入历史列表」第 1、3 条）。
    pub query: String,
    /// 选中的是对得上的第几条，0 是最新的。
    pub selected: usize,
    /// 鼠标钉住的露出来的那一段（`menu::pin`）；按键选、打字放开。
    pub pinned: Option<usize>,
    /// 按键模式是 Vim 时按了 `/` 正在打搜索的字（`list_search.rs`，发版前 check 第 31 条）；没在打时 `j` `k` 上下。
    pub typing: bool,
    /// 上一次筛的结果（`ranked.rs`）：筛选词、列表里的字都没变就不重算。画每一帧、每个鼠标事件都要它。
    pub memo: std::cell::RefCell<crate::ranked::Memo>,
}

impl History {
    /// 打开：搜索的字清空，选中最新的一条。
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            ..Self::default()
        };
    }

    /// `/jump` 打开：同上，列的是这个会话里你说的话。
    pub fn open_jump(&mut self) {
        *self = Self {
            open: true,
            jump: true,
            ..Self::default()
        };
    }

    /// 关掉：记着的结果放掉。
    pub fn close(&mut self) {
        self.open = false;
        self.memo.get_mut().clear();
    }

    /// 对得上的几条：模糊搜索（`fuzzy.rs`），越像的越前，一样像的最新的在前；没打字的最新的在前。一样的字只留最新的那一次
    /// （`/jump` 的每条都留：位置不一样）。
    pub fn matches<'a>(&self, sent: &'a [Sent]) -> Vec<&'a Sent> {
        // 键：筛选词、开的是哪一种、每一条的字（`/jump` 的每条都留，只看参加匹配的那一截；输入历史要比整句去重）。
        let kind = if self.jump { "jump" } else { "history" };
        let mut memo = self.memo.borrow_mut();
        let found = memo.get(
            || {
                [self.query.as_str(), kind]
                    .into_iter()
                    .chain(sent.iter().map(|s| match self.jump {
                        true => crate::ranked::head(&s.draft.text),
                        false => s.draft.text.as_str(),
                    }))
            },
            || self.rank(sent),
        );
        found.iter().filter_map(|&i| sent.get(i)).collect()
    }

    /// 重算对得上的几条：交回第几条，照排好的先后。每条只拿前一截参加匹配（`ranked.rs` 的 `head`）。
    fn rank(&self, sent: &[Sent]) -> Vec<usize> {
        let mut seen: Vec<usize> = Vec::new();
        for (i, one) in sent.iter().enumerate().rev() {
            let text = &one.draft.text;
            let again = !self.jump && seen.iter().any(|&s| sent[s].draft.text == *text);
            if !again {
                seen.push(i);
            }
        }
        crate::fuzzy::rank(&self.query, seen, |&i| {
            vec![crate::ranked::head(&sent[i].draft.text)]
        })
    }

    /// 往更早的走（`↑`、再按 `Ctrl+R`），到头就停。`count` 是对得上的条数。
    pub fn older(&mut self, count: usize) {
        self.pinned = None;
        self.selected = (self.selected + 1).min(count.saturating_sub(1));
    }

    /// 往更新的走（`↓`），到头就停。
    pub fn newer(&mut self) {
        self.pinned = None;
        self.selected = self.selected.saturating_sub(1);
    }

    /// 搜索的字后面接上 `text`，选中回到最新的一条。
    pub fn type_text(&mut self, text: &str) {
        self.query.push_str(text);
        self.selected = 0;
        self.pinned = None;
    }

    /// 搜索的字换成 `query`（`list_search.rs` 交回的），选中回到最新的一条。
    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected = 0;
        self.pinned = None;
    }
}

#[cfg(test)]
mod tests {
    use super::History;
    use crate::input::{Draft, Sent};

    fn texts(found: Vec<&Sent>) -> Vec<&str> {
        found.iter().map(|s| s.draft.text.as_str()).collect()
    }

    fn sent() -> Vec<Sent> {
        [
            "跑一下全部测试",
            "看看 README",
            "把失败的测试修掉",
            "看看 README",
        ]
        .map(|text| Sent {
            draft: Draft::plain(text),
            at: std::time::SystemTime::now(),
            words: false,
        })
        .to_vec()
    }

    #[test]
    fn newest_first_and_each_text_once() {
        let mut h = History::default();
        h.open();
        assert_eq!(
            texts(h.matches(&sent())),
            vec!["看看 README", "把失败的测试修掉", "跑一下全部测试"]
        );
    }

    #[test]
    fn the_jump_list_keeps_each_time_the_same_words_were_said() {
        let mut h = History::default();
        h.open_jump();
        assert_eq!(
            texts(h.matches(&sent())),
            vec![
                "看看 README",
                "把失败的测试修掉",
                "看看 README",
                "跑一下全部测试"
            ],
            "说了两次是两个位置"
        );
    }

    #[test]
    fn typing_filters_ignoring_case_and_goes_back_to_the_newest() {
        let mut h = History::default();
        h.open();
        h.older(3);
        h.type_text("readme");
        assert_eq!(
            (texts(h.matches(&sent())), h.selected),
            (vec!["看看 README"], 0)
        );
        h.set_query(String::new());
        h.type_text("测试");
        assert_eq!(
            texts(h.matches(&sent())),
            vec!["把失败的测试修掉", "跑一下全部测试"]
        );
    }

    /// 原来的筛法（改前的 `matches`）：每次整份重算、整句参加匹配。对照用。
    fn plain<'a>(h: &History, sent: &'a [Sent]) -> Vec<&'a Sent> {
        let mut seen: Vec<&Sent> = Vec::new();
        for one in sent.iter().rev() {
            let text = &one.draft.text;
            if h.jump || !seen.iter().any(|s| s.draft.text == *text) {
                seen.push(one);
            }
        }
        crate::fuzzy::rank(&h.query, seen, |s| vec![s.draft.text.as_str()])
    }

    fn said(texts: impl IntoIterator<Item = String>) -> Vec<Sent> {
        texts
            .into_iter()
            .map(|text| Sent {
                draft: Draft::plain(&text),
                at: std::time::SystemTime::UNIX_EPOCH,
                words: false,
            })
            .collect()
    }

    /// 一句贴过的构建日志：约 `kb` kB，每行带中文；`x` 只在最后一行（cargo 失败的日志那样）。
    fn log(kb: usize, n: usize) -> String {
        let line = format!("   Compiling foo-bar{n} v0.1.0 (/src/file{n}.rs) 编译中\n");
        let mut text = line.repeat(kb * 1024 / line.len());
        text.push_str("error: process didn't exit successfully 编译失败😀");
        text
    }

    #[test]
    fn remembered_results_are_the_same_as_ranking_afresh() {
        // 中文、表情结尾、一样的字说了两次、只差大小写的；筛选词也带中文、表情、空格、标点。
        let texts: Vec<String> = (0..200)
            .map(|i| match i % 5 {
                0 => format!("跑第 {} 个测试 🧪", i % 7),
                1 => format!("看看 README 第 {i} 节"),
                2 => format!("Fix the build 修构建 {}😀", i % 3),
                3 => "把失败的测试修掉".to_string(),
                _ => format!("/jump 到第 {i} 句：fix-it"),
            })
            .collect();
        let sent = said(texts);
        for jump in [false, true] {
            let mut h = History::default();
            if jump {
                h.open_jump()
            } else {
                h.open()
            }
            for query in [
                "", "fix", "Fix 修", "测试", "🧪", "readme 1", "fx", "x 😀", "跑测", "f.i.x",
            ] {
                h.set_query(query.to_string());
                for _ in 0..2 {
                    let a: Vec<*const Sent> = h
                        .matches(&sent)
                        .into_iter()
                        .map(std::ptr::from_ref)
                        .collect();
                    let b: Vec<*const Sent> = plain(&h, &sent)
                        .into_iter()
                        .map(std::ptr::from_ref)
                        .collect();
                    assert_eq!(a, b, "jump={jump} 筛「{query}」");
                }
            }
        }
    }

    #[test]
    fn the_same_query_and_list_are_ranked_once_however_often_asked() {
        let sent = said(
            (0..3000)
                .map(|i| format!("第 {i} 句话😀"))
                .chain((0..3).map(|n| log(40, n))),
        );
        let mut h = History::default();
        h.open_jump();
        h.set_query("fix".into());
        let first = h.matches(&sent).len();
        for _ in 0..100 {
            assert_eq!(h.matches(&sent).len(), first);
        }
        assert_eq!(h.memo.borrow().runs, 1, "画一帧、鼠标动一下都不重算");
        h.type_text("😀");
        h.matches(&sent);
        assert_eq!(h.memo.borrow().runs, 2, "筛选词变了重算");
        let mut more = sent.clone();
        more.push(said(["fix 新说的一句".to_string()]).remove(0));
        // 表情不算要找的字（`fuzzy.rs`），「fix😀」照 `fix` 找：对上新说的那一句。
        assert_eq!(h.matches(&more).len(), 1, "「fix😀」对上新的那句");
        assert_eq!(h.memo.borrow().runs, 3, "列表变了重算");
        h.close();
        h.matches(&more);
        assert_eq!(h.memo.borrow().runs, 4, "关了就放掉记着的");
    }

    /// S2 的红测试（只用改前就有的方法，改前改后都编得过）：5000 句里 3 句贴过 40 kB 的日志，筛 `fix` 时画 21 帧（一帧加
    /// 20 个鼠标移动）。改前每次都整份重算、每句整份参加匹配，调试版要十几秒；改后只算一次、每句只拿前一截。
    #[test]
    fn a_jump_list_with_pasted_logs_answers_many_redraws_quickly() {
        let sent = said(
            (0..5000)
                .map(|i| format!("第 {i} 句：修一下构建😀"))
                .chain((0..3).map(|n| log(40, n))),
        );
        let mut h = History::default();
        h.open_jump();
        h.set_query("fix".into());
        let start = std::time::Instant::now();
        for _ in 0..21 {
            h.matches(&sent);
        }
        let took = start.elapsed();
        assert!(
            took < std::time::Duration::from_secs(3),
            "21 次花了 {took:?}"
        );
    }

    #[test]
    fn only_the_head_of_a_long_entry_is_matched() {
        let tail = "日".repeat(crate::ranked::HEAD) + "尾巴上的 zebra😀";
        let head = format!("开头就有 zebra😀{}", "日".repeat(crate::ranked::HEAD));
        let sent = said([tail, head.clone()]);
        let mut h = History::default();
        h.open_jump();
        h.set_query("zebra".into());
        let found: Vec<&str> = h
            .matches(&sent)
            .iter()
            .map(|s| s.draft.text.as_str())
            .collect();
        assert_eq!(found, vec![head.as_str()], "露不出来的后半截不参加匹配");
    }

    #[test]
    fn moving_stops_at_both_ends() {
        let mut h = History::default();
        h.open();
        h.newer();
        assert_eq!(h.selected, 0);
        for _ in 0..5 {
            h.older(3);
        }
        assert_eq!(h.selected, 2);
    }
}
