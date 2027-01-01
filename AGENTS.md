# Yansi: agent notes

History and old release notes: docs/HISTORY.md. Read before touching them: docs/NOTES.md (host on-screen keyboard, Mac self-update, Android touch gestures).

Low-latency remote desktop: any device shows or controls any other. Hosts: macOS, Windows (experimental), Android. Viewers: macOS, Windows, Android. LAN or internet (iroh P2P). Rust workspace. No iOS or Linux client.
Personal/LAN tool, not a store app (no IAP/review/update baseline).

## Layout
- `proto/`: `crypto.rs` (hello v2 with mode + device id, HKDF, ChaCha20-Poly1305, sealed TCP framing), `pair.rs` (SPAKE2 6-digit code -> per-device key), `msg.rs` (control messages, `RemoteInfo` = host Remote ID), `fec.rs` (frame -> 400..1180-byte shards set by Hello.shard, Reed-Solomon FEC, reassembly).
- `host/` (lib `yansi_host` + bin `yansi-host`; macOS, Windows experimental, Android through the lib): OS code in `platform/` with the same names per OS (`platform/mod.rs`), so `server.rs`/`ui.rs`/`main.rs` are shared.
  - macOS `platform/macos/`: `capture.rs` ScreenCaptureKit NV12 (`Frame` = retained CVPixelBuffer) -> `vt.rs` VideoToolbox H.264 (ConstrainedHigh, low-latency RC, no B-frames, IDR only on request); `input.rs` CGEvents; `clipboard.rs`; `login.rs` LaunchAgent; `ipc.rs` single-instance socket (`host.sock`: `show`, `pair`, `link`, `rstr`); `sys.rs` paths, permissions, caffeinate, restart.
  - Windows `platform/windows/` (capture, pairing and streaming tested on one Windows 11 laptop 2027-01-02; input not): `capture.rs` DXGI Desktop Duplication -> BGRA -> I420 (`platform/soft/yuv.rs`, BT.709 limited, drawn arrow cursor) -> `platform/soft/h264.rs` openh264 (screen-content RT, IDR on request, frame skipping only without a QP cap = internet); `input.rs` SendInput via `soft/keys.rs` (kVK -> scan codes, Cmd -> Ctrl, Control -> Win); `clipboard.rs` arboard + clipboard sequence number; `login.rs` HKCU Run key; `ipc.rs` 127.0.0.1 random port + token in `host.port`; `sys.rs` `%APPDATA%\Yansi Host` (+ `host.log`), SetThreadExecutionState, DPI awareness. `platform/soft/` also builds for `cargo test -p host -- platform::soft`.
  - Android `platform/android/`: the phone as host. Frames come from Kotlin (`ScreenEncoder.kt` MediaProjection + MediaCodec), input goes back to `ControlService.kt`; JNI glue in `android/rust/src/host.rs`, `HostBridge.kt`.
  - `platform/inbox.rs`: see "Pairing link" below.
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
- TCP: plaintext hello (MAGIC, VERSION=4, mode 0 session / 1 pair, device id, nonce), then every message sealed with the device key; first client message (Hello) proves the key. Device id all-zero = legacy master key file (off unless created in Advanced). Pair mode only while the host shows a code (2 min, 3 wrong codes close it). Max 4 unauthenticated connections; failed auth waits 1 s. Pings every 500 ms give RTT + host-client clock offset.
- UDP: `kind u8 | counter u64` clear (AAD) + sealed payload. Client sends sealed punch packets; host streams only to the latest authenticated punch address (counter must increase).
- Capture watchdog (`server.rs`): SCK stops for good when a display disappears (AutoDesk virtual screens restart, monitor plugged in); the session re-picks the display by settings index every 250 ms, restarts at the same size, forces a keyframe and rebuilds the Injector. Never drop this: without it the client freezes.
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

## Pairing link and two-way pairing (1.1.0)
- QR = `yansi://pair?c=<6 digits>&n=<name>&a=<ip:port,...>&r=<remote id>` (`proto/src/link.rs`), then normal SPAKE2 pairing. Shown by every host, scanned by `ScanActivity.kt`; desktop viewers take the link as argument or in the address field. `yansi-host pair` prints it.
- Offer: the pairing side can send its own host entry, so one scan pairs both ways. A desktop host drops it as `inbox/*.link` in the viewer's config folder; `client/src/config.rs` imports it.
- All additive, `proto::VERSION` stays 4; 1.0.6 peers still connect. The pairing hello carries a random install id (was zeros), so re-pairing replaces the entry and a second device with the same name gets its own ("X 2").

## Android as host
- `SharePanel.kt` (UI), `ShareService.kt` (media-projection foreground service; Android asks for consent at every start), `ScreenEncoder.kt`. One viewer at a time. Hosts announce `os=android`: viewers then send text instead of key codes and show Back/Home/Recents (key codes 0xF002..0xF004).
- Remote control = accessibility service, `github` flavor only (`src/github/.../ControlService.kt`). The `play` flavor is view-only (`src/play/.../Control.kt`); its media-projection declaration (App content > foreground services, demo video `store/video/share_demo.mp4`, unlisted on YouTube) was filed 2027-01-02.
- The picture size changes on rotation: a new SPS in a keyframe recreates the decoder (`Decoder.kt`) and the viewer follows it.
- Headless input test: `cargo run -p clientcore --example drive` (commands in the file header). Test hosts: isolated short `HOME` (unix socket path limit) and another port; never the owner's running host.
