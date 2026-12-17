//! CT-7a3：外层 `shell` 里经命令改的文件，侧边栏「文件修改」里删掉的文件写删了几行（原来是 `+0 -0`；CT-9c 起照时间线写
//! 「已删除 · -3」）；这一段收起时那一行把内层改的文件数和加减的行数也算上（原来只数外层的命令：「Patch · 1s」）。中文、
//! 英文各一遍。

use crate::replies::{calls, says};
use crate::support::{Options, Session, served_by};

/// 侧边栏从第几列起（160 列宽、侧边栏 38 列）。
const SIDE: u16 = 160 - 38;

/// 改一个（+1 -1）、删一个（原来 3 行，CRLF、表情结尾）、新建一个（+2）：加起来 +3 -4。
const PATCH: &str = concat!(
    "\"$LITEMIYU_BIN\" tool apply_patch <<'EOF'\n",
    "*** Begin Patch\n",
    "*** Update File: a.txt\n",
    "@@ 第一行\n",
    "-第二行\n",
    "+第二行改了😀\n",
    " 结尾🙂\n",
    "*** Delete File: gone.txt\n",
    "*** Add File: new/n.txt\n",
    "+新的一行\n",
    "+第二行😀\n",
    "*** End Patch\n",
    "EOF",
);

fn answer(body: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let messages = v["messages"].as_array().cloned().unwrap_or_default();
    if messages.last().is_some_and(|m| m["role"] == "tool") {
        return says(&["改好了。"]);
    }
    calls(
        "shell",
        &serde_json::json!({"command": PATCH, "description": "Patch"}).to_string(),
    )
}

fn walk(english: bool) {
    let t = |zh: &'static str, en: &'static str| if english { en } else { zh };
    let url = served_by(answer);
    let config = format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[ui]\nlanguage = \"{}\"\n",
        t("zh", "en")
    );
    let options = Options {
        rows: Some(60),
        ..Options::default()
    };
    let files = [
        ("a.txt", "第一行\r\n第二行\r\n结尾🙂"),
        ("gone.txt", "走了\r\n还有一行\r\n结尾😀"),
    ];
    let session = Session::launch_with(Some(&config), &files, &[], &options);
    session.wait_for("❯", "输入框");
    session.type_text(t("改三个", "change three"));
    session.press_enter();
    session.wait_done("改好了。", "改完");
    // 侧边栏：删掉的 gone.txt 照时间线写「已删除 · -3」（CT-9c，原来 `+0 -3`）。
    let gone = t("已删除 · -3", "deleted · -3");
    session.wait_until("侧边栏写删了几行", |s| {
        s.columns(SIDE, 38)
            .lines()
            .any(|l| l.contains("gone.txt") && l.contains(gone) && !l.contains("+0"))
    });
    // 收起那一行（`ui/timeline/summary.rs`）：短标题后面接内层改的文件数和加减的行数。配置里手动选了语言，照它写（CT-9g：
    // 原来起来时一律当成跟系统，手动选了中文也写英文）。
    let folded = t("Patch · 3 处编辑 +3 -4 · ", "Patch · 3 edits +3 -4 · ");
    session.wait_until("收起那一行算上内层改的文件", |s| {
        s.columns(0, SIDE).contains(folded)
    });
    session.shot(t("inner-counts-zh", "inner-counts-en"));
    session.type_text("/exit");
    session.wait_for("/exit", "打的字");
    session.press_enter();
    assert!(session.wait_exit(), "退出码 0");
    // 重开：照日志画得一样。
    let again = session.another_with(&["-c"], &options);
    again.wait_for("改好了。", "补发了");
    again.wait_until("重开以后一样", |s| {
        s.columns(0, SIDE).contains(folded)
            && s.columns(SIDE, 38)
                .lines()
                .any(|l| l.contains("gone.txt") && l.contains(gone))
    });
    again.shot(t("inner-counts-zh-reopened", "inner-counts-en-reopened"));
}

#[test]
fn deleted_lines_and_inner_edits_are_counted_in_chinese() {
    walk(false);
}

#[test]
fn deleted_lines_and_inner_edits_are_counted_in_english() {
    walk(true);
}
