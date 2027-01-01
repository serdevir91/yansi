//! Pairing with a short code (SPAKE2 password-authenticated key exchange).
//!
//! The host shows a 6-digit code. Both sides run SPAKE2 with it over TCP; a passive
//! eavesdropper learns nothing and an active attacker gets exactly one guess per attempt
//! (the host cancels the code after a few wrong tries). On success the host hands the
//! client a fresh per-device key, sealed under the SPAKE2 session key.

use crate::crypto::{self, ct_eq};
use crate::link::PairLink;
use anyhow::{bail, Context, Result};
use chacha20poly1305::{ChaCha20Poly1305, Key, KeyInit};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::io::{Read, Write};
use std::net::TcpStream;

pub const CODE_DIGITS: usize = 6;
const ID_CLIENT: &[u8] = b"yansi-client";
const ID_HOST: &[u8] = b"yansi-host";
const CH_PAIR: u32 = 3;

/// What a client keeps after pairing.
pub struct Paired {
    pub device_id: [u8; 16],
    pub key: [u8; 32],
    pub host_name: String,
    /// Key of the finished exchange, for `client_offer`.
    aead: ChaCha20Poly1305,
}

/// Normalise user input ("482 913", "482-913") to digits.
pub fn normalize_code(code: &str) -> Option<String> {
    let d: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    (d.len() == CODE_DIGITS).then_some(d)
}

pub fn new_code() -> String {
    let n = rand::thread_rng().next_u32() % 1_000_000;
    format!("{n:06}")
}

struct Derived {
    confirm_client: [u8; 32],
    confirm_host: [u8; 32],
    aead: ChaCha20Poly1305,
}

fn derive(k: &[u8]) -> Derived {
    let hk = Hkdf::<Sha256>::new(Some(b"yansi pair v1"), k);
    let mut c = [0u8; 32];
    let mut h = [0u8; 32];
    let mut a = [0u8; 32];
    hk.expand(b"confirm client", &mut c).expect("hkdf");
    hk.expand(b"confirm host", &mut h).expect("hkdf");
    hk.expand(b"aead", &mut a).expect("hkdf");
    Derived { confirm_client: c, confirm_host: h, aead: ChaCha20Poly1305::new(Key::from_slice(&a)) }
}

fn read_spake_msg(s: &mut TcpStream) -> Result<Vec<u8>> {
    let mut m = vec![0u8; 33];
    s.read_exact(&mut m)?;
    Ok(m)
}

/// Client side. Call after `client_handshake(.., MODE_PAIR, ..)`.
pub fn client_pair(s: &mut TcpStream, code: &str, device_name: &str) -> Result<Paired> {
    let code = normalize_code(code).context("the code has 6 digits")?;
    let (st, msg) = Spake2::<Ed25519Group>::start_a(&Password::new(code.as_bytes()), &Identity::new(ID_CLIENT), &Identity::new(ID_HOST));
    let name = device_name.as_bytes();
    let name = &name[..name.len().min(64)];
    let mut out = msg;
    out.push(name.len() as u8);
    out.extend_from_slice(name);
    s.write_all(&out)?;
    let host_msg = read_spake_msg(s).context("the other device is not waiting for a pairing code (press Pair there first)")?;
    let k = st.finish(&host_msg).map_err(|_| anyhow::anyhow!("pairing failed"))?;
    let d = derive(&k);
    s.write_all(&d.confirm_client)?;
    let mut status = [0u8; 1];
    s.read_exact(&mut status).context("pairing failed")?;
    if status[0] != 1 {
        bail!("wrong code");
    }
    let mut tag = [0u8; 32];
    s.read_exact(&mut tag)?;
    if !ct_eq(&tag, &d.confirm_host) {
        bail!("the other device could not prove it knows the code");
    }
    let mut len = [0u8; 2];
    s.read_exact(&mut len)?;
    let mut ct = vec![0u8; u16::from_le_bytes(len) as usize];
    s.read_exact(&mut ct)?;
    let pt = crypto::open(&d.aead, CH_PAIR, 0, b"grant", &ct)?;
    if pt.len() < 48 {
        bail!("bad pairing grant");
    }
    let mut device_id = [0u8; 16];
    device_id.copy_from_slice(&pt[..16]);
    let mut key = [0u8; 32];
    key.copy_from_slice(&pt[16..48]);
    Ok(Paired { device_id, key, host_name: String::from_utf8_lossy(&pt[48..]).into_owned(), aead: d.aead })
}

/// Client side, optional, right after `client_pair`: let the host open *this* device's screen
/// too, so one scan pairs both directions. True if the host kept it; hosts up to 1.0.6 close
/// the connection after the grant, which reads as false.
pub fn client_offer(s: &mut TcpStream, p: &Paired, offer: &PairLink) -> bool {
    let ct = crypto::seal(&p.aead, CH_PAIR, 1, b"offer", offer.encode().as_bytes());
    let mut out = (ct.len() as u16).to_le_bytes().to_vec();
    out.extend_from_slice(&ct);
    let mut ack = [0u8; 1];
    s.write_all(&out).is_ok() && s.read_exact(&mut ack).is_ok() && ack[0] == 1
}

