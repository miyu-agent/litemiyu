#!/usr/bin/env python3
"""从发布的压缩包出系统包，填各个软件源的模板。不重新编译：包里的文件就是压缩包里的，一个字节不差。

  tools/pkg.py pack <压缩包> <deb|rpm|pacman> <输出目录>    出一个包，再解开核对一遍
  tools/pkg.py fill <版本> <SHA256SUMS> <输出目录> [<放压缩包的目录>]
      填 packaging/ 里的模板：aur/ 里的 mi-agent-bin 和只依赖它的 mi-agent、homebrew/ 里的 mi-agent.rb 和 formula_renames.json；写了压缩包的目录时，另出 npm 的四个包（npm/ 下每个一个目录）
  tools/pkg.py names <版本>    一次发布该有哪些文件，一行一个，不算 SHA256SUMS

布局：三个程序在 /usr/bin，旧的命令 litemiyu 是指到 mi 的链接，联网的脚本在 /usr/share/mi-agent/tools/web（程序从自己的位置找 ../share/mi-agent/tools），
三份许可在 /usr/share/licenses/<包名>（deb 照 Debian 的习惯在 /usr/share/doc/mi-agent）。没有依赖：程序是静态链接的。
2026.12.3 及以前的包叫 litemiyu，装新的时候换掉它：写在 ties 里。
预发布的 2026.12.4-rc.1，deb、rpm 里写 2026.12.4~rc.1，pacman、AUR 写 2026.12.4rc1，都排在 2026.12.4 前面。文件名里 deb、rpm 照原来的写：
GitHub 会把文件名里的 ~ 换成点。
同一个压缩包出的包每次都一样，时刻照 SOURCE_DATE_EPOCH，没有写的是 0。
要的程序：deb 是 dpkg-deb，rpm 是 rpmbuild、rpm、bsdtar，pacman 是 bsdtar、zstd。"""
import gzip, hashlib, os, re, shutil, stat, subprocess, sys, tarfile, tempfile, time

os.environ["LC_ALL"] = "C"     # 叫的别的程序印的字、排的先后，到哪台机器上都一样

TOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
NAME, TITLE, URL = "mi-agent", "mi", "https://github.com/miyu-agent/mi"
WAS = "litemiyu"     # 以前的包名、命令
PACMAN = NAME + "-bin"     # 和 AUR 上的同名：装过发行页那一个的人，AUR 助手照样更新得了
SUMMARY = "Extremely lightweight yet user-friendly TUI agent harness for everyday work"
ABOUT = ["mi is an AI agent for the terminal, formerly named LiteMiyu. Its programs are", "fully static and need no shared libraries. It doubles as a fallback when Miyu", "cannot start (mi --rescue)."]
# 压缩包名里的处理器：deb、rpm、pacman 各自怎样写。
ARCH = {"x86_64": ("amd64", "x86_64", "x86_64"), "aarch64": ("arm64", "aarch64", "aarch64"),
        "loongarch64": ("loong64", "loongarch64", "loong64"), "riscv64": ("riscv64", "riscv64", "riscv64")}
KINDS = ("deb", "rpm", "pacman")
OTHERS = ("macos-aarch64", "android-aarch64", "android-x86_64")     # 只有压缩包的平台
PROGRAMS = ("mi", "mi-config", "mi-mcp")
LINK = {WAS: (b"mi", 0o120777)}     # 链接的内容是它指到哪里，权限里带着“是链接”
LICENSES = ("LICENSE", "THIRD-PARTY-LICENSES.txt", "core/LICENSE")
WEB = "tools/web"
# npm 的平台包：压缩包名里的平台、Node.js 的叫法。多一个平台要先在 npm 上建好那个包，才发得出去。
NODE = (("linux-x86_64", "linux", "x64"), ("linux-aarch64", "linux", "arm64"), ("macos-aarch64", "darwin", "arm64"))


