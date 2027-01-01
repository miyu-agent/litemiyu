//! 界面各模块共用的「排好的一行」和样式。样式只记角色，颜色在输出时由主题换成转义序列。
//! 属于 head 层；text、md、timeline 等都往 `Line` 里写。

/// 一段字的角色。主题（theme.rs）把它换成颜色；加新角色往后面加。
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(u8)]
pub enum Role {
    Text,
    Dim,
    Faint,
    Accent,
    Heading,
    Code,
    Link,
    Quote,
    Thought,
    Error,
    UserBar,
    Border,
    Model,
    Level,
    Chip,
    TableHead,
    /// Markdown 的粗体、斜体。
    Strong,
    Emph,
    Good,
    OnAccent,
    Warn,
    /// 鼠标停在上面时，暗的字、思考的预览（见 [`LIT`]）。
    Hover,
    ThoughtHover,
    /// 代码块里的数字和常量、类型、键、运算符。
    CodeNumber,
    CodeType,
    CodeProperty,
    CodeOperator,
}

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDER: u8 = 4;
pub const STRIKE: u8 = 8;
pub const REVERSE: u8 = 16;
/// 鼠标停在上面：暗的字、思考的预览亮一档。只有 [`Line::over`] 认，它把角色换掉。
pub const LIT: u8 = 32;
/// 是一个文件的块，不改变样子：鼠标停在上面时认它（见 `View::word`）。
pub const FILE: u8 = 64;

/// 底色的角色。
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(u8)]
pub enum Bg {
    None,
    Shade,
    Picked,
    Chip,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct Sty {
    pub role: Role,
    pub attr: u8,
    pub bg: Bg,
    /// 是链接的话，它的地址是第几个（从 1 数，见 `md_table::Table::links`）；0 不是链接，或者没有记下地址。
    pub link: u8,
}

impl Sty {
    pub const fn of(role: Role) -> Sty {
        Sty { role, attr: 0, bg: Bg::None, link: 0 }
    }
    pub const fn with(self, attr: u8) -> Sty {
        Sty { attr: self.attr | attr, ..self }
    }
}

/// [`Line::lead`]：整行都是装饰（框线、步与步之间的连接线）。
pub const DECOR: u16 = u16::MAX;

/// 排好的一行：一段文字，加上「到第几个字节为止用哪种样式」的分段表（按 `end` 升序，最后一段的 `end` 等于 `text.len()`）。
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug))]
pub struct Line {
    pub text: String,
    pub spans: Vec<(u32, Sty)>,
    /// 这一行是上一行折下来的（复制时接回，不加换行）。
    pub joined: bool,
    /// 开头有几个字节是装饰（引用的竖线、列表的记号、一步前面的图标），复制时不带；整行都是的是 [`DECOR`]。
    pub lead: u16,
}

/// 两行画出来是不是一样。链接的地址是第几个看先排过哪些，不比；去哪里另外测（`timeline_link_tests.rs`）。
#[cfg(test)]
impl PartialEq for Line {
    fn eq(&self, l: &Line) -> bool {
        let look = |l: &Line| -> Vec<_> { l.spans.iter().map(|&(end, s)| (end, Sty { link: 0, ..s })).collect() };
        (&self.text, self.joined, self.lead, look(self)) == (&l.text, l.joined, l.lead, look(l))
    }
}

impl Line {
    pub fn new() -> Line {
        Line { text: String::new(), spans: Vec::new(), joined: false, lead: 0 }
    }

    /// 一块的头尾空着的一行：不是内容，复制的时候没有它。
    pub fn pad() -> Line {
        Line { lead: DECOR, ..Line::new() }
    }

    /// 接一段字；和上一段样式相同就并进去。不内联：用它的地方很多，最小构建里抄开了多两千来字节。
    #[inline(never)]
    pub fn push(&mut self, s: &str, sty: Sty) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        self.paint(sty);
    }

    /// 接一段字，截到 `width` 列以内；交回占了几列。
    pub fn cut(&mut self, s: &str, width: usize, sty: Sty) -> usize {
        let from = self.text.len();
        super::text::truncate(s, width, &mut self.text);
        if self.text.len() > from {
            self.paint(sty);
        }
        super::text::width(&self.text[from..])
    }

    /// 接一个图标和它后面的一个空格，后面才是内容。
    #[inline(always)] // 少用的几处也用它，不写的话平常走的代码里另留一份
    pub fn mark(&mut self, icon: char, sty: Sty) {
        super::words::put(icon, " ", &mut self.text);
        self.paint(sty);
        self.lead = self.text.len() as u16;
    }

    /// 第 `a` 到第 `b` 个字节的样式叠上 `attr`；`link` 不是 0 的，都算那个链接的。
    #[cold]
    #[inline(never)]
    pub fn over(&mut self, a: usize, b: usize, attr: u8, link: u8) {
        let (a, b, mut from) = (a as u32, b as u32, 0);
        for (end, sty) in core::mem::take(&mut self.spans) {
            while from < end {
                let (on, mut sty) = (from >= a && from < b, sty);
                if on {
                    match sty.role {
                        Role::Dim if attr & LIT > 0 => sty.role = Role::Hover,
                        // 点开的全文（铺着底色）照旧。
                        Role::Thought if attr & LIT > 0 && sty.bg == Bg::None => sty.role = Role::ThoughtHover,
                        _ => {}
                    }
                    sty = Sty { link: if link > 0 { link } else { sty.link }, ..sty.with(attr) };
                }
                from = if from < a { a } else if on { b } else { end }.min(end);
                self.spans.push((from, sty));
            }
        }
    }

    /// `text` 后面新接上的那一段是什么样式。
    pub fn paint(&mut self, sty: Sty) {
        let end = self.text.len() as u32;
        match self.spans.last_mut() {
            Some(last) if last.1 == sty => last.0 = end,
            _ => self.spans.push((end, sty)),
        }
    }
}
