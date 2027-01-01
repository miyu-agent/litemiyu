//! 配置程序的文案：有哪几句。写法和主程序的一样（`head/tui/tx.rs`），每一种语言的字在 `say/` 里各占一个文件。属于 config 层。

use crate::base::split::lean;
use crate::base::fmt::{self, Arg};
use crate::base::opt as table;
use crate::head::tui::{opt, words};

include!("../head/tui/tx_list.rs");

words! {
    // 和主程序的清单一样。
    {
        zh "zh"
        en "en"
    }
    {
        // 主菜单：每一页的名字。
        TITLE GENERAL LOOK PROMPT
        // 一页里的组名。
        INTERFACE COMPACT JOBS LETTERS DISPLAY TIMELINE AI_PROMPT USER_PROMPT
        // 每一项的名字、说明。`MODE_IS` 的头一行说这是什么，下面一行是一种写法：`modes` 里的名字、冒号、怎么用。
        LANGUAGE LANGUAGE_IS MODE MODE_IS MODE_ARROWS HISTORY HISTORY_IS ANIMATION ANIMATION_IS RECENT RECENT_IS RECENT_ROWS RECENT_ROWS_IS LINE LINE_IS RUNNING RUNNING_IS WAKES WAKES_IS THEME THEME_IS THEME_NAMES FILL FILL_IS ICONS ICONS_IS FOLD FOLD_IS EXPAND EXPAND_IS THOUGHT THOUGHT_IS COMMAND COMMAND_IS OUTPUT OUTPUT_IS PROMPT_IS USER USER_IS REPLY REPLY_IS ABOUT ABOUT_IS
        // 值怎么写给人看。`NATIVE` 是这种语言自己的名字；`PERCENT` 的第二个 `%` 就是百分号；`SPAN_LIKE` 是时长该怎么填，
        // `%` 是最长多久。
        FOLLOW NATIVE NERD PLAIN MS PERCENT SECONDS MINUTES HOURS SPAN_LIKE NO_LIMIT NUMBER ON OFF EMPTY
        // 回复语言：没有设、几种语言自己的名字（一行一个）、自己写；`%` 是最多几个字。
        NO_REPLY REPLIES OTHER_REPLY TOO_LONG
        // 底部的按键。
        MENU_KEYS PAGE_KEYS PICK_KEYS EDIT_KEYS ASK_KEYS TEXT_KEYS
        // 改了以后说的话；`%` 是原因。`CHANGED` 是打开以后文件又被别的程序改了，`UNSAVED` 是没有存就要退出。
        SAVED NOT_SAVED NOT_READ ALREADY CHANGED UNSAVED
        // `%` 是哪一个编辑器。
        NO_EDITOR
        // 恢复默认：问哪一项、默认的是什么、两个按钮。
        ASK_RESET RESET_TO RESET CANCEL
        // 命令行上写了东西时说的。
        NOT_TTY USE USE_PRESET
        PROVIDERS PROVIDERS_HAS
        // 工具那一页：随程序装的几件。
        EXTRAS EXTRAS_HAS WEB WEB_IS BLOCK BLOCK_IS
        // 技能那一页，和它的按键。
        SKILLS SKILLS_HAS SKILL_KEYS
        // MCP 服务那一页：主菜单里的两行；停着的可以登录、已经登录的按键；问要不要退出登录、会怎样、按钮。`NO_MCP` 是旁边的那个程序起不来。
        MCP MCP_HAS LOGIN_KEYS LOGOUT_KEYS ASK_LOGOUT LOGOUT_IS LOGOUT NO_MCP
        ;
        // 共用的那个文件夹；写在说明前面的：不告诉 AI 的。不能用的一个（两个 `%` 是在哪里、为什么），为什么照 `skills::Bad` 的先后一行一个。
        SHARED_SKILLS SHARED_SKILLS_IS UNTOLD SKILL_BAD SKILL_WHY
        // 供应商和模型那一页：几个子页的名字，后两个子页的几项、说明、填着的模型找不到时跟在后面的两句，它们的按键。几个名字写在一句里的，用换行隔开；`VENDORS` 只写名字分语言的几家，先后同
        // `providers.rs` 里的编号。
        SUBS CHAT CHAT_IS SIGHT SIGHT_IS FLAGSHIP FLAGSHIP_IS NORMAL NORMAL_IS LITE LITE_IS UNSET GONE UNLISTED CHAT_KEYS TIER_KEYS
        COLUMNS ALL OTHERS VENDORS CUSTOM_VENDOR ADDED
        // 「更多供应商…」：窗里搜索那一行空着时写的，正在下载、没有下载成的几句，`%` 是哪一家；`NOT_LISTED`、`NOT_LOOKED` 后面接着为什么。
        MORE_VENDORS MORE_TITLE MORE_FIND MORE_KEYS NO_VENDOR GETTING_LIST GETTING_ONE NOT_LISTED NOT_LOOKED NO_CATALOG UNFIT_VENDOR FILL_URL
        NO_PROVIDERS NO_MODELS NO_SIGHT NO_MATCH PLAIN_KEY KEY_UNSET
        // 列表里写在模型后面的：是默认的、是现在填着的。值是哪来的；`BY_DEFAULT` 是挑的时候的那一种。
        DEFAULT CURRENT BY_DEFAULT CUSTOM CATALOG
        // 表单：标题、每一行的名字、几种写法、没有填时写的。
        ADD_PROVIDER EDIT_PROVIDER ADD_MODEL ID NAME URL API AUTH KEY ENV
        BY_KEY BY_ENV BY_NONE API_CHAT KEPT SHARED NO_NAME NO_URL ID_LIKE URL_LIKE
        MODEL EFFORT WINDOW MAX_OUTPUT INPUTS TEMPERATURE NOT_TAKEN UNKNOWN IN_TEXT IN_IMAGE BUTTONS
        // 填得不对。
        BAD_ID TAKEN BAD_URL NEED_ADDRESS NEED_KEY BAD_SECRET BAD_ENV NO_ENV BAD_QUOTES BAD_TEMPERATURE NEED_MODEL TAKEN_MODEL NOT_SAVED_TO
        PROVIDER_KEYS SHARED_KEYS CHOOSE_KEYS FIND_KEYS SIFT_KEYS FORM_KEYS TICK_KEYS FIELD_KEYS
        // 测试、粘贴、删除。`REACHED` 接在供应商的名字后面；`NOT_FETCHED` 的 `%` 是哪一家，后面接着为什么。`DROP_TOO`、`DROPPED_TOO` 的 `%` 是指着它的几项，中间是 `AND`。
        TESTING FETCHED REACHED NOT_FETCHED NO_PROGRAM NO_CLIPBOARD DROP_PROVIDER DROP_MODEL DROP_TOO AND KEY_STAYS DROP DROPPED DROPPED_TOO NOT_OWN
        // 只写在共用的配置里的几家：它们的标题，改它的时候说的，写在那里选好的模型后面的，密钥的提示，删不了。
        SHARED_CONFIG FROM_SHARED IS_SHARED SHARED_KEY NOT_HERE
        // 通用页的默认预设。预设那一页：主菜单里的两行，列表、编辑的窗、只看的窗的按键；窗里名称那一行、两组的名字，名单里写着、已经没有的一样，和在 MCP 页、技能页关闭了的一个后面写的；
        // 新建、删除问的，新建好了；名称不行、配置读不懂；自带的不能编辑、删除。
        NEW_ONES DEFAULT_ONE DEFAULT_ONE_IS PRESETS PRESETS_HAS LIST_KEYS SHEET_KEYS VIEW_KEYS PRESET_NAME TOOLS FACTS GONE_KEY SERVERS SERVER_OFF SKILL_OFF NEW_PRESET DROP_PRESET DROP_KEEPS MADE
        NEED_NAME OWN_NAME BAD_NAME TAKEN_NAME BROKEN
        // 能开关的几样叫什么，见 `presets.rs` 的 `ROWS`。
        ON_VIEW ON_WAKEUP ON_SESSIONS ON_MESSAGE ON_AGENT ON_JOBS ON_USAGE ON_WEB ON_TIME ON_WORKDIR ON_SESSION ON_MODEL ON_HARNESS ON_MACHINE ON_PROFILE ON_GUIDE ON_MEMORY
        // 首次引导：几步的名字，每一步的标题、说明、能选的几行，底部的按键。`START` 是由 `mi` 打开的，`END` 是自己运行的。
        // `HOLDS` 到 `LEVELS` 是停着的模型的资料：窗口多大、能不能看图片、输入和输出的价格、思考强度从哪一档到哪一档。
        STEPS ICONS_ASK BOXES VENDOR VENDOR_IS FOUND ABOVE BELOW KEY_IS ENV_IS PLACE_IS FAILED OWN_VENDOR OWN_IS ASKS TEST AGAIN ANYWAY MODEL_IS FIND HOLDS SEES BLIND COSTS LEVELS PROMPT_ASK USER_ASK USER_LIKE SKIP NEXT ALL_DONE START END DONE_IS
        FIRST_KEYS VENDOR_KEYS FILL_KEYS TURN_KEYS ACT_KEYS MODEL_KEYS PROMPT_KEYS DONE_KEYS
        // 选择预设那一步：说明；三行，头一行、末一行后面各写什么；按键。
        PRESET_ASK KEEP_USUAL USE_FULL MAKE_PRESET MAKE_IS PRESET_KEYS
        // 引导的最后一步，把 AI 集成进 shell；`HOOK_INTO` 是 shell 的名字，`HOOK_OVER` 前面多一个被停用的。
        HOOK_TITLE HOOK_ASK HOOK_INTO HOOK_OVER
        // `mi shellhook`：写进启动文件的说明，装好、移除、装没装；`NOT_CHANGED` 是文件和原因，`BY_HAND` 是要人自己加的几行，`HOOK_MARKS` 是启动文件里多着没有结尾的开头。
        HOOK_WROTE HOOKED UNHOOK UNHOOKED HOOK_ON HOOK_OFF HOOK_STRAY HOOK_EDITED HOOK_MARKS NOT_CHANGED BY_HAND NOT_OURS DANGLING OLD_BASH WHICH_SHELL
        // 别家的集成也在：是谁的、在哪，怎么改用这里的，问要不要，不换，换掉了。
        RIVAL RIVAL_HOW RIVAL_ASK RIVAL_STAYS RETIRED
    }
    { HOOK_USAGE { USE_HOOK USE_INSTALL USE_UNINSTALL USE_STATUS USE_WHICH USE_REPLACE } }
    {}
}

