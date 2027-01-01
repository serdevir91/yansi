//! Control messages (sent over the sealed TCP channel).

use anyhow::{bail, Result};

#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    // client -> host
    /// `shard`: video shard payload bytes (0 = default `fec::SHARD`); remote links use less.
    Hello { bitrate_kbps: u32, fps: u16, fec_pct: u8, view_only: bool, shard: u16 },
    MouseMove { x: f32, y: f32 },
    MouseButton { button: u8, down: bool },
    /// Line deltas (wheel) when `pixels == false`, pixel deltas (touchpad) otherwise.
    Scroll { dx: f32, dy: f32, pixels: bool },
    Key { keycode: u16, down: bool },
    ReleaseAll,
    RequestKeyframe,
    SetBitrate { kbps: u32 },
    Ping { client_us: u64 },
    /// Type this text as-is (layout independent). Used by phone keyboards.
    Text { text: String },
    /// Clipboard text, both directions.
    Clipboard { text: String },
    // host -> client
    Welcome { width: u16, height: u16, udp_port: u16, session: u32 },
    Pong { client_us: u64, host_us: u64 },
    Bye { reason: String },
    /// Endpoint id for connecting from outside the LAN (empty = remote access off).
    RemoteInfo { id: String },
}

pub const BTN_LEFT: u8 = 0;
pub const BTN_RIGHT: u8 = 1;
pub const BTN_MIDDLE: u8 = 2;
pub const BTN_BACK: u8 = 3;
pub const BTN_FORWARD: u8 = 4;
/// Longest clipboard text sent (sealed frames are capped at 1 MB).
pub const MAX_CLIPBOARD: usize = 512 * 1024;
/// Pseudo key code (sent as `Msg::Key`, key down only): show or hide the host's own on-screen
/// keyboard (macOS Accessibility Keyboard, Windows osk.exe). Outside the kVK range, so a host
/// that predates it ignores it instead of dropping the session on an unknown message tag.
pub const KEY_TOGGLE_OSK: u16 = 0xF001;
/// Phone buttons, understood by Android hosts only.
pub const KEY_PHONE_BACK: u16 = 0xF002;
pub const KEY_PHONE_HOME: u16 = 0xF003;
pub const KEY_PHONE_RECENTS: u16 = 0xF004;
/// Sent in a second `RemoteInfo` by Android hosts: the viewer then types text instead of sending
/// key positions and shows the phone buttons. Older viewers skip ids that are not 64 hex digits.
pub const INFO_ANDROID: &str = "os=android";

