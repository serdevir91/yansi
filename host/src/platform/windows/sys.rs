//! Windows system glue: paths, computer name, keep-awake, restart, DPI, console, log file.

use std::io::Write as _;
use std::path::PathBuf;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Networking::WinSock::{setsockopt, SOCKET, SOL_SOCKET, SO_RCVBUF, SO_SNDBUF};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};

/// What the UI calls this computer ("reach this PC").
pub const MACHINE: &str = "PC";
/// No permission prompts on Windows (a normal user process may capture and inject).
pub const NEEDS_PERMISSIONS: bool = false;

/// Set by `restart()`: the new process waits for the old one (this PID) to exit first.
const RESTART_WAIT_ENV: &str = "YANSI_HOST_RESTART_WAIT";

/// %APPDATA%\Yansi Host. %APPDATA% is only readable by this user (and admins/SYSTEM), which
/// is what keeps the key files private here (no chmod on Windows).
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        home.join("AppData").join("Roaming")
    });
    base.join("Yansi Host")
}

/// Write a file atomically in the (per-user) data dir.
pub fn write_private(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    // Replaces an existing file (MoveFileExW with MOVEFILE_REPLACE_EXISTING).
    std::fs::rename(tmp, path)
}

pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "PC".into())
}

/// (screen capture, input injection): always allowed for a normal desktop process.
pub fn check_permissions(_prompt: bool) -> (bool, bool) {
    (true, true)
}

/// Keeps the system and display awake while a client is connected, and wakes the display.
/// SetThreadExecutionState is per thread: create and drop this on the same (session) thread.
pub struct SessionAwake(std::marker::PhantomData<*const ()>);
impl SessionAwake {
    pub fn start() -> Self {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
            // A zero-length mouse move counts as user input and turns a sleeping display on.
            let nudge = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } },
            };
            SendInput(&[nudge], std::mem::size_of::<INPUT>() as i32);
        }
        Self(std::marker::PhantomData)
    }
}
impl Drop for SessionAwake {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

/// Prevent idle system sleep for the life of this process (remote access). The display may
/// sleep. Runs on its own thread because the request belongs to the calling thread.
pub fn keep_system_awake() {
    std::thread::spawn(|| {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        loop {
            std::thread::park();
        }
    });
}

/// Start a new copy and exit. Like the macOS exec, the copy gets no arguments (so its window
/// shows). It waits for this process to end before its single-instance check, so it does not
/// mistake us for a running host.
pub fn restart() -> ! {
    super::ipc::cleanup();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("yansi-host.exe"));
    let spawned = std::process::Command::new(exe)
        .env(RESTART_WAIT_ENV, std::process::id().to_string())
        .spawn();
    if let Err(e) = spawned {
        eprintln!("restart failed: {e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// Process setup before anything else: per-monitor DPI awareness (so capture sizes, desktop
/// coordinates and SendInput all use physical pixels), and the restart hand-over wait.
pub fn init_process() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if let Some(pid) = std::env::var(RESTART_WAIT_ENV).ok().and_then(|v| v.parse::<u32>().ok()) {
        // SAFETY: plain handle use, closed below.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 5000);
                let _ = CloseHandle(h);
            }
            std::env::remove_var(RESTART_WAIT_ENV);
        }
    }
}

/// Release builds are GUI apps without a console: attach to the console of the shell that
/// started us so `yansi-host pair` / `key` / `--help` print there. No-op from Explorer.
pub fn attach_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// Log sink: stderr (a console, if any) and %APPDATA%\Yansi Host\host.log (kept under 1 MB,
/// one old file as host.log.1).
pub fn log_line(line: &str) {
    eprintln!("{line}");
    let dir = data_dir();
    let p = dir.join("host.log");
    if std::fs::metadata(&p).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::rename(&p, dir.join("host.log.1"));
    }
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{line}");
    }
}

/// 4 MB UDP send/receive buffers: keyframes burst many packets at once.
pub fn set_socket_buffers(s: &std::net::UdpSocket) {
    use std::os::windows::io::AsRawSocket;
    let size = (4i32 * 1024 * 1024).to_ne_bytes();
    let sock = SOCKET(s.as_raw_socket() as usize);
    unsafe {
        setsockopt(sock, SOL_SOCKET, SO_SNDBUF, Some(&size));
        setsockopt(sock, SOL_SOCKET, SO_RCVBUF, Some(&size));
    }
}

/// The viewer keeps its files in %APPDATA%\Yansi, next to our "Yansi Host".
pub fn save_offer(offer: &proto::link::PairLink) -> bool {
    crate::platform::inbox::save(data_dir().with_file_name("Yansi"), offer)
}
