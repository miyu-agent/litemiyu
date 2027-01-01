#!/bin/bash
# GitHub 的机器上，装编一个目标要用的：tools/ci-setup.sh <目标>。ci.yml、release.yml 用。
# 工具链照 rust-toolchain.toml；交叉编另要 clang 和那个目标的 musl；经模拟器运行一次要 qemu-user；Android 要 NDK。
set -euo pipefail
target=$1 ndk=30.0.16248370
cd "$(dirname "$0")/.."
rustup toolchain install
rustup target add "$target"
case $target in *-apple-darwin) gtar --version | head -n 1; exit ;; esac
sudo apt-get update
sudo apt-get install -y --no-install-recommends clang qemu-user
case $target in *-android)
    "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --install "ndk;$ndk" > /dev/null
    echo "ANDROID_NDK_HOME=$ANDROID_HOME/ndk/$ndk" >> "$GITHUB_ENV" ;;
esac
ld --version | head -n 1; clang --version | head -n 1
