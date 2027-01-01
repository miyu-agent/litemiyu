//! 这里的命令一条都不运行：判断只看字；走到底的一条，`tool.shell` 是只把收到的字记下来的假程序。

use super::super::super::conf::Conf;
use super::super::{Outcome, shell, start};
use super::*;
use std::{ffi::CString, path::Path};
use crate::base::{fmt, fsx::test_dir, json, opt::Back};

const HOME: &str = "/home/u";

fn said(why: &str) -> Option<String> {
    Some([why, ASK, "\n"].concat())
}

fn line(command: &str) -> CString {
    CString::new(["_command=", command].concat()).unwrap()
}

/// 宿主以前放数据的几个目录。
fn former() -> Vec<PathBuf> {
    ["/home/u/.oldhost/data", "/home/u/.oldhost/config", "/home/u/.config/oldhost", "/srv/配置/home/oldhost"].map(PathBuf::from).into()
}

/// 在 `cwd` 里、家目录是 [`HOME`]、数据和配置在 `root` 下面时。
fn at(command: &str, cwd: &str, root: &str) -> Option<String> {
    judged(command, cwd, root, true)
}

/// `sure`：顺便核对粗看、细看说的一样；不核对的只看程序真的走的那一条。
fn judged(command: &str, cwd: &str, root: &str, sure: bool) -> Option<String> {
    let conf = Conf { data: Path::new(root).join("data"), dir: Some(Path::new(root).join("config")), former: Some(former), ..Conf::default() };
    let prog = shell::Prog { path: "/没有/这个/程序".into(), mark: c"" };
    let ctx = Ctx { cwd: Path::new(cwd), vision: false, model: "", effort: "", dir: Path::new(""), prog: &prog, hide: "", background: true, env: Some(|name| (name == "HOME").then(|| HOME.into())), own: Some(&conf), machine: "" };
    let close = closely(&[b"x=", command.as_bytes()].concat(), &ctx);
    // 粗看的那一遍不能漏掉要拦的。
    assert!(!sure || refused(&line(command), &ctx) == close, "{command}");
    if sure { close } else { refused(&line(command), &ctx) }
}

fn why(command: &str) -> Option<String> {
    at(command, "/home/u/src/项目", "/home/u/.testhost")
}

