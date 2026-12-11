//! Sound from a program: the hand-built SOUND.EXE (see
//! scripts/build-sound-pe.py) plays a 441 Hz square wave through waveOut
//! (waiting on its CALLBACK_EVENT) and then through PlaySound. Without a
//! sound card the mixer's frames are taken by the clock, and
//! OTW_AUDIO_WAV records them: the recording is the program's tone.

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const SOUND_EXE: &[u8] = include_bytes!("../binaries/guests/SOUND.EXE");

#[test]
fn a_program_plays_a_tone_through_wave_out_and_play_sound() {
    let wav = std::env::temp_dir().join(format!("otw-sound-test-{}.wav", std::process::id()));
    // This test is the only one in its process.
    std::env::set_var("OTW_AUDIO_WAV", &wav);
    let image = PeImage::parse(SOUND_EXE.to_vec()).expect("SOUND.EXE parses");
    let started = std::time::Instant::now();
    drive::own("sound");
    let result = Vm::new(image).expect("maps").run().expect("runs");
    assert_eq!(result.exit_code, 0, "the step that failed");
    // Two quarter seconds of sound, played in real time.
    assert!(started.elapsed() >= std::time::Duration::from_millis(400), "{:?}", started.elapsed());

    let bytes = std::fs::read(&wav).expect("the recording");
    let _ = std::fs::remove_file(&wav);
    let (format, data) = otw_vm::audio::wav::parse(&bytes).expect("a WAV file");
    assert_eq!((format.rate, format.channels, format.bits), (48_000, 2, 16));
    let left: Vec<i16> = data.chunks_exact(4).map(|f| i16::from_le_bytes([f[0], f[1]])).collect();
    let sounding: Vec<i16> = left.iter().copied().filter(|&s| s != 0).collect();
    let seconds = sounding.len() as f64 / 48_000.0;
    assert!((0.45..0.55).contains(&seconds), "{seconds} s of sound");
    // Its level: 8000 of 32768, through the mixer at full volume.
    let peak = sounding.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!((7900..=8100).contains(&peak), "peak {peak}");
    // Its pitch, from the sign changes.
    let changes = sounding.windows(2).filter(|w| (w[0] > 0) != (w[1] > 0)).count();
    let frequency = changes as f64 / 2.0 / seconds;
    assert!((430.0..452.0).contains(&frequency), "{frequency} Hz");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
