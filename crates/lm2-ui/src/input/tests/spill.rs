//! 输入历史内存里只留最近几句、更早的在文件里（`past.rs`，帮手五十八）：翻的范围、先后、翻回来的内容和整份留在内存里
//! （没有文件的那一个，走的是同一份代码、一句都不挪出去）一模一样，重开以后也一样。

use std::path::PathBuf;
use std::time::Duration;

use crate::term::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::super::past::IN_MEMORY;
use super::super::pasted::Block;
use super::super::{Draft, InputBox, Saved};

/// 测试的临时目录：放在仓库的 `target/` 下，不放 `/tmp`。
fn scratch(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/lm2-ui-tests")
        .join(format!("{name}-{}", std::process::id()))
}

fn input(saved: Saved) -> InputBox {
    let mut i = InputBox::new(8, Duration::from_millis(400));
    i.place(Rect::new(0, 0, 60, 8));
    i.keep_history(saved);
    i
}

fn key(i: &mut InputBox, code: KeyCode) {
    i.key(KeyEvent::new(code, KeyModifiers::NONE));
}

/// 发出去的 200 句：多行的、带粘贴块的、带图片块的、命令、连着一样的（只记一次）、各种要转义的字。
fn sent() -> Vec<Draft> {
    (0..200)
        .map(|n| match n % 9 {
            0 => Draft::plain(&format!("第 {n} 句\n第二行\n\n第四行")),
            1 => {
                let text = format!("看看 [粘贴 3 行] 第 {n} 句");
                let mut draft = Draft::plain(&text);
                draft.blocks.push(Block {
                    start: "看看 ".len(),
                    end: "看看 [粘贴 3 行]".len(),
                    text: format!("a\nb\n{n}").into(),
                    path: None,
                    image: false,
                });
                draft
            }
            2 => {
                let mut draft = Draft::plain(&format!("[图片 1] 第 {n} 句"));
                draft.blocks.push(Block {
                    start: 0,
                    end: "[图片 1]".len(),
                    text: "[图片 1]".into(),
                    path: Some(PathBuf::from(format!("/不在/图 {n}.png"))),
                    image: true,
                });
                draft
            }
            3 => Draft::plain(&format!("/loop {n} 写文档")),
            4 => Draft::plain(&format!("引号\" 反斜杠\\ 制表\t 控制\u{1} 表情😀 {n}")),
            // 和上一句一样：只记一次。
            5 => Draft::plain(&format!(
                "引号\" 反斜杠\\ 制表\t 控制\u{1} 表情😀 {}",
                n - 1
            )),
            _ => Draft::plain(&format!("第 {n} 句")),
        })
        .collect()
}

/// 一路往旧的翻到头，再一路往新的翻回来：每翻到一句时框里的样子。多行的那一句先在框里一行一行地走（光标到了第一行、
/// 最后一行再按才翻），所以按到框里换了样子为止，按几下都换不了的是到头了。
fn walk(i: &mut InputBox) -> (Vec<Draft>, Vec<Draft>) {
    let step = |i: &mut InputBox, code: KeyCode| {
        let before = i.draft();
        (0..8).find_map(|_| {
            key(i, code);
            Some(i.draft()).filter(|now| *now != before)
        })
    };
    let mut up = Vec::new();
    while let Some(now) = step(i, KeyCode::Up) {
        up.push(now);
    }
    let mut down = Vec::new();
    while let Some(now) = step(i, KeyCode::Down) {
        down.push(now);
    }
    (up, down)
}

