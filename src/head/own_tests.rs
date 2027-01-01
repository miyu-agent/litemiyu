use super::*;

/// 带着名字的几句逐字节写在这里：AI、它运行的命令看到的都是它们，差一个字，缓存就从头来过。核心的测试用的是另一个名字。
#[test]
fn every_sentence_with_our_name_in_it() {
    let want = [
        concat!("You run in mi ", env!("CARGO_PKG_VERSION"), "."),
        concat!("mi-agent/", env!("CARGO_PKG_VERSION")),
        "MI_AGENT_MODEL=",
        "MI_AGENT_EFFORT=",
        "MI_AGENT_SESSION_LOG=",
        "MI_AGENT_PIN=",
        r#"export MI_AGENT_BIN=/proc/$PPID/exe LITEMIYU_BIN=/proc/$PPID/exe; set -u; eval "unset _command; $_command""#,
        r#" Other tools: \"$MI_AGENT_BIN\" tool list. Executables in .mi-agent/tools/ are tools too."#,
        "Need the result of a background command or subagent? End your turn: it arrives as a message and starts your next turn. No sleep, no polling.\n\nBefore doing a job by hand: `\"$MI_AGENT_BIN\" tool list`, then `\"$MI_AGENT_BIN\" tool <name> --help`.\n",
        r#"<turn-ended reason=\"aborted\">mi stopped unexpectedly and this turn did not finish.</turn-ended>\n"#,
        r#"<turn-ended reason=\"restarted\">A planned restart of mi stopped this turn.</turn-ended>\n"#,
        "mi restarted before the call finished. It may have been partly done.\n",
        "mi restarted before the call ran.\n",
        "$MI_AGENT_SESSION_LOG/log.jsonl",
        " To stop it: `\"$MI_AGENT_BIN\" tool jobs --action stop --id j%`.",
        "cannot tell whose MI_AGENT_KEY is",
    ];
    assert_eq!(WORDS.split_terminator('\0').collect::<Vec<_>>(), want);
    assert_eq!([own!(), own!("HOME"), home!(), title!(), was!(), was!("HOME")], ["mi", "MI_AGENT_HOME", "mi-agent", "mi", "litemiyu", "LITEMIYU_HOME"]);
    // 技能和三份脚本是单独的文件，名字直接写在里面。
    assert!(SKILL.contains(concat!("Write a new ", title!(), " skill")));
}
