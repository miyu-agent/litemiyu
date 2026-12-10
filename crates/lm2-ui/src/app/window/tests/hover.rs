//! LM-14（审计 v4 的红测试，2026-11-28 帮手八十七搬来）：输入历史列表（`Ctrl+R`）开着时，指针在列表上动一下（终端开了 1003，任何移动都报），`history_mouse`
//! 先 `list_items().0.into_owned()`，把整份历史连同粘贴块的原文深拷一遍。这里量「动一下」多要了多少内存：子进程里跑
//! （别的测试同时分配会搅乱峰值），动之前把峰值清成当前（`/proc/self/clear_refs` 写 5），动一下以后看 `VmHWM` 涨了多少。

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use crate::app::App;
use crate::config::Config;
use crate::core::Core;
use crate::input::{Draft, Piece};

fn status_kb(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("读得了 status");
    status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|rest| rest.trim().trim_end_matches("kB").trim().parse().ok())
        .expect("有这一项")
}

/// 记 `n` 句、每句带一块 `bytes` 字节左右的粘贴（中文的日志），开列表、画一帧；交回界面和块的原文一共多少字节。
fn opened(n: usize, bytes: usize) -> (App, usize) {
    let mut app = App::new(
        Config::builtin().expect("出厂的配置读得懂"),
        Core::new(|_| true),
    );
    let line = "编译日志：链接器报错，未定义的符号在第几行。\n";
    let body = line.repeat(bytes / line.len() + 1);
    let mut total = 0;
    for i in 0..n {
        let label = "[粘贴 1 行]";
        let text = format!("{label} 第 {i} 次看看这段日志");
        let block = format!("{i}{body}");
        total += block.len();
        let piece = Piece {
            label: label.into(),
            full: block.into(),
            image: false,
            file: None,
        };
        let draft = Draft::from_pasted(&text, &[piece]);
        assert_eq!(draft.blocks.len(), 1, "收成了一块");
        app.typing.input.remember(draft);
    }
    app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(app.typing.history.open, "Ctrl+R 开了列表");
    let mut buffer = Buffer::empty(Rect::new(0, 0, 100, 40));
    crate::ui::draw(&mut crate::ui::Frame::new(&mut buffer), &mut app);
    (app, total)
}

#[test]
fn audit_v4_lm14_hovering_the_open_history_list_does_not_copy_every_pasted_block() {
    const PROBE: &str = "LITEMIYU_TEST_LM14_PROBE";
    let name = "app::window::tests::hover::audit_v4_lm14_hovering_the_open_history_list_does_not_copy_every_pasted_block";
    if std::env::var_os(PROBE).is_none() {
        let child = std::process::Command::new(std::env::current_exe().expect("找得到自己"))
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(PROBE, "1")
            .output()
            .expect("起得了子进程");
        let said = String::from_utf8_lossy(&child.stdout).into_owned()
            + &String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success(), "{:?}\n{said}", child.status);
        assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
        return;
    }
    let mut worst = (0u64, 0usize);
    for n in [50, 100, 200] {
        let (mut app, total) = opened(n, 200 * 1024);
        let menu = app.screen.areas.menu_text;
        assert!(menu.width > 0 && menu.height > 0, "列表画出来了：{menu:?}");
        let before = status_kb("VmRSS:");
        std::fs::write("/proc/self/clear_refs", "5").expect("清得了峰值");
        let started = std::time::Instant::now();
        for k in 0..5u16 {
            let moved = MouseEvent {
                kind: MouseEventKind::Moved,
                column: menu.x + 1 + (k % 2),
                row: menu.y + menu.height / 2,
                modifiers: KeyModifiers::NONE,
            };
            app.mouse(moved);
        }
        let took = started.elapsed() / 5;
        let grown = status_kb("VmHWM:").saturating_sub(before) * 1024;
        println!(
            "历史 {n} 句、块的原文共 {} MB：指针动一下峰值多要 {} MB，一下约 {took:?}",
            total >> 20,
            grown >> 20
        );
        worst = (grown, total);
    }
    let (grown, total) = worst;
    assert!(
        (grown as usize) < total / 4,
        "指针在列表上动一下，峰值内存涨了 {} MB（块的原文一共 {} MB）：整份历史被拷了一遍",
        grown >> 20,
        total >> 20
    );
}
