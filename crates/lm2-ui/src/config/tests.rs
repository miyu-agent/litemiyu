//! 出厂资源读得进来、几句提示的写法。

use super::Config;

#[test]
fn builtin_resources_parse() {
    let config = Config::builtin().unwrap();
    assert!(config.layout.pad_right >= 1, "行尾的光标要有地方待");
    assert!(config.layout.max_rows >= 1);
    assert!((1..=100).contains(&config.layout.width_percent));
    // 用到时才读的两份（`config/soon.rs`）：每种语言都读得懂。
    let table = crate::language::LanguageTable::builtin().unwrap();
    for code in table.codes() {
        let config = Config::load(&table.find(code).unwrap(), true).unwrap();
        assert!(!config.commands.commands.is_empty(), "{code}");
        assert!(!config.pulse.tiers.is_empty(), "{code}");
    }
}

#[test]
fn nothing_to_compact_is_a_short_hint_not_a_line() {
    // 2026-09-30 项目主人：没必要在正文里打一行，给个简短的通知就行。
    let text = Config::builtin().unwrap().text().clone();
    assert_eq!(
        text.refusal_hints
            .get("nothing_to_compact")
            .map(String::as_str),
        Some("没有可压缩的内容")
    );
}

#[test]
fn no_text_speaks_of_accounts_or_personal_settings() {
    // 2026-10-28 项目主人定只给一个人用（核心 SU-1 到 SU-6）：没有账号、管理员、个人设置这一层了，界面上的字也不许再提。
    let words = [
        "个人设置",
        "终端管理员",
        "管理员模式",
        "账号",
        "personal setting",
        "admin mode",
        "account",
        "個人設定",
        "管理者",
        "アカウント",
    ];
    for (name, json) in [
        ("zh", include_str!("../../../../resources/tui/text/zh.json")),
        ("en", include_str!("../../../../resources/tui/text/en.json")),
        (
            "commands",
            include_str!("../../../../resources/tui/commands.json"),
        ),
    ] {
        let lower = json.to_lowercase();
        let found: Vec<_> = words.iter().filter(|w| lower.contains(*w)).collect();
        assert!(found.is_empty(), "{name} 还在提：{found:?}");
    }
}

#[test]
fn only_the_new_tool_names_are_known() {
    // 2026-10-01 核心改名 agent → subagent、message_agent → send_message，同一天项目主人定不认旧名、不留兼容。
    let config = Config::builtin().unwrap();
    let kinds = &config.timeline.kinds;
    assert!(kinds.get("subagent").is_some() && kinds.get("send_message").is_some());
    assert!(kinds.get("agent").is_none() && kinds.get("message_agent").is_none());
    assert_eq!(
        config.icons.tool_in("agent"),
        config.icons.tool_in("没登记的工具")
    );
    assert_ne!(
        config.icons.tool_in("subagent"),
        config.icons.tool_in("没登记的工具")
    );
}

#[test]
fn loading_does_not_eat_the_callers_stack() {
    // 界面上的字那几份 serde 拆起来一层层的栈帧近 300 KB，读配置另起线程拆（施工 TM-4）：调它的线程只有 64 KB 的栈也读得了。
    // 改回在调用方的线程上拆，这里当场栈溢出。
    let reading = std::thread::Builder::new()
        .stack_size(192 * 1024)
        .spawn(Config::builtin)
        .unwrap();
    let config = reading.join().unwrap().unwrap();
    assert_eq!(config.language.code(), "zh");
}

/// 构建脚本去掉排版空白的那一份（`build.rs`）和原文读出来一模一样：每一份都比，字串里的空白、换行、转义一个不动。
#[test]
fn the_squeezed_resources_read_the_same_as_the_originals() {
    macro_rules! both {
        ($($path:literal),* $(,)?) => {
            [$((
                $path,
                include_str!(concat!("../../../../resources/tui/", $path)),
                tui_json!($path),
            )),*]
        };
    }
    let all = both!(
        "code.json",
        "commands.json",
        "human/basesystem/en.json",
        "human/basesystem/zh.json",
        "human/loop/en.json",
        "human/loop/zh.json",
        "icons/nerd.json",
        "icons/plain.json",
        "languages.json",
        "layout.json",
        "scripts.json",
        "pulse.json",
        "text/en.json",
        "text/zh.json",
        "timeline.json",
    );
    let human = [
        (
            "core/human/zh.json",
            include_str!("../../../../resources/core/human/zh.json"),
            include_str!(concat!(env!("OUT_DIR"), "/core/human/zh.json")),
        ),
        (
            "core/human/en.json",
            include_str!("../../../../resources/core/human/en.json"),
            include_str!(concat!(env!("OUT_DIR"), "/core/human/en.json")),
        ),
    ];
    // ZT-1 起设置页的字、配置项的说明去过空白以后再压成 gzip：解开的那一份同样和原文读出来一模一样。
    let packed: [(&str, &str, String); 4] = [
        (
            "tui/settings/en.json",
            include_str!("../../../../resources/tui/settings/en.json"),
            lm2_core::packed::unpack(tui_packed!("settings/en.json")),
        ),
        (
            "tui/settings/zh.json",
            include_str!("../../../../resources/tui/settings/zh.json"),
            lm2_core::packed::unpack(tui_packed!("settings/zh.json")),
        ),
        (
            "settings/en.json",
            include_str!("../../../../resources/settings/en.json"),
            lm2_core::packed::unpack(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/settings/en.json.gz"
            ))),
        ),
        (
            "settings/zh.json",
            include_str!("../../../../resources/settings/zh.json"),
            lm2_core::packed::unpack(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/settings/zh.json.gz"
            ))),
        ),
    ];
    let unpacked = packed
        .iter()
        .map(|(path, original, text)| (*path, *original, text.as_str()));
    for (path, original, squeezed) in all.into_iter().chain(human).chain(unpacked) {
        let read = |json: &str| crate::json::from_str::<crate::json::Value>(json).expect(path);
        assert_eq!(read(original), read(squeezed), "{path}");
        assert!(squeezed.len() < original.len(), "{path} 去掉了空白");
        assert!(!squeezed.contains("\n "), "{path} 里没有缩进了");
    }
}

