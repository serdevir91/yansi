//! macOS system glue: paths, computer name, permissions, keep-awake, restart.

use std::path::PathBuf;

/// What the UI calls this computer ("reach this Mac").
pub const MACHINE: &str = "Mac";
/// Screen Recording + Accessibility must be granted by the user.
pub const NEEDS_PERMISSIONS: bool = true;

pub fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/Yansi")
}

/// Write a file only this user can read (0600), atomically.
pub fn write_private(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(tmp, path)
}

pub fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mac".into())
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// (Screen Recording, Accessibility). `prompt` asks macOS to show its permission dialogs.
pub fn check_permissions(prompt: bool) -> (bool, bool) {
    let mut screen = unsafe { CGPreflightScreenCaptureAccess() };
    if !screen && prompt {
        screen = unsafe { CGRequestScreenCaptureAccess() };
    }
    let ax = super::input::accessibility_trusted(prompt);
    (screen, ax)
}

/// Keeps the display awake (and wakes it) while a client is connected; ends on drop.
pub struct SessionAwake(Option<std::process::Child>);
impl SessionAwake {
    pub fn start() -> Self {
        Self(std::process::Command::new("/usr/bin/caffeinate").args(["-d", "-i", "-u"]).spawn().ok())
    }
}
impl Drop for SessionAwake {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Prevent idle system sleep for the life of this process (remote access). The display may sleep.
pub fn keep_system_awake() {
    let _ = std::process::Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .spawn();
}

/// Replace this process with a fresh copy (same PID, so launchd keeps tracking it).
pub fn restart() -> ! {
    use std::os::unix::process::CommandExt;
    super::ipc::cleanup();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("yansi-host"));
    let err = std::process::Command::new(exe).exec();
    eprintln!("restart failed: {err}");
    std::process::exit(1);
}

/// Nothing to prepare on macOS (Retina scaling is handled by CoreGraphics).
pub fn init_process() {}

/// CLI output goes to the terminal as usual.
pub fn attach_console() {}

/// Log sink: stderr, which the LaunchAgent sends to ~/Library/Logs/yansi-host.log.
pub fn log_line(line: &str) {
    eprintln!("{line}");
}

/// 4 MB UDP send/receive buffers: keyframes burst many packets at once.
pub fn set_socket_buffers(s: &std::net::UdpSocket) {
    use std::os::fd::AsRawFd;
    let size: LibcInt = 4 * 1024 * 1024;
    unsafe {
        setsockopt(s.as_raw_fd(), SOL_SOCKET, SO_SNDBUF, &size as *const _ as *const std::ffi::c_void, 4);
        setsockopt(s.as_raw_fd(), SOL_SOCKET, SO_RCVBUF, &size as *const _ as *const std::ffi::c_void, 4);
    }
}
type LibcInt = i32;
const SOL_SOCKET: i32 = 0xffff;
const SO_SNDBUF: i32 = 0x1001;
const SO_RCVBUF: i32 = 0x1002;
unsafe extern "C" {
    fn setsockopt(fd: i32, level: i32, name: i32, value: *const std::ffi::c_void, len: u32) -> i32;
}

/// Viewer and host share ~/Library/Application Support/Yansi.
pub fn save_offer(offer: &proto::link::PairLink) -> bool {
    crate::platform::inbox::save(data_dir(), offer)
}