/// Host side of `client_offer`. None = the client sent nothing (it just closes).
pub fn host_offer(s: &mut TcpStream, aead: &ChaCha20Poly1305) -> Option<PairLink> {
    let mut len = [0u8; 2];
    s.read_exact(&mut len).ok()?;
    let mut ct = vec![0u8; (u16::from_le_bytes(len) as usize).min(4096)];
    s.read_exact(&mut ct).ok()?;
    let pt = crypto::open(aead, CH_PAIR, 1, b"offer", &ct).ok()?;
    PairLink::parse(std::str::from_utf8(&pt).ok()?).ok().filter(|l| l.grant.is_some())
}

/// Tell the client whether its offer was stored.
pub fn host_offer_ack(s: &mut TcpStream, kept: bool) {
    let _ = s.write_all(&[kept as u8]);
}

pub enum HostPairResult {
    /// New device: (name, id, key); `aead` reads an offer that may follow (`host_offer`).
    Paired { name: String, device_id: [u8; 16], key: [u8; 32], aead: ChaCha20Poly1305 },
    WrongCode,
}

/// Host side. Call after `host_handshake` returned MODE_PAIR and a code is active.
pub fn host_pair(s: &mut TcpStream, code: &str, host_name: &str) -> Result<HostPairResult> {
    let client_msg = read_spake_msg(s)?;
    let mut nlen = [0u8; 1];
    s.read_exact(&mut nlen)?;
    let mut name = vec![0u8; nlen[0] as usize];
    s.read_exact(&mut name)?;
    let name = String::from_utf8_lossy(&name).trim().to_string();
    let (st, msg) = Spake2::<Ed25519Group>::start_b(&Password::new(code.as_bytes()), &Identity::new(ID_CLIENT), &Identity::new(ID_HOST));
    s.write_all(&msg)?;
    let Ok(k) = st.finish(&client_msg) else {
        let _ = s.write_all(&[0]);
        return Ok(HostPairResult::WrongCode);
    };
    let d = derive(&k);
    let mut tag = [0u8; 32];
    s.read_exact(&mut tag)?;
    if !ct_eq(&tag, &d.confirm_client) {
        let _ = s.write_all(&[0]);
        return Ok(HostPairResult::WrongCode);
    }
    let mut device_id = [0u8; 16];
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut device_id);
    rand::thread_rng().fill_bytes(&mut key);
    let mut pt = Vec::with_capacity(48 + host_name.len());
    pt.extend_from_slice(&device_id);
    pt.extend_from_slice(&key);
    pt.extend_from_slice(host_name.as_bytes());
    let ct = crypto::seal(&d.aead, CH_PAIR, 0, b"grant", &pt);
    let mut out = vec![1u8];
    out.extend_from_slice(&d.confirm_host);
    out.extend_from_slice(&(ct.len() as u16).to_le_bytes());
    out.extend_from_slice(&ct);
    s.write_all(&out)?;
    Ok(HostPairResult::Paired { name: if name.is_empty() { "Device".into() } else { name }, device_id, key, aead: d.aead })
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let s = s.trim();
    if s.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{client_handshake, host_handshake, MODE_PAIR};
    use std::net::TcpListener;

    fn run(host_code: &str, client_code: &str) -> (Result<Paired>, bool) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let hc = host_code.to_string();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let hello = host_handshake(&mut s).unwrap();
            assert_eq!(hello.mode, MODE_PAIR);
            match host_pair(&mut s, &hc, "Test Mac").unwrap() {
                HostPairResult::Paired { name, key, aead, .. } => {
                    assert_eq!(name, "PC");
                    let o = host_offer(&mut s, &aead).expect("offer");
                    assert_eq!((o.name.as_str(), o.grant), ("Phone", Some(([1; 16], [2; 32]))));
                    host_offer_ack(&mut s, true);
                    Some(key)
                }
                HostPairResult::WrongCode => None,
            }
        });
        let mut c = TcpStream::connect(addr).unwrap();
        client_handshake(&mut c, MODE_PAIR, &[0; 16]).unwrap();
        let r = client_pair(&mut c, client_code, "PC");
        if let Ok(p) = &r {
            let l = PairLink { name: "Phone".into(), addrs: vec!["10.0.0.2:9300".into()], grant: Some(([1; 16], [2; 32])), ..Default::default() };
            assert!(client_offer(&mut c, p, &l));
        }
        let host_key = h.join().unwrap();
        if let (Ok(p), Some(k)) = (&r, host_key) {
            assert_eq!(p.key, k);
            assert_eq!(p.host_name, "Test Mac");
        }
        (r, host_key.is_some())
    }

    #[test]
    fn right_code_pairs() {
        let (r, ok) = run("123456", "123 456");
        assert!(r.is_ok() && ok);
    }

    #[test]
    fn wrong_code_fails() {
        let (r, ok) = run("123456", "123457");
        assert!(r.is_err() && !ok);
    }
}
