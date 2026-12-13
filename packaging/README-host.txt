Yansi Host for macOS (Apple Silicon, macOS 13+)

Install:   ./scripts/install_host.sh ./yansi-host
Uninstall: ./scripts/uninstall_host.sh   (--purge also deletes paired devices and settings)

The installer signs the app locally, puts it in ~/Applications and opens its window.
Yansi Host then lives in the menu bar and starts at login (switch this off in its window).

First run: in the window, use "Open Settings" next to Screen Recording and Accessibility,
switch Yansi Host on, then click "Restart Yansi Host". If the macOS firewall is on,
allow incoming connections for Yansi Host.

Pair a computer: menu-bar icon > Pair New Device, then type the code in Yansi on the
other computer. Remove devices any time in the window.

Remote access (on by default): clients you paired can connect over the internet with no
port forwarding. The host window shows the Remote ID and whether it is online. Public
relays are slow (about 1 Mbit/s) and only used when no direct path can be made; you can
set your own iroh relay URL there, or switch remote access off for LAN only.
