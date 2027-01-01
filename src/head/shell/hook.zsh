# zsh 的脚本。每次开 zsh 由 `mi shellhook script` 现印，启动文件里只有调它的那一行。两处 `@` 由程序填：`__mi_agent` 是程序在哪，
# `__mi_agent_session` 是这个终端的会话编号。以 `#` 开头的整行印的时候去掉。`__mi_agent_picks` 是还没有说话就选好的模型、预设，由程序交来。
__mi_agent=@
__mi_agent_session=@
__mi_agent_picks=

# 装以前就有的「找不到命令」的处理、别的插件的 `accept-line`：各存一份，不是说给 AI 的交回它。同一个 zsh 里又读一遍启动文件的，
# 不再存，不然存下的是自己。`functions -c` 要 zsh 5.8；直接给 `$functions` 赋值会弄坏多字节的字。
() {
    zmodload -i zsh/zleparameter
    if [[ -n ${functions[command_not_found_handler]-} && $functions[command_not_found_handler] != *__mi_agent_call* ]]; then
        eval "__mi_agent_was_not_found() {
${functions[command_not_found_handler]}
}"
    fi
    if [[ ${widgets[accept-line]-} == user:* && $widgets[accept-line] != user:__mi_agent_enter ]]; then
        zle -A accept-line __mi_agent_was_enter
    fi
}

# `say` 说一句话，`report` 看后台的事有了什么结果。话从标准输入交去，这时提前敲的字从标准输出回来，画面由程序直接写到终端；`--no-keys` 的
# 不读键盘，提前敲的字留给下一个提示符。`--program` 在这里带的是 `__mi_agent_picks`：程序后来换成了旧的，它不认识新的选项，这一个它收下、不看。
# 没有选过的不带：多出来的两个词会让答着话的程序多占一页内存。
__mi_agent_call() {
    [[ -z $__mi_agent_picks ]] || set -- "$@" --program "$__mi_agent_picks"
    $__mi_agent shellhook "$@" --session $__mi_agent_session --pid $$
}

