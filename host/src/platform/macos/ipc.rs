//! Single instance + commands from a second process over a Unix socket in the data dir.
//! Commands are 4 bytes: `show`, `pair` (reply: the code), `rstr`.

use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn sock_path() -> PathBuf {
    super::sys::data_dir().join("host.sock")
}

/// Send `cmd` to the running host. With `reply`, wait up to 3 s for its answer.
/// Err = no host is running.
pub fn request(cmd: &[u8; 4], reply: bool) -> std::io::Result<String> {
    let mut s = UnixStream::connect(sock_path())?;
    let mut out = String::new();
    if !reply {
        let _ = s.write_all(cmd);
    } else {
        s.write_all(cmd)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.read_to_string(&mut out)?;
    }
    Ok(out)
}

/// Serve commands on a background thread. `handle` returns the reply, if any.
pub fn listen(handle: impl Fn(&[u8; 4]) -> Option<String> + Send + 'static) {
    let p = sock_path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::remove_file(&p);
    let Ok(l) = UnixListener::bind(&p) else { return };
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut buf = [0u8; 4];
            let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
            if c.read_exact(&mut buf).is_err() {
                continue;
            }
            if let Some(r) = handle(&buf) {
                let _ = c.write_all(r.as_bytes());
            }
        }
    });
}

/// Remove the socket (on quit / restart).
pub fn cleanup() {
    let _ = std::fs::remove_file(sock_path());
}