#[test]
fn the_most_dangerous_ones_are_refused() {
    for (want, all) in [
        (PARENT, &[
            "kill $PPID", "kill -9 \"$PPID\"", "kill -TERM -$PPID", "kill ${PPID}", "kill -s TERM -- $PPID", "kill -9 -- -$PPID", "/bin/kill $PPID", "\\kill $PPID", "kill $PPID 2>/dev/null",
            "pkill -P $PPID", "pkill -9 -P \"$PPID\"", "pkill --parent $PPID", "pkill --parent=$PPID", "pkill -P$PPID", "kill $(ps -o ppid= -p $$)", "kill $(ps -o ppid -p $$)", "kill $(ps -oppid= $$)", "kill $(ps -o ppid= -p $$ | tr -d ' ')", "kill 123 $PPID",
            // 从整张单子里挑父进程的；印的是哪一栏看不清的也算。
            "kill $(ps -eo pid,ppid | awk -v p=$$ '$1==p{print $2}')", "kill $(ps -ax -o pid,ppid | grep $$ | awk '{print $2}')", "kill $(ps axo ppid,pid | awk '$2=='$$'{print $1}')",
            "kill $(ps -eo pid,a,b,c,d,e,f,g,h,ppid | awk -v p=$$ '$1==p{print $10}')", "kill $(ps -e -o pid= -o ppid= | awk -v p=$$ '$1==p{print $2}')",
            "kill $(ps -eo pid,ppid | awk -v p=$$ '$1==p{print $NF}')", "kill $(ps -eo pid,ppid | grep \"^ *$$ \" | tr -s ' ' | cut -d' ' -f3)",
            "kill $(ps -eo \"pid ppid\" | awk -v p=$$ '$1==p{print $2}')", "kill $(ps ax o pid o ppid | awk -v p=$$ '$1==p{print $2}')", "kill $(ps -e --format pid --format ppid | awk -v p=$$ '$1==p{print $2}')",
            "kill $(ps -eo lstart,pid,ppid | awk -v p=$$ '$6==p{print $7}')", "kill $(ps -e -O ppid | awk -v p=$$ '$1==p{print $2}')",
            "sleep 1; kill $PPID", "sleep 1\nkill $PPID", "(sleep 1; kill $PPID) &", "true && kill $PPID", "true | kill $PPID", "x=$(kill $PPID)", "echo \"$(kill $PPID)\"", "echo `kill $PPID`",
            "labwc -s \"sh -c 'kill $p; pkill -P $PPID; kill $PPID'\"", "labwc -s 'pkill -P $PPID'", "bash -c \"kill \\$PPID\"", "bash -lc 'kill $PPID'", "bash -o pipefail -c 'kill $PPID'",
            "sh -c 'sh -c \"kill \\$PPID\"'", "cage -- sh -c 'foot; kill $PPID'", "find . -name x -exec sh -c 'kill $PPID' \\;", "trap 'kill $PPID' EXIT", "eval 'kill $PPID'", "tmux new -d 'kill $PPID'",
            "if true; then kill $PPID; fi", "for i in 1 2; do kill $PPID; done", "f() { kill $PPID; }; f", "{ kill $PPID; }", "! kill $PPID", "kill \\\n  $PPID", "kill $PPID # 结束😀",
            "bash <<'EOF'\nkill $PPID\nEOF", "sudo -u root bash -s <<EOF\n中文😀\nkill $PPID\nEOF", "cat > x <<'EOF'\n写进去的😀\nEOF\nkill $PPID", "echo $((1 << 3))\nkill $PPID",
            "timeout 60 labwc -s \"sh -c 'x; kill $PPID'\"", "setsid -f labwc -s 'x; kill $PPID'", "dbus-run-session labwc -s 'x; kill $PPID'", "# don't\nkill $PPID", "echo \"don't\" && kill $PPID", "echo $'a\\'b' && kill $PPID", "cat <<-E\n\tx\n\tE\nkill $PPID", "kill $(ps -p $$ -o ppid=)", "kill $(ps -oppid= $$)", "echo $((\n1 << 3\n))\nkill $PPID", "sudo -n labwc -s 'x; kill $PPID'", "timeout 60 ssh box 'kill $PPID'",
            "echo \"$(case a in a) kill $PPID;; esac)\"", "x=$(case $y in\n  a) echo 1;;\n  b|c) kill $PPID;;\nesac)", "x=$(case a in (a) echo 1;; esac); kill $PPID", "x=$(if true; then case a in a) case b in b) echo 😀;; esac; kill $PPID;; esac; fi)", "x=$(case a in a) echo 1;; esac)\nkill $PPID", "echo \"$(case a in a) echo 1;; esac)\"; kill $PPID", "x=$(echo case a in); kill $PPID",
            "function g { kill $PPID; }; g", "function g() { kill $PPID; }\ng", "coproc { kill $PPID; }; wait", "coproc P { kill $PPID; }; wait", "bash <<<\t'kill $PPID'", "bash <<\tEOF\nkill $PPID\nEOF", "bash <<< 'kill $PPID'", "sh <<<\"kill \\$PPID\"", "cat > a.md <<EOF\n不要写 `kill $PPID`😀\nEOF", "cat <<EOF | tee x\ndon't $(kill $PPID)\nEOF", "cat > a.md <<-EOF\n\t`kill $PPID`\n\tEOF\nls",
        ][..]),
        (ALL, &[
            "kill -1", "kill -9 -1", "kill -s KILL -- -1", "kill -HUP -1", "kill -KILL -1", "kill -n 9 -1", "kill -- -1", "kill -1 -1", "sudo kill -9 -1", "kill -9 -1 2>/dev/null", "kill -1 2>/dev/null",
            "kill -9 '-1'", "nohup kill -9 -1 &", "timeout -k 5 10 kill -9 -1", "kill 1234 -1", "cd /tmp && kill -9 -1",
        ]),
        (USERS, &[
            "pkill -u u", "pkill -u $USER", "pkill -u \"$USER\"", "pkill -9 -u $(id -u)", "pkill -KILL -u u", "pkill -u u -9", "pkill -u1000", "pkill -U 1000", "pkill -U1000", "pkill --euid u", "pkill --uid=1000", "pkill --signal KILL -u u", "pkill --signal=9 -u u", "pkill -fu u", "pkill -eu 中文😀", "pkill -c -u u", "pkill -A -u u", "pkill -RTMIN+1 -u u", "pkill -e -u 中文😀", "sudo pkill -9 -u u", "/usr/bin/pkill -u u 2>/dev/null",
            "killall -u u", "killall -9 -u $USER", "killall -s KILL -u u", "killall --user u", "killall -qu u", "killall -sKILL -u u", "killall -g -u u", "killall -w -u u", "ssh box 'pkill -u u'", "bash -c 'sleep 1; killall -u u'", "sleep 1; pkill -u u &",
            "loginctl terminate-user u", "loginctl terminate-user \"$USER\"", "loginctl terminate-session $XDG_SESSION_ID", "loginctl terminate-session 2", "loginctl terminate-seat seat0", "loginctl kill-user u", "loginctl --signal=KILL kill-session 2", "sudo loginctl terminate-user u", "loginctl 'terminate-user' u",
            "systemctl --user exit", "systemctl --user --force exit", "systemctl exit --user", "systemctl --user exit 3", "sudo -u u systemctl --user exit", "sh -c 'systemctl --user exit'",
        ]),
        (FILES, &[
            "rm -rf /", "rm -rf /*", "rm -rf ~", "rm -rf ~/", "rm -rf ~/*", "rm -rf ~/.*", "rm -rf $HOME", "rm -rf \"$HOME\"/", "rm -rf \"$HOME/\"*", "rm -rf ${HOME}", "rm -rf \"${HOME:?}/.config\"", "rm -rf /home/u", "rm -rf /home",
            "rm -rf /home/u/", "rm -rf //home/./u/", "rm -rf ~/.config", "rm -rf ~/.config/", "rm -rf ~/.config/*", "rm -rf ~/.local", "rm -rf ~/.local/share", "rm -rf ~/.local/share/*", "rm -rf ~/.ssh ~/.gnupg",
            "rm -rf ~/.testhost", "rm -rf ~/.testhost/data", "rm -rf ~/.testhost/config/*", "rm -r ~", "rm -R ~", "rm -fr ~", "rm -f -r ~", "rm --recursive --force ~", "rm -rf --no-preserve-root /", "rm ~ -rf", "rm -rf -- ~",
            "rm -rf / tmp/x", "rm -rf x ~", "rm -rf ../../../u", "rm -rf ../..", "rm -rf ../../*", "rm -rf ~/x/..", "rm -rf ~/.??*", "rm -rf ~/.[^.]*", "cd ~; rm -rf \".\"", "rm -rf /\\\n", "(rm -rf /)", "rm -rf />x", "rm -rf ~/{*,.*}", "rm -rf ~/.config/**", "cd ~ && rm -rf .config", "cd; rm -rf *", "cd ~/.config && rm -rf *", "cd /home/u/.local/share\nrm -rf ./*",
            "sudo rm -rf /", "sudo -u root rm -rf /", "env X=1 rm -rf ~", "X=1 rm -rf ~", "/usr/bin/rm -rf ~", "cd /x && rm -rf ~", "(cd /tmp/x; ls); rm -rf ../..", "bash -c \"rm -rf ~\"", "bash -c \"rm -rf \\\"\\$HOME\\\"\"",
            "ssh box 'rm -rf /'", "su -c 'rm -rf /' root", "ls | xargs rm -rf ~", "rm -rf ~ > /dev/null 2>&1", "rm -rf > log ~", "git commit -m '说明' && rm -rf ~",
        ]),
        (DEVICES, &[
            "docker run --privileged img", "docker run -it --rm --privileged=true img", "podman run --privileged img", "docker create --privileged img", "docker exec --privileged c sh", "sudo docker run --privileged img",
            "docker --context x run --privileged img", "docker container run --privileged img", "docker run -v /dev:/dev img", "docker run -v /dev/:/dev img", "docker run --volume /sys:/sys img", "docker run --volume=/dev:/dev img", "docker run -v/dev:/dev img", "docker run -itv /dev:/dev img",
            "docker run --mount type=bind,source=/dev,target=/dev img", "docker run --mount=type=bind,src=/sys,dst=/sys img", "docker run --name a -e K=v -v \"/dev:/dev\" img", "docker run --device /dev:/dev img", "podman run --replace --name a --privileged img", "docker run --quiet --privileged img", "docker run \\\n  --rm \\\n  --privileged \\\n  img",
        ]),
    ] {
        for command in all {
            assert_eq!(why(command), said(want), "{command}");
        }
    }
}

