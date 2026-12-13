//! Frame <-> datagram packetisation with Reed-Solomon forward error correction.
//!
//! Datagram on the wire: `kind u8 | counter u64` (clear, AAD) + AEAD(payload).
//! Video payload: `ShardHeader` (22 bytes) + `SHARD` bytes of shard data.

use reed_solomon_erasure::galois_8::ReedSolomon;
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

pub const KIND_VIDEO: u8 = 1;
pub const KIND_PUNCH: u8 = 2;
/// LAN discovery request (client broadcast) and answer (host). The request is padded to
/// DISCOVER_LEN so an answer is never larger than the question (no amplification).
pub const KIND_DISCOVER: u8 = 3;
pub const KIND_ANNOUNCE: u8 = 4;
pub const DISCOVER_LEN: usize = 96;
pub const CLEAR_HDR: usize = 9;
/// Default shard payload bytes. Keeps datagrams <= 1227 bytes (fits Tailscale's 1280 MTU).
pub const SHARD: usize = 1180;
/// Smallest shard size a client may ask for (remote links with a small path MTU).
pub const MIN_SHARD: usize = 400;

/// Shard size to use for a client request (0 = default).
pub fn shard_size(requested: u16) -> usize {
    match requested {
        0 => SHARD,
        n => (n as usize).clamp(MIN_SHARD, SHARD),
    }
}
pub const MAX_DATA_SHARDS: usize = 64;
pub const SHARD_HDR: usize = 22;

pub const FLAG_KEYFRAME: u8 = 1;

#[derive(Debug, Clone, Copy)]
pub struct ShardHeader {
    pub frame_id: u32,
    pub flags: u8,
    pub block: u8,
    pub blocks: u8,
    pub shard: u8,
    pub data_shards: u8,
    pub parity_shards: u8,
    pub frame_len: u32,
    pub capture_us: u64,
}

impl ShardHeader {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.frame_id.to_le_bytes());
        out.push(self.flags);
        out.push(self.block);
        out.push(self.blocks);
        out.push(self.shard);
        out.push(self.data_shards);
        out.push(self.parity_shards);
        out.extend_from_slice(&self.frame_len.to_le_bytes());
        out.extend_from_slice(&self.capture_us.to_le_bytes());
    }
    fn read(b: &[u8]) -> Option<Self> {
        if b.len() < SHARD_HDR {
            return None;
        }
        Some(Self {
            frame_id: u32::from_le_bytes(b[0..4].try_into().ok()?),
            flags: b[4],
            block: b[5],
            blocks: b[6],
            shard: b[7],
            data_shards: b[8],
            parity_shards: b[9],
            frame_len: u32::from_le_bytes(b[10..14].try_into().ok()?),
            capture_us: u64::from_le_bytes(b[14..22].try_into().ok()?),
        })
    }
}

#[derive(Default)]
pub struct RsCache(HashMap<(usize, usize), ReedSolomon>);

impl RsCache {
    fn get(&mut self, d: usize, p: usize) -> &ReedSolomon {
        self.0
            .entry((d, p))
            .or_insert_with(|| ReedSolomon::new(d, p).expect("rs params"))
    }
}

pub fn parity_for(data_shards: usize, fec_pct: u8) -> usize {
    if fec_pct == 0 {
        return 0;
    }
    let p = (data_shards * fec_pct as usize).div_ceil(100).max(1);
    p.min(255 - data_shards)
}

/// Split one encoded frame into plaintext shard payloads (header + shard bytes).
pub fn packetize(
    rs: &mut RsCache,
    frame_id: u32,
    flags: u8,
    capture_us: u64,
    data: &[u8],
    fec_pct: u8,
    shard: usize,
) -> Vec<Vec<u8>> {
    let shard = shard.clamp(MIN_SHARD, SHARD);
    let total_shards = data.len().div_ceil(shard).max(1);
    let blocks = total_shards.div_ceil(MAX_DATA_SHARDS);
    assert!(blocks <= 255, "frame too large");
    let mut out = Vec::new();
    for b in 0..blocks {
        let first = b * MAX_DATA_SHARDS;
        let d = (total_shards - first).min(MAX_DATA_SHARDS);
        let p = parity_for(d, fec_pct);
        let mut shards: Vec<Vec<u8>> = (0..d + p)
            .map(|i| {
                let mut s = vec![0u8; shard];
                if i < d {
                    let start = (first + i) * shard;
                    if start < data.len() {
                        let end = (start + shard).min(data.len());
                        s[..end - start].copy_from_slice(&data[start..end]);
                    }
                }
                s
            })
            .collect();
        if p > 0 {
            rs.get(d, p).encode(&mut shards).expect("rs encode");
        }
        for (i, s) in shards.into_iter().enumerate() {
            let h = ShardHeader {
                frame_id,
                flags,
                block: b as u8,
                blocks: blocks as u8,
                shard: i as u8,
                data_shards: d as u8,
                parity_shards: p as u8,
                frame_len: data.len() as u32,
                capture_us,
            };
            let mut pkt = Vec::with_capacity(SHARD_HDR + shard);
            h.write(&mut pkt);
            pkt.extend_from_slice(&s);
            out.push(pkt);
        }
    }
    out
}

struct Block {
    len: usize,
    d: usize,
    p: usize,
    shards: Vec<Option<Vec<u8>>>,
    received: usize,
    done: bool,
}

struct Pending {
    flags: u8,
    capture_us: u64,
    frame_len: usize,
    blocks: Vec<Option<Block>>,
    blocks_done: usize,
    first_seen: Instant,
}

