# Feature notes (moved from AGENTS.md on 2027-01-02)

## Host on-screen keyboard (1.0.4)
- Client "Keyboard" sends `Msg::Key { keycode: KEY_TOGGLE_OSK (0xF001) }` (key down only); no new tag, so older hosts ignore it. "Type" = phone keyboard.
- macOS `platform/macos/osk.rs`: no public API. Opens the System Settings pane link with `open -g`, presses AX id `AX_VIRTUAL_KEYBOARD` (fallback row `AX_FEATURE_KEYBOARD` when the link stops on the Accessibility overview), confirms turn-off with sheet button `action-button-1`, then quits System Settings (or hides it if it was open). Test: `yansi-host osk` (signed, Accessibility-trusted bundle; `open -W -n <app> --args osk`, not `launchctl submit`, which relaunches the job).
- Windows `platform/windows/osk.rs`: `cmd /C start "" osk.exe` / `taskkill /IM osk.exe` (untested on a PC).

## Mac self-update (1.0.5)
- Host `host/src/update.rs`: GitHub latest -> `yansi-host-<v>-macos-arm64.tar.gz` + `SHA256SUMS.txt` (required), unpack, check `--version`, swap `Contents/MacOS/yansi-host` + Info.plist version (backups `.old`, rolled back on failure), re-sign with `~/Library/Application Support/Yansi/signing` identity (as install_host.sh, keeps TCC grants), exec same args (same PID). Auto check 60 s after start, then every 6 h; `Settings.auto_update` (default on) installs only with no session. Windows host: opens the page.
- Client `client/src/update.rs`: macOS asset `yansi-<v>-macos-arm64.tar.gz` (not `yansi-host-`), SHA check, replace current exe, exec. `yansi --update` = check + install from CLI.

## Android touch gestures (1.0.5)
- `Gestures.kt` (actions + slots + defaults), prefs in `Store` (`g_<slot>`, scroll_mode wheel/smooth/off, scroll_speed %, scroll_reverse, pinch view/host/off), Settings > Touch gestures, logic in `StreamActivity.InputView` (`scrollBy`, `gesture()`, three-finger tap/swipe). Wheel = fractional line deltas (`pixels=false`, host keeps fractions), ~18 dp per notch at 100 %.
