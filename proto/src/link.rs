//! Pairing link: what a host's QR code contains.
//!
//! `yansi://pair?c=482913&n=Studio%20Mac&a=192.168.1.20:9300,10.0.0.4:9300&r=<remote id>`
//!
//! It only carries what a person would otherwise type (address or Remote ID, and the 6-digit
//! code), so a scan runs the normal SPAKE2 pairing and older hosts and clients still fit.
//! The same format, with a device id and key instead of a code, is the "offer" a phone sends
//! inside the encrypted pairing channel so the other side can open the phone's screen later.

use crate::pair::{hex, normalize_code, unhex};
use anyhow::{bail, Context, Result};

pub const SCHEME: &str = "yansi://pair?";
/// Addresses kept from a link (a computer with many virtual adapters has more).
pub const MAX_ADDRS: usize = 6;
const MAX_LEN: usize = 2048;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PairLink {
    /// Shown to the user before pairing.
    pub name: String,
    /// 6 digits; empty in an offer.
    pub code: String,
    /// "ip:port", best first.
    pub addrs: Vec<String>,
    /// iroh endpoint id, empty when remote access is off.
    pub remote_id: String,
    /// Offers only: device id and key the host already stored for the receiver.
    pub grant: Option<([u8; 16], [u8; 32])>,
}

fn pct(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~:,".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn unpct(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hexed = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        match hexed.and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(v) => {
                o.push(v);
                i += 3;
            }
            None => {
                o.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// True if `s` looks like a Yansi pairing link (for fields that take an address or a link).
pub fn is_link(s: &str) -> bool {
    s.trim().get(..SCHEME.len()).is_some_and(|p| p.eq_ignore_ascii_case(SCHEME))
}

impl PairLink {
    pub fn encode(&self) -> String {
        let mut p: Vec<String> = Vec::new();
        if !self.code.is_empty() {
            p.push(format!("c={}", pct(&self.code)));
        }
        p.push(format!("n={}", pct(&self.name)));
        if !self.addrs.is_empty() {
            p.push(format!("a={}", pct(&self.addrs[..self.addrs.len().min(MAX_ADDRS)].join(","))));
        }
        if !self.remote_id.is_empty() {
            p.push(format!("r={}", self.remote_id));
        }
        if let Some((id, key)) = &self.grant {
            p.push(format!("d={}&k={}", hex(id), hex(key)));
        }
        format!("{SCHEME}{}", p.join("&"))
    }

    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        if !is_link(s) || s.len() > MAX_LEN {
            bail!("this is not a Yansi pairing code");
        }
        let mut l = PairLink::default();
        let (mut id, mut key) = (None, None);
        for part in s[SCHEME.len()..].split('&') {
            let Some((k, v)) = part.split_once('=') else { continue };
            let v = unpct(v);
            match k {
                "c" => l.code = normalize_code(&v).context("the pairing code in this link is broken")?,
                // No control characters: the name is shown in dialogs and logs.
                "n" => l.name = v.chars().filter(|c| !c.is_control()).take(64).collect::<String>().trim().to_string(),
                "a" => {
                    l.addrs = v
                        .split(',')
                        .filter(|a| a.parse::<std::net::SocketAddr>().is_ok())
                        .take(MAX_ADDRS)
                        .map(String::from)
                        .collect()
                }
                "r" if v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()) => l.remote_id = v.to_lowercase(),
                "d" => id = unhex::<16>(&v),
                "k" => key = unhex::<32>(&v),
                _ => {} // newer versions may add fields
            }
        }
        l.grant = id.zip(key);
        if l.addrs.is_empty() && l.remote_id.is_empty() {
            bail!("this pairing code has no address in it");
        }
        if l.name.is_empty() {
            l.name = "Device".into();
        }
        Ok(l)
    }
}

/// Order addresses for a link: real LAN ranges first, VPN and virtual adapters (172.16/12 is
/// mostly Docker, WSL and Hyper-V; 100.64/10 is Tailscale) last.
pub fn sort_lan(ips: &mut [std::net::Ipv4Addr]) {
    ips.sort_by_key(|ip| match ip.octets() {
        [192, 168, ..] => 0,
        [10, ..] => 1,
        [172, 16..=31, ..] => 3,
        [100, 64..=127, ..] => 4,
        _ => 2,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let l = PairLink {
            name: "Soner'in Mac'i & ğüş%".into(),
            code: "048213".into(),
            addrs: vec!["192.168.1.20:9300".into(), "[fe80::1]:9300".into()],
            remote_id: "ab".repeat(32),
            grant: None,
        };
        assert_eq!(PairLink::parse(&l.encode()).unwrap(), l);
        let offer = PairLink { code: String::new(), grant: Some(([7; 16], [9; 32])), ..l };
        assert_eq!(PairLink::parse(&offer.encode()).unwrap(), offer);
    }

    #[test]
    fn rejects_rubbish() {
        for s in ["", "https://example.com", "yansi://pair?", "yansi://pair?c=123456&n=x", "yansi://pair?c=12&a=1.2.3.4:5", "yansi://pair?a=evil.example:1", "yansı://pair?é"] {
            assert!(PairLink::parse(s).is_err(), "{s}");
        }
        // A bad percent escape or a multi-byte character after it must not panic.
        assert!(PairLink::parse("YANSI://pair?n=%ğ%&a=1.2.3.4:5&zz=1").is_ok());
    }
}
