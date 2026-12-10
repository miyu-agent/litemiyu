//! 测试用的对照（2026-11-28 帮手六十六）：改快以前的读法原样留一份（`Reader` 改名 `Old`），对拍测试拿新的读法逐个事件和它比。
//! 只改了名字、去掉了只给测试数字节的那一处，别的一个字不动。
#![allow(dead_code)] // 照搬的读法里有对拍用不到的方法。

use std::io::{self, BufRead};
use std::mem;

use crate::{BIG_TEXT, Error, MAX_DEPTH, Token, syntax};

mod scan;

/// 下一步该读什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// 一个值：顶层的开头、键后面、数组里逗号后面。
    Value,
    /// 刚开的数组：一个值或者 `]`。
    ArrayFirst,
    /// 刚开的对象：一个键或者 `}`。
    ObjectFirst,
    /// 对象里逗号后面：一定是键。
    Key,
    /// 容器里一个值后面：逗号或者收尾。
    Comma,
    /// 顶层的值读完了。
    Done,
}

/// 栈里的一层：是对象（不是的话是数组）。
const OBJ: u8 = 1;
/// 栈里的一层：[`crate::Reader::object`]、[`crate::Reader::array`] 正把这一层的一个值交给回调，回调不许越过这个值。
const SEALED: u8 = 2;

