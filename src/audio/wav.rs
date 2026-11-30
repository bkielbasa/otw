//! WAV files (RIFF WAVE): what `PlaySound` plays, and what the Linux test
//! runner writes the mixer's output to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::format::Format;

/// A WAV file's format and its samples: None when it is not a RIFF WAVE
/// file of PCM or float samples.
pub fn parse(bytes: &[u8]) -> Option<(Format, &[u8])> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut format = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        // A chunk may claim more than the file has (a file cut short, or
        // written while recording): what is there is played.
        let end = body.saturating_add(size).min(bytes.len());
        match id {
            b"fmt " => format = Some(Format::parse(&bytes[body..end])?),
            b"data" => return Some((format?, &bytes[body..end])),
            _ => {}
        }
        // Chunks are padded to an even size.
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    None
}

/// The 44-byte header of a WAV file of 16-bit PCM with `data_bytes` of
/// samples.
pub fn header(rate: u32, channels: u16, data_bytes: u32) -> [u8; 44] {
    let mut out = [0u8; 44];
    let block = channels * 2;
    out[..4].copy_from_slice(b"RIFF");
    out[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    out[8..16].copy_from_slice(b"WAVEfmt ");
    out[16..20].copy_from_slice(&16u32.to_le_bytes());
    out[20..22].copy_from_slice(&1u16.to_le_bytes());
    out[22..24].copy_from_slice(&channels.to_le_bytes());
    out[24..28].copy_from_slice(&rate.to_le_bytes());
    out[28..32].copy_from_slice(&(rate * block as u32).to_le_bytes());
    out[32..34].copy_from_slice(&block.to_le_bytes());
    out[34..36].copy_from_slice(&16u16.to_le_bytes());
    out[36..40].copy_from_slice(b"data");
    out[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    out
}

/// The sound of the system's default event (a program's `MessageBeep`,
/// `PlaySound` of an alias with no file): a short two-note chime.
pub fn chime() -> Vec<[f32; 2]> {
    let rate = super::mixer::RATE as f32;
    let notes = [(880.0f32, 0.0f32), (1318.5, 0.09)];
    let length = (0.45 * rate) as usize;
    (0..length)
        .map(|i| {
            let t = i as f32 / rate;
            let mut value = 0.0;
            for (frequency, start) in notes {
                if t >= start {
                    let since = t - start;
                    let envelope = (-since * 9.0).exp() * (since * 400.0).min(1.0);
                    value += 0.22 * envelope * (2.0 * core::f32::consts::PI * frequency * since).sin();
                }
            }
            [value, value]
        })
        .collect()
}

/// A plain tone (`Beep`): `frequency` Hz for `ms` milliseconds, with soft
/// edges.
pub fn tone(frequency: u32, ms: u32) -> Vec<[f32; 2]> {
    let rate = super::mixer::RATE as f32;
    let length = (ms as f32 / 1000.0 * rate) as usize;
    let edge = (0.005 * rate) as usize;
    (0..length)
        .map(|i| {
            let t = i as f32 / rate;
            let fade = (i.min(length - i) as f32 / edge.max(1) as f32).min(1.0);
            let value = 0.25 * fade * (2.0 * core::f32::consts::PI * frequency as f32 * t).sin();
            [value, value]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(format_chunk: &[u8], data: &[u8], extra: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
        out.extend_from_slice(extra);
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&(format_chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(format_chunk);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn the_header_written_is_read_back() {
        let mut bytes = header(48_000, 2, 8).to_vec();
        bytes.extend_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0]);
        let (format, data) = parse(&bytes).expect("a WAV file");
        assert_eq!(format, Format::pcm(48_000, 2, 16));
        assert_eq!(data, &[1, 0, 2, 0, 3, 0, 4, 0]);
    }

    #[test]
    fn other_chunks_are_skipped_with_their_padding() {
        let format = &header(8000, 1, 0)[20..36];
        // A LIST chunk of odd size, padded.
        let bytes = file(format, &[9, 9], b"LIST\x03\0\0\0abc\0");
        let (format, data) = parse(&bytes).unwrap();
        assert_eq!((format.rate, data), (8000, &[9u8, 9][..]));
    }

    #[test]
    fn a_data_chunk_cut_short_plays_what_there_is() {
        let mut bytes = file(&header(8000, 1, 0)[20..36], &[1, 2, 3, 4], b"");
        bytes.truncate(bytes.len() - 2);
        assert_eq!(parse(&bytes).unwrap().1, &[1, 2]);
    }

    #[test]
    fn not_a_wav_file() {
        assert!(parse(b"RIFF\0\0\0\0AVI LIST").is_none());
        assert!(parse(b"").is_none());
        // Data before its format.
        let bytes = b"RIFF\0\0\0\0WAVEdata\x02\0\0\0\0\0".to_vec();
        assert!(parse(&bytes).is_none());
    }

    #[test]
    fn the_chime_and_tones_are_audible_and_in_range() {
        let chime = chime();
        assert!(chime.iter().any(|f| f[0].abs() > 0.1));
        assert!(chime.iter().all(|f| f[0].abs() <= 1.0));
        let beep = tone(1000, 100);
        assert_eq!(beep.len(), 4800);
        assert!(beep[0][0].abs() < 1e-3 && beep.iter().any(|f| f[0] > 0.2));
    }
}
