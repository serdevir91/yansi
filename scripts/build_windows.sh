#!/bin/zsh
# Cross-compile the Windows client (yansi.exe) from macOS with mingw-w64 (brew install mingw-w64 nasm).
set -euo pipefail
ROOT=${0:a:h:h}
export PATH=$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
T=x86_64-pc-windows-gnu
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
# Link libstdc++ statically so the exe needs no MinGW DLLs.
export CXXSTDLIB_x86_64_pc_windows_gnu="static=stdc++"
LIBDIR=$(dirname "$(x86_64-w64-mingw32-g++ -print-file-name=libstdc++.a)")
export RUSTFLAGS="-L native=$LIBDIR --remap-path-prefix=$HOME=~ -C link-arg=-s"
cd "$ROOT"
LOG=$(mktemp -t yansi-win)
trap 'rm -f "$LOG"' EXIT
# Fail on a build error: never package an old exe.
if ! cargo build --release -p client --target $T >"$LOG" 2>&1; then
  grep -E "^(error|warning)" -A8 "$LOG" || tail -40 "$LOG"
  echo "ERROR: Windows viewer build failed"; exit 1
fi
mkdir -p dist/windows
cp target/$T/release/yansi.exe dist/windows/yansi.exe
if x86_64-w64-mingw32-objdump -p dist/windows/yansi.exe | grep -qiE "libstdc|libgcc|libwinpthread"; then
  echo "WARNING: exe still depends on MinGW DLLs"; exit 1
fi
echo "built dist/windows/yansi.exe"
