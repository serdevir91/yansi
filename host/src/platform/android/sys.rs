//! Android system glue: app-private files, device name, keep-screen-on, log.

use super::{call, env, Op};
use std::path::PathBuf;

pub const MACHINE: &str = "phone";

/// App-private storage (only this app can read it; backups are off in the manifest).
pub fn data_dir() -> PathBuf {
    env().data_dir.clone()
}

pub fn write_private(path: &PathBuf, data: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, path)
}

pub fn computer_name() -> String {
    env().name.clone()
}

/// Keeps the screen on while a viewer is connected: Android ends screen sharing on lock.
pub struct SessionAwake;
impl SessionAwake {
    pub fn start() -> Self {
        call(Op::Awake, 1, 0, 0.0, 0.0, None);
        Self
    }
}
impl Drop for SessionAwake {
    fn drop(&mut self) {
        call(Op::Awake, 0, 0, 0.0, 0.0, None);
    }
}

/// The foreground service keeps the process alive.
pub fn keep_system_awake() {}

pub fn log_line(line: &str) {
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
    }
    if let Ok(t) = std::ffi::CString::new(line) {
        unsafe { __android_log_write(4, c"yansi-host".as_ptr(), t.as_ptr()) };
    }
}

pub fn set_socket_buffers(s: &std::net::UdpSocket) {
    use std::os::fd::AsRawFd;
    unsafe extern "C" {
        fn setsockopt(fd: i32, level: i32, name: i32, value: *const std::ffi::c_void, len: u32) -> i32;
    }
    const SOL_SOCKET: i32 = 1;
    const SO_SNDBUF: i32 = 7;
    const SO_RCVBUF: i32 = 8;
    let size: i32 = 2 * 1024 * 1024;
    for opt in [SO_SNDBUF, SO_RCVBUF] {
        unsafe { setsockopt(s.as_raw_fd(), SOL_SOCKET, opt, &size as *const i32 as *const std::ffi::c_void, 4) };
    }
}

pub fn save_offer(offer: &proto::link::PairLink) -> bool {
    call(Op::Offer, 0, 0, 0.0, 0.0, Some(&offer.encode())) == 1
}
