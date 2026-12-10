//! 提问的抽屉（蓝图 `tui.md`「确认和提问的抽屉」，设计 13 第四节）：选到哪、勾了哪些、写了什么，交出去的回答。纯状态，
//! 不碰终端；按键在 `keys.rs`，画在 `ui/drawer/`。确认的那一半（允许、不允许、理由、倒计时、要跑的命令）2026-12-05 随「把别的
//! agent 当模型」一起去掉了（RM-1）；旧日志里问过人的确认只在正文里写「不允许」那一行（[`report::denied`]）。

mod event;
mod keys;
/// 多少字节写成给人看的（引导下载语义模型也用，同软件包页）。
mod report;
mod texts;

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::input::Field;

mod asks;

pub use asks::Asks;
pub use event::{Answer, Answered, Asked, Decided, Decision, Question};
pub use report::{Report, answer_lead, denied, said};
pub use texts::Texts;

/// 一页上的一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// 第几个选项。
    Choice(usize),
    /// 「输入其他答案」：`Enter` 进编辑。
    Other,
    /// 能多选的最后一行「确定」：`Enter` 交这一道（2026-11-25 项目主人：写完「其他」光标还在那一行，`Enter` 又进编辑，交不
    /// 了；加一行「确定」，照 Claude Code）。
    Submit,
}

/// 正在写什么（第 3 条）：编辑时按键都进字里，`Enter` 保存、`Esc` 退出编辑。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// 「输入其他答案」。
    Other,
    /// 按 `n` 写的补充。
    Notes,
}

/// 了结的方式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 交了（没答的那道是空的回答）。
    Answered(Answered),
    /// 按两下 `Esc` 取消：提问算没回答（第 5 条）。
    Cancelled,
}

/// 按了一下以后怎么样。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// 还开着。
    Stay,
    /// 按了 `Esc`（没在编辑）：两下之间够不够快由外面看时刻定，见 `escape`。
    Escape,
    /// 了结了。
    Done(Outcome),
}

/// 写字的地方最多长到几行，再多就在里面滚（2026-11-27）；抽屉矮的时候更少，见 [`Drawer::fit_field`]。
pub const FIELD_ROWS: usize = 6;

/// 一个抽屉。
#[derive(Debug, Clone)]
pub struct Drawer {
    /// 问的那个会话的整个编号，主会话的也写：作答交给它，调用编号只在一个会话里唯一，认抽屉要连它一起认
    /// （2026-10-07 项目主人报：`/new` 以后新会话的 `call_31_1` 被当成旧会话了结过的，没开抽屉）。演示的是空的。
    pub owner: String,
    /// 抽屉第一行写谁在问（子代理问的：`子代理 名字`）；主会话问的是 `None`。
    pub who: Option<String>,
    /// 调用编号：作答照它交回去。
    pub call_id: String,
    /// 她问的一道道题。
    pub questions: Vec<Question>,
    /// 在第几页：一道题一页，两道题及以上最后多一页「确认」（第 `pages()` 页）。
    pub tab: usize,
    /// 每一页选到第几项。
    pub cursor: Vec<usize>,
    /// 每一页勾上了哪几个选项（能多选的）。
    pub checked: Vec<Vec<bool>>,
    /// 每一页「输入其他答案」写的字。和输入框同一个编辑器（`input/field.rs`，2026-11-27）。
    pub typed: Vec<Field>,
    /// 每一页按 `n` 写的补充。
    pub notes: Vec<Field>,
    /// 每一道的回答；还没答的是 `None`。
    pub answers: Vec<Option<Answer>>,
    /// 正在写什么；没在编辑是 `None`。
    pub editing: Option<Edit>,
    /// 按过一下 `Esc` 的时刻：时限里再按一下取消，按键提示那一行换成「再按一次 Esc 取消」。
    pub armed: Option<Instant>,
    /// 放不下时选项从第几行露起：画的时候跟着选中的那一项定。
    pub scroll: usize,
    /// 选中那一项的预览滚到第几行（`ui/drawer/preview.rs`；以前确认要跑的命令也用这一套，名字照旧）。
    pub command_top: usize,
    /// 预览排成几行：画的时候记下，滚的时候照它停在最后一段。
    pub command_rows: usize,
    /// 预览一次露几行：画的时候照抽屉的高度定。
    pub command_window: usize,
    /// 写字的地方这一帧最多露几行：量抽屉多高的时候（`ui/drawer` 的 `rows`，只拿得到它的引用）照抽屉能用的高度定，画的时候
    /// 照它排，量和画排出来一样高。
    pub field_rows: Cell<usize>,
}

