# litemiyu shellhook 的 zsh 脚本：每次 zsh 起来时由 `litemiyu shellhook script --shell zsh` 现印，启动文件里只有调它的那一行，
# 所以升级以后新开的 zsh 自动用新的。底子是 Miyu 终端的 zsh 脚本。@PROGRAM@ 在印的时候换成装的时候记下的程序，
# @HOOK@ 换成这一版脚本的记号（开着的 zsh 升级以后还是旧脚本：程序看记号对不上的说一声重开）。

__litemiyu_shellhook() {
    @PROGRAM@ shellhook --hook @HOOK@ "$@"
}

# 这个终端的记号：进程号加一个随机数，程序照它认「这个终端的会话」（一个终端一个会话）。只有进程号的话，进程号被以后的
# shell 重用时会接上别人的会话。
__litemiyu_terminal=$$-$RANDOM$RANDOM

# 把函数 `$1` 照原样复制成 `$2`（`functions -c` 要 zsh 5.8；直接给 `$functions` 赋值会把多字节的字弄坏，实测 zsh 5.9）。
__litemiyu_copy() {
    eval "$2() {
${functions[$1]}
}"
}

# 装以前人原来的几样（「找不到命令」的处理、`TRAPUSR1` 或者 `trap … USR1`、自己的 `accept-line` 小部件）：各存一份，不是说给
# LiteMiyu 的交回原来的那一份，卸掉集成时（程序文件不在了，`__litemiyu_unhook`）装回去。同一个 zsh 里再读一遍这份脚本的，
# 已经存过的不再存（不然存下的是自己）。
() {
    zmodload -i zsh/zleparameter 2>/dev/null
    if (( $+functions[command_not_found_handler] )) \
        && [[ $functions[command_not_found_handler] != *__litemiyu_shellhook* ]]; then
        __litemiyu_copy command_not_found_handler __litemiyu_original_cnf
    fi
    if (( $+functions[TRAPUSR1] )); then
        [[ $functions[TRAPUSR1] != *__litemiyu_shellhook* ]] \
            && __litemiyu_copy TRAPUSR1 __litemiyu_original_trapusr1
    else
        local line
        for line in ${(f)"$(trap)"}; do
            [[ $line == *' USR1' ]] || continue
            local -a words=(${(z)line})
            typeset -g __litemiyu_original_usr1=${(Q)words[3]}
        done
    fi
    if [[ ${widgets[accept-line]-} == user:* && ${widgets[accept-line]} != user:__litemiyu_accept_line ]]; then
        zle -A accept-line __litemiyu_original_accept_line
    fi
}

# 找不到的命令不是说给 LiteMiyu 的：交给原来的处理（装以前有的），没有的照 zsh 自己的说法。
__litemiyu_not_ours() {
    if (( $+functions[__litemiyu_original_cnf] )); then
        __litemiyu_original_cnf "$@"
        return
    fi
    print -u2 "zsh: command not found: $1"
    return 127
}

# 这一行照 zsh 原样执行：交给装以前人自己的 `accept-line` 小部件，没有的交给 zsh 自己的。
__litemiyu_pass() {
    if (( $+widgets[__litemiyu_original_accept_line] )); then
        zle __litemiyu_original_accept_line
    else
        zle .accept-line
    fi
}

# 放提前敲的字的临时文件（下面几处 `mktemp` 建的）：名字里是建它的 zsh 的进程号（`$$`，fork 出来的子进程里也不变），写成整个
# 模板（`-t` 在 macOS 上只当前缀，名字里留着 `XXXXXX`）。AI 答话的时候关了终端（zsh 收到 `SIGHUP` 当场退出）、被信号打断的，
# 答完以后删它的那几行跑不到：这里起来时照进程号认，建它的 shell 已经不在了的、属主是自己的删掉（2026-11-30 帮手九十七）。
() {
    emulate -L zsh
    setopt nullglob
    local file pid
    for file in ${TMPDIR:-/tmp}/litemiyu-shellhook.*.*; do
        [[ -f $file && -O $file && ! -L $file ]] || continue
        pid=${file##*/litemiyu-shellhook.}
        pid=${pid%%.*}
        [[ $pid == <-> ]] || continue
        kill -0 $pid 2>/dev/null || rm -f -- $file
    done
    # 升级以前的写法（`mktemp -t litemiyu-shellhook.XXXXXX`，名字里没有进程号）：Linux 上是 `.` 加六个字母数字，macOS 上是
    # `.XXXXXX.` 加八个，答话时另有一份 `.redo`。认不出是哪个 shell 建的：属主是自己、超过一天（24 小时）没动过的才删（还开着
    # 的旧 shell 答话时正用着的不会一天不动；2026-11-30 帮手一百零四）。
    setopt extendedglob
    for file in ${TMPDIR:-/tmp}/litemiyu-shellhook.([A-Za-z0-9](#c6)|XXXXXX.[A-Za-z0-9](#c8))(|.redo)(N.Umh+24); do
        [[ -f $file && -O $file && ! -L $file ]] && rm -f -- $file
    done
    return 0
}

# 找不到命令那条路上 AI 答话时提前敲的字：处理函数跑在为这条命令 fork 出来的子进程里，`print -z` 推不回这个 zsh，挪到这个
# 名字上；下一个提示符以前（precmd）放回命令行。
typeset -g __litemiyu_typed=${TMPDIR:-/tmp}/litemiyu-shellhook-typed.$__litemiyu_terminal

command_not_found_handler() {
    # 只有人在命令行上交出去的那一行里直接写着的命令找不到，才是一句话（这时 zsh_eval_context 只有 toplevel 和这个函数）：
    # 提示符（prompt_subst）和命令替换里的（cmdsubst）、precmd 这类钩子和函数里的（shfunc）、启动文件和 source 的文件里的
    # （file）、eval 里的交给原来的处理。
    if [[ ! -o interactive || ${(j: :)zsh_eval_context} != 'toplevel shfunc' ]]; then
        __litemiyu_not_ours "$@"
        return
    fi
    # AI 答话的时候提前敲的字：程序写进这个文件，答完放到下一个提示符的命令行上。$$ 告诉它是哪个 shell：一个终端一个会话。
    local leftover
    # 临时文件建不出来的（/tmp 只读、满了）：照样说话，只是提前敲的字留不下；不把 mktemp 的报错印在回答前面，
    # 后面也不拿空的名字去删文件。
    leftover=$(mktemp "${TMPDIR:-/tmp}/litemiyu-shellhook.$$.XXXXXX" 2>/dev/null)
    printf '%s' "$*" | __litemiyu_shellhook say --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --reports --leftover "$leftover"
    # 程序收工时不亮光标（亮早了停在最后一行末尾闪一下），这里亮。
    printf '\e[?25h'
    # 收尾行和下一个提示符之间空一行（三种 shell 的脚本都这样）。
    print
    if [[ -n $leftover ]]; then
        [[ -s $leftover ]] && mv -f -- "$leftover" "$__litemiyu_typed" 2>/dev/null
        rm -f -- "$leftover" "$leftover.redo"
    fi
    return 127
}

# 回车：首词是普通词、又不是任何命令（外部命令、函数、别名、内建、保留字）的是一句话，当场在这个小部件里交给 AI（同 fzf
# 的小部件：先 `zle -I`，程序自己用终端）；多行的交给程序判。别的照 zsh 原样执行。交出去的那一行留在屏幕上、照普通的字色，
# 进历史；答完，提前敲的字放回命令行。
typeset -g __litemiyu_editing= __litemiyu_busy= __litemiyu_report_pending=

# 首词：跳过前面的 `变量=值`。
__litemiyu_head() {
    local -a words=(${(z)1})
    local word
    for word in $words; do
        [[ $word == [A-Za-z_]*=* ]] && continue
        print -r -- $word
        return 0
    done
    return 1
}

# 首词是不是「展开后还是它自己」的普通词：引号、`$`、括号这些会把它换成别的，判不出来，照 zsh 原样执行。通配符故意不在
# 名单里：命令位上出现通配符本来就说明这不是命令名。
__litemiyu_plain() {
    [[ -n $1 && $1 != *[\'\"\$\(\)~\{\}%\;\&\|\<\>\#^\!\\[:space:]]* ]]
}

# 首词是不是命令：`whence` 认得出。单独一个 `-` 不算（zsh 当它是前缀修饰：「- 说的……」这种多行话会被当成脚本一行行跑）。
# 多行的，`time`、`test` 这几个常出现在话里的也不算，交给程序判。
__litemiyu_is_command() {
    [[ $1 == - ]] && return 1
    [[ -n ${2-} && " time test date which type command history " == *" $1 "* ]] && return 1
    whence -- "$1" >/dev/null 2>&1
}

__litemiyu_accept_line() {
    # 程序文件不在了（卸掉了 LiteMiyu）：钩子卸下来，装回原来的几样，这一行照 zsh 原样执行。
    if [[ ! -x @PROGRAM@ ]]; then
        __litemiyu_unhook
        __litemiyu_pass
        return
    fi
    local buffer=$BUFFER
    # 全是空白（空的、只有空格、制表、换行）的不是话：只看有没有一个不是空白的字，对长度是线性的。原来先删掉所有空白再看剩下的
    # 空不空，bash、zsh 的这种替换对命令行的长度是平方的，贴了几千行日志时每按一次回车先卡几秒（2026-11-28 审计第 9 条）。
    if [[ $buffer != *[![:space:]]* ]]; then
        __litemiyu_pass
        return
    fi
    # `/edit` 放回命令行的那一行（在编辑）：不管改成了什么，回车都交给 AI、替换上一轮重来，不再判是不是命令（放回来的话首词
    # 常常是命令名）。想跑命令的先 Ctrl+C 清掉这一行。
    if [[ -n $__litemiyu_editing ]]; then
        __litemiyu_hand_to_ai "$buffer"
        return
    fi
    local head
    head=$(__litemiyu_head "$buffer")
    if [[ $buffer != *$'\n'* ]]; then
        if ! __litemiyu_plain "$head" || __litemiyu_is_command "$head"; then
            __litemiyu_pass
            return
        fi
    else
        if [[ -n $head ]] && __litemiyu_plain "$head" && __litemiyu_is_command "$head" multi; then
            __litemiyu_pass
            return
        fi
        # 多行：交给程序判是命令还是一句话。0 是命令，1 是话，别的（出错）照命令。
        printf '%s' "$buffer" | __litemiyu_shellhook classify --shell zsh 2>/dev/null
        if (( $? != 1 )); then
            __litemiyu_pass
            return
        fi
    fi
    __litemiyu_hand_to_ai "$buffer"
}

__litemiyu_hand_to_ai() {
    local buffer=$1 redo=
    [[ -n $__litemiyu_editing ]] && redo=--redo
    __litemiyu_editing=
    print -rs -- "$buffer"
    # 留在屏幕上的那一行照普通的字色，不照报错色：语法高亮插件标的颜色也盖掉。
    region_highlight=("0 ${#BUFFER} fg=default")
    zle -R
    # `zle -I` 以后光标已经在命令行下面新的一行上了，这里不再换行：程序自己在最前面空一行，再换一行就空了两行
    # （2026-11-23 在真终端里看到，bash、fish 是一行）。
    zle -I
    local leftover
    leftover=$(mktemp "${TMPDIR:-/tmp}/litemiyu-shellhook.$$.XXXXXX" 2>/dev/null)
    __litemiyu_busy=1
    printf '%s' "$buffer" | __litemiyu_shellhook say --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --reports --leftover "$leftover" $redo
    printf '\e[?25h'
    print
    # AI 答话的时候来的后台回报：答完印。
    if [[ -n $__litemiyu_report_pending ]]; then
        __litemiyu_report_pending=
        __litemiyu_shellhook report --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal && print
        printf '\e[?25h'
    fi
    __litemiyu_busy=
    region_highlight=()
    BUFFER=
    [[ -n $leftover && -s $leftover ]] && BUFFER=$(<"$leftover")
    CURSOR=${#BUFFER}
    # /edit 放回来的：旁边有一份 .redo 标记，记着「在编辑」，下一次回车替换上一轮重来。
    if [[ -n $leftover && -e $leftover.redo ]]; then
        __litemiyu_editing=1
        rm -f -- "$leftover.redo"
    fi
    if [[ -n $leftover ]]; then
        rm -f -- "$leftover"
    fi
}
zle -N accept-line __litemiyu_accept_line

# `/tui`、`/config` 进全屏界面：是两个函数，回车钩子认得它们是命令，照普通命令执行（不在回车钩子的小部件里起全屏）。在小部件
# 里起的全屏按 `Ctrl+Z` 停下以后，zsh 把命令行上的 `/tui` 又执行了一遍（报「没有那个文件或目录」，2026-11-28 实测 zsh 5.9）；照
# 普通命令执行的是一个正常的作业：`Ctrl+Z` 一下回提示符，`jobs` 看得到，`fg` 回到全屏。
# 那一句用 `<<<` 交（程序去掉结尾的换行），不用 `printf … |`：macOS 上的 zsh（5.9）里，函数里的管道停下以后，打头的 `printf`
# 已经退了，`fg` 不把终端交还给这一组，全屏界面一改终端模式就被 `SIGTTOU` 停住，回不了全屏（CI-1，2026-12-10；Linux 上没事）。
/tui() {
    __litemiyu_shellhook say --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --reports <<<"/tui${1:+ $*}"
}
/config() {
    __litemiyu_shellhook say --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --reports <<<"/config${1:+ $*}"
}

# 在编辑的那一句：Ctrl+C 清了命令行、执行了别的命令（都开新的一行），就不算在编辑了。
__litemiyu_line_init() {
    __litemiyu_editing=
}
# 装钩子用 zsh 自带的那两个函数：它们里面有交回非 0 的一步（`zstyle -g` 没设过），人开着 `errexit`、`nounset` 的 zsh 会当场退出，
# 所以在关掉这两项的小范围里调（`localoptions`：出来就还原）。
autoload -Uz add-zle-hook-widget
() { setopt localoptions noerrexit; unsetopt nounset; add-zle-hook-widget line-init __litemiyu_line_init }

# Ctrl+J 在命令行里换行，敲多行的话。
__litemiyu_newline() {
    LBUFFER+=$'\n'
}
zle -N __litemiyu_newline
bindkey '^J' __litemiyu_newline
bindkey -M viins '^J' __litemiyu_newline

# Ctrl+V（SP-1，同 fish）：程序自己读剪贴板，复制的文件、图收成块（`[图片 1]`），大段的字收成「已粘贴 N 行」，插进命令行；
# 说这句话时换回原文、带上附件。读不到剪贴板的（退出码 1）什么都不做（同 Miyu）；剪贴板里有东西、收不成的（退出码 2）把原因
# 显示在命令行下面（`zle -M`），什么都不插。
__litemiyu_paste() {
    local got code
    got=$(__litemiyu_shellhook paste --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal 2>/dev/null)
    code=$?
    if (( code == 0 )); then
        LBUFFER+=$got
    elif (( code == 2 )); then
        zle -M -- "$got"
    fi
}
zle -N __litemiyu_paste
bindkey '^V' __litemiyu_paste
bindkey -M viins '^V' __litemiyu_paste

# 后台回报：一句话说完以后还有后台任务、循环的，拿着会话的进程留着；它有了新的东西（后台任务结束了、被叫醒开了一轮、
# 在等确认）就给这个 zsh 发 SIGUSR1。停在提示符上的（zle 开着）当场印：有要印的才 `zle -I`（提示符画到印的下面），程序
# 往上擦掉旧的提示符在那里印；前台在跑命令、AI 正在答的，zsh 等它结束才办这个信号，那时 zle 没开，记着，回到提示符
# （画提示符以前）再印（Miyu 实测 zsh 5.9）。
TRAPUSR1() {
    # 不是 LiteMiyu 发的（这个终端没有要印的）：交给装以前的 `TRAPUSR1`、`trap … USR1`。
    if ! __litemiyu_shellhook report --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --pending; then
        if (( $+functions[__litemiyu_original_trapusr1] )); then
            __litemiyu_original_trapusr1 "$@"
        elif [[ -n ${__litemiyu_original_usr1-} ]]; then
            eval "$__litemiyu_original_usr1"
        fi
        return 0
    fi
    if zle && [[ -z $__litemiyu_busy ]]; then
        zle -I
        # 提示符在屏幕上占几行：先照换行拆成数组（只有一行时 `${#${(f)…}}` 数的是字数，往上擦多了），每一行去掉颜色的
        # 控制序列以后照显示的宽度算它折成几行（提示符里的路径长过终端宽的会折行：只数换行的话上面折出来的那一行擦
        # 不掉，2026-11-23 在真终端里看到）。
        setopt localoptions extendedglob
        local -a lines=("${(@f)${(%%)PS1}}")
        local rows=0 line
        for line in "${lines[@]}"; do
            line=${line//$'\e'\[[0-9;:?]#[a-zA-Z]/}
            (( rows += (${(m)#line} > 0 ? (${(m)#line} - 1) / COLUMNS : 0) + 1 ))
        done
        __litemiyu_shellhook report --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal --above $rows && print
        printf '\e[?25h'
    else
        __litemiyu_report_pending=1
    fi
    return 0
}

__litemiyu_precmd() {
    if [[ -n $__litemiyu_report_pending ]]; then
        __litemiyu_report_pending=
        __litemiyu_shellhook report --shell zsh --shell-pid $$ --terminal $__litemiyu_terminal && print
        printf '\e[?25h'
    fi
    # 找不到命令那条路上提前敲的字：放到这一个提示符的命令行上。
    if [[ -e $__litemiyu_typed ]]; then
        [[ -O $__litemiyu_typed && ! -L $__litemiyu_typed ]] && print -z -- "$(<$__litemiyu_typed)"
        rm -f -- "$__litemiyu_typed"
    fi
}

autoload -Uz add-zsh-hook
() { setopt localoptions noerrexit; unsetopt nounset; add-zsh-hook precmd __litemiyu_precmd }

# 卸下钩子：回车、Ctrl+J 换回原来的，「找不到命令」的处理、`TRAPUSR1`（或者 `trap … USR1`）装回装以前的那一份（没有的去掉）。
__litemiyu_unhook() {
    if (( $+widgets[__litemiyu_original_accept_line] )); then
        zle -A __litemiyu_original_accept_line accept-line
    else
        zle -A .accept-line accept-line
    fi
    bindkey '^J' accept-line
    bindkey -M viins '^J' accept-line
    bindkey '^V' quoted-insert
    bindkey -M viins '^V' vi-quoted-insert
    unfunction command_not_found_handler TRAPUSR1 /tui /config 2>/dev/null
    if (( $+functions[__litemiyu_original_cnf] )); then
        __litemiyu_copy __litemiyu_original_cnf command_not_found_handler
    fi
    if (( $+functions[__litemiyu_original_trapusr1] )); then
        __litemiyu_copy __litemiyu_original_trapusr1 TRAPUSR1
    elif [[ -n ${__litemiyu_original_usr1-} ]]; then
        trap "$__litemiyu_original_usr1" USR1
    fi
    # 删掉接着 SIGUSR1 的记号（同上，没有的系统上是空的）。
    @UNLISTENS@
    # 提示符以前、每一行开头的那两件换成什么都不做的（不用 `add-zle-hook-widget -d` 拿掉：拿掉最后一个以后，zsh 自带的分派函数
    # 每一行开头交回非 0，开着 `errexit` 的 zsh 当场退出，实测 zsh 5.9）。
    __litemiyu_line_init() { : }
    __litemiyu_precmd() { : }
}
# 接着 SIGUSR1 的记号（`ps` 问不出接着哪些信号的系统上才有，macOS；印脚本时换成写记号的一行，别的系统上换成空的）：程序照它认
# 这个 shell 在听回报的信号（`lm2-ui/src/shellhook/listens.rs`）。
@LISTENS@
