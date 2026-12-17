//! 改文件那几件原生工具（`write`、`edit`、`read`）去掉以前留下的会话（CT-3a，2026-12-14）：日志是改前的程序（`6f65fe60`）照
//! `files.rs`、`shapes.rs`、`acp/load.rs` 原来那几条测试真跑出来的，只把临时目录换成 `/old`、工作目录换成 `@WORK@`（放的时候
//! 换成这一次的工作目录）。CT-3a 起模型改文件走 shell 里的 `litemiyu tool apply_patch`，界面认它的差异归 CT-5；这里验旧会话里的
//! 这几件照原样显示：标题、加减行数、差异、侧边栏的「文件修改」、ACP 载入时报的位置和对比。

use crate::cli::Home;

/// 一个旧会话：编号、日志（原样）、`meta.json` 里的预览、轮数、建的和改的时刻。
pub struct Old {
    pub id: &'static str,
    log: &'static str,
    preview: &'static str,
    turns: u64,
    times: (u64, u64),
}

impl Old {
    /// 放进 `home`：日志（工作目录换成 `home.work`）、`meta.json`（同改前的程序写的）。
    pub fn place(&self, home: &Home) {
        let dir = home.data.join("data/sessions").join(self.id);
        std::fs::create_dir_all(&dir).expect("建得了会话目录");
        let work = home.work.display().to_string();
        let log = self.log.replace("@WORK@", &work);
        std::fs::write(dir.join("log.jsonl"), format!("{log}\n")).expect("写得进");
        let meta = format!(
            "{{\"id\":\"{}\",\"title\":\"\",\"created\":{},\"updated\":{},\"cwd\":{:?},\
             \"model\":\"fake/m1\",\"preview\":{:?},\"turns\":{}}}",
            self.id, self.times.0, self.times.1, work, self.preview, self.turns
        );
        std::fs::write(dir.join("meta.json"), meta).expect("写得进");
    }
}

