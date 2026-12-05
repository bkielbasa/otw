//! Sample formats: what programs describe with a `WAVEFORMATEX` (or its
//! `WAVEFORMATEXTENSIBLE` form), and turning their samples into the
//! mixer's (stereo, 32-bit float) and the mixer's into a sound card's
//! (16-bit integers).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// `WAVE_FORMAT_PCM`, `WAVE_FORMAT_IEEE_FLOAT`, `WAVE_FORMAT_EXTENSIBLE`.
pub const WAVE_FORMAT_PCM: u16 = 1;
pub const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
pub const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// The tail every `KSDATAFORMAT_SUBTYPE_*` GUID shares
/// ({0000000x-0000-0010-8000-00aa00389b71}), after its first four bytes.
const SUBTYPE_TAIL: [u8; 12] = [0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71];

/// A stream's samples: so many frames a second, each of `channels`
/// samples of `bits` bits, integers or (32-bit) floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    pub float: bool,
}

impl Format {
    pub const fn pcm(rate: u32, channels: u16, bits: u16) -> Self {
        Self { rate, channels, bits, float: false }
    }

    pub const fn float(rate: u32, channels: u16) -> Self {
        Self { rate, channels, bits: 32, float: true }
    }

    /// Bytes per frame (`nBlockAlign`).
    pub fn block_align(&self) -> usize {
        self.channels as usize * (self.bits as usize / 8)
    }

    /// Whether the mixer can play it.
    pub fn supported(&self) -> bool {
        let bits_ok = if self.float { self.bits == 32 } else { matches!(self.bits, 8 | 16 | 24 | 32) };
        bits_ok && (1..=8).contains(&self.channels) && (1000..=384_000).contains(&self.rate)
    }

    /// A `WAVEFORMATEX` (18 bytes, or more with its extension): None when
    /// it is not PCM or float samples.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 16 {
            return None;
        }
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let tag = u16_at(0);
        let channels = u16_at(2);
        let rate = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
        let bits = u16_at(14);
        let float = match tag {
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE => {
                // cbSize, wValidBitsPerSample, dwChannelMask, SubFormat.
                let sub = bytes.get(24..40)?;
                if sub[2..4] != [0, 0] || sub[4..] != SUBTYPE_TAIL {
                    return None;
                }
                match u16::from_le_bytes([sub[0], sub[1]]) {
                    WAVE_FORMAT_PCM => false,
                    WAVE_FORMAT_IEEE_FLOAT => true,
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some(Self { rate, channels, bits, float })
    }

    /// The format as a `WAVEFORMATEXTENSIBLE` (40 bytes), as Windows' audio
    /// engine reports its own (`IAudioClient::GetMixFormat`).
    pub fn extensible(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(40);
        let block = self.block_align() as u16;
        out.extend_from_slice(&WAVE_FORMAT_EXTENSIBLE.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * block as u32).to_le_bytes());
        out.extend_from_slice(&block.to_le_bytes());
        out.extend_from_slice(&self.bits.to_le_bytes());
        out.extend_from_slice(&22u16.to_le_bytes());
        out.extend_from_slice(&self.bits.to_le_bytes());
        out.extend_from_slice(&channel_mask(self.channels).to_le_bytes());
        let sub = if self.float { WAVE_FORMAT_IEEE_FLOAT } else { WAVE_FORMAT_PCM };
        out.extend_from_slice(&(sub as u32).to_le_bytes());
        out.extend_from_slice(&SUBTYPE_TAIL);
        out
    }
}

/// The usual speaker positions for so many channels (`dwChannelMask`).
pub fn channel_mask(channels: u16) -> u32 {
    match channels {
        1 => 0x4,         // front centre
        2 => 0x3,         // front left, right
        4 => 0x33,        // and back left, right
        6 => 0x3F,        // 5.1
        8 => 0x63F,       // 7.1
        n => (1u32 << n.min(31)) - 1,
    }
}

/// One sample as a float in -1..1.
fn sample(bytes: &[u8], format: &Format) -> f32 {
    match (format.float, format.bits) {
        (true, _) => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        (false, 8) => (bytes[0] as f32 - 128.0) / 128.0,
        (false, 16) => i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32768.0,
        (false, 24) => (i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8) as f32 / 8_388_608.0,
        (false, _) => i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f32 / 2_147_483_648.0,
    }
}

