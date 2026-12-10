# litemiyu shellhook 的 fish 脚本：每次 fish 起来时由 `litemiyu shellhook script --shell fish` 现印，conf.d 里只有调它的那一行，
# 所以升级以后新开的 fish 自动用新的。底子是 Miyu 终端的 fish 脚本。@PROGRAM@ 在印的时候换成装的时候记下的程序，
# @HOOK@ 换成这一版脚本的记号（开着的 fish 升级以后还是旧脚本：程序看记号对不上的说一声重开）。

function __litemiyu_shellhook
    @PROGRAM@ shellhook --hook @HOOK@ $argv
end

# 这个终端的记号：进程号加一个随机数，程序照它认「这个终端的会话」（一个终端一个会话）。只有进程号的话，进程号被以后的
# shell 重用时会接上别人的会话。
set -g __litemiyu_terminal $fish_pid-(random)

# 装以前的「找不到命令」的处理（fish 自带的那一份，或者发行版、人自己改过的）：存一份，不是说给 LiteMiyu 的交回它，卸掉集成时
# （程序文件不在了，`__litemiyu_unhook`）装回去。同一个 fish 里再读一遍这份脚本的，已经存过的不再存。`SIGUSR1` 用不着存：fish 里
# 几个 `--on-signal SIGUSR1` 的函数各跑各的。
if functions -q fish_command_not_found; and not functions -q __litemiyu_original_command_not_found
    and not string match -q '*__litemiyu_shellhook*' -- (functions fish_command_not_found | string collect)
    functions -c fish_command_not_found __litemiyu_original_command_not_found
end

# 找不到的命令不是说给 LiteMiyu 的：交给原来的处理，没有的照 fish 自己的说法。
function __litemiyu_not_ours
    if functions -q __litemiyu_original_command_not_found
        __litemiyu_original_command_not_found $argv
        return 127
    end
    printf 'fish: Unknown command: %s\n' "$argv[1]" >&2
    return 127
end

function __litemiyu_insert_newline
    commandline -f expand-abbr
    commandline -i \n
end

bind ctrl-j __litemiyu_insert_newline
bind \cj __litemiyu_insert_newline
bind -M insert ctrl-j __litemiyu_insert_newline
bind -M insert \cj __litemiyu_insert_newline

# Ctrl+V（SP-1，同 Miyu 的 `__miyu_paste`）：程序自己读剪贴板，复制的文件、图收成块（`[图片 1]`），大段的字收成「已粘贴 N 行」，
# 插进命令行；说这句话时换回原文、带上附件。读不到剪贴板（没装剪贴板命令、读失败、是空的，退出码 1）的照 fish 自己的粘贴；
# 剪贴板里有东西、收不成的（不是文字、图片收不下，退出码 2）只把原因印在提示符上面，什么都不插：fish 自己的粘贴会把图片的字节
# 插进命令行（2026-12-07 项目主人报）。
function __litemiyu_paste
    # 命令替换按行拆开：拼回去（`set` 之后的 $status 是命令替换的）。
    set -l got (__litemiyu_shellhook paste --shell fish --shell-pid $fish_pid --terminal $__litemiyu_terminal 2>/dev/null)
    switch $status
        case 0
            commandline -i -- (string join \n -- $got)
        case 2
            # 印在命令行下面、提示符照原样重画（fish 自带的 `__fish_echo`；没有它的老 fish 印了再重画）。
            if functions -q __fish_echo
                __fish_echo printf '%s\n' (string join \n -- $got)
            else
                printf '\n%s\n' (string join \n -- $got) >&2
                commandline -f repaint
            end
        case '*'
            fish_clipboard_paste
    end
end

