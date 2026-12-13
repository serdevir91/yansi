#!/bin/zsh
# Stop and remove Yansi Host (keeps the pairing key unless --purge).
set -euo pipefail
LABEL=com.erdevirlabs.yansi.host
launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
rm -f "$HOME/Library/LaunchAgents/$LABEL.plist"
rm -rf "$HOME/Applications/Yansi Host.app"
if [[ "${1:-}" == "--purge" ]]; then rm -rf "$HOME/Library/Application Support/Yansi"; fi
echo "Yansi Host removed. Also remove it from System Settings > Privacy & Security (Screen Recording, Accessibility)."
