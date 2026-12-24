//! Sound: sample formats, the system's mixer of every program's streams,
//! WAV files, and what the kernel's HD Audio driver says to the hardware.
//!
//! Programs' streams (winmm's `waveOut`, WASAPI, `PlaySound`: see
//! `win32::audio`) go into the one mixer; the kernel's sound card driver
//! takes the mix out. Where there is no card (or on Linux, in the test
//! runner) the clock takes it instead, so that programs see their sound
//! play for as long as it lasts; with OTW_AUDIO_WAV=path (Linux) it is
//! written to that WAV file.
//!
//! Recording goes the other way (`input`): the card's driver hands what
//! its input recorded to every program recording (`waveIn`, WASAPI
//! capture clients); without a card the clock records silence (or, on
//! Linux, the WAV file OTW_AUDIO_IN names).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod format;
pub mod hda;
pub mod input;
pub mod loopback;
pub mod mixer;
pub mod outputs;
pub mod wav;

/// Microseconds on a steady clock.
pub fn now_us() -> u64 {
    #[cfg(feature = "std")]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64
    }
    #[cfg(not(feature = "std"))]
    {
        crate::platform::system().now_us()
    }
}

/// Let the clock take what has played by now, and record what it would
/// have, where no card does.
pub fn catch_up() {
    let now = now_us();
    mixer::with(|mixer| mixer.catch_up(now, capture::write));
    input::with(|recorder| recorder.catch_up(now, input::clock_source));
}

#[cfg(feature = "std")]
mod capture {
    //! OTW_AUDIO_WAV: the mixer's output (what was played) in a WAV file.
    use std::io::{Seek, SeekFrom, Write};

    static WRITTEN: std::sync::Mutex<Option<(std::fs::File, u32)>> = std::sync::Mutex::new(None);

    pub fn write(frames: &[[f32; 2]]) {
        let Some(path) = std::env::var_os("OTW_AUDIO_WAV") else { return };
        let mut written = WRITTEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if written.is_none() {
            let Ok(file) = std::fs::File::create(&path) else { return };
            *written = Some((file, 0));
        }
        let Some((file, bytes)) = written.as_mut() else { return };
        let samples: Vec<u8> = frames
            .iter()
            .flat_map(|f| [super::format::to_i16(f[0]), super::format::to_i16(f[1])])
            .flat_map(i16::to_le_bytes)
            .collect();
        *bytes += samples.len() as u32;
        let header = super::wav::header(super::mixer::RATE, 2, *bytes);
        let _ = file.seek(SeekFrom::Start(0)).and_then(|_| file.write_all(&header));
        let _ = file.seek(SeekFrom::Start(44 + (*bytes - samples.len() as u32) as u64)).and_then(|_| file.write_all(&samples));
    }
}

#[cfg(not(feature = "std"))]
mod capture {
    pub fn write(_frames: &[[f32; 2]]) {}
}
