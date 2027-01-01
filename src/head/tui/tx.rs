//! 界面文案：有哪几句、怎么取。每一种语言的字在 `tx/` 里各占一个文件；怎样加一句、加一种语言见 `docs/写法.md`。属于 head 层。

use super::opt;
use super::words;
use crate::base::fmt::{self, Arg};
use crate::base::opt as table;
use crate::base::split::{apart, boot};

// 不分语言的几段。
pub const SEP: &str = " · ";
/// 转圈的每一格。
pub const SPINNER: &str = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏";
/// 回答里三层列表的符号。
pub const BULLETS: &str = "▪•◦";
pub const TOK_S: &str = " tok/s";
/// 斜杠命令：一行一个，制表符后面是别名。说明是 [`ABOUT`]，先后一样。写成一段字：一张表的话，两个名字就有 32 个字节的指针和长度，每个进程启动时
/// 都要改写一遍，放在自己的内存里。
pub const COMMANDS: &str = apart!("cold", "new\nsessions\tresume\nrename\ndelete\nundo\trewind\nredo\nedit\njump\nclear\treset\ncompact\ncontext\nloop\nstop\nmodel\neffort\npreset\nconfig\tsettings\nstatus\ncolor\ncopy\nexport\nicons\nhelp\nexit\tquit\n");

/// `/help` 里的按键，一行一条；`{keys.…}` 换成配置里那一项的全部按键。说明是 [`KEYS_DO`]，先后一样。
pub const KEYS: &str = apart!("cold", "Enter\n{keys.newline}\n↑ ↓\n{keys.history}\n{keys.text_start} {keys.text_end}\n{keys.word_left} {keys.word_right}\n{keys.delete_word}\n{keys.clear}\n{keys.editor}\nCtrl+Enter\nEsc Esc\n{keys.effort_up} {keys.effort_down}\n{keys.stash}\n{keys.paste}\n↓\n←\n{keys.page_up} {keys.page_down}\n{keys.bottom}\n{keys.redraw}\n{keys.suspend}\n{keys.quit}\n");

/// 把以前分在几处的数据搬到一处（安装脚本的一个动作）。
pub const MOVE: &str = apart!("cold", concat!("curl -fsSL https://shorin.xyz/", own!(), "setup | sh -s -- migrate"));

include!("tx_list.rs");