#[test]
fn ordinary_ones_are_let_through() {
    for command in [
        // 结束进程
        "kill $pid", "kill \"$pid\"", "kill %1", "kill -9 1234", "kill -l", "kill -l 1", "kill -0 $pid", "kill -0 $PPID", "kill -s 0 $PPID", "kill -1 1234", "kill -1 $pid", "kill -HUP $(cat nginx.pid)", "kill -1 $(pgrep nginx)", "kill -- -$pgid", "kill -9 -1234", "kill -TERM -$$", "kill 0", "pgrep x | xargs kill -1", "pgrep x | xargs -r kill -9",
        "kill $(ps -o ppid= -p 1234)", "kill $(ps -o pid= --ppid $$)", "kill $(ps -eo pid,ppid | awk -v p=$$ '$2==p{print $1}')", "kill $(ps -ef | awk -v ppid=$$ '$3==ppid{print $2}')",
        "kill $(ps -eo ppid,pid | awk '$1=='$$'{print $2}')", "kill $(ps -o pid=,ppid= --ppid $$ | awk '{print $1}')", "timeout 10 echo kill -9 -1", "timeout 60 git rm -r --cached ~/.config", "sudo -E npm rm -r ~/.config", "sudo -n echo kill -9 -1", "sudo -E grep -rn kill /etc -1", "rg -t sh -c 'kill -9 -1'", "pkill -f foo", "pkill -P $pid", "pkill -HUP waybar", "pkill -STOP foo", "ps -o ppid= -p $$", "ps --ppid $PPID", "echo $PPID", "readlink /proc/$PPID/exe", "kill '$PPID'", "server & pid=$!; sleep 1; kill $pid", "trap 'kill $pid' EXIT", "systemctl kill -s HUP nginx", "killall foo",
        "pkill -u $USER firefox", "pkill -u u -f 'python x.py'", "pkill -9 -u u -x foo", "pkill -0 -u u", "pkill -USR1 waybar", "pkill -SIGUSR1 -u u waybar", "pkill -u u -t pts/3", "pkill -u u -P $pid", "pkill -n -u u", "pkill -nu u", "pkill -g 0 -u u", "pkill -fu u firefox", "pkill -c foo", "killall -qg foo", "pkill -u", "killall -u u firefox", "killall -9 firefox", "killall -o 1h -u u", "echo foo | xargs pkill -u u", "pgrep -u u", "ps -u u", "sudo -u u pkill foo", "pkill foo; sudo -u u ls",
        "loginctl", "loginctl list-sessions", "loginctl show-user u", "loginctl lock-session", "loginctl enable-linger u", "systemctl --user status", "systemctl --user restart exit", "systemctl --user stop foo || exit 1", "systemctl --user daemon-reload; exit", "systemctl status exit", "echo pkill -u u", "grep -rn 'loginctl terminate-user' .", "git commit -m '拦截 systemctl --user exit、pkill -u 😀'", "man loginctl terminate-user",
        // 删除
        "rm -rf target", "rm -rf ./build/*", "rm -rf \"$tmp\"", "rm -rf \"$tmp\"/*", "rm -rf /tmp/x", "rm -rf /tmp/*", "rm -rf *", "rm -rf .", "rm -rf node_modules dist .cache", "rm -rf ~/.cache", "rm -rf ~/.cache/*", "rm -rf ~/.config/niri", "rm -rf ~/.config/niri/*", "rm -rf ~/.local/share/Trash/files", "rm -rf ~/.local/share/applications", "rm -rf ~/.local/bin/x",
        "rm -rf ~/.ssh/known_hosts.old", "rm -rf ~/src/x", "rm -rf ~/.testhost/data/sessions/20261228-1", "cd ~; rm -rf \"\" x", "rm -rf /mnt/*", "rm -rf /mnt", "rm -rf /mnt/home/u", "rm -rf /mnt/.config", "rm -f ~/.config/*", "rm ~/.config/x", "rm -f *.log", "rm -rf /home/u2", "rm -rf /home/u/.config-backup", "rm -rf '~'", "rm -rf \"~/.config\"", "rm -rf ./~", "rm -rf '*'", "rm -rf $x/.config", "rm -rf ${HOMEDIR}",
        "cd /tmp/x && rm -rf .config", "cd \"$(mktemp -d)\" && rm -rf .config *", "cd ~ && cd src && rm -rf *", "cd $d; rm -rf *", "cd ~; cd -; rm -rf ../.config", "docker exec -i c bash <<EOF\nrm -rf /*\nEOF", "kubectl exec p -- sh -c 'rm -rf /*'", "bwrap --bind / / sh -c 'rm -rf ~/.config'", "cat > x <<EOF\ndon't\nrm -rf /\nEOF", "HOME=/tmp/h sh -c 'rm -rf ~/.config'", "export HOME=$(mktemp -d); rm -rf ~/.config", "ls ~ | grep rm -r", "git rm -r --cached .", "find ~/.config -name '*.bak' -exec rm -rf {} +", "npm rm -r x",
        // 容器
        "docker run -v ~/x:/x img", "docker run --device /dev/kvm img", "docker run --device=/dev/kvm:/dev/kvm img", "docker run -v /dev/shm:/dev/shm img", "docker run -v /sys/fs/cgroup:/sys/fs/cgroup:ro img", "docker run -v /sys:/host/sys:ro img", "docker run --privileged=false img", "docker run --rm img mytool --privileged", "docker run -it --name a img ls -v /dev:/x", "docker run -v vol:/dev img", "docker run --mount type=bind,source=$PWD/dev,target=/x img", "docker run --memory-swap -1 img ls", "arch-chroot /mnt bash <<EOF\nrm -rf ~/.config\nEOF", "timeout 20 arch-chroot /mnt sh -c 'rm -rf ~/.config'", "docker run -v \"$PWD\":/dev/x img",
        "sudo arch-chroot /mnt bash -c 'rm -rf ~/.config'", "docker ps", "docker logs -f c", "docker build -t x .", "docker exec -it c sh -c 'rm -rf /*'", "docker rm -f c", "docker compose up -d", "podman run --cap-add SYS_ADMIN img", "docker",
        // 只是写着这些字
        "echo \"不要运行 kill \\$PPID\"", "echo 'rm -rf /'", "echo rm -rf /", "echo \"$(date): kill -9 -1\"", "printf '%s\\n' 'rm -rf ~'", "grep -rn 'rm -rf /' .", "grep -rn \"kill \\$PPID\" src | head", "sudo grep -rn 'rm -rf /' /etc", "timeout 5 grep -e 'kill -9 -1' x", "if grep -q 'rm -rf /' x; then echo 有; fi", "rg 'pkill -P $PPID' -c", "sed -i 's/rm -rf ~/rm -rf x/' a.sh", "git commit -m \"不再运行 kill $PPID；rm -rf ~ 也去掉\"", "git commit -s -m 'fix: kill -9 -1'",
        "git commit -m \"$(cat <<'EOF'\nfix: 说明\n\nrm -rf /\nkill $PPID\n😀\nEOF\n)\"", "cat > a.sh <<'EOF'\n#!/bin/sh\nkill $PPID\nrm -rf /\nEOF", "cat <<-EOF > a.sh\n\trm -rf /\n\tEOF\nls", "cat > a.md << \"结束😀\"\nkill -9 -1\n结束😀\nls", "# kill $PPID\nls", "ls # rm -rf /", "[ \"$x\" = \"kill $PPID\" ] && ls", "python3 -c \"print('kill $PPID')\"", "x='rm -rf /'", "man kill", "command -v docker", "which rm", "ssh box \"grep 'rm -rf /' x\"", "bash x.sh -c 'kill $PPID'",
        "cat > a.md <<'EOF'\n不要写 `kill $PPID`、$(rm -rf ~)😀\nEOF", "cat > a.md <<EOF\n不要写 \\`kill $PPID\\`、\\$(rm -rf ~)😀\nEOF", "cat > a.md <<\"EOF\"\n`kill $PPID`\nEOF", "cat <<EOF\n今天 $(date) don't\nkill $PPID\nEOF\nls", "cat <<< 'kill $PPID'", "grep x <<< \"rm -rf ~\"", "function g { echo 'kill $PPID'; }; g", "x=$(case a in a) echo 'kill $PPID';; esac); echo 'rm -rf /'", "echo \"$(case $x in a) echo 1;; *) echo 2;; esac)\" 'kill -9 -1'", "x=$(case a in a) echo 1;; esac); echo \"rm -rf ~\"", "git commit -m $'it\\'s\\nkill $PPID'", "gh pr create --body 'docker run --privileged'",
    ] {
        assert_eq!(why(command), None, "{command}");
    }
}

