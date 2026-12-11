//! Recording and DirectSound from a program: AUDIO.EXE (built from
//! scripts/guests/audio.c) records a second from the line in with waveIn
//! and plays it back through DirectSound. Without a sound card the line
//! in is the WAV file OTW_AUDIO_IN names (here a 440 Hz tone) and
//! OTW_AUDIO_WAV records what the mixer plays: the program hears the tone
//! at its pitch, and its playback is the tone again.

#[path = "common/drive.rs"]
mod drive;

use otw_vm::{kernel::pe::PeImage, vm::Vm};

const AUDIO_EXE: &[u8] = include_bytes!("../binaries/guests/AUDIO.EXE");

#[test]
fn a_program_records_the_line_in_and_plays_it_through_direct_sound() {
    let dir = std::env::temp_dir();
    let (line_in, wav) = (dir.join(format!("otw-line-in-{}.wav", std::process::id())), dir.join(format!("otw-dsound-{}.wav", std::process::id())));
    // A second of 440 Hz at a quarter of full scale, 48 kHz 16-bit stereo.
    let mut tone = otw_vm::audio::wav::header(48_000, 2, 48_000 * 4).to_vec();
    for i in 0..48_000 {
        let sample = (8192.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / 48_000.0).sin()) as i16;
        tone.extend_from_slice(&sample.to_le_bytes());
        tone.extend_from_slice(&sample.to_le_bytes());
    }
    std::fs::write(&line_in, &tone).expect("the line in's file");
    // This test is the only one in its process.
    std::env::set_var("OTW_AUDIO_IN", &line_in);
    std::env::set_var("OTW_AUDIO_WAV", &wav);
    let image = PeImage::parse(AUDIO_EXE.to_vec()).expect("AUDIO.EXE parses");
    drive::own("audio");
    let result = Vm::new(image).expect("maps").run().expect("runs");
    let _ = std::fs::remove_file(&line_in);
    // It ends with the pitch it heard (a step that failed is below 20).
    assert!((436..=444).contains(&result.exit_code), "exit code {}", result.exit_code);

    let bytes = std::fs::read(&wav).expect("the recording of the output");
    let _ = std::fs::remove_file(&wav);
    let (format, data) = otw_vm::audio::wav::parse(&bytes).expect("a WAV file");
    assert_eq!((format.rate, format.channels, format.bits), (48_000, 2, 16));
    let left: Vec<i16> = data.chunks_exact(4).map(|f| i16::from_le_bytes([f[0], f[1]])).collect();
    let sounding: Vec<i16> = left.iter().copied().filter(|&s| s.unsigned_abs() > 16).collect();
    let seconds = sounding.len() as f64 / 48_000.0;
    // The second it recorded, played once (DirectSound).
    assert!((0.9..1.1).contains(&seconds), "{seconds} s of sound");
    let peak = sounding.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!((8000..=8300).contains(&peak), "peak {peak}");
    let rising = sounding.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
    let frequency = rising as f64 / seconds;
    assert!((430.0..450.0).contains(&frequency), "{frequency} Hz");
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
