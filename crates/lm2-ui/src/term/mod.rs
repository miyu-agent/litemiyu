//! 终端那一层（终端只用 termios 和 ANSI 转义，会引入系统差异的地方集中在这里）：
//! 原来是 crossterm 0.29，它带进来 mio（Linux 上是 epoll）、parking_lot 一串依赖，这里换成自己写的，界面的行为不变。
//!
//! - [`event`]：事件的类型（名字、字段同 crossterm 0.29 的，界面只改了 `use` 那一行）和读事件（[`event::poll`]、
//!   [`event::read`]）；
//! - [`terminal`]：原始模式、终端大小、问认不认 kitty 键盘协议，和写出去的那几句转义（同 crossterm 逐字节一样）。
//!
//! 字节怎么认成事件在 `parse.rs`（kitty 键盘协议在 `kitty.rs`，鼠标在 `mouse.rs`），照 crossterm `event/sys/unix/parse.rs`
//! 一条条搬，认不出的也照它（丢掉这一截，从下一个字节重新认）；和 crossterm 拿随机的字节串逐个对照过。读终端、等窗口变
//! 大小在 `source.rs`。按位的标记（修饰键）在 `flags.rs`，不另加 `bitflags`。
//!
//! 收到要结束的信号以后怎么退（装处理函数、第二次直接退、看门的线程）在 [`signals`]，全屏、`ask`、shell 集成共用。
//!
//! 终端的前台被工具起的命令抢走了怎么拿回来在 [`front`]（读终端、改终端模式以前先看一眼）。
//!
//! 全屏界面不用 ratatui 的 `Backend`（`screen.rs` 自己写 ANSI，ratatui 不开 crossterm 的功能），所以这里也不实现它。

pub mod event;
mod flags;
pub mod front;
mod kitty;
mod mouse;
pub mod out;
mod parse;
pub mod signals;
mod source;
pub mod terminal;