// `%` 依次换成数字或者一段字；按数字分单数、复数的用 `|` 隔开两种写法。`{keys.…}` 是配置里的键名，显示时换成这一项的头一个按键，见 `keys::told`。
words! {
    // 每种语言一行：`tx/` 里的文件名，也是 `ui.language` 的写法；系统的语言以什么开头（不分大小写，从上往下头一个对上的算）。
    {
        zh "zh"
        en "en"
    }
    {
        // 输入框：`%` 是粘贴了几行。
        PASTE STASHED
        // 时间线。`OMITTED` 的第二个 `%` 是「不止这么多」时的加号。
        THINKING THOUGHT RUN_COMMAND VIEW OMITTED
        // 回合没有正常结束。
        INTERRUPTED FAILED
        // 概要行，经 `brief` 取。
        RAN USED TOOLS THOUGHTS ERRORS REPORTS THOUGHT_FOR
        // 流光的词库，用 `|` 隔开：刚开始、跑了一会儿（`pulse.later_after_s`）、跑了很久（`pulse.latest_after_s`）；后面接着的重试、停下来等压缩。
        PULSE PULSE_LATER PULSE_LATEST RETRY COMPACTING
        // 等着送的话，鼠标停着的一句后面写的。
        WITHDRAW
        // 界面和提示。
        TO_BOTTOM ESC_HINT EXIT_HINT UNREAD SWITCHING LISTING
        // 回答里的图片，后面接着说明和 `]`。放在少用的一组里，画一张图片要多载入两片。
        IMAGE_OF
        ;
        // `schedule_wakeup` 那一步的名字，到点交进来的那一句前面也写它；停了的。
        WAKEUP WAKEUP_STOPPED
        // 查看的是图片，标题后面写它的宽和高。
        IMAGE
        // 后台命令：那一步标题后面的字、状态行上的条数，失败的后面接退出码或者信号。
        JOB_RUNNING JOBS JOB_EXIT JOB_SIGNAL
        // 概要行里子代理的报告有几份，接在后台命令的那一格（`REPORTS`）后面。
        AGENT_REPORTS
        // 别处发来的那一行，后面接着那句话：哪个会话，点开时带着标题的；哪个子代理，同上；派这个子代理的，不是会话发来的。来回太多停下来的一行。
        FROM_SESSION FROM_TITLED FROM_AGENT FROM_AGENT_TITLED FROM_MAIN FROM_OUTSIDE HOPS_PAUSED
        // AI 往工具目录里添了、从里面去掉了一件，正文里的一行。
        TOOL_ADDED TOOL_REMOVED
        // 后台面板：边框上的标题、条数、按键（两个 `%` 是上下移动的、停止的）；一条命令后面的状态写在 `STATE` 里。
        PANEL PANEL_COUNT PANEL_HINT STATE RUNNING DONE STATE_FAILED STATE_STOPPED NO_OUTPUT OUTPUT_BINARY OUTPUT_GONE MORE_ENDED
        LESS_ENDED
        // 模型服务要求等很久的，接在它的原话后面。
        WAIT_MIN WAIT_HOUR
        // 发出去的话带着图，这时的模型看不了，也没有配别的；默认多模态模型没有看成，`%` 是原因。
        BLIND SIGHT_FAILED
        // 状态行里会话卡住了：为什么、能点的按钮。少见的提示。
        CONTEXT_OVER COMPACT_FAILED COMPACT_NOW TOO_SMALL NO_CLEAR INPUT_CLEARED UNKNOWN_COMMAND COPIED COPY_TOO_BIG PASTE_TOO_BIG
        // 没有送出去、又没有放回输入框的有几条；shell 里写在回答下面，后面接着原文。
        KEPT_BACK LEFT_OUT
        // 读剪贴板：还没有读到；等着它发送的；图片起的名字；为什么没有放进来；带不了图的命令。`!` 的提示，它也带不了图。
        PASTE_FULL CLIP_READ CLIP_WAIT CLIP_FIRST IMAGE_NAME IMAGE_TOO_BIG CLIP_LOST CLIP_MISSING CLIP_EMPTY CLIP_LATE NO_IMAGES BANG_TIP BANG_IMAGES
        NOTHING_TO_STOP NOTHING_TO_COPY NO_SESSIONS UNDO_LOST NO_UNDO NO_REDO NO_EDIT TURN_RUNNING NO_CONFIGURATOR CONFIGURATOR_DIED NO_OPENER NOT_OPENED
        NOT_IN_RESCUE NO_DRAFT EDITOR_UNSTARTED EDITOR_EXIT EDITOR_KILLED EDITOR_NOT_UTF8 EDITOR_UNREAD EDITOR_GONE
        // `/export`：还没有说过话、正在写、写好了（`%` 是文件、多大）、没写成（原因）；文件里两种小标题。
        NO_EXPORT EXPORTING EXPORTED NOT_EXPORTED YOU REPLY
        // `/edit` 正在编辑时写在输入框的上边框里；换了会话，不编辑了。
        EDITING EDIT_LEFT
        // `/help`：标题、下边框写的键（`%` 是滚动的），按键那一段的标题，同一件事的几个按键怎么隔开。
        HELP HELP_HINT KEYS_TITLE OR
        // 压缩上下文：没有可压的、撤回了，压完在正文里写的一行（压以前、以后占多少）；清空了的一行，撤回了清空。
        NO_COMPACT UNCOMPACTED COMPACTED CLEARED UNCLEARED
        // 输入框下面的子代理：主会话那一行；前面、后面没有画出来的有几个；收着的几个，接在名字后面；在回答；上边框右边写的，`%` 是名字。
        MAIN_ROW MATES_ABOVE MATES_BELOW MATES_IN REPLYING AGENT_TAG
        // 循环：正文里的一行（后面接着那句话，或者说做什么由模型定）、停了；怎么再开始；正忙的时候开了。
        LOOP LOOP_AUTO LOOP_STOPPED LOOP_AGAIN LOOPING
        // 会话列表；选中的会话一时读不了，`%` 是过几秒再试，试够了还是不行。
        UNTITLED NOW DAYS HOURS MINUTES READ_AGAIN READ_LATER
        // 会话从别的窗口的后台移来了；停掉了几样的，后面依次接着这几个，两样之间是 `OR`。
        TAKEN TAKEN_AND TAKEN_JOBS TAKEN_AGENTS TAKEN_STOPPED
        // 退出时没有做完的那一轮。
        HALTED
        // 列表里勾选和删除：下边框的按键，两个 `%` 是上下移动的键、`TICK_HINT`（空格算搜索的字的时候没有）；标题后面勾了几个；第一次按
        // `Ctrl+D` 以后问的，选中的一个（`%` 是标题）、勾了几个；`/delete` 时还没有说过话的、正在回答的、看着子代理的；删完了的几种说法：一个（标题）、
        // 几个，都没删成（原因），删了几个、几个没删成（原因），留下了别的文件（会话的编号）。
        SESSIONS_HINT TICK_HINT TICKED DELETE_ONE DELETE_MANY NOTHING_TO_DELETE DELETE_RUNNING DELETE_LED DELETED DELETED_MANY NOT_DELETED PART_DELETED FILES_LEFT
        // 输入历史的列表：下边框的按键；多行的一条，第一行以外还有几行；一条都没有；正在读；还没有打字时搜索那一行写的；预览放不下的还有几行。
        HISTORY_HINT MORE_LINES NO_HISTORY LOADING_HISTORY FILTER_HISTORY MORE_BELOW
        // `/jump` 的列表：下边框的按键；正在读；选的那一句没有了；一条都没有；没有列全的；还没有打字时搜索那一行写的。
        JUMP_HINT LOADING_SAID NO_JUMP NO_SAID RECENT_ONLY FILTER_JUMP
        // 列表：思考强度的标题，后面接模型；搜索的字前面的；下边框的按键（两个 `%` 是上下移动的和「只切换」，一个的是上下移动的），能搜索的前面加上 `FIND_HINT`，正在搜索时只写
        // `FINDING_HINT`（`%` 是上下移动的）；一条都没有时写的（会话、模型的各写各的）；没有密钥的模型；不指定强度的
        // 那一条。换好了的三种说法，`%` 是 `WHAT_…` 里的一个，默认没有写成的接着写原因；会话选过的模型不能用了，两个
        // `%` 是原来的、现在的。
        EFFORT SEARCH PICK_HINT SWITCH_HINT FIND_HINT FINDING_HINT NO_MATCH NO_SUCH_SESSION NO_SUCH_MODEL LOADING_MODELS ADD_MODEL NOT_LOADED NO_DATA NO_EFFORT DEFAULT KEPT NOT_DEFAULT NOT_KEPT WHAT_MODEL WHAT_EFFORT REPLACED
        // 会话选过的模型不能用了，也没有默认的（`%` 是原来的），后面接着怎么换。
        REPLACED_NONE PICK_ONE
        // 模型分级里没有填模型的一档；用着它（`%`）发不了请求，去哪里填：选它的时候说的，说完话写在一轮末尾的，`mi ask` 说的。应急模式、配置程序说的是 `NO_MODEL`。配置里写着关掉思考，这个模型关不掉。
        UNSET NO_TIER TIER_GONE TIER_ASK ALWAYS_THINKS
        // `/rename`：怎么用；还没有说过话的；名字太长（`%` 是最多几个字）；改好了（`%` 是名字）、不要名字了；没有写成的，`%` 是原因。
        RENAME_USE NOTHING_TO_NAME NAME_TOO_LONG RENAMED UNNAMED NAME_LOST WINDOW_SET WINDOW_ONLY WINDOW_MODEL WINDOW_NONE WINDOW_USE
        // `/status`：下边框的按键；没有标题的会话；每一行里的几段，`ST_OF` 的两个 `%` 是窗口多大、占了百分之几。
        STATUS_HINT NEW_TITLE ST_EFFORT ST_WINDOW ST_SPEED ST_OF ST_FOLDS ST_LINE ST_ALL ST_IN ST_OUT ST_BREAKS
        // 侧边栏：几段的标题；会话用的预设（`%` 是名字），后面写着改过、删了的（第二个 `%`）；压缩过几次。别的和 `/status` 用的一样。
        SIDE_DIR SIDE_PRESET SIDE_PRESET_IS SIDE_FOLDS SIDE_JUMPS SIDE_RECENT
        // 预设的列表：下边框的按键，应急模式的、问的时候的；自带的两张叫什么；换以前问的那一句；换好了在正文里写的一行。换好了的提示（`%` 是名字）：
        // 也设为默认了，只切换了，只设了默认；没有设成的接着写原因。自带的不能编辑、不能删除；第一次按 `d` 以后问的。
        PRESET_HINT PRESET_RESCUE_HINT ASK_HINT ALL_ON ALL_OFF ASK WORN WHAT_PRESET PRESET_BOTH PRESET_NOW PRESET_USUAL PRESET_SOON SOON_BOTH NOT_USUAL NO_EDIT_PRESET NO_DELETE DELETE_PRESET
        // 换了一套图标：换成了哪一套；没有写进配置的，`NOT_KEPT` 里填的。
        ICONS WHAT_ICONS
        // `/color`：终端重新答了它的颜色，换了、没有换；它没有说自己的颜色。
        COLORS_CHANGED COLORS_SAME COLORS_SILENT
        // 配置文件里写错的一处：`BAD_LINE`、键名、哪里不对（见 `line.rs`）。
        BAD_LINE BAD_UNKNOWN BAD_QUOTE BAD_ESCAPE BAD_NUM BAD_SPAN BAD_FLAG BAD_COLOR BAD_KEY BAD_FIXED BAD_SHIFT BAD_RARE BAD_SAME BAD_WORDS BAD_ASCII
        BAD_PROGRAM BAD_HEADER BAD_MARK BAD_FORM BAD_FILE BAD_PROMPT NOT_UTF8 IN_USE MORE_BAD
        // 几个程序共用的几份里的：前面写是哪个文件，后面同上；只有那里才有的几种不对。
        SHARED_LINE SHARED_FILE SHARED_ONLY SHARED_ENV SHARED_SECRET SHARED_MORE NOT_A_FILE
        // 读不成的技能：只有一个的写名字，几个的写个数。
        ODD_SKILL ODD_SKILLS
        // 标准错误上写的：不在终端里、信号接不上、崩溃的记录在哪里（后面接路径）、`--md` 的文件读不了；命令行上写错了什么（`%` 是那个参数）、哪一头用不了、为什么停下。
        EXPOSED NOT_TTY NO_SIGNALS CRASHED UNREADABLE NO_OPTION MEANT NO_VALUE BAD_FORMAT BAD_TIME BAD_STEPS BAD_DIR NO_FILE NO_MESSAGE INPUT_TOO_BIG NO_STDIN NO_STDOUT NO_CWD TIMED_OUT NO_MORE LINGERS OTHERS_WORK
        STEP_FAILED NEW_ONLY ONE_SESSION
        // `mi ask` 收尾的一行：输入、命中缓存的、占百分之几、输出。
        COUNTED
        // 数据还在以前的位置（`%` 是那里的配置目录），下一行是 [`MOVE`]。
        LEFT_BEHIND
        // 退出界面以后写在终端上的，下一行是命令。
        RESUME
        // 命令行上写的预设（`%`）不存在；默认的不存在；写了两张。
        NO_PRESET PRESETS_ARE NO_DEFAULT ONE_PRESET
        // 取不到模型资料，后面接原因；地址下面没有列表的，写在对方的原话前面。
        NO_MODELS NO_LIST_HERE
        // 应急模式：输入框上边框右边的字；只能和它一起写的参数（`%`）、不会的接口（`%`）；没有可用的模型，缺哪个参数。
        RESCUE RESCUE_ONLY BAD_API NO_RESCUE URL_AND_MODEL
        // shell 集成：开着的终端里还是旧的脚本；配置程序不在，应当放在哪个目录。
        OLD_HOOK WHERE_CONFIGURATOR
        // 提示符后面的斜杠命令：办不了的，办好了、全屏界面里看得见而不说的；`/preset` 的列表里办不了的，和它的按键（`%` 是只切换的）。
        FULL_SCREEN NEW_SESSION SWITCHED STOPPED_ALL PRESET_ELSEWHERE PRESET_SHELL_HINT
        // `mi acp` 回给编辑器的错：还没有握手；上一句还没有答完；没有字；列会话时带来的翻页的记号；工作目录写得不对、用不了（`%` 是原因）；选的模型、
        // 思考强度没有。还有：没有模型时下拉框里的一项；`/compact` 后面写什么；它带来的 MCP 服务没有接（`%` 是哪几个）。
        SAY_HELLO PROMPT_RUNNING PROMPT_EMPTY BAD_CURSOR RELATIVE_CWD BAD_CWD BAD_OPTION BAD_BASE64 NOT_IMAGE STALE_CURSOR BAD_PAGING NO_MODEL_SET COMPACT_HINT NO_SERVERS SERVERS_LONG SERVERS_MANY
    }
    {
        // 参数还在写的一步，先后见 `timeline::Step::call`：几种工具写显示的名称，别的写原名。
        PREPARE { PREPARE_RUN PREPARE_VIEW PREPARE_WAKEUP PREPARE_OTHER }
        // 输入框空着时轮着显示的；头一句也写在启动页上。
        TIPS { TIP_LIST TIP_NEWLINE TIP_UP TIP_STASH TIP_SCROLL TIP_SUSPEND TIP_EDIT TIP_SELECT TIP_UNDO TIP_JOBS TIP_HISTORY TIP_JUMP TIP_DELETE TIP_STOP TIP_BANG TIP_PASTE TIP_HELP }
        // 停了的为什么，先后见 `timeline::because`。
        WHY { WHY_ABORTED WHY_TIMED_OUT WHY_TOO_LARGE }
        // 列表的标题和条数。
        COMMANDS_HEAD { COMMANDS_TITLE COMMANDS_COUNT }
        SESSIONS_HEAD { SESSIONS_TITLE SESSIONS_COUNT }
        MODELS_HEAD { MODELS_TITLE MODELS_COUNT }
        PRESETS_HEAD { PRESETS_TITLE }
        // 斜杠命令的说明，先后见 `COMMANDS`。
        ABOUT { DO_NEW DO_SESSIONS DO_RENAME DO_DELETE DO_UNDO DO_REDO DO_EDIT DO_JUMP DO_CLEAR DO_COMPACT DO_CONTEXT DO_LOOP DO_STOP DO_MODEL DO_EFFORT DO_PRESET DO_CONFIG DO_STATUS DO_COLOR DO_COPY DO_EXPORT DO_ICONS DO_HELP DO_EXIT }
        // 命令后面能写什么，先后见 `Menu::commands`；开头空一格。
        TAKES { TAKE_PRESET TAKE_MODEL TAKE_EFFORT TAKE_LOOP TAKE_NAME TAKE_WINDOW }
        ;
        // `/help` 里 `/loop` 的几种写法和说明；按键的说明，先后见 `KEYS`。
        LOOPS { LOOP_BARE LOOP_EVERY LOOP_TOLD LOOP_NONE }
        LOOPS_DO { DO_LOOP_BARE DO_LOOP_EVERY DO_LOOP_TOLD DO_LOOP_NONE }
        KEYS_DO {
            KEY_ENTER KEY_NEWLINE KEY_ARROWS KEY_HISTORY KEY_ENDS KEY_WORDS KEY_DELETE_WORD KEY_CLEAR KEY_EDITOR KEY_NOW KEY_ESC KEY_EFFORT KEY_STASH KEY_PASTE KEY_JOBS KEY_BACK
            KEY_PAGE KEY_BOTTOM KEY_REDRAW KEY_SUSPEND KEY_QUIT
        }
        // 后台命令、子代理的回报那一行，先后见 `timeline::read_report`：做完了、出错了、停下的；子代理的还有在等回话、定了时间到点接着做。
        JOB_ENDED { JOB_DONE JOB_FAILED JOB_STOPPED }
        AGENT_ENDED { AGENT_DONE AGENT_FAILED AGENT_STOPPED AGENT_WAITING AGENT_SCHEDULED }
        // 子代理那一行写它怎么样了，先后见 `core::Doing`：排着队、在等回话、定了时间、做完了、出错了、停下了。
        MATE_IS { MATE_QUEUED MATE_WAITING MATE_SCHEDULED MATE_DONE MATE_FAILED MATE_STOPPED }
        // 列表里一张预设后面写的，先后见 `App::list_presets`；换以前问的三个选项。
        PRESET_IS { BUILT_IN USUAL_ONE THIS_ONE EDITED GONE }
        ANSWERS { ANSWER_YES ANSWER_COMPACT ANSWER_NO }
        // 列表里每个会话在哪里开着，先后同 `core::Live`，最后两个是运行完了、出错停下了还没有看过的。
        LIVE { LIVE_CLOSED LIVE_IDLE LIVE_BUSY LIVE_ELSEWHERE LIVE_BUSY_ELSEWHERE LIVE_HALTED LIVE_UNSEEN LIVE_FAILED }
        // `/status` 每一行的名字，先后见 `app/status.rs`。
        ST_NAMES { ST_ID ST_DIR ST_PRESET ST_MODEL ST_CONTEXT ST_COMPACT ST_USAGE ST_HIT ST_COST }
        // 输入历史、`/jump` 的列表的标题和条数。
        HISTORY_HEAD { HISTORY_TITLE HISTORY_COUNT }
        JUMP_HEAD { JUMP_TITLE JUMP_COUNT }
        // 值是字的项不能这样写，先后见 `words::said`。
        BAD_TEXT { BAD_ICON BAD_EACH BAD_THREE BAD_PLAIN BAD_TIPS BAD_CHOICE BAD_SET BAD_BRACES BAD_LANGUAGE BAD_MODE BAD_LOOK BAD_GROUND }
        // 对方拒绝了，写在它的原话前面，先后见 `words::CODES`。
        CODES { CODE_KEY CODE_QUOTA CODE_DENIED CODE_NOT_FOUND CODE_LIMITED }
        // 系统说的原因，先后见 `fsx::NAMED`；写成空的就用系统的原话。
        OS { OS_NONE OS_DENIED OS_NOT_ALLOWED OS_IS_DIR OS_NOT_DIR OS_READ_ONLY OS_FULL OS_QUOTA OS_MEMORY OS_REFUSED OS_RESET OS_PIPE OS_NETWORK OS_HOST OS_LATE OS_BIG }
        // 少了模型、地址、密钥（`%` 是哪一家），后面接着去哪里填：先后见 `words::LACKS`、`words::SETTINGS`。
        LACKS { LACK_MODEL LACK_URL LACK_KEY }
        FILL { FILL_ASK FILL_HERE }
        // 供应商、模型的几种写错，先后照 `core/route.rs` 里的 `SAY_…`。
        BAD_SAY { SAY_URL SAY_KEY_MOVED SAY_MODEL SAY_DRIVER SAY_KEY SAY_LIST SAY_PRESET SAY_RATE SAY_UNIT SAY_TIMES SAY_OUTSIDE SAY_TEMPERATURE SAY_CATALOG SAY_TWIN }
        // 在 shell 里说话，还没有配置供应商：一句一行，怎么移除的上面空一行。
        HOOK_ASK { HOOK_TYPO HOOK_NONE HOOK_KEYS HOOK_REMOVE HOOK_UNINSTALL }
        // `mi --help`：一句一行，三段中间空一行；不超过 80 列。
        // 头一段里 `reload`、`ask`、`acp` 是第几行写在 `line.rs` 的 `RELOADS`、`ASKS`、`ACP`。
        USAGE { USE USE_TUI USE_RESCUE USE_RELOAD USE_ASK USE_ACP USE_CONFIG USE_MCP USE_HOOK USE_TOOL USE_VERSION USE_HELP }
        USAGE_INPUT { USE_STDIN USE_STDOUT }
        USAGE_OPTIONS { USE_OPTIONS USE_SESSION USE_LAST USE_PRESET USE_FORMAT USE_TIMEOUT USE_STEPS USE_CD USE_FILE USE_MODEL USE_SYSTEM USE_BARE USE_EPHEMERAL USE_IN_RESCUE USE_URL USE_API USE_APIS USE_YES USE_KEY }
    }
    // 程序自己报的错：日志、ACP 里的英文原文。冒号开头的那一种接在「HTTP 308」后面，空格结尾的后面接着名字。英文原文只在报错的地方有一份，这里存的是算出来的数。
    {
        NO_LOG = "cannot write the session log; check disk space and directory permissions"
        NO_FOLD = "nothing to compact"
        POOR_FOLD = "not compacted: it would save only "
        NO_CONTEXT = "the context is empty"
        NOT_READ = "cannot read the session log"
        NO_TASK = "cannot read the task"
        NO_LOOP = "no loop is running"
        LOOP_WHAT = "add a prompt after the interval"
        LOOP_OFF = "the preset turns off wakeups"
        NO_NEW = "cannot create a session"
        NO_MEMFD = "cannot create a session: the system does not allow memfd_create"
        NO_SUCH = "the session does not exist"
        NO_LAST = "there is no session to continue"
        MANY = "the id matches more than one session; write more of its digits"
        SEGMENTS = "the session is in an old format that is no longer supported"
        FORKED = "the forked subagent session of an older version cannot be opened"
        // `%` 是 [`MOVE`]，由 `words::told` 填上。
        UNDONE = "the session has undone turns that are not migrated from an older version"
        NO_HOME = "the HOME variable is not set, so the session cannot be saved"
        ELSEWHERE = "the session is open in another window"
        NO_MODEL = "no model is set; in config.toml, set models."
        NO_PROVIDER = "the model must be <provider id>/<model>"
        NO_ADDRESS = "no base_url in config.toml for provider "
        NO_LENT = "no base_url in config.toml to use with the temporary key for provider "
        NO_KEY = "no valid key in secrets.toml or the environment for provider "
        NO_KEY_ENV = "no valid key in environment variable "
        // 要拼的写在括号里。
        WHOSE_KEY = (concat!("cannot tell whose ", own!("KEY"), " is"))
        KEY_UNSET = "no API key"
        NOT_LISTED = "the provider is not in the model catalog"
        BAD_LISTED = "the model catalog is not valid"
        CATALOG_AWAY = "cannot download the model catalog: "
        NO_LIST = "the provider returned an empty list"
        NOT_A_LIST = "the reply is not a model list; check the address"
        NO_WORD = "cannot get the model list: the process exited unexpectedly"
        NO_TLS = "this build has no https support; the url must start with http://"
        NOT_HTTP = "the url must start with http:// or https://"
        URL_USER = "the url must not contain a user name or password"
        URL_PORT = "the port in the url must be an integer from 1 to 65535"
        URL_HOST = "the url has no host name"
        URL_NAME = "the host name in the url is not valid"
        PROXY_KIND = "the proxy address must start with http://"
        PROXY_BAD = "the proxy address is not valid"
        PROXY = "cannot connect to the proxy: "
        PROXY_NO = "the proxy refused the connection: HTTP "
        NO_ROOTS = "no trusted root certificates were found; set SSL_CERT_FILE"
        CERT_OLD = "the provider's certificate has expired"
        CERT_EARLY = "the provider's certificate is not valid yet; check the system clock"
        CERT_HOST = "the provider's certificate is for another host name"
        CERT_WHO = "the provider's certificate is not trusted"
        CERT_BAD = "the provider's certificate is not valid"
        NO_COMMON = "the provider does not support TLS 1.2 or 1.3 with AES-128-GCM"
        NOT_TLS = "the provider does not use encryption; check the url's scheme and port"
        TLS_BAD = "the encrypted connection failed"
        TOO_LONG = "the conversation no longer fits in the model's context window: "
        STEPS = "the turn reached its request limit: "
        RESOLVE = "cannot resolve "
        CONNECT = "cannot connect to the provider: "
        SEND = "cannot send the request: "
        RECV = "cannot receive the reply: "
        CLOSED = "connection closed before the response"
        CUT = "connection closed in the middle of the response"
        BIG_HEADER = "the provider's response header is too large"
        NO_HTTP = "the provider's response is not HTTP"
        BAD_LENGTH = "the provider's response has a bad Content-Length"
        BAD_CHUNK = "the provider's response has a bad chunk size"
        MOVED = ": redirected to "
        AT_ONCE = "the provider sent the whole reply at once instead of a stream: "
        NOT_STREAM_SAID = "the reply was not a stream: "
        NOT_STREAM = "the reply was not a stream"
        BAD_JSON = "part of the reply was not valid JSON"
        POLICY = "the reply was stopped by the provider's content policy"
        POLICY_SAID = "the reply was stopped by the provider's content policy: "
        EARLY = "the reply ended before it was finished"
        EMPTY = "the reply was empty"
        NO_ROOM = "the reply hit the output limit before any text"
        NO_END = "the replies keep hitting the output limit"
        NAMELESS = "a tool call had no name"
    }
}

