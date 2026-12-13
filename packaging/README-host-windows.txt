Yansi Host for Windows (x64, Windows 10/11) - EXPERIMENTAL

Shares this PC's screen, keyboard and mouse with your paired Yansi clients
(Windows, Mac, Android), on the local network or over the internet.

Install: run yansi-host-<version>-windows-x64-installer.exe (no admin rights needed),
or start yansi-host.exe from the portable zip. When Windows Firewall asks, allow
Yansi Host on private networks.

Pair a device: tray icon > Pair, or "Pair new device" in the window, then type the
6-digit code in Yansi on the other device. From a terminal: yansi-host.exe pair

Keys: Cmd on a Mac client (or Ctrl with "Ctrl works as Cmd") acts as Ctrl,
Option as Alt, Control as the Windows key.

Not possible (Windows rule for normal apps): the lock screen, UAC prompts and apps
running as administrator. The mouse pointer is drawn as a plain arrow. Video is
encoded in software (openh264), so high resolutions at high fps need a fast CPU.

Settings, paired devices, keys and host.log live in %APPDATA%\Yansi Host.
