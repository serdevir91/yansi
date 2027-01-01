# History

## Moved from AGENTS.md on 2026-12-17

- macOS (`platform/macos/osk.rs`): no public API (private `UAVirtualKeyboardSetEnabled` flips the pref
  but shows nothing; launching Assistive Control.app fails). Opens the System Settings pane link

## 1.1.0 (2027-01-02): any device to any device

- Android can share its screen (and be controlled, GitHub build only). Pairing by QR code or link; one scan pairs both ways.
- Viewers follow a phone that rotates, send text and show Back/Home/Recents.
- Same-name devices stay apart through a random install id.
- Fixed: bitrate stayed at the relay limit after the path became direct; Android 16 Back left the session open; the Windows host's first frame was black and capture ran at about half the chosen rate; host window listed wrong addresses with a fixed listen address.
- Tested: emulator to emulator, Mac viewer to emulator, emulator to Mac, emulator to Windows laptop (1080p60 on LAN), Windows viewer to emulator, lock screen (Android ends the sharing), Play build (view-only). Pairing and streaming between 1.0.6 and 1.1.0 (host and viewer, both ways) on loopback. Not tested: a real phone, Android below 16 (lint only), input on the Windows host, clipboard with a phone, connecting from an entry imported through the inbox, two different networks, `yansi-host pair` link on Windows after its fix.
