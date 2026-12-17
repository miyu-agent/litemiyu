use super::{Shape, shape};

fn only(calls: usize) -> Shape {
    Shape { calls, only: true }
}

fn mixed(calls: usize) -> Shape {
    Shape { calls, only: false }
}

#[test]
fn a_heredoc_patch_is_one_call_and_its_body_is_skipped() {
    // 正文里有 `rm`、`$(…)`、`;`、引号不配对，都不当命令读。
    let command = "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n*** Begin Patch\n*** Add File: a.sh\n+rm -rf x; echo $(date) 'half\n*** End Patch\nEOF";
    assert_eq!(shape(command), only(1));
    // `<<-`：结束那一行前面的制表符不算；CRLF 的行照样认得结束的词。
    assert_eq!(
        shape("litemiyu tool apply_patch <<-END\r\n\tbody 中文😀\r\n\tEND\r\necho done"),
        only(1)
    );
}

#[test]
fn quiet_commands_between_calls_keep_it_tool_only() {
    let command = "date; \"$LITEMIYU_BIN\" tool jobs --action list 2>&1; echo \"== usage ==\"; ${LITEMIYU_BIN} tool session_usage 2>&1 >/dev/null && printf 'ok\\n'";
    assert_eq!(shape(command), only(2));
    // heredoc 经 `cat` 接进管道、here-string、从文件读补丁。
    assert_eq!(
        shape("cat <<EOF | /usr/bin/litemiyu tool apply_patch\nx\nEOF\n"),
        only(1)
    );
    assert_eq!(shape("litemiyu tool view <<< a.png"), only(1));
    assert_eq!(shape("litemiyu tool apply_patch < p.diff"), only(1));
    // 续行、注释。
    assert_eq!(
        shape("litemiyu tool jobs \\\n  --action list # 看看\necho 完"),
        only(1)
    );
}

#[test]
fn anything_else_makes_it_mixed() {
    for (command, calls) in [
        ("litemiyu tool jobs --action list; rm -f x", 1),
        ("rmdir d && \"$LITEMIYU_BIN\" tool history", 1),
        ("litemiyu tool jobs --action list > out.txt", 1),
        ("litemiyu tool jobs --action list &>log", 1),
        ("litemiyu tool jobs --action list >&log", 1),
        ("litemiyu tool view \"$(ls *.png)\"", 1),
        ("litemiyu tool view `ls`", 1),
        ("(litemiyu tool history)", 1),
        ("for f in a b; do litemiyu tool view $f; done", 0),
        ("X=1 litemiyu tool history", 0),
        ("litemiyu tool history &", 1),
        ("cat notes.txt | litemiyu tool apply_patch", 1),
        ("echo hi | tee f.txt; litemiyu tool history", 1),
    ] {
        assert_eq!(shape(command), mixed(calls), "{command}");
    }
}

#[test]
fn queries_are_not_calls() {
    // 只是查：会话不记内层调用，输出只在命令的输出里。
    for command in [
        "litemiyu tool list",
        "litemiyu tool search patch",
        "litemiyu tool",
        "litemiyu tool --help",
        "litemiyu tool apply_patch --help",
        "litemiyu tool agent -h; litemiyu tool history",
    ] {
        assert!(!shape(command).only, "{command}");
    }
    assert_eq!(shape("echo hi; date"), mixed(0));
    assert_eq!(shape(""), mixed(0));
    // 别的程序带 tool 这个词：不是调用。
    assert_eq!(shape("cargo tool apply_patch"), mixed(0));
}
