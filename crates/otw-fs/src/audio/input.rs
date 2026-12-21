//! Recording: what the sound card's input (its line in or microphone)
//! takes, handed to every program recording at the time.
//!
//! The card's driver pushes what it recorded at [`RATE`] (`push`); each
//! running recording stream takes it at its own rate (linear
//! interpolation; a straight copy at the card's rate) into a queue the
//! program reads from (`read`: `waveInAddBuffer`'s buffers,
//! `IAudioCaptureClient::GetBuffer`). Where there is no card (or in the
//! test runner) the clock records instead (`catch_up`): silence, or on
//! Linux the WAV file OTW_AUDIO_IN names, again and again.
//!
//! A stream counts the frames it has recorded (at its own rate), which is
//! what `waveInGetPosition` and the capture client's device position go
//! by. A queue nobody reads keeps the last few seconds only.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::mixer::RATE;

/// The most a stream keeps unread: four seconds at its rate.
const KEEP_SECONDS: usize = 4;

#[derive(Clone, Debug)]
pub struct Stream {
    pub id: u32,
    /// The process recording (its streams go when it ends).
    pub owner: u32,
    pub name: String,
    rate: u32,
    queue: VecDeque<[f32; 2]>,
    /// Where the next frame of this stream falls after `previous`, in the
    /// card's frames (when resampling).
    phase: f64,
    /// The card's last frame.
    previous: [f32; 2],
    /// Frames recorded since the stream opened or was reset (at its rate).
    recorded: u64,
    /// Frames dropped because nobody read them in time.
    pub overrun: u64,
    pub running: bool,
}

impl Stream {
    /// Take the card's frames, at this stream's rate.
    fn take(&mut self, frames: &[[f32; 2]]) {
        if self.rate == RATE {
            self.queue.extend(frames.iter().copied());
            self.recorded += frames.len() as u64;
        } else {
            // Each frame of the stream falls `step` of the card's frames
            // after the one before.
            let step = RATE as f64 / self.rate as f64;
            for &frame in frames {
                while self.phase < 1.0 {
                    let t = self.phase as f32;
                    let p = self.previous;
                    self.queue.push_back([p[0] + (frame[0] - p[0]) * t, p[1] + (frame[1] - p[1]) * t]);
                    self.recorded += 1;
                    self.phase += step;
                }
                self.phase -= 1.0;
                self.previous = frame;
            }
        }
        let keep = self.rate as usize * KEEP_SECONDS;
        if self.queue.len() > keep {
            let drop = self.queue.len() - keep;
            self.queue.drain(..drop);
            self.overrun += drop as u64;
        }
    }
}

pub struct Recorder {
    streams: Vec<Stream>,
    next_id: u32,
    /// A driver records (the clock does not).
    hardware: Option<String>,
    /// The clock that records without a card: (microseconds when it
    /// started, frames recorded since).
    clock: Option<(u64, u64)>,
    /// Frames the card (or clock) recorded.
    pub recorded: u64,
    /// The input's level (0..1) and mute.
    pub volume: f32,
    pub muted: bool,
    /// Changes of the level or mute, so that controls can show (and keep)
    /// them.
    pub generation: u32,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder {
    pub const fn new() -> Self {
        Self { streams: Vec::new(), next_id: 1, hardware: None, clock: None, recorded: 0, volume: 1.0, muted: false, generation: 0 }
    }

    /// A new stream of `owner`'s, stopped, at `rate` frames a second.
    pub fn open(&mut self, owner: u32, rate: u32, name: &str) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.streams.push(Stream {
            id,
            owner,
            name: name.to_owned(),
            rate: rate.max(1),
            queue: VecDeque::new(),
            phase: 0.0,
            previous: [0.0; 2],
            recorded: 0,
            overrun: 0,
            running: false,
        });
        id
    }

    pub fn close(&mut self, id: u32) {
        self.streams.retain(|s| s.id != id);
    }

    /// Every stream of a process that ended.
    pub fn close_owner(&mut self, owner: u32) {
        self.streams.retain(|s| s.owner != owner);
    }

    pub fn stream(&self, id: u32) -> Option<&Stream> {
        self.streams.iter().find(|s| s.id == id)
    }

    fn stream_mut(&mut self, id: u32) -> Option<&mut Stream> {
        self.streams.iter_mut().find(|s| s.id == id)
    }

    /// Start or stop recording on a stream (what it has stays).
    pub fn set_running(&mut self, id: u32, running: bool) {
        if let Some(stream) = self.stream_mut(id) {
            stream.running = running;
        }
    }