#[test]
fn history_on_disk_browses_the_same_as_in_memory_and_after_a_restart() {
    let dir = scratch("spill");
    let path = dir.join("history.jsonl");
    let mut disk = input(Saved::at(Some(path.clone())));
    let mut memory = input(Saved::default());
    for draft in sent() {
        disk.remember(draft.clone());
        memory.remember(draft);
    }
    assert!(disk.history.in_memory() <= IN_MEMORY, "内存里只留最近几句");
    assert!(
        super::super::past::Past::slot_size() <= 24,
        "只记位置的一句不过 24 字节"
    );
    assert_eq!(
        memory.history.in_memory(),
        memory.history.len(),
        "没有文件的整份留着"
    );
    // 照发的先后反过来，连着一样的只算一次。
    let mut want: Vec<Draft> = Vec::new();
    for draft in sent() {
        if want.last() != Some(&draft) {
            want.push(draft);
        }
    }
    want.reverse();
    let (up, down) = walk(&mut disk);
    assert_eq!(up, want, "一路翻到头一句");
    assert_eq!(
        (up.clone(), down.clone()),
        walk(&mut memory),
        "和整份在内存里的一样"
    );
    assert_eq!(
        down.last().map(|d| d.text.as_str()),
        Some(""),
        "翻过最新一条回到空的框"
    );
    // 框里有字：只翻以它开头的。
    for prefix in ["/loop 1", "第 1", "看看", "引号"] {
        let mut a = input(Saved::at(Some(path.clone())));
        let mut b = input(Saved::default());
        for draft in sent() {
            b.remember(draft);
        }
        a.paste(prefix);
        b.paste(prefix);
        assert_eq!(walk(&mut a), walk(&mut b), "照开头筛：{prefix}");
    }
    // 重开：从文件读回来，翻的和发的时候一样。
    let mut again = input(Saved::at(Some(path.clone())));
    let (up_again, down_again) = walk(&mut again);
    assert_eq!((up_again, down_again), (up, down), "重开以后一样");
    // 找最早的那几句：挑、撤销放回、被退回的排队消息、列表。
    let oldest = sent()[0].clone();
    for i in [&mut disk, &mut again] {
        assert_eq!(i.sent().len(), want.len());
        assert_eq!(
            i.sent().first().map(|s| s.draft.clone()),
            Some(oldest.clone())
        );
        assert_eq!(
            i.sent_by_text(&sent()[1].text),
            Some(sent()[1].clone()),
            "粘贴块一起回来"
        );
        i.editor.take();
        i.pick(&oldest.text);
        assert_eq!(i.draft(), oldest);
        i.editor.take();
        i.put_back(&sent()[1].expand(), &[]);
        assert_eq!(i.draft(), sent()[1], "照发出去时的样子放回");
        i.editor.take();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 记进文件以前、不在一个文件里的：别的会话把文件重写了（行数多过两倍时换一份新的），这一次发的照旧翻得到原样。
#[test]
fn a_rewritten_file_does_not_lose_what_this_session_sent() {
    let dir = scratch("spill-rewrite");
    let path = dir.join("history.jsonl");
    let mut i = input(Saved::at(Some(path.clone())));
    for n in 0..40 {
        i.remember(Draft::plain(&format!("第 {n} 句")));
    }
    // 别的会话起来翻历史：只留 3 条，重写成一份新的文件。
    let other = Saved::at(Some(path.clone()));
    assert_eq!(other.load(3).len(), 3);
    assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 3);
    i.remember(Draft::plain("重写以后"));
    let all: Vec<String> = i.sent().iter().map(|s| s.draft.text.clone()).collect();
    let mut want: Vec<String> = (0..40).map(|n| format!("第 {n} 句")).collect();
    want.push("重写以后".into());
    assert_eq!(all, want);
    std::fs::remove_dir_all(&dir).unwrap();
}

// 加到 crates/lm2-ui/src/input/tests/spill.rs 末尾（帮手六十八，H68-2）。
// 跑法：cargo test -p lm2-ui --lib input::tests::spill::the_first_line_sent_is_not_shown_twice_when_it_repeats_the_file
//
// 这一次头一句发的和文件里原来最后一句一样时：读文件那一步把连着一样的并掉了，认不出「从哪里起是这一次的」，这一次发的
// 几句在输入历史里出现两遍。
#[test]
fn the_first_line_sent_is_not_shown_twice_when_it_repeats_the_file() {
    let dir = scratch("spill-repeat");
    let path = dir.join("history.jsonl");
    {
        let mut before = input(Saved::at(Some(path.clone())));
        before.remember(Draft::plain("早先的一句"));
        before.remember(Draft::plain("你好😀"));
    }
    // 两次发的时刻要分得开（同一毫秒里发的会被当成同一句）。
    std::thread::sleep(Duration::from_millis(5));
    let mut i = input(Saved::at(Some(path.clone())));
    i.remember(Draft::plain("你好😀"));
    i.remember(Draft::plain("再见"));
    let mut seen = Vec::new();
    for _ in 0..6 {
        i.browse(-1);
        let text = i.draft().text;
        if seen.last() != Some(&text) {
            seen.push(text);
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(seen, ["再见", "你好😀", "早先的一句"], "每一句只翻到一次");
}
