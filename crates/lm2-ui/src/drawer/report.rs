//! 了结以后正文里留什么（蓝图「确认和提问的抽屉」第 7 条），和抽屉、「确认」页共用的写法：一道的回答写成一句。旧日志里
//! 问过人的确认不允许的照旧写一行（[`denied`]；要人确认的那一套 2026-12-05 去掉了，RM-1）。

use super::{Answer, Decided, Decision, Drawer, Outcome, Texts};

/// 了结以后留什么。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// 提问答了：一共几问；每一问先是问题的原文（有几行写几行），下面「→ 回答」（多行的照原样分行、和第一行的字对齐，补充接在
    /// 后面），几问之间一个空行。DR-2（2026-12-07 项目主人：「提问，选择了回答之后显示的不是问题和回答」）：原来一问一行「短标签 → 回答」，模型给了
    /// `header` 的就只剩短标签。
    Answers(usize, Vec<String>),
    /// 不允许：红 `✗` 一行、点开看的全文。理由有几行的，那一行只写第一行接「…」，全文点开看（2026-10-22 项目主人：
    /// 换行写成一串「↵」露在那一行里）；只有一行的全文是空的。
    Denied(String, String),
    /// 什么都不留：允许了、取消了（取消一定顺带打断这一轮，那一步的结果和「已中断」已经说了，2026-10-11 项目主人）。
    Nothing,
}

impl Drawer {
    /// 了结以后留什么。
    pub fn report(&self, outcome: &Outcome, texts: &Texts) -> Report {
        match outcome {
            Outcome::Answered(a) => {
                let mut lines = Vec::new();
                for (p, answer) in a.answers.iter().enumerate() {
                    // 几问之间空一行（画成一根空竖线）：三问挤在一起时分不清哪个回答属于哪一问（DR-2 真终端里看过）。
                    if p > 0 {
                        lines.push(String::new());
                    }
                    lines.extend(self.asked_lines(p));
                    let mut said = if empty(answer) {
                        texts.unanswered.clone()
                    } else {
                        said_lines(answer)
                    };
                    if let Some(notes) = &answer.notes {
                        said.push_str(&texts.notes_suffix.replace("{notes}", &inline(notes)));
                    }
                    lines.extend(answer_lines(&said, texts));
                }
                Report::Answers(a.answers.len(), lines)
            }
            Outcome::Cancelled => Report::Nothing,
        }
    }
}

impl Drawer {
    /// 第 `page` 问的原文，一行一段（去掉首尾空白、空行）；原文是空的（参数里没写）照短名、「第 N 题」写（[`Drawer::label`]）。
    fn asked_lines(&self, page: usize) -> Vec<String> {
        let question = self.question_at(page).map_or("", |q| q.question.trim());
        let question = if question.is_empty() {
            self.label(page)
        } else {
            question.to_string()
        };
        question
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }
}

/// 回答排成的几行：第一行照 `answered_line`（「→ {answer}」），下面几行（自己写的话里的换行）照它前面那一截的宽度缩进，
/// 和第一行的字对齐。
pub fn answer_lines(said: &str, texts: &Texts) -> Vec<String> {
    let lead = answer_lead(texts);
    let indent = " ".repeat(unicode_width::UnicodeWidthStr::width(lead.as_str()));
    said.split('\n')
        .enumerate()
        .map(|(i, l)| {
            let l = l.trim_end_matches('\r');
            match i {
                0 => texts.answered_line.replace("{answer}", l),
                _ => format!("{indent}{l}"),
            }
        })
        .collect()
}

/// 回答那一行打头的那一截（`answered_line` 里 `{answer}` 前面的，「→ 」）：画的时候照它认哪几行是回答（`ui/answered_rows.rs`）。
pub fn answer_lead(texts: &Texts) -> String {
    texts
        .answered_line
        .split("{answer}")
        .next()
        .unwrap_or_default()
        .to_string()
}

/// 旧日志里问过人的确认定了以后留什么：允许了的不留，不允许的一行（写了理由的带上）。
pub fn denied(d: &Decided, texts: &Texts) -> Report {
    if d.decision != Decision::Deny {
        return Report::Nothing;
    }
    match d.reason.as_deref() {
        Some(reason) if !reason.is_empty() => {
            let mut lines = reason.lines();
            let first = lines.next().unwrap_or_default().trim_end();
            let more = lines.next().is_some();
            let head = if more {
                format!("{first} {}", crate::sheet::ellipsis())
            } else {
                first.to_string()
            };
            let full = if more {
                reason.to_string()
            } else {
                String::new()
            };
            Report::Denied(texts.denied_with.replace("{reason}", &head), full)
        }
        _ => Report::Denied(texts.denied.clone(), String::new()),
    }
}

fn empty(answer: &Answer) -> bool {
    answer.picked.is_empty() && answer.text.is_none()
}

/// 同 [`said`]，自己写的话里的换行照留（答完留在正文里的那一块分行画，`answer_lines`）。
fn said_lines(answer: &Answer) -> String {
    let mut parts = answer.picked.clone();
    parts.extend(answer.text.as_deref().map(|t| t.trim().to_string()));
    parts.join("、")
}

/// 一道的回答写成一句：选了的用「、」接起来，再接自己写的话。
pub fn said(answer: &Answer) -> String {
    let mut parts = answer.picked.clone();
    parts.extend(answer.text.as_deref().map(inline));
    parts.join("、")
}

/// 写成一行：换行写成 `↵`（照旧版；记号照主题的 `marks.enter`）。
pub fn inline(text: &str) -> String {
    text.trim()
        .replace(['\r', '\n'], &crate::sheet::mark(|m| &m.enter))
}