/// A frame of any number of channels as stereo: mono on both sides; more
/// than two folded in (centre and back at -3 dB, the low-frequency
/// channel left out).
fn to_stereo(channels: &[f32]) -> [f32; 2] {
    const HALF_POWER: f32 = core::f32::consts::FRAC_1_SQRT_2;
    match channels.len() {
        0 => [0.0; 2],
        1 => [channels[0]; 2],
        2 => [channels[0], channels[1]],
        3 => [channels[0] + HALF_POWER * channels[2], channels[1] + HALF_POWER * channels[2]],
        n => {
            let centre = HALF_POWER * channels[2];
            // 4 channels: FL FR BL BR; 5 and more: FL FR FC LFE BL BR ...
            let (back_left, back_right) = if n == 4 { (channels[2], channels[3]) } else { (channels[4], channels.get(5).copied().unwrap_or(0.0)) };
            let centre = if n == 4 { 0.0 } else { centre };
            [channels[0] + centre + HALF_POWER * back_left, channels[1] + centre + HALF_POWER * back_right]
        }
    }
}

/// The frames in `bytes` (whole frames only) as the mixer's stereo floats.
pub fn decode(bytes: &[u8], format: &Format) -> Vec<[f32; 2]> {
    let block = format.block_align();
    if block == 0 {
        return Vec::new();
    }
    let width = format.bits as usize / 8;
    let mut channels = vec![0.0f32; format.channels as usize];
    bytes
        .chunks_exact(block)
        .map(|frame| {
            for (index, value) in channels.iter_mut().enumerate() {
                *value = sample(&frame[index * width..], format);
            }
            to_stereo(&channels)
        })
        .collect()
}

/// The mixer's stereo frames as `format`'s bytes (what a recording
/// program gets): mono takes the average of left and right; more than two
/// channels get left and right in the first two and silence in the rest.
pub fn encode(frames: &[[f32; 2]], format: &Format) -> Vec<u8> {
    let mut out = Vec::with_capacity(frames.len() * format.block_align());
    let put = |out: &mut Vec<u8>, value: f32| {
        let value = value.clamp(-1.0, 1.0);
        match (format.float, format.bits) {
            (true, _) => out.extend_from_slice(&value.to_le_bytes()),
            (false, 8) => out.push((to_i16(value) as i32 / 256 + 128) as u8),
            (false, 16) => out.extend_from_slice(&to_i16(value).to_le_bytes()),
            (false, 24) => out.extend_from_slice(&((value as f64 * 8_388_607.0).round() as i32).to_le_bytes()[..3]),
            (false, _) => out.extend_from_slice(&((value as f64 * 2_147_483_647.0).round() as i32).to_le_bytes()),
        }
    };
    for frame in frames {
        match format.channels {
            1 => put(&mut out, (frame[0] + frame[1]) / 2.0),
            n => {
                put(&mut out, frame[0]);
                put(&mut out, frame[1]);
                for _ in 2..n {
                    put(&mut out, 0.0);
                }
            }
        }
    }
    out
}

