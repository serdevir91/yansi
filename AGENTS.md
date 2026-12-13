# Yansi: agent notes

Low-latency remote desktop: macOS host, Windows/macOS client, same LAN. Rust workspace.
Personal/LAN tool, not a store app (no IAP/review/update baseline).

## Layout
- `proto/`: shared protocol. `crypto.rs` (PSK + HKDF, ChaCha20-Poly1305, sealed TCP framing),
  `msg.rs` (control messages), `fec.rs` (frame -> 1180-byte shards, Reed-Solomon FEC, reassembly).
- `host/` (`yansi-host`, macOS only): `capture.rs` ScreenCaptureKit NV12 -> `vt.rs` VideoToolbox
  H.264 (ConstrainedHigh, low-latency rate control, no B-frames, IDR only on request) ->
  `main.rs` packetise + seal + token-bucket pacing over UDP. `input.rs` injects CGEvents.
- `client/` (`yansi`, Windows + macOS): `net.rs` TCP control + UDP receive/FEC/loss -> keyframe
  request, `main.rs` winit app + openh264 decode thread, `render.rs` wgpu I420 -> RGB (BT.709
  limited), `keymap.rs` physical key -> macOS kVK codes.

## Protocol
- One port (default 9300) for TCP control and UDP video.
- TCP: plaintext nonce exchange, then every message sealed; the first client message (Hello)
  proves the key. At most 4 unauthenticated connections; failed auth waits 1 s.
  Pings every 500 ms give RTT and the host-client clock offset.
- UDP: `kind u8 | counter u64` clear (AAD) + sealed payload. Client sends sealed punch packets;
  the host only streams to the address of the latest authenticated punch (counter must increase).
- Loss: incomplete frame (FEC could not rebuild) -> client drops until next keyframe and asks
  for one (max every 250 ms). The host re-encodes the last buffer when the screen is static,
  and does 2 refinement encodes after 150 ms idle.

## Commands
- Host install/update: `scripts/install_host.sh [prebuilt-yansi-host]` (signs
  `~/Applications/Yansi Host.app` with the local identity from `scripts/make_signing_identity.sh`,
  LaunchAgent `com.erdevirlabs.yansi.host`, log `~/Library/Logs/yansi-host.log`).
- Release artifacts: `scripts/release.sh <version>` -> `dist/release/` (Windows zip, macOS host
  tarball, macOS client). Needs `brew install mingw-w64 nasm` and the `x86_64-pc-windows-gnu` target.
- Tests: `cargo test -p proto`. Loopback: `YANSI_KEY=$(yansi-host key) target/release/yansi 127.0.0.1 --view-only`
  (`--drop-pct N` simulates loss). Never loop back without `--view-only` (mouse feedback loop).
- Encoder check without network: `yansi-host dump out.h264 --seconds 5`.

## Rules
- Permissions (Screen Recording, Accessibility) belong to the signed app bundle; keep the
  identity in `~/Library/Application Support/Yansi/signing/` so grants survive rebuilds. Never ad-hoc sign the bundle.
- The signing dir and `dist/` hold secrets (keychain password, configs with keys): never commit them.
  Release zips ship `yansi.cfg.example` only, never a real key.

## Next
Windows hardware decode (Media Foundation / D3D11) if openh264 is slow, audio (SCK audio + Opus),
clipboard sync, remote cursor shape, Win-key capture hook.