bind ctrl-v __litemiyu_paste
bind \cv __litemiyu_paste
bind -M insert ctrl-v __litemiyu_paste
bind -M insert \cv __litemiyu_paste
# vi 命令态的 `"*p`、`"+p`（光标后面）、`"*P`、`"+P`（光标处）：fish 自己绑的是 `fish_clipboard_paste`，同样会插进图片的字节，
# 一起接管，挪光标照 fish 原来的。
for __litemiyu_reg in '*' '+'
    bind -M default "\"$__litemiyu_reg"p 'set -g fish_cursor_end_mode exclusive' forward-char 'set -g fish_cursor_end_mode inclusive' __litemiyu_paste 2>/dev/null
    bind -M default "\"$__litemiyu_reg"P __litemiyu_paste 2>/dev/null
end
set -e __litemiyu_reg

function __litemiyu_wrap_fish_prompt
    functions -q __litemiyu_original_fish_prompt; and return
    functions -q fish_prompt; or fish_prompt >/dev/null 2>/dev/null
    functions -q fish_prompt; or return

    functions -c fish_prompt __litemiyu_original_fish_prompt
    function fish_prompt
        if set -q __litemiyu_pending_buffer
            printf '\e[?25l'
        end
        __litemiyu_original_fish_prompt
        if set -q __litemiyu_show_cursor
            set -e __litemiyu_show_cursor
            printf '\e[?25h'
        end
    end
end

# 交出去的那句话在提示符那一行原样重放一遍，照普通的字色（不照报错色），上面留着你说了什么。
function __litemiyu_replay_buffer
    set -l buffer $argv[1]
    set -l lines (string split \n -- "$buffer")
    if test (count $lines) -gt 0
        set -l prompt (fish_prompt | string collect -N)
        set -l prompt_lines (string split \n -- "$prompt")
        set -l prompt_col (math (string length --visible -- "$prompt_lines[-1]") + 1)
        printf '\e[?25l'
        printf '\e[1A\e[%sG' $prompt_col
        set_color normal
        printf '%s\n' "$lines[1]"
        for line in $lines[2..-1]
            printf '  %s\n' "$line"
        end
        set_color normal
    end
end

# 放提前敲的字的临时文件（下面几处 `mktemp` 建的，[`__litemiyu_mktemp`]）：名字里是建它的 fish 的进程号，写成整个模板（`-t` 在
# macOS 上只当前缀，名字里留着 `XXXXXX`）；建不出来的什么都不印。AI 答话的时候关了终端（fish 收到 `SIGHUP` 退出）、被信号打断的，
# 答完以后删它的那几行跑不到：这里起来时照进程号认，建它的 shell 已经不在了的、属主是自己的删掉（2026-11-30 帮手九十七）。
function __litemiyu_temp_dir
    if set -q TMPDIR[1]; and test -n "$TMPDIR"
        echo $TMPDIR
    else
        echo /tmp
    end
end

function __litemiyu_mktemp
    mktemp (__litemiyu_temp_dir)/litemiyu-shellhook.$fish_pid.XXXXXX 2>/dev/null
end

for __litemiyu_file in (__litemiyu_temp_dir)/litemiyu-shellhook.*.*
    test -f $__litemiyu_file; and test -O $__litemiyu_file; and not test -L $__litemiyu_file; or continue
    set -l __litemiyu_pid (string match -r -- '^litemiyu-shellhook\.([0-9]+)\.' (string replace -r -- '.*/' '' $__litemiyu_file))[2]
    test -n "$__litemiyu_pid"; or continue
    kill -0 $__litemiyu_pid 2>/dev/null; or rm -f -- $__litemiyu_file
