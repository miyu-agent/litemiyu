//! 只留一截的行。一条内容可以有几千行（一条长回答、一步点开的全文）：排的时候行数照数，只有落在要的那一截里的
//! 行真的留下；另记「记号」，以后从最近的记号接着排，不用从头来。属于 head 层；md、timeline 都往 `Win` 里排。

use super::style::Line;
use crate::base::split::lean;

/// 一行上的标记：槽里画什么、点它是点了什么、铺不铺底色（timeline 解释）。
#[derive(Clone, Copy, Default)]
pub struct Meta {
    pub hit: u16,
    pub gut: u8,
    pub shade: bool,
}

/// 可以接着排的一处：源里的偏移、到这里排了几行，和接着排要的一点状态（`kind`、`aux` 由各种排法自己解释）。
/// 这以前的行不会再变，从这里排起不用看前面的源。
#[derive(Clone, Copy, Default)]
pub struct Mark {
    pub off: u32,
    pub rows: u16,
    pub kind: u8,
    pub aux: u32,
}

const _: () = assert!(core::mem::size_of::<Mark>() == 12);

/// 记号之间至少隔这么多字节的源。
pub const GAP: u32 = 4096;

pub struct Win<'a> {
    pub rows: &'a mut Vec<Line>,
    pub meta: &'a mut Vec<Meta>,
    /// `rows` 的头一行是这一条的第几行；下一行是第几行。
    pub at: usize,
    pub row: usize,
    /// 要的那一截。
    pub lo: usize,
    pub hi: usize,
    /// 不是 0：只要最后这么多行，前面的边排边丢。
    pub keep: usize,
}

impl Win<'_> {
    pub fn push(&mut self, line: Line, meta: Meta) {
        if (self.lo..self.hi).contains(&self.row) {
            if self.keep > 0 && self.rows.len() >= 2 * self.keep {
                self.drop_front(self.rows.len() - self.keep);
            }
            if self.rows.is_empty() {
                self.at = self.row;
            }
            self.meta.push(meta);
            self.rows.push(line);
        }
        self.row += 1;
    }

    /// 下一行在要的那一截外面：只数、不排，交回 true。
    pub fn skip(&mut self) -> bool {
        let out = !(self.lo..self.hi).contains(&self.row);
        self.row += out as usize;
        out
    }

    /// 下一行已经在手里。
    pub fn held(&self) -> bool {
        self.row.wrapping_sub(self.at) < self.rows.len()
    }

    /// 下一行已经在手里（见 [`Win::held`]），换掉它。
    #[lean]
    pub fn swap(&mut self, line: Line, meta: Meta) {
        let k = self.row - self.at;
        (self.rows[k], self.meta[k]) = (line, meta);
        self.row += 1;
    }

    pub fn drop_front(&mut self, n: usize) {
        self.rows.drain(..n);
        self.meta.drain(..n);
        self.at += n;
    }

    pub fn clear(&mut self, at: usize) {
        self.rows.clear();
        self.meta.clear();
        self.at = at;
    }

    /// 退回到第 `row` 行：这一趟里它和它以后排的行不算数。这一趟以前就留着的（在 `lo` 前面）不动。
    pub fn rewind(&mut self, row: usize) {
        let n = row.max(self.lo).saturating_sub(self.at).min(self.rows.len());
        self.rows.truncate(n);
        self.meta.truncate(n);
        self.row = row;
    }

    /// 跳到第 `row` 行接着排，中间的行不排（往回跳就是退回）。跳过的行里有本来要留的（只要最后几行的时候），
    /// 手里的就从这里重新攒。
    pub fn jump(&mut self, row: usize) {
        if row < self.row {
            return self.rewind(row);
        }
        if row > self.row && (self.lo..self.hi).contains(&self.row) {
            self.clear(row);
        }
        self.row = row;
    }
}
