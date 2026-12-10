# litemiyu shellhook 的 bash 脚本：每次 bash 起来时由 `litemiyu shellhook script --shell bash` 现印，启动文件里只有调它的那一行，
# 所以升级以后新开的 bash 自动用新的。底子是 Miyu 终端的 bash 脚本。@PROGRAM@ 在印的时候换成装的时候记下的程序，
# @HOOK@ 换成这一版脚本的记号（开着的 bash 升级以后还是旧脚本：程序看记号对不上的说一声重开）。

__litemiyu_shellhook() {
    @PROGRAM@ shellhook --hook @HOOK@ "$@"
}

# 这个终端的记号：进程号加一个随机数，程序照它认「这个终端的会话」（一个终端一个会话）。只有进程号的话，进程号被以后的
# shell 重用时会接上别人的会话。
__litemiyu_terminal=$$-$RANDOM$RANDOM

# 装以前人原来的几样（Ubuntu 的 command-not-found、Arch 的 pkgfile 装的「找不到命令」的处理，`trap … USR1`）：各存一份，不是说给
# LiteMiyu 的交回原来的那一份，卸掉集成时（程序文件不在了，`__litemiyu_unhook`）装回去。同一个 bash 里再读一遍这份脚本的，
# 已经存过的不再存（不然存下的是自己）。
__litemiyu_save() {
    local def
    if def=$(declare -f command_not_found_handle) && [[ $def != *__litemiyu_shellhook* ]]; then
        eval "__litemiyu_original_cnf${def#command_not_found_handle}"
    fi
    local -a trapped
    eval "trapped=($(trap -p USR1))"
    if [[ ${trapped[2]-} != __litemiyu_report ]]; then
        __litemiyu_original_usr1=${trapped[2]-}
    fi
}
__litemiyu_save
unset -f __litemiyu_save

# 找不到的命令不是说给 LiteMiyu 的：交给原来的处理（装以前有的），没有的照 bash 自己的说法。
__litemiyu_not_ours() {
    if declare -F __litemiyu_original_cnf >/dev/null; then
        __litemiyu_original_cnf "$@"
        return
    fi
    printf 'bash: %s: command not found\n' "$1" >&2
    return 127
}