end
# 升级以前的写法（`mktemp -t litemiyu-shellhook.XXXXXX`，名字里没有进程号）：Linux 上是 `.` 加六个字母数字，macOS 上是
# `.XXXXXX.` 加八个，答话时另有一份 `.redo`。认不出是哪个 shell 建的：属主是自己、超过一天没动过的才删（还开着的旧 shell
# 答话时正用着的不会一天不动；2026-11-30 帮手一百零四）。
for __litemiyu_file in (__litemiyu_temp_dir)/litemiyu-shellhook.*
    string match -rq -- '^litemiyu-shellhook\.([A-Za-z0-9]{6}|XXXXXX\.[A-Za-z0-9]{8})(\.redo)?$' (string replace -r -- '.*/' '' $__litemiyu_file); or continue
    test -f $__litemiyu_file; and test -O $__litemiyu_file; and not test -L $__litemiyu_file; or continue
    set -l __litemiyu_old (find $__litemiyu_file -prune -mtime +0 2>/dev/null)
    test -n "$__litemiyu_old"; and rm -f -- $__litemiyu_file
end
set -e __litemiyu_file

function __litemiyu_restore_cursor
    # 交出去时开的同步输出：出错、被打断也要关上，不然认它的终端会一直等。
    printf '\e[?2026l\e[?25h'
end

function __litemiyu_on_prompt --on-event fish_prompt
    set -l litemiyu_status 0
    # 这一整段都算「在忙」：AI 答完时来的信号 fish 在 say 退出后的第一个空当办，那时还没画提示符（Miyu 实测）。
    set -g __litemiyu_busy 1
    if set -q __litemiyu_pending_buffer
        set -l buffer $__litemiyu_pending_buffer
        set -e __litemiyu_pending_buffer

        trap __litemiyu_restore_cursor INT TERM EXIT
        __litemiyu_replay_buffer "$buffer"
        # 清空输入行、重放都画完了：一次交给终端（开头在 __litemiyu_hand_to_ai）。
        printf '\e[?2026l'
        # AI 答话的时候提前敲的字：程序写进这个文件，答完放回命令行。$fish_pid 告诉它是哪个 shell：一个终端一个会话。
        # 临时文件建不出来的（/tmp 只读、满了）：照样说话，只是提前敲的字留不下；不带 `--leftover`（空着带的话后面的
        # 参数会被当成它的值，这句话就交不出去了），后面也不拿空的名字去认、去删文件。
        set -l leftover (__litemiyu_mktemp)
        set -l kept
        test -n "$leftover"; and set kept --leftover $leftover
        # /edit 放回来改过的这一句：替换上一轮重来（`--redo`）。
        set -l redo
        set -q __litemiyu_pending_redo; and set redo --redo
        set -e __litemiyu_pending_redo
        printf '%s' "$buffer" | __litemiyu_shellhook say --shell fish --shell-pid $fish_pid --terminal $__litemiyu_terminal --reports $kept $redo
        set litemiyu_status $status
        # 收尾行和下一个提示符之间空一行（同 zsh、bash；fish 的提示符不自带，SH-5）。
        printf '\n'
        # /edit 放回命令行的：旁边有一份 .redo 标记，记着「在编辑」。
        if test -n "$leftover"; and test -e "$leftover.redo"
            set -g __litemiyu_editing 1
            rm -f -- "$leftover.redo"
        end
        trap - INT TERM EXIT
        if test -s "$leftover"; and functions -q __litemiyu_original_fish_prompt
            # 有字放回命令行：光标等 fish 画提示符时一起亮（夹在提示符的输出里，和命令行一次画出来），不先亮在提示符末尾、
            # 再跳到字后面。
            printf '\e[?2026l'
            set -g __litemiyu_show_cursor 1
            commandline -r -- (string collect < $leftover)
        else
            __litemiyu_restore_cursor
            test -s "$leftover"; and commandline -r -- (string collect < $leftover)
        end
        rm -f -- $leftover
    end
    # 前台跑着命令的时候来的后台回报：回到提示符再印（提示符还没画，不用擦）。
    while set -q __litemiyu_report_pending
        __litemiyu_report
    end
    set -e __litemiyu_busy
    # 刚才那一下空当里来的。
    while set -q __litemiyu_report_pending
        __litemiyu_report
    end
    return $litemiyu_status
end

