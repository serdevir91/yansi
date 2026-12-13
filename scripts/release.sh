#!/bin/zsh
# Build release artifacts into dist/release/ (no keys or personal settings inside).
#   yansi-<v>-windows-x64.zip      client for Windows
#   yansi-<v>-macos-arm64.tar.gz   client for macOS (Apple Silicon)
#   yansi-host-<v>-macos-arm64.tar.gz  host binary + install scripts
set -euo pipefail
ROOT=${0:a:h:h}
V=${1:?usage: release.sh <version>}
export PATH=$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
cd "$ROOT"
OUT=dist/release; rm -rf $OUT; mkdir -p $OUT

./scripts/build_windows.sh
RUSTFLAGS="--remap-path-prefix=$HOME=~" cargo build --release -p host -p client 2>&1 | grep -E "^error" -A5 || true

W=$OUT/yansi-$V-windows-x64; mkdir -p $W
cp dist/windows/yansi.exe $W/
cp packaging/yansi.cfg.example $W/yansi.cfg.example
cp packaging/README-windows.txt $W/README.txt
(cd $OUT && zip -q -r yansi-$V-windows-x64.zip yansi-$V-windows-x64)

M=$OUT/yansi-$V-macos-arm64; mkdir -p $M
cp target/release/yansi $M/
cp packaging/yansi.cfg.example $M/yansi.cfg.example
(cd $OUT && tar czf yansi-$V-macos-arm64.tar.gz yansi-$V-macos-arm64)

H=$OUT/yansi-host-$V-macos-arm64; mkdir -p $H/scripts
cp target/release/yansi-host $H/
cp scripts/install_host.sh scripts/uninstall_host.sh scripts/make_signing_identity.sh $H/scripts/
cp packaging/README-host.txt $H/README.txt
(cd $OUT && tar czf yansi-host-$V-macos-arm64.tar.gz yansi-host-$V-macos-arm64)

(cd $OUT && shasum -a 256 *.zip *.tar.gz > SHA256SUMS.txt)
# Guard: no pairing key may ever end up in an artifact.
KEYFILE="$HOME/Library/Application Support/Yansi/key"
if [[ -f "$KEYFILE" ]] && grep -rqF "$(cat "$KEYFILE")" $OUT; then echo "ERROR: pairing key found in artifacts"; exit 1; fi
ls -la $OUT
