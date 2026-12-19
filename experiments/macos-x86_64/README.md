# 在 Intel 芯片的 Mac 上编 LiteMiyu（研究记录，不发布）

> 2026-12 做的可行性研究，留在仓库里作为记录。LiteMiyu 不为 Intel 芯片的 Mac 出发行包（2026-12-19 项目主人定）：用 Intel Mac
> 的，照下面的做法从源码编译。

## 结论

- **直接编就能用，源码不用改**：`x86_64-apple-darwin` 是 Rust 的 Tier 1 目标，`cargo build --release -p lm2` 一次过；
  程序只链接系统自带的 `libiconv`、`libSystem`（同 Apple 芯片的发行包）。
- 测试都过了（下面的「测试结果」）。
- **只在 Rosetta 2 下验证过**，没有在真的 Intel Mac 上跑过：功能和测试的结论可信，内存占用的数字不代表真机。

研究时用的源码是 `a7af767`（2026.12.3），工具链是仓库钉的 `nightly-2026-10-25`（rustc 1.101.0）；机器是一台 Apple 芯片的
Mac（M4 Max，macOS 26.6），Intel 的程序经 Rosetta 2 运行。

## 怎么编

在 Intel Mac 上就是[安装说明里「从源码编译」](../../docs/zh/guide/install.md#从源码编译)那几步，要 Xcode 的命令行工具（C 编译器）和 `rustup`：

```sh
git clone https://github.com/miyu-agent/litemiyu
cd litemiyu
cargo build --release -p lm2          # rustup 照 rust-toolchain.toml 自己装好钉的 nightly
install -m 755 target/release/litemiyu ~/.local/bin/litemiyu
```

在 Apple 芯片的 Mac 上给 Intel Mac 编（交叉编译，研究时就是这样编的）：

```sh
rustup target add x86_64-apple-darwin
cargo build --release -p lm2 --target x86_64-apple-darwin
# 成品：target/x86_64-apple-darwin/release/litemiyu
```

这样编的没有排函数（发行包照仓库里录好的清单 `bench/macos-order.txt` 排，见 `bench/macos/README.md`），也带着符号；
`strip` 一下就是下表里去了符号的大小。排不排只影响起来时读进内存的页数，功能一样。

## 测试结果

都在 Rosetta 2 下：

| 项目 | Intel（`x86_64-apple-darwin`，Rosetta 2） | 对照：Apple 芯片（同一台机器原生） |
|---|---|---|
| 程序大小（`cargo build --release`，带符号 / 去了符号） | 7 287 312 / 6 060 936 字节 | 6 624 480 / 5 285 304 字节 |
| 依赖的库（`otool -L`） | `libiconv`、`libSystem` | 同左 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 过 | — |
| `bench/smoke.py`（伪终端里起来、说一句、退出） | 过 | — |
| 全仓测试（照 `ci.yml` 的 macOS 一项，跳过读 `/proc` 的两组） | 端到端 862 过 4 红，其余全过 | 端到端 865 过 1 红，其余全过 |
| 闲 5 秒用的 CPU | 0 | 0 |
| 空闲时的 `phys_footprint` | 2 565 KB | 1 424 KB |

- 红的 5 条（`attach` 两条、`attach_big` 一条、`shellhook::real_reports::zsh…`、`agents_scroll` 一条）是两种程序同时跑整套测试、
  机器忙时的时机问题：两种程序各单独重跑 3 遍，全过。
- Rosetta 下的内存占用偏高不说明真机也这样：Rosetta 的程序是 4 kB 一页（Apple 芯片原生是 16 kB），另有翻译的开销；
  也没有排函数。真机上的数字没有量过。

## 要出发行包的话还要改什么（没做）

Rust 源码里没有写死 Apple 芯片的地方；写死的都在发版那一层：

- `xtask/src/build.rs`：`RELEASES`、`host_release`（现在 macOS x86_64 交回 `None`）、`is_macos`（只认 `aarch64-apple-darwin`）；
- `xtask/src/packaging.rs` 的 `PLATFORMS`（npm 的平台包，新包名要先在 npm 上配可信发布方）；
- `packaging/homebrew/litemiyu.rb.in`（`depends_on arch: :arm64`）；
- `install.sh`：Darwin 上 `uname -m` 是 `x86_64` 的现在拒绝、指到从源码编译（Rosetta 下的转去装 Apple 芯片那一份）；
- `.github/workflows/release.yml`、`npm.yml`，`tools/release-verify.sh`、`tools/release-notes.py`、`tools/install-test.sh`，安装文档。

平台本身的期限（2026-12 查的公开资料）：macOS 27 不再支持 Intel；Homebrew 7.0（2026-09）起 Intel Mac 降为最低一档支持，
2027-09 起不再能用；GitHub Actions 的 Intel 构建机 `macos-15-intel` 到 2027-08、`macos-26-intel` 到 2028-07，之后没有了。
