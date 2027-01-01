# fish 的脚本。开头三个变量和注释怎么去掉见 zsh 的那一份。
set -g __mi_agent @
set -g __mi_agent_session @
set -g __mi_agent_picks

# 见 zsh 的那一份。
function __mi_agent_call
    test -n "$__mi_agent_picks"; and set -a argv --program $__mi_agent_picks
    $__mi_agent shellhook $argv --session $__mi_agent_session --pid $fish_pid
end

# 见 zsh 的那一份。
function __mi_agent_words
    printf %s $argv[1]
    string match -q '*]*' -- $argv[1]; and set -q __mi_agent_blocks[1]; and printf '\0%s' $__mi_agent_blocks
end

# 提前敲的字放到命令行上。交字来的那一截管道末尾都接着 `cat`：`mi` 的头一个进程马上就退出，fish 只等它；管道关上了才是答完了。
# 写明 `command`：`cat` 常被换成函数（`alias cat=bat` 也是），末尾是函数的话 fish 不等，一个字都答不出来。
function __mi_agent_typed
    # 斜杠命令换了会话、换了选好的，见 zsh 的那一份。
    if string match -q \x1f'*' -- "$argv[1]"
        set -l got (string split -m 3 \x1f -- $argv[1])
        set __mi_agent_session $got[2]
        set __mi_agent_picks $got[3]
        set argv[1] $got[4]
    end
    commandline -i -- "$(string join \n -- $argv)"
end

# 「找不到命令」的处理等到头一个提示符才换：`conf.d` 比 config.fish 先读，那里面也可能装一个（CachyOS 就这样）。
function __mi_agent_ready --on-event fish_prompt
    functions -e __mi_agent_ready
    # 装以前就有的「找不到命令」的处理存一份，不是说给 AI 的交回它。又读一遍这份脚本的不再存。
    if functions -q fish_command_not_found; and not string match -q '*__mi_agent_call*' -- (functions fish_command_not_found | string collect)
        functions -e __mi_agent_was_not_found
        functions -c fish_command_not_found __mi_agent_was_not_found
    end
    # vi 的命令状态里从剪贴板贴的几个键（`"+p` 这些），fish 自己绑了才换：平常的模式下绑了它们，敲一个 `"` 要等到下一个键才显示。
    for reg in '"*' '"+'
        string match -q '*fish_clipboard_paste' -- (bind -M default $reg'p' 2>/dev/null)[-1]; or continue
        bind -M default $reg'p' 'set -g fish_cursor_end_mode exclusive' forward-char 'set -g fish_cursor_end_mode inclusive' __mi_agent_paste
        bind -M default $reg'P' __mi_agent_paste
    end

    # 按回车时头一个词认不出来的那一行（见 zsh 的 `__mi_agent_vague`），运行起来找不到直接写在里面的命令，才是一句话。提示符和命令替换、启动文件
    # 和事件（这时没有正在跑的命令行）、函数和 `source`（正在跑的是它们，名字照敲的原样，带着引号）里的不是。提前敲的字不读，留给下一个提示符。
    function fish_command_not_found
        if test -n "$__mi_agent_vague"; and test -x $__mi_agent; and not status is-command-substitution
            and test -n "$(status current-commandline 2>/dev/null)"; and test "$(string unescape -- (status current-command))" = "$argv[1]"
            __mi_agent_words "$argv" | __mi_agent_call say --no-keys
        else if functions -q __mi_agent_was_not_found
            __mi_agent_was_not_found $argv
        else
            printf 'fish: Unknown command: %s\n' "$argv[1]" >&2
        end
        return 127
    end
end

# 是不是一句话，见 zsh 的那一份；`read` 里正在运行的是它。头一个词取没有展开的原文：展开会真的运行命令替换。不认识 `--tokens-raw` 的
# 老 fish 当成不知道，也记一笔。
function __mi_agent_is_talk
    test "$(status current-command)" = fish; and test -x $__mi_agent; and string match -qr '\S' -- $argv[1]; or return
    set -g __mi_agent_vague
    set -l line (string split \n -- $argv[1] | string match -vr '^\s*(#|$)')[1]
    set -l words (commandline --input="$line" --tokens-raw 2>/dev/null | string match -vr '^[A-Za-z_][A-Za-z0-9_]*=')
    test -n "$words"; or set __mi_agent_vague 1
    string match -qr '^\[[^[].*\]' -- "$words[1]"; and return
    if string match -qr '^/[A-Za-z][A-Za-z0-9_-]*$' -- "$words[1]"
        not test -e $words[1]; and not type -q -- $words[1]
        return
    end
    test (count $words) = 1; and string match -q '*/*' -- $words; and return 1
    set -l head $words[1]
    if string match -qr '^$|[(){};&|<>]|^(#|=|!|/|\./|\.\./|\.\.$)' -- "$head"
        return 1
    else if string match -qr '[\x27"$~%^!\x5c]' -- $head
        set __mi_agent_vague 1
        return 1
    end
    not type -q -- $head; and not abbr -q -- $head
