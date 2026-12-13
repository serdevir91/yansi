#!/bin/zsh
# Build the Windows client and pack it with a ready yansi.cfg (host address + pairing key).
set -euo pipefail
ROOT=${0:a:h:h}
cd "$ROOT"
./scripts/build_windows.sh
HOST_IP=${1:-$(ipconfig getifaddr en0 || ipconfig getifaddr en1)}
KEY=$("$HOME/Applications/Yansi Host.app/Contents/MacOS/yansi-host" key)
cat > dist/windows/yansi.cfg <<CFG
# Yansi client settings (command-line arguments override these)
host=$HOST_IP
key=$KEY
# Mbit/s
bitrate=50
fps=60
# forward error correction, percent of extra packets
fec=10
# Ctrl acts as Cmd on the Mac (Ctrl+C / Ctrl+V ...)
swap_ctrl_cmd=true
fullscreen=false
vsync=false
CFG
cat > dist/windows/README.txt <<TXT
Yansi - Mac remote control

1. Double-click yansi.exe (Windows may warn once: More info > Run anyway).
   Allow it on Private networks if the firewall asks.
2. Hotkeys: Ctrl+Alt+Shift+F = fullscreen, Ctrl+Alt+Shift+Q = quit.
3. The window title shows fps, Mbit/s, round-trip time, latency and decode time.
4. Settings are in yansi.cfg (host IP, key, bitrate, fps, fec, swap_ctrl_cmd).
TXT
rm -f dist/yansi-windows.zip
(cd dist/windows && zip -q -r ../yansi-windows.zip yansi.exe yansi.cfg README.txt)
echo "packed dist/yansi-windows.zip (host=$HOST_IP)"
