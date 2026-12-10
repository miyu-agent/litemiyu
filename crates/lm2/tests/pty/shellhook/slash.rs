//! shell 集成：旧脚本、长回答、斜杠命令（旧文件第 475～929 行）。

use std::time::Duration;

use lm2_testkit::{Piece, Reply};

use super::{nothing, say, say_sized, say_with, says_part, terminal};
use crate::cli::{Home, Input, serve, stream, until};
use crate::replies::says;

#[test]
fn an_old_script_is_told_to_reopen_the_terminal_and_blank_input_is_nothing() {
    // 坑 A2：开着的 shell 里是升级以前印的脚本（指纹对不上）：照样答，答完说一声。
    let server = serve(vec![stream(says(&["照样答了"]))]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("stale");
    let said = say(
        &home,
        &home.work,
        ("说一句", &token, Some("0000000000000000")),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let (answer, note) = (
        said.shown.find("照样答了").expect("答了"),
        said.shown.find("重新打开终端").expect("说了要重开"),
    );
    assert!(answer < note, "{:?}", said.shown);

    // 空的一句：什么都不办，不算错。
    let said = say(&home, &home.work, ("  ", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert_eq!(server.talks().len(), 1, "没有发请求");

    // 后台的那个进程不是给人敲的：没有控制线的不办。
    let out = home.run(&["shellhook", "worker"], Input::Null);
    assert_eq!(out.code, Some(2), "{out:?}");
    assert_eq!(home.sessions().len(), 1);
}

#[test]
fn a_long_answer_scrolls_into_the_history_whole_and_only_once() {
    // 坑 P3、P4、P17：回答比终端高得多（伪终端只有 12 行），一小段一小段地到。定下来的印进滚动历史、活动区只留还会变的；
    // 表头要等下一行到了才认得出是表格、代码写到一半只到了缩进的那一行——这些还没写完的块不能先印（2026-11-23 在真终端
    // 里看到过：表头多印了一行原文、表格少了上边框、代码行被截断、一行代码印成了空行）。
    let list: String = (1..=30)
        .map(|n| format!("{n}. 这是第 {n} 行。\n"))
        .collect();
    let answer = format!(
        "先说一句。\n\n| 名称 | 用途 |\n|---|---|\n| bin | 放程序 |\n| etc | 放配置 |\n\n```rust\nfn main() {{\n    for name in names {{\n        println!(\"{{name}}\");\n    }}\n}}\n```\n\n{list}\n说完了。"
    );
    // 在最容易印早了的两处各停一会儿（够画好几帧）：表头后面那一行刚到两个字、代码刚到缩进；别的六个字一段、每段之间
    // 停一下，一帧一帧地画出来。
    let pauses = ["| 名称 | 用途 |\n|-", "for name in names {\n        "];
    let mut stream = Vec::new();
    let mut rest = answer.as_str();
    for pause in pauses {
        let cut = rest.find(pause).expect("回答里有这一处") + pause.len();
        let (head, tail) = rest.split_at(cut);
        stream.push(Piece::Bytes(says_part(&[head]).into_bytes()));
        stream.push(Piece::Wait(Duration::from_millis(400)));
        rest = tail;
    }
    let characters: Vec<char> = rest.chars().collect();
    for piece in characters.chunks(6) {
        let piece: String = piece.iter().collect();
        stream.push(Piece::Bytes(says_part(&[&piece]).into_bytes()));
        stream.push(Piece::Wait(Duration::from_millis(4)));
    }
    stream.push(Piece::Bytes(says(&[]).into_bytes()));
    let server = serve(vec![Reply::stream(stream)]);
    let home = Home::new(Some(&server.base_url));
    let said = say_sized(
        &home,
        &home.work,
        (12, 80),
        ("说一大段", &terminal("long"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(80);
    let all = lines.join("\n");
    let at = |needle: &str| {
        let found: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains(needle))
            .map(|(at, _)| at)
            .collect();
        assert_eq!(found.len(), 1, "「{needle}」只出现一次：\n{all}");
        found[0]
    };
    // 表格是画好的表格：有上边框，表头在框里，没有原文的那一行。
    let top = at("┌");
    assert!(lines[top + 1].contains("│ 名称"), "{all}");
    assert!(!all.contains("| 名称 |"), "表头的原文没有先印出来：\n{all}");
    assert_eq!(top + 1, at("名称"), "{all}");
    // 代码一行不少、不截断。
    let code = at("fn main() {");
    assert!(lines[code + 1].contains("for name in names {"), "{all}");
    assert!(lines[code + 2].contains("println!(\"{name}\");"), "{all}");
    // 三十行一行不少、照先后、各一次。
    let mut last = at("先说一句。");
    for n in 1..=30 {
        let line = at(&format!("这是第 {n} 行。"));
        assert!(line > last, "第 {n} 行在前一行的下面：\n{all}");
        last = line;
    }
    assert!(at("说完了。") > last, "{all}");
    assert!(lines.len() > 40, "比终端高得多：{} 行", lines.len());
}

/// 配了两个模型的一家（`m1` 是默认的聊天模型）；按键模式写明方向键：模型的框里打字就搜。
pub(super) fn two_models(base_url: &str) -> String {
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{base_url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\nwindow = 128000\n\n[providers.fake.models.\"m2\"]\nwindow = 64000\n\n[models]\nchat = \"fake/m1\"\n\n\
         [tui]\nkeys = \"arrows\"\n"
    )
}

/// 第 `at` 次对话请求发给哪个模型。
pub(super) fn model_of(talks: &[String], at: usize) -> String {
    let json: serde_json::Value = serde_json::from_str(&talks[at]).expect("请求体是 JSON");
    json["model"].as_str().unwrap_or_default().to_string()
}

#[test]
fn slash_commands_that_only_show_something_print_it_and_come_back() {
    // 坑 C1：斜杠命令在 shell 里原地办，不进全屏。`/help`、`/status` 没有要选的：印一个框就回到提示符，不发请求。
    let server = serve(vec![]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("slash");
    let said = say(&home, &home.work, ("/help", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    let all = lines.join("\n");
    assert!(
        all.contains('╭') && all.contains('╰'),
        "印了一个框：\n{all}"
    );
    assert!(all.contains("/model") && all.contains("/new"), "{all}");
    // 坑 C6：印出来就完的框没有键可按，下边框不写「Esc 关闭」这类按键提示（只是一条线）。
    let plain_bottom = |lines: &[String]| {
        lines
            .iter()
            .filter(|line| line.starts_with('╰'))
            .all(|line| line.chars().all(|c| matches!(c, '╰' | '─' | '╯')))
    };
    assert!(plain_bottom(&lines), "{all}");
    let said = say(&home, &home.work, ("/status", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    let all = lines.join("\n");
    assert!(all.contains('╭') && all.contains("工作目录"), "{all}");
    assert!(plain_bottom(&lines), "{all}");
    // 只在全屏界面里有用的说明一句；`/files`、`/jump` 要在全屏界面里看，告诉人先用 `/tui` 打开。
    for (command, says) in [
        ("/exit", "在 shell 里不起作用"),
        ("/quit", "在 shell 里不起作用"),
        ("/files", "/tui"),
        ("/jump", "/tui"),
    ] {
        let said = say(&home, &home.work, (command, &token, None), &[], nothing);
        assert_eq!(said.code, Some(0), "{command}：{:?}", said.shown);
        let all = said.lines(120).join("\n");
        assert!(all.contains(says), "{command}：{all}");
    }
    // `/loop` 要这个终端留得下进程（`run/step.rs`）：留不下的说一句到全屏界面里用。原来这里靠测试目录深、放套接字的两处地址
    // 碰巧都超长才留不下；SK-1 以后还有 `/tmp` 那一处，这里把数据目录下、测试自己的「/tmp」下的那两处都事先放上链接，三处都用
    // 不了（没设 `XDG_RUNTIME_DIR`）。
    {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata(&home.data).expect("在").uid();
        let blocked = home.data.join("挡");
        let tmp = home.data.join("tmp");
        std::fs::create_dir_all(&blocked).expect("建得了目录");
        std::fs::create_dir_all(&tmp).expect("建得了目录");
        for at in [&home.data, &tmp] {
            // 前面几句放得下套接字的，数据目录下那一处已经建好了：换成链接。
            let place = at.join(format!("litemiyu-{uid}"));
            drop(std::fs::remove_dir_all(&place));
            std::os::unix::fs::symlink(&blocked, &place).expect("链得了");
        }
        let tmp = tmp.display().to_string();
        let said = say_with(
            &home,
            &home.work,
            (40, 120),
            ("/loop 5m 看看", &token, None),
            (&[], &[("LITEMIYU_TEST_TMP", tmp.as_str())]),
            nothing,
        );
        assert_eq!(said.code, Some(0), "/loop：{:?}", said.shown);
        let all = said.lines(120).join("\n");
        assert!(all.contains("全屏界面"), "/loop：{all}");
    }
    // 坑 P13：命令表里没有的写「命令不存在」，不说成要先说一句。
    let said = say(
        &home,
        &home.work,
        ("/sesssions", &token, None),
        &[],
        nothing,
    );
    assert!(said.shown.contains("命令不存在"), "{:?}", said.shown);
    assert!(server.requests().is_empty(), "都没有发请求");
    assert!(home.sessions().is_empty(), "也没有开会话（坑 P12）");
}

#[test]
fn slash_model_opens_a_box_under_the_prompt_and_the_pick_sticks() {
    // 项目主人列的必需品：斜杠命令。`/model` 在提示符下面弹出和全屏一样的框，选了以后这个终端接着说的话用新的模型。
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["第二句的回答"])),
    ]);
    let home = Home::new(None);
    home.write_config(&two_models(&server.base_url));
    let token = terminal("model");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/model", &token, None),
        &[],
        |keys, shown| {
            until("框开了，两个模型都在", || {
                let shown = shown();
                shown.contains("模型") && shown.contains("m1") && shown.contains("m2")
            });
            // 打字筛成只剩 m2，回车换过去。
            keys.write_all(b"m2").expect("敲得进");
            keys.flush().expect("敲得进");
            until("筛成一个", || shown().contains("1 个"));
            keys.write_all(b"\r").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        !lines.iter().any(|line| line.contains('╭')),
        "选完以后框不留在屏幕上：{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("已切换模型：") && line.contains("m2")),
        "留一行结果（坑 C3）：{lines:#?}"
    );
    // 框开着、没有写字的地方的时候光标藏着（不然它停在框的右下角）。
    assert!(said.shown.contains("\u{1b}[?25l"), "{:?}", said.shown);
    let said = say(&home, &home.work, ("第二句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert_eq!(model_of(&talks, 0), "m1");
    assert_eq!(model_of(&talks, 1), "m2", "换过以后用新的模型");
    assert_eq!(home.sessions().len(), 1, "还是这个终端的那个会话");
}

#[test]
fn slash_new_makes_the_next_sentence_start_a_fresh_session() {
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["新会话的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("new");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(&home, &home.work, ("/new", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.lines(120).join("\n").contains("已开始新会话"),
        "留一行结果（坑 C3）：{:?}",
        said.shown
    );
    let said = say(&home, &home.work, ("另起一句", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert_eq!(home.sessions().len(), 2, "新开了一个会话");
    assert!(
        !server.talks()[1].contains("头一句话"),
        "新会话里没有以前的话"
    );
}

#[test]
fn undo_puts_the_sentence_back_and_restore_brings_the_turn_back() {
    let server = serve(vec![stream(says(&["第一句的回答"]))]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("undo");
    let leftover = home.work.join("leftover");
    let left = ["--leftover", &*leftover.to_string_lossy()];
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    // `/undo`：留一行说明，撤回的那一句回到命令行（同全屏放回输入框）。
    let said = say(&home, &home.work, ("/undo", &token, None), &left, nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.lines(120).join("\n").contains("已撤回"),
        "{:?}",
        said.shown
    );
    assert_eq!(
        std::fs::read_to_string(&leftover).expect("写了"),
        "头一句话"
    );
    assert!(
        !home.work.join("leftover.redo").exists(),
        "撤回的不是「在编辑」"
    );
    std::fs::remove_file(&leftover).expect("删得掉");
    // `/restore`：留一行结果。
    let said = say(
        &home,
        &home.work,
        ("/restore", &token, None),
        &left,
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.lines(120).join("\n").contains("已恢复"),
        "{:?}",
        said.shown
    );
    assert!(!leftover.exists());
    assert_eq!(server.talks().len(), 1, "这几条都不发请求");
    assert_eq!(home.sessions().len(), 1);
}

#[test]
fn edit_puts_the_last_sentence_back_and_the_edited_one_replaces_the_turn() {
    // 坑 C4：`/edit` 把上一句放回命令行并记下「在编辑」（旁边的 `.redo` 标记），改完回车（脚本带 `--redo`）是替换上一轮
    // 重来，不是新的一轮。
    let server = serve(vec![
        stream(says(&["第一句的回答"])),
        stream(says(&["改过以后的回答"])),
    ]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("edit");
    let leftover = home.work.join("leftover");
    let left = ["--leftover", &*leftover.to_string_lossy()];
    let said = say(
        &home,
        &home.work,
        ("写错了的一句", &token, None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(&home, &home.work, ("/edit", &token, None), &left, nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert_eq!(
        std::fs::read_to_string(&leftover).expect("写了"),
        "写错了的一句"
    );
    assert!(home.work.join("leftover.redo").exists(), "记下了在编辑");
    let said = say(
        &home,
        &home.work,
        ("改对了的一句", &token, None),
        &["--redo"],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let lines = said.lines(120);
    assert!(
        lines.iter().any(|line| line.contains("改过以后的回答")),
        "{lines:#?}"
    );
    let talks = server.talks();
    assert_eq!(talks.len(), 2);
    assert!(
        talks[1].contains("改对了的一句")
            && !talks[1].contains("写错了的一句")
            && !talks[1].contains("第一句的回答"),
        "上一轮被替换了，不是接在后面：{}",
        talks[1]
    );
    assert_eq!(home.sessions().len(), 1);
}

#[test]
fn rename_export_and_clear_work_from_the_shell_and_leave_a_line() {
    let server = serve(vec![stream(says(&["第一句的回答"]))]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("direct");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    for (command, says) in [
        ("/rename 起个名字", "起个名字"),
        ("/export", "已导出"),
        ("/clear", "已清空"),
    ] {
        let said = say(&home, &home.work, (command, &token, None), &[], nothing);
        assert_eq!(said.code, Some(0), "{command}：{:?}", said.shown);
        let all = said.lines(120).join("\n");
        assert!(all.contains(says), "{command}：{all}");
    }
    let exported: Vec<_> = std::fs::read_dir(&home.work)
        .expect("读得了")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".md"))
        .collect();
    assert_eq!(exported.len(), 1, "导出了一份");
    assert_eq!(server.talks().len(), 1, "这几条都不发请求");
    assert_eq!(home.sessions().len(), 1);
}

#[test]
fn slash_tui_and_config_open_the_full_screen_interface_and_come_back() {
    // 坑 C1 的另一半：只有 `/config`、`/tui` 进全屏。`/tui` 用全屏界面打开这个终端的会话，退出以后回到提示符。
    let server = serve(vec![stream(says(&["第一句的回答"]))]);
    let home = Home::new(Some(&server.base_url));
    let token = terminal("tui");
    let said = say(&home, &home.work, ("头一句话", &token, None), &[], nothing);
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    let said = say(
        &home,
        &home.work,
        ("/tui", &token, None),
        &[],
        |keys, shown| {
            // 进了全屏（备用屏）、这个终端的会话打开了：第一轮的话在里面。
            until("全屏界面打开了这个终端的会话", || {
                let shown = shown();
                shown.contains("\u{1b}[?1049h") && shown.contains("第一句的回答")
            });
            keys.write_all(b"/exit\r").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("\u{1b}[?1049l"), "退出了全屏");
    assert_eq!(home.sessions().len(), 1, "打开的是原来那个会话");
    // `/config`：进配置界面，主菜单按 Esc 退出、回到提示符。没配模型的时候也进得去。
    let fresh = Home::new(None);
    let said = say(
        &fresh,
        &fresh.work,
        ("/config", &terminal("config"), None),
        &[],
        |keys, shown| {
            until("进了全屏", || shown().contains("\u{1b}[?1049h"));
            std::thread::sleep(Duration::from_millis(600));
            keys.write_all(b"\x1b").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("\u{1b}[?1049l"), "退出了全屏");
    // `/help` 没配模型也看得了；说话才要模型。
    let said = say(
        &fresh,
        &fresh.work,
        ("/help", &terminal("nomodel"), None),
        &[],
        nothing,
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(
        said.lines(120).join("\n").contains("/model"),
        "{:?}",
        said.shown
    );
    // 说话要模型：一家供应商都没有的问一句要不要配（`with_no_provider_the_shell_asks_and_any_other_key_cancels`），不配的
    // 退出码同 `ask` 没有模型的那一个。
    let said = say(
        &fresh,
        &fresh.work,
        ("说一句", &terminal("nomodel"), None),
        &[],
        |keys, shown| {
            until("问了要不要配", || {
                shown().contains("litemiyu shellhook uninstall")
            });
            keys.write_all(b"n").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(
        said.code,
        Some(5),
        "没有模型的退出码同 ask：{:?}",
        said.shown
    );
}
