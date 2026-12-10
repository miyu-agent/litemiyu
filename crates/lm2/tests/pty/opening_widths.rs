//! 首次引导在窄窗口里（2026-11-30 帮手一百零五，已知没修的第三条）：进度那一行七步，80、60、50、40 列各看一遍：放不下的照
//! Miyu 逐级收窄，不折成两行、不截这一步的名字；每一步的说明、选项折行，不截字。`SHELL` 指临时目录里的假 zsh、`ZDOTDIR` 也在
//! 那里（第七步「shell 集成」出现，一路回车跳过、什么都不写）。样张照 `LITEMIYU_SHOTS` 存成 `opening-<列>-<第几步>`。

use std::ffi::OsString;

use crate::support::{Options, Session};

const DOWN: &[u8] = b"\x1b[B";
const ESC: &[u8] = b"\x1b";

/// 窗口多高。
const ROWS: u16 = 30;

/// 每一步：进度那一行上的名字、这一屏必须整句看得到的几句（折行可以）。
const STEPS: [(&str, &[&str]); 7] = [
    (
        "操作方式",
        &[
            "操作方式决定在列表里怎样移动和搜索。",
            "方向键用↑↓移动，直接输入文字搜索",
            "Vim用j/k移动，按/开始搜索",
        ],
    ),
    ("图标", &["你看到的是图标，还是方块或乱码？", "方块或乱码"]),
    ("模型", &["已配置：fake/m1"]),
    (
        "AI 提示词",
        &[
            "提示词是每次对话开头交给AI的一段话，AI会按照其中的要求工作。你可以在这里写下希望AI遵守的规则，也可以跳过这一步。",
        ],
    ),
    (
        "用户身份",
        &[
            "用户身份告诉AI你是谁、希望AI用哪种语言回答，AI会据此调整回答方式。你可以只填其中几项，也可以跳过这一步。",
        ],
    ),
    (
        "选择预设",
        &[
            "预设决定AI可以使用的功能，默认预设开启了全部功能。可以新建或编辑预设以专门应对不同的需求。",
            "使用默认预设全部功能",
            "新建自定义预设填写名称并选择功能，建好以后设为默认预设",
        ],
    ),
    (
        "shell 集成",
        &[
            "无缝集成后可以在终端直接和AI对话，无须打开TUI界面。不影响终端原本的功能。",
            "安装到zsh~/zdot/.zshrc",
            "跳过",
        ],
    ),
];

/// 窗口改成 `cols` 列以后左边那一竖条的几行。
fn rows(session: &Session, cols: u16) -> Vec<String> {
    session
        .columns(0, cols)
        .lines()
        .take(usize::from(ROWS))
        .map(str::to_string)
        .collect()
}

/// 去掉空白、边框以后接起来的整屏。
fn joined(rows: &[String]) -> String {
    rows.iter()
        .flat_map(|row| row.chars())
        .filter(|c| !c.is_whitespace() && !matches!(c, '│' | '❯' | '┃'))
        .collect()
}

/// 这一步在四种宽度下各看一遍，看完改回 160 列。
fn look(session: &Session, step: usize) {
    let (name, said) = STEPS[step];
    for cols in [80u16, 60, 50, 40] {
        let mark = session.written();
        session.resize(cols, ROWS);
        session.frame_at(mark, cols);
        let here = format!("◉ {name}");
        session.wait_until(
            &format!("{cols} 列：进度那一行写着这一步的名字"),
            |s| rows(s, cols).get(1).is_some_and(|row| row.contains(&here)),
        );
        let shown = rows(session, cols);
        let screen = shown.join("\n");
        // 进度只占第二行：第三行没有折下来的记号。
        assert!(
            !shown[2].contains('○') && !shown[2].contains('●') && !shown[2].contains(" ─"),
            "{cols} 列：进度折成了两行：\n{screen}"
        );
        // 这一步的名字整个在、一行写得下（行尾没有被截的半截）。
        let progress = shown[1].trim_end();
        assert!(
            unicode_width::UnicodeWidthStr::width(progress) <= usize::from(cols),
            "{cols} 列：\n{screen}"
        );
        let all = joined(&shown);
        for one in said {
            let want: String = one.chars().filter(|c| !c.is_whitespace()).collect();
            assert!(
                all.contains(&want),
                "{cols} 列：没有整句看到「{one}」：\n{screen}"
            );
        }
        session.shot(&format!("opening-{cols}-{}", step + 1));
    }
    let mark = session.written();
    session.resize(160, 45);
    session.frame_at(mark, 160);
}

#[test]
fn each_step_fits_80_60_50_and_40_columns() {
    let first = Session::launch(None, &[], &[]);
    first.wait_for("你喜欢的操作方式", "开头第一屏");
    let paths = crate::support::paths::Paths::under(first.data());
    std::fs::write(
        paths.config_file(),
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"http://127.0.0.1:9/v1\"\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n",
    )
    .expect("写得进");
    first.press(ESC);
    assert!(first.wait_exit());
    let home = first.data().parent().expect("在临时目录里").join("home");
    let zdot = home.join("zdot");
    std::fs::create_dir_all(&zdot).expect("建得了目录");
    let zsh = home.join("zsh");
    std::fs::write(&zsh, "#!/bin/sh\n").expect("写得进");
    let options = Options {
        more_env: vec![
            ("ZDOTDIR".into(), zdot.clone().into_os_string()),
            ("SHELL".into(), OsString::from(&zsh)),
        ],
        ..Options::default()
    };
    let session = first.another_with(&[], &options);
    session.wait_for("你喜欢的操作方式", "开头第一屏：操作方式");
    look(&session, 0);
    session.press_enter();
    session.wait_for("你看到的是图标", "图标");
    look(&session, 1);
    session.press_enter();
    session.wait_for("已配置：fake/m1", "接模型");
    look(&session, 2);
    session.press_enter();
    session.wait_for("提示词是每次对话开头交给 AI", "AI 提示词");
    look(&session, 3);
    session.press(DOWN);
    session.press_enter();
    session.wait_for("用户身份告诉 AI 你是谁", "用户身份");
    look(&session, 4);
    for _ in 0..3 {
        session.press(DOWN);
    }
    session.press_enter();
    session.wait_for("预设决定 AI 可以使用的功能", "选择预设");
    look(&session, 5);
    session.press_enter();
    session.wait_for("安装到 zsh", "shell 集成");
    look(&session, 6);
    session.press_enter();
    session.wait_for("按 Enter 开始对话", "跳过以后到完成那一屏");
    assert!(
        std::fs::read_dir(&zdot).expect("在").next().is_none(),
        "一路回车：ZDOTDIR 里什么都没写"
    );
}