struct W(Vec<u8>);
impl W {
    fn u8(&mut self, v: u8) -> &mut Self { self.0.push(v); self }
    fn u16(&mut self, v: u16) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    fn u32(&mut self, v: u32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    fn u64(&mut self, v: u64) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
    fn f32(&mut self, v: f32) -> &mut Self { self.0.extend_from_slice(&v.to_le_bytes()); self }
}

struct R<'a>(&'a [u8]);
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            bail!("short message");
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8> { Ok(self.take(1)?[0]) }
    fn u16(&mut self) -> Result<u16> { Ok(u16::from_le_bytes(self.take(2)?.try_into()?)) }
    fn u32(&mut self) -> Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into()?)) }
    fn u64(&mut self) -> Result<u64> { Ok(u64::from_le_bytes(self.take(8)?.try_into()?)) }
    fn f32(&mut self) -> Result<f32> { Ok(f32::from_le_bytes(self.take(4)?.try_into()?)) }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W(Vec::with_capacity(16));
        match self {
            Msg::Hello { bitrate_kbps, fps, fec_pct, view_only, shard } => {
                w.u8(1).u32(*bitrate_kbps).u16(*fps).u8(*fec_pct).u8(*view_only as u8).u16(*shard);
            }
            Msg::MouseMove { x, y } => { w.u8(2).f32(*x).f32(*y); }
            Msg::MouseButton { button, down } => { w.u8(3).u8(*button).u8(*down as u8); }
            Msg::Scroll { dx, dy, pixels } => { w.u8(4).f32(*dx).f32(*dy).u8(*pixels as u8); }
            Msg::Key { keycode, down } => { w.u8(5).u16(*keycode).u8(*down as u8); }
            Msg::ReleaseAll => { w.u8(6); }
            Msg::RequestKeyframe => { w.u8(7); }
            Msg::SetBitrate { kbps } => { w.u8(8).u32(*kbps); }
            Msg::Ping { client_us } => { w.u8(9).u64(*client_us); }
            Msg::Text { text } => {
                w.u8(10);
                w.0.extend_from_slice(text.as_bytes());
            }
            Msg::Clipboard { text } => {
                w.u8(11);
                w.0.extend_from_slice(text.as_bytes());
            }
            Msg::Welcome { width, height, udp_port, session } => {
                w.u8(64).u16(*width).u16(*height).u16(*udp_port).u32(*session);
            }
            Msg::Pong { client_us, host_us } => { w.u8(65).u64(*client_us).u64(*host_us); }
            Msg::Bye { reason } => {
                w.u8(66);
                w.0.extend_from_slice(reason.as_bytes());
            }
            Msg::RemoteInfo { id } => {
                w.u8(67);
                w.0.extend_from_slice(id.as_bytes());
            }
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> Result<Msg> {
        let mut r = R(b);
        Ok(match r.u8()? {
            1 => Msg::Hello { bitrate_kbps: r.u32()?, fps: r.u16()?, fec_pct: r.u8()?, view_only: r.u8()? != 0, shard: r.u16()? },
            2 => Msg::MouseMove { x: r.f32()?, y: r.f32()? },
            3 => Msg::MouseButton { button: r.u8()?, down: r.u8()? != 0 },
            4 => Msg::Scroll { dx: r.f32()?, dy: r.f32()?, pixels: r.u8()? != 0 },
            5 => Msg::Key { keycode: r.u16()?, down: r.u8()? != 0 },
            6 => Msg::ReleaseAll,
            7 => Msg::RequestKeyframe,
            8 => Msg::SetBitrate { kbps: r.u32()? },
            9 => Msg::Ping { client_us: r.u64()? },
            10 => Msg::Text { text: String::from_utf8_lossy(r.0).into_owned() },
            11 => Msg::Clipboard { text: String::from_utf8_lossy(r.0).into_owned() },
            64 => Msg::Welcome { width: r.u16()?, height: r.u16()?, udp_port: r.u16()?, session: r.u32()? },
            65 => Msg::Pong { client_us: r.u64()?, host_us: r.u64()? },
            66 => Msg::Bye { reason: String::from_utf8_lossy(r.0).into_owned() },
            67 => Msg::RemoteInfo { id: String::from_utf8_lossy(r.0).into_owned() },
            t => bail!("unknown message type {t}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let all = [
            Msg::Hello { bitrate_kbps: 40000, fps: 60, fec_pct: 15, view_only: true, shard: 1000 },
            Msg::MouseMove { x: 0.25, y: 0.75 },
            Msg::MouseButton { button: BTN_RIGHT, down: true },
            Msg::Scroll { dx: 0.0, dy: -3.0, pixels: false },
            Msg::Key { keycode: 55, down: false },
            Msg::ReleaseAll,
            Msg::RequestKeyframe,
            Msg::SetBitrate { kbps: 5 },
            Msg::Ping { client_us: 123 },
            Msg::Text { text: "ğüşİ @".into() },
            Msg::Clipboard { text: "copy".into() },
            Msg::Welcome { width: 1920, height: 1080, udp_port: 9300, session: 7 },
            Msg::Pong { client_us: 1, host_us: 2 },
            Msg::Bye { reason: "x".into() },
            Msg::RemoteInfo { id: "ab".into() },
        ];
        for m in all {
            assert_eq!(Msg::decode(&m.encode()).unwrap(), m);
        }
    }
}
