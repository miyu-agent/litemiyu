#!/bin/bash
# 别的 CPU 上的检查：发版、验证别的 CPU 的时候跑，平常的构建不跑。分两步，编的在 x86-64 上，跑的在哪里都行：
#   tools/other-cpu.sh build <目标> <目录>             编成品和单元测试放进 <目录>，再查平常的代码有没有用到少用的几段（reach.py）。要的东西同 build-min.sh
#   <目录>/tools/other-cpu.sh run [unit [名字…] | pty [场景…]]   两样都跑，或者只跑一样；不写名字的，单元测试全跑，场景跑下面那几个
# CPU 和这台机器一样的直接跑：把 <目录> 整个拷到真机、整机的虚拟机里。不一样的经 qemu-user：在单独的命名空间里登记，不动系统的设置，不用 root。
# 都断开外网，家目录是空的。单元测试照 CPU 的快慢要几分钟到半小时；TIME 是每一样（经模拟器的单元测试是每一条）至多多少秒，JOBS 是同时跑几个。
# 函数的排法只照 x86-64 量过：riscv64 的真机、虚拟机上，数载入几片的场景里有两个会红，各多一片（8 kB，用完放掉），不是新毛病：
# a_long_output_loads_a_little_and_gives_it_back、going_on_after_a_picture_or_a_pause_loads_only_a_little。别的红、多出来不止一片的照常查。
# qemu-user 看不出来的：一页多大、占多少内存、`seccomp` 限制住的系统调用。这几样要拿真机或者整机的虚拟机看。
set -e
case ${1:-} in
build)
    T=$2 O=$(mkdir -p "$3" && cd "$3" && pwd); cd "$(dirname "$0")/.."
    lock=--locked
    # MIPS64 的标准库要换一份 libc，Cargo.lock 跟着变，编完自己还原；测试要展开，MUSL_HOME 里的 libunwind.a 不能是空的（experiments/mips64el/README.md）。
    case $T in mips64el-*) lock="--config=patch.crates-io.libc.path='${LIBC_DIR:?要设成打过补丁的 libc 的源码目录}'" ;; esac
    TARGET=$T tools/build-min.sh "$lock"
    D=${CARGO_TARGET_DIR:-target} here=$PWD
    cp "$D/$T/release/mi" "$D/$T/release/mi-config" "$D/$T/release/mi-mcp" "$O/"
    # 旁边的清单一起放，reach.py 要看。MIPS64 的不分段，没有清单，也不用看。
    case $T in mips64el-*) ;; *) cp "$D/$T/release/mi.map" "$O/"; python3 -I tools/reach.py "$O/mi" ;; esac
    # 随机走的那些测试算得多，模拟着跑很慢：照成品的级别优化，断言照留。
    export CARGO_PROFILE_TEST_OPT_LEVEL=3 CARGO_PROFILE_TEST_DEBUG=0
    export LINK_ONCE=1 TARGET=$T RUSTFLAGS="-Clinker-flavor=gcc -Clinker=$here/tools/link.sh"
    case $T in *-android) ;; *) RUSTFLAGS="$RUSTFLAGS -Ctarget-feature=+crt-static" ;; esac
    case $T in mips64el-*) RUSTFLAGS="$RUSTFLAGS -Lnative=$MUSL_HOME/lib -Clink-arg=-Wl,-z,dynamic-undefined-weak" ;; esac
    "${CARGO:-cargo}" test --no-run "$lock" --workspace --target "$T" -Zbuild-std=std,panic_unwind,test 2>&1 | tee "$O/build.txt"
    [ "${PIPESTATUS[0]}" = 0 ]
    # 单独一个目录：有的测试看测试程序旁边有没有 `mi-config` 一类的，有就当作装了。
    mkdir -p "$O/ut"
    for p in app yujian; do cp "$(sed -n "s/.*Executable unittests.*(\(.*\/$p-[0-9a-f]*\))\$/\1/p" "$O/build.txt")" "$O/ut/$p"; done
    # 测试、场景要读源码里的几个文件。
    git ls-files -z -co --exclude-standard | tar -c --null -T - | tar -x -C "$O"
    echo "$here" > "$O/built-at"
    ;;