    /// Frames recorded and not yet read.
    pub fn available(&self, id: u32) -> usize {
        self.stream(id).map_or(0, |s| s.queue.len())
    }

    /// Read up to `count` frames.
    pub fn read(&mut self, id: u32, count: usize) -> Vec<[f32; 2]> {
        match self.stream_mut(id) {
            Some(stream) => {
                let n = count.min(stream.queue.len());
                stream.queue.drain(..n).collect()
            }
            None => Vec::new(),
        }
    }

    /// Look at the first `count` frames without taking them.
    pub fn peek(&self, id: u32, count: usize) -> Vec<[f32; 2]> {
        self.stream(id).map(|s| s.queue.iter().take(count).copied().collect()).unwrap_or_default()
    }

    /// Frames recorded since the stream opened (or was reset).
    pub fn recorded(&self, id: u32) -> u64 {
        self.stream(id).map_or(0, |s| s.recorded)
    }

    /// Drop what is unread and count from 0 again.
    pub fn reset(&mut self, id: u32) {
        if let Some(stream) = self.stream_mut(id) {
            stream.queue.clear();
            stream.recorded = 0;
            stream.phase = 0.0;
            stream.previous = [0.0; 2];
        }
    }

    /// Whether any stream records now.
    pub fn active(&self) -> bool {
        self.streams.iter().any(|s| s.running)
    }

    /// The input's level and mute (what the microphone's slider and mute
    /// switch set, #501).
    pub fn set_level(&mut self, volume: f32, muted: bool) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = muted;
        self.generation = self.generation.wrapping_add(1);
    }

    /// The programs recording now, each once, in the order they started:
    /// (process id, name). What the microphone's in-use indicator names.
    pub fn recording(&self) -> Vec<(u32, String)> {
        let mut who: Vec<(u32, String)> = Vec::new();
        for stream in self.streams.iter().filter(|s| s.running) {
            if !who.iter().any(|(owner, _)| *owner == stream.owner) {
                who.push((stream.owner, stream.name.clone()));
            }
        }
        who
    }

    /// What the card recorded (at [`RATE`]): each running stream takes it.
    pub fn push(&mut self, frames: &[[f32; 2]]) {
        self.recorded += frames.len() as u64;
        if !self.active() {
            return;
        }
        let gain = if self.muted { 0.0 } else { self.volume };
        let scaled: Vec<[f32; 2]>;
        let frames = if gain == 1.0 {
            frames
        } else {
            scaled = frames.iter().map(|f| [f[0] * gain, f[1] * gain]).collect();
            &scaled
        };
        for stream in self.streams.iter_mut().filter(|s| s.running) {
            stream.take(frames);
        }
    }

    /// What the card recorded as interleaved 16-bit stereo samples.
    pub fn push_i16(&mut self, samples: &[i16]) {
        let frames: Vec<[f32; 2]> = samples.chunks_exact(2).map(|p| [p[0] as f32 / 32768.0, p[1] as f32 / 32768.0]).collect();
        self.push(&frames);
    }

    /// A sound card driver records from now on (named for the programs).
    pub fn attach_hardware(&mut self, name: &str) {
        self.hardware = Some(name.to_owned());
        self.clock = None;
    }

    /// The driver stopped recording (its device went): the clock records
    /// again.
    pub fn detach_hardware(&mut self) {
        self.hardware = None;
    }

    pub fn hardware(&self) -> Option<&str> {
        self.hardware.as_deref()
    }

    /// Without a card: record what the clock says has passed by `now_us`,
    /// the frames from `source` (which fills the slice it is given). At
    /// most a few seconds at once.
    pub fn catch_up(&mut self, now_us: u64, mut source: impl FnMut(&mut [[f32; 2]])) {
        if self.hardware.is_some() {
            return;
        }
        let (start, taken) = *self.clock.get_or_insert((now_us, 0));
        let due = now_us.saturating_sub(start) as u128 * RATE as u128 / 1_000_000;
        let mut missing = (due as u64).saturating_sub(taken);
        self.clock = Some((start, taken + missing));
        missing = missing.min(5 * RATE as u64);
        if !self.active() {
            self.recorded += missing;
            return;
        }
        let mut chunk = vec![[0.0f32; 2]; 1024];
        while missing > 0 {
            let n = missing.min(chunk.len() as u64) as usize;
            chunk[..n].fill([0.0; 2]);
            source(&mut chunk[..n]);
            self.push(&chunk[..n]);
            missing -= n as u64;
        }
    }
}

/// The system's recorder.
static RECORDER: std::sync::Mutex<Recorder> = std::sync::Mutex::new(Recorder::new());