# 放提前敲的字的临时文件（下面几处 `mktemp` 建的）：名字里是建它的 bash 的进程号（`$$`，处理函数跑在子 shell 里也不变），写成整个
# 模板（`-t` 在 macOS 上只当前缀，名字里留着 `XXXXXX`）。AI 答话的时候关了终端（bash 收到 `SIGHUP` 当场退出）、被信号打断的，
# 答完以后删它的那几行跑不到：这里起来时照进程号认，建它的 shell 已经不在了的、属主是自己的删掉（2026-11-30 帮手九十七）。
__litemiyu_sweep() {
    local file pid failglob=
    # 一个都没有时：开着 `failglob` 的 bash 会报错、不跑这一段。
    shopt -q failglob && failglob=1 && shopt -u failglob
    for file in "${TMPDIR:-/tmp}"/litemiyu-shellhook.*.*; do
        [[ -f $file && -O $file && ! -L $file ]] || continue
        pid=${file##*/litemiyu-shellhook.}
        pid=${pid%%.*}
        [[ $pid =~ ^[0-9]+$ ]] || continue
        kill -0 "$pid" 2>/dev/null || rm -f -- "$file"
    done
    # 升级以前的写法（`mktemp -t litemiyu-shellhook.XXXXXX`，名字里没有进程号）：Linux 上是 `.` 加六个字母数字，macOS 上是
    # `.XXXXXX.` 加八个，答话时另有一份 `.redo`。认不出是哪个 shell 建的：属主是自己、超过一天没动过的才删（还开着的旧 shell
    # 答话时正用着的不会一天不动；2026-11-30 帮手一百零四）。
    local old='^litemiyu-shellhook\.([A-Za-z0-9]{6}|XXXXXX\.[A-Za-z0-9]{8})(\.redo)?$'
    for file in "${TMPDIR:-/tmp}"/litemiyu-shellhook.*; do
        [[ ${file##*/} =~ $old && -f $file && -O $file && ! -L $file ]] || continue
        [[ -n $(find "$file" -prune -mtime +0 2>/dev/null) ]] && rm -f -- "$file"
    done
    [[ -n $failglob ]] && shopt -s failglob
    return 0
}
__litemiyu_sweep
unset -f __litemiyu_sweep

# 人在命令行上敲回车交出去的那一行（回车时记下，下一个提示符以前清掉）：找不到命令时只有出自这一行的才交给 AI。
__litemiyu_line=
# 找不到命令那条路上 AI 答话时提前敲的字：处理函数跑在子 shell 里，放不进命令行，挪到这个名字上；下一个提示符时放回。
__litemiyu_typed=${TMPDIR:-/tmp}/litemiyu-shellhook-typed.$__litemiyu_terminal

command_not_found_handle() {
    # 只有人敲回车交出去的那一行里直接写着的命令找不到，才是一句话：PS1 和命令替换里的（`$BASH_SUBSHELL` 不是 0）、函数和
    # source 的文件里的（`FUNCNAME` 不止这一层，启动文件也是 source 的）、PROMPT_COMMAND 里的（那一行已经清掉了、或者那一行里
    # 没有这个命令）交给原来的处理。
    if [[ $- != *i* || $BASH_SUBSHELL != 0 || ${#FUNCNAME[@]} != 1 || -z $__litemiyu_line || $__litemiyu_line != *"$1"* ]]; then
        __litemiyu_not_ours "$@"
        return
    fi
    # $$ 是这个 bash（这里在子 shell 里也不变）：一个终端一个会话。
    local leftover
    leftover=$(mktemp "${TMPDIR:-/tmp}/litemiyu-shellhook.$$.XXXXXX" 2>/dev/null)
    printf '%s' "$*" | __litemiyu_shellhook say --shell bash --shell-pid $$ --terminal $__litemiyu_terminal --reports --leftover "$leftover"
    # 程序收工时不亮光标（亮早了停在最后一行末尾闪一下），这里亮。
    printf '\e[?25h'
    # 收尾行和下一个提示符之间空一行（三种 shell 的脚本都这样）。
    printf '\n'
    # 提前敲的字（答话时敲的、没配供应商时问以前敲的）：挪给父 shell，下一个提示符放回命令行（__litemiyu_typed_back）。
    if [[ -n $leftover ]]; then
        [[ -s $leftover ]] && mv -f -- "$leftover" "$__litemiyu_typed" 2>/dev/null
        rm -f -- "$leftover" "$leftover.redo"
    fi
    return 127
}

# 回车：readline 一个键里没法先判再决定执不执行，所以回车绑成「先跑 __litemiyu_accept_line，再执行这一行」两个键。首词是
# 普通词、又不是任何命令（`type` 认不出）的是一句话，当场在这里交给 AI，把第二个键换成什么都不做（这一下不执行）；多行的
# 交给程序判。别的照 bash 原样执行。bash 跑之前擦掉了输入的那一行（只擦提示符最后一行）：照普通的字色重画，答完把提示符
# 前面几行补上（bash 只重画最后一行），提前敲的字放回命令行。
__litemiyu_editing=
__litemiyu_busy=
__litemiyu_report_pending=

# 首词：跳过前面的 `变量=值`。
__litemiyu_head() {
    local -a words
    read -r -a words <<<"$1"
    local word
    for word in "${words[@]}"; do
        [[ $word =~ ^[A-Za-z_][A-Za-z0-9_]*= ]] && continue
        printf '%s' "$word"
        return 0
    done
    return 1
}

# 首词是不是「展开后还是它自己」的普通词：引号、`$`、括号这些会把它换成别的，判不出来，照 bash 原样执行。
__litemiyu_plain() {
    [[ -n $1 && $1 != *[\'\"\$\(\)~\{\}%\;\&\|\<\>\#^\!\\[:space:]]* ]]
}

# 首词是不是命令：`type` 认得出。单独一个 `-` 不算。多行的，`time`、`test` 这几个常出现在话里的也不算，交给程序判。
__litemiyu_is_command() {
    [[ $1 == - ]] && return 1
    [[ -n ${2-} && " time test date which type command history " == *" $1 "* ]] && return 1
    type -t -- "$1" >/dev/null 2>&1
}

__litemiyu_is_talk() {
    local buffer=$1 head
    # 全是空白（空的、只有空格、制表、换行）的不是话：只看有没有一个不是空白的字，对长度是线性的。原来先删掉所有空白再看剩下的
    # 空不空，bash、zsh 的这种替换对命令行的长度是平方的，贴了几千行日志时每按一次回车先卡几秒（2026-11-28 审计第 9 条）。
    [[ $buffer == *[![:space:]]* ]] || return 1
    head=$(__litemiyu_head "$buffer")
    if [[ $buffer != *$'\n'* ]]; then
        __litemiyu_plain "$head" && ! __litemiyu_is_command "$head"
        return
    fi
    [[ -n $head ]] && __litemiyu_plain "$head" && __litemiyu_is_command "$head" multi && return 1
    # 多行：交给程序判是命令还是一句话。0 是命令，1 是话，别的（出错）照命令。
    printf '%s' "$buffer" | __litemiyu_shellhook classify --shell bash 2>/dev/null
    (( $? == 1 ))
}

# `/edit` 放回命令行的那一行（在编辑）：不管改成了什么，回车都交给 AI、替换上一轮重来，不再判是不是命令。放回来的话常常是
# 在全屏里说的、首词是命令名（「rm -rf node_modules 之后报错了」），照命令判会被 shell 执行。想跑命令的先 Ctrl+C 清掉这一行。
__litemiyu_accept_line() {
    __litemiyu_line=$READLINE_LINE
    # 程序文件不在了（卸掉了 LiteMiyu）：钩子卸下来，装回原来的几样，这一行照 bash 原样执行。
    if [[ ! -x @PROGRAM@ ]]; then
        __litemiyu_unhook
        bind '"\C-x\C-b": accept-line'
        return
    fi
    if [[ -n $__litemiyu_editing && -n ${READLINE_LINE//[[:space:]]/} ]]; then
        :
    elif ! __litemiyu_is_talk "$READLINE_LINE"; then
        __litemiyu_editing=
        bind '"\C-x\C-b": accept-line'
        return
    fi
    bind '"\C-x\C-b": ""'
    local buffer=$READLINE_LINE redo=
    [[ -n $__litemiyu_editing ]] && redo=--redo
    __litemiyu_editing=
    history -s -- "$buffer"
    local prompt=${PS1@P}
    prompt=${prompt//$'\001'/}
    prompt=${prompt//$'\002'/}
    # 交出去的那句话照普通的字色重画在提示符最后一行后面（不照报错色），折下来的几行缩两格。
    local first=${buffer%%$'\n'*} line
    printf '%s\e[0m%s' "${prompt##*$'\n'}" "$first"
    if [[ $buffer == *$'\n'* ]]; then
        while IFS= read -r line; do
            printf '\n  %s' "$line"
        done <<<"${buffer#*$'\n'}"
    fi
    printf '\e[0m\n'
    local leftover
    # 临时文件建不出来的（/tmp 只读、满了）：照样说话，只是提前敲的字留不下；不把 mktemp 的报错印在回答前面，
    # 后面也不拿空的名字去删文件。
    leftover=$(mktemp "${TMPDIR:-/tmp}/litemiyu-shellhook.$$.XXXXXX" 2>/dev/null)
    __litemiyu_busy=1
    printf '%s' "$buffer" | __litemiyu_shellhook say --shell bash --shell-pid $$ --terminal $__litemiyu_terminal --reports --leftover "$leftover" $redo
    printf '\e[?25h\n'
    # AI 答话的时候来的后台回报：答完印。
    if [[ -n $__litemiyu_report_pending ]]; then
        __litemiyu_report_pending=
        __litemiyu_shellhook report --shell bash --shell-pid $$ --terminal $__litemiyu_terminal && printf '\n'
        printf '\e[?25h'
    fi
    __litemiyu_busy=
    # bash 只重画提示符最后一行：前面几行补上。
    [[ $prompt == *$'\n'* ]] && printf '%s\n' "${prompt%$'\n'*}"
    READLINE_LINE=
    [[ -n $leftover && -s $leftover ]] && READLINE_LINE=$(<"$leftover")
    READLINE_POINT=${#READLINE_LINE}
    # /edit 放回来的：旁边有一份 .redo 标记，记着「在编辑」，下一次回车替换上一轮重来。
    if [[ -n $leftover && -e $leftover.redo ]]; then
        __litemiyu_editing=1
        rm -f -- "$leftover.redo"
    fi
    if [[ -n $leftover ]]; then
        rm -f -- "$leftover"
    fi
}

# `/tui`、`/config` 进全屏界面：是两个函数，回车钩子认得它们是命令，照普通命令执行（不在回车钩子的 `bind -x` 里起全屏）。在
# `bind -x` 里起的全屏按 `Ctrl+Z` 停下以后，bash 再也不执行敲的命令（2026-11-28 实测 bash 5.3）；照普通命令执行的是一个正常的
# 作业：`Ctrl+Z` 一下回提示符，`jobs` 看得到，`fg` 回到全屏。屏幕上、历史里都是人敲的那一行。
/tui() {
    printf '%s' "/tui${1:+ $*}" | __litemiyu_shellhook say --shell bash --shell-pid $$ --terminal $__litemiyu_terminal --reports
}
/config() {
    printf '%s' "/config${1:+ $*}" | __litemiyu_shellhook say --shell bash --shell-pid $$ --terminal $__litemiyu_terminal --reports
}

# 在编辑的那一句：Ctrl+C 清了命令行、执行了别的命令（都会画新的提示符），就不算在编辑了。
__litemiyu_prompt() {
    __litemiyu_editing=
    __litemiyu_line=
    # 找不到命令那条路上提前敲的字：回车那一串键的最后一个（\C-x\C-c）这时还没读，在新的命令行上才读到，改绑成放回来的那一个。
    if [[ -O $__litemiyu_typed && ! -L $__litemiyu_typed ]]; then
        local map
        for map in emacs vi-insert vi-command; do
            bind -m "$map" -x '"\C-x\C-c": __litemiyu_typed_back'
        done
    fi
}

# 放回找不到命令那条路上提前敲的字（放在这一行已经敲进来的前面：那些是答完以后敲的），再把那个键绑回什么都不做。
__litemiyu_typed_back() {
    if [[ -O $__litemiyu_typed && ! -L $__litemiyu_typed ]]; then
        local typed
        typed=$(<"$__litemiyu_typed")
        READLINE_LINE=$typed$READLINE_LINE
        READLINE_POINT=${#READLINE_LINE}
        rm -f -- "$__litemiyu_typed"
    fi
    local map
    for map in emacs vi-insert vi-command; do
        bind -m "$map" '"\C-x\C-c": ""'
    done
}
PROMPT_COMMAND="__litemiyu_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"

# Ctrl+J 在命令行里换行，敲多行的话。
__litemiyu_newline() {
    READLINE_LINE=${READLINE_LINE:0:READLINE_POINT}$'\n'${READLINE_LINE:READLINE_POINT}
    READLINE_POINT=$((READLINE_POINT + 1))
}

# Ctrl+V（SP-1，同 fish）：程序自己读剪贴板，复制的文件、图收成块（`[图片 1]`），大段的字收成「已粘贴 N 行」，插进命令行；
# 说这句话时换回原文、带上附件。读不到剪贴板的（退出码 1）什么都不做（同 Miyu）；剪贴板里有东西、收不成的（退出码 2）把原因
# 印在提示符上面，什么都不插。
__litemiyu_paste() {
    local got code
    got=$(__litemiyu_shellhook paste --shell bash --shell-pid $$ --terminal $__litemiyu_terminal 2>/dev/null)
    code=$?
    if (( code == 0 )); then
        READLINE_LINE=${READLINE_LINE:0:READLINE_POINT}$got${READLINE_LINE:READLINE_POINT}
        READLINE_POINT=$((READLINE_POINT + ${#got}))
    elif (( code == 2 )); then
        # readline 印完以后只重画提示符的最后一行：多行的提示符把上面那几行也印一遍，提示夹在上一个提示符和这一个中间。
        local prompt=${PS1@P}
        printf '%s\n' "$got" >&2
        [[ $prompt == *$'\n'* ]] && printf '%s\n' "${prompt%$'\n'*}" >&2
    fi
}

# readline 每读一行都把终端的特殊键（stty 的 lnext 是 ^V）重新绑回它自己的（quoted-insert），盖掉下面的 Ctrl+V（Miyu 2026-10-22
# 验收：bash 里 Ctrl+V 没反应）。关掉：退格、Ctrl+U、Ctrl+W 这些默认键表里本来就绑着。卸下钩子时照装以前的还原。
__litemiyu_tty_special=$(bind -v 2>/dev/null | awk '$2 == "bind-tty-special-chars" { print $3 }')
bind 'set bind-tty-special-chars off'

# 三套键表都绑：vi 的命令模式按回车也走判断（Esc 以后回车）。
for __litemiyu_map in emacs vi-insert vi-command; do
    bind -m "$__litemiyu_map" -x '"\C-x\C-a": __litemiyu_accept_line'
    bind -m "$__litemiyu_map" '"\C-x\C-b": accept-line'
    # 第三个键平常什么都不做；它在 accept-line 以后、下一个命令行上才读到（__litemiyu_prompt 要放回字时改绑它）。
    bind -m "$__litemiyu_map" '"\C-x\C-c": ""'
    bind -m "$__litemiyu_map" '"\C-m": "\C-x\C-a\C-x\C-b\C-x\C-c"'
done
for __litemiyu_map in emacs vi-insert; do
    bind -m "$__litemiyu_map" -x '"\C-j": __litemiyu_newline'
    bind -m "$__litemiyu_map" -x '"\C-v": __litemiyu_paste'
done
unset __litemiyu_map

# 卸下钩子：回车、Ctrl+J 绑回 bash 自己的，「找不到命令」的处理、`trap … USR1` 装回装以前的那一份（没有的去掉）。
__litemiyu_unhook() {
    local map def
    unset -f /tui /config
    for map in emacs vi-insert vi-command; do
        bind -m "$map" '"\C-m": accept-line'
    done
    for map in emacs vi-insert; do
        bind -m "$map" '"\C-j": accept-line'
        bind -m "$map" '"\C-v": quoted-insert'
    done
    [[ -n ${__litemiyu_tty_special-} ]] && bind "set bind-tty-special-chars $__litemiyu_tty_special"
    unset -f command_not_found_handle
    if def=$(declare -f __litemiyu_original_cnf); then
        eval "command_not_found_handle${def#__litemiyu_original_cnf}"
    fi
    if [[ -n ${__litemiyu_original_usr1-} ]]; then
        trap -- "$__litemiyu_original_usr1" USR1
    else
        trap - USR1
    fi
    # 删掉接着 SIGUSR1 的记号（同上，没有的系统上是空的）。
    @UNLISTENS@
    PROMPT_COMMAND=${PROMPT_COMMAND#__litemiyu_prompt}
    PROMPT_COMMAND=${PROMPT_COMMAND#;}
}

# 后台回报：一句话说完以后还有后台任务、循环的，拿着会话的进程留着；它有了新的东西（后台任务结束了、被叫醒开了一轮、
# 在等确认）就给这个 bash 发 SIGUSR1。bash 停在提示符上等你敲的时候不办信号，等你回车、这一行读完、命令还没跑的时候
# 才办；前台在跑命令（vim、AI 正在答）的，等它结束才办（Miyu 实测 bash 5.3）。那时都不在画提示符：直接印。所以停在
# 提示符上来的回报，要等你下一次回车，印在那条命令前面。
__litemiyu_report() {
    # 不是 LiteMiyu 发的（这个终端没有要印的）：交给装以前的 `trap … USR1`。
    if ! __litemiyu_shellhook report --shell bash --shell-pid $$ --terminal $__litemiyu_terminal --pending; then
        [[ -n ${__litemiyu_original_usr1-} ]] && eval "$__litemiyu_original_usr1"
        return 0
    fi
    # AI 正在答（回车那一下里）：答完再印。
    if [[ -n $__litemiyu_busy ]]; then
        __litemiyu_report_pending=1
        return
    fi
    __litemiyu_shellhook report --shell bash --shell-pid $$ --terminal $__litemiyu_terminal && printf '\n'
    printf '\e[?25h'
}
trap '__litemiyu_report' USR1
# 接着 SIGUSR1 的记号（`ps` 问不出接着哪些信号的系统上才有，macOS；印脚本时换成写记号的一行，别的系统上换成空的）：程序照它认
# 这个 shell 在听回报的信号（`lm2-ui/src/shellhook/listens.rs`）。
@LISTENS@
