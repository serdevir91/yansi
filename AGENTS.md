# Yansi: agent notes

History and old release notes: docs/HISTORY.md

Low-latency remote desktop: macOS host, Windows/macOS/Android client, LAN or internet (iroh P2P). Rust workspace.
Personal/LAN tool, not a store app (no IAP/review/update baseline).

## Layout
- `proto/`: `crypto.rs` (hello v2 with mode + device id, HKDF, ChaCha20-Poly1305, sealed TCP framing), `pair.rs` (SPAKE2 6-digit code -> per-device key), `msg.rs` (control messages, `RemoteInfo` = host Remote ID), `fec.rs` (frame -> 400..1180-byte shards set by Hello.shard, Reed-Solomon FEC, reassembly).
- `host/` (`yansi-host`, macOS; Windows experimental): OS code in `platform/` with the same names per OS (`platform/mod.rs`), so `server.rs`/`ui.rs`/`main.rs` are shared.
  - macOS `platform/macos/`: `capture.rs` ScreenCaptureKit NV12 (`Frame` = retained CVPixelBuffer) -> `vt.rs` VideoToolbox H.264 (ConstrainedHigh, low-latency RC, no B-frames, IDR only on request); `input.rs` CGEvents; `clipboard.rs`; `login.rs` LaunchAgent; `ipc.rs` single-instance socket (`host.sock`: `show`, `pair`, `rstr`); `sys.rs` paths, permissions, caffeinate, restart.
  - Windows `platform/windows/` (untested on hardware): `capture.rs` DXGI Desktop Duplication -> BGRA -> I420 (`platform/soft/yuv.rs`, BT.709 limited, drawn arrow cursor) -> `platform/soft/h264.rs` openh264 (screen-content RT, IDR on request, frame skipping only without a QP cap = internet); `input.rs` SendInput via `soft/keys.rs` (kVK -> scan codes, Cmd -> Ctrl, Control -> Win); `clipboard.rs` arboard + clipboard sequence number; `login.rs` HKCU Run key; `ipc.rs` 127.0.0.1 random port + token in `host.port`; `sys.rs` `%APPDATA%\Yansi Host` (+ `host.log`), SetThreadExecutionState, DPI awareness. `platform/soft/` also builds for `cargo test -p host -- platform::soft`.
  - `server.rs` handshake/pairing, packetise + seal + token-bucket pacing over UDP. `state.rs` settings/devices/pairing/status (JSON in `~/Library/Application Support/Yansi`). `ui.rs` eframe window + tray-icon menu, `main.rs` CLI.
  - `remote.rs` iroh endpoint (key `remote_key` 0600, ALPN `proto::REMOTE_ALPN`): each QUIC conn bridged to loopback (bi stream <-> TCP 127.0.0.1:port, datagrams <-> UDP), so `server.rs` sees a 127.0.0.1 peer; `label_for(peer)` gives "internet (direct/relay)". Keeps system awake if keep_awake.
  - Clipboard: text, change count polled every 300 ms, echo-guarded. `input.rs` also types Unicode text (Msg::Text, Android keyboard).
- `clientcore/` (desktop + Android): `net.rs` TCP control + UDP receive/FEC/loss -> keyframe request, pairing, `Conn.host_msgs` (host clipboard); `lib.rs` discovery. `Target{lan, remote_id, relay}`: LAN first (1.5 s if a remote id exists), then `remote.rs` bridge (local TCP listener + UDP socket over one iroh conn). Path-aware ABR thread in `net.rs` (relay cap 700 kbps, min 300, backs off on loss >3 % or RTT rise). Public n0 relays ~1 Mbit/s. Test env: `YANSI_NO_LAN=1`, `YANSI_RELAY_ONLY=1`, `YANSI_DEBUG=1`.
- `client/` (`yansi`, Windows + macOS): `main.rs` winit app (launcher / streaming) + openh264 decode thread; `ui.rs` egui launcher, pair dialog, settings, in-stream menu; `render.rs` wgpu 30 I420 -> RGB (BT.709 limited) + egui-wgpu overlay; `config.rs` client.json (saved Macs, settings), discovery; `keymap.rs` physical key -> macOS kVK; `winhook.rs` (Windows) WH_KEYBOARD_LL hook swallows every key while the stream window is focused (Win, Alt+Tab, ...), drops AltGr fake LCtrl (scan 0x21D), maps F11 / Ctrl+Alt+Shift+M/F/Q to hotkeys.
- Updaters: `client/update.rs` (+ `android/.../Updater.kt`) check GitHub latest release at startup and in Settings. Windows runs `*-windows-x64-setup.exe` with `/S /UPDATE` (NSIS `packaging/windows/yansi.nsi`, per-user, no admin, relaunches); Android installs the APK via PackageInstaller (REQUEST_INSTALL_PACKAGES, result to MainActivity singleTop).
- Icons: `scripts/make_icons.py` -> `assets/` (yansi.ico embedded by `client/build.rs` via mingw windres; icon-64.rgba = window icon).
- `android/`: Gradle app (AGP 9.1, no androidx, Kotlin in `app/src/main/java/com/erdevirlabs/yansi`) + `android/rust` cdylib `libyansi.so` (JNI `Native.kt`, wraps clientcore). `Decoder.kt` MediaCodec (csd from keyframe SPS/PPS), `StreamActivity.kt` touch/trackpad gestures, toolbar, keys bar, IME -> Msg::Text, clipboard; `MainActivity.kt` launcher/pair/settings.

