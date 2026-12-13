Yansi client for Windows

1. On the Mac, install Yansi Host (see the project README). It lives in the menu bar.
2. Run the setup (or double-click yansi.exe for the portable version). Windows SmartScreen may warn about an unsigned program:
   More info > Run anyway. When the firewall asks, allow Yansi on Private networks
   (needed to find the Mac and to receive the picture).
3. Your Mac appears under "Macs on this network". Click Pair.
   On the Mac: menu-bar icon > Pair New Device. Type the 6-digit code it shows.
   Done: from now on click Connect, at home or away. Away from home Yansi connects
   over the internet by itself (no port forwarding needed). The Mac must be awake.
   To pair from far away, type the Mac's Remote ID (host window > Remote access)
   under "Add a Mac" instead of an address.

While connected: F11 toggles fullscreen, Ctrl+Alt+Shift+M opens the menu (stats,
bitrate, disconnect), Ctrl+Alt+Shift+Q disconnects. All other keys, the Windows key and
Alt+Tab included, go to the Mac. Set the Mac's input source to the same layout as this
keyboard. Copied text is shared both ways (turn off under Settings > Clipboard).
Settings (bitrate, frame rate, keyboard) are in the Settings panel of the start screen.
Saved Macs and settings: %APPDATA%\Yansi\client.json (keep it private).

Yansi checks for updates when it starts (Settings > Updates). With the setup version,
"Update now" installs the new version and restarts Yansi.