#[cfg(all(feature = "std", feature = "testing"))]
::std::thread_local! {
    /// A test's own recorder ([`own_for_test`]), for its thread alone.
    static OWN: ::std::cell::RefCell<Option<Recorder>> = const { ::std::cell::RefCell::new(None) };
}

/// A unit test gets a recorder of its own: from now on [`with`] on its
/// thread uses it, with no card, at full level and unmuted, and no other
/// test's microphone level, mute or streams reach it. The shell's tests
/// take one: the desktop keeps the volume once neither the mixer nor the
/// recorder has changed for a moment, and another test setting the
/// system's microphone level in between kept the mute from being saved
/// (#1176). Until the guard goes.
#[cfg(all(feature = "std", feature = "testing"))]
#[must_use]
pub fn own_for_test() -> OwnRecorder {
    OWN.with(|r| *r.borrow_mut() = Some(Recorder::new()));
    OwnRecorder(())
}

/// A test's own recorder, while this is kept ([`own_for_test`]).
#[cfg(all(feature = "std", feature = "testing"))]
pub struct OwnRecorder(());

#[cfg(all(feature = "std", feature = "testing"))]
impl Drop for OwnRecorder {
    fn drop(&mut self) {
        OWN.with(|r| *r.borrow_mut() = None);
    }
}