impl Drawer {
    /// 选中那一项的预览放不下、能滚（画的时候记下排成几行）。
    pub fn command_scrolls(&self) -> bool {
        self.command_rows > self.command_window
    }

    /// 预览往下、往上滚一行（滚轮、`Ctrl+J` `Ctrl+K`、`Ctrl+↓` `Ctrl+↑`）；放得下的不动。
    pub fn scroll_command(&mut self, down: bool) {
        let last = self.command_rows.saturating_sub(self.command_window);
        self.command_top = if down {
            (self.command_top + 1).min(last)
        } else {
            self.command_top.saturating_sub(1).min(last)
        };
    }

    /// 她的提问。
    pub fn question(asked: Asked) -> Self {
        let pages = asked.questions.len().max(1);
        let mut checked: Vec<Vec<bool>> = asked
            .questions
            .iter()
            .map(|q| vec![false; q.options.len()])
            .collect();
        // 一道题都没有的（照常碰不到）：留一页，只能写「其他」。
        checked.resize(pages, Vec::new());
        Self::new(asked.call_id, asked.questions, checked)
    }

    fn new(call_id: String, questions: Vec<Question>, checked: Vec<Vec<bool>>) -> Self {
        let pages = checked.len();
        Self {
            owner: String::new(),
            who: None,
            call_id,
            questions,
            tab: 0,
            cursor: vec![0; pages],
            checked,
            typed: vec![Field::default(); pages],
            notes: vec![Field::default(); pages],
            answers: vec![None; pages],
            editing: None,
            armed: None,
            scroll: 0,
            command_top: 0,
            command_rows: 0,
            command_window: 0,
            field_rows: Cell::new(FIELD_ROWS),
        }
    }

    /// 抽屉最高 `height` 行：写字的地方最多露 [`FIELD_ROWS`] 行，也不超过一半（至少一行），上面的问题、选项和下面的按键提示
    /// 留得下。
    pub fn fit_field(&self, height: usize) -> usize {
        let rows = (height / 2).clamp(1, FIELD_ROWS);
        self.field_rows.set(rows);
        rows
    }

    /// 正在写的那一处；没在编辑是 `None`。
    pub fn field_mut(&mut self) -> Option<&mut Field> {
        match self.editing? {
            Edit::Notes => self.notes.get_mut(self.tab),
            Edit::Other => self.typed.get_mut(self.tab),
        }
    }

    /// 粘贴进正在写的那一处：插在光标处，大段的照 `rule` 收成一块（同输入框）；没在编辑不收。
    pub fn paste(&mut self, text: &str, rule: &crate::input::PasteRule) {
        if let Some(field) = self.field_mut() {
            field.paste(text, rule);
        }
    }

    /// 正在写的那一处收一张图片（剪贴板里的截图、复制的图片文件，2026-11-28）：光标处放一个图片块，块上照 `label`
    /// （`[图片 {n}]`）写，编号随后由 [`Drawer::renumber`] 定；没在编辑不收，交回 `false`。
    pub fn attach_image(&mut self, path: std::path::PathBuf, label: &str) -> bool {
        self.field_mut()
            .map(|field| field.attach_image(path, label))
            .is_some()
    }

    /// 抽屉里的图片块照先后从 1 编号（每一页「其他」写的字、补充，再下一页），块上照 `label` 写。抽屉里的编号
    /// 只在这一次回答里数：交给模型时图紧跟着这条结果。没有图片块的什么都不做。
    pub fn renumber(&mut self, label: &str) {
        let mut base = 0;
        for p in 0..self.pages() {
            base += self.typed[p].renumber(base, label);
            base += self.notes[p].renumber(base, label);
        }
    }

    /// 有没有图片块。
    pub fn has_images(&self) -> bool {
        self.typed.iter().chain(&self.notes).any(Field::has_images)
    }

    /// 几道题。
    pub fn pages(&self) -> usize {
        self.cursor.len()
    }

    /// 有「确认」页：两道题及以上（第 3 条）。
    pub fn has_review(&self) -> bool {
        self.pages() > 1
    }

    /// 在「确认」页上。
    pub fn on_review(&self) -> bool {
        self.tab >= self.pages()
    }

    /// 这一道题；「确认」页是 `None`。
    pub fn question_at(&self, page: usize) -> Option<&Question> {
        self.questions.get(page)
    }

    /// 这一道在标签、「确认」页、留下的引用块里叫什么：短名，没有的写问题。
    pub fn label(&self, page: usize) -> String {
        self.question_at(page).map_or_else(String::new, |q| {
            q.header
                .clone()
                .unwrap_or_else(|| q.question.trim().to_string())
        })
    }