## Protocol
- One port (default 9300) for TCP control and UDP video.
- TCP: plaintext hello (MAGIC, VERSION=4, mode 0 session / 1 pair, device id, nonce), then every message sealed with the device key; first client message (Hello) proves the key. Device id all-zero = legacy master key file (off unless created in Advanced). Pair mode only while the Mac shows a code (2 min, 3 wrong codes close it). Max 4 unauthenticated connections; failed auth waits 1 s. Pings every 500 ms give RTT + host-client clock offset.
- UDP: `kind u8 | counter u64` clear (AAD) + sealed payload. Client sends sealed punch packets; host streams only to the latest authenticated punch address (counter must increase).
- Loss: incomplete frame (FEC failed) -> client drops until next keyframe and asks for one (max every 250 ms). Host re-encodes last buffer on static screen, 2 refinement encodes after 150 ms idle.

## Commands
- Host install/update: `scripts/install_host.sh [prebuilt-yansi-host]` (signs `~/Applications/Yansi Host.app` with the local identity from `scripts/make_signing_identity.sh`, LaunchAgent `com.erdevirlabs.yansi.host`, log `~/Library/Logs/yansi-host.log`).
- Release: `scripts/release.sh <version>` -> `dist/release/` (Windows zip + exe, macOS host tarball, macOS client, Android APK). Needs `brew install mingw-w64 nasm` and the `x86_64-pc-windows-gnu` target.
- Android: `scripts/build_android.sh [debug]`; release re-signed v1+v2+v3 with apksigner (ABIs arm64, armv7, x86_64) via gitignored `android/keystore.properties` (keystore + backup in `~/SigningBackup/yansi`, never in git; losing it means users must reinstall).
- Tests: `cargo test -p proto`. Loopback: `yansi-host pair` prints a code, then `target/release/yansi 127.0.0.1 --code <code>`; later `target/release/yansi 127.0.0.1:9300`. Set View only in client settings first or keep the mouse off the window (feedback loop). `--drop-pct N` simulates loss.
- Screenshots from an agent shell (no Screen Recording): one-off launchd job `launchctl submit -l yansi.snap -- "<app>/Contents/MacOS/yansi-host" dump x.h264 --seconds 1`, then `ffmpeg -i x.h264 -frames:v 1 x.png`.
- Decoder check: `cargo run --release -p client --example deccmp -- x.h264 out.yuv` (openh264 -> raw I420), compare with `ffmpeg -i x.h264 -f rawvideo -pix_fmt yuv420p` via the `psnr` filter; must be inf. VT `EnableLTR` stays false: low-latency RC's long-term-reference chain is mis-decoded by openh264 with no error (desktop drift/smear, fixed 2026-12-19).
- Clipboard round trip: `cargo run -p clientcore --example cliptest` (needs `LC_ALL=en_US.UTF-8` for pbcopy/pbpaste). Encoder check without network: `yansi-host dump out.h264 --seconds 5`.
- Windows host (experimental): `scripts/build_windows_host.sh` -> `dist/windows/yansi-host.exe` (fails on build errors, checks no MinGW DLLs). `release.sh` ships it as `yansi-host-<v>-windows-x64-installer.exe` (packaging/windows/yansi-host.nsi) + `.zip`; never name it `*-setup.exe` (client updater asset).

