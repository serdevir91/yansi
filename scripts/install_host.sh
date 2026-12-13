#!/bin/zsh
# Install or update Yansi Host on this Mac:
#   - builds yansi-host (or uses a prebuilt binary passed as $1),
#   - wraps it in ~/Applications/Yansi Host.app signed with a local identity,
#   - runs it as a per-user LaunchAgent (starts at login in the menu bar, restarts after a crash),
#   - opens the settings window.
set -euo pipefail
ROOT=${0:a:h:h}
APP="$HOME/Applications/Yansi Host.app"
LABEL=com.erdevirlabs.yansi.host
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
SIGN_DIR=${YANSI_SIGNING_DIR:-$HOME/Library/Application Support/Yansi/signing}
BIN=${1:-}

if [[ -z "$BIN" ]]; then
  export PATH=$HOME/.cargo/bin:$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH
  (cd "$ROOT" && cargo build --release -p host 2>&1 | grep -E "^(error|warning)" || true)
  BIN="$ROOT/target/release/yansi-host"
fi
test -x "$BIN" || { echo "yansi-host binary not found: $BIN"; exit 1; }
xattr -c "$BIN" 2>/dev/null || true   # downloaded copies carry a quarantine flag

YANSI_SIGNING_DIR="$SIGN_DIR" "$ROOT/scripts/make_signing_identity.sh" >/dev/null
IDENTITY=$(cat "$SIGN_DIR/identity")
KC="$SIGN_DIR/yansi.keychain-db"

VER=$("$BIN" --version | awk '{print $2}')
mkdir -p "$APP/Contents/MacOS"
cp "$BIN" "$APP/Contents/MacOS/yansi-host"
xattr -cr "$APP" 2>/dev/null || true
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>$LABEL</string>
  <key>CFBundleName</key><string>Yansi Host</string>
  <key>CFBundleExecutable</key><string>yansi-host</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VER</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
</dict></plist>
PL
security unlock-keychain -p "$(cat "$SIGN_DIR/kcpass")" "$KC"
codesign -f -s "$IDENTITY" --keychain "$KC" -i "$LABEL" "$APP" >/dev/null

mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
cat > "$PLIST" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key><array><string>$APP/Contents/MacOS/yansi-host</string><string>--background</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardErrorPath</key><string>$HOME/Library/Logs/yansi-host.log</string>
  <key>StandardOutPath</key><string>$HOME/Library/Logs/yansi-host.log</string>
</dict></plist>
PL
launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
pkill -f "Yansi Host.app/Contents/MacOS/yansi-host" 2>/dev/null || true   # a copy opened by hand
for _ in {1..25}; do
  launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1 || break
  sleep 0.2
done
launchctl bootstrap "gui/$(id -u)" "$PLIST" || { sleep 1; launchctl bootstrap "gui/$(id -u)" "$PLIST"; }
for _ in {1..50}; do
  "$APP/Contents/MacOS/yansi-host" show 2>/dev/null && break
  sleep 0.2
done
echo "Yansi Host $VER installed: $APP"
echo "It lives in the menu bar. Click its icon > Pair New Device to connect a computer."
echo "Log: ~/Library/Logs/yansi-host.log"
