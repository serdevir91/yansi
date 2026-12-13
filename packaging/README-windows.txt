Yansi client for Windows

1. On the Mac, install Yansi Host (see the project README).
2. Double-click yansi.exe. Windows SmartScreen may warn about an unsigned program:
   More info > Run anyway. Allow it on Private networks if the firewall asks.
3. First start: a setup window lists the Macs it finds on your network and asks for
   the pairing key. On the Mac run in Terminal:
     "$HOME/Applications/Yansi Host.app/Contents/MacOS/yansi-host" key
   and paste the key (right-click pastes). Both are saved in yansi.cfg.

Hotkeys: Ctrl+Alt+Shift+F fullscreen, Ctrl+Alt+Shift+Q quit.
The title bar shows fps, Mbit/s, round-trip time, latency and decode time.
Keep yansi.cfg private: the key lets anyone on your network control your Mac.
