//! shell 集成收尾的那几秒（2026-11-28 帮手八十二，清单甲 3）：答完以后会话收尾（日志落盘、放锁）最多等 3 秒（原来 30 秒），
//! 这期间终端已经还原，`Ctrl+C` 照常是信号，按了当场退（退出码 130），不再是原始模式下没人读的一个字节。
//!
//! 盘卡住不好造：用测试的口子 `LITEMIYU_TEST_CLOSE_STALL_MS` 让收尾一开始先卡住（最多到期限）。

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::{say_probed, terminal};
use crate::cli::{Home, serve, stream, until};
use crate::replies::says;

#[test]
fn ctrl_c_while_the_session_is_closing_ends_it_at_once() {
    let server = serve(vec![stream(says(&["收尾以前的回答 🙂"]))]);
    let home = Home::new(Some(&server.base_url));
    let pressed = Cell::new(None);
    let said = say_probed(
        &home,
        &home.work,
        (40, 120),
        ("说一句话", &terminal("closing"), None),
        (&[], &[("LITEMIYU_TEST_CLOSE_STALL_MS", "20000")]),
        b"",
        |keys, shown, _, signals_on| {
            until("答了", || shown().contains("收尾以前的回答"));
            // 收尾以前前台把终端改回了原样：`Ctrl+C` 是信号。
            until("收尾的时候终端还原了", signals_on);
            pressed.set(Some(Instant::now()));
            keys.write_all(b"\x03").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    let took = pressed.get().expect("按过 Ctrl+C").elapsed();
    assert_eq!(said.code, Some(130), "照 Ctrl+C 退：{:?}", said.shown);
    assert!(
        took < Duration::from_millis(2500),
        "不等收尾到点（3 秒）：{took:?}"
    );
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("收尾以前的回答 🙂")),
        "回答照样留在屏幕上：{lines:#?}"
    );
}

/// 终端 `device` 现在是不是照常处理 `Ctrl+C`（`ISIG` 开着，前台不在原始模式）：照设备名另开一份、不当控制终端，看它的模式。
pub(super) fn signals_on(device: Option<&std::path::Path>) -> bool {
    use rustix::fs::{Mode, OFlags, open};
    device
        .and_then(|device| open(device, OFlags::RDONLY | OFlags::NOCTTY, Mode::empty()).ok())
        .and_then(|fd| rustix::termios::tcgetattr(&fd).ok())
        .is_some_and(|modes| {
            modes
                .local_modes
                .contains(rustix::termios::LocalModes::ISIG)
        })
}
