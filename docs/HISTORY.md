# History

## Moved from AGENTS.md on 2026-12-17

- macOS (`platform/macos/osk.rs`): no public API (private `UAVirtualKeyboardSetEnabled` flips the pref
  but shows nothing; launching Assistive Control.app fails). Opens the System Settings pane link