# 一句话怎样交去：在这里贴过东西的，后面接着记下的每一块，各用 NUL 隔开。话里有哪几块由程序认；块都写在方括号里，没有方括号的一句不用交：
# 贴过几段 1 MB 的，交一遍要一百多毫秒。`__mi_agent_heads` 是每一块开头的 500 个字，再贴的时候只交它。
__mi_agent_words() {
    print -rn -- "$1"
    [[ $1 != *\]* ]] || (( ! $#__mi_agent_blocks )) || printf '\0%s' "${__mi_agent_blocks[@]}"
}
typeset -ga __mi_agent_blocks __mi_agent_heads

# 按回车时头一个词认不出来的那一行（见下面的 `__mi_agent_vague`），运行起来找不到命令，才是一句话。提示符、命令替换、函数、启动文件、`eval`
# 里的不是，它们的 `zsh_eval_context` 不止这两样。这里跑在子进程里，提前敲的字交不回命令行，所以不读键盘，留给下一个提示符。不理会 `Ctrl+Z`：
# 停得下的只有这里，在画的那个收不到，会接着画在提示符上。
command_not_found_handler() {
    if [[ -n ${__mi_agent_vague-} && -x $__mi_agent && ${(j: :)zsh_eval_context} == 'toplevel shfunc' ]]; then
        trap '' TSTP
        __mi_agent_words "$*" | __mi_agent_call say --no-keys
    elif (( $+functions[__mi_agent_was_not_found] )); then
        __mi_agent_was_not_found "$@"
        return
    else
        print -ru2 -- "zsh: command not found: $1"
    fi
    return 127
}

# 是不是一句话：头一个词不是命令，前面的赋值和 zsh 自己的前缀 `-` 跳过去。
# - 只管主提示符后面敲的。引号没有收尾的下一行、`vared`、`select` 里也按得到这几个键，那是别人在读。
# - 写着括号、分号这些的是 shell 的写法，函数的定义也是；路径写错了由 zsh 说；单独一个目录，开着 autocd 时是进去。都照平常执行。
# - 方括号括着开头的，是贴的一块（见 `__mi_agent_paste`），后面跟着什么都是话：方括号是通配符，执行的话，`[w.txt]` 会变成目录里叫 `w` 的文件。
# - 有引号、`$` 这些的，展开以后是什么不知道，照平常执行，记进 `__mi_agent_vague`：zsh 说找不到的时候再当成话。通配符不算，那样写的不是命令名。
# - `/` 后面是一个英文的名字，没有这个文件、也没有这个命令的，是斜杠命令：有哪几个由程序认，这里不列，写错了也由它说。
# - 几行的只看头一行有字的，注释不算。
# 有没有字只看有一个不是空白的：先删掉空白再看的写法，时间是长度的平方，贴了几千行时回车一下要卡几秒。
__mi_agent_is_talk() {
    [[ $CONTEXT == start && -x $__mi_agent && $1 == *[![:space:]]* ]] || return
    setopt localoptions noksharrays
    __mi_agent_vague=
    local head line
    local -a words
    for line in ${(f)1}; do
        words=(${(z)line})
        [[ ${words[1]:-\#} == \#* ]] || break
    done
    while [[ ${words[1]-} == (-|[A-Za-z_]*=*) ]]; do
        [[ $words[1] != *\( ]] || return
        shift words
    done
    head=${words[1]-}
    case $head in
        /[A-Za-z]*) [[ $head != ?*[^A-Za-z0-9_-]* && ! -e $head ]] && ! whence -- "$head" >/dev/null; return;;
        \[[!\[]*\]*) return 0;;
        ''|*[\(\)\{\}\;\&\|\<\>]*|[\#=!]*|/*|./*|../*|..) return 1;;
        *[\'\"\$~%^!\\]*) __mi_agent_vague=1; return 1;;
    esac
    [[ ${words[2]-} != '()' && ( $#words != 1 || $head != */* ) ]] || return
    [[ $#words -gt 1 || ! -o autocd || ! -d $head ]] && ! whence -- "$head" >/dev/null
}

# 回车。是话的当场交出去：那一行留在屏幕上，照普通的字色（语法高亮插件会标成红的），进历史。
__mi_agent_enter() {
    if __mi_agent_is_talk "$BUFFER"; then
        local said=$BUFFER
        print -rs -- "$said"
        region_highlight=("0 ${#BUFFER} fg=default")
        zle -R
        zle -I
        local -r __mi_agent_busy=1
        # 还是同一次编辑：停的地方挪到历史的末尾，按上才找得回刚说的这一句。
        HISTNO=$HISTCMD
        BUFFER=$(__mi_agent_words "$said" | __mi_agent_call say)
        # 斜杠命令换了会话、换了选好的：开头是新的编号和它们，前后各有一个 `\x1f`。
        if [[ $BUFFER == $'\x1f'* ]]; then
            IFS=$'\x1f' read -r -d '' _ __mi_agent_session __mi_agent_picks BUFFER <<<"$BUFFER" || :
            BUFFER=${BUFFER%$'\n'}
        fi
        CURSOR=${#BUFFER}
        region_highlight=()
        # vi 的命令状态下按的，下一行也从插入开始。
        zle -K main
    elif (( $+widgets[__mi_agent_was_enter] )); then
        zle __mi_agent_was_enter
    else
        zle .accept-line
    fi
}
zle -N accept-line __mi_agent_enter

# 占满窗口的两样由 shell 直接运行，`Ctrl+Z`、`fg` 才管用。
/tui() { __mi_agent_call tui }
/config() { $__mi_agent config }
/settings() { /config }

# 后台命令做完了、约好的时间到了，AI 接着做：留在后台的那个 `mi` 发来信号，这里去画。选 SIGURG，因为没有接它的程序（人 `exec` 换上的）收到了
# 也没事。停在提示符上的当场画；正在运行命令、AI 正在回答的，zsh 等它结束才来这里，那时没有提示符要擦。
TRAPURG() {
    if [[ -z ${__mi_agent_busy-} ]] && zle; then
        zle __mi_agent_above
    else
        __mi_agent_call report --no-keys
    fi
}

# 擦掉提示符和敲到一半的字，画在那里；zle 再把它们画到下面。每一行去掉颜色、标题这些序列以后，照显示的宽度算折成了几行；末尾多算一格，
# 正好写满一行的，光标已经到了下一行。
__mi_agent_above() {
    setopt localoptions extendedglob
    local text=${(%%)PS1} line
    local -i rows
    text=${${text//$'\e]'[^$'\a\e']#($'\a'|$'\e\\')}//$'\e['[^a-zA-Z]#[a-zA-Z]}
    for line in "${(@f)text}$BUFFER${POSTDISPLAY-} "; do
        ((rows += (${(m)#line} - 1) / COLUMNS + 1))
    done
    zle -I
    print -rn -- $'\e['${rows}A$'\e[J'
    LBUFFER+=$(__mi_agent_call report)
}
zle -N __mi_agent_above

# Ctrl+J 在话里换行，用来说几行的。命令照旧执行：上一条命令还在跑的时候提前敲好的，里面的回车读出来就是它。
__mi_agent_newline() {
    if __mi_agent_is_talk "$BUFFER"; then
        LBUFFER+=$'\n'
    else
        zle accept-line
    fi
}
zle -N __mi_agent_newline
bindkey '^J' __mi_agent_newline
bindkey -M viins '^J' __mi_agent_newline

# Ctrl+V：图、文件、长的字收成块，块上写的插进命令行，内容记在 `__mi_agent_blocks` 里，一块一项；短的字一个不改，和终端自己的粘贴一样。程序交回的几段各以
# NUL 结尾：插进去的，没有读成的原因，后面都是新的块。什么都没有交回的，是没有装读剪贴板的程序。贴在光标那里以后不是一句话的（`…` 代表贴的），
# 是在写命令：那里要的是内容，不收成块，文件由程序照光标停在哪种引号里写成一个参数。
__mi_agent_paste() {
    if [[ ! -x $__mi_agent ]]; then
        bindkey '^V' quoted-insert
        bindkey -M viins '^V' vi-quoted-insert
        zle .quoted-insert
        return
    fi
    setopt localoptions noksharrays
    local one
    local -a got
    __mi_agent_is_talk "$LBUFFER…" || got=(--command)
    got=("${(@0)$(printf '%s\0' "$PREBUFFER$LBUFFER" "${__mi_agent_heads[@]}" | __mi_agent_call paste --shell zsh $got 2>/dev/null || :)}")
    LBUFFER+=$got[1]
    [[ -z ${got[2]-} ]] || zle -M -- "$got[2]"
    for one in "${(@)got[3,-2]}"; do
        __mi_agent_blocks+=("$one")
        __mi_agent_heads+=("${one[1,500]}")
    done
}
zle -N __mi_agent_paste
bindkey '^V' __mi_agent_paste
bindkey -M viins '^V' __mi_agent_paste
