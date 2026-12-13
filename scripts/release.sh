#!/bin/zsh
# Build release artifacts into dist/release/ (no keys or personal settings inside).
#   yansi-<v>-windows-x64-setup.exe  Windows installer (also used by the in-app updater)
#   yansi-<v>-windows-x64.zip      client for Windows (portable)
#   yansi-<v>-macos-arm64.tar.gz   client for macOS (Apple Silicon)
#   yansi-host-<v>-macos-arm64.tar.gz  host binary + install scripts
#   yansi-host-<v>-windows-x64-installer.exe / .zip  Windows host (experimental; never "-setup.exe", the client updater picks that)
#   yansi-<v>-android.apk          Android app (needs android/keystore.properties)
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
cp packaging/README-windows.txt $W/README.txt
(cd $OUT && zip -q -r yansi-$V-windows-x64.zip yansi-$V-windows-x64)
cp dist/windows/yansi.exe $OUT/yansi-$V-windows-x64.exe
# Installer (NSIS, brew install makensis; crashes with bad_alloc under the C locale).
LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8 makensis -V2 -DVERSION=$V -DSRC="$ROOT/$W" -DICON="$ROOT/assets/yansi.ico" \
  -DOUTFILE="$ROOT/$OUT/yansi-$V-windows-x64-setup.exe" packaging/windows/yansi.nsi

# Windows host (experimental).
./scripts/build_windows_host.sh
WH=$OUT/yansi-host-$V-windows-x64; mkdir -p $WH
cp dist/windows/yansi-host.exe $WH/
cp packaging/README-host-windows.txt $WH/README.txt
(cd $OUT && zip -q -r yansi-host-$V-windows-x64.zip yansi-host-$V-windows-x64)
LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8 makensis -V2 -DVERSION=$V -DSRC="$ROOT/$WH" -DICON="$ROOT/assets/yansi.ico" \
  -DOUTFILE="$ROOT/$OUT/yansi-host-$V-windows-x64-installer.exe" packaging/windows/yansi-host.nsi

M=$OUT/yansi-$V-macos-arm64; mkdir -p $M
cp target/release/yansi $M/ && strip -S $M/yansi
(cd $OUT && tar czf yansi-$V-macos-arm64.tar.gz yansi-$V-macos-arm64)

H=$OUT/yansi-host-$V-macos-arm64; mkdir -p $H/scripts
cp target/release/yansi-host $H/ && strip -S $H/yansi-host
cp scripts/install_host.sh scripts/uninstall_host.sh scripts/make_signing_identity.sh $H/scripts/
cp packaging/README-host.txt $H/README.txt
(cd $OUT && tar czf yansi-host-$V-macos-arm64.tar.gz yansi-host-$V-macos-arm64)

[[ -f android/keystore.properties ]] || { echo "ERROR: android/keystore.properties missing (release signing)"; exit 1; }
./scripts/build_android.sh
cp dist/android/yansi-$V.apk $OUT/yansi-$V-android.apk

(cd $OUT && shasum -a 256 *.zip *.tar.gz *.exe *.apk > SHA256SUMS.txt)
# Guard: no pairing key may ever end up in an artifact.
KEYFILE="$HOME/Library/Application Support/Yansi/key"
if [[ -f "$KEYFILE" ]] && grep -rqF "$(cat "$KEYFILE")" $OUT; then echo "ERROR: pairing key found in artifacts"; exit 1; fi
# Same for paired-device keys.
DEVS="$HOME/Library/Application Support/Yansi/devices.json"
if [[ -f "$DEVS" ]]; then
  for k in $(grep -oE '"key": "[0-9a-f]{64}"' "$DEVS" | grep -oE '[0-9a-f]{64}'); do
    if grep -rqF "$k" $OUT; then echo "ERROR: device key found in artifacts"; exit 1; fi
  done
fi
# The Mac's remote-access secret key (raw 32 bytes, also checked as hex).
RKEY="$HOME/Library/Application Support/Yansi/remote_key"
if [[ -f "$RKEY" ]]; then
  python3 - "$RKEY" $OUT <<'PY' || { echo "ERROR: remote key found in artifacts"; exit 1; }
import os, sys
k = open(sys.argv[1], 'rb').read()
needles = [k, k.hex().encode()] if len(k) >= 16 else []
for root in sys.argv[2:]:
    for d, _, fs in os.walk(root):
        for f in fs:
            data = open(os.path.join(d, f), 'rb').read()
            if any(n in data for n in needles):
                sys.exit(1)
PY
fi
# No personal build paths in shipped files.
if grep -rlaF "$HOME/" $OUT; then echo "ERROR: home path found in artifacts (above)"; exit 1; fi
# Android signing password must never ship either.
KSP=$(grep -E '^storePassword=' android/keystore.properties | cut -d= -f2-)
if [[ -n "$KSP" ]] && grep -rqF "$KSP" $OUT; then echo "ERROR: keystore password found in artifacts"; exit 1; fi
ls -la $OUT
