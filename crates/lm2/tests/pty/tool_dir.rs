//! tools 目录（CT-4）：模型在 shell 里写一个工具脚本放进项目的 `.litemiyu/tools/`，下一步 `tool list` 里就有、能调；前后几次请求的
//! 开头（system、工具说明、前面的消息）逐字节相同，变的只是后面追加的；下一个回合开头那一行工具名带上它。正文里提一句「新增了
//! 工具」。全局级目录里同名的被项目级盖住、和自带命令同名的被自带的盖住，`list` 里写明；没有执行位的不算；删掉就是卸载，正文
//! 里提一句「已移除」。

use crate::replies::{calls, says};
use crate::support::{DONE, Session, served};

fn shell(command: &str) -> String {
    calls(
        "shell",
        &serde_json::json!({"command": command, "description": "Tools"}).to_string(),
    )
}

/// 时间线不收起（正文里那一句在这一轮的时间线里），`english` 的界面用英文。
fn config(url: &str, english: bool) -> String {
    let ui = if english {
        "\n[ui]\nlanguage = \"en\"\n"
    } else {
        ""
    };
    format!(
        "[providers.fake]\ndriver = \"openai-chat\"\nbase_url = \"{url}\"\nkey = {{ env = \"LITEMIYU_TEST_KEY\" }}\n\n\
         [providers.fake.models.\"m1\"]\n\n[models]\nchat = \"fake/m1\"\n\n[tui]\ntimeline_fold = false\n{ui}"
    )
}

fn body(raw: &[u8]) -> serde_json::Value {
    serde_json::from_slice(raw).expect("请求是 JSON")
}

/// 最后一条工具结果。
fn last_result(v: &serde_json::Value) -> String {
    v["messages"]
        .as_array()
        .and_then(|m| m.iter().rev().find(|m| m["role"] == "tool"))
        .and_then(|m| m["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// 后一次请求是前一次的延续：工具说明一样，前一次的每条消息（第一条是 system）原样在前面（编成 JSON 的字节比）。
fn extends(before: &serde_json::Value, after: &serde_json::Value) {
    assert_eq!(before["tools"].to_string(), after["tools"].to_string());
    let (b, a) = (
        before["messages"].as_array().expect("有消息"),
        after["messages"].as_array().expect("有消息"),
    );
    assert!(a.len() > b.len(), "{} {}", b.len(), a.len());
    for (i, m) in b.iter().enumerate() {
        assert_eq!(m.to_string(), a[i].to_string(), "第 {i} 条消息变了");
    }
}

const MAKE: &str = r#"mkdir -p .litemiyu/tools && cat > .litemiyu/tools/问好 <<'EOF'
#!/bin/sh
if [ "$1" = --help ]; then echo '问好：向人打招呼😀'; echo '用法：问好 <名字>'; exit 0; fi
printf '你好，%s！(%s)\n' "$1" "$(pwd)"
EOF
chmod +x .litemiyu/tools/问好"#;

const USE: &str = r#""$LITEMIYU_BIN" tool list | grep 问好; cd sub && "$LITEMIYU_BIN" tool 问好 '世界 😀'; echo "exit=$?""#;

#[test]
fn the_ai_makes_a_tool_and_uses_it_without_breaking_the_cache() {
    let server = served(vec![
        shell(MAKE),
        shell(USE),
        says(&["做好了。"]),
        says(&["好。"]),
    ]);
    let git = [(".git", "gitdir: /nonexistent\n")];
    let session = Session::launch(Some(&config(&server.base_url, false)), &git, &[]);
    std::fs::create_dir_all(session.work().join("sub")).expect("建得了");
    session.wait_for("❯", "输入框");
    session.type_text("造一个工具");
    session.press_enter();
    session.wait_for("做好了。", "回答");
    session.wait_for(DONE, "这一轮结束");
    session.wait_for("新增了工具 问好", "提一句");
    session.type_text("再说一句");
    session.press_enter();
    session.wait_for("好。", "第二轮");
    let got: Vec<serde_json::Value> = server.received().iter().map(|r| body(r)).collect();
    assert_eq!(got.len(), 4);
    let used = last_result(&got[2]);
    assert!(used.contains("问好: 问好：向人打招呼😀"), "{used}");
    // 参数原样交过去，工作目录照 shell 的。
    assert!(used.contains("你好，世界 😀！("), "{used}");
    assert!(used.contains("/sub)\nexit=0"), "{used}");
    // 同一轮的三次、下一轮的一次：开头一个字节不变。
    for w in got.windows(2) {
        extends(&w[0], &w[1]);
    }
    // 不带工具名那一行（CT-9b）：第一轮没有，装了工具以后第二轮那一句前面也没有。
    let first = got[0]["messages"].to_string();
    assert!(!first.contains("litemiyu-tools"), "{first}");
    let messages = got[3]["messages"].as_array().expect("有消息");
    let last = messages.last().expect("有一条").to_string();
    assert!(!last.contains("litemiyu-tools"), "{last}");
    assert!(last.contains("再说一句"), "{last}");
}

#[test]
fn shadowed_and_removed_tools() {
    // 工作目录和数据目录在同一个临时目录下（`work`、`litemiyu`），全局目录照相对路径找。
    let server = served(vec![
        shell(
            r#""$LITEMIYU_BIN" tool list | tail -4; "$LITEMIYU_BIN" tool 构建 --help; echo "exit=$?"; "$LITEMIYU_BIN" tool noexec; echo "exit=$?""#,
        ),
        shell("rm ../litemiyu/config/tools/构建"),
        says(&["好了。"]),
    ]);
    let git = [(".git", "gitdir: /nonexistent\n")];
    let session = Session::launch(Some(&config(&server.base_url, true)), &git, &[]);
    let global = session.data().join("config/tools");
    let project = session.work().join(".litemiyu/tools");
    let put = |path: std::path::PathBuf, body: &str, mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().expect("有上级")).expect("建得了");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("写得进");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("改得了");
    };
    put(global.join("构建"), "echo \"全局的构建：$*\"", 0o755);
    put(global.join("同名"), "echo 全局的同名", 0o755);
    put(project.join("同名"), "echo 项目的同名", 0o755);
    put(global.join("jobs"), "echo 我的 jobs", 0o755);
    put(global.join("noexec"), "echo 不该跑", 0o644);
    session.wait_for("❯", "输入框");
    session.type_text("look");
    session.press_enter();
    session.wait_for("好了。", "回答");
    session.wait_for("Removed tool 构建", "提一句");
    let got: Vec<serde_json::Value> = server.received().iter().map(|r| body(r)).collect();
    let listed = last_result(&got[1]);
    assert!(listed.contains("同名: 项目的同名\n"), "{listed}");
    assert!(listed.contains("构建: 全局的构建：--help\n"), "{listed}");
    assert!(
        listed.contains(&format!(
            "jobs: not callable, a built-in command has the same name ({})",
            global.join("jobs").display()
        )),
        "{listed}"
    );
    assert!(!listed.contains("noexec\n"), "{listed}");
    // `--help` 也原样交给程序。
    assert!(listed.contains("全局的构建：--help\nexit=0"), "{listed}");
    assert!(
        listed.contains("this session has no command \"noexec\""),
        "{listed}"
    );
    assert!(listed.contains("exit=2"), "{listed}");
    assert!(
        !global.join("构建").exists(),
        "第二步删掉了：{}",
        last_result(&got[2])
    );
}
