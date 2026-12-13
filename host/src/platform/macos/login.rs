//! "Start at login" via a per-user LaunchAgent.

use std::path::PathBuf;

pub const LABEL: &str = "com.erdevirlabs.yansi.host";

pub fn plist_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}

pub fn enabled() -> bool {
    plist_path().exists()
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Write the LaunchAgent. It takes effect at the next login; we do not
/// bootstrap it now because this process is already running.
pub fn enable() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>--background</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key>
  <dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardErrorPath</key><string>{}/Library/Logs/yansi-host.log</string>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy()),
        xml_escape(&home)
    );
    let p = plist_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, plist)
}

/// Remove the LaunchAgent. A job that is loaded right now stays loaded until
/// logout (booting it out would kill this very process when launchd started it).
pub fn disable() -> std::io::Result<()> {
    let p = plist_path();
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}