def die(why):
    sys.exit(f"pkg.py：{why}")


def run(*cmd, **more):
    try:
        return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **more).stdout
    except FileNotFoundError:
        die(f"要有 {cmd[0]}")
    except subprocess.CalledProcessError as e:
        die(f"{cmd[0]} 失败：{e.stdout.decode('utf-8', 'replace').strip()}")


def read(*path):
    with open(os.path.join(*path), "rb") as f:
        return f.read()


def write(path, data, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    if stat.S_ISLNK(mode):
        return os.symlink(data, path)
    with open(path, "wb") as f:
        f.write(data)
    os.chmod(path, mode)


def version(v):
    if not re.fullmatch(r"[1-9]\d{3}\.([1-9]|1[0-2])\.(0|[1-9]\d*)(-rc\.(0|[1-9]\d*))?", v):
        die(f"版本 {v} 应当是 年.月.序号，例如 2026.12.4，预发布的是 2026.12.4-rc.1")
    return v


def written(v, kind):
    return v.replace("-rc.", "rc" if kind == "pacman" else "~rc.")


def file_name(v, arch, kind):
    deb, rpm, pac = ARCH[arch]
    return {"deb": f"{NAME}_{v}-1_{deb}.deb", "rpm": f"{NAME}-{v}-1.{rpm}.rpm", "pacman": f"{PACMAN}-{written(v, kind)}-1-{pac}.pkg.tar.zst"}[kind]


def names(v):
    every = [f"{NAME}-{v}-{p}.tar.gz" for p in (*(f"linux-{a}" for a in ARCH), *OTHERS)]
    return sorted(every + [file_name(v, a, k) for a in ARCH for k in KINDS])


def said(key):
    """许可证的名字照 Cargo.toml，维护者照 PKGBUILD：各只写在一处。"""
    at, how = {"license": ("Cargo.toml", r'(?m)^license = "(.+)"$'), "maintainer": ("packaging/aur/mi-agent-bin/PKGBUILD.in", r"\A# Maintainer: (.+)")}[key]
    return re.search(how, read(TOP, at).decode())[1]


def unpack(archive):
    """解出一个发布的压缩包：版本、平台、{里面的位置: (内容, 权限)}。里面不多不少正好是该有的那些。"""
    m = re.fullmatch(NAME + r"-(.+?)-(linux|macos|android)-(\w+)\.tar\.gz", os.path.basename(archive)) or die(f"{archive} 不是发布的压缩包的名字")
    v, platform = version(m[1]), f"{m[2]}-{m[3]}"
    top, got = f"{NAME}-{v}-{platform}/", {}
    with tarfile.open(archive) as tar:
        for t in tar:
            if t.isfile():
                got[t.name] = tar.extractfile(t).read(), t.mode
            elif t.issym():
                got[t.name] = t.linkname.encode(), 0o120777
    want = {top + p: 0o755 for p in (*PROGRAMS, WEB)} | {top + p: 0o644 for p in LICENSES} | {top + p: mode for p, (_, mode) in LINK.items()}
    if {n: mode for n, (_, mode) in got.items()} != want or any(got[top + p] != to for p, to in LINK.items()):
        die(f"{archive} 里的文件或者权限和该有的不一样：{sorted(set(got) ^ set(want)) or '权限'}")
    return v, platform, {n[len(top):]: b for n, b in got.items()}


def layout(kind, v, when, files):
    """包里的文件：{位置: (内容, 权限)}。"""
    to = {f"usr/bin/{p}": files[p] for p in (*PROGRAMS, *LINK)} | {f"usr/share/{NAME}/{WEB}": files[WEB]}
    if kind != "deb":
        return to | {f"usr/share/licenses/{PACMAN if kind == 'pacman' else NAME}/{p}": files[p] for p in LICENSES}
    doc = f"usr/share/doc/{NAME}/"
    terms = (f"{TITLE}\nUpstream: {URL}\nLicense: {said('license')}\n\nIts core, the yujian library, is licensed under MPL-2.0, see /{doc}core/LICENSE.\n"
             f"The third-party code in the programs and its licenses are listed in /{doc}THIRD-PARTY-LICENSES.txt.\nThe full text of the license of {TITLE} follows.\n\n")
    news = (f"{NAME} ({written(v, kind)}-1) unstable; urgency=medium\n\n  * {TITLE} {v}, repackaged from the release archive.\n\n"
            f" -- {said('maintainer')}  {time.strftime('%a, %d %b %Y %H:%M:%S +0000', time.gmtime(when))}\n")
    return to | {doc + "copyright": (terms.encode() + files["LICENSE"][0], 0o644), doc + "changelog.Debian.gz": (gzip.compress(news.encode(), 9, mtime=0), 0o644),
                 doc + "THIRD-PARTY-LICENSES.txt": files["THIRD-PARTY-LICENSES.txt"], doc + "core/LICENSE": files["core/LICENSE"]}


def above(files):
    """这些文件上面的每一级目录。"""
    return sorted({"/".join(p.split("/")[:i]) for p in files for i in range(1, p.count("/") + 1)})


def tree(root, files, when):
    for p, (data, mode) in files.items():
        write(os.path.join(root, p), data, mode)
    still(root, when)


def still(root, when):
    for at, dirs, fs in os.walk(root, topdown=False):
        for f in fs:
            os.utime(os.path.join(at, f), (when, when), follow_symlinks=False)
        os.chmod(at, 0o755)
        os.utime(at, (when, when))


def ties(kind, v):
    """和别的包的关系：换掉以前的包，它的名字照样算数。Arch 的 python-model-index、Debian 的 libxgks-dev 也有 /usr/bin/mi，写明不能同时装：
    pacman 问过人才换，dpkg 直接拒绝，两边都不动。AUR 上占名字的 mi-agent 2026.12.3 也自己带着它。rpm 看到同一个文件自己就拒绝，不用写。"""
    now = written(v, kind)
    return {"deb": [("Provides", f"{WAS} (= {now}-1)"), ("Conflicts", f"{WAS}, libxgks-dev"), ("Replaces", WAS)],
            "rpm": [("Provides", f"{WAS} = {now}-1"), ("Obsoletes", f"{WAS} < {now}-1")],
            "pacman": [("provides", f"{NAME}={now}"), ("provides", f"{WAS}={now}"), ("conflict", WAS), ("conflict", f"{NAME}<2026.12.4"), ("conflict", "python-model-index"), ("replaces", WAS), ("replaces", f"{WAS}-bin")]}[kind]


def deb(work, out, v, arch, when, files):
    root = os.path.join(work, "deb")
    size = sum(-(-len(d) // 1024) for d, _ in files.values()) + len(above(files))
    control = (f"Package: {NAME}\nVersion: {written(v, 'deb')}-1\nArchitecture: {ARCH[arch][0]}\nMaintainer: {said('maintainer')}\nInstalled-Size: {size}\nSection: devel\n"
               f"Priority: optional\nHomepage: {URL}\n" + "".join(f"{k}: {to}\n" for k, to in ties("deb", v)) + f"Description: {SUMMARY}\n" + "".join(f" {l}\n" for l in ABOUT))
    sums = "".join(f"{hashlib.md5(d).hexdigest()}  {p}\n" for p, (d, mode) in sorted(files.items()) if not stat.S_ISLNK(mode))
    tree(root, files | {"DEBIAN/control": (control.encode(), 0o644), "DEBIAN/md5sums": (sums.encode(), 0o644)}, when)
    run("dpkg-deb", "--root-owner-group", "-Zxz", "--threads-max=1", "--build", root, out, env={**os.environ, "SOURCE_DATE_EPOCH": str(when)})


def rpm(work, out, v, arch, when, files):
    root, top, spec = os.path.join(work, "files"), os.path.join(work, "rpm"), os.path.join(work, "spec")
    tree(root, files, when)
    ours = [d for d in above(files) if re.match(rf"usr/share/(licenses/)?{NAME}(/|$)", d)]     # 上面的几级归系统的包
    text = ("%global debug_package %{nil}\n%global __os_install_post %{nil}\n%global _build_id_links none\n"
            f"Name: {NAME}\nVersion: {written(v, 'rpm')}\nRelease: 1\nSummary: {SUMMARY}\nLicense: {said('license')}\nURL: {URL}\nAutoReqProv: no\n"
            + "".join(f"{k}: {to}\n" for k, to in ties("rpm", v)) +
            "\n%description\n" + "\n".join(ABOUT) + f"\n\n%install\ncp -a {root}/. %{{buildroot}}/\n\n%files\n%defattr(-,root,root,-)\n"
            + "".join(f"%dir %attr(0755,root,root) /{d}\n" for d in ours)
            + "".join(f"{'%license ' if '/licenses/' in p else ''}{'' if stat.S_ISLNK(mode) else f'%attr({mode:04o},root,root) '}/{p}\n" for p, (_, mode) in sorted(files.items()))
            + f"\n%changelog\n* {time.strftime('%a %b %d %Y', time.gmtime(when))} {said('maintainer')} - {written(v, 'rpm')}-1\n- {TITLE} {v}, repackaged from the release archive.\n")
    write(spec, text.encode())
    # rpm 6 默认打第 6 版格式的包，旧的发行版装不了，所以写明第 4 版。
    define = {"_topdir": top, "_buildhost": "reproducible", "use_source_date_epoch_as_buildtime": "1", "clamp_mtime_to_source_date_epoch": "1", "source_date_epoch_from_changelog": "0",
              "_binary_payload": "w9.xzdio", "_binary_filedigest_algorithm": "8", "_rpmformat": "4"}
    run("rpmbuild", "-bb", "--target", ARCH[arch][1], *(x for k, w in define.items() for x in ("--define", f"{k} {w}")), spec,
        env={**os.environ, "SOURCE_DATE_EPOCH": str(when)})
    [(at, [built])] = [(at, fs) for at, _, fs in os.walk(os.path.join(top, "RPMS")) if fs]
    shutil.copyfile(os.path.join(at, built), out)


def pacman(work, out, v, arch, when, files):
    """makepkg 只有 Arch 上有，所以照它的格式自己打。"""
    root, tar = os.path.join(work, "pacman"), os.path.join(work, "tar")
    size = sum(len(d) for d, _ in files.values())
    said_so = re.search(r"(?m)^pkgdesc='(.+)'$", read(TOP, "packaging/aur/mi-agent-bin/PKGBUILD.in").decode())[1]
    info = (f"pkgname = {PACMAN}\npkgbase = {PACMAN}\nxdata = pkgtype=pkg\npkgver = {written(v, 'pacman')}-1\npkgdesc = {said_so}\nurl = {URL}\nbuilddate = {when}\n"
            f"packager = {said('maintainer')}\nsize = {size}\narch = {ARCH[arch][2]}\nlicense = {said('license')}\n" + "".join(f"{k} = {to}\n" for k, to in ties("pacman", v)))
    tree(root, files | {".PKGINFO": (info.encode(), 0o644)}, when)
    flags = "--uid 0 --gid 0 --uname root --gname root --no-xattrs --no-acls --no-fflags".split()
    inside = sorted([".PKGINFO", *above(files), *files])
    run("bsdtar", "-cnf", tar, "--format=mtree", "--options=!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link", *flags, *inside, cwd=root)
    write(os.path.join(root, ".MTREE"), gzip.compress(read(tar), 9, mtime=0))
    still(root, when)
    run("bsdtar", "-cnf", tar, *flags, *sorted([".MTREE", *inside]), cwd=root)
    run("zstd", "-q", "-19", "-T1", "-f", tar, "-o", out)


def check(work, package, kind, v, arch, files):
    """用这一种包自己的工具读出来核对：名字、版本、处理器，没有依赖，和别的包的关系，文件不多不少，内容、权限、属主都对。"""
    root, bad = os.path.join(work, "check"), []
    os.mkdir(root)
    want = [PACMAN if kind == "pacman" else NAME, written(v, kind) + "-1", ARCH[arch][KINDS.index(kind)]]
    if kind == "deb":
        run("dpkg-deb", "-x", package, root)
        fields = dict(l.split(": ", 1) for l in run("dpkg-deb", "-f", package).decode().splitlines() if ": " in l and l[0] != " ")
        got = [fields.get(k) for k in ("Package", "Version", "Architecture")]
        needs = [k for k in ("Depends", "Pre-Depends", "Recommends", "Breaks") if k in fields]
        tied = [(k, fields[k]) for k in ("Provides", "Conflicts", "Replaces") if k in fields]
        owners = {l.split()[1] for l in run("dpkg-deb", "-c", package).decode().splitlines()}
    elif kind == "rpm":
        run("bsdtar", "-xpf", package, "-C", root)
        rpm = "rpm", "--dbpath", os.path.join(work, "db"), "-qp"     # 系统的数据库可能没有，或者不许写
        got = run(*rpm, "--qf", "%{NAME}\n%{VERSION}-%{RELEASE}\n%{ARCH}\n", package).decode().split()
        needs = [l for l in run(*rpm, "--requires", package).decode().splitlines() if not l.startswith("rpmlib(")]
        tied = [(k, l) for k in ("Provides", "Obsoletes") for l in run(*rpm, f"--{k.lower()}", package).decode().splitlines() if not l.startswith(NAME)]
        owners = set(run(*rpm, "--qf", "[%{FILEUSERNAME}/%{FILEGROUPNAME}\n]", package).decode().split())
    else:
        run("bsdtar", "-xpf", package, "-C", root)
        lines = [tuple(l.split(" = ", 1)) for l in read(root, ".PKGINFO").decode().splitlines()]
        fields = dict(lines)
        got = [fields.get(k) for k in ("pkgname", "pkgver", "arch")]
        needs = [k for k in fields if "depend" in k]
        tied = [(k, to) for k, to in lines if k in ("provides", "conflict", "replaces")]
        owners = {"/".join(l.split()[2:4]) for l in run("bsdtar", "-tvf", package).decode().splitlines()}
        for f in (".PKGINFO", ".MTREE"):
            os.remove(os.path.join(root, f))
    if got != want: bad.append(f"名字、版本、处理器是 {got}，应当是 {want}")
    if needs: bad.append(f"有依赖：{needs}")
    if tied != ties(kind, v): bad.append(f"和别的包的关系是 {tied}")
    if owners != {"root/root"}: bad.append(f"属主是 {owners}")
    inside = {os.path.relpath(os.path.join(at, f), root) for at, _, fs in os.walk(root) for f in fs}
    if inside != set(files): bad.append(f"文件多了或者少了：{sorted(inside ^ set(files))}")
    for p in inside & set(files):
        at = os.path.join(root, p)
        got = (os.readlink(at).encode(), 0o120777) if os.path.islink(at) else (read(at), os.stat(at).st_mode & 0o7777)
        if got != files[p]: bad.append(f"/{p} 的内容或者权限不对")
    if bad: die(f"{os.path.basename(package)}：" + "；".join(bad))


def pack(archive, kind, out):
    v, platform, files = unpack(archive)
    system, arch = platform.split("-", 1)
    if system != "linux" or arch not in ARCH or kind not in KINDS:
        die(f"没有 {platform} 的 {kind} 包")
    when = int(os.environ.get("SOURCE_DATE_EPOCH", 0))
    os.makedirs(out, exist_ok=True)
    to = os.path.join(out, file_name(v, arch, kind))
    with tempfile.TemporaryDirectory(prefix=".pkg.", dir=out) as work:
        work = os.path.abspath(work)
        new, inside = os.path.join(work, os.path.basename(to)), layout(kind, v, when, files)
        {"deb": deb, "rpm": rpm, "pacman": pacman}[kind](work, new, v, arch, when, inside)
        check(work, new, kind, v, arch, inside)
        os.replace(new, to)
    print(f"{hashlib.sha256(read(to)).hexdigest()}  {to}")


def filled(at, values):
    text = re.sub(r"@([A-Z][A-Z0-9_]*)@", lambda m: values.get(m[1], m[0]), read(TOP, "packaging", at).decode())
    left = re.findall(r"@[A-Z][A-Z0-9_]*@", text)
    if left: die(f"packaging/{at} 里还有没填的：{left}")
    return text.encode()


def fill(v, sums, out, archives=None):
    version(v)
    lines = dict(l.replace(" *", "  ").split("  ")[::-1] for l in read(sums).decode().split("\n") if l)
    values = {"VERSION": v, "PKGVER": written(v, "pacman"), "LICENSE": said("license")}
    for platform, _, _ in NODE:
        name = f"{NAME}-{v}-{platform}.tar.gz"
        if not re.fullmatch(r"[0-9a-f]{64}", lines.get(name, "")): die(f"{sums} 里没有 {name}")
        values["SHA256_" + platform.replace("-", "_").upper()] = lines[name]
    ready = {f: (filled(f + ".in", values), 0o644) for f in (f"aur/{NAME}/PKGBUILD", f"aur/{NAME}-bin/PKGBUILD", f"homebrew/{NAME}.rb")}
    ready |= {f: (read(TOP, "packaging", f), 0o644) for f in (f"aur/{NAME}-bin/{NAME}-bin.install", "homebrew/formula_renames.json")}
    if archives:
        own = {"package.json": (filled("npm/main/package.json.in", values), 0o644), "LICENSE": (read(TOP, "LICENSE"), 0o644)}
        own |= {f: (read(TOP, "packaging/npm/main", f), 0o644) for f in ("README.md", "install.js", "lib/platform.js")}
        # npm 的包里不能放链接：旧的命令也是一份启动用的脚本。
        own |= {f"bin/{p}": (read(TOP, "packaging/npm/main/bin/mi"), 0o755) for p in (*PROGRAMS, WAS)}
        ready |= {f"npm/{NAME}/{f}": b for f, b in own.items()}
        for platform, system, cpu in NODE:
            archive = os.path.join(archives, f"{NAME}-{v}-{platform}.tar.gz")
            if hashlib.sha256(read(archive)).hexdigest() != lines[os.path.basename(archive)]: die(f"{archive} 和 {sums} 里的校验和不一样")
            files, own = unpack(archive)[2], values | {"NPM_OS": system, "NPM_CPU": cpu, "PLATFORM": platform}
            mine = {f"bin/{p}": files[p] for p in PROGRAMS} | {f"share/{NAME}/{WEB}": files[WEB]} | {p: files[p] for p in LICENSES}
            mine |= {f: (filled(f"npm/platform/{f}.in", own), 0o644) for f in ("package.json", "README.md")}
            ready |= {f"npm/{NAME}-{system}-{cpu}/{f}": b for f, b in mine.items()}
    for p, (data, mode) in ready.items():
        write(os.path.join(out, p), data, mode)
    print(f"写好了 {len(ready)} 个文件：{out}")


if __name__ == "__main__":
    what, *args = sys.argv[1:] or [""]
    if what == "pack" and len(args) == 3: pack(*args)
    elif what == "fill" and len(args) in (3, 4): fill(*args)
    elif what == "names" and len(args) == 1: print(*names(version(args[0])), sep="\n")
    else: sys.exit(__doc__)
