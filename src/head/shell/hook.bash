# bash 的脚本。开头三个变量和注释怎么去掉见 zsh 的那一份。要 4.4 以上：`${PS1@P}` 是那时才有的。
__mi_agent=@
__mi_agent_session=@
__mi_agent_picks=

# 装以前就有的「找不到命令」的处理存一份，不是说给 AI 的交回它。又读一遍启动文件的不再存。
if __mi_agent_def=$(declare -f command_not_found_handle) && [[ $__mi_agent_def != *__mi_agent_call* ]]; then
    eval "__mi_agent_was_not_found${__mi_agent_def#command_not_found_handle}"
fi
unset __mi_agent_def

# 见 zsh 的那一份。
__mi_agent_call() {
    [[ -z $__mi_agent_picks ]] || set -- "$@" --program "$__mi_agent_picks"
    "$__mi_agent" shellhook "$@" --session "$__mi_agent_session" --pid $$
}

# 见 zsh 的那一份。先看有没有记过：开着 `set -u` 时，没有赋过值的数组数不了有几项。
__mi_agent_words() {
    printf '%s' "$1"
    [[ $1 != *\]* || -z ${__mi_agent_blocks-} ]] || printf '\0%s' "${__mi_agent_blocks[@]}"
}
[[ -v __mi_agent_blocks ]] || __mi_agent_blocks=() __mi_agent_heads=()

# 人在主提示符后面敲回车交出去的那一行，和接着敲的几行都在里面的，下一个主提示符以前清掉。
__mi_agent_line= __mi_agent_open=