/// 照 `ui.language` 写的定语言，交回存的数；不认识的不收。
pub fn language(val: &str) -> Option<u32> {
    if val == "auto" { Some(system()) } else { table::index(LANGS, b'\n', val).map(|i| i as u32 * 2) }
}

/// 照系统的定：`LC_ALL`、`LC_MESSAGES`、`LANG` 里头一个写了的。测试不看这台机器是什么语言。
#[boot]
fn system() -> u32 {
    if cfg!(test) {
        return spoken(b"zh");
    }
    for v in ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().filter_map(std::env::var_os) {
        let v = v.as_encoded_bytes().trim_ascii();
        if !v.is_empty() {
            return spoken(v);
        }
    }
    spoken(b"")
}

/// 系统的语言写成 `locale` 时用哪一种：看它的开头；没有写的、没有这种语言的用英文。认法照旧版。
#[boot]
fn spoken(locale: &[u8]) -> u32 {
    let is = |l: &&str| l.bytes().enumerate().all(|(i, b)| locale.get(i).is_some_and(|a| a.eq_ignore_ascii_case(&b)));
    LOCALES.iter().position(is).unwrap_or(Lang::en as usize) as u32 * 2 + AUTO
}

/// 只有 macOS 上会有的一句（[`crate::core::CERTS_LATE`]），不放进各系统共用的那张表。
#[cfg(any(target_os = "macos", test))]
#[cold]
pub fn certs_late() -> &'static str {
    [zh::CERTS_LATE, en::CERTS_LATE][opt::LANGUAGE.get() as usize >> 1]
}

/// 还没有读配置、或者配置里没有写的时候。
#[boot]
pub fn follow_system() {
    table::store(&opt::TABLE.now[opt::LANGUAGE as usize], system());
}

#[cfg(test)]
#[path = "tx_tests.rs"]
mod tests;
