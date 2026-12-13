use anyhow::{anyhow, bail, Context, Result};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;
use std::io::{Read, Write};
use std::net::TcpStream;

use crate::{MAGIC, VERSION};

pub const TAG_LEN: usize = 16;

/// Direction-specific AEAD keys derived from the pre-shared key and both nonces.
#[derive(Clone)]
pub struct SessionKeys {
    pub host_to_client: ChaCha20Poly1305,
    pub client_to_host: ChaCha20Poly1305,
}

impl SessionKeys {
    pub fn derive(psk: &[u8; 32], client_nonce: &[u8; 32], host_nonce: &[u8; 32]) -> Self {
        let mut salt = [0u8; 64];
        salt[..32].copy_from_slice(client_nonce);
        salt[32..].copy_from_slice(host_nonce);
        let hk = Hkdf::<Sha256>::new(Some(&salt), psk);
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        hk.expand(b"yansi v1 host->client", &mut a).expect("hkdf");
        hk.expand(b"yansi v1 client->host", &mut b).expect("hkdf");
        Self {
            host_to_client: ChaCha20Poly1305::new(Key::from_slice(&a)),
            client_to_host: ChaCha20Poly1305::new(Key::from_slice(&b)),
        }
    }
}

/// Nonce layout: 4-byte channel tag + 8-byte little-endian counter.
pub fn nonce(channel: u32, counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&channel.to_le_bytes());
    n[4..].copy_from_slice(&counter.to_le_bytes());
    *Nonce::from_slice(&n)
}

pub const CH_TCP: u32 = 1;
pub const CH_UDP: u32 = 2;

pub fn seal(c: &ChaCha20Poly1305, channel: u32, counter: u64, aad: &[u8], pt: &[u8]) -> Vec<u8> {
    c.encrypt(&nonce(channel, counter), Payload { msg: pt, aad })
        .expect("encrypt")
}

pub fn open(c: &ChaCha20Poly1305, channel: u32, counter: u64, aad: &[u8], ct: &[u8]) -> Result<Vec<u8>> {
    c.decrypt(&nonce(channel, counter), Payload { msg: ct, aad })
        .map_err(|_| anyhow!("authentication failed"))
}

pub fn random_nonce() -> [u8; 32] {
    let mut n = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut n);
    n
}

/// Client side of the plaintext nonce exchange. Returns (client_nonce, host_nonce).
pub fn client_handshake(s: &mut TcpStream) -> Result<([u8; 32], [u8; 32])> {
    let cn = random_nonce();
    let mut hello = Vec::with_capacity(38);
    hello.extend_from_slice(MAGIC);
    hello.extend_from_slice(&VERSION.to_le_bytes());
    hello.extend_from_slice(&cn);
    s.write_all(&hello)?;
    let mut resp = [0u8; 38];
    s.read_exact(&mut resp).context("host closed during handshake")?;
    if &resp[..4] != MAGIC {
        bail!("not a Yansi host");
    }
    let v = u16::from_le_bytes([resp[4], resp[5]]);
    if v != VERSION {
        bail!("protocol version mismatch (host {v}, client {VERSION})");
    }
    let mut hn = [0u8; 32];
    hn.copy_from_slice(&resp[6..]);
    Ok((cn, hn))
}

/// Host side of the plaintext nonce exchange. Returns (client_nonce, host_nonce).
pub fn host_handshake(s: &mut TcpStream) -> Result<([u8; 32], [u8; 32])> {
    let mut req = [0u8; 38];
    s.read_exact(&mut req)?;
    if &req[..4] != MAGIC {
        bail!("bad magic");
    }
    let v = u16::from_le_bytes([req[4], req[5]]);
    let hn = random_nonce();
    let mut resp = Vec::with_capacity(38);
    resp.extend_from_slice(MAGIC);
    resp.extend_from_slice(&VERSION.to_le_bytes());
    resp.extend_from_slice(&hn);
    s.write_all(&resp)?;
    if v != VERSION {
        bail!("client protocol version {v} != {VERSION}");
    }
    let mut cn = [0u8; 32];
    cn.copy_from_slice(&req[6..]);
    Ok((cn, hn))
}

/// Encrypted, length-prefixed message stream over TCP (one direction).
pub struct SealedWriter {
    pub stream: TcpStream,
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl SealedWriter {
    pub fn new(stream: TcpStream, cipher: ChaCha20Poly1305) -> Self {
        Self { stream, cipher, counter: 0 }
    }
    pub fn send(&mut self, pt: &[u8]) -> Result<()> {
        let ct = seal(&self.cipher, CH_TCP, self.counter, &[], pt);
        self.counter += 1;
        let mut buf = Vec::with_capacity(4 + ct.len());
        buf.extend_from_slice(&(ct.len() as u32).to_le_bytes());
        buf.extend_from_slice(&ct);
        self.stream.write_all(&buf)?;
        Ok(())
    }
}

pub struct SealedReader {
    pub stream: TcpStream,
    cipher: ChaCha20Poly1305,
    counter: u64,
}

impl SealedReader {
    pub fn new(stream: TcpStream, cipher: ChaCha20Poly1305) -> Self {
        Self { stream, cipher, counter: 0 }
    }
    pub fn recv(&mut self) -> Result<Vec<u8>> {
        let mut len = [0u8; 4];
        self.stream.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        if len > 1 << 20 {
            bail!("control message too large");
        }
        let mut ct = vec![0u8; len];
        self.stream.read_exact(&mut ct)?;
        let pt = open(&self.cipher, CH_TCP, self.counter, &[], &ct)?;
        self.counter += 1;
        Ok(pt)
    }
}
