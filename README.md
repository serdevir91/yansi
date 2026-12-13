# Yansi

Low-latency remote desktop for your own Mac over your home Wi-Fi or LAN, written in Rust.
The Mac streams its screen as hardware-encoded H.264. You control it from a Windows PC
(or another Mac) with mouse and keyboard. It works like Parsec, but there is no account,
no cloud relay and no third-party server: the client connects straight to your Mac.

> **Status: v0.1, early.** The video and input path works. Audio, clipboard sync and
> hardware decoding on Windows are not done yet (see [Roadmap](#roadmap)).

## Features

- **Low latency.** ScreenCaptureKit frames go straight into the VideoToolbox hardware encoder
  with no copies. The encoder runs in low-latency rate-control mode with no B-frames.
  Video goes over UDP and every frame is shown as soon as it is decoded, with no jitter buffer.
- **High bitrate on Wi-Fi.** Packets are paced so Wi-Fi queues don't overflow. Reed-Solomon
  forward error correction rebuilds lost packets without a round trip. If a frame still can't
  be rebuilt, the client asks for a fresh keyframe instead of showing a corrupted picture.
- **Encrypted and authenticated.** A 256-bit pairing key secures the session.
  All traffic, video and input alike, is encrypted with ChaCha20-Poly1305.
- **Full control.** Mouse, double-click, drag, scroll (wheel and touchpad) and keyboard.
  Keys are sent by physical position, so any layout works when both sides use the same one.
  An optional Ctrl↔Cmd swap helps Windows users.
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
- The client sends authenticated "punch" packets. The host streams only to the address of
  the latest valid punch, and a replayed or forged packet is ignored.

## Security model

Read this before you install. The host lets a remote machine **see your screen and control
your Mac**.

- The host does nothing until a client proves it has the pairing key. Without the key a
  connection learns nothing and is dropped. At most 4 unauthenticated connections are kept,
  and each failed attempt waits 1 second.
- The key is stored only on the Mac at `~/Library/Application Support/Yansi/key`, mode `0600`.
  On the client it lives in `yansi.cfg`. **Treat it like a password.** Anyone with the key who
  can reach port 9300 can control your Mac.
- If you think the key leaked, run `yansi-host rotate-key`. Old clients stop working at once.
- **Use it on networks you trust (home LAN, or a VPN such as Tailscale/WireGuard).**
  Do **not** forward port 9300 on your router to the internet.
- Use `--bind <LAN-IP>` to listen on one network interface only.
- The client has a `--view-only` mode that never sends input.
- The host runs as your user (a LaunchAgent), not as root. It needs the **Screen Recording**
  and **Accessibility** permissions, and you can withdraw them at any time in
  System Settings.

## Requirements

- **Host:** a Mac with Apple Silicon, macOS 13 or newer.
- **Client:** Windows 10/11 x64 with a DirectX 12 or Vulkan capable GPU, or a Mac with
  Apple Silicon.
- Both devices on the same network. Discovery uses a UDP broadcast on port 9300. 5 GHz or 6 GHz Wi-Fi, or Ethernet on the Mac, is
  recommended.

## Install

### 1. Mac (host)

Download `yansi-host-<version>-macos-arm64.tar.gz` from
[Releases](../../releases), then:

```sh
tar xzf yansi-host-*-macos-arm64.tar.gz
cd yansi-host-*-macos-arm64
./scripts/install_host.sh ./yansi-host
```

The script:

- creates a local self-signed code-signing identity in its own keychain, so macOS keeps your
  permission choices across updates; nothing is uploaded anywhere,
- installs `~/Applications/Yansi Host.app`,
- starts it as a LaunchAgent, which runs at login and restarts if it stops. The log is
  `~/Library/Logs/yansi-host.log`.

Then, in **System Settings > Privacy & Security**:

1. **Screen Recording:** turn on *Yansi Host*.
2. **Accessibility:** turn on *Yansi Host*. Use `+` to add `~/Applications/Yansi Host.app`
   if it is not listed.
3. If the macOS **firewall** is on: **Network > Firewall > Options** → add *Yansi Host* →
   *Allow incoming connections*.

Print the pairing key:

```sh
"$HOME/Applications/Yansi Host.app/Contents/MacOS/yansi-host" key
```

Find the Mac's IP address in **System Settings > Wi-Fi (or Ethernet) > Details**. Setting a
DHCP reservation on your router keeps this address from changing.

### 2. Windows (client)

1. Download `yansi-<version>-windows-x64.zip` from [Releases](../../releases) and extract it.
2. Double-click `yansi.exe`. SmartScreen warns about unsigned programs: choose
   *More info > Run anyway*. If the firewall asks, allow *Private networks*.
3. On first start a setup window lists the Macs running Yansi Host on your network
   (or asks for the IP address) and asks for the pairing key. Paste it with a right-click.
   Both are saved to `yansi.cfg` next to the program; edit that file later to change settings.

You can also pass settings on the command line instead of using `yansi.cfg`:

```
yansi.exe 192.168.1.20 --key <64-hex-key> --bitrate 50 --fps 60
```

### macOS client

Use `yansi-<version>-macos-arm64.tar.gz`. It reads `yansi.cfg` from the same folder, or
takes the same command-line arguments (`YANSI_KEY` also works as an environment variable).

## Usage

| Hotkey | Action |
|---|---|
| `Ctrl+Alt+Shift+F` | Toggle fullscreen |
| `Ctrl+Alt+Shift+Q` | Quit |

The window title shows fps, received Mbit/s, round-trip time, estimated latency
(capture to display), decode time, frames rebuilt by FEC and frames lost.

### Client options (`yansi.cfg` key or command-line flag)

| Setting | Default | Meaning |
|---|---|---|
| `host` | – | Mac address, `ip` or `ip:port` |
| `key` | – | Pairing key (64 hex characters) |
| `bitrate` | 40 (example cfg: 50) | Video bitrate in Mbit/s |
| `fps` | 60 | Frame rate cap |
| `fec` | 10 | Extra error-correction packets in %. Raise to 20–30 on a noisy network |
| `swap_ctrl_cmd` | false | Ctrl acts as Cmd (Ctrl+C/V/Z…) |
| `iso_swap` | false | Swap the `<>` key and the key under Esc on ISO keyboards |
| `fullscreen` | false | Start fullscreen |
| `vsync` | false | Smoother output, about one frame more latency |
| `--view-only` | off | Watch only, send no input |

### Host options

```
yansi-host [--port 9300] [--bind 0.0.0.0] [--display 0] [--scale 1.0] [--show-cursor] [--pace-mbps 0]
yansi-host key | rotate-key | check | dump <file.h264> --seconds 5
```

The installed LaunchAgent runs the host with the default options. To change them, edit
`ProgramArguments` in `~/Library/LaunchAgents/com.erdevirlabs.yansi.host.plist`.

## Tips for low latency

- Put the Mac on Ethernet if you can. Then only one Wi-Fi hop is left.
- Use 5 GHz or 6 GHz Wi-Fi, and stay close to the access point.
- If you see `lost` counts, raise `fec`. If you see stutter, lower `bitrate`.
- Decode time above about 8 ms on Windows means the CPU decoder is the bottleneck. Lower the
  bitrate or the host `--scale` (hardware decoding is on the roadmap).

## Build from source

```sh
# Host + macOS client (on a Mac)
cargo build --release -p host -p client
./scripts/install_host.sh            # builds and installs the host

# Windows client, cross-compiled on macOS
brew install mingw-w64 nasm
rustup target add x86_64-pc-windows-gnu
./scripts/build_windows.sh           # -> dist/windows/yansi.exe

# Tests
cargo test -p proto
```

Debug aids: `yansi --view-only --drop-pct 5 127.0.0.1` simulates 5 % packet loss on loopback.
`yansi-host dump out.h264` checks capture and encoding without a network.

## Uninstall

```sh
./scripts/uninstall_host.sh          # add --purge to delete the pairing key too
```

Then remove *Yansi Host* from Screen Recording and Accessibility in System Settings.

## Roadmap

- Hardware H.264 decoding on Windows (Media Foundation / D3D11)
- Audio streaming (ScreenCaptureKit audio + Opus)
- Clipboard sync
- Remote cursor shape
- Capturing the Windows key and Alt+Tab while focused

## Licensing notes

Yansi is MIT licensed (see [LICENSE](LICENSE)). The client binaries include
[OpenH264](https://github.com/cisco/openh264) (BSD-2-Clause), compiled from source.
Cisco's H.264 patent license covers only Cisco-distributed OpenH264 binaries, not this build.
Check whether H.264 patent licensing applies to how you use it.