/// 自动语言时收起那一行照语言表定的那一种（英文），手动选了哪种照哪种；别的字照界面语言（蓝图「时间线」第 17 条）。
/// 应急模式、文件块、原因的两节也照界面语言读那一份里的那一格。
#[test]
fn each_part_is_read_from_the_right_language() {
    let table = crate::language::LanguageTable::builtin().unwrap();
    let json = |code: &str| -> crate::json::Value {
        let text = match code {
            "zh" => include_str!("../../../../resources/tui/text/zh.json"),
            _ => include_str!("../../../../resources/tui/text/en.json"),
        };
        crate::json::from_str(text).unwrap()
    };
    let auto_summary = table.auto_summary.clone();
    for code in table.codes() {
        let own = json(code);
        let other = json(&auto_summary);
        for auto in [true, false] {
            let config = Config::load(&table.find(code).unwrap(), auto).unwrap();
            let text = config.text();
            let summary = if auto { &other } else { &own };
            assert_eq!(
                text.summary.ran[0],
                summary["summary"]["ran"][0].as_str().unwrap(),
                "{code} {auto}"
            );
            assert_eq!(
                text.summary.thought_for,
                summary["summary"]["thought_for"].as_str().unwrap()
            );
            assert_eq!(text.done, own["done"].as_str().unwrap(), "{code}");
            assert_eq!(
                text.drawer.asking,
                own["drawer"]["asking"].as_str().unwrap(),
                "{code}"
            );
            assert_eq!(
                config.front.paste_label,
                own["paste_label"].as_str().unwrap(),
                "{code}"
            );
            let rescue = config.rescue_words().unwrap();
            assert_eq!(rescue.tag, own["rescue"]["tag"].as_str().unwrap(), "{code}");
            let block = config.file_block_texts().unwrap();
            assert_eq!(
                block.file,
                own["file_block"]["file"].as_str().unwrap(),
                "{code}"
            );
        }
        let why = super::why_table(code).unwrap();
        let hints = own["refusal_hints"].as_object().unwrap();
        assert_eq!(why.hints.len(), hints.len(), "{code}");
        for (key, hint) in hints {
            assert_eq!(why.hints[key], hint.as_str().unwrap(), "{code} {key}");
        }
    }
}

/// 线程数、进程数到了上限（`ulimit -u`、`TasksMax`、`pids.max`；机器正忙的时候）时第一次要界面上别的字（例如引擎线程起不来、
/// 要显示「引擎起不来：……」那一句）：在当前线程上读，不崩（2026-11-28 帮手八十八，LM-29：原来 `expect`，单进程里就是整个
/// 程序结束）。子进程里跑（本测试程序自己，只跑这一条）：先照常造好配置，再用 `prlimit --nproc` 把自己限住，然后要字。
// 用 `prlimit --nproc` 限住线程数，只有 Linux 有（macOS 没有 `prlimit`，`RLIMIT_NPROC` 也只数进程、不数线程）。
#[cfg(target_os = "linux")]
#[test]
fn texts_are_read_on_this_thread_when_no_thread_can_be_started() {
    const PROBE: &str = "LITEMIYU_TEST_NPROC_PROBE";
    const NAME: &str = "config::tests::texts_are_read_on_this_thread_when_no_thread_can_be_started";
    if std::env::var_os(PROBE).is_some() {
        let config = Config::builtin().unwrap();
        let limited = std::process::Command::new("prlimit")
            .arg(format!("--pid={}", std::process::id()))
            .arg("--nproc=1:")
            .status()
            .expect("起得了 prlimit");
        assert!(limited.success(), "限得住线程数");
        // 这时真的再起不了线程（不然下面那句不算数）。
        let probe = std::thread::Builder::new()
            .name("probe".into())
            .spawn(|| ());
        assert!(probe.is_err(), "限住以后起不了线程");
        let text = config.text();
        assert!(
            text.core_failed.contains("{reason}"),
            "{}",
            text.core_failed
        );
        println!("读出了：{}（中文、表情都在：🙂）", text.core_failed);
        return;
    }
    let child = std::process::Command::new(std::env::current_exe().expect("找得到自己"))
        .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
        .env(PROBE, "1")
        .output()
        .expect("起得了子进程");
    let said = String::from_utf8_lossy(&child.stdout).into_owned()
        + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success(), "{:?}\n{said}", child.status);
    assert!(said.contains("1 passed"), "子进程真跑了这一条：{said}");
}