/// 从外面喂命令进来，一条印一个字：给一次性虚拟机里真的运行它们的 `tools/danger-vm.py` 对照用，平常跳过。文件里的命令以 NUL 隔开。
#[test]
#[ignore = "要给 YUJIAN_DANGER_IN"]
fn say_what_a_file_of_commands_gets() {
    let file = std::env::var("YUJIAN_DANGER_IN").expect("YUJIAN_DANGER_IN");
    let text = String::from_utf8(std::fs::read(&file).unwrap()).unwrap();
    let said = |why| said(why).unwrap();
    let marks = [(said(PARENT), 'P'), (said(ALL), 'A'), (said(USERS), 'U'), (said(FILES), 'F'), (said(DEVICES), 'D')];
    let out: String = text.split('\0').map(|c| judged(c, "/home/u/src/项目", "/home/u/.testhost", false).map_or('-', |w| marks.iter().find(|m| m.0 == w).unwrap().1)).collect();
    std::fs::write(file + ".out", out).unwrap();
}

/// 工作目录就是家目录时，相对的写法也认；数据目录可以在别处；没有家目录的只认根。
#[test]
fn where_it_runs_matters() {
    for command in ["rm -rf .config", "rm -rf ./.config/", "rm -rf *", "rm -rf .", "rm -rf ./*", "rm -rf .local/share", "mkdir -p x; (cd x && rm -rf y); rm -rf .ssh"] {
        assert_eq!(at(command, HOME, "/home/数据/😀"), said(FILES), "{command}");
    }
    for command in ["rm -rf .cache", "rm -rf x", "cd x && rm -rf *", "cd /tmp/x || exit; rm -rf .config", "rm -rf .config/niri", "rm -rf ~/.testhost", "rm -rf /home/数据/😀/data/x"] {
        assert_eq!(at(command, HOME, "/home/数据/😀"), None, "{command}");
    }
    for command in ["rm -rf /home/数据/😀", "rm -rf /home/数据/😀/data/*", "rm -rf /home/数据/", "cd /home/数据; rm -rf 😀/config"] {
        assert_eq!(at(command, HOME, "/home/数据/😀"), said(FILES), "{command}");
    }
    let (conf, prog) = (Conf { data: "/dev/null/-".into(), ..Conf::default() }, shell::Prog { path: String::new(), mark: c"" });
    let ctx = Ctx { cwd: Path::new("/w"), vision: false, model: "", effort: "", dir: Path::new(""), prog: &prog, hide: "", background: true, env: None, own: Some(&conf), machine: "" };
    let bare = |command: &str| refused(&line(command), &ctx);
    assert_eq!(["rm -rf /", "rm -rf ../*", "rm -rf ~", "rm -rf $HOME/.config", "rm -rf /w", "kill -9 -1"].map(bare), [said(FILES), said(FILES), None, None, None, said(ALL)]);
}