end

# 回车。是话的清空命令行、照空的执行，等 fish 要画下一个提示符时再说（下面的函数）：这时 fish 才放开终端。清空和重画之间终端先不画，
# 不然闪一下。
function __mi_agent_enter
    commandline -f expand-abbr
    # vi 的命令状态下按的，下一行从插入开始：fish 自己绑的回车也这样。
    string match -q -- '*-m insert*' (bind --preset -M $fish_bind_mode \r 2>/dev/null); and set fish_bind_mode insert
    set -l line (commandline -b | string collect)
    if __mi_agent_is_talk "$line"
        # 有的启动文件把 `history` 换成不看参数的函数，只为了加上时间。
        builtin history append -- "$line"
        set -g __mi_agent_said "$line"
        printf '\e[?2026h\e[?25l'
        commandline -b -- ''
        commandline -f execute
        return
    end
    commandline -f execute
end

# 那句话在提示符后面照普通的字色重画，后面几行缩两格，再交出去。
function __mi_agent_talk --on-event fish_prompt
    set -q __mi_agent_said; or return
    set -l said $__mi_agent_said
    set -e __mi_agent_said
    set -l lines (string split \n -- $said)
    set -l prompt (fish_prompt | string collect -N | string split \n)
    printf '\e[1A\e[%dG' (math (string length --visible -- "$prompt[-1]") + 1)
    set_color normal
    printf '%s\n' $lines[1] '  '$lines[2..]
    printf '\e[?2026l'
    set -g __mi_agent_busy
    # 函数的名字里不能有 `/`，占满窗口的两样在这里运行。
    switch "$(string trim -- $said)"
        case /tui
            __mi_agent_call tui
        case /config /settings
            $__mi_agent config
        case '*'
            __mi_agent_typed (__mi_agent_words $said | __mi_agent_call say | command cat)
    end
    set -e __mi_agent_busy
end

# 后台的事有了结果，见 zsh 的那一份。fish 照自己记得的位置往上回，再画提示符：画完补上同样多的换行，才不会盖掉画的。
function __mi_agent_report --on-signal SIGURG
    if set -q __mi_agent_busy; or test "$(status current-command)" != fish
        __mi_agent_call report --no-keys
        return
    end
    set -l up -1
    for line in (string split \n -- "$(fish_prompt | string collect -N)$(commandline -bc | string collect -N) ")
        set up (math "$up + 1 + floor(($(string length --visible -- "$line") - 1) / $COLUMNS)")
    end
    test $up -gt 0; and printf '\e[%dA' $up
    printf '\r\e[J'
    __mi_agent_typed (__mi_agent_call report | command cat)
    test $up -gt 0; and string repeat -N -n $up \n
    commandline -f repaint
end

# Ctrl+J 在话里换行，见 zsh 的那一份。
function __mi_agent_newline
    set -l line (commandline -b | string collect)
    if __mi_agent_is_talk "$line"
        commandline -i \n
    else
        __mi_agent_enter
    end
end

# Ctrl+V，见 zsh 的那一份。没有装读剪贴板的程序、程序不在了的，照 fish 自己的贴；`read`、正在搜历史的也是，
# 那里要的是原来的字，它会贴进搜的那一行。只交回一段的，是人看得见的字，由 fish 自己的那个函数插进去：它在单引号里会转义，
# 去掉几行开头的空白和 `$ `。老的 fish 没有这个函数。
function __mi_agent_paste
    set -l got
    set -l how --shell fish
    set -l left "$(commandline -bc)"
    __mi_agent_is_talk "$left…"; or set -a how --command
    if test -x $__mi_agent; and test "$(status current-command)" = fish; and not commandline --search-field >/dev/null 2>&1
        set got (printf '%s\0' $left $__mi_agent_heads | __mi_agent_call paste $how 2>/dev/null | string split0)
    end
    if not set -q got[1]
        fish_clipboard_paste
    else if not set -q got[2]; and functions -q __fish_paste
        __fish_paste $got
    else
        commandline -i -- $got[1]
        if set -q got[3]
            set -ga __mi_agent_blocks $got[3..]
            set -ga __mi_agent_heads (string sub -l 500 -- $got[3..])
        end
        test -z "$got[2]"; or __fish_echo printf '%s\n' $got[2]
    end
end

for __mi_agent_mode in default insert
    bind -M $__mi_agent_mode \cv __mi_agent_paste
    bind -M $__mi_agent_mode \r __mi_agent_enter
    bind -M $__mi_agent_mode \n __mi_agent_newline
    # 新的 fish 把这两个键叫别的名字；老的不认识。
    bind -M $__mi_agent_mode enter __mi_agent_enter 2>/dev/null
    bind -M $__mi_agent_mode ctrl-j __mi_agent_newline 2>/dev/null
end
set -e __mi_agent_mode
# vi 里选着一段的时候。
bind -M visual \cv __mi_agent_paste