/// `files.rs` 的两轮：头一轮 `write` 写 `plan.md`（3 行），第二轮 `edit` 改它一行。
pub const FILES: Old = Old {
    id: "01a27112-adcd-7984-b29b-5330998a28e0",
    log: r##"{"k":"user","context":"The local machine runs Arch Linux.\nYou run in LiteMiyu 2026.12.1.\n<env time=\"Mon 2026-12-14 05:20–05:30\" timezone=\"UTC+09:00\" cwd=\"@WORK@\"/>\n<session id=\"01a27112-adcd-7984-b29b-5330998a28e0\"/>\n<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n<memory folder=\"/old/litemiyu/data/memory\">\nMemories kept across sessions: one small Markdown file per memory in this folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. The index below is shown at the start of each session; read a file when its line looks relevant.\nAdding a memory: write a new file in the folder, then add its line to MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.\nWorth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.\nIndex limits: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When the index is full, merge duplicates and delete outdated memories before adding one.\n\nMEMORY.md:\n(empty)\n</memory>\nSkills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能). (/old/litemiyu/cache/skills/skill-creator/SKILL.md)\n","text":"写个计划","at":1797193379278,"preset":{"name":"full"}}
{"k":"assistant","calls":[{"id":"call_1","name":"write","args":"{\"file_path\":\"plan.md\",\"content\":\"第一步\\n第二步\\n第三步\\n\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193379280}
{"k":"tool","id":"call_1","name":"write","ok":true,"output":"Created \"plan.md\".\n","files":[["@WORK@/plan.md","1eb7255cc5d77864e888f9d04a7c56b05b98410051cc8fdacf7fa85cac3be0e0"]],"said":{"key":"write/created","fields":{"count":"3"}},"at":1797193379285}
{"k":"assistant","text":"写好了。","usage":{"input":120,"output":12,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":3,"first":0,"ms":0,"spans":[[1,0,0]],"at":1797193379286}
{"k":"end","reason":"completed","at":1797193379286}
{"k":"user","text":"第二步写细一点","at":1797193379396}
{"k":"assistant","calls":[{"id":"call_1","name":"edit","args":"{\"file_path\":\"plan.md\",\"edits\":[{\"old_string\":\"第二步\\n\",\"new_string\":\"第二步：量一下\\n再核对\\n\"}]}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":6,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193379397}
{"k":"tool","id":"call_1","name":"edit","ok":true,"output":"Edited \"plan.md\".\n","files":[["@WORK@/plan.md","2a43a91035f6e08ca385044a3f66d54bb3fa149b3d696bb3d0b65c5131d8a5ae"]],"said":{"key":"edit/edited","one":true,"fields":{"count":"1"}},"at":1797193379408}
{"k":"assistant","text":"改好了。","usage":{"input":120,"output":12,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":8,"first":0,"ms":0,"spans":[[1,0,0]],"at":1797193379409}
{"k":"end","reason":"completed","at":1797193379409}"##,
    preview: "写个计划",
    turns: 2,
    times: (1797193379277, 1797193379409),
};

/// `shapes.rs` 的一轮：`write` 写 `path`，`edit` 写别名 `filePath`、顶层写一处、`replace_all` 写成字。
pub const SHAPES: Old = Old {
    id: "01a27112-afaf-74b5-ba76-b6b8f4e5e1d0",
    log: r##"{"k":"user","context":"The local machine runs Arch Linux.\nYou run in LiteMiyu 2026.12.1.\n<env time=\"Mon 2026-12-14 05:20–05:30\" timezone=\"UTC+09:00\" cwd=\"@WORK@\"/>\n<session id=\"01a27112-afaf-74b5-ba76-b6b8f4e5e1d0\"/>\n<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n<memory folder=\"/old/litemiyu/data/memory\">\nMemories kept across sessions: one small Markdown file per memory in this folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. The index below is shown at the start of each session; read a file when its line looks relevant.\nAdding a memory: write a new file in the folder, then add its line to MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.\nWorth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.\nIndex limits: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When the index is full, merge duplicates and delete outdated memories before adding one.\n\nMEMORY.md:\n(empty)\n</memory>\nSkills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能). (/old/litemiyu/cache/skills/skill-creator/SKILL.md)\n","text":"写个计划再改细","at":1797193379760,"preset":{"name":"full"}}
{"k":"assistant","calls":[{"id":"call_1","name":"write","args":"{\"path\":\"plan.md\",\"content\":\"第一步\\n第二步\\n第三步\\n\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193379762}
{"k":"tool","id":"call_1","name":"write","ok":true,"output":"Created \"plan.md\".\n","files":[["@WORK@/plan.md","1eb7255cc5d77864e888f9d04a7c56b05b98410051cc8fdacf7fa85cac3be0e0"]],"said":{"key":"write/created","fields":{"count":"3"}},"at":1797193379773}
{"k":"assistant","calls":[{"id":"call_1","name":"edit","args":"{\"filePath\":\"plan.md\",\"old_string\":\"第二步\\n\",\"new_string\":\"第二步：量一下\\n再核对\\n\",\"replace_all\":\"false\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":3,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193379774}
{"k":"tool","id":"call_1","name":"edit","ok":true,"output":"Edited \"plan.md\".\n","files":[["@WORK@/plan.md","2a43a91035f6e08ca385044a3f66d54bb3fa149b3d696bb3d0b65c5131d8a5ae"]],"said":{"key":"edit/edited","one":true,"fields":{"count":"1"}},"at":1797193379776}
{"k":"assistant","text":"改好了。","usage":{"input":120,"output":12,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":5,"first":0,"ms":0,"spans":[[1,0,0]],"at":1797193379777}
{"k":"end","reason":"completed","at":1797193379777}"##,
    preview: "写个计划再改细",
    turns: 1,
    times: (1797193379759, 1797193379777),
};

/// `acp/load.rs` 的一轮：`read` 读 `notes.txt`、`edit` 把 hello 改成 world、`write` 写 `new.txt`。
pub const ACP: Old = Old {
    id: "01a27112-b0be-7924-92a4-749e6847fb7a",
    log: r##"{"k":"user","context":"The local machine runs Arch Linux.\nYou run in LiteMiyu 2026.12.1.\n<env time=\"Mon 2026-12-14 05:20–05:30\" timezone=\"UTC+09:00\" cwd=\"@WORK@\"/>\n<session id=\"01a27112-b0be-7924-92a4-749e6847fb7a\"/>\n<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n<memory folder=\"/old/litemiyu/data/memory\">\nMemories kept across sessions: one small Markdown file per memory in this folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. The index below is shown at the start of each session; read a file when its line looks relevant.\nAdding a memory: write a new file in the folder, then add its line to MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.\nWorth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.\nIndex limits: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When the index is full, merge duplicates and delete outdated memories before adding one.\n\nMEMORY.md:\n(empty)\n</memory>\nSkills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能). (/old/litemiyu/cache/skills/skill-creator/SKILL.md)\n","text":"把 hello 改成 world","at":1797193380033,"preset":{"name":"full"}}
{"k":"assistant","calls":[{"id":"call_1","name":"read","args":"{\"file_path\":\"notes.txt\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193380033}
{"k":"tool","id":"call_1","name":"read","ok":true,"output":"1\thello\n","files":[["@WORK@/notes.txt","5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"]],"said":{"key":"read/lines","one":true,"fields":{"count":"1"}},"at":1797193380034}
{"k":"assistant","calls":[{"id":"call_1","name":"edit","args":"{\"file_path\":\"notes.txt\",\"edits\":[{\"old_string\":\"hello\",\"new_string\":\"world\"}]}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":3,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193380034}
{"k":"tool","id":"call_1","name":"edit","ok":true,"output":"Edited \"notes.txt\".\n","files":[["@WORK@/notes.txt","e258d248fda94c63753607f7c4494ee0fcbe92f1a76bfdac795c9d84101eb317"]],"said":{"key":"edit/edited","one":true,"fields":{"count":"1"}},"at":1797193380045}
{"k":"assistant","calls":[{"id":"call_1","name":"write","args":"{\"file_path\":\"new.txt\",\"content\":\"abc\\n\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":5,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797193380047}
{"k":"tool","id":"call_1","name":"write","ok":true,"output":"Created \"new.txt\".\n","files":[["@WORK@/new.txt","edeaaff3f1774ad2888673770c6d64097e391bc362d7d6fb34982ddf0efd18cb"]],"said":{"key":"write/created","one":true,"fields":{"count":"1"}},"at":1797193380049}
{"k":"assistant","text":"改好了。","usage":{"input":120,"output":12,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":7,"first":0,"ms":0,"spans":[[1,0,0]],"at":1797193380050}
{"k":"end","reason":"completed","at":1797193380050}"##,
    preview: "把 hello 改成 world",
    turns: 1,
    times: (1797193380031, 1797193380051),
};

/// CT-3b（2026-12-14）：改前的程序（`6f65fe60`，CT-2b）用假模型 `ask --yes` 真跑出来的一轮：`read` 读 `笔记.txt`（CRLF、表情结尾）、
/// `write` 写 `新的.txt`、`edit` 改 `笔记.txt` 一处、`ask_user` 问一道题（`--yes` 照「没答」交，记了 `ask`、`answer` 两条）。
/// 只把沙箱的工作目录换成 `@WORK@`、别的沙箱路径换成 `/old`。
pub const ASKS: Old = Old {
    id: "01a27147-4a8a-767f-b073-2cbd6081e16d",
    log: r##"{"k":"user","context":"The local machine runs Arch Linux.\nYou run in LiteMiyu 2026.12.1.\n<env time=\"Mon 2026-12-14 06:20–06:30\" timezone=\"UTC+09:00\" cwd=\"@WORK@\"/>\n<session id=\"01a27147-4a8a-767f-b073-2cbd6081e16d\"/>\n<model provider=\"fake\" name=\"m1\" effort=\"default\"/>\n<memory folder=\"/old/lm/data/memory\">\nMemories kept across sessions: one small Markdown file per memory in this folder, and MEMORY.md as the index with one line per memory, like `- [Title](file.md) — what it is about`. The index below is shown at the start of each session; read a file when its line looks relevant.\nAdding a memory: write a new file in the folder, then add its line to MEMORY.md. Changing one: edit the file and its line. Dropping one: delete the file and remove its line.\nWorth keeping: facts about the user, their preferences and decisions, and lessons that matter in later sessions. Not worth keeping: what the code, git history or project files already say, and details of the current task.\nIndex limits: a line is cut at 150 characters when shown, and only the first 300 lines are shown. When the index is full, merge duplicates and delete outdated memories before adding one.\n\nMEMORY.md:\n(empty)\n</memory>\nSkills you can use, each with its instructions in the file:\n- skill-creator: Write a new LiteMiyu skill or change one. Use when asked to make, write or improve a skill (写技能、做个技能). (/old/lm/cache/skills/skill-creator/SKILL.md)\n","text":"旧会话：读、写、改、问","at":1797196827274,"preset":{"name":"full"}}
{"k":"assistant","calls":[{"id":"call_1797196827275","name":"read","args":"{\"file_path\": \"笔记.txt\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":1,"first":1,"ms":1,"spans":[[2,1,1]],"at":1797196827276}
{"k":"tool","id":"call_1797196827275","name":"read","ok":true,"output":"1\t第一行\n2\t结尾😀\n","files":[["@WORK@/笔记.txt","34a14260353a43ce62b8f074e95ddb56447f19f1851cb7969c40dc81cb6d8633"]],"said":{"key":"read/lines","fields":{"count":"2"}},"at":1797196827276}
{"k":"assistant","calls":[{"id":"call_1797196827276","name":"write","args":"{\"file_path\": \"新的.txt\", \"content\": \"新文件第一行\\n结尾😀\"}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":3,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797196827277}
{"k":"tool","id":"call_1797196827276","name":"write","ok":true,"output":"Created \"新的.txt\".\n","files":[["@WORK@/新的.txt","6db21d673a39b21f57ce73325b4f3ab0980046a88a6a137a8e60903c5fca45c9"]],"said":{"key":"write/created","fields":{"count":"2"}},"at":1797196827280}
{"k":"assistant","calls":[{"id":"call_1797196827281","name":"edit","args":"{\"file_path\": \"笔记.txt\", \"edits\": [{\"old_string\": \"第一行\", \"new_string\": \"第一行（改过）\"}]}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":5,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797196827281}
{"k":"tool","id":"call_1797196827281","name":"edit","ok":true,"output":"Edited \"笔记.txt\".\n","files":[["@WORK@/笔记.txt","8dea80eb8cb1cb83c0d1e012f2150b9282345bb166ba16f0daab1ef1c2656b74"]],"said":{"key":"edit/edited","one":true,"fields":{"count":"1"}},"at":1797196827283}
{"k":"assistant","calls":[{"id":"call_1797196827283","name":"ask_user","args":"{\"questions\": [{\"question\": \"用哪种颜色？\", \"header\": \"颜色\", \"options\": [{\"label\": \"紫色\"}, {\"label\": \"绿色\"}]}]}"}],"usage":{"input":0,"output":0,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":7,"first":0,"ms":0,"spans":[[2,0,0]],"at":1797196827283}
{"k":"ask","id":"call_1797196827283","at":1797196827283}
{"k":"answer","id":"call_1797196827283","decision":"answered","answers":[{"picked":[]}],"at":1797196827283}
{"k":"tool","id":"call_1797196827283","name":"ask_user","ok":true,"output":"\"用哪种颜色？\" = (no answer)\nGo on with these answers in mind.\n","said":{"key":"ask_user/answered","fields":{}},"at":1797196827283}
{"k":"assistant","text":"旧会话完了。","usage":{"input":100,"output":10,"cache_read":0,"cache_write":0},"model":"fake/m1","seen":11,"first":0,"ms":1,"spans":[[1,0,0]],"at":1797196827284}
{"k":"end","reason":"completed","at":1797196827284}"##,
    preview: "旧会话：读、写、改、问",
    turns: 1,
    times: (1797196827274, 1797196827284),
};