/// 现在的界面语言在配置里怎么写。
#[cold]
pub fn lang() -> &'static str {
    table::nth(LANGS, '\n', opt::LANGUAGE.get() as usize / 2)
}

/// 界面语言的第 `i` 种写法：配置里怎么写、给人看的字。
pub fn language(i: usize) -> Option<(&'static str, &'static str)> {
    if i == 0 {
        return Some(("auto", FOLLOW.get()));
    }
    let code = table::nth(LANGS, '\n', i - 1);
    (!code.is_empty()).then(|| (code, NATIVE.of(i as u32 - 1)))
}

/// 操作方式的第 `i` 种写法是怎么用的，在 `MODE_IS` 里。
#[cold]
pub fn mode(i: usize) -> &'static str {
    table::nth(MODE_IS.get(), '\n', i + 1)
}

/// 操作方式的第 `i` 种写法。
#[cold]
pub fn modes(i: usize) -> Option<(&'static str, &'static str)> {
    [("vim", "Vim"), ("arrows", MODE_ARROWS.get())].get(i).copied()
}

/// 回复语言的第 `i` 种：在配置里就写它自己的名字。头一种是不设，最后一种（第 [`reply_last`] 种）自己写。
#[lean]
pub fn reply(i: usize) -> Option<(&'static str, &'static str)> {
    match i.checked_sub(1).map(|n| table::nth(REPLIES.get(), '\n', n)) {
        None => Some(("", NO_REPLY.get())),
        Some("") => (i == reply_last()).then(|| ("\n", OTHER_REPLY.get())),
        Some(name) => Some((name, name)),
    }
}