pub struct Frame {
    pub frame_id: u32,
    pub keyframe: bool,
    pub capture_us: u64,
    pub data: Vec<u8>,
    /// Time between first shard arrival and completion.
    pub assemble_us: u64,
    /// True if FEC had to rebuild missing shards.
    pub recovered: bool,
}

/// Collects shards and yields complete frames.
pub struct Assembler {
    rs: RsCache,
    pending: BTreeMap<u32, Pending>,
    /// Frames <= this id are finished or abandoned.
    floor: Option<u32>,
    pub shards_rx: u64,
    pub recovered_frames: u64,
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Assembler {
    pub fn new() -> Self {
        Self { rs: RsCache::default(), pending: BTreeMap::new(), floor: None, shards_rx: 0, recovered_frames: 0 }
    }

    /// Feed one decrypted video payload. Returns a frame when it completes.
    pub fn push(&mut self, payload: &[u8]) -> Option<Frame> {
        let h = ShardHeader::read(payload)?;
        let body = &payload[SHARD_HDR..];
        if body.len() < MIN_SHARD || body.len() > SHARD || h.blocks == 0 || h.block >= h.blocks {
            return None;
        }
        let (d, p) = (h.data_shards as usize, h.parity_shards as usize);
        if d == 0 || h.shard as usize >= d + p {
            return None;
        }
        if let Some(f) = self.floor {
            if h.frame_id <= f && f.wrapping_sub(h.frame_id) < 1 << 30 {
                return None;
            }
        }
        self.shards_rx += 1;
        let pend = self.pending.entry(h.frame_id).or_insert_with(|| Pending {
            flags: h.flags,
            capture_us: h.capture_us,
            frame_len: h.frame_len as usize,
            blocks: (0..h.blocks).map(|_| None).collect(),
            blocks_done: 0,
            first_seen: Instant::now(),
        });
        if pend.blocks.len() != h.blocks as usize {
            return None;
        }
        let blk = pend.blocks[h.block as usize].get_or_insert_with(|| Block {
            len: body.len(),
            d,
            p,
            shards: vec![None; d + p],
            received: 0,
            done: false,
        });
        if blk.done || blk.d != d || blk.p != p || blk.len != body.len() {
            return None;
        }
        let slot = &mut blk.shards[h.shard as usize];
        if slot.is_some() {
            return None;
        }
        *slot = Some(body.to_vec());
        blk.received += 1;
        let mut recovered = false;
        if blk.received >= d {
            let missing_data = blk.shards[..d].iter().any(|s| s.is_none());
            if missing_data {
                if self.rs.get(d, p).reconstruct_data(&mut blk.shards).is_err() {
                    return None;
                }
                recovered = true;
            }
            blk.done = true;
            pend.blocks_done += 1;
        }
        if pend.blocks_done < pend.blocks.len() {
            return None;
        }
        let pend = self.pending.remove(&h.frame_id)?;
        let mut data = Vec::with_capacity(pend.frame_len + SHARD);
        for b in pend.blocks.into_iter().flatten() {
            for s in b.shards.into_iter().take(b.d) {
                data.extend_from_slice(&s.unwrap_or_default());
            }
        }
        data.truncate(pend.frame_len);
        if recovered {
            self.recovered_frames += 1;
        }
        self.advance_floor(h.frame_id);
        Some(Frame {
            frame_id: h.frame_id,
            keyframe: pend.flags & FLAG_KEYFRAME != 0,
            capture_us: pend.capture_us,
            data,
            assemble_us: pend.first_seen.elapsed().as_micros() as u64,
            recovered,
        })
    }

    /// Everything older than `id` is abandoned.
    fn advance_floor(&mut self, id: u32) {
        self.floor = Some(id);
        self.pending.retain(|&k, _| k > id);
    }

    /// Drop frames that have been incomplete for longer than `max_age_ms`.
    /// Returns how many were dropped.
    pub fn expire(&mut self, max_age_ms: u64) -> usize {
        let before = self.pending.len();
        let mut newest_dropped = None;
        self.pending.retain(|&k, p| {
            let keep = p.first_seen.elapsed().as_millis() as u64 <= max_age_ms;
            if !keep {
                newest_dropped = Some(newest_dropped.map_or(k, |n: u32| n.max(k)));
            }
            keep
        });
        if let Some(n) = newest_dropped {
            if self.floor.is_none_or(|f| n > f) {
                self.floor = Some(n);
            }
        }
        before - self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(len: usize, fec: u8, drop_every: usize) -> Option<Vec<u8>> {
        let data: Vec<u8> = (0..len).map(|i| (i * 7 + 3) as u8).collect();
        let mut rs = RsCache::default();
        let pkts = packetize(&mut rs, 5, FLAG_KEYFRAME, 99, &data, fec, if len % 2 == 0 { SHARD } else { 1000 });
        let mut a = Assembler::new();
        let mut out = None;
        for (i, p) in pkts.iter().enumerate() {
            if drop_every > 0 && i % drop_every == 1 {
                continue;
            }
            if let Some(f) = a.push(p) {
                assert!(f.keyframe);
                assert_eq!(f.capture_us, 99);
                out = Some(f.data);
            }
        }
        out.map(|d| {
            assert_eq!(d, data);
            d
        })
    }

    #[test]
    fn no_loss() {
        assert!(run(1, 0, 0).is_some());
        assert!(run(SHARD * 64 * 3 + 17, 0, 0).is_some());
        assert!(run(500_000, 10, 0).is_some());
    }

    #[test]
    fn recovers_loss() {
        // ~10% loss with 20% parity must recover.
        assert!(run(300_000, 20, 10).is_some());
        // loss without FEC must not complete.
        assert!(run(300_000, 0, 10).is_none());
    }
}
