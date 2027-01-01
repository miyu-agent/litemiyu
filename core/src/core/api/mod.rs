//! 和模型接口打交道的一层：日志的一行怎么编进请求（[`enc`]、[`row`]），回来的流怎么读（[`sse`]）。各种接口自己的字和键在自己的文件里，
//! 会话不认某一种接口的 JSON。

use std::rc::Rc;

use crate::base::fmt;

/// chat 以外的接口才写的一段字，跟着少用的代码放：和常用的只读数据放在一起，只用 chat 的人也多载入一页。
macro_rules! rare {
    ($text:expr) => { $crate::base::split::apart!("cold", $text).as_bytes() };
}
pub(crate) use rare;

pub mod anthropic;
pub mod chat;
mod enc;
pub mod responses;
mod row;
mod sse;

pub use enc::{Enc, HAS_IMG, LIT, NEWLINE, NL};
pub use row::OWN;
#[cfg(test)]
pub use enc::NO_TEXT;
pub use sse::{Call, Piece, Reply, Sse, CUT_SHORT, NOT_A_STREAM, POLICY};

/// 哪一种接口，先后照 [`super::route::DRIVERS`]。加一种要写的，编译器会在每一处 `match` 指出来。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Api {
    #[default]
    Chat,
    Responses,
    Anthropic,
}

/// [`Api::part`] 里的几样：接着的一段字的开头（连着前面的逗号），一张图的开头（到它的种类为止），种类和内容中间的，一张图的收尾。
pub const TEXT: usize = 0;
pub const IMAGE: usize = 1;
pub const BASE: usize = 2;
pub const IMAGE_END: usize = 3;

impl Api {
    /// 工具结果的两段固定的字：编号前面的，输出前面的（连着开头的引号）；收尾是 `"}`。`img` 是图接在它后面：`"}` 收的是
    /// 装字的那一块，图和整条的收尾由 [`crate::core::body`] 接着写。
    pub fn tool(self, output: bool, img: bool) -> &'static [u8] {
        match (self, output) {
            (Api::Chat, false) => chat::TOOL_OPEN,
            (Api::Chat, true) => chat::TOOL_CONTENT,
            (Api::Responses, _) => responses::tool(output, img),
            (Api::Anthropic, _) => anthropic::tool(output, img),
        }
    }

    /// 一整份回答里装着正文的那个数组的键：对方不给流、一次给回整份的，照它认。
    #[cold]
    pub fn whole(self) -> &'static [u8] {
        match self {
            Api::Chat => b"\"choices\"",
            Api::Responses => b"\"output\"",
            Api::Anthropic => b"\"content\"",
        }
    }

    /// 接在地址后面的一截。
    #[inline(never)]
    #[cold]
    pub fn path(self) -> &'static str {
        match self {
            Api::Chat => chat::PATH,
            Api::Responses => responses::PATH,
            Api::Anthropic => anthropic::PATH,
        }
    }

    /// 日志的 `kept` 那一格开头的字（[`responses::MARKED`]），收尾的见 [`responses::kept_end`]。
    #[inline(never)]
    #[cold]
    pub fn kept(self) -> &'static str {
        if self == Api::Anthropic { anthropic::KEPT } else { responses::KEPT }
    }

    /// 对方退回来，说的是带回去的思考它不认：换了密钥、中转站换了账号，或者（anthropic）思考前面的什么变了；以前的日志里有整块
    /// 空白的字的，照原来的几块带回去它也不收，不带思考的就接成一整段。不内联：不然连查找一起抄进平常走的那一段。
    #[inline(never)]
    #[cold]
    pub fn unsealed(self, status: u16, said: &str) -> bool {
        let has = |w: &[u8]| fmt::find(said.as_bytes(), w).is_some();
        status == 400
            && match self {
                Api::Chat => false,
                Api::Responses => has(b"encrypted_content"),
                Api::Anthropic => has(b"signature") || has(b"be modified") || has(b"different conversation") || has(b"whitespace"),
            }
    }
}

/// 索引里的长度照哪种接口、哪一家数的。`who` 是一家的模型在日志里的写法的开头（`"openai/`）：思考、签名只带得回给它的那一家。chat 不看
/// 是哪一家，总是 `None`。
#[derive(Clone, Default, PartialEq)]
pub struct How {
    pub api: Api,
    pub who: Option<Rc<str>>,
    /// 后面跟着调用的话，对方没有说是哪一种的（别家的回答），写成过渡的一句：Meta 不收没有 `phase` 的。
    pub commentary: bool,
    /// 就是给这一家的，它却解不开、不认：思考一个都不带，`phase` 照带。
    pub unsealed: bool,
}

impl How {
    /// 哪一家的都不是：它和谁都不一样，用来说「还没数完」。
    #[cold]
    pub fn nobody(&self) -> How {
        How { who: Some("\n".into()), ..self.clone() }
    }
}