/// Use the system's recorder (a unit test's own, if it took one).
pub fn with<R>(f: impl FnOnce(&mut Recorder) -> R) -> R {
    #[cfg(all(feature = "std", feature = "testing"))]
    if OWN.with(|r| r.borrow().is_some()) {
        return OWN.with(|r| f(r.borrow_mut().as_mut().expect("the test's own recorder")));
    }
    f(&mut RECORDER.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// What the clock records where no card does: silence, or (Linux) the WAV
/// file OTW_AUDIO_IN names, looped, at the card's rate.
#[cfg(feature = "std")]
pub fn clock_source(out: &mut [[f32; 2]]) {
    static FILE: std::sync::Mutex<Option<(Vec<[f32; 2]>, usize)>> = std::sync::Mutex::new(None);
    let mut file = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if file.is_none() {
        let frames = std::env::var_os("OTW_AUDIO_IN")
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| super::wav::parse(&bytes).map(|(format, data)| resample(&super::format::decode(data, &format), format.rate)))
            .unwrap_or_default();
        *file = Some((frames, 0));
    }
    let Some((frames, at)) = file.as_mut() else { return };
    if frames.is_empty() {
        return;
    }
    for slot in out.iter_mut() {
        *slot = frames[*at];
        *at = (*at + 1) % frames.len();
    }
}

#[cfg(not(feature = "std"))]
pub fn clock_source(_out: &mut [[f32; 2]]) {}

/// Frames at `rate` as frames at the card's rate.
pub fn resample(frames: &[[f32; 2]], rate: u32) -> Vec<[f32; 2]> {
    if rate == RATE || frames.is_empty() {
        return frames.to_vec();
    }
    let count = (frames.len() as u64 * RATE as u64 / rate.max(1) as u64) as usize;
    (0..count)
        .map(|i| {
            let at = i as f64 * rate as f64 / RATE as f64;
            let (index, t) = (at as usize, (at.fract()) as f32);
            let a = frames[index.min(frames.len() - 1)];
            let b = frames[(index + 1).min(frames.len() - 1)];
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_at_the_cards_rate_records_what_the_card_did() {
        let mut recorder = Recorder::new();
        let id = recorder.open(1, RATE, "a");
        recorder.push(&[[0.5, -0.5]; 3]);
        assert_eq!(recorder.available(id), 0, "stopped: nothing recorded");
        recorder.set_running(id, true);
        let frames: Vec<[f32; 2]> = (0..10).map(|i| [i as f32 / 10.0, 0.0]).collect();
        recorder.push(&frames);
        assert_eq!((recorder.available(id), recorder.recorded(id)), (10, 10));
        assert_eq!(recorder.peek(id, 2), frames[..2].to_vec());
        assert_eq!(recorder.read(id, 4), frames[..4].to_vec());
        assert_eq!(recorder.read(id, 100), frames[4..].to_vec());
        assert_eq!(recorder.recorded, 13);
    }

    #[test]
    fn a_slower_stream_gets_its_rate() {
        let mut recorder = Recorder::new();
        let id = recorder.open(1, RATE / 2, "a");
        recorder.set_running(id, true);
        // A ramp at 48 kHz: at 24 kHz every other frame (interpolated
        // from the frame before the first, silence).
        let frames: Vec<[f32; 2]> = (1..=8).map(|i| [i as f32; 2]).collect();
        recorder.push(&frames);
        let got: Vec<f32> = recorder.read(id, 100).iter().map(|f| f[0]).collect();
        assert_eq!(got, vec![0.0, 2.0, 4.0, 6.0]);
        assert_eq!(recorder.recorded(id), 4);
        // 44.1 kHz: a second at the card's rate is a second at its own.
        let id = recorder.open(1, 44_100, "b");
        recorder.set_running(id, true);
        recorder.push(&vec![[0.25; 2]; RATE as usize]);
        assert!((44_099..=44_101).contains(&recorder.recorded(id)), "{}", recorder.recorded(id));
    }

    #[test]
    fn several_programs_record_the_same_sound_and_a_full_queue_keeps_the_last_seconds() {
        let mut recorder = Recorder::new();
        let a = recorder.open(1, RATE, "a");
        let b = recorder.open(2, RATE, "b");
        recorder.set_running(a, true);
        recorder.set_running(b, true);
        recorder.push(&[[0.1; 2]; 5]);
        assert_eq!((recorder.available(a), recorder.available(b)), (5, 5));
        recorder.push(&vec![[0.2; 2]; RATE as usize * KEEP_SECONDS]);
        assert_eq!(recorder.available(a), RATE as usize * KEEP_SECONDS);
        assert_eq!(recorder.stream(a).unwrap().overrun, 5);
        assert_eq!(recorder.read(a, 1), vec![[0.2; 2]], "the oldest went");
        recorder.reset(b);
        assert_eq!((recorder.available(b), recorder.recorded(b)), (0, 0));
        recorder.close_owner(1);
        assert!(recorder.stream(a).is_none() && recorder.stream(b).is_some());
    }

    #[test]
    fn the_input_level_and_mute_scale_what_is_recorded() {
        let mut recorder = Recorder::new();
        let id = recorder.open(1, RATE, "a");
        recorder.set_running(id, true);
        recorder.volume = 0.5;
        recorder.push_i16(&[16384, -16384]);
        assert_eq!(recorder.read(id, 1), vec![[0.25, -0.25]]);
        recorder.muted = true;
        recorder.push(&[[1.0; 2]]);
        assert_eq!(recorder.read(id, 1), vec![[0.0; 2]]);
    }

    #[test]
    fn without_a_card_the_clock_records_the_source() {
        let mut recorder = Recorder::new();
        let id = recorder.open(1, RATE, "a");
        recorder.set_running(id, true);
        let source = |out: &mut [[f32; 2]]| out.fill([0.5; 2]);
        recorder.catch_up(1_000_000, source);
        assert_eq!(recorder.available(id), 0, "the clock starts");
        recorder.catch_up(1_100_000, source);
        assert_eq!(recorder.available(id), 4800, "a tenth of a second");
        assert_eq!(recorder.read(id, 1), vec![[0.5; 2]]);
        // A card records from now on, not the clock.
        recorder.attach_hardware("HD Audio");
        recorder.catch_up(9_000_000, |_| panic!("the card records"));
        assert_eq!(recorder.available(id), 4799);
    }

    #[test]
    fn a_file_at_another_rate_is_made_the_cards() {
        let frames: Vec<[f32; 2]> = (0..4).map(|i| [i as f32; 2]).collect();
        let at_card = resample(&frames, RATE / 2);
        assert_eq!(at_card.iter().map(|f| f[0]).collect::<Vec<_>>(), vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.0]);
        assert_eq!(resample(&frames, RATE), frames);
    }

    #[test]
    fn the_programs_recording_are_named_once_each_and_the_level_is_set() {
        let mut recorder = Recorder::new();
        let a = recorder.open(7, RATE, "firefox.exe");
        let b = recorder.open(7, RATE, "firefox.exe");
        let c = recorder.open(9, RATE, "SNDREC32.EXE");
        assert!(recorder.recording().is_empty(), "open is not recording");
        recorder.set_running(c, true);
        recorder.set_running(b, true);
        recorder.set_running(a, true);
        assert_eq!(recorder.recording(), [(7, "firefox.exe".to_owned()), (9, "SNDREC32.EXE".to_owned())]);
        recorder.set_running(a, false);
        recorder.set_running(b, false);
        assert_eq!(recorder.recording(), [(9, "SNDREC32.EXE".to_owned())]);
        let generation = recorder.generation;
        recorder.set_level(1.5, true);
        assert_eq!((recorder.volume, recorder.muted), (1.0, true));
        assert_ne!(recorder.generation, generation);
        // Muted: the programs record silence, and go on recording.
        recorder.push(&[[0.5, 0.5]; 4]);
        assert_eq!(recorder.read(c, 4), [[0.0, 0.0]; 4]);
    }

}
