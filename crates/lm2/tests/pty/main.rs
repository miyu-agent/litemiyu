//! 端到端测试：从 litemiyu `02f0b081` 的 `crates/litemiyu/tests/pty/` 搬来的。
//! 测试的断言、期望的字一个不改。阶段 1 搬了五份 `ask` 测试，阶段 2 的块零搬了
//! 全屏界面的测试和它们的零件（`support.rs`、`support/`）；阶段 3 的测试还没有搬。
//!
//! 起程序都照旧：数据目录（`LITEMIYU_HOME`）、家目录、工作目录在 `CARGO_TARGET_TMPDIR` 下的临时目录里，供应商指向本机的
//! 假模型服务器，不碰人的家目录、不连外网。
//!
//! 下面这一条是旧 `main.rs` 自己带的（伪终端里整条走通：起 litemiyu → 画出输入框 → 敲一句话回车 → 模型调一件工具（`read`），
//! 时间线上看到这一步 → 流式出来的回答 → 回合结束）。

mod acp;
mod agent_help;
mod agents;
mod agents_bg;
mod agents_clock;
mod agents_depth;
mod agents_effort;
mod agents_model;
mod agents_pulse;
mod agents_rest;
mod agents_scheduled;
mod agents_scroll;
mod agents_stacks;
mod agents_tier;
mod agents_tree;
mod agents_waiting;
mod agents_wake;
mod args;
mod ask;
mod ask_bad;
mod ask_binary;
mod ask_compact;
mod ask_more;
mod ask_open;
mod ask_pipe;
mod ask_quit;
mod ask_same;
mod ask_stop;
mod ask_terminal;
mod ask_unattended;
mod attach;
mod attach_big;
mod bang_finish;
mod bang_live;
mod beside;
mod bg_live;
mod bg_switch;
mod box_shots;
mod brake_queue;
mod busy_agents;
mod catalog;
mod checkup;
mod child;
mod child_live;
mod child_open;
mod child_quiet;
mod cli;
mod colors;
mod colors_memo;
mod colors_quiet;
mod commands;
mod compact_footer;
mod compaction_failed;
mod config_like_old;
mod context_learn;
mod default_unsaved;
mod delete_cascade;
mod drawer;
mod earlier_agents;
mod editor;
mod editor_keep;
mod editor_modes;
mod effort_first;
mod effort_unset;
mod effort_written;
mod ending;
mod env_facts;
mod env_zone;
mod esc_count;
mod files;
mod floating;
mod fold_language;
mod follow_latest;
mod footer_model;
mod foreground;
mod foreground_more;
mod handover;
mod held;
mod herdr;
mod history;
mod idle_quiet;
mod ignored_list;
mod inner_cwd;
mod inner_look;
mod inner_patch;
mod inner_patch_counts;
mod inner_rows;
mod interrupt;
mod jobs_reopen;
mod jobs_wait;
mod keyboard;
// 读钥匙串的子进程只在 macOS 上有（KL-1）。
#[cfg(target_os = "macos")]
mod keychain_child;
mod keys_split;
mod knock_lost;
mod lifeline;
mod link_titles;
mod looping;
mod looping_idle;
mod lost_image;
mod mcp_changes;
mod mcp_lifeline;
mod mention;
mod model;
mod model_gone;
mod model_lists;
mod model_named;
mod model_tiers;
mod model_unset;
mod models;
mod named_more;
mod narrow_shots;
mod new_session;
mod no_miyu_import;
mod offered;
mod old_agent_log;
mod old_asks;
mod old_files;
mod old_wire;
mod one_prompt;
mod open_file;
mod open_link;
mod open_typing;
mod opening;
mod opening_paste;
mod opening_preset;
mod opening_shell;
mod opening_status;
mod opening_steps;
mod opening_widths;
mod packed;
mod parity_decode;
mod paste;
mod paste_big;
mod paste_enter;
mod peers;
mod peers_idle;
mod pinned;
mod pointer;
mod presets;
mod profile_pages;
mod program_moved;
mod project_memory;
mod queue_more;
mod queue_sent;
mod quit_signals;
mod read_image;
mod recent;
mod reconfigure;
mod redo;
mod redo_images;
mod rename;
mod replies;
mod reply_cap;
mod report_in_timeline;
mod rescue;
mod rescue_loop;
mod rescue_model;
mod responses_phase;
mod restart;
mod retired_agent;
mod retry_wait;
mod sessions;
mod settings;
mod settings_arrows;
mod settings_child;
mod settings_child_more;
mod settings_fallback;
mod settings_keys;
mod settings_mouse;
mod settings_narrow;
mod settings_preview;
mod shapes;
mod shell_like_old;
mod shellhook;
mod shellhook_edit;
mod side_select;
mod sidebar;
mod small_like_old;
mod spawn_quiet;
mod stall;
mod status;
mod stdin_redirected;
mod stop_all;
mod stream_shapes;
mod supersede;
mod support;
mod suspend;
mod suspend_wrapped;
mod switch_midturn;
mod switch_midturn_wire;
mod switch_only;
mod switching;
mod system_only;
mod terminal_end;
mod thinking_bound;
mod timeline;
mod tls_no_retry;
mod toast_redraw;
mod tool_agent;
mod tool_agent_fold;
mod tool_args_wrong;
mod tool_cwd;
mod tool_dashdash;
mod tool_dir;
mod tool_dir_line;
mod tool_forms;
mod tool_forms_more;
mod tool_guide;
mod tool_help;
mod tool_list;
mod tool_mcp_image;
mod tool_mcp_late;
mod tool_moved;
mod tool_output;
mod tool_patch;
mod tool_path;
mod turn_end;
mod undo;
mod undo_blocks;
mod undo_point;
mod undo_wake;
mod unread;
mod usable;
mod usage_cost;
mod usage_estimate;
mod vim_lists;
mod waiting_frames;
mod watch;
mod window;
mod wire_headers;
mod wire_more;
mod wire_profiles;
mod wire_replies;
mod wire_same;
mod withdraw_sent;
mod zero_size;

use replies::{calls, says};
use support::{Session, served};

#[test]
fn a_question_streams_an_answer_after_a_read_step() {
    // 第一份调 `read`；第二份看了结果说话。
    let server = served(vec![
        calls("view", r#"{"path":"notes.txt"}"#),
        says(&["笔记里写着", "：hello from a file", "。"]),
    ]);
    let session = Session::start(&server.base_url, &[("notes.txt", "hello from a file\n")]);
    session.wait_for("❯", "输入框");
    session.type_text("看看笔记");
    session.wait_for("看看笔记", "敲的字显示在框里");
    session.press_enter();
    session.wait_for("笔记里写着：hello from a file。", "流式出来的回答");
    // 时间线：回答出来以后那一段收起成一行，读了一个文件。
    let screen = session.wait_for("Used 1 tool", "时间线上收起的那一步");
    assert!(
        screen.contains("看看笔记"),
        "你说的话还在正文里：\n{screen}"
    );
    // 回合结束：收尾那一行（`done_icon` 打头）。
    session.wait_for(support::DONE, "回合结束的收尾行");
    // 模型收到了 `read` 的结果：第二次请求里有文件的内容。
    let received = server.received();
    assert!(received.len() >= 2, "至少两次请求：{}", received.len());
    let second = String::from_utf8_lossy(&received[1]);
    assert!(second.contains("hello from a file"), "{second}");
}