# 后台回报：一句话说完以后还有后台任务、循环的，拿着会话的进程留着；它有了新的东西（后台任务结束了、被叫醒开了一轮、
# 在等确认）就给这个 fish 发 SIGUSR1。停在提示符上的当场印；前台在跑命令的（vim、一行里的几条命令）、AI 正在答的先
# 记着，回到提示符再印。AI 答话时来的信号 fish 等答完才办，那时 current-command 已经是 fish，只看它会当成停在提示符上、
# 往上擦掉刚印的收尾行（Miyu 2026-10-20 验收）：答话期间记着 __litemiyu_busy。
function __litemiyu_report_signal --on-signal SIGUSR1
    if not set -q __litemiyu_busy; and test (status current-command) = fish
        # 提示符已经画着：有要印的，程序回到提示符的第一行、往下清掉，在那里印。fish 重画时从光标所在往上回「提示符行数 - 1」
        # 行：印完补上这么多个换行，它才画在印的下面，不盖掉（Miyu 实测）。没有要印的什么都不动。敲到一半的字照旧在。
        # 提示符在屏幕上占几行：每一行照显示的宽度算它折成几行（路径长过终端宽的会折行）。
        set -l rows -1
        for line in (fish_prompt)
            set -l width (string length --visible -- $line)
            set rows (math "$rows + 1 + floor(max($width - 1, 0) / $COLUMNS)")
        end
        test $rows -lt 0; and set rows 0
        __litemiyu_report $rows; or return
        # 印的时候又来的：接着印。
        while set -q __litemiyu_report_pending
            __litemiyu_report
        end
        test $rows -gt 0; and printf '%.0s\n' (seq $rows)
        commandline -f repaint
    else
        set -g __litemiyu_report_pending 1
    end
end

# 印留着的进程要给人看的。给了行数的是停在提示符上（提示符在光标那一行上面还有几行）：程序有要印的才擦掉提示符；没有
# 要印的交回 1。
function __litemiyu_report
    set -e __litemiyu_report_pending
    set -l above
    test (count $argv) -gt 0; and set above --above $argv[1]
    # 印的时候敲的字：接在命令行后面（原来敲到一半的 fish 自己留着）。
    set -l leftover (__litemiyu_mktemp)
    set -l kept
    test -n "$leftover"; and set kept --leftover $leftover
    set -l was_busy (set -q __litemiyu_busy; and echo 1)
    set -g __litemiyu_busy 1
    __litemiyu_shellhook report --shell fish --shell-pid $fish_pid --terminal $__litemiyu_terminal $kept $above
    set -l printed $status
    # 印了的：同答话，下面空一行再出提示符（同 zsh、bash）。
    test $printed -eq 0; and printf '\n'
    # 程序收工时不亮光标（亮早了停在最后一行末尾闪一下），这里亮。
    __litemiyu_restore_cursor
    test -n "$was_busy"; or set -e __litemiyu_busy
    if test -s "$leftover"
        commandline -i -- (string collect < $leftover)
    end
    test -n "$leftover"; and rm -f -- $leftover "$leftover.redo"
    return $printed
end

function __litemiyu_execute_or_continue
    commandline --is-valid
    if test $status -eq 2
        commandline -i \n
        commandline -f repaint
    else
        commandline -f execute
    end
end

function __litemiyu_buffer_is_multiline
    test (string split \n -- "$argv[1]" | count) -gt 1
end

function __litemiyu_first_command
    set -l tokens (commandline --input="$argv[1]" --tokens-expanded 2>/dev/null)
    while test (count $tokens) -gt 0
        set -l token $tokens[1]
        if string match -qr '^[A-Za-z_][A-Za-z0-9_]*=' -- "$token"
            set -e tokens[1]
            continue
        end
        printf '%s' "$token"
        return 0
    end
    return 1
end