/// A float sample as a 16-bit integer, clipped.
pub fn to_i16(value: f32) -> i16 {
    let scaled = value * 32767.0;
    if scaled.is_nan() {
        0
    } else if scaled >= 32767.0 {
        i16::MAX
    } else if scaled <= -32768.0 {
        i16::MIN
    } else {
        // Round half away from zero.
        (if scaled >= 0.0 { scaled + 0.5 } else { scaled - 0.5 }) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pcm_waveformatex_is_read() {
        // 44.1 kHz, stereo, 16-bit.
        let mut bytes = vec![1, 0, 2, 0];
        bytes.extend_from_slice(&44_100u32.to_le_bytes());
        bytes.extend_from_slice(&176_400u32.to_le_bytes());
        bytes.extend_from_slice(&[4, 0, 16, 0, 0, 0]);
        assert_eq!(Format::parse(&bytes), Some(Format::pcm(44_100, 2, 16)));
    }

    #[test]
    fn the_extensible_form_is_read_back_as_written() {
        for format in [Format::float(48_000, 2), Format::pcm(22_050, 1, 8), Format::pcm(96_000, 6, 24)] {
            let bytes = format.extensible();
            assert_eq!(bytes.len(), 40);
            assert_eq!(Format::parse(&bytes), Some(format));
        }
        // GetMixFormat's: float, 8 bytes a frame, front left and right.
        let mix = Format::float(48_000, 2).extensible();
        assert_eq!(&mix[12..14], &8u16.to_le_bytes());
        assert_eq!(&mix[20..24], &3u32.to_le_bytes());
        assert_eq!(&mix[24..28], &3u32.to_le_bytes(), "KSDATAFORMAT_SUBTYPE_IEEE_FLOAT");
    }

    #[test]
    fn other_encodings_are_not_taken() {
        let mut bytes = Format::pcm(8000, 1, 8).extensible();
        bytes[0] = 2; // ADPCM
        assert_eq!(Format::parse(&bytes), None);
        let mut bytes = Format::pcm(8000, 1, 8).extensible();
        bytes[24] = 0x55; // an MP3 subtype
        assert_eq!(Format::parse(&bytes), None);
        assert!(!Format::pcm(8000, 1, 12).supported());
        assert!(!Format::float(8000, 1).with_bits(64).supported());
    }

    impl Format {
        fn with_bits(mut self, bits: u16) -> Self {
            self.bits = bits;
            self
        }
    }

    #[test]
    fn integer_samples_become_floats_in_range() {
        // 8-bit is unsigned around 128.
        assert_eq!(decode(&[128, 0, 255], &Format::pcm(8000, 1, 8)), vec![[0.0; 2], [-1.0; 2], [127.0 / 128.0; 2]]);
        let bytes: Vec<u8> = [i16::MIN, 0, 16384, i16::MAX].iter().flat_map(|v| v.to_le_bytes()).collect();
        let frames = decode(&bytes, &Format::pcm(8000, 2, 16));
        assert_eq!(frames, vec![[-1.0, 0.0], [0.5, 32767.0 / 32768.0]]);
        // 24-bit: three bytes, sign extended.
        let frames = decode(&[0x00, 0x00, 0x80, 0xFF, 0xFF, 0x3F], &Format::pcm(8000, 1, 24));
        assert_eq!(frames[0], [-1.0; 2]);
        assert!((frames[1][0] - 0.5).abs() < 1e-6);
        // 32-bit integers and floats.
        let frames = decode(&(1i32 << 30).to_le_bytes(), &Format::pcm(8000, 1, 32));
        assert_eq!(frames, vec![[0.5; 2]]);
        let frames = decode(&0.25f32.to_le_bytes(), &Format::float(8000, 1));
        assert_eq!(frames, vec![[0.25; 2]]);
    }

    #[test]
    fn a_partial_frame_at_the_end_is_left_out() {
        assert_eq!(decode(&[0, 0, 0], &Format::pcm(8000, 1, 16)).len(), 1);
    }

    #[test]
    fn surround_folds_into_stereo() {
        // 5.1: FL FR FC LFE BL BR.
        let frame: Vec<u8> = [0.5f32, 0.0, 0.2, 1.0, 0.0, 0.1].iter().flat_map(|v| v.to_le_bytes()).collect();
        let [left, right] = decode(&frame, &Format::float(48_000, 6))[0];
        let c = 0.2 * core::f32::consts::FRAC_1_SQRT_2;
        assert!((left - (0.5 + c)).abs() < 1e-6, "{left}");
        assert!((right - (c + 0.1 * core::f32::consts::FRAC_1_SQRT_2)).abs() < 1e-6, "{right}");
        // Quadraphonic: FL FR BL BR.
        let frame: Vec<u8> = [0.0f32, 0.0, 1.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let [left, right] = decode(&frame, &Format::float(48_000, 4))[0];
        assert!((left - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6 && right == 0.0);
    }

    #[test]
    fn floats_become_clipped_16_bit_samples() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.0), -32767);
        assert_eq!(to_i16(2.5), 32767);
        assert_eq!(to_i16(-7.0), -32768);
        assert_eq!(to_i16(0.5), 16384);
        assert_eq!(to_i16(f32::NAN), 0);
    }

    #[test]
    fn recorded_frames_are_encoded_in_the_programs_format() {
        let frames = [[0.5, -0.5], [1.0, 0.0]];
        let pcm16 = encode(&frames, &Format::pcm(44_100, 2, 16));
        assert_eq!(pcm16, [0x00, 0x40, 0x00, 0xC0, 0xFF, 0x7F, 0, 0]);
        // Mono: the average.
        assert_eq!(encode(&frames, &Format::pcm(8_000, 1, 16)), [0, 0, 0x00, 0x40]);
        assert_eq!(encode(&[[0.0, 0.0]], &Format::pcm(8_000, 1, 8)), [128]);
        let float = encode(&frames, &Format::float(48_000, 2));
        assert_eq!(decode(&float, &Format::float(48_000, 2)), frames.to_vec());
        // Round trips within a step of the format.
        for format in [Format::pcm(48_000, 2, 24), Format::pcm(48_000, 2, 32), Format::pcm(48_000, 4, 16)] {
            let back = decode(&encode(&frames, &format), &format);
            assert!((back[0][0] - 0.5).abs() < 1e-3 && (back[0][1] + 0.5).abs() < 1e-3, "{format:?}: {back:?}");
        }
    }
}
