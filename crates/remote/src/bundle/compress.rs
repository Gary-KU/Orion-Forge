//! `FTCZ1` chunked compressed wire framing protocol (pure `std`, zero extra deps).
//!
//! Designed to wrap an existing positive-list stream (such as `FTI1`) with
//! deterministic, DoS-safe framing and per-chunk raw fallback so incompressible
//! ELF sections never expand.
//!
//! # Wire layout
//!
//! Stream header (18 bytes):
//! - `[0..5]`   magic: `b"FTCZ1"`
//! - `[5]`      `u8` stream codec ID (`0 = Raw`, `1 = Deflate`, `2 = Zstd`)
//! - `[6..10]`  `u32` LE `chunk_max_raw` (`1..=MAX_CHUNK_RAW`)
//! - `[10..18]` `u64` LE `expected_total_raw` (`0..=MAX_TOTAL_RAW`)
//!
//! Sequence of frames:
//! - `[0]`      `u8` `chunk_codec` (`Codec::Raw` for fallback, or stream codec)
//! - `[1..5]`   `u32` LE `raw_len` (`1..=chunk_max_raw`)
//! - `[5..9]`   `u32` LE `wire_len` (`1..=chunk_max_raw + WIRE_OVERHEAD_CAP`)
//! - `[9..]`    `wire_bytes[wire_len]`
//!
//! End sentinel (9 bytes, no payload):
//! - `chunk_codec == Codec::Raw (0)`, `raw_len == 0`, `wire_len == 0`
//!
//! No trailing bytes are permitted after the end sentinel.

use std::io::{self, Read, Write};

pub const MAGIC: &[u8; 5] = b"FTCZ1";
pub const HEADER_LEN: usize = 5 + 1 + 4 + 8; // 18 bytes
pub const FRAME_HEADER_LEN: usize = 1 + 4 + 4; // 9 bytes
pub const DEFAULT_CHUNK_SIZE: u32 = 256 * 1024;
pub const MAX_CHUNK_RAW: u32 = 16 * 1024 * 1024;
pub const WIRE_OVERHEAD_CAP: usize = 1024;
pub const MAX_TOTAL_RAW: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Codec {
    Raw = 0,
    Deflate = 1,
    Zstd = 2,
}

impl Codec {
    pub const fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Raw),
            1 => Some(Self::Deflate),
            2 => Some(Self::Zstd),
            _ => None,
        }
    }
}

pub trait ChunkCodec {
    fn codec_id(&self) -> Codec;
    fn compress(&self, raw: &[u8]) -> Result<Vec<u8>, String>;
    fn decompress(&self, wire: &[u8], expected_raw_len: usize) -> Result<Vec<u8>, String>;
}

/// Zero-dependency pass-through codec.
#[derive(Clone, Copy, Debug, Default)]
pub struct RawCodec;

impl ChunkCodec for RawCodec {
    fn codec_id(&self) -> Codec {
        Codec::Raw
    }

    fn compress(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
        Ok(raw.to_vec())
    }

    fn decompress(&self, wire: &[u8], expected_raw_len: usize) -> Result<Vec<u8>, String> {
        if wire.len() != expected_raw_len {
            return Err(format!(
                "raw chunk length mismatch: got {}, expected {expected_raw_len}",
                wire.len()
            ));
        }
        Ok(wire.to_vec())
    }
}

/// Transfer statistics for an `FTCZ1` stream.
///
/// `wire_bytes` includes the 18-byte stream header, all 9-byte frame headers,
/// all frame payloads, and the 9-byte end sentinel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub raw_bytes: u64,
    pub wire_bytes: u64,
    pub chunks: u64,
    pub raw_fallback_chunks: u64,
}

impl StreamStats {
    /// Wire-to-raw byte ratio (`wire_bytes / raw_bytes`).
    ///
    /// Values `< 1.0` indicate net savings; returns `1.0` when `raw_bytes == 0`.
    pub fn ratio(&self) -> f64 {
        if self.raw_bytes == 0 {
            1.0
        } else {
            self.wire_bytes as f64 / self.raw_bytes as f64
        }
    }
}