# 只看首词长什么样，所以取没展开的原文：--tokens-expanded 会真的跑命令替换，放在每次回车上按不得。老版本 fish 不认
# --tokens-raw，拿不到就当判不出来。
function __litemiyu_first_token_raw
    set -l tokens (commandline --input="$argv[1]" --tokens-raw 2>/dev/null)
    while test (count $tokens) -gt 0
        set -l token $tokens[1]
        if string match -qr '^[A-Za-z_][A-Za-z0-9_]*=' -- "$token"
            set -e tokens[1]
            continue
        end
        printf '%s' "$token"
        return 0
    end
    return 1
end

# 首词是不是一个「展开后还是它自己」的普通词。$ ( ) ~ { } % 引号、反斜杠会把首词换成别的东西，判不出来就交回 fish；
# ; & | < > # ^ ! 和空白同理。通配符 * ? [ ] 故意不在名单里：命令位上出现通配符，本来就说明这不是命令名。不能用 \w
# 白名单：fish 的正则里 \w 只认 ASCII，中文会被当成元字符。
function __litemiyu_head_is_plain_word
    test -n "$argv[1]"; or return 1
    string match -qr '[\x27"$()~{}%;&|<>#^!\x5c\s]' -- "$argv[1]"; and return 1
    return 0
end

# /edit 放回命令行以后：中途执行了别的命令、Ctrl+C 清了命令行，就不算在编辑了，之后说的话照一句新的发。
function __litemiyu_edit_done --on-event fish_preexec --on-event fish_cancel
    set -e __litemiyu_editing
end

function __litemiyu_hand_to_ai
    __litemiyu_wrap_fish_prompt
    # 在编辑的这一句交出去：替换上一轮重来。
    if set -q __litemiyu_editing
        set -g __litemiyu_pending_redo 1
        set -e __litemiyu_editing
    end
    history append -- "$argv[1]"
    set -g __litemiyu_pending_buffer "$argv[1]"
    # 同步输出：fish 清空输入行会先擦掉长文，再由 __litemiyu_on_prompt 重放，中间那一下就是闪。从这里起终端先不画，重放完一起画。
    printf '\e[?2026h\e[?25l'
    commandline -b -- ""
    commandline -f execute
end

function __litemiyu_accept_line
    status is-interactive; or return
    # 程序文件不在了（卸掉了 LiteMiyu）：钩子卸下来，装回原来的几样，这一行照 fish 原样执行。
    if not test -x @PROGRAM@
        __litemiyu_unhook
        commandline -f execute
        return
    end

    commandline -f expand-abbr
    set -l buffer (commandline -b | string collect)
    set -l trimmed (string trim -- "$buffer")
    if test -z "$trimmed"
        __litemiyu_execute_or_continue
        return
    end

    # `/edit` 放回命令行的那一行（在编辑）：不管改成了什么，回车都交给 AI、替换上一轮重来，不再判是不是命令（放回来的话首词
    # 常常是命令名）。想跑命令的先 Ctrl+C 清掉这一行。
    if set -q __litemiyu_editing
        __litemiyu_hand_to_ai "$buffer"
        return
    end

    if not __litemiyu_buffer_is_multiline "$buffer"
        # 单行本来靠 fish_command_not_found 兜底，但 fish 是先展开再找命令：话里带个没匹配上的通配符，fish 在展开时就报错，
        # 兜底永远不触发。首词是普通词又不是任何命令时提前接管。
        set -l head (__litemiyu_first_token_raw "$buffer")
        if not __litemiyu_head_is_plain_word "$head"; or type -q -- "$head"
            __litemiyu_execute_or_continue
            return
        end
        __litemiyu_hand_to_ai "$buffer"
        return
    end

    set -l first_command (__litemiyu_first_command "$buffer")
    if test -n "$first_command"; and not contains -- "$first_command" time test date which type command history; and type -q -- "$first_command"
        __litemiyu_execute_or_continue
        return
    end

    # 多行：交给程序判是命令还是一句话。0 是命令，1 是话，别的（出错）照命令交回 fish。
    printf '%s' "$buffer" | __litemiyu_shellhook classify --shell fish 2>/dev/null
    if test $status -eq 1
        __litemiyu_hand_to_ai "$buffer"
        return
    end
    __litemiyu_execute_or_continue
