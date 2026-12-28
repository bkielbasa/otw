//! LZNT1, the compression of NTFS compressed files: a compression unit
//! (16 clusters, usually) is stored as a series of chunks, each holding
//! up to 4 KiB of the file, either as is or as literals and back
//! references into the chunk.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::vec::Vec;

use super::NtfsError;

/// The bytes a chunk holds.
pub const CHUNK: usize = 4096;

fn corrupt() -> NtfsError {
    NtfsError::Corrupt("bad LZNT1 compressed data".into())
}

/// Decompress `input` into at most `limit` bytes. A chunk that holds less
/// than 4 KiB is followed by zeros up to the next chunk.
pub(super) fn decompress(input: &[u8], limit: usize) -> Result<Vec<u8>, NtfsError> {
    let mut out: Vec<u8> = Vec::with_capacity(limit.min(1 << 20));
    let mut pos = 0usize;
    while pos + 2 <= input.len() && out.len() < limit {
        let header = u16::from_le_bytes([input[pos], input[pos + 1]]);
        if header == 0 {
            break;
        }
        let size = (header & 0x0fff) as usize + 1;
        let compressed = header & 0x8000 != 0;
        let data = input.get(pos + 2..pos + 2 + size).ok_or_else(corrupt)?;
        pos += 2 + size;
        let chunk_start = out.len();
        if !compressed {
            out.extend_from_slice(&data[..size.min(CHUNK)]);
        } else {
            decompress_chunk(data, &mut out, chunk_start)?;
        }
        // A short chunk: the rest of its 4 KiB is zeros (unless it was the
        // last).
        let filled = out.len() - chunk_start;
        if filled < CHUNK && pos + 2 <= input.len() && u16::from_le_bytes([input[pos], input[pos + 1]]) != 0 {
            out.resize(chunk_start + CHUNK, 0);
        }
    }
    out.truncate(limit);
    Ok(out)
}

/// Append what a compressed chunk's `data` (after its header) holds to
/// `out`, where the chunk starts at `chunk_start`.
pub fn decompress_chunk(data: &[u8], out: &mut Vec<u8>, chunk_start: usize) -> Result<(), NtfsError> {
    let mut i = 0usize;
    while i < data.len() {
        let flags = data[i];
        i += 1;
        for bit in 0..8 {
            if i >= data.len() {
                return Ok(());
            }
            let written = out.len() - chunk_start;
            if written >= CHUNK {
                return Err(corrupt());
            }
            if flags & (1 << bit) == 0 {
                out.push(data[i]);
                i += 1;
                continue;
            }
            let token = u16::from_le_bytes([data[i], *data.get(i + 1).ok_or_else(corrupt)?]) as usize;
            i += 2;
            if written == 0 {
                return Err(corrupt());
            }
            // The split between offset and length bits moves as the chunk
            // fills: 4 offset bits for the first 16 bytes, up to 12.
            let mut length_bits = 12u32;
            let mut at = written - 1;
            while at >= 0x10 {
                length_bits -= 1;
                at >>= 1;
            }
            let length = (token & ((1 << length_bits) - 1)) + 3;
            let back = (token >> length_bits) + 1;
            if back > written || written + length > CHUNK {
                return Err(corrupt());
            }
            let from = out.len() - back;
            for k in 0..length {
                let byte = out[from + k];
                out.push(byte);
            }
        }
    }
    Ok(())
}

/// Compress (greedy matching): RtlCompressBuffer's chunks, without the
/// zeros after the last (#2255). Like Windows (`ntdll2255.c`), a chunk is
/// stored as it is only when compressed it is no shorter than 4 KiB.
pub fn compress(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in input.chunks(CHUNK) {
        let mut body = Vec::new();
        let mut pos = 0usize;
        while pos < chunk.len() {
            let flag_at = body.len();
            body.push(0u8);
            for bit in 0..8 {
                if pos >= chunk.len() {
                    break;
                }
                let mut length_bits = 12u32;
                let mut at = pos.max(1) - 1;
                while at >= 0x10 {
                    length_bits -= 1;
                    at >>= 1;
                }
                let max_len = ((1usize << length_bits) - 1 + 3).min(chunk.len() - pos);
                let max_back = (1usize << (16 - length_bits)).min(pos);
                let mut best = (0usize, 0usize);
                for back in 1..=max_back {
                    let mut len = 0;
                    while len < max_len && chunk[pos - back + len] == chunk[pos + len] {
                        len += 1;
                    }
                    if len > best.0 {
                        best = (len, back);
                        if len == max_len {
                            break;
                        }
                    }
                }
                if best.0 >= 3 {
                    let token = ((best.1 - 1) << length_bits) | (best.0 - 3);
                    body.extend_from_slice(&(token as u16).to_le_bytes());
                    body[flag_at] |= 1 << bit;
                    pos += best.0;
                } else {
                    body.push(chunk[pos]);
                    pos += 1;
                }
            }
        }
        if body.len() >= CHUNK {
            out.extend_from_slice(&(0x3000u16 | (chunk.len() as u16 - 1)).to_le_bytes());
            out.extend_from_slice(chunk);
        } else {
            out.extend_from_slice(&(0xb000u16 | (body.len() as u16 - 1)).to_le_bytes());
            out.extend_from_slice(&body);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn round_trips_text_and_runs() {
        let text: Vec<u8> = (0..20_000).flat_map(|i| format!("line {i} of a file\n").into_bytes()).collect();
        let packed = compress(&text);
        assert!(packed.len() < text.len() / 2);
        assert_eq!(decompress(&packed, text.len()).unwrap(), text);
        let zeros = vec![0u8; 3 * CHUNK + 17];
        assert_eq!(decompress(&compress(&zeros), zeros.len()).unwrap(), zeros);
    }

    #[test]
    fn incompressible_chunks_are_stored() {
        let mut x = 0x9e37_79b9u32;
        let noise: Vec<u8> = (0..CHUNK * 2)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let packed = compress(&noise);
        assert_eq!(packed[1] & 0x80, 0);
        assert_eq!(decompress(&packed, noise.len()).unwrap(), noise);
    }

    #[test]
    fn known_stream() {
        // "abcabcabcabc": literals a b c, then a 9-byte match 3 back.
        let stream = [0x05, 0xb0, 0x08, b'a', b'b', b'c', 0x06, 0x20];
        assert_eq!(decompress(&stream, 100).unwrap(), b"abcabcabcabc");
    }

    #[test]
    fn corrupt_streams_fail_or_stop_without_panicking() {
        // A back reference before the chunk start.
        assert!(decompress(&[0x02, 0xb0, 0x01, 0x00, 0x10], 100).is_err());
        // A chunk longer than the input.
        assert!(decompress(&[0xff, 0xbf, 0x00], 100).is_err());
        // Random bytes never panic.
        let mut seed = 12345u32;
        for _ in 0..2000 {
            let len = (seed % 300) as usize;
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (seed >> 16) as u8
                })
                .collect();
            let _ = decompress(&bytes, 65536);
        }
    }
}
