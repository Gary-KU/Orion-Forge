//! `flate2`-backed DEFLATE codec for `FTCZ1` chunked streams.
//!
//! Implements [`ChunkCodec`] using raw RFC 1951 DEFLATE (`DeflateEncoder` /
//! `DeflateDecoder`) with bounded inflation to prevent zip-bomb expansion.

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use forge_remote::bundle::compress::{ChunkCodec, Codec};
use std::io::{Read, Write};

/// Default DEFLATE level tuned for fast ELF and C/C++ header compression.
const DEFAULT_LEVEL: u32 = 3;

/// Maximum DEFLATE compression level accepted by `flate2`.
const MAX_LEVEL: u32 = 9;

/// Initial output buffer cap when decompressing a chunk so callers cannot
/// force a large upfront allocation via an inflated `expected_raw_len`.
const INITIAL_DECOMPRESS_CAP: usize = 64 * 1024;

/// `FTCZ1` [`ChunkCodec`] implementation backed by `flate2` raw DEFLATE.
#[derive(Clone, Copy, Debug)]
pub struct DeflateChunkCodec {
    level: Compression,
}

impl DeflateChunkCodec {
    /// Creates a new codec with compression level clamped to `0..=9`.
    pub fn new(level: u32) -> Self {
        Self {
            level: Compression::new(level.min(MAX_LEVEL)),
        }
    }
}

impl Default for DeflateChunkCodec {
    fn default() -> Self {
        Self::new(DEFAULT_LEVEL)
    }
}

impl ChunkCodec for DeflateChunkCodec {
    fn codec_id(&self) -> Codec {
        Codec::Deflate
    }

    fn compress(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        let mut encoder = DeflateEncoder::new(Vec::new(), self.level);
        encoder
            .write_all(raw)
            .map_err(|e| format!("deflate compress failed: {e}"))?;
        encoder
            .finish()
            .map_err(|e| format!("deflate finish failed: {e}"))
    }

