//! Shared wire protocol for Yansi (host <-> client).
//!
//! * TCP control channel: plaintext handshake (nonces), then every message is a
//!   length-prefixed ChaCha20-Poly1305 frame with an implicit counter nonce.
//! * UDP video channel: each datagram carries an explicit 64-bit counter, the
//!   rest is AEAD-sealed. Frames are split into Reed-Solomon FEC blocks.

pub mod crypto;
pub mod fec;
pub mod link;
pub mod msg;
pub mod pair;

pub const MAGIC: &[u8; 4] = b"YNSI";
pub const VERSION: u16 = 4;
pub const DEFAULT_PORT: u16 = 9300;
/// iroh ALPN for connections from outside the LAN (bumped with VERSION).
pub const REMOTE_ALPN: &[u8] = b"yansi/4";

/// Wall clock in microseconds since UNIX epoch.
pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// Parse a 64-char hex key into 32 bytes.
pub fn parse_key(hex: &str) -> anyhow::Result<[u8; 32]> {
    let hex = hex.trim();
    anyhow::ensure!(hex.len() == 64, "key must be 64 hex characters");
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)?;
    }
    Ok(out)
}

pub fn key_to_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}
