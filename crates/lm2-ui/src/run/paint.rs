//! 画一帧（从 `run.rs` 分出来，CF-1 时那个文件过了 500 行）：整帧、快路径、画完以后跟着这一帧的像素坐标和鼠标指针。

use std::io;
use std::time::Instant;

use crate::app::App;
use crate::screen::Screen;
use crate::{pointer, ui};

/// 画一帧：画进缓冲，宽字后面那格清空，只把变了的行写给终端；顺手照这一帧悬停的是不是链接换鼠标指针的样子。
pub(super) fn frame(
    screen: &mut Screen<io::Stdout>,
    app: &mut App,
    pointer: &mut pointer::Pointer,
) -> io::Result<()> {
    // 输入框里的图片块照正文里已有几张接着编号（LM-28）：没有图片块的只是看一眼。
    app.renumber_images();
    // 画进缓冲、收拾宽字、铺底色、换色深，顺手留下随时间变的那几格给快路径（`ui/live.rs`）。
    screen.draw(|buffer| ui::live::frame(buffer, app, Instant::now()))?;
    after(app, pointer)
}

/// 快路径（`ui/live.rs`）：只改随时间变的那几行，写法同整帧。交回走没走成；没走成的什么都没写，照旧整帧画。
pub(super) fn fast(
    screen: &mut Screen<io::Stdout>,
    app: &mut App,
    pointer: &mut pointer::Pointer,
) -> io::Result<bool> {
    let Some(rows) = ui::live::quick(app, Instant::now()) else {
        return Ok(false);
    };
    if !screen.rows(&rows, app.screen.caret)? {
        return Ok(false);
    }
    after(app, pointer)?;
    Ok(true)
}

/// 画完一帧以后：像素坐标、鼠标指针的样子跟着这一帧。
fn after(app: &mut App, pointer: &mut pointer::Pointer) -> io::Result<()> {
    // 抓着滚动条开像素坐标、松开关（Miyu 终端 `main.rs` 画完一帧的 `pixel.sync`）。当场冲出去（LM-45）：原来只写进标准输出的
    // 行缓冲，要等下一帧才写到终端，松开滚动条以后终端还照像素报坐标；按住时退出的，那句「开」排在还原终端之后才写出去
    // （进程退出时标准库冲缓冲），终端就留在像素坐标模式。
    let mut out = crate::term::out::Patient::new(io::stdout());
    app.screen.pixel.sync(&mut out)?;
    pointer.set(app.pointing(), &mut out)?;
    io::Write::flush(&mut out)
}
