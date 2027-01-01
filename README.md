# Yansi

Low-latency remote desktop for your own devices, at home or from anywhere, written in Rust.
Any device can show its screen to any other: Mac, Windows PC, Android phone or tablet. Scan a QR
code once and the two devices know each other. There is no account and no server to run: on your
network the devices connect straight to each other, and over the internet Yansi punches a direct
peer-to-peer path.

| Shares its screen | Watch and control from Mac / Windows | Watch and control from Android |
|---|---|---|
| Mac | yes | yes |
| Windows PC (experimental) | yes | yes |
| Android phone or tablet | yes | yes |

> **Status: v1.1.** Video, input, clipboard sync, pairing with a 6-digit code, remote access
> over the internet, a settings window on every side and an Android app work. Audio and
> hardware decoding on Windows are not done yet (see [Roadmap](#roadmap)). v1.0 changed the
> protocol: update the Mac and every client together (0.3 clients cannot connect to a 1.0 Mac).

## Features

- **Low latency.** ScreenCaptureKit frames go straight into the VideoToolbox hardware encoder
  with no copies. The encoder runs in low-latency rate-control mode with no B-frames.
  Video goes over UDP and every frame is shown as soon as it is decoded, with no jitter buffer.
- **High bitrate on Wi-Fi.** Packets are paced so Wi-Fi queues don't overflow. Reed-Solomon
  forward error correction rebuilds lost packets without a round trip. If a frame still can't
  be rebuilt, the client asks for a fresh keyframe instead of showing a corrupted picture.
- **Works away from home.** Pair once, then connect from any network: another Wi-Fi, mobile
  data, the office. No port forwarding, no VPN and no server of your own. See
  [Remote access](#remote-access).
- **Pair with a QR code.** The device that shares its screen shows a QR code. Scan it in the Yansi
  app on the phone; one scan can pair both directions. Without a camera, type the 6-digit code.
  The code is checked with SPAKE2 (a password-authenticated key exchange), so it is never sent
  and cannot be guessed offline. Each paired device gets its own 256-bit key, and you can
  remove a device at any time. All traffic, video and input alike, is encrypted with
  ChaCha20-Poly1305.
- **No terminal needed.** The Mac side is a menu-bar app with a settings window. The client
  has a start screen that finds Macs on your network, pairs, connects and holds all settings.
- **Full control.** Mouse (including the back/forward side buttons), double-click, drag,
  scroll (wheel and touchpad) and keyboard. On Windows the whole keyboard goes to the Mac while
  the Yansi window has focus, including the Windows key, Alt+Tab, Alt+F4 and Ctrl+Esc.
  Keys are sent by physical position, so set the Mac's input source to the same layout as the
  Windows keyboard (for example Turkish Q on both). An optional Ctrl↔Cmd swap helps Windows users.
- **Fullscreen with F11.** F11 switches the stream window to fullscreen and back.
- **Shared clipboard.** Text you copy on one side can be pasted on the other (can be turned off
  on both sides).
- **Android app.** The Mac acts like a touchscreen: tap to click, double-tap, press and hold
  then lift for right click, press and hold then move to drag, two fingers to scroll like a
  mouse wheel (with fling), pinch to zoom, three-finger tap and swipes for the keyboard,
  Mission Control and desktops. Every gesture can be changed in Settings > Touch gestures
  (scroll style, speed and direction, pinch, two/three-finger taps, three-finger swipes,
  touch and hold). A trackpad mode moves a cursor like a laptop
  touchpad. **Keyboard** shows the computer's own on-screen keyboard (the Mac Accessibility
  Keyboard, or the Windows On-Screen Keyboard) on the stream; **Type** opens the phone keyboard
  with a row of Esc, Tab, Ctrl, ⌥, ⌘, ⇧, arrows and F1 to F12. Copy and Paste buttons move text between the phone and the Mac. Video uses
  the phone's hardware decoder.
- **Your phone's screen on a computer.** Tap *Share* in the Android app to show the phone on a Mac,
  a PC or another phone. See [Share an Android screen](#share-an-android-screen).
- **Light on the Mac.** It uses the hardware encoder, keeps the display awake only while a
  client is connected, and sends a sharper refinement frame when the screen stops changing.

## How it works

```
 Mac (yansi-host)                                   Windows / Mac (yansi)
 ScreenCaptureKit ─► VideoToolbox H.264 ─► FEC + ChaCha20 ─UDP─►  FEC ─► OpenH264 ─► wgpu
 CGEvent  ◄──────────── encrypted TCP control channel ◄──────────  mouse / keyboard
```

- TCP and UDP both use **port 9300**. TCP carries the handshake, input, pings and keyframe
  requests. UDP carries video.
- Away from home, the same TCP and UDP traffic is carried inside one QUIC connection made with
  [iroh](https://iroh.computer) (see [Remote access](#remote-access)).
- The client sends authenticated "punch" packets. The host streams only to the address of
  the latest valid punch, and a replayed or forged packet is ignored.

## Security model

Read this before you install. A device that shares its screen lets a paired device **see the
screen and control it**.

- **Pairing.** A device is accepted only after someone at the sharing device opens pairing
  (*Pair New Device*, or *Show pairing code* on a phone) and the other side enters the 6-digit
  code or scans the QR code. The QR code and the `yansi://pair` link contain that code, so show
  them only to your own devices. The code is valid for 2 minutes and pairing stops after 3 wrong
  codes. SPAKE2 means a listener on the network learns nothing
  about the code, and a wrong guess costs a full new attempt.
- **Both ways with one scan.** When you pair from a phone, a check box also lets the other device
  open the phone's screen. Clear it if you don't want that. A phone is reachable only while you
  share its screen, and Android asks you every time you start. Locking the phone ends it.
- **Per-device keys.** Pairing gives the device its own random 256-bit key. The Mac keeps the
  list in `~/Library/Application Support/Yansi/devices.json` (mode `0600`); the client keeps
  its keys in `client.json` (`%APPDATA%\Yansi\` on Windows). Removing a device in the Mac's
  window ends its session at once and locks it out.
- The host does nothing for a connection that cannot prove a valid key. At most 4
  unauthenticated connections are kept, and each failed attempt waits 1 second.
- **Remote access** never opens a port on your router. The Mac is reachable only by its
  Remote ID, and a connection still has to prove a paired device key before anything happens.
  Relay servers only pass on encrypted QUIC packets; inside them the stream is encrypted again
  with the device key. Turn *Remote access* off in the host window if you want LAN only.
- Do **not** forward port 9300 on your router to the internet; remote access does not need it.
  You can make the host listen on one address only and turn off LAN discovery in its window.
- The client has a *View only* setting that never sends input.
- The host runs as your user, not as root. It needs the **Screen Recording** and
  **Accessibility** permissions, and you can withdraw them at any time in System Settings.
- Older 0.1 clients used one shared master key. It is off by default in 0.2; you can turn it
  on under *Advanced* in the Mac's window if you need it.

## Requirements

- **Host:** a Mac with Apple Silicon, macOS 13 or newer, (experimental) a Windows 10/11 x64 PC,
  or Android 8.0 or newer.
- **Client:** Windows 10/11 x64 with a DirectX 12 or Vulkan capable GPU, a Mac with
  Apple Silicon, or Android 8.0 or newer (arm64 or x86_64).
- At home: both devices on the same network. Discovery uses a UDP broadcast on port 9300.
  5 GHz or 6 GHz Wi-Fi, or Ethernet on the Mac, is recommended.
- Away: internet on both sides. The Mac must be awake (the host keeps it from sleeping while
  remote access is on; switch this off in its window).

## Install

### 1. Mac (host)

Download `yansi-host-<version>-macos-arm64.tar.gz` from
[Releases](../../releases), then in Terminal:

```sh
tar xzf yansi-host-*-macos-arm64.tar.gz
cd yansi-host-*-macos-arm64
./scripts/install_host.sh ./yansi-host
```

The script:

- creates a local self-signed code-signing identity in its own keychain, so macOS keeps your
  permission choices across updates; nothing is uploaded anywhere,
- installs `~/Applications/Yansi Host.app` and starts it. It lives in the menu bar, starts at
  login (switch this off in its window) and is restarted if it crashes. The log is
  `~/Library/Logs/yansi-host.log`,
- opens the Yansi Host window.

In the window, the **Permissions** card shows what is missing. Click *Open Settings* next to
**Screen Recording** and **Accessibility**, switch *Yansi Host* on, then click
*Restart Yansi Host*. If the macOS **firewall** is on, allow incoming connections for
Yansi Host.

The window also holds every host setting: display, resolution, Mac cursor, packet pacing,
LAN discovery, port and listen address, remote access, start at login, paired devices and
the log.
Closing the window keeps Yansi running in the menu bar.

### 1b. Windows PC as host (experimental)

To control a Windows PC instead of a Mac, download
`yansi-host-<version>-windows-x64-installer.exe` from [Releases](../../releases) and run it
(no admin rights; a portable `.zip` is there too). Yansi Host starts in the tray. Allow it on
*Private networks* when the firewall asks. Pair from the tray icon or the window, the same way
as on a Mac. The PC appears in the client lists like a Mac does.

Limits of this first version:

- Windows does not let a normal app control the lock screen, UAC prompts or apps running as
  administrator. Unlock the PC before you connect.
- The mouse pointer is drawn as a plain arrow; video is encoded in software (openh264), so
  4K at high fps needs a fast CPU.
- Keys: Cmd (or Ctrl with *Ctrl works as Cmd*) acts as Ctrl, Option as Alt, Control as the
  Windows key.
- Settings, paired devices and `host.log` are in `%APPDATA%\Yansi Host`.

Not yet tested on many PCs: please open an issue with `host.log` if something fails.

### 2. Windows (client)

1. Download `yansi-<version>-windows-x64-setup.exe` from [Releases](../../releases) and run it.
   SmartScreen warns about unsigned programs: choose *More info > Run anyway*. The setup needs no
   admin rights; it installs Yansi for your user with a Start menu and desktop shortcut, and
   adds it to *Apps > Installed apps* for uninstalling. (A portable `.exe` and `.zip` are there
   too.)
2. Start Yansi. When the firewall asks, allow *Private networks*: the client needs it to find
   the Mac and to receive the picture.
3. Your Mac appears under **Macs on this network**. Click **Pair**.
4. On the Mac, click the Yansi icon in the menu bar and choose **Pair New Device**.
   Type the 6-digit code it shows. The client connects right away.

Next time, just click **Connect**. If the Mac is not found automatically (another subnet, a
VPN), enter its address under **Add a device**.

### macOS client

Use `yansi-<version>-macos-arm64.tar.gz`. It has the same start screen as on Windows.

### Android client

**Google Play:** *Yansi Remote Desktop* (`com.erdevirlabs.yansi`) is in closed testing on Google
Play. The Play build updates through Google Play and offers an optional *Yansi Supporter*
purchase (extra accent colours; every feature stays free). The Play build and the GitHub APK are
signed with different keys, so uninstall one before installing the other.

**APK from GitHub:**

1. Download `yansi-<version>-android.apk` from [Releases](../../releases) on the phone and open
   it. Allow installing from this source when Android asks. The APK runs on 64-bit and 32-bit
   ARM phones and on x86_64 (emulators, some tablets), Android 8.0 or newer.
2. Open Yansi. Your Mac appears under **On this network**. Tap **Pair**, then type the code
   from **Pair New Device** on the Mac.
3. In the stream, tap the **• • •** handle at the top for the toolbar: Keyboard (the
   computer's on-screen keyboard), Type (the phone keyboard), Copy, Paste, Touch/Trackpad mode,
   Fit, Stats and disconnect. The Mac's keyboard is switched on in System Settings > Accessibility
   > Keyboard through the Accessibility permission Yansi Host already has; a host older than
   1.0.4 ignores the button. A Bluetooth or USB keyboard and mouse work too.

### Share an Android screen

1. In the Yansi app, tap **Share** under *This phone's screen*. Android asks every time whether
   the screen may be captured; choose the entire screen.
2. Tap **Show pairing code**. Scan the QR code with Yansi on another phone, or type the address
   and the 6-digit code in Yansi on a computer.
3. To let the other device tap and type too, tap **Turn on** next to *Remote control* and enable
   Yansi in Android's accessibility settings. If Android says the setting is restricted, open the
   phone's Settings > Apps > Yansi > menu > *Allow restricted settings* first.

Limits: one viewer at a time, no sound, and protected content (banking apps, DRM video) stays
black. The Google Play build can only show the screen, without remote control.

## Remote access

Remote access is on by default. It uses [iroh](https://iroh.computer), an open-source
peer-to-peer QUIC library:

1. The Mac gets a **Remote ID** (shown in the host window under *Remote access*, with a Copy
   button). The ID is a public key; it is not a secret, and it is useless without pairing.
2. Pair a device once at home. The client stores the Mac's Remote ID automatically. You can also
   pair from far away: type the Remote ID under *Add a device* and the pairing code from the Mac.
3. Away from home, click **Connect** as usual. The client tries the local network first and then
   the internet. The stream window and the stats show the path: *local network*,
   *internet, direct* or *internet, relay*.

Both sides first meet through a public relay run by the iroh project (n0), then punch a direct
path through the two routers. Most home and mobile networks allow the direct path; then speed
and latency depend only on your two internet connections. If a direct path is impossible
(some strict corporate or carrier networks), traffic stays on the relay. The public relays are
free and **slow (about 1 Mbit/s)**, so Yansi lowers the bitrate to fit and shows a warning: it
is good for office work, not for video. Bitrate adapts on its own on every internet path
(*Internet bitrate* in the client settings is the upper limit).

For a fast relay you can run your own: `cargo install iroh-relay`, run it on any server with a
public address, and put its URL (for example `https://relay.example.com`) into *Relay URL* on
the Mac and on every client. Leave the field empty to use the public relays.

## Updates

The Windows, Mac and Android apps look for a new release on GitHub when they start (switch this
off in Settings > Updates; *Check for updates* is there too). Yansi Host checks a minute after it
starts and then every 6 hours. Nothing about you is sent; it is a plain request to the GitHub API.
Mac downloads are checked against the release's `SHA256SUMS.txt` before they are installed.

- **Windows:** click *Update now*. Yansi downloads the new setup, closes, installs it and starts
  again.
- **Android:** tap *Update*. The first time, Android asks you to allow *Install unknown apps*
  for Yansi; then it shows its own "update this app" confirmation.
- **Mac client:** click *Update now* (or run `yansi --update`). Yansi replaces its program file
  and starts the new version.
- **Mac host:** the *Updates* card in the Yansi Host window has *Update now*. With *Install
  updates automatically* on (default), the host installs a new version by itself while no device
  is connected. It signs the new version with the same local identity as `install_host.sh`, so
  Screen Recording and Accessibility stay granted, and restarts. Hosts before 1.0.5 still need
  the tarball and `install_host.sh` once.

## Usage

While connected:

| Hotkey | Action |
|---|---|
| `F11` | Toggle fullscreen |
| `Ctrl+Alt+Shift+M` | Open the menu: live stats, bitrate, keyboard options, fullscreen, disconnect |
| `Ctrl+Alt+Shift+F` | Toggle fullscreen (same as F11) |
| `Ctrl+Alt+Shift+Q` | Disconnect (back to the start screen) |

Every other key, the Windows key included, goes to the Mac. F11 is kept for fullscreen and is
not sent to the Mac.

The window title shows fps, received Mbit/s and round-trip time. The menu adds estimated
latency (capture to display), decode time, frames rebuilt by FEC and frames lost.

### Client settings (start screen > Settings)

| Setting | Default | Meaning |
|---|---|---|
| Bitrate | 40 Mbit/s | Higher is sharper. Can also be changed live from the menu |
| Internet bitrate | 12 Mbit/s | Upper limit away from home; the real bitrate adapts to the path |
| Relay URL | empty | Your own iroh relay; empty uses the public relays |
| Check for updates when Yansi starts | on | See [Updates](#updates) |
| Frame rate | 60 | 30, 60 or 120 fps |
| Loss protection | 10 % | Extra error-correction packets. Raise to 20–30 on a noisy network |
| Ctrl works as Cmd | on (Windows) | Ctrl+C/V/Z… act as Cmd on the Mac |
| Swap `<>` and the key under Esc | off | For ISO keyboards where these come out wrong |
| Go fullscreen when connected | off | |
| VSync | off | Smoother output, about one frame more latency |
| View only | off | Watch only, send no input |

Command-line shortcuts: `yansi <saved name or address>` connects at once,
`yansi <address> --code 123456` pairs and connects.

### Host command line

Everything is in the window, but the binary also has a few commands for SSH use:

```
yansi-host pair        # open a pairing window in the running host and print the code
yansi-host show        # show the window of the running host
yansi-host check       # check Screen Recording and Accessibility permissions
yansi-host --headless  # run without window or menu-bar icon
yansi-host dump <file.h264> --seconds 5   # capture + encode test, no network
```

## Tips for low latency

- Put the Mac on Ethernet if you can. Then only one Wi-Fi hop is left.
- Use 5 GHz or 6 GHz Wi-Fi, and stay close to the access point.
- If the menu shows *lost* frames, raise *Loss protection*. If you see stutter, lower the bitrate.
- Away from home, *internet, relay* in the stats means no direct path was found. Try another
  network (mobile data often works), or run your own relay.
- Decode time above about 8 ms on Windows means the CPU decoder is the bottleneck. Lower the
  bitrate or the host *Resolution* (hardware decoding is on the roadmap).

## Build from source

```sh
# Host + macOS client (on a Mac)
cargo build --release -p host -p client
./scripts/install_host.sh            # builds and installs the host

# Windows client, cross-compiled on macOS
brew install mingw-w64 nasm
rustup target add x86_64-pc-windows-gnu
./scripts/build_windows.sh           # -> dist/windows/yansi.exe (icon embedded by client/build.rs)
brew install makensis                # installer: packaging/windows/yansi.nsi, built by release.sh

# Android app (Android SDK + NDK, Java 17+)
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./scripts/build_android.sh           # -> dist/android/yansi-<v>.apk
# Release signing reads android/keystore.properties (storeFile, storePassword,
# keyAlias, keyPassword). Without it the APK is debug-signed. Never commit it.

# Tests
cargo test -p proto
```

Debug aid: `yansi 127.0.0.1 --drop-pct 5` simulates 5 % packet loss on loopback.
`yansi-host dump out.h264` checks capture and encoding without a network.
Remote-path testing on one machine: `YANSI_NO_LAN=1` skips the local network,
`YANSI_RELAY_ONLY=1` forces the relay, `YANSI_DEBUG=1` prints bitrate-control stats.

## Uninstall

```sh
./scripts/uninstall_host.sh          # add --purge to delete paired devices and settings too
```

Then remove *Yansi Host* from Screen Recording and Accessibility in System Settings.

## Roadmap

- Hardware H.264 decoding on Windows (Media Foundation / D3D11)
- Audio streaming (ScreenCaptureKit audio + Opus)
- Remote cursor shape
- Windows host: hardware encoding (Media Foundation), real cursor shape, secure desktop
- Linux host and client
- Images and files in the clipboard
- iOS client

## Licensing notes

Yansi is MIT licensed (see [LICENSE](LICENSE)). The client binaries include
[OpenH264](https://github.com/cisco/openh264) (BSD-2-Clause), compiled from source.
Remote access uses [iroh](https://github.com/n0-computer/iroh) (MIT/Apache-2.0).
Cisco's H.264 patent license covers only Cisco-distributed OpenH264 binaries, not this build.
Check whether H.264 patent licensing applies to how you use it.