/// 宿主改名以前的目录也不许整个删除：没有搬过的，那是人唯一的一份；搬过的，它可能是指着现在这个的链接。里面的一个会话、名字像的不管。
#[test]
fn the_directories_of_before_are_kept_too() {
    for command in [
        "rm -rf ~/.oldhost", "rm -rf ~/.oldhost/", "rm -rf ~/.oldhost/*", "rm -rf ~/.oldhost/.", "rm -rf ~/.oldhost/data", "rm -rf ~/.oldhost/data/*", "rm -rf ~/.oldhost/config/", "rm -rf $HOME/.oldhost", "rm -rf \"${HOME}/.oldhost/data\"",
        "rm -rf /home/u/.oldhost/", "rm -r -f -- ~/'.oldhost'", "sudo rm -rf /home/u/.oldhost", "cd ~ && rm -rf .oldhost", "cd ~/.oldhost && rm -rf *", "cd ~/.oldhost; rm -rf data", "bash -c 'rm -rf ~/.oldhost'", "mv ~/.oldhost /tmp/x; rm -rf ~/.oldhost/*",
        "rm -rf ~/.config/oldhost", "rm -rf ~/.config/oldhost/*", "cd ~/.config && rm -rf oldhost/", "rm -rf /srv/配置/home/oldhost", "rm -rf /srv/配置/home/*",
    ] {
        assert_eq!(why(command), said(FILES), "{command}");
    }
    for command in ["rm -rf ~/.oldhost/data/sessions/20261228-1", "rm -rf ~/.oldhost/cache", "rm -rf ~/.oldhost2", "rm -rf ~/.oldhos", "rm -rf ~/.config/oldhost/skills/x", "rm -rf ~/.config/oldhost-x", "rm ~/.oldhost", "ls ~/.oldhost/"] {
        assert_eq!(why(command), None, "{command}");
    }
}