    fn decompress(&self, wire: &[u8], expected_raw_len: usize) -> Result<Vec<u8>, String> {
        let guard_limit = (expected_raw_len as u64)
            .checked_add(1)
            .ok_or_else(|| "expected_raw_len overflow computing deflate guard limit".to_string())?;

        let mut decoder = DeflateDecoder::new(wire).take(guard_limit);
        let mut out = Vec::with_capacity(expected_raw_len.min(INITIAL_DECOMPRESS_CAP));
        decoder
            .read_to_end(&mut out)
            .map_err(|e| format!("deflate decompress failed: {e}"))?;

        if out.len() > expected_raw_len {
            return Err(format!(
                "deflate inflation exceeds expected_raw_len ({expected_raw_len} bytes)"
            ));
        }
        if out.len() != expected_raw_len {
            return Err(format!(
                "deflate chunk length mismatch: got {}, expected {expected_raw_len}",
                out.len()
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_remote::bundle::compress::{
        DEFAULT_CHUNK_SIZE, FRAME_HEADER_LEN, HEADER_LEN, MAGIC, decode_stream, encode_stream,
    };
    use std::io::Cursor;

    /// Deterministic xorshift64 pseudo-random generator for incompressible data.
    fn pseudo_random_bytes(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed.max(1);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            out.push((state >> 56) as u8);
        }
        out
    }

    /// Generates realistic, repetitive C/C++ header declarations.
    fn sample_header_text(lines: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(lines * 96);
        for i in 0..lines {
            let line = format!(
                "#ifndef FORGETERM_HEADER_GUARD_{i}\n\
                 static inline int forge_remote_symbol_lookup_{i}(const char *name, unsigned long flags);\n\
                 #endif /* FORGETERM_HEADER_GUARD_{i} */\n"
            );
            out.extend_from_slice(line.as_bytes());
        }
        out
    }

    #[test]
    fn default_level_and_clamping_round_trip() {
        let sample = sample_header_text(200);
        for codec in [
            DeflateChunkCodec::default(),
            DeflateChunkCodec::new(0),
            DeflateChunkCodec::new(1),
            DeflateChunkCodec::new(9),
            DeflateChunkCodec::new(99),
        ] {
            assert_eq!(codec.codec_id(), Codec::Deflate);
            let wire = codec.compress(&sample).unwrap();
            let raw = codec.decompress(&wire, sample.len()).unwrap();
            assert_eq!(raw, sample);
        }
    }

    #[test]
    fn compressible_headers_round_trip_below_0_4_ratio() {
        let input = sample_header_text(1024);
        let codec = DeflateChunkCodec::default();

        let mut wire = Vec::new();
        let enc = encode_stream(
            &mut Cursor::new(&input),
            &mut wire,
            input.len() as u64,
            DEFAULT_CHUNK_SIZE,
            &codec,
        )
        .unwrap();

        assert_eq!(enc.raw_bytes, input.len() as u64);
        assert_eq!(enc.wire_bytes, wire.len() as u64);
        assert_eq!(enc.raw_fallback_chunks, 0);
        assert!(
            enc.ratio() < 0.4,
            "expected wire ratio < 0.4 for compressible headers, got {:.4}",
            enc.ratio()
        );

        let mut decoded = Vec::new();
        let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &codec).unwrap();
        assert_eq!(decoded, input);
        assert_eq!(dec, enc);
    }

    #[test]
    fn incompressible_bytes_fall_back_to_raw() {
        let chunk_size: u32 = 32 * 1024;
        let input = pseudo_random_bytes(chunk_size as usize * 2 + 777, 0x9E37_79B9_7F4A_7C15);
        let codec = DeflateChunkCodec::default();

        let mut wire = Vec::new();
        let enc = encode_stream(
            &mut Cursor::new(&input),
            &mut wire,
            input.len() as u64,
            chunk_size,
            &codec,
        )
        .unwrap();

        assert_eq!(enc.chunks, 3);
        assert_eq!(enc.raw_fallback_chunks, 3);
        let expected_wire =
            HEADER_LEN as u64 + input.len() as u64 + FRAME_HEADER_LEN as u64 * (enc.chunks + 1);
        assert_eq!(enc.wire_bytes, expected_wire);

        let mut decoded = Vec::new();
        let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &codec).unwrap();
        assert_eq!(decoded, input);
        assert_eq!(dec, enc);
    }

    #[test]
    fn rejects_zip_bomb_inflation_and_length_mismatches() {
        let codec = DeflateChunkCodec::new(9);
        let bomb_raw = vec![0u8; 256 * 1024];
        let bomb_wire = codec.compress(&bomb_raw).unwrap();
        assert!(
            bomb_wire.len() < 1024,
            "expected highly compressed bomb fixture, got {} bytes",
            bomb_wire.len()
        );

        // Direct decompression rejects inflation beyond expected_raw_len.
        let err = codec.decompress(&bomb_wire, 1024).unwrap_err();
        assert!(
            err.contains("exceeds"),
            "unexpected error for zip bomb: {err}"
        );

        // Rejects non-empty output when expected_raw_len is 0.
        assert!(codec.decompress(&bomb_wire, 0).is_err());

        // Rejects shorter output than expected_raw_len.
        assert!(codec.decompress(&bomb_wire, bomb_raw.len() + 1).is_err());

        // Full FTCZ1 stream framing rejects forged raw_len smaller than inflated size.
        let claimed_raw_len: u32 = 1024;
        let mut forged = Vec::new();
        forged.extend_from_slice(MAGIC);
        forged.push(Codec::Deflate as u8);
        forged.extend_from_slice(&(64 * 1024u32).to_le_bytes());
        forged.extend_from_slice(&u64::from(claimed_raw_len).to_le_bytes());
        forged.push(Codec::Deflate as u8);
        forged.extend_from_slice(&claimed_raw_len.to_le_bytes());
        forged.extend_from_slice(&(bomb_wire.len() as u32).to_le_bytes());
        forged.extend_from_slice(&bomb_wire);
        forged.push(Codec::Raw as u8);
        forged.extend_from_slice(&0u32.to_le_bytes());
        forged.extend_from_slice(&0u32.to_le_bytes());

        let mut out = Vec::new();
        assert!(decode_stream(&mut Cursor::new(&forged), &mut out, &codec).is_err());
    }

    #[test]
    fn rejects_corrupted_deflate_payload() {
        let codec = DeflateChunkCodec::default();
        assert!(codec.decompress(&[0xFF, 0xFF, 0xFF, 0x00], 16).is_err());

        let valid = codec.compress(&sample_header_text(50)).unwrap();
        let truncated = &valid[..valid.len() / 2];
        assert!(codec.decompress(truncated, 50 * 96).is_err());
    }

    #[test]
    fn multi_chunk_boundaries_and_mixed_fallback_round_trip() {
        let codec = DeflateChunkCodec::default();
        let chunk_size: u32 = 4096;

        // Chunk 0: compressible zeros (exact chunk size)
        // Chunk 1: incompressible pseudo-random (exact chunk size -> Raw fallback)
        // Chunk 2: compressible header text (exact chunk size)
        // Chunk 3: partial trailing chunk (137 bytes)
        let mut mixed = Vec::new();
        mixed.extend(std::iter::repeat_n(b'A', chunk_size as usize));
        mixed.extend(pseudo_random_bytes(chunk_size as usize, 0xDEAD_BEEF_CAFE_BABE));
        let mut header_chunk = sample_header_text(100);
        header_chunk.truncate(chunk_size as usize);
        mixed.extend_from_slice(&header_chunk);
        mixed.extend(std::iter::repeat_n(b'Z', 137));

        let mut wire = Vec::new();
        let enc = encode_stream(
            &mut Cursor::new(&mixed),
            &mut wire,
            mixed.len() as u64,
            chunk_size,
            &codec,
        )
        .unwrap();
        assert_eq!(enc.chunks, 4);
        assert_eq!(enc.raw_fallback_chunks, 1);

        let mut decoded = Vec::new();
        let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &codec).unwrap();
        assert_eq!(decoded, mixed);
        assert_eq!(dec, enc);

        // Exact boundary sizes around chunk_size plus empty stream.
        for &len in &[
            0usize,
            1,
            chunk_size as usize - 1,
            chunk_size as usize,
            chunk_size as usize + 1,
            chunk_size as usize * 2,
        ] {
            let input: Vec<u8> = (0..len).map(|i| (i % 17) as u8).collect();
            let mut wire = Vec::new();
            let enc = encode_stream(
                &mut Cursor::new(&input),
                &mut wire,
                len as u64,
                chunk_size,
                &codec,
            )
            .unwrap();
            let mut decoded = Vec::new();
            let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &codec).unwrap();
            assert_eq!(decoded, input);
            assert_eq!(dec, enc);
            assert_eq!(enc.chunks, (len as u64).div_ceil(u64::from(chunk_size)));
        }
    }
}