    /// 这一页能不能多选。
    pub fn multiple(&self, page: usize) -> bool {
        self.question_at(page).is_some_and(|q| q.multiple)
    }

    /// 这一页的各项，照画的先后；「确认」页没有项。
    pub fn items(&self, page: usize) -> Vec<Item> {
        self.questions.get(page).map_or_else(Vec::new, |q| {
            (0..q.options.len())
                .map(Item::Choice)
                .chain([Item::Other])
                .chain(q.multiple.then_some(Item::Submit))
                .collect()
        })
    }

    /// 这一页的选项带文字画：抽屉可以高过半屏（第 2 条）。
    pub fn has_preview(&self) -> bool {
        self.question_at(self.tab)
            .is_some_and(|q| q.options.iter().any(|o| o.preview.is_some()))
    }

    /// 选中的那一项。
    pub fn current(&self) -> Option<Item> {
        let at = *self.cursor.get(self.tab)?;
        self.items(self.tab).get(at).copied()
    }

    /// 按了一下 `Esc`：上一下还在时限里就取消，不然记下这一下（第 5 条）。
    pub fn escape(&mut self, now: Instant, window: Duration) -> Step {
        if self.armed(now, window) {
            self.armed = None;
            return Step::Done(Outcome::Cancelled);
        }
        self.armed = Some(now);
        Step::Stay
    }

    /// 按过一下 `Esc`，还在时限里。
    pub fn armed(&self, now: Instant, window: Duration) -> bool {
        self.armed
            .is_some_and(|at| now.saturating_duration_since(at) <= window)
    }

    /// 交回去的整份：没答的那道是空的回答，补充的话接进各道。
    fn answered(&self) -> Answered {
        let answers = (0..self.pages())
            .map(|p| {
                let mut a = self.answers[p].clone().unwrap_or_default();
                let notes = self.notes[p].full();
                let notes = notes.trim();
                a.notes = (!notes.is_empty()).then(|| notes.to_string());
                // 补充里贴的图接在写的字的图后面（2026-11-28）。
                if a.notes.is_some() {
                    a.images.extend(self.notes[p].images());
                }
                a
            })
            .collect();
        Answered {
            call_id: self.call_id.clone(),
            answers,
        }
    }
}

/// 排着的抽屉：一次开一个，了结一个开下一个（第 1 条）。不是正在看的这棵会话树（主会话和它派出去的子代理）问的先搁着，
/// 不弹；切过去时放回来（第 10 条，2026-10-18 项目主人）。
#[derive(Debug, Default)]
pub struct Drawers {
    /// 现在开着的这一个。
    pub current: Option<Drawer>,
    queue: VecDeque<Drawer>,
    /// 别的会话问的，先搁着。
    held: Vec<Drawer>,
}

impl Drawers {
    /// 来了一个：没有开着的就开它，有就排在后面。
    pub fn push(&mut self, drawer: Drawer) {
        if self.current.is_none() {
            self.current = Some(drawer);
        } else {
            self.queue.push_back(drawer);
        }
    }

    /// 开着一个。
    pub fn open(&self) -> bool {
        self.current.is_some()
    }

    /// 开着的那一个正在编辑。
    pub fn editing(&self) -> bool {
        self.current.as_ref().is_some_and(|d| d.editing.is_some())
    }

    /// 开着的那一个的预览能滚：`Ctrl+J` `Ctrl+K` 归它，不当上下（`app/vim.rs`）。
    pub fn command_scrolls(&self) -> bool {
        self.current.as_ref().is_some_and(Drawer::command_scrolls)
    }

    /// 这一次调用了结了（别的头答了、打断了、补发里一问一答都在）：开着的收起、排着的、搁着的拿掉；交回收起的是不是开着的
    /// 那个。
    pub fn settle(&mut self, owner: &str, call_id: &str) -> bool {
        let this = |d: &Drawer| d.owner == owner && d.call_id == call_id;
        self.queue.retain(|d| !this(d));
        self.held.retain(|d| !this(d));
        if self.current.as_ref().is_some_and(this) {
            self.current = self.queue.pop_front();
            return true;
        }
        false
    }

    /// 交了被拒、要重新打开的：放回最前面，开着的那个排到它后面。
    pub fn reopen(&mut self, drawer: Drawer) {
        if let Some(open) = self.current.replace(drawer) {
            self.queue.push_front(open);
        }
    }

    /// 了结现在这一个，交回它；排着的下一个打开。
    pub fn finish(&mut self) -> Option<Drawer> {
        let done = self.current.take();
        self.current = self.queue.pop_front();
        done
    }
}