#[lean]
pub fn reply_last() -> usize {
    REPLIES.get().lines().count() + 1
}

/// 明暗的第 `i` 种写法。
#[cold]
pub fn looks(i: usize) -> Option<(&'static str, &'static str)> {
    let code = ["auto", "dark", "light"].get(i)?;
    Some((code, table::nth(THEME_NAMES.get(), '\n', i)))
}

/// 开关的第 `i` 种写法。
#[cold]
pub fn switch(i: usize) -> Option<(&'static str, &'static str)> {
    [("true", ON), ("false", OFF)].get(i).map(|x| (x.0, x.1.get()))
}

/// 铺不铺底色的第 `i` 种写法：比开关多一种自动，和明暗的那一种同一个字。
#[cold]
pub fn grounds(i: usize) -> Option<(&'static str, &'static str)> {
    if i == 0 { looks(0) } else { switch(i - 1) }
}

/// 图标的第 `i` 种写法。
pub fn icons(i: usize) -> Option<(&'static str, &'static str)> {
    [("nerd", NERD), ("plain", PLAIN)].get(i).map(|x| (x.0, x.1.get()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 主程序有的语言，配置程序都有，先后也一样：选的是第几种，两边要对得上。
    #[test]
    fn the_languages_are_the_same_as_in_the_main_program() {
        assert_eq!(CHOICES, crate::head::tui::tx::CHOICES);
        assert_eq!([language(0), language(1)], [Some(("auto", "跟随系统")), Some(("zh", "中文"))]);
    }

    /// 每一种语言的占位一样多；分单数、复数的，每一种写法里都一样。
    #[test]
    fn every_language_has_the_same_places_to_fill() {
        for (i, name) in NAMES.iter().enumerate() {
            let places = |s: &str| s.matches('%').count();
            assert!(WORDS.iter().flat_map(|w| w[i].split('|')).all(|s| places(s) == places(WORDS[0][i]) && !s.is_empty()), "{name}");
        }
    }
}
