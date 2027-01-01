//! Single instance + commands from a second process, over TCP on 127.0.0.1.
//!
//! The running host listens on a random loopback port and writes "<port> <token>" to
//! %APPDATA%\Yansi Host\host.port (readable only by this user). A request must start with the
//! token, so other local users cannot open pairing or read the code, and a stale port file that
//! now points at another program is detected (no valid answer).
//! Request: 64-char token + 4-byte command (`show`, `pair`, `rstr`). Answer: the 6-digit pairing
//! code for `pair`, "ok" otherwise.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

fn port_file() -> PathBuf {
    super::sys::data_dir().join("host.port")
}

/// Send `cmd` to the running host and return its answer. Err = no host is running.
pub fn request(cmd: &[u8; 4], _reply: bool) -> std::io::Result<String> {
    let text = std::fs::read_to_string(port_file())?;
    let mut it = text.split_whitespace();
    let port: u16 = it.next().and_then(|p| p.parse().ok()).ok_or_else(|| std::io::Error::other("bad port file"))?;
    let token = it.next().ok_or_else(|| std::io::Error::other("bad port file"))?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(token.as_bytes())?;
    s.write_all(cmd)?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    // Only a real host answers like this (a stale port may now belong to another program).
    let valid = match cmd {
        b"pair" => out.len() == 6 && out.bytes().all(|b| b.is_ascii_digit()),
        b"link" => proto::link::is_link(&out),
        _ => out == "ok",
    };
    if !valid {
        return Err(std::io::Error::other("no valid answer from Yansi Host"));
    }
    Ok(if out == "ok" { String::new() } else { out })
}

/// Serve commands on a background thread. `handle` returns the reply, if any.
pub fn listen(handle: impl Fn(&[u8; 4]) -> Option<String> + Send + 'static) {
    let Ok(l) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) else { return };
    let Ok(port) = l.local_addr().map(|a| a.port()) else { return };
    let token = proto::key_to_hex(&proto::crypto::random_nonce());
    if super::sys::write_private(&port_file(), format!("{port} {token}\n").as_bytes()).is_err() {
        return;
    }
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
            let mut buf = vec![0u8; token.len() + 4];
            if c.read_exact(&mut buf).is_err() || buf[..token.len()] != *token.as_bytes() {
                continue;
            }
            let cmd: [u8; 4] = buf[token.len()..].try_into().unwrap();
            if &cmd == b"rstr" {
                // restart() does not return: answer first.
                let _ = c.write_all(b"ok");
                drop(c);
                handle(&cmd);
                continue;
            }
            let answer = handle(&cmd).unwrap_or_else(|| "ok".into());
            let _ = c.write_all(answer.as_bytes());
        }
    });
}

/// Remove the port file (on quit / restart).
pub fn cleanup() {
    let _ = std::fs::remove_file(port_file());
}
