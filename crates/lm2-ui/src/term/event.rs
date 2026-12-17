//! 终端的事件：名字、字段、比较的规矩同 crossterm 0.29 的 `crossterm::event`（只留界面和解析用得到的），读事件见
//! [`poll`]、[`read`]。

use super::flags::flags;

pub use super::source::{attributes_ended, esc_due, owe_attributes, poll, prepare, read};

/// 终端来的一件事。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Hash)]
pub enum Event {
    /// 终端窗口得了焦点（`CSI I`）。
    FocusGained,
    /// 终端窗口丢了焦点（`CSI O`）。
    FocusLost,
    /// 按了一个键。
    Key(KeyEvent),
    /// 鼠标。
    Mouse(MouseEvent),
    /// 粘贴进来的一段字（括号粘贴）。
    Paste(String),
    /// 窗口变了大小：几列、几行。
    Resize(u16, u16),
}

/// 一次鼠标的事。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub struct MouseEvent {
    /// 哪一种。
    pub kind: MouseEventKind,
    /// 第几列，从 0 数。
    pub column: u16,
    /// 第几行，从 0 数。
    pub row: u16,
    /// 同时按着的修饰键。
    pub modifiers: KeyModifiers,
}

/// 鼠标的事是哪一种。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum MouseEventKind {
    /// 按下。
    Down(MouseButton),
    /// 松开。
    Up(MouseButton),
    /// 按着拖。
    Drag(MouseButton),
    /// 没按着挪。
    Moved,
    /// 滚轮往下。
    ScrollDown,
    /// 滚轮往上。
    ScrollUp,
    /// 滚轮往左。
    ScrollLeft,
    /// 滚轮往右。
    ScrollRight,
}

/// 鼠标的哪个键。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum MouseButton {
    /// 左键。
    Left,
    /// 右键。
    Right,
    /// 中键。
    Middle,
}

flags! {
    /// 修饰键（同 crossterm 的位）。
    KeyModifiers {
        /// Shift。
        SHIFT = 0b0000_0001;
        /// Ctrl。
        CONTROL = 0b0000_0010;
        /// Alt。
        ALT = 0b0000_0100;
        /// Super。
        SUPER = 0b0000_1000;
        /// Hyper。
        HYPER = 0b0001_0000;
        /// Meta。
        META = 0b0010_0000;
        /// 没有修饰键。
        NONE = 0b0000_0000;
    }
}

impl KeyModifiers {
    /// 一样都没有。
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// `other` 里有一样有。
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

flags! {
    /// 键的状态（kitty 键盘协议才报）。
    KeyEventState {
        /// 小键盘上的键。
        KEYPAD = 0b0000_0001;
        /// 大写锁开着。
        CAPS_LOCK = 0b0000_0010;
        /// 数字锁开着。
        NUM_LOCK = 0b0000_0100;
        /// 没有。
        NONE = 0b0000_0000;
    }
}

/// 按下、按住重复、松开（kitty 键盘协议才分得出后两种）。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum KeyEventKind {
    /// 按下。
    Press,
    /// 按住重复。
    Repeat,
    /// 松开。
    Release,
}

/// 按了一个键。比较、哈希同 crossterm：先把大小写和 Shift 对齐（`Char('A')` 和 `Char('a')`+Shift 算同一个键）。
#[derive(Debug, PartialOrd, Clone, Copy)]
pub struct KeyEvent {
    /// 哪个键。
    pub code: KeyCode,
    /// 同时按着的修饰键。
    pub modifiers: KeyModifiers,
    /// 按下、重复还是松开。
    pub kind: KeyEventKind,
    /// 键的状态。
    pub state: KeyEventState,
}

impl KeyEvent {
    /// 按下一个键。
    pub const fn new(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new_with_kind_and_state(code, modifiers, KeyEventKind::Press, KeyEventState::NONE)
    }

    /// 按下、重复或者松开一个键。
    pub const fn new_with_kind(
        code: KeyCode,
        modifiers: KeyModifiers,
        kind: KeyEventKind,
    ) -> KeyEvent {
        KeyEvent::new_with_kind_and_state(code, modifiers, kind, KeyEventState::NONE)
    }

    /// 四样都给。
    pub const fn new_with_kind_and_state(
        code: KeyCode,
        modifiers: KeyModifiers,
        kind: KeyEventKind,
        state: KeyEventState,
    ) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind,
            state,
        }
    }

    /// 大小写和 Shift 对齐：ASCII 的大写字母一定带 Shift；带了 Shift 的字母换成大写（同 crossterm 的 `normalize_case`）。
    fn normalize_case(mut self) -> KeyEvent {
        let KeyCode::Char(c) = self.code else {
            return self;
        };
        if c.is_ascii_uppercase() {
            self.modifiers.insert(KeyModifiers::SHIFT);
        } else if self.modifiers.contains(KeyModifiers::SHIFT) {
            self.code = KeyCode::Char(c.to_ascii_uppercase());
        }
        self
    }
}

impl From<KeyCode> for KeyEvent {
    fn from(code: KeyCode) -> Self {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
}

impl PartialEq for KeyEvent {
    fn eq(&self, other: &KeyEvent) -> bool {
        let (a, b) = (self.normalize_case(), other.normalize_case());
        a.code == b.code && a.modifiers == b.modifiers && a.kind == b.kind && a.state == b.state
    }
}

impl Eq for KeyEvent {}

impl std::hash::Hash for KeyEvent {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let key = self.normalize_case();
        key.code.hash(state);
        key.modifiers.hash(state);
        key.kind.hash(state);
        key.state.hash(state);
    }
}

/// 媒体键（kitty 键盘协议）。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum MediaKeyCode {
    Play,
    Pause,
    PlayPause,
    Reverse,
    Stop,
    FastForward,
    Rewind,
    TrackNext,
    TrackPrevious,
    Record,
    LowerVolume,
    RaiseVolume,
    MuteVolume,
}

/// 单按一个修饰键（kitty 键盘协议）。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum ModifierKeyCode {
    LeftShift,
    LeftControl,
    LeftAlt,
    LeftSuper,
    LeftHyper,
    LeftMeta,
    RightShift,
    RightControl,
    RightAlt,
    RightSuper,
    RightHyper,
    RightMeta,
    IsoLevel3Shift,
    IsoLevel5Shift,
}

/// 哪个键（同 crossterm 的 `KeyCode`）。
#[derive(Debug, PartialOrd, PartialEq, Eq, Clone, Copy, Hash)]
pub enum KeyCode {
    Backspace,
    Enter,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Tab,
    /// Shift+Tab。
    BackTab,
    Delete,
    Insert,
    /// 功能键 F1、F2……
    F(u8),
    /// 一个字。
    Char(char),
    /// 空键：读终端从来认不出它（crossterm 在 Unix 上也一样），界面的测试拿它当一个什么都不做的键。
    #[cfg(test)]
    Null,
    Esc,
    CapsLock,
    ScrollLock,
    NumLock,
    PrintScreen,
    Pause,
    Menu,
    /// 小键盘中间的 5（数字锁关着时）。
    KeypadBegin,
    Media(MediaKeyCode),
    Modifier(ModifierKeyCode),
}
