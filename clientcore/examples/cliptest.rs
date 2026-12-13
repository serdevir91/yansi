//! Clipboard round trip against a running host (test aid).
//! cargo run -p clientcore --example cliptest -- <lan addr> <device id hex> <key hex>
use clientcore::net::{self, Options, Target};
use proto::msg::Msg;
use std::process::Command;
use std::time::{Duration, Instant};

fn pb_get() -> String {
    String::from_utf8_lossy(&Command::new("pbpaste").output().unwrap().stdout).into_owned()
}
fn pb_set(t: &str) {
    use std::io::Write;
    let mut c = Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(t.as_bytes()).unwrap();
    c.wait().unwrap();
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let id = proto::pair::unhex::<16>(&a[2]).unwrap();
    let key = proto::pair::unhex::<32>(&a[3]).unwrap();
    let o = Options { bitrate_kbps: 2000, fps: 10, fec_pct: 0, view_only: false, drop_pct: 0, remote_kbps: 0, relay: String::new() };
    let saved = pb_get();
    let conn = net::connect(&Target { lan: &a[1], remote_id: "", relay: "" }, &key, &id, &o)?;
    std::thread::sleep(Duration::from_millis(800));
    while conn.host_msgs.try_recv().is_ok() {}
    // client -> Mac
    conn.ctrl.send(Msg::Clipboard { text: "yansi clip test: çğış → Mac".into() })?;
    std::thread::sleep(Duration::from_millis(600));
    let now = pb_get();
    let to_mac = now == "yansi clip test: çğış → Mac";
    if !to_mac { println!("mac pasteboard unchanged: {}", now == saved); }
    // Mac -> client
    pb_set("yansi clip test: Mac → client ✓");
    let t = Instant::now();
    let mut to_client = false;
    while t.elapsed() < Duration::from_secs(3) {
        match conn.host_msgs.recv_timeout(Duration::from_millis(200)) {
            Ok(Msg::Clipboard { text }) => {
                to_client = text == "yansi clip test: Mac → client ✓";
                if !to_client { println!("got other clipboard text ({} bytes)", text.len()); }
                break;
            }
            Ok(m) => println!("other msg {:?}", std::mem::discriminant(&m)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => { println!("disconnected"); break; }
            Err(_) => {}
        }
    }
    pb_set(&saved);
    conn.close();
    println!("client->mac {to_mac}  mac->client {to_client}  restored {}", pb_get() == saved);
    Ok(())
}
