#!/usr/bin/env bash
# GNU 工具链构建脚本 —— 绕开 VS 构建工具（本机 VS 静默安装反复卡死）
# 用法：在 src-tauri 目录执行  bash ../build-gnu.sh check  或  bash ../build-gnu.sh build
set -o pipefail

export PATH="/f/annotator_target/tools:/c/msys64/mingw64/bin:$HOME/.cargo/bin:$PATH"
export RUSTUP_TOOLCHAIN="stable-x86_64-pc-windows-gnu"
# target 产物放英文路径，规避中文路径导致 dlltool/windres 失败
export CARGO_TARGET_DIR="/f/annotator_target"
# 用 LLD 替代 GNU ld，规避 "export ordinal too large" 链接错误
export RUSTFLAGS="-C link-arg=-fuse-ld=lld"

MODE="${1:-check}"
echo "=== 工具链 ==="
rustc -vV 2>&1 | grep host
gcc --version 2>&1 | head -1
echo "=== 执行 cargo $MODE ==="
if [ "$MODE" = "test" ]; then
  cargo test 2>&1 | tee /f/annotator_build.log
elif [ "$MODE" = "build" ]; then
  # 必须带 custom-protocol：否则 Tauri 按 dev 模式编译，exe 去连 localhost:1420 显示"拒绝网络连接"
  cargo build --release --features custom-protocol 2>&1 | tee /f/annotator_build.log
else
  cargo check 2>&1 | tee /f/annotator_check.log
fi
echo "=== 结束，退出码 ${PIPESTATUS[0]} ==="