run)
    shift; cd "$(dirname "$0")/.."; O=$PWD
    [ -x ut/yujian ] || { echo "这里没有编好的：先跑 tools/other-cpu.sh build" >&2; exit 2; }
    if [ -z "${OTHER_CPU:-}" ]; then
        # ELF 头里的机器号，和这台机器的比；不一样的登记给模拟器。
        case $(od -An -tx1 -j18 -N2 ut/yujian | tr -d ' ') in
        b700) cpu=aarch64 ;; 0201) cpu=loongarch64 ;; f300) cpu=riscv64 ;; 0800) cpu=mips64el ;; 3e00) cpu=x86_64 ;; *) echo "不认得这种 CPU" >&2; exit 2 ;;
        esac
        # MIPS64 的系统说自己是 mips64，不说大小端。
        q=; [ "$cpu" = "$(uname -m | sed 's/^mips64$/mips64el/')" ] || q=$(command -v "qemu-$cpu") || { echo "要有 qemu-$cpu（qemu-user）" >&2; exit 2; }
        exec unshare -Urmn bash -c '
            set -e; q=$1 cpu=$2 u=$3 g=$4; shift 4
            if [ -n "$q" ]; then
                case $cpu in aarch64) m="\xb7\x00" ;; loongarch64) m="\x02\x01" ;; riscv64) m="\xf3\x00" ;; mips64el) m="\x08\x00" ;; *) m="\x3e\x00" ;; esac
                mount -t binfmt_misc binfmt_misc /proc/sys/fs/binfmt_misc
                f="\xff\xff\xff\xff\xff\xff\xff\x00\x00\xff\xff\xff\xff\xff\xff\xff"
                printf %s ":other-$cpu:M::\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00$m:$f\xfe\xff\xff\xff:$q:F" > /proc/sys/fs/binfmt_misc/register
            fi
            # 有的系统的 hosts 里没有 localhost，场景要用。
            printf "127.0.0.1 localhost\n::1 localhost\n" > hosts; mount --bind hosts /etc/hosts
            ip link set lo up
            exec unshare -U --map-user="$u" --map-group="$g" "$@"' - "$q" "$cpu" "$(id -u)" "$(id -g)" \
            env -i PATH="$PATH" LANG=zh_CN.UTF-8 TERM=xterm-256color HOME="$O/home" OTHER_CPU=$cpu OTHER_CPU_QEMU="$q" TIME="${TIME:-}" JOBS="${JOBS:-}" PYTHONDONTWRITEBYTECODE=1 bash "$O/tools/other-cpu.sh" run "$@"
    fi
    # 目录的名字短：有的测试看侧边栏里写的路径折成几行。
    mkdir -p home t; export MI_AGENT_TEST_TMP=$O/t YUJIAN_TEST_TMP=$O/t; bad=
    what=${1:-unit pty}; [ $# = 0 ] || shift
    for w in $what; do case $w in
    unit)
        # 模拟器做不到的，只在经它跑的时候跳过，真机上照跑：
        skip=()
        if [ -n "$OTHER_CPU_QEMU" ]; then
            # 不会 seccomp 的过滤。
            skip+=(--skip base::wait::tests::without_pidfd --skip base::sys::tests::random_bytes --skip net::crypto::tests::without_random_numbers)
            # `/proc/PID/exe` 是模拟器自己：命令里再起这个程序的都起不来，子代理、会话之间说话、AI 用的命令都是这样。
            skip+=(--skip session::tests::kids --skip session::tests::fork --skip session::tests::mail --skip tui::app::tests::mix)
            skip+=(--skip acp::tests::phone::agents --skip acp::tests::phone::shelf::an_interpreter --skip acp::tests::phone::shelf::tools_that_come --skip acp::tests::phone::session::everything_stops_at_once
                --skip acp::tests::phone::session::subagents_are_listed --skip acp::tests::phone::the_desktop_does_the_same)
            # 不会 `ptrace`。
            skip+=(--skip base::sys::tests::what_a_tracer_still_holds)
            # 不会答 `TCP_INFO`。
            skip+=(--skip net::http::tests::a_request_the_other_side_never_took)
            # 不管 `RLIMIT_AS`：要到要不到为止的那一条会用光内存，连别的测试一起被结束。看不出一页内存还了没有。
            skip+=(--skip base::heap::tests::what_cannot_be_had_is_null --skip base::heap::tests::empty_pages_go_back_to_the_system)
            # 限制了线程数的，模拟器自己先崩。
            skip+=(--skip base::disk::tests::without_a_thread)
        fi
        # 逐个文件看源码里的报错，只认编的时候源码在哪：换了一台机器，那里没有。这一条和 CPU 没有关系。
        [ -d "$(cat built-at)/core/src" ] || skip+=(--skip words::tests::every_error_of_our_own)
        if [ -z "$OTHER_CPU_QEMU" ]; then
            for p in yujian app; do
                s=$SECONDS; r=0; timeout "${TIME:-3000}" "ut/$p" --test-threads="${JOBS:-4}" "${skip[@]}" "$@" > "unit-$p.txt" 2>&1 || r=$?
                echo "单元测试 $p：退出 $r，$((SECONDS - s)) 秒，过 $(grep -c '\.\.\. ok$' "unit-$p.txt" || true) 条，跳过、没有选的 $(sed -n 's/^test result.* \([0-9]*\) filtered out.*/\1/p' "unit-$p.txt") 条"
                [ $r = 0 ] || { bad=1; grep -A8 '^---- ' "unit-$p.txt" | cut -c1-400 || true; }
            done
        else
            # 一条测试一个进程：几条线程同时在跑的时候起子进程，模拟器偶尔卡在自己的锁上。一条测试自己也会开线程，所以没有跑完的再试两次；
            # 限了时间的，抢不到处理器就算不完，所以红的最后一条一条再跑。
            s=$SECONDS; mkdir -p u; rm -f u/* unit-all.txt
            for p in yujian app; do
                # 列不全的不往下跑：没有列出来的，后面看不出少了。
                "ut/$p" --list --ignored > unit-ignored.txt && "ut/$p" --list "${skip[@]}" "$@" > "unit-$p.txt" || { echo "列不出 $p 的测试" >&2; exit 1; }
                sed -n 's/^\(.*\): test$/\1/p' "unit-$p.txt" | { grep -vxFf <(sed -n 's/^\(.*\): test$/\1/p' unit-ignored.txt) || true; } | sed "s/^/$p /" >> unit-all.txt
            done
            cat -n unit-all.txt > unit-list.txt
            one='mkdir -p "t/$1"; export MI_AGENT_TEST_TMP=$PWD/t/$1 YUJIAN_TEST_TMP=$PWD/t/$1; rm -f "u/$1.bad"
                for n in 1 2 3; do r=0; timeout -k 2 "${TIME:-300}" "ut/$2" --exact "$3" > "u/$1.txt" 2>&1 || r=$?; [ $r -ge 124 ] || break; echo "$3" >> u/again; done
                if [ $r = 0 ] && grep -q "^test result: ok. 1 passed" "u/$1.txt"; then : > "u/$1.ok"; else echo "$1 $2 $3 $r" > "u/$1.bad"; fi; exit 0'
            xargs -P "${JOBS:-4}" -L1 sh -c "$one" sh < unit-list.txt || true
            cat u/*.bad > unit-late.txt 2>/dev/null || true
            while read -r i p t _; do sh -c "$one" sh "$i" "$p" "$t" < /dev/null; done < unit-late.txt
            # 过了的才留下 `.ok`：没有跑到的也算红。
            n=$(wc -l < unit-list.txt) ok=0
            while read -r i p t; do
                if [ -e "u/$i.ok" ]; then ok=$((ok + 1)); else echo "FAIL $p $t"; tail -12 "u/$i.txt" 2>/dev/null | cut -c1-400 || true; fi
            done < unit-list.txt
            [ $ok = "$n" ] && [ "$n" != 0 ] || bad=1
            echo "单元测试：$n 条，过 $ok 条，$((SECONDS - s)) 秒"
            [ ! -s unit-late.txt ] || { echo "头一次没有过、单独再跑的："; cut -d' ' -f2- unit-late.txt; }
            [ ! -s u/again ] || { echo "没有跑完、又试的："; sort u/again | uniq -c; }
        fi ;;
    pty)
        if [ $# = 0 ]; then
            set -- turn_with_thought_and_shell live_steps_and_running_output half_streamed_table stash_and_history jump_goes_back_to_what_was_said slash_commands_and_copy \
            a_server_whose_certificate_does_not_hold_up_gets_nothing a_tls_1_2_server_cannot_start_the_handshake_over a_proxy_named_in_the_environment_is_used \
            a_name_with_two_addresses_reaches_the_one_that_answers a_busy_server_is_tried_again_until_it_answers a_request_that_is_too_long_is_compacted_and_sent_again \
            pasting_an_image_holds_up_no_key an_image_the_model_refuses_is_left_out_by_itself undo_goes_back_turn_by_turn redo_runs_the_turn_again \
            loop_runs_again_and_again_until_it_is_turned_off an_existing_session_opens_by_any_of_its_names a_session_left_in_the_middle_can_be_resumed \
            a_big_session_is_read_without_holding_up_the_keys ask_prints_the_answer_and_tells_the_steps_apart ask_in_json_is_one_object ask_goes_on_in_a_big_session \
            config_runs_the_configurator the_language_comes_from_the_config_or_the_system rescue_mode_works_where_nothing_can_be_written
            # 经模拟器跑的看不了的：载入了几片，看门的、子代理这些再起自己的，崩溃。
            [ -n "$OTHER_CPU_QEMU" ] || set -- "$@" an_ordinary_session_leaves_the_seldom_used_code_on_disk a_long_output_loads_a_little_and_gives_it_back a_long_paste_loads_a_little_and_gives_it_back \
            colored_code_loads_a_little_and_gives_it_back going_on_after_a_picture_or_a_pause_loads_only_a_little seldom_used_code_is_given_back_after_a_quiet_while \
            seldom_used_code_is_given_back_while_a_long_command_runs the_startup_code_goes_away_again_after_it_is_used_again \
            https_turns_share_a_connection_and_give_the_memory_back a_summary_over_https_has_its_own_connection_and_gives_the_memory_back \
            a_guard_that_is_stuck_never_ends_the_wrong_ones background_commands_go_with_a_program_that_is_killed a_subagent_reports_back_and_the_session_goes_on \
            two_windows_talk_through_their_own_commands a_crash_still_gives_the_terminal_back leaving_says_how_to_come_back
        fi
        # 沙箱的名字短：路径长了放不进套接字的地址，会走到少见的代码，数载入几片的场景就红。
        s=$SECONDS; printf '%s\n' "$@" | cat -n | xargs -P "${JOBS:-4}" -L1 sh -c 'mkdir -p "t/$1"; export MI_AGENT_TEST_TMP=$PWD/t/$1 YUJIAN_TEST_TMP=$PWD/t/$1
            timeout "${TIME:-900}" python3 tools/pty-drive.py "$PWD/mi" "$2" > "t/$2.txt" 2>&1' - || true
        ok=0; for n; do if grep -q "^ok  *$n\$" "t/$n.txt"; then ok=$((ok + 1)); else bad=1; echo "FAIL $n"; tail -45 "t/$n.txt" | cut -c1-400; fi; done
        echo "伪终端：$# 个场景，过 $ok 个，$((SECONDS - s)) 秒" ;;
    *) echo "不认得 $w" >&2; exit 2 ;;
    esac; done
    [ -z "$bad" ] ;;
*) sed -n '2,11s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac
