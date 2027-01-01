//! Sends input to a paired host without a window (test aid).
//! YANSI_DEV=<device id hex> YANSI_KEY=<key hex> cargo run -p clientcore --example drive -- <lan addr> [remote id]
//! Reads commands from stdin: tap X Y | long X Y MS | drag X0 Y0 X1 Y1 MS | wheel X Y DY | key CODE
//! | combo MOD CODE | text WORDS | clip WORDS | button N | sleep MS. X and Y are 0..1.
use clientcore::net::{self, Options, Target};
use proto::msg::{Msg, BTN_LEFT};
use std::io::BufRead;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let id = proto::pair::unhex::<16>(&std::env::var("YANSI_DEV")?).unwrap();
    let key = proto::pair::unhex::<32>(&std::env::var("YANSI_KEY")?).unwrap();
    let o = Options { bitrate_kbps: 8000, fps: 60, fec_pct: 10, view_only: false, drop_pct: 0, remote_kbps: 8000, relay: String::new() };
    let conn = net::connect(&Target { lan: &a[1], remote_id: a.get(2).map(|s| s.as_str()).unwrap_or(""), relay: "" }, &key, &id, &o)?;
    let nap = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    nap(1500);
    println!("connected, {}, phone: {}", conn.path_label(), conn.android.load(Relaxed));
    let send = |m: Msg| conn.ctrl.send(m).map_err(|_| anyhow::anyhow!("closed"));
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let (cmd, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
        let button = |button: u8, down: bool| send(Msg::MouseButton { button, down });
        match cmd {
            "tap" | "long" => {
                send(Msg::MouseMove { x: n[0], y: n[1] })?;
                button(BTN_LEFT, true)?;
                nap(if cmd == "long" { n[2] as u64 } else { 40 });
                button(BTN_LEFT, false)?;
            }
            "drag" => {
                send(Msg::MouseMove { x: n[0], y: n[1] })?;
                button(BTN_LEFT, true)?;
                let steps = (n[4] / 8.0).max(1.0);
                for i in 1..=steps as i32 {
                    let t = i as f32 / steps;
                    send(Msg::MouseMove { x: n[0] + (n[2] - n[0]) * t, y: n[1] + (n[3] - n[1]) * t })?;
                    nap(8);
                }
                button(BTN_LEFT, false)?;
            }
            "wheel" => {
                send(Msg::MouseMove { x: n[0], y: n[1] })?;
                send(Msg::Scroll { dx: 0.0, dy: n[2], pixels: false })?;
            }
            "key" | "combo" => {
                let codes: Vec<u16> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
                for c in &codes { send(Msg::Key { keycode: *c, down: true })?; }
                for c in codes.iter().rev() { send(Msg::Key { keycode: *c, down: false })?; }
            }
            "button" => { button(n[0] as u8, true)?; button(n[0] as u8, false)?; }
            "text" => send(Msg::Text { text: rest.into() })?,
            "clip" => send(Msg::Clipboard { text: rest.into() })?,
            "sleep" => nap(n[0] as u64),
            "" => {}
            _ => anyhow::bail!("unknown command {cmd}"),
        }
        nap(60);
    }
    nap(500);
    println!("frames {}, lost {}", conn.stats.frames_rx.load(Relaxed), conn.stats.frames_lost.load(Relaxed));
    conn.close();
    Ok(())
}
