//! shell 集成：还没配供应商（问要不要配、配置引导；电脑上有 Miyu 的配置也不导入）和装的时候碰上 Miyu 的集成（旧文件第 1644～1851 行）。

use super::{say, say_probed, terminal};
use crate::cli::{Home, Input, miyu_in, serve, stream, until};
use crate::replies::says;

/// 没配供应商时问的那几行（项目主人 2026-11-23 写的原话；2026-12-01 他定：移除的命令单独占一行，能整行复制）。
const ASKED: [&str; 5] = [
    "命令输入错误",
    "您的终端集成了 AI 助手，但是尚未配置可用的供应商，配置好后可以在终端直接打字和 AI 对话，是否要配置？",
    "Enter 键进入配置引导，任意键取消。",
    "如果要移除终端集成，可运行命令：",
    "  litemiyu shellhook uninstall",
];

#[test]
fn with_nothing_configured_miyus_providers_are_not_imported() {
    // MV-2（2026-12-08 项目主人定去掉「从 Miyu 导入」）：LiteMiyu 一家都没配、电脑上有 Miyu 的配置，也照没配供应商办：shell 集成问
    // 要不要配，`ask` 以 5 退出；Miyu 的文件不读，LiteMiyu 的配置、密钥文件都不建。
    let server = serve(vec![]);
    let home = Home::new(None);
    miyu_in(&home, &server.base_url);
    let said = say(
        &home,
        &home.work,
        ("说一句", &terminal("miyu"), None),
        &[],
        |keys, shown| {
            until("问了", || shown().contains(ASKED[4]));
            keys.write_all(b"x").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(5), "没有模型的退出码：{:?}", said.shown);
    assert!(!said.shown.contains("Miyu"), "{:?}", said.shown);
    let out = home.run(&["ask", "问一句"], Input::Null);
    assert_eq!(out.code, Some(5), "{out:?}");
    assert!(out.stderr.contains("没有可用的模型"), "{out:?}");
    assert!(!out.stderr.contains("Miyu"), "{out:?}");
    assert!(server.talks().is_empty(), "没有发请求");
    assert!(!home.data.join("config/config.toml").exists(), "没写配置");
    assert!(!home.data.join("config/secrets.toml").exists(), "没写密钥");
}

#[test]
fn with_no_provider_the_shell_asks_and_any_other_key_cancels() {
    // 一家供应商都没有、也没有 Miyu 的配置：不直接进配置引导（脚本分不出一句话和打错的命令），问一句；按别的键回提示符。
    let server = serve(vec![]);
    let home = Home::new(None);
    let said = say(
        &home,
        &home.work,
        ("gti status", &terminal("unset"), None),
        &[],
        |keys, shown| {
            until("问了", || shown().contains(ASKED[4]));
            keys.write_all(b"x").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(5), "没有模型的退出码：{:?}", said.shown);
    let lines = said.lines(120);
    let at = lines
        .iter()
        .position(|line| line == ASKED[0])
        .unwrap_or_else(|| panic!("五行照原话、照先后：{lines:#?}"));
    assert_eq!(lines[at..at + 5], ASKED, "{lines:#?}");
    assert!(!said.shown.contains("你喜欢的操作方式"), "没有进配置引导");
    assert!(server.talks().is_empty());
    assert!(home.sessions().is_empty(), "没有开会话");
}

#[test]
fn enter_at_the_question_opens_the_setup_guide_and_the_sentence_is_answered_after_it() {
    // 按 `Enter`：前台起配置引导（全屏）；引导关了，这句话再交一次，配好了的照常回答。这里不在引导里一步步配：引导
    // 开着的时候把配置写好（等于在里面配好了），第一屏按 `Esc` 退出引导。
    let server = serve(vec![stream(says(&["配好以后答的"]))]);
    let home = Home::new(None);
    let base_url = server.base_url.clone();
    let configured = home.data.clone();
    let said = say(
        &home,
        &home.work,
        ("帮我看看", &terminal("setup"), None),
        &[],
        move |keys, shown| {
            until("问了", || shown().contains(ASKED[4]));
            keys.write_all(b"\r").expect("敲得进");
            keys.flush().expect("敲得进");
            until("配置引导开了", || {
                shown().contains("你喜欢的操作方式")
            });
            let paths = crate::support::paths::Paths::under(&configured);
            std::fs::create_dir_all(&paths.config).expect("建得了配置那一处");
            std::fs::write(paths.config_file(), crate::cli::config(&base_url)).expect("写得进");
            keys.write_all(b"\x1b").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(0), "{:?}", said.shown);
    assert!(said.shown.contains("配好以后答的"), "{:?}", said.shown);
    assert_eq!(said.shown.matches(ASKED[0]).count(), 1, "只问一次");
    assert_eq!(server.talks().len(), 1);
    assert!(server.talks()[0].contains("帮我看看"), "交的还是那句话");
}

#[test]
fn leaving_the_setup_guide_without_a_provider_comes_back_quietly() {
    // 按了 `Enter` 进引导、没配就退出来：回提示符，不再问、也不再说一遍没有模型。
    let server = serve(vec![]);
    let home = Home::new(None);
    let said = say(
        &home,
        &home.work,
        ("帮我看看", &terminal("left"), None),
        &[],
        |keys, shown| {
            until("问了", || shown().contains(ASKED[4]));
            keys.write_all(b"\r").expect("敲得进");
            keys.flush().expect("敲得进");
            until("配置引导开了", || {
                shown().contains("你喜欢的操作方式")
            });
            keys.write_all(b"\x1b").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(said.code, Some(5), "{:?}", said.shown);
    assert_eq!(said.shown.matches(ASKED[0]).count(), 1, "只问一次");
    assert!(!said.shown.contains("没有可用的模型"), "{:?}", said.shown);
    assert!(server.talks().is_empty());
}

#[test]
fn keys_typed_before_the_question_are_kept_for_the_command_line() {
    // 清单丁 6（2026-11-28 帮手八十二）：打错一个命令、提前按了回车，又接着敲好了下一条。原来问以前把终端的输入整个清掉，
    // 那一条没了；现在只吞掉最前面那个回车（不当成回答，不进引导），别的写进放提前敲的字的文件、放回命令行。
    let server = serve(vec![]);
    let home = Home::new(None);
    let leftover = home.work.join("leftover");
    let said = say_probed(
        &home,
        &home.work,
        (40, 120),
        ("gti status", &terminal("ahead"), None),
        (&["--leftover", &leftover.to_string_lossy()], &[]),
        "\rls 提前敲的-🙂\r".as_bytes(),
        |keys, shown, _, _| {
            until("问了", || shown().contains(ASKED[4]));
            keys.write_all(b"x").expect("敲得进");
            keys.flush().expect("敲得进");
        },
    );
    assert_eq!(
        said.code,
        Some(5),
        "提前的回车不算回答，按 x 取消：{:?}",
        said.shown
    );
    assert!(!said.shown.contains("你喜欢的操作方式"), "没有进配置引导");
    assert_eq!(
        std::fs::read_to_string(&leftover).ok().as_deref(),
        Some("ls 提前敲的-🙂"),
        "提前敲的那一条留着"
    );
    assert!(server.talks().is_empty());
}

#[test]
fn install_takes_over_a_dead_or_named_miyu_integration_and_refuses_a_live_one() {
    // 项目主人 2026-11-23 问的：旧版 Miyu 被卸掉以后，它的终端集成还留在 fish 的 conf.d 里，一按回车就出错。装的时候：
    // `miyu` 已经不在了的，停用它留下的那一份再装；`miyu` 还在的不装（两份会各发一遍），写了 `--replace` 才换。
    let home = Home::new(None);
    let conf = home.home.join(".config/fish/conf.d");
    std::fs::create_dir_all(&conf).expect("建得了目录");
    let old = conf.join("miyu.fish");
    let ours = conf.join("litemiyu-shellhook.fish");
    let moved = conf.join("miyu.fish.replaced-by-litemiyu");
    let bin = home.home.join("bin");
    std::fs::create_dir_all(&bin).expect("建得了目录");
    let install = |extra: &[&str]| {
        let mut args = vec!["shellhook", "install", "--shell", "fish"];
        args.extend_from_slice(extra);
        let mut command = home.command(&args);
        // `PATH` 只有这一个目录：上面有没有 `miyu` 由测试定（本机的 /usr/bin 里可能真有一个）。
        command.env("PATH", &bin);
        crate::cli::run(&mut command, Input::Null)
    };

    // `miyu` 还在：不装，说怎么办。
    std::fs::write(&old, "bind enter __miyu_accept_line\n").expect("写得进");
    std::fs::write(bin.join("miyu"), "").expect("写得进");
    let out = install(&[]);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("旧版 Miyu 的终端集成也装在"), "{out:?}");
    assert!(out.stderr.contains("--replace"), "说了怎么换：{out:?}");
    assert!(old.exists() && !ours.exists(), "什么都没动");

    // 写了 `--replace`：旧的改名留着，装上自己的。
    let out = install(&["--replace"]);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("已停用 Miyu 的终端集成"), "{out:?}");
    assert!(!old.exists() && moved.exists() && ours.exists(), "{out:?}");

    // `miyu` 已经不在了：不用写 `--replace`，停用它留下的那一份再装。
    std::fs::remove_file(&ours).expect("删得了");
    std::fs::remove_file(&moved).expect("删得了");
    std::fs::remove_file(bin.join("miyu")).expect("删得了");
    std::fs::write(&old, "bind enter __miyu_accept_line\n").expect("写得进");
    let out = install(&[]);
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(out.stdout.contains("已停用 Miyu 的终端集成"), "{out:?}");
    assert!(!old.exists() && moved.exists() && ours.exists(), "{out:?}");
    assert_eq!(
        std::fs::read_to_string(&moved).expect("读得了"),
        "bind enter __miyu_accept_line\n",
        "旧的那一份东西还在"
    );
}