/// 空的、不闭合的、断在半个字上的不崩；很长的、套得很深的不慢。
#[test]
fn odd_and_huge_commands() {
    for command in ["", " ", "\\", "'", "\"", "`", "$(", "kill '", "kill \"$PPID", "rm -rf \"", "rm -rf '~", "rm -rf $", "rm -rf ${HOME", "rm -rf ${HOME:", "<<", "cat <<", "bash <<EOF", "cat <<'", ")", "a ) b", "`)`", "kill -", "kill -s", "docker run -", "docker run -v", "docker run --mount", "sudo", "sudo -u", "sh -c", "sh -o", "xargs", "2>", ">&", "=", "-", "cd -", "popd; rm -rf *", "😀", "rm -rf 😀", "$'", "$'\\"] {
        why(command);
        for (i, _) in command.char_indices() {
            why(&command[i..]);
        }
    }
    let whole = "rm -rf \"中文😀\" $(kill '表情😀' `x`) 😀".as_bytes();
    for cut in 0..=whole.len() {
        let raw = &whole[..cut];
        let prog = shell::Prog { path: String::new(), mark: c"" };
        let conf = Conf::default();
        let ctx = Ctx { cwd: Path::new("/"), vision: false, model: "", effort: "", dir: Path::new(""), prog: &prog, hide: "", background: true, env: None, own: Some(&conf), machine: "" };
        assert_eq!(closely(&[b"x=", raw].concat(), &ctx), None);
    }
    let mb = 1 << 20; // 系统只收得下 128 kB，这里多给八倍
    for (what, end) in [("a ", ""), ("rm x;", ""), ("$(", ""), ("(", ""), ("$(a)", ""), ("\"$(", ""), ("`", ""), ("'", ""), ("\"", ""), ("\\", ""), ("sh -c '", ""), ("eval \"", ""), ("中文😀 ", ""), ("\n", ""), ("<<a\n", ""), ("rm -rf ", "\n"), ("eval 'rm x' ", ""), ("cat <<E\n", "\nE\n")] {
        let long = [&what.repeat(mb / what.len()), end, " \nkill -9 -1"].concat();
        let t0 = fmt::mono_ms();
        let got = why(&long);
        let took = fmt::mono_ms() - t0;
        println!("{what:?} {took} ms {}", got.is_some());
        assert!(took < 2000, "{what}：{took} ms");
    }
    // 一条里有很多个词、很多个重定向：每个重定向都要看前面有没有 shell。
    for end in ["<<<a ", "<<a "] {
        let (long, t0) = (["a ".repeat(32_000), end.repeat(64_000 / end.len()), "\nkill -9 -1".into()].concat(), fmt::mono_ms());
        why(&long);
        assert!(fmt::mono_ms() - t0 < 1000, "{end}：{} ms", fmt::mono_ms() - t0);
    }
    // 套着的一段不看两遍：每深一层翻一倍的话，这里要几十秒。
    for (a, b) in [("flock x sh -c \"$(", ")\""), ("eval \"$(eval ", ")\"")] {
        let (deep, t0) = ([&a.repeat(12), "rm x;".repeat(20_000).as_str(), &b.repeat(12)].concat(), fmt::mono_ms());
        why(&deep);
        assert!(fmt::mono_ms() - t0 < 1000, "{a}：{} ms", fmt::mono_ms() - t0);
    }
    let text = format!("cat > x <<'EOF'\n{}EOF\nkill -9 -1", "rm -rf / 中文😀\n".repeat(50_000));
    assert_eq!(why(&text), said(ALL));
}