pub fn max_wire_chunk(chunk_max_raw: u32) -> Result<usize, String> {
    if chunk_max_raw == 0 || chunk_max_raw > MAX_CHUNK_RAW {
        return Err(format!(
            "invalid chunk_max_raw {chunk_max_raw}: must be in 1..={MAX_CHUNK_RAW}"
        ));
    }
    (chunk_max_raw as usize)
        .checked_add(WIRE_OVERHEAD_CAP)
        .ok_or_else(|| "chunk_max_raw overflow computing max wire chunk size".to_string())
}

fn read_exact_retry<R: Read>(reader: &mut R, mut buf: &mut [u8]) -> io::Result<()> {
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "unexpected EOF",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Reads up to `buf.len()` bytes, retrying on `Interrupted` and stopping on EOF.
fn read_chunk<R: Read>(reader: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Reads exactly `len` bytes without preallocating the full length upfront.
fn read_payload_bounded<R: Read>(
    reader: &mut R,
    len: usize,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    out.clear();
    let mut remaining = len;
    let mut scratch = [0u8; 8192];
    while remaining > 0 {
        let want = remaining.min(scratch.len());
        match reader.read(&mut scratch[..want]) {
            Ok(0) => {
                return Err(format!(
                    "truncated FTCZ1 frame payload: got {} of {len} bytes",
                    out.len()
                ));
            }
            Ok(n) => {
                out.extend_from_slice(&scratch[..n]);
                remaining -= n;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("failed to read FTCZ1 frame payload: {e}")),
        }
    }
    Ok(())
}

fn ensure_eof<R: Read>(reader: &mut R) -> Result<(), String> {
    let mut probe = [0u8; 1];
    loop {
        match reader.read(&mut probe) {
            Ok(0) => return Ok(()),
            Ok(_) => return Err("trailing bytes after FTCZ1 end sentinel".to_string()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("failed to verify EOF after FTCZ1 sentinel: {e}")),
        }
    }
}

fn write_header<W: Write>(
    writer: &mut W,
    codec: Codec,
    chunk_max_raw: u32,
    expected_total_raw: u64,
) -> Result<(), String> {
    let mut header = [0u8; HEADER_LEN];
    header[0..5].copy_from_slice(MAGIC);
    header[5] = codec as u8;
    header[6..10].copy_from_slice(&chunk_max_raw.to_le_bytes());
    header[10..18].copy_from_slice(&expected_total_raw.to_le_bytes());
    writer
        .write_all(&header)
        .map_err(|e| format!("failed to write FTCZ1 header: {e}"))
}

fn write_frame<W: Write>(
    writer: &mut W,
    chunk_codec: Codec,
    raw_len: u32,
    payload: &[u8],
) -> Result<u64, String> {
    let wire_len = u32::try_from(payload.len())
        .map_err(|_| "FTCZ1 frame payload exceeds u32::MAX".to_string())?;
    let mut frame_header = [0u8; FRAME_HEADER_LEN];
    frame_header[0] = chunk_codec as u8;
    frame_header[1..5].copy_from_slice(&raw_len.to_le_bytes());
    frame_header[5..9].copy_from_slice(&wire_len.to_le_bytes());
    writer
        .write_all(&frame_header)
        .map_err(|e| format!("failed to write FTCZ1 frame header: {e}"))?;
    if !payload.is_empty() {
        writer
            .write_all(payload)
            .map_err(|e| format!("failed to write FTCZ1 frame payload: {e}"))?;
    }
    (FRAME_HEADER_LEN as u64)
        .checked_add(u64::from(wire_len))
        .ok_or_else(|| "wire byte counter overflow".to_string())
}

pub fn encode_stream<R: Read, W: Write, C: ChunkCodec>(
    reader: &mut R,
    writer: &mut W,
    expected_total_raw: u64,
    chunk_size: u32,
    codec: &C,
) -> Result<StreamStats, String> {
    let max_wire = max_wire_chunk(chunk_size)?;
    if expected_total_raw > MAX_TOTAL_RAW {
        return Err(format!(
            "expected_total_raw {expected_total_raw} exceeds cap {MAX_TOTAL_RAW}"
        ));
    }

    let stream_codec = codec.codec_id();
    write_header(writer, stream_codec, chunk_size, expected_total_raw)?;

    let mut stats = StreamStats {
        raw_bytes: 0,
        wire_bytes: HEADER_LEN as u64,
        chunks: 0,
        raw_fallback_chunks: 0,
    };

    let alloc_len = (u64::from(chunk_size)).min(expected_total_raw) as usize;
    let mut raw_buf = vec![0u8; alloc_len];

    if !raw_buf.is_empty() {
        loop {
            let n = read_chunk(reader, &mut raw_buf)
                .map_err(|e| format!("failed to read input chunk: {e}"))?;
            if n == 0 {
                break;
            }

            let new_total = stats
                .raw_bytes
                .checked_add(n as u64)
                .ok_or_else(|| "raw byte counter overflow".to_string())?;
            if new_total > MAX_TOTAL_RAW {
                return Err(format!("input exceeds max total raw cap {MAX_TOTAL_RAW}"));
            }
            if new_total > expected_total_raw {
                return Err(format!(
                    "input stream exceeds expected_total_raw ({expected_total_raw})"
                ));
            }

            let raw_slice = &raw_buf[..n];
            let raw_len = u32::try_from(n)
                .map_err(|_| "input chunk length exceeds u32::MAX".to_string())?;

            let frame_wire = if stream_codec == Codec::Raw {
                write_frame(writer, Codec::Raw, raw_len, raw_slice)?
            } else {
                let compressed = codec.compress(raw_slice)?;
                if compressed.is_empty()
                    || compressed.len() >= raw_slice.len()
                    || compressed.len() > max_wire
                {
                    stats.raw_fallback_chunks = stats
                        .raw_fallback_chunks
                        .checked_add(1)
                        .ok_or_else(|| "fallback chunk counter overflow".to_string())?;
                    write_frame(writer, Codec::Raw, raw_len, raw_slice)?
                } else {
                    write_frame(writer, stream_codec, raw_len, &compressed)?
                }
            };

            stats.raw_bytes = new_total;
            stats.wire_bytes = stats
                .wire_bytes
                .checked_add(frame_wire)
                .ok_or_else(|| "wire byte counter overflow".to_string())?;
            stats.chunks = stats
                .chunks
                .checked_add(1)
                .ok_or_else(|| "chunk counter overflow".to_string())?;
        }
    } else {
        // expected_total_raw == 0: verify the input stream is actually empty.
        let mut probe = [0u8; 1];
        loop {
            match reader.read(&mut probe) {
                Ok(0) => break,
                Ok(_) => {
                    return Err(
                        "input stream exceeds expected_total_raw (0)".to_string(),
                    );
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("failed to read input stream: {e}")),
            }
        }
    }

    if stats.raw_bytes != expected_total_raw {
        return Err(format!(
            "input stream length mismatch: read {} bytes, expected {expected_total_raw}",
            stats.raw_bytes
        ));
    }

    let sentinel_wire = write_frame(writer, Codec::Raw, 0, &[])?;
    stats.wire_bytes = stats
        .wire_bytes
        .checked_add(sentinel_wire)
        .ok_or_else(|| "wire byte counter overflow".to_string())?;

    writer
        .flush()
        .map_err(|e| format!("failed to flush FTCZ1 encoder output: {e}"))?;

    Ok(stats)
}

pub fn decode_stream<R: Read, W: Write, C: ChunkCodec>(
    reader: &mut R,
    writer: &mut W,
    codec: &C,
) -> Result<StreamStats, String> {
    let mut header = [0u8; HEADER_LEN];
    read_exact_retry(reader, &mut header)
        .map_err(|e| format!("truncated or unreadable FTCZ1 header: {e}"))?;

    if &header[0..5] != MAGIC {
        return Err("invalid FTCZ1 magic header".to_string());
    }

    let stream_codec = Codec::from_u8(header[5])
        .ok_or_else(|| format!("unknown FTCZ1 stream codec id {}", header[5]))?;
    if stream_codec != codec.codec_id() {
        return Err(format!(
            "FTCZ1 stream codec mismatch: header={stream_codec:?}, decoder={:?}",
            codec.codec_id()
        ));
    }

    let chunk_max_raw = u32::from_le_bytes([header[6], header[7], header[8], header[9]]);
    let max_wire = max_wire_chunk(chunk_max_raw)?;

    let expected_total_raw = u64::from_le_bytes([
        header[10], header[11], header[12], header[13], header[14], header[15], header[16],
        header[17],
    ]);
    if expected_total_raw > MAX_TOTAL_RAW {
        return Err(format!(
            "FTCZ1 expected_total_raw {expected_total_raw} exceeds cap {MAX_TOTAL_RAW}"
        ));
    }

    let mut stats = StreamStats {
        raw_bytes: 0,
        wire_bytes: HEADER_LEN as u64,
        chunks: 0,
        raw_fallback_chunks: 0,
    };

    let mut wire_buf = Vec::new();
    let mut frame_header = [0u8; FRAME_HEADER_LEN];

    loop {
        read_exact_retry(reader, &mut frame_header)
            .map_err(|e| format!("truncated or unreadable FTCZ1 frame header: {e}"))?;

        let frame_codec = Codec::from_u8(frame_header[0])
            .ok_or_else(|| format!("unknown FTCZ1 chunk codec id {}", frame_header[0]))?;
        let raw_len = u32::from_le_bytes([
            frame_header[1],
            frame_header[2],
            frame_header[3],
            frame_header[4],
        ]);
        let wire_len = u32::from_le_bytes([
            frame_header[5],
            frame_header[6],
            frame_header[7],
            frame_header[8],
        ]);

        // End sentinel
        if raw_len == 0 && wire_len == 0 {
            if frame_codec != Codec::Raw {
                return Err(format!(
                    "invalid FTCZ1 end sentinel codec tag {frame_codec:?}"
                ));
            }
            stats.wire_bytes = stats
                .wire_bytes
                .checked_add(FRAME_HEADER_LEN as u64)
                .ok_or_else(|| "wire byte counter overflow".to_string())?;
            break;
        }

        if raw_len == 0 || wire_len == 0 {
            return Err(format!(
                "invalid FTCZ1 zero-length non-sentinel frame: raw_len={raw_len}, wire_len={wire_len}"
            ));
        }
        if frame_codec != Codec::Raw && frame_codec != stream_codec {
            return Err(format!(
                "unexpected FTCZ1 chunk codec {frame_codec:?} in {stream_codec:?} stream"
            ));
        }
        if raw_len > chunk_max_raw {
            return Err(format!(
                "FTCZ1 frame raw_len {raw_len} exceeds chunk_max_raw {chunk_max_raw}"
            ));
        }
        let wire_len_usize = wire_len as usize;
        if wire_len_usize > max_wire {
            return Err(format!(
                "FTCZ1 frame wire_len {wire_len} exceeds max wire chunk {max_wire}"
            ));
        }
        if frame_codec == Codec::Raw && wire_len != raw_len {
            return Err(format!(
                "FTCZ1 raw frame length mismatch: raw_len={raw_len}, wire_len={wire_len}"
            ));
        }

        let new_total = stats
            .raw_bytes
            .checked_add(u64::from(raw_len))
            .ok_or_else(|| "raw byte counter overflow".to_string())?;
        if new_total > MAX_TOTAL_RAW {
            return Err(format!(
                "FTCZ1 decoded size exceeds max total raw cap {MAX_TOTAL_RAW}"
            ));
        }
        if new_total > expected_total_raw {
            return Err(format!(
                "FTCZ1 decoded size {new_total} exceeds expected_total_raw {expected_total_raw}"
            ));
        }

        read_payload_bounded(reader, wire_len_usize, &mut wire_buf)?;

        if frame_codec == Codec::Raw {
            writer
                .write_all(&wire_buf)
                .map_err(|e| format!("failed to write decoded raw chunk: {e}"))?;
            if stream_codec != Codec::Raw {
                stats.raw_fallback_chunks = stats
                    .raw_fallback_chunks
                    .checked_add(1)
                    .ok_or_else(|| "fallback chunk counter overflow".to_string())?;
            }
        } else {
            let decoded = codec.decompress(&wire_buf, raw_len as usize)?;
            if decoded.len() != raw_len as usize {
                return Err(format!(
                    "FTCZ1 decompressed chunk size mismatch: got {}, declared {raw_len}",
                    decoded.len()
                ));
            }
            writer
                .write_all(&decoded)
                .map_err(|e| format!("failed to write decompressed chunk: {e}"))?;
        }

        let frame_wire = (FRAME_HEADER_LEN as u64)
            .checked_add(u64::from(wire_len))
            .ok_or_else(|| "wire byte counter overflow".to_string())?;
        stats.raw_bytes = new_total;
        stats.wire_bytes = stats
            .wire_bytes
            .checked_add(frame_wire)
            .ok_or_else(|| "wire byte counter overflow".to_string())?;
        stats.chunks = stats
            .chunks
            .checked_add(1)
            .ok_or_else(|| "chunk counter overflow".to_string())?;
    }

    ensure_eof(reader)?;

    if stats.raw_bytes != expected_total_raw {
        return Err(format!(
            "FTCZ1 total raw length mismatch: got {} bytes, expected {expected_total_raw}",
            stats.raw_bytes
        ));
    }

    writer
        .flush()
        .map_err(|e| format!("failed to flush FTCZ1 decoder output: {e}"))?;

    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Test-only run-length codec tagged as `Codec::Deflate`.
    struct TestRleCodec;

    impl ChunkCodec for TestRleCodec {
        fn codec_id(&self) -> Codec {
            Codec::Deflate
        }

        fn compress(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
            let mut out = Vec::new();
            let mut i = 0;
            while i < raw.len() {
                let byte = raw[i];
                let mut count: usize = 1;
                while i + count < raw.len() && raw[i + count] == byte && count < 255 {
                    count += 1;
                }
                out.push(count as u8);
                out.push(byte);
                i += count;
            }
            Ok(out)
        }

        fn decompress(&self, wire: &[u8], expected_raw_len: usize) -> Result<Vec<u8>, String> {
            if !wire.len().is_multiple_of(2) {
                return Err("odd RLE stream length".to_string());
            }
            let mut out = Vec::with_capacity(expected_raw_len);
            for pair in wire.chunks_exact(2) {
                let count = pair[0] as usize;
                let byte = pair[1];
                if count == 0 {
                    return Err("zero run length in RLE".to_string());
                }
                if out.len().saturating_add(count) > expected_raw_len {
                    return Err("RLE expansion exceeds expected_raw_len".to_string());
                }
                out.extend(std::iter::repeat_n(byte, count));
            }
            if out.len() != expected_raw_len {
                return Err("RLE output shorter than expected_raw_len".to_string());
            }
            Ok(out)
        }
    }

    /// Test-only misbehaving codec to ensure decoder verifies `decoded.len() == raw_len`.
    struct BombCodec {
        delta: isize,
    }

    impl ChunkCodec for BombCodec {
        fn codec_id(&self) -> Codec {
            Codec::Zstd
        }

        fn compress(&self, raw: &[u8]) -> Result<Vec<u8>, String> {
            Ok(vec![0xAA; raw.len().saturating_sub(1).max(1)])
        }

        fn decompress(&self, _wire: &[u8], expected_raw_len: usize) -> Result<Vec<u8>, String> {
            let len = if self.delta >= 0 {
                expected_raw_len + self.delta as usize
            } else {
                expected_raw_len.saturating_sub((-self.delta) as usize)
            };
            Ok(vec![0x55; len])
        }
    }

    /// Reader yielding at most `step` bytes per `read` call.
    struct FragmentedReader<'a> {
        data: &'a [u8],
        pos: usize,
        step: usize,
    }

    impl<'a> Read for FragmentedReader<'a> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let take = (self.data.len() - self.pos).min(buf.len()).min(self.step);
            buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
            self.pos += take;
            Ok(take)
        }
    }

    fn make_header(codec: u8, chunk_max_raw: u32, expected_total_raw: u64) -> Vec<u8> {
        let mut h = Vec::with_capacity(HEADER_LEN);
        h.extend_from_slice(MAGIC);
        h.push(codec);
        h.extend_from_slice(&chunk_max_raw.to_le_bytes());
        h.extend_from_slice(&expected_total_raw.to_le_bytes());
        h
    }

    fn push_frame(buf: &mut Vec<u8>, codec: u8, raw_len: u32, payload: &[u8]) {
        buf.push(codec);
        buf.extend_from_slice(&raw_len.to_le_bytes());
        buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        buf.extend_from_slice(payload);
    }

    fn push_sentinel(buf: &mut Vec<u8>) {
        push_frame(buf, Codec::Raw as u8, 0, &[]);
    }

    #[test]
    fn raw_codec_empty_stream_round_trip() {
        let input: &[u8] = &[];
        let mut wire = Vec::new();
        let enc = encode_stream(
            &mut Cursor::new(input),
            &mut wire,
            0,
            DEFAULT_CHUNK_SIZE,
            &RawCodec,
        )
        .unwrap();
        assert_eq!(wire.len(), HEADER_LEN + FRAME_HEADER_LEN);
        assert_eq!(enc.raw_bytes, 0);
        assert_eq!(enc.wire_bytes, wire.len() as u64);
        assert_eq!(enc.chunks, 0);
        assert_eq!(enc.raw_fallback_chunks, 0);
        assert_eq!(enc.ratio(), 1.0);

        let mut decoded = Vec::new();
        let dec = decode_stream(&mut Cursor::new(&wire), &mut decoded, &RawCodec).unwrap();
        assert!(decoded.is_empty());
        assert_eq!(dec, enc);
    }

    #[test]
    fn raw_codec_multi_chunk_exact_and_partial_boundaries() {
        for &len in &[1usize, 15, 16, 17, 32, 37] {
            let input: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            let mut wire = Vec::new();
            let enc = encode_stream(
                &mut FragmentedReader {
                    data: &input,
                    pos: 0,
                    step: 3,
                },
                &mut wire,
                len as u64,
                16,
                &RawCodec,
            )
            .unwrap();

            let mut decoded = Vec::new();
            let dec = decode_stream(
                &mut FragmentedReader {
                    data: &wire,
                    pos: 0,
                    step: 5,
                },
                &mut decoded,
                &RawCodec,
            )
            .unwrap();
            assert_eq!(decoded, input);
            assert_eq!(dec, enc);
            assert_eq!(enc.chunks, (len as u64).div_ceil(16));
            assert_eq!(enc.raw_fallback_chunks, 0);
        }
    }

    #[test]
    fn rle_codec_compresses_multi_chunk_and_falls_back_on_incompressible() {
        // Chunk 1 (64B): highly compressible repeated 'A'
        // Chunk 2 (64B): incompressible incrementing bytes (RLE expands 64B -> 128B)
        // Chunk 3 (20B): highly compressible repeated 'Z'
        let mut input = Vec::new();
        input.extend(std::iter::repeat_n(b'A', 64));
        input.extend(0u8..64u8);
        input.extend(std::iter::repeat_n(b'Z', 20));

        let mut wire = Vec::new();
        let enc = encode_stream(
            &mut FragmentedReader {
                data: &input,
                pos: 0,
                step: 7,
            },
            &mut wire,
            input.len() as u64,
            64,
            &TestRleCodec,
        )
        .unwrap();

        assert_eq!(enc.raw_bytes, 148);
        assert_eq!(enc.chunks, 3);
        assert_eq!(enc.raw_fallback_chunks, 1);
        assert!(enc.ratio() < 1.0, "expected net savings, got {}", enc.ratio());

        let mut decoded = Vec::new();
        let dec = decode_stream(
            &mut FragmentedReader {
                data: &wire,
                pos: 0,
                step: 4,
            },
            &mut decoded,
            &TestRleCodec,
        )
        .unwrap();

        assert_eq!(decoded, input);
        assert_eq!(dec, enc);
    }

    #[test]
    fn rejects_bad_magic_and_codec_errors() {
        let mut bad_magic = make_header(Codec::Raw as u8, 64, 0);
        bad_magic[0] = b'X';
        push_sentinel(&mut bad_magic);
        let mut out = Vec::new();
        assert!(decode_stream(&mut Cursor::new(&bad_magic), &mut out, &RawCodec).is_err());

        let mut unknown_codec = make_header(99, 64, 0);
        push_sentinel(&mut unknown_codec);
        assert!(decode_stream(&mut Cursor::new(&unknown_codec), &mut out, &RawCodec).is_err());

        let mut mismatch_codec = make_header(Codec::Deflate as u8, 64, 0);
        push_sentinel(&mut mismatch_codec);
        assert!(decode_stream(&mut Cursor::new(&mismatch_codec), &mut out, &RawCodec).is_err());
    }

    #[test]
    fn rejects_oversized_header_and_encode_params() {
        let mut out = Vec::new();

        // expected_total_raw > 512 MiB
        let mut huge_total = make_header(Codec::Raw as u8, 64, MAX_TOTAL_RAW + 1);
        push_sentinel(&mut huge_total);
        assert!(decode_stream(&mut Cursor::new(&huge_total), &mut out, &RawCodec).is_err());
        assert!(
            encode_stream(
                &mut Cursor::new(&[]),
                &mut out,
                MAX_TOTAL_RAW + 1,
                64,
                &RawCodec
            )
            .is_err()
        );

        // chunk_max_raw == 0
        let mut zero_chunk = make_header(Codec::Raw as u8, 0, 0);
        push_sentinel(&mut zero_chunk);
        assert!(decode_stream(&mut Cursor::new(&zero_chunk), &mut out, &RawCodec).is_err());
        assert!(encode_stream(&mut Cursor::new(&[]), &mut out, 0, 0, &RawCodec).is_err());

        // chunk_max_raw > MAX_CHUNK_RAW
        let mut huge_chunk = make_header(Codec::Raw as u8, MAX_CHUNK_RAW + 1, 0);
        push_sentinel(&mut huge_chunk);
        assert!(decode_stream(&mut Cursor::new(&huge_chunk), &mut out, &RawCodec).is_err());
        assert!(
            encode_stream(
                &mut Cursor::new(&[]),
                &mut out,
                0,
                MAX_CHUNK_RAW + 1,
                &RawCodec
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_zip_bombs_and_invalid_frames() {
        let mut out = Vec::new();

        // raw_len > chunk_max_raw
        let mut raw_too_big = make_header(Codec::Raw as u8, 16, 32);
        push_frame(&mut raw_too_big, Codec::Raw as u8, 17, &[0u8; 17]);
        push_sentinel(&mut raw_too_big);
        assert!(decode_stream(&mut Cursor::new(&raw_too_big), &mut out, &RawCodec).is_err());

        // wire_len > chunk_max_raw + WIRE_OVERHEAD_CAP
        let max_wire = 16 + WIRE_OVERHEAD_CAP;
        let mut wire_too_big = make_header(Codec::Deflate as u8, 16, 16);
        wire_too_big.push(Codec::Deflate as u8);
        wire_too_big.extend_from_slice(&16u32.to_le_bytes());
        wire_too_big.extend_from_slice(&((max_wire + 1) as u32).to_le_bytes());
        assert!(
            decode_stream(&mut Cursor::new(&wire_too_big), &mut out, &TestRleCodec).is_err()
        );

        // Sum of raw_len exceeds expected_total_raw
        let mut sum_overflow = make_header(Codec::Raw as u8, 16, 10);
        push_frame(&mut sum_overflow, Codec::Raw as u8, 8, &[1u8; 8]);
        push_frame(&mut sum_overflow, Codec::Raw as u8, 4, &[2u8; 4]);
        push_sentinel(&mut sum_overflow);
        assert!(decode_stream(&mut Cursor::new(&sum_overflow), &mut out, &RawCodec).is_err());

        // Disallowed chunk codec (Zstd inside Deflate stream)
        let mut wrong_chunk_codec = make_header(Codec::Deflate as u8, 16, 4);
        push_frame(&mut wrong_chunk_codec, Codec::Zstd as u8, 4, &[1, 2]);
        push_sentinel(&mut wrong_chunk_codec);
        assert!(
            decode_stream(&mut Cursor::new(&wrong_chunk_codec), &mut out, &TestRleCodec).is_err()
        );

        // Raw chunk with wire_len != raw_len
        let mut raw_mismatch = make_header(Codec::Raw as u8, 16, 8);
        push_frame(&mut raw_mismatch, Codec::Raw as u8, 8, &[1u8; 4]);
        push_sentinel(&mut raw_mismatch);
        assert!(decode_stream(&mut Cursor::new(&raw_mismatch), &mut out, &RawCodec).is_err());

        // Non-sentinel zero-length frames and sentinel with wrong codec tag
        let mut zero_raw = make_header(Codec::Deflate as u8, 16, 0);
        push_frame(&mut zero_raw, Codec::Deflate as u8, 0, &[1, 2]);
        assert!(decode_stream(&mut Cursor::new(&zero_raw), &mut out, &TestRleCodec).is_err());

        let mut zero_wire = make_header(Codec::Deflate as u8, 16, 4);
        push_frame(&mut zero_wire, Codec::Deflate as u8, 4, &[]);
        assert!(decode_stream(&mut Cursor::new(&zero_wire), &mut out, &TestRleCodec).is_err());

        let mut bad_sentinel = make_header(Codec::Deflate as u8, 16, 0);
        push_frame(&mut bad_sentinel, Codec::Deflate as u8, 0, &[]);
        assert!(decode_stream(&mut Cursor::new(&bad_sentinel), &mut out, &TestRleCodec).is_err());

        // Misbehaving codec returning too many or too few bytes vs declared raw_len
        let mut bomb_stream = make_header(Codec::Zstd as u8, 16, 8);
        push_frame(&mut bomb_stream, Codec::Zstd as u8, 8, &[0xAA; 4]);
        push_sentinel(&mut bomb_stream);
        assert!(
            decode_stream(
                &mut Cursor::new(&bomb_stream),
                &mut out,
                &BombCodec { delta: 1 }
            )
            .is_err()
        );
        assert!(
            decode_stream(
                &mut Cursor::new(&bomb_stream),
                &mut out,
                &BombCodec { delta: -1 }
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_truncated_frames_and_missing_sentinel() {
        let input = vec![b'B'; 40];
        let mut wire = Vec::new();
        encode_stream(&mut Cursor::new(&input), &mut wire, 40, 16, &TestRleCodec).unwrap();
        let mut out = Vec::new();

        // Truncated header
        assert!(
            decode_stream(&mut Cursor::new(&wire[..10]), &mut out, &TestRleCodec).is_err()
        );
        // Truncated frame header
        assert!(
            decode_stream(
                &mut Cursor::new(&wire[..HEADER_LEN + 4]),
                &mut out,
                &TestRleCodec
            )
            .is_err()
        );
        // Truncated payload
        assert!(
            decode_stream(
                &mut Cursor::new(&wire[..HEADER_LEN + FRAME_HEADER_LEN + 1]),
                &mut out,
                &TestRleCodec
            )
            .is_err()
        );
        // Missing end sentinel
        assert!(
            decode_stream(
                &mut Cursor::new(&wire[..wire.len() - FRAME_HEADER_LEN]),
                &mut out,
                &TestRleCodec
            )
            .is_err()
        );

        // Declared valid wire_len near cap with empty payload fails cleanly without OOM
        let mut short_big_wire = make_header(Codec::Deflate as u8, MAX_CHUNK_RAW, 16);
        short_big_wire.push(Codec::Deflate as u8);
        short_big_wire.extend_from_slice(&16u32.to_le_bytes());
        short_big_wire.extend_from_slice(&(MAX_CHUNK_RAW).to_le_bytes());
        assert!(
            decode_stream(&mut Cursor::new(&short_big_wire), &mut out, &TestRleCodec).is_err()
        );
    }

    #[test]
    fn rejects_total_length_mismatch_and_trailing_bytes() {
        let mut out = Vec::new();

        // Sentinel before expected_total_raw reached
        let mut short_stream = make_header(Codec::Raw as u8, 16, 10);
        push_frame(&mut short_stream, Codec::Raw as u8, 6, &[9u8; 6]);
        push_sentinel(&mut short_stream);
        assert!(decode_stream(&mut Cursor::new(&short_stream), &mut out, &RawCodec).is_err());

        // Trailing bytes after end sentinel
        let mut trailing = make_header(Codec::Raw as u8, 16, 4);
        push_frame(&mut trailing, Codec::Raw as u8, 4, &[1, 2, 3, 4]);
        push_sentinel(&mut trailing);
        trailing.push(0xFF);
        assert!(decode_stream(&mut Cursor::new(&trailing), &mut out, &RawCodec).is_err());

        // Encoder detects input shorter or longer than expected_total_raw
        let mut wire = Vec::new();
        assert!(
            encode_stream(&mut Cursor::new(&[1u8; 3]), &mut wire, 4, 16, &RawCodec).is_err()
        );
        wire.clear();
        assert!(
            encode_stream(&mut Cursor::new(&[1u8; 5]), &mut wire, 4, 16, &RawCodec).is_err()
        );
        wire.clear();
        assert!(
            encode_stream(&mut Cursor::new(&[1u8; 1]), &mut wire, 0, 16, &RawCodec).is_err()
        );
    }

    #[test]
    fn raw_codec_rejects_mismatched_decompress_len() {
        assert!(RawCodec.decompress(&[1, 2, 3], 4).is_err());
        assert!(RawCodec.decompress(&[1, 2, 3], 2).is_err());
        assert_eq!(RawCodec.decompress(&[1, 2, 3], 3).unwrap(), vec![1, 2, 3]);
    }
}
