# macOS 上录的真用清单

`bench/macos_order.py real` 排 macOS 发行版的函数先后时用（同 `tools/profiles/real/` 那几份 Linux 上录的一起用）。Linux 的排函数（`tools/layout.py`）只读 `real/`、`blocks/`，不读这里。

## 怎么录的（2026-12-08，帮手一百六十三；MC-2 在伪终端里录，MC-3 换成 Terminal.app 的真窗口重录）

- 机器：Mac Studio（M4 Max，macOS 26.6），借来的。程序是主线 `f7f61133` 的源码，同发行的编法（fat LTO、`opt-level = "s"`、标准库跟着重编），另加函数入口的标记：`RUSTFLAGS` 带 `-Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=1 -Cllvm-args=-sanitizer-coverage-inline-bool-flag -Cllvm-args=-sanitizer-coverage-pc-table`，再链一个小回调（每 20 毫秒扫一遍标记，记下每个函数头一次执行到的时刻，收到 `SIGUSR1` 或者退出时写出来）。不动系统设置、不用调试器。
- 终端：Terminal.app 2.15 的真窗口（出厂的「基本」描述文件，80×24），用 `open -a Terminal` 开的新窗口。窗口里跑一个小量具：被测程序起在它开的伪终端里，程序的输出原样上真窗口（只去掉 OSC 52，免得改真的剪贴板），Terminal.app 自己的回话（颜色、DA1、窗口像素）原样回给程序，窗口改大小时跟着改。按键由量具写进程序的标准输入（没有辅助功能权限，没用 System Events）；鼠标是 SGR 报告的字节（同 Terminal.app 开了 1006 时发的），不是真鼠标。
  在真窗口里核对过：`TERM=xterm-256color`、`TERM_PROGRAM=Apple_Terminal`、`COLORTERM=truecolor`；DA1 答 `CSI ? 1 ; 2 c`；OSC 4、10、11 都答（四位十六进制、BEL 结尾）；不答 kitty 键盘协议、不答 DECRQM、开了焦点回报（1004）也不报；窗口大小连像素一起报（一格 7×14）；`CSI 8 ; 行 ; 列 t` 能改窗口大小。
- 模型：真模型，供应商走 HTTPS（本机的 TLS 转发，连局域网的中转），配置照平常的写法：出厂的模型目录、一家 HTTPS 供应商。剪贴板是假的（`PATH` 最前面的 `osascript` 交一张 800×600 的图）。

| 文件 | 怎么录的 | 函数个数 |
|---|---|---:|
| `Mac-起来.txt` | 用过的数据目录，起来 4 秒（对话进程） | 991 |
| `Mac-说一句.txt` | 再说「用一条 shell 命令查一下你自己这个 litemiyu 进程（父进程）现在占多少内存和 CPU，用表格告诉我。」（这一句 3 次请求） | 4080 |
| `Mac-走完.txt` | 再开 `/model`、开关 `/config`、Ctrl+V 贴图、`/sessions`，窗口改成 100×30 再改回、滚轮、点一下、拖选（松开即复制），说「新建 todo.md、写三行、改第二行」（3 次请求），再说一句带表格和代码块的长回答（1 次请求） | 5255 |
| `Mac-头一次-起来.txt` | 全新的数据目录（有配置、没有用过的记录）头一次起来 8 秒 | 1131 |
| `Mac-钥匙串-起来.txt` | 不设 `SSL_CERT_FILE`，起来 6 秒（读钥匙串那一路，对话进程这一头；没碰钥匙串条目） | 1051 |
| `Mac-钥匙串子进程.txt` | 同上，读钥匙串的子进程（`litemiyu __litemiyu_keychain`） | 123 |
| `Mac-设置页子进程.txt` | 开 `/config` 时起的设置页子进程 | 1374 |

格式：开头两行 `#` 是说明；之后一行一个 `nm -C` 解开的名字（去掉 LLVM 给局部符号加的 ` (.123)`、`.llvm.123`），照头一次执行到的先后。带标记的那一份内联得和发行版不完全一样，名字在发行版里认得出约 55%～60%（认不出的多半是在发行版里内联掉了）。

## 录不到的

- 苹果链接器抽出来的公共片段（`OUTLINED_FUNCTION_<n>`）没有标记，录不到；`macos_order.py real` 照反汇编把它们跟在调它们的函数后面。
- 真鼠标、真按键的时序：鼠标和按键是量具照 Terminal.app 的样子写的字节。
- 别的终端（iTerm2 等）回话不一样的那几路，例如答 kitty 键盘协议的终端。
- 只有带标记的那一份才内联掉、或者只有发行版才内联掉的函数，两边名字对不上。

## 怎么重录

在 Mac 上：照上面的 `RUSTFLAGS` 编一份（`CARGO_UNSTABLE_BUILD_STD=std,panic_abort`、`CARGO_UNSTABLE_BUILD_STD_FEATURES=optimize_for_size`、`CARGO_PROFILE_RELEASE_STRIP=false`，另设一个 `CARGO_TARGET_DIR`），带回调跑同样的几段，把每个进程写出来的地址照这一份的 `nm -n` 换成解开的名字。回调和驱动的脚本记在开发记录里（2026-12-08 MC-2、MC-3），不在这个仓库里。在真窗口里录要在 Mac 的桌面上开 Terminal.app 窗口：先确认没有人在用那台机器。