# 按回车时头一个词认不出来的那一行（见 zsh 的 `__mi_agent_vague`），运行起来找不到直接写在里面的命令，才是一句话。命令替换里的（`BASH_SUBSHELL`
# 不是 0）、函数和启动文件里的（`FUNCNAME` 不止这一层）不是。这里跑在子进程里，不读键盘、不理会 `Ctrl+Z`，原因也见那一份。
command_not_found_handle() {
    if [[ -n ${__mi_agent_vague-} && -x $__mi_agent && $BASH_SUBSHELL == 0 && ${#FUNCNAME[@]} == 1 && $__mi_agent_line == *"$1"* ]]; then
        trap '' TSTP
        __mi_agent_words "$*" | __mi_agent_call say --no-keys
    elif declare -F __mi_agent_was_not_found >/dev/null; then
        __mi_agent_was_not_found "$@"
        return
    else
        printf 'bash: %s: command not found\n' "$1" >&2
    fi
    return 127
}

# 是不是一句话，见 zsh 的那一份。引号没有收尾的下一行、`read -e` 里，上一行还没有清掉。
__mi_agent_is_talk() {
    [[ -z $__mi_agent_line && -x $__mi_agent && $1 == *[![:space:]]* ]] || return
    __mi_agent_vague=
    local head
    local -a words
    while read -r -a words && [[ ${words[0]:-\#} == \#* ]]; do :; done <<<"$1"
    while [[ ${words[0]-} == [A-Za-z_]*=* ]]; do
        # 引号、括号里可能有空格，这里切开了。
        [[ ${words[0]} != *[\'\"\$\(]* ]] || return
        words=("${words[@]:1}")
    done
    head=${words[0]-}
    case $head in
        /[A-Za-z]*) [[ $head != ?*[!A-Za-z0-9_-]* && ! -e $head ]] && ! type -t -- "$head" >/dev/null; return;;
        \[[!\[]*\]*) return 0;;
        ''|*[\(\)\{\}\;\&\|\<\>]*|[\#=!]*|/*|./*|../*|..) return 1;;
        *[\'\"\$~%^!\\]*) __mi_agent_vague=1; return 1;;
    esac
    [[ ${words[1]-} != '()'* && ( ${#words[@]} != 1 || $head != */* ) ]] || return
    { [[ ${#words[@]} -gt 1 || ! -d $head ]] || ! shopt -q autocd; } && ! type -t -- "$head" >/dev/null
}

# 回车；`newline` 是 Ctrl+J，在话里换行，见 zsh 的那一份。readline 的一个键不能先判断再决定执不执行，所以绑成两个键：头一个判断，是话的
# 当场交出去，并且把第二个换成什么都不做。
# bash 在这以前擦掉了输入的那一行，照提示符的最后一行重画，后面几行缩两格；答完它只重画提示符的最后一行，前面几行这里补上。
__mi_agent_enter() {
    if ! __mi_agent_is_talk "$READLINE_LINE"; then
        # 到这时才加：启动文件后面的内容可能把它整个换掉。
        [[ ${PROMPT_COMMAND-} == *__mi_agent_prompt* ]] || PROMPT_COMMAND="__mi_agent_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
        __mi_agent_line=${__mi_agent_line:-$READLINE_LINE}
        __mi_agent_open+=$READLINE_LINE$'\n'
        bind '"\C-x\C-b": accept-line'
        return
    fi
    # vi 的命令状态下按的，下一行也从插入开始。
    bind '"\C-x\C-b": ""'
    bind -m vi-command '"\C-x\C-b": vi-insertion-mode'
    if [[ ${1-} == newline ]]; then
        READLINE_LINE=${READLINE_LINE:0:READLINE_POINT}$'\n'${READLINE_LINE:READLINE_POINT}
        READLINE_POINT=$((READLINE_POINT + 1))
        return
    fi
    local prompt=${PS1@P}
    prompt=${prompt//[$'\001\002']/}
    # 写明 `builtin`、`command`：读这份脚本时，人给 `history`、`sed` 起的别名会展开进来。
    builtin history -s -- "$READLINE_LINE"
    printf '%s\e[0m' "${prompt##*$'\n'}"
    printf '%s\n' "$READLINE_LINE" | command sed '2,$s/^/  /'
    READLINE_LINE=$(__mi_agent_words "$READLINE_LINE" | __mi_agent_call say)
    if [[ $READLINE_LINE == $'\x1f'* ]]; then
        IFS=$'\x1f' read -r -d '' _ __mi_agent_session __mi_agent_picks READLINE_LINE <<<"$READLINE_LINE" || :
        READLINE_LINE=${READLINE_LINE%$'\n'}
    fi
    READLINE_POINT=${#READLINE_LINE}
    [[ $prompt != *$'\n'* ]] || printf '%s\n' "${prompt%$'\n'*}"
}

# 见 zsh 的那一份。停下的时候 bash 会把函数的内容写出来，所以写得短。
/tui() { __mi_agent_call tui; }
/config() { "$__mi_agent" config; }
/settings() { /config; }

# 后台的事有了结果，见 zsh 的那一份。bash 停在提示符上时不办信号，等到按下一次回车，那时没有提示符要擦。
__mi_agent_report() {
    __mi_agent_call report --no-keys
}
trap __mi_agent_report URG

# 后面的 `PROMPT_COMMAND` 要看 `$?`：交回来的时候还是它。
__mi_agent_prompt() {
    local code=$?
    __mi_agent_line= __mi_agent_open=
    return $code
}

# bash 的变量放不了 NUL，程序另写一种。`text` 照头一行的字节数拆开：没有读成的原因 `why`，新的块，剩下的是插进命令行的字。一块可能有 1 MB，bash 里几种平常的写法都太慢：
# `mapfile` 从管道里一个字节一个字节地读，`${…%%…}`、`${…%…}` 每比一处都把后面的看一遍，`"${…[@]}"` 每个字搬好几遍。
__mi_agent_split() {
    local LC_ALL=C IFS=' ' n=${text%%$'\n'*}
    local -a sizes=($n)
    # 末尾的 `x` 是 `__mi_agent_paste` 加的。
    text=${text:${#n}+1:${#text}-${#n}-2}
    why=${text:0:sizes[0]}
    text=${text:sizes[0]+1}
    for n in "${sizes[@]:1}"; do
        __mi_agent_heads[${#__mi_agent_blocks[@]}]=${text:0:500}
        __mi_agent_blocks[${#__mi_agent_blocks[@]}]=${text:0:n}
        text=${text:n+1}
    done
}

# Ctrl+V，见 zsh 的那一份。没有读成的原因写在提示符上面：读完 bash 只重画提示符的最后一行，前面几行这里补上。程序不在了的，再按一次才是 bash 自己的。
# bash 在这以前擦掉了输入的那一行，放得进一行的先画回去：剪贴板可能过几秒才读得到。
__mi_agent_paste() {
    if [[ ! -x $__mi_agent ]]; then
        bind '"\C-v": quoted-insert'
        bind -m vi-insert '"\C-v": quoted-insert'
        return
    fi
    local how= text why left=${READLINE_LINE:0:READLINE_POINT} prompt=${PS1@P}
    __mi_agent_is_talk "$left…" || how=--command
    prompt=${prompt//[$'\001\002']/}
    text=${prompt##*$'\n'}$READLINE_LINE
    [[ $text == *$'\n'* || $((${#text} * 2)) -ge ${COLUMNS:-0} ]] || printf '%s\e[0m\r' "$text"
    text=$(printf '%s\0' "$__mi_agent_open$left" "${__mi_agent_heads[@]}" | __mi_agent_call paste $how 2>/dev/null; printf x)
    [[ $text != x ]] || return 0
    __mi_agent_split
    READLINE_LINE=$left$text${READLINE_LINE:READLINE_POINT}
    READLINE_POINT=$((READLINE_POINT + ${#text}))
    [[ -n $why ]] || return 0
    printf '\e[K%s\n' "$why"
    [[ $prompt != *$'\n'* ]] || printf '%s\n' "${prompt%$'\n'*}"
}
# 开着的话，bash 每出一次提示符就把终端的几个特殊键绑回它自己的，`Ctrl+V` 也在里面；退格、`Ctrl+U`、`Ctrl+W` 键表里本来就有。
bind 'set bind-tty-special-chars off'

# vi 的命令模式里按回车也要判断。
for __mi_agent_map in emacs vi-insert vi-command; do
    bind -m "$__mi_agent_map" -x '"\C-x\C-a": __mi_agent_enter'
    bind -m "$__mi_agent_map" -x '"\C-x\C-n": __mi_agent_enter newline'
    bind -m "$__mi_agent_map" '"\C-x\C-b": accept-line'
    bind -m "$__mi_agent_map" '"\C-m": "\C-x\C-a\C-x\C-b"'
    [[ $__mi_agent_map != vi-command ]] || continue
    bind -m "$__mi_agent_map" '"\C-j": "\C-x\C-n\C-x\C-b"'
    bind -m "$__mi_agent_map" -x '"\C-v": __mi_agent_paste'
done
unset __mi_agent_map