end

bind enter __litemiyu_accept_line
bind \r __litemiyu_accept_line
bind -M insert enter __litemiyu_accept_line
bind -M insert \r __litemiyu_accept_line

# 找不到命令那条路交给 AI：提前敲的字（答话时敲的、没配供应商时问以前敲的）记着，下一个提示符放回命令行（__litemiyu_typed_back）。
function __litemiyu_say_not_found
    set -l leftover (__litemiyu_mktemp)
    set -l kept
    test -n "$leftover"; and set kept --leftover $leftover
    printf '%s' "$argv[1]" | __litemiyu_shellhook say --shell fish --shell-pid $fish_pid --terminal $__litemiyu_terminal --reports $kept
    printf '\n'
    if test -s "$leftover"
        set -g __litemiyu_typed (string collect < $leftover)
    end
    test -n "$leftover"; and rm -f -- $leftover "$leftover.redo"
end

function __litemiyu_typed_back --on-event fish_prompt
    set -q __litemiyu_typed; or return
    commandline -r -- $__litemiyu_typed
    set -e __litemiyu_typed
end

function fish_command_not_found
    # 只有人在命令行上交出去的那一行里、直接写着的这个命令找不到才是一句话：提示符（fish_prompt 跑在命令替换里）、命令替换、
    # 启动文件、事件里的（这时没有正在跑的命令行）、函数、source、eval 里的（正在跑的是那个函数、source、eval）交给原来的处理。
    set -l current_line (status current-commandline 2>/dev/null | string collect)
    set -l running (status current-command)
    if not status is-interactive; or status is-command-substitution; or test -z "$current_line"; or test "$running" != "$argv[1]"
        __litemiyu_not_ours $argv
        return 127
    end

    if not string match -qr '[\n\r]' -- "$current_line"
        set -l top_command (__litemiyu_first_command "$current_line")
        if test -z "$top_command"; or not type -q -- "$top_command"
            __litemiyu_say_not_found "$current_line"
            return 127
        end
    end

    set -l command $argv
    test (count $command) -eq 0; and return 127
    set -l text (string join ' ' -- $command)
    if string match -qr '[\n\r]' -- $text
        __litemiyu_not_ours $argv
        return 127
    end
    __litemiyu_say_not_found "$text"
    return 127
end

# 卸下钩子：回车、Ctrl+J 换回 fish 自己的，「找不到命令」的处理装回装以前的那一份，几个事件上挂的函数拿掉。
function __litemiyu_unhook
    for key in enter \r ctrl-j \cj ctrl-v \cv
        bind --erase $key 2>/dev/null
        bind --erase -M insert $key 2>/dev/null
    end
    for key in '"*p' '"+p' '"*P' '"+P'
        bind --erase -M default $key 2>/dev/null
    end
    functions --erase fish_command_not_found __litemiyu_on_prompt __litemiyu_report_signal __litemiyu_edit_done __litemiyu_typed_back
    # 删掉接着 SIGUSR1 的记号（同上，没有的系统上是空的）。
    @UNLISTENS@
    if functions -q __litemiyu_original_command_not_found
        functions -c __litemiyu_original_command_not_found fish_command_not_found
    end
    if functions -q __litemiyu_original_fish_prompt
        functions --erase fish_prompt
        functions -c __litemiyu_original_fish_prompt fish_prompt
    end
end
# 接着 SIGUSR1 的记号（`ps` 问不出接着哪些信号的系统上才有，macOS；印脚本时换成写记号的一行，别的系统上换成空的）：程序照它认
# 这个 shell 在听回报的信号（`lm2-ui/src/shellhook/listens.rs`）。
@LISTENS@