/// 从 `src` 取一块：读到头交回空的。读的时候被信号打断的照规矩重来。
///
/// 要两次 `fill_buf`：头一次的借用不能在循环里交出去（借用检查认不出来），第二次拿的是已经填好的那一块。
fn fill(src: &mut dyn BufRead) -> Result<&[u8], Error> {
    loop {
        match src.fill_buf() {
            // 读到头的不再读第二次（终端上第二次会等着）。
            Ok([]) => return Ok(&[]),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    src.fill_buf().map_err(Error::Io)
}

/// 流式的拉取式读法。
///
/// 只从 `src` 里取到当前的记号为止（`fill_buf` 成块地看、`consume` 掉用过的），不多吃：顶层的值读完以后，后面的字节还在
/// `src` 里（例如一行一个 JSON 的日志）。数字是例外：要看到数字后面的一个字节才知道它完了，那个字节不吃。
pub(crate) struct Old<'a> {
    src: &'a mut dyn BufRead,
    /// 上一个 `Key`、`Str` 的解码文字，或者 `Number` 的字面。
    text: String,
    /// [`crate::Reader::object`] 交给回调的键放在这里（和 `text` 分开，回调读值时不冲突）。一层对象用一块，读下一个键时复用。
    key: String,
    /// 嵌套的栈：每层一个字节（[`OBJ`]、[`SEALED`]）。
    stack: Vec<u8>,
    expect: Expect,
    /// 吃掉了多少字节。
    pos: u64,
    /// 上一次 [`crate::Reader::head`] 看到的记号，连同那时读到哪、该读什么、栈有几层、最上面一层（2026-11-28 帮手六十三）：这几样都没变的，
    /// 下一个记号还是它，不再去底下取一块、跳一遍空白（偷看一下再读、读对象时先看一眼再读，一个记号要看两三遍）。
    ahead: Option<(u64, Expect, usize, u8, Token)>,
}

impl<'a> Old<'a> {
    /// 从 `src` 读。一个 `Reader` 只读一个顶层的值；读完以后后面只许有空白，[`crate::Reader::finish`] 核对。
    ///
    /// 读一块内存：`let mut s: &[u8] = data; Reader::new(&mut s)`（`&[u8]` 本身就是 [`BufRead`]）。
    pub(crate) fn new(src: &'a mut dyn BufRead) -> Old<'a> {
        Old {
            src,
            text: String::new(),
            key: String::new(),
            stack: Vec::new(),
            expect: Expect::Value,
            pos: 0,
            ahead: None,
        }
    }

    /// 下一个记号。顶层的值读完以后交回 `None`（不再从底下读）。
    // 名字是接口定的；做成 `Iterator` 的话每一项都得是 `Result`，用起来反而绕。
    #[allow(clippy::should_implement_trait)]
    pub(crate) fn next(&mut self) -> Result<Option<Token>, Error> {
        let Some(t) = self.head()? else {
            return Ok(None);
        };
        if self.text.capacity() > BIG_TEXT {
            self.text = String::new();
        } else {
            self.text.clear();
        }
        match t {
            Token::BeginObject | Token::BeginArray => {
                if self.stack.len() >= MAX_DEPTH {
                    return Err(syntax(self.pos, "嵌套太深"));
                }
                self.eat(1);
                let obj = t == Token::BeginObject;
                self.stack.push(if obj { OBJ } else { 0 });
                self.expect = if obj {
                    Expect::ObjectFirst
                } else {
                    Expect::ArrayFirst
                };
            }
            Token::EndObject | Token::EndArray => {
                self.eat(1);
                self.stack.pop();
                self.after_value();
            }
            Token::Key => {
                self.read_text()?;
                self.colon()?;
            }
            Token::Str => {
                self.read_text()?;
                self.after_value();
            }
            Token::Number => {
                self.number(true)?;
                self.after_value();
            }
            Token::True => self.literal(b"true")?,
            Token::False => self.literal(b"false")?,
            Token::Null => self.literal(b"null")?,
        }
        Ok(Some(t))
    }

    /// 偷看下一个记号，不吃掉它。
    ///
    /// 只看记号的头一个字节定类型（例如 `t` 就交回 `True`），后面的字节对不对要到 [`crate::Reader::next`] 读的时候才核对、报错。
    /// 记号前面的空白和逗号会吃掉，记号本身不吃；[`crate::Reader::text`] 不变，还是上一个记号的。
    pub(crate) fn peek(&mut self) -> Result<Option<Token>, Error> {
        self.head()
    }

    /// 上一个 `Key`、`Str` 的解码文字，或者 `Number` 的字面。别的记号以后是空的。
    ///
    /// [`crate::Reader::skip`]、[`crate::Reader::string_into`] 以后也是空的；[`crate::Reader::u64`] 等读数字的以后是那个数的字面。
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// 读到第几个字节了（从 0 数），报错用。
    pub(crate) fn offset(&self) -> u64 {
        self.pos
    }

    /// 跳过下一个值（整个对象、数组也一起跳过）。跳过的字符串不解码进缓冲（不为跳过的长字符串长出缓冲）。
    ///
    /// 跳过的部分照样核对是不是合法的 JSON。下一个不是值（是键、收尾，或者顶层已经读完）算 `Type` 错。
    pub(crate) fn skip(&mut self) -> Result<(), Error> {
        self.text.clear();
        let base = self.stack.len();
        loop {
            let t = self.head()?;
            match t {
                None | Some(Token::Key | Token::EndObject | Token::EndArray)
                    if self.stack.len() == base =>
                {
                    return Err(Error::Type {
                        at: self.pos,
                        wanted: "值",
                    });
                }
                Some(Token::Str) => {
                    self.scan_string(None)?;
                    self.after_value();
                }
                Some(Token::Number) => {
                    self.number(false)?;
                    self.after_value();
                }
                Some(Token::Key) => {
                    self.scan_string(None)?;
                    self.colon()?;
                }
                _ => {
                    self.next()?;
                }
            }
            if self.stack.len() == base {
                return Ok(());
            }
        }
    }

    /// 读一个对象：每个键调一次 `each(键, 读法)`，`each` 要正好读掉（或者 [`crate::Reader::skip`] 掉）这个键的值。
    /// 下一个值不是对象算 `Type` 错。
    ///
    /// `each` 没读掉值就返回（或者只读了一半），或者读过了头（读到下一个键、对象的收尾），算 `Syntax` 错。
    pub(crate) fn object(
        &mut self,
        each: &mut dyn FnMut(&str, &mut Old<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.head()? != Some(Token::BeginObject) {
            return Err(Error::Type {
                at: self.pos,
                wanted: "对象",
            });
        }
        self.next()?;
        let depth = self.stack.len();
        let mut key = mem::take(&mut self.key);
        let mut r = Ok(());
        while r.is_ok() {
            match self.next() {
                Ok(Some(Token::Key)) => {
                    key.clear();
                    key.push_str(&self.text);
                    r = self.call(depth, &mut |rd| each(&key, rd));
                }
                // 对象这一层只会是键或者收尾（`head` 管着）。
                Ok(_) => break,
                Err(e) => r = Err(e),
            }
        }
        self.key = key;
        r
    }

    /// 读一个数组：每个元素调一次 `each(读法)`，`each` 要正好读掉（或者跳过）这个元素。下一个值不是数组算 `Type` 错。
    ///
    /// 没读掉、读过了头，同 [`crate::Reader::object`]，算 `Syntax` 错。
    pub(crate) fn array(
        &mut self,
        each: &mut dyn FnMut(&mut Old<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.head()? != Some(Token::BeginArray) {
            return Err(Error::Type {
                at: self.pos,
                wanted: "数组",
            });
        }
        self.next()?;
        let depth = self.stack.len();
        loop {
            if self.head()? == Some(Token::EndArray) {
                self.next()?;
                return Ok(());
            }
            self.call(depth, each)?;
        }
    }

    /// 读一个字符串值，追加到 `out` 后面。不是字符串算 `Type` 错（不吃掉那个值）。
    pub(crate) fn string_into(&mut self, out: &mut String) -> Result<(), Error> {
        if self.head()? != Some(Token::Str) {
            return Err(Error::Type {
                at: self.pos,
                wanted: "字符串",
            });
        }
        self.text.clear();
        self.decode_into(out)?;
        self.after_value();
        Ok(())
    }

    /// 读一个字符串值。
    pub(crate) fn string(&mut self) -> Result<String, Error> {
        let mut out = String::new();
        self.string_into(&mut out)?;
        Ok(out)
    }

    /// 读一个非负整数。带小数点、指数、负号的，或者放不进 `u64` 的，算 `Type` 错。
    ///
    /// 下一个不是数字的不吃掉；是数字但类型不对的（放不下、带小数点等）已经吃掉了。
    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        let at = self.number_text("非负整数")?;
        let t = &self.text;
        if t.bytes().any(|b| matches!(b, b'.' | b'e' | b'E' | b'-')) {
            return Err(Error::Type {
                at,
                wanted: "非负整数",
            });
        }
        t.parse().map_err(|_| Error::Type {
            at,
            wanted: "放得进 u64 的数",
        })
    }

    /// 读一个整数（可以是负的）。带小数点、指数的，或者放不进 `i64` 的，算 `Type` 错。
    pub(crate) fn i64(&mut self) -> Result<i64, Error> {
        let at = self.number_text("整数")?;
        let t = &self.text;
        if t.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
            return Err(Error::Type {
                at, wanted: "整数"
            });
        }
        t.parse().map_err(|_| Error::Type {
            at,
            wanted: "放得进 i64 的数",
        })
    }

    /// 读一个数（整数也行）。大得超出 `f64` 的（例如 `1e400`）算 `Type` 错。
    pub(crate) fn f64(&mut self) -> Result<f64, Error> {
        let at = self.number_text("数")?;
        match self.text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            _ => Err(Error::Type {
                at,
                wanted: "放得进 f64 的数",
            }),
        }
    }

    /// 读一个布尔。不是布尔算 `Type` 错（不吃掉那个值）。
    pub(crate) fn bool(&mut self) -> Result<bool, Error> {
        match self.head()? {
            Some(t @ (Token::True | Token::False)) => {
                self.next()?;
                Ok(t == Token::True)
            }
            _ => Err(Error::Type {
                at: self.pos,
                wanted: "布尔",
            }),
        }
    }

    /// 下一个值是 `null` 的话吃掉它，交回 `true`；不是的不动，交回 `false`。
    pub(crate) fn null(&mut self) -> Result<bool, Error> {
        if self.head()? == Some(Token::Null) {
            self.next()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// 顶层的值读完以后核对后面只有空白（一直读到底）。顶层的值还没读完就叫它算 `Syntax` 错。
    pub(crate) fn finish(&mut self) -> Result<(), Error> {
        if self.expect != Expect::Done {
            return Err(syntax(self.pos, "顶层的值还没读完"));
        }
        match self.ws()? {
            None => Ok(()),
            Some(_) => Err(syntax(self.pos, "顶层的值后面还有东西")),
        }
    }

    // ---- 以下是内部的 ----

    fn eat(&mut self, n: usize) {
        self.src.consume(n);
        self.pos += n as u64;
    }

    fn top(&self) -> u8 {
        self.stack.last().copied().unwrap_or(0)
    }

    fn after_value(&mut self) {
        self.expect = if self.stack.is_empty() {
            Expect::Done
        } else {
            Expect::Comma
        };
    }

    /// 吃掉空白，交回下一个字节（不吃它）；读到头交回 `None`。
    fn ws(&mut self) -> Result<Option<u8>, Error> {
        loop {
            let buf = fill(&mut *self.src)?;
            if buf.is_empty() {
                return Ok(None);
            }
            match buf
                .iter()
                .position(|&b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
            {
                Some(n) => {
                    let b = buf[n];
                    self.eat(n);
                    return Ok(Some(b));
                }
                None => {
                    let n = buf.len();
                    self.eat(n);
                }
            }
        }
    }

    /// 吃掉空白和逗号，看下一个记号是什么；记号本身一个字节也不吃。
    fn head(&mut self) -> Result<Option<Token>, Error> {
        if let Some((pos, expect, depth, top, t)) = self.ahead
            && pos == self.pos
            && expect == self.expect
            && depth == self.stack.len()
            && top == self.top()
        {
            return Ok(Some(t));
        }
        loop {
            if self.expect == Expect::Done {
                return Ok(None);
            }
            let b = self.ws()?.ok_or(Error::Eof)?;
            let obj = self.top() & OBJ != 0;
            let t = match self.expect {
                Expect::Comma if self.top() & SEALED != 0 => {
                    return Err(syntax(self.pos, "回调读过了交给它的那一个值"));
                }
                Expect::Comma => match b {
                    b',' => {
                        self.eat(1);
                        self.expect = if obj { Expect::Key } else { Expect::Value };
                        continue;
                    }
                    b'}' if obj => Token::EndObject,
                    b']' if !obj => Token::EndArray,
                    _ => return Err(syntax(self.pos, "这里要逗号或者收尾")),
                },
                Expect::ObjectFirst if b == b'}' => Token::EndObject,
                Expect::ObjectFirst | Expect::Key if b == b'"' => Token::Key,
                Expect::ObjectFirst | Expect::Key => {
                    return Err(syntax(self.pos, "这里要一个键（带双引号的字符串）"));
                }
                Expect::ArrayFirst if b == b']' => Token::EndArray,
                _ => match b {
                    b'{' => Token::BeginObject,
                    b'[' => Token::BeginArray,
                    b'"' => Token::Str,
                    b'-' | b'0'..=b'9' => Token::Number,
                    b't' => Token::True,
                    b'f' => Token::False,
                    b'n' => Token::Null,
                    _ => return Err(syntax(self.pos, "这里要一个值")),
                },
            };
            self.ahead = Some((self.pos, self.expect, self.stack.len(), self.top(), t));
            return Ok(Some(t));
        }
    }

    /// 键后面的空白和冒号。
    fn colon(&mut self) -> Result<(), Error> {
        if self.ws()?.ok_or(Error::Eof)? != b':' {
            return Err(syntax(self.pos, "键后面要冒号"));
        }
        self.eat(1);
        self.expect = Expect::Value;
        Ok(())
    }

    /// 把 `each` 交给 `depth` 这一层的一个值，核对它正好读掉了这一个值。
    fn call(
        &mut self,
        depth: usize,
        each: &mut dyn FnMut(&mut Old<'a>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let i = depth - 1;
        self.stack[i] |= SEALED;
        let r = each(self);
        if let Some(level) = self.stack.get_mut(i) {
            *level &= !SEALED;
        }
        r?;
        if self.stack.len() != depth || self.expect != Expect::Comma {
            return Err(syntax(self.pos, "回调没读掉交给它的那一个值"));
        }
        Ok(())
    }
}