## Rules
- Permissions (Screen Recording, Accessibility) belong to the signed bundle; keep the identity in `~/Library/Application Support/Yansi/signing/` so grants survive rebuilds. Never ad-hoc sign the bundle.
- Signing dir, `devices.json`, `client.json`, `remote_key` and `dist/` hold secrets: never commit. `release.sh` fails if the master key or any paired-device key appears in an artifact.
- Release asset names + `SHA256SUMS.txt` are a contract for all updaters: keep `-windows-x64-setup.exe`, `-android.apk`, `yansi-host-<v>-macos-arm64.tar.gz`, `yansi-<v>-macos-arm64.tar.gz`.
- egui needs the `default_fonts` feature in the client (else all text is boxes). Apply egui texture deltas every frame even if the surface frame is skipped.
- Protocol changes bump `proto::VERSION`; desktop, Android and host ship together.
- Emulator tests: agent-device sets its own invisible IME, so the phone keyboard never shows; switch with `adb shell ime set ...LatinIME` for a visual check, then switch back.

## Next
Windows hardware decode (Media Foundation / D3D11) if openh264 is slow, audio (SCK audio + Opus), remote cursor shape, image/file clipboard. Windows hook and NAT traversal between two real networks untested; touch feel only checked on the emulator.

## Android flavors and Google Play
- `github` flavor (default for `release.sh`): self-update from GitHub Releases (`src/github`: Updater, AppUpdates, REQUEST_INSTALL_PACKAGES). `play` flavor (`src/play`): Play In-App Updates, In-App Review, Billing (`yansi_supporter` one-time: extra accents + badge, cached in prefs). Shared API in `Extras.kt`; both flavors keep the same class/member names (AppUpdates, Rating, Supporter).
- Play AAB: `scripts/build_android.sh play` -> `dist/android/yansi-<v>-play.aab`; upload `~/Code/upload_to_playstore.py --app yansi`. Play App Signing uses a Google-generated key (differs from the GitHub APK key).
- Store assets in gitignored `store/`. Screenshots: `playdebug` build, launch with `--ez demo true` (debug-only made-up computers), then `store_tools/frame_screenshots.py --app yansi`.
- Themes: system/light/dark/amoled via `Palette.apply` (MainActivity companion colours are vars).

## Host on-screen keyboard (1.0.4)
- Client "Keyboard" sends `Msg::Key { keycode: KEY_TOGGLE_OSK (0xF001) }` (key down only); no new tag, so older hosts ignore it. "Type" = phone keyboard.
- macOS `platform/macos/osk.rs`: no public API. Opens the System Settings pane link with `open -g`, presses AX id `AX_VIRTUAL_KEYBOARD` (fallback row `AX_FEATURE_KEYBOARD` when the link stops on the Accessibility overview), confirms turn-off with sheet button `action-button-1`, then quits System Settings (or hides it if it was open). Test: `yansi-host osk` (signed, Accessibility-trusted bundle; `open -W -n <app> --args osk`, not `launchctl submit`, which relaunches the job).
- Windows `platform/windows/osk.rs`: `cmd /C start "" osk.exe` / `taskkill /IM osk.exe` (untested on a PC).

## Mac self-update (1.0.5)
- Host `host/src/update.rs`: GitHub latest -> `yansi-host-<v>-macos-arm64.tar.gz` + `SHA256SUMS.txt` (required), unpack, check `--version`, swap `Contents/MacOS/yansi-host` + Info.plist version (backups `.old`, rolled back on failure), re-sign with `~/Library/Application Support/Yansi/signing` identity (as install_host.sh, keeps TCC grants), exec same args (same PID). Auto check 60 s after start, then every 6 h; `Settings.auto_update` (default on) installs only with no session. Windows host: opens the page.
- Client `client/src/update.rs`: macOS asset `yansi-<v>-macos-arm64.tar.gz` (not `yansi-host-`), SHA check, replace current exe, exec. `yansi --update` = check + install from CLI.

## Android touch gestures (1.0.5)
- `Gestures.kt` (actions + slots + defaults), prefs in `Store` (`g_<slot>`, scroll_mode wheel/smooth/off, scroll_speed %, scroll_reverse, pinch view/host/off), Settings > Touch gestures, logic in `StreamActivity.InputView` (`scrollBy`, `gesture()`, three-finger tap/swipe). Wheel = fractional line deltas (`pixels=false`, host keeps fractions), ~18 dp per notch at 100 %.