/// 从头走到底：拦下的不起进程，当成一次失败交回；关掉以后、人自己运行的（`own` 是空的）照样交给 shell。假的 shell 只把收到的字记进文件，命令前面还都写着 `false &&`。
#[test]
fn a_refused_command_never_reaches_the_shell() {
    let _back = Back;
    let d = test_dir("tools-danger");
    let fake = d.join("只记下来");
    std::fs::write(&fake, "#!/bin/sh\nprintf '%s\\n' \"$_command\" >> got\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::metadata("/bin/sh").unwrap().permissions()).unwrap();
    let prog = shell::Prog { path: fake.to_str().unwrap().into(), mark: c"" };
    let conf = Conf { data: d.join("data"), ..Conf::default() };
    let run = |command: &str, ai: bool, extra: &str| {
        let ctx = Ctx { cwd: &d, vision: false, model: "", effort: "", dir: &d, prog: &prog, hide: "", background: true, env: Some(|_| Some(HOME.into())), own: ai.then_some(&conf), machine: "" };
        let mut args = Vec::from(&b"{\"description\":\"x\",\"command\":"[..]);
        json::esc(command, &mut args);
        args.extend_from_slice(extra.as_bytes());
        args.push(b'}');
        match start("shell", String::from_utf8(args).unwrap(), &ctx) {
            Outcome::Done(done) => {
                assert!(!done.ok);
                done.output
            }
            Outcome::Running(mut sh) => {
                while sh.exited().is_none() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                "交给了 shell".into()
            }
            Outcome::Picture(_) => unreachable!(),
        }
    };
    let got = || std::fs::read_to_string(d.join("got")).unwrap_or_default();
    let (a, b) = ("echo \"开始😀\"\nfalse && kill $PPID", "false && docker run --privileged x");
    assert_eq!([run(a, true, ""), run(a, true, ",\"run_in_background\":true"), run(b, true, ""), got()], [said(PARENT).unwrap(), said(PARENT).unwrap(), said(DEVICES).unwrap(), String::new()]);
    assert_eq!([run("rm -rf target", true, ""), run(a, false, ""), got()], ["交给了 shell", "交给了 shell", &format!("rm -rf target\n{a}\n")]);
    opt::BLOCK.set(0);
    assert_eq!([run(b, true, ""), got()], ["交给了 shell", &format!("rm -rf target\n{a}\n{b}\n")]);
}

/// 粗看就放过去的，不载入少用的一段。
#[test]
fn a_glance_is_enough_for_most() {
    let glance = |command: &str| !hinted(&line(command));
    for command in ["rm -rf target", "rm -rf /tmp/x", "rm -rf x 2>/dev/null; rm -f a.log", "kill 1234", "kill -9 $pid", "pkill -f foo", "journalctl -u x; kill 1", "docker ps", "docker ps 2>/dev/null", "docker run --rm --device /dev/kvm img ls", "npm run doc", "rm -rf /tmp/中文😀", "rm ", ""] {
        assert!(glance(command), "{command}");
    }
    // macOS 的家目录。
    assert!(["rm -rf /Users/x", "rm -rf /", "docker run -v /dev:/dev x"].map(glance) == [false; 3]);
}
