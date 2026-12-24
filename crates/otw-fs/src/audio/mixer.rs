//! The mixer: every program's sound streams, added together into what the
//! sound card plays.
//!
//! A stream is a queue of frames at the stream's own rate (as the program
//! wrote them, made stereo floats). The card asks for frames at
//! [`RATE`]; each running stream gives its share, resampled (linear
//! interpolation; none when its rate is the card's), scaled by its volume,
//! and the sum is scaled by the master volume. A stream counts the frames
//! of its own it has played, which is what `waveOutGetPosition`,
//! `IAudioClock` and the completion of a program's buffers go by.
//!
//! There is one mixer for the whole system (`with`): the programs' streams
//! go in from their processes, and a sound card driver takes the sum out
//! (`render`). Without one (no card, or the Linux test runner), the
//! frames are taken by the clock instead (`catch_up`): streams play, in
//! silence, as fast as they would.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::loopback::Tap;
use super::outputs::{Output, Outputs};

/// The rate the mixer runs at: frames per second.
pub const RATE: u32 = 48_000;

/// Frames a stream plays from its loop when its queue runs dry: what
/// `PlaySound(SND_LOOP)` sets.
#[derive(Clone, Debug)]
struct Loop(Vec<[f32; 2]>);

#[derive(Clone, Debug)]
pub struct Stream {
    pub id: u32,
    /// The process that plays it (its streams go when it ends).
    pub owner: u32,
    /// What the volume control shows for it.
    pub name: String,
    rate: u32,
    queue: VecDeque<[f32; 2]>,
    /// Where between the first frame queued and the next the stream is
    /// (0..1), when resampling.
    phase: f64,
    /// Its frames played (at its own rate).
    played: u64,
    /// Frames the card took while it had nothing (it was starved).
    starved: u64,
    pub running: bool,
    /// Left and right gain, 0..1.
    pub volume: [f32; 2],
    pub muted: bool,
    looping: Option<Loop>,
}

/// What the volume control shows of a stream.
#[derive(Clone, Debug, PartialEq)]
pub struct StreamInfo {
    pub id: u32,
    pub owner: u32,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
    /// Whether it has frames to play now.
    pub playing: bool,
}

pub struct Mixer {
    streams: Vec<Stream>,
    next_id: u32,
    /// The master volume (0..1) and mute.
    pub volume: f32,
    pub muted: bool,
    /// A driver takes the frames: the clock does not.
    hardware: Option<String>,
    /// The clock that takes frames without a card: (microseconds when it
    /// started, frames taken since).
    clock: Option<(u64, u64)>,
    /// Frames rendered (by card or clock).
    pub rendered: u64,
    /// Changes of the master volume, so that controls can show them.
    pub generation: u32,
    /// Where the sound plays (#501): the master volume and mute are the
    /// current output's own.
    pub outputs: Outputs,
    /// Loopback captures of the mix (#1966), their ids from the streams'.
    taps: Vec<Tap>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub const fn new() -> Self {
        Self {
            streams: Vec::new(),
            next_id: 1,
            volume: 1.0,
            muted: false,
            hardware: None,
            clock: None,
            rendered: 0,
            generation: 0,
            outputs: Outputs::new(),
            taps: Vec::new(),
        }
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
            played: 0,
            starved: 0,
            running: false,
            volume: [1.0; 2],
            muted: false,
            looping: None,
        });
        id
    }

    /// A stream or a tap.
    pub fn close(&mut self, id: u32) {
        self.streams.retain(|s| s.id != id);
        self.taps.retain(|t| t.id != id);
    }

    /// Every stream and tap of a process that ended.
    pub fn close_owner(&mut self, owner: u32) {
        self.streams.retain(|s| s.owner != owner);
        self.taps.retain(|t| t.owner != owner);
    }

    /// A new loopback capture of `owner`'s (#1966), stopped: the mix as
    /// it plays, at `rate`, `capacity` frames held at most.
    pub fn open_tap(&mut self, owner: u32, rate: u32, capacity: usize) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.taps.push(Tap::new(id, owner, rate, capacity));
        id
    }

    pub fn tap(&self, id: u32) -> Option<&Tap> {
        self.taps.iter().find(|t| t.id == id)
    }

    pub fn tap_mut(&mut self, id: u32) -> Option<&mut Tap> {
        self.taps.iter_mut().find(|t| t.id == id)
    }

    pub fn stream(&self, id: u32) -> Option<&Stream> {
        self.streams.iter().find(|s| s.id == id)
    }

    pub fn stream_mut(&mut self, id: u32) -> Option<&mut Stream> {
        self.streams.iter_mut().find(|s| s.id == id)
    }

    /// Queue frames to play.
    pub fn write(&mut self, id: u32, frames: &[[f32; 2]]) {
        if let Some(stream) = self.stream_mut(id) {
            stream.queue.extend(frames.iter().copied());
        }
    }

    /// Play `frames` again and again (after what is queued) until stopped.
    pub fn set_loop(&mut self, id: u32, frames: Vec<[f32; 2]>) {
        if let Some(stream) = self.stream_mut(id) {
            stream.looping = (!frames.is_empty()).then_some(Loop(frames));
        }
    }

    /// Play the stream at another rate from now on (DirectSound's
    /// `SetFrequency`): what is queued plays faster or slower.
    pub fn set_rate(&mut self, id: u32, rate: u32) {
        if let Some(stream) = self.stream_mut(id) {
            stream.rate = rate.max(1);
        }
    }

    /// Start or stop a stream or a tap.
    pub fn set_running(&mut self, id: u32, running: bool) {
        if let Some(stream) = self.stream_mut(id) {
            stream.running = running;
        }
        if let Some(tap) = self.tap_mut(id) {
            tap.set_running(running);
        }
    }

    /// Frames queued and not yet played.
    pub fn queued(&self, id: u32) -> usize {
        self.stream(id).map_or(0, |s| s.queue.len())
    }

    /// Frames played since the stream opened (or was reset); a tap's
    /// device position.
    pub fn played(&self, id: u32) -> u64 {
        self.stream(id).map_or_else(|| self.tap(id).map_or(0, Tap::position), |s| s.played)
    }

    /// Whether the stream has nothing more to play.
    pub fn drained(&self, id: u32) -> bool {
        self.stream(id).is_none_or(|s| s.queue.is_empty() && s.looping.is_none())
    }

    /// Drop what is queued and count from 0 again (`waveOutReset`,
    /// `IAudioClient::Reset`).
    pub fn reset(&mut self, id: u32) {
        if let Some(stream) = self.stream_mut(id) {
            stream.queue.clear();
            stream.phase = 0.0;
            stream.played = 0;
            stream.starved = 0;
            stream.looping = None;
        }
        if let Some(tap) = self.tap_mut(id) {
            tap.reset();
        }
    }

    /// Drop what is queued, keeping the count.
    pub fn flush(&mut self, id: u32) {
        if let Some(stream) = self.stream_mut(id) {
            stream.queue.clear();
            stream.phase = 0.0;
            stream.looping = None;
        }
    }

    /// The master volume and mute: the current output's, which it keeps.
    pub fn set_master(&mut self, volume: f32, muted: bool) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = muted;
        self.generation = self.generation.wrapping_add(1);
        if let Some(id) = self.outputs.current_id().map(str::to_owned) {
            self.outputs.set_level(&id, self.volume, muted);
        }
    }

    // ── Where the sound plays (#501) ────────────────────────────────────

    /// After the outputs changed: if another one plays now, the master
    /// volume becomes its own. Every stream plays there from now on
    /// (there is one mix, and it goes to the current output), so none
    /// stops or is told to.
    fn follow_output(&mut self, changed: bool) -> bool {
        if changed {
            if let Some(id) = self.outputs.current_id().map(str::to_owned) {
                let (volume, muted) = self.outputs.level(&id);
                self.volume = volume;
                self.muted = muted;
            }
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    /// A driver offers an output (with its jack's state). Whether another
    /// output plays now.
    pub fn add_output(&mut self, output: Output) -> bool {
        let changed = self.outputs.add(output);
        self.follow_output(changed)
    }

    /// A jack sensed a plug going in or out. Whether another output plays
    /// now.
    pub fn plug(&mut self, id: &str, present: bool) -> bool {
        let changed = self.outputs.set_present(id, present);
        self.follow_output(changed)
    }

    /// The user chose where sound plays. Whether it could go there.
    pub fn choose_output(&mut self, id: &str) -> bool {
        let before = self.outputs.current_id().map(str::to_owned);
        if !self.outputs.choose(id) {
            return false;
        }
        let changed = self.outputs.current_id() != before.as_deref();
        self.follow_output(changed);
        true
    }

    /// The levels and choice kept from before a restart: each output's
    /// volume and mute, and the output the user chose.
    pub fn restore_outputs(&mut self, levels: &[(String, f32, bool)], preferred: Option<&str>) {
        for (id, volume, muted) in levels {
            self.outputs.set_level(id, *volume, *muted);
        }
        self.outputs.set_preferred(preferred);
        // The current output's level, whether or not it changed.
        self.follow_output(true);
    }

    /// The streams, for the volume control.
    pub fn streams(&self) -> Vec<StreamInfo> {
        self.streams
            .iter()
            .map(|s| StreamInfo {
                id: s.id,
                owner: s.owner,
                name: s.name.clone(),
                volume: s.volume[0].max(s.volume[1]),
                muted: s.muted,
                playing: s.running && (!s.queue.is_empty() || s.looping.is_some()),
            })
            .collect()
    }

    /// Whether any stream has frames to play.
    pub fn active(&self) -> bool {
        self.streams.iter().any(|s| s.running && (!s.queue.is_empty() || s.looping.is_some()))
    }

    /// Mix the next `out.len()` frames (at [`RATE`]) into `out`. The
    /// taps take the mix before the master volume and mute (as Windows'
    /// loopback capture, #1966).
    pub fn render(&mut self, out: &mut [[f32; 2]]) {
        out.fill([0.0; 2]);
        for stream in self.streams.iter_mut().filter(|s| s.running) {
            let gain = if stream.muted { [0.0; 2] } else { stream.volume };
            stream.mix_into(out, gain);
        }
        for tap in &mut self.taps {
            tap.take(out);
        }
        let master = if self.muted { 0.0 } else { self.volume };
        if master != 1.0 {
            for frame in out.iter_mut() {
                frame[0] *= master;
                frame[1] *= master;
            }
        }
        self.rendered += out.len() as u64;
    }

    /// Mix the next frames as interleaved 16-bit stereo samples (what a
    /// sound card takes).
    pub fn render_i16(&mut self, out: &mut [i16]) {
        let mut frames = vec![[0.0f32; 2]; out.len() / 2];
        self.render(&mut frames);
        for (pair, frame) in out.chunks_exact_mut(2).zip(&frames) {
            pair[0] = super::format::to_i16(frame[0]);
            pair[1] = super::format::to_i16(frame[1]);
        }
    }

    /// A sound card driver takes the frames from now on (named for the
    /// volume control).
    pub fn attach_hardware(&mut self, name: &str) {
        self.hardware = Some(name.to_owned());
        self.clock = None;
    }

    /// The output's name: the card's, or none.
    pub fn hardware(&self) -> Option<&str> {
        self.hardware.as_deref()
    }

    /// Without a card: take the frames the clock says have played by
    /// `now_us` (microseconds on any steady clock), mixed into `sink` when
    /// anything plays. At most a few seconds are taken at once.
    pub fn catch_up(&mut self, now_us: u64, mut sink: impl FnMut(&[[f32; 2]])) {
        if self.hardware.is_some() {
            return;
        }
        let (start, taken) = *self.clock.get_or_insert((now_us, 0));
        let due = now_us.saturating_sub(start) as u128 * RATE as u128 / 1_000_000;
        let mut missing = (due as u64).saturating_sub(taken);
        self.clock = Some((start, taken + missing));
        // Long silences cost nothing; more than five seconds behind is
        // caught up only so far.
        missing = missing.min(5 * RATE as u64);
        let mut chunk = vec![[0.0f32; 2]; 1024];
        while missing > 0 {
            if !self.active() {
                self.rendered += missing;
                for stream in self.streams.iter_mut().filter(|s| s.running) {
                    stream.starved += missing;
                }
                for tap in &mut self.taps {
                    tap.take_silence(missing);
                }
                break;
            }
            let n = missing.min(chunk.len() as u64) as usize;
            self.render(&mut chunk[..n]);
            sink(&chunk[..n]);
            missing -= n as u64;
        }
    }
}

impl Stream {
    /// Add this stream's next frames, scaled by `gain`, to `out`.
    fn mix_into(&mut self, out: &mut [[f32; 2]], gain: [f32; 2]) {
        let step = self.rate as f64 / RATE as f64;
        for slot in out.iter_mut() {
            if self.queue.is_empty() {
                match &self.looping {
                    Some(Loop(frames)) => self.queue.extend(frames.iter().copied()),
                    None => {
                        self.starved += 1;
                        continue;
                    }
                }
            }
            let frame = if self.rate == RATE {
                self.queue[0]
            } else {
                let next = self.queue.get(1).copied().unwrap_or(self.queue[0]);
                let t = self.phase as f32;
                let now = self.queue[0];
                [now[0] + (next[0] - now[0]) * t, now[1] + (next[1] - now[1]) * t]
            };
            slot[0] += frame[0] * gain[0];
            slot[1] += frame[1] * gain[1];
            self.phase += step;
            while self.phase >= 1.0 && !self.queue.is_empty() {
                self.phase -= 1.0;
                self.queue.pop_front();
                self.played += 1;
            }
            if self.queue.is_empty() && self.looping.is_none() {
                self.phase = 0.0;
            }
        }
    }
}

/// The system's mixer.
static MIXER: std::sync::Mutex<Mixer> = std::sync::Mutex::new(Mixer::new());

#[cfg(all(feature = "std", feature = "testing"))]
::std::thread_local! {
    /// A test's own mixer ([`own_for_test`]), for its thread alone.
    static OWN: ::std::cell::RefCell<Option<Mixer>> = const { ::std::cell::RefCell::new(None) };
}

/// A unit test gets a mixer of its own: from now on [`with`] on its
/// thread uses it, at full volume and unmuted, and no other test's
/// sound, volume or mute reaches it. The shell's tests take one: the
/// tray's speaker and the quick settings' slider are painted from the
/// master volume, and another test muting the system's mixer between
/// two paints changed the frame (#909, #1055). Until the guard goes.
#[cfg(all(feature = "std", feature = "testing"))]
#[must_use]
pub fn own_for_test() -> OwnMixer {
    OWN.with(|m| *m.borrow_mut() = Some(Mixer::new()));
    OwnMixer(())
}

/// A test's own mixer, while this is kept ([`own_for_test`]).
#[cfg(all(feature = "std", feature = "testing"))]
pub struct OwnMixer(());

#[cfg(all(feature = "std", feature = "testing"))]
impl Drop for OwnMixer {
    fn drop(&mut self) {
        OWN.with(|m| *m.borrow_mut() = None);
    }
}

/// Use the system's mixer (a unit test's own, if it took one).
pub fn with<R>(f: impl FnOnce(&mut Mixer) -> R) -> R {
    #[cfg(all(feature = "std", feature = "testing"))]
    if OWN.with(|m| m.borrow().is_some()) {
        return OWN.with(|m| f(m.borrow_mut().as_mut().expect("the test's own mixer")));
    }
    f(&mut MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

#[cfg(test)]
#[path = "mixer_loopback_tests.rs"]
mod loopback_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, value: f32) -> Vec<[f32; 2]> {
        vec![[value, -value]; n]
    }

    #[test]
    fn a_stream_at_the_cards_rate_plays_unchanged() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        let frames: Vec<[f32; 2]> = (0..10).map(|i| [i as f32 / 10.0, -(i as f32) / 10.0]).collect();
        mixer.write(id, &frames);
        mixer.set_running(id, true);
        let mut out = vec![[9.0f32; 2]; 12];
        mixer.render(&mut out);
        assert_eq!(&out[..10], &frames[..]);
        assert_eq!(&out[10..], &[[0.0; 2]; 2], "silence once it runs dry");
        assert_eq!(mixer.played(id), 10);
        assert!(mixer.drained(id));
    }

    #[test]
    fn a_stopped_stream_keeps_its_frames() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        mixer.write(id, &tone(4, 0.5));
        let mut out = vec![[0.0f32; 2]; 4];
        mixer.render(&mut out);
        assert_eq!(out, tone(4, 0.0));
        assert_eq!((mixer.queued(id), mixer.played(id)), (4, 0));
    }

    #[test]
    fn streams_add_up_with_their_volumes_and_the_masters() {
        let mut mixer = Mixer::new();
        let a = mixer.open(1, RATE, "a");
        let b = mixer.open(2, RATE, "b");
        mixer.write(a, &tone(4, 0.25));
        mixer.write(b, &tone(4, 0.5));
        mixer.set_running(a, true);
        mixer.set_running(b, true);
        mixer.stream_mut(b).unwrap().volume = [0.5, 1.0];
        mixer.set_master(0.5, false);
        let mut out = vec![[0.0f32; 2]; 2];
        mixer.render(&mut out);
        // Left: (0.25 + 0.5 * 0.5) * 0.5; right: (-0.25 - 0.5) * 0.5.
        assert_eq!(out[0], [0.25, -0.375]);
        mixer.stream_mut(a).unwrap().muted = true;
        mixer.render(&mut out);
        assert_eq!(out[0], [0.125, -0.25]);
        mixer.set_master(1.0, true);
        mixer.render(&mut out);
        assert_eq!(out, tone(2, 0.0), "muted: silence, and the frames still go");
        assert_eq!(mixer.played(b), 4);
    }

    #[test]
    fn a_slower_stream_is_resampled_and_counts_its_own_frames() {
        let mut mixer = Mixer::new();
        // 24 kHz: each frame lasts two of the card's.
        let id = mixer.open(1, RATE / 2, "a");
        mixer.write(id, &[[0.0, 0.0], [1.0, 1.0], [0.0, 0.0]]);
        mixer.set_running(id, true);
        let mut out = vec![[0.0f32; 2]; 4];
        mixer.render(&mut out);
        let left: Vec<f32> = out.iter().map(|f| f[0]).collect();
        assert_eq!(left, vec![0.0, 0.5, 1.0, 0.5], "interpolated between frames");
        assert_eq!(mixer.played(id), 2);
    }

    #[test]
    fn a_faster_stream_skips_frames() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE * 2, "a");
        let frames: Vec<[f32; 2]> = (0..8).map(|i| [i as f32; 2]).collect();
        mixer.write(id, &frames);
        mixer.set_running(id, true);
        let mut out = vec![[0.0f32; 2]; 4];
        mixer.render(&mut out);
        assert_eq!(out.iter().map(|f| f[0]).collect::<Vec<_>>(), vec![0.0, 2.0, 4.0, 6.0]);
        assert_eq!(mixer.played(id), 8);
    }

    #[test]
    fn a_44_1_khz_stream_plays_for_as_long_as_it_lasts() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, 44_100, "a");
        mixer.write(id, &tone(44_100, 0.1));
        mixer.set_running(id, true);
        let mut out = vec![[0.0f32; 2]; RATE as usize];
        mixer.render(&mut out[..RATE as usize - 2]);
        assert!(!mixer.drained(id));
        mixer.render(&mut out[..4]);
        assert!(mixer.drained(id), "{} left", mixer.queued(id));
        assert_eq!(mixer.played(id), 44_100);
    }

    #[test]
    fn a_loop_plays_until_stopped() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        mixer.set_loop(id, vec![[1.0; 2], [2.0; 2], [3.0; 2]]);
        mixer.set_running(id, true);
        let mut out = vec![[0.0f32; 2]; 7];
        mixer.render(&mut out);
        assert_eq!(out.iter().map(|f| f[0]).collect::<Vec<_>>(), vec![1.0, 2.0, 3.0, 1.0, 2.0, 3.0, 1.0]);
        assert!(!mixer.drained(id));
        mixer.flush(id);
        assert!(mixer.drained(id));
    }

    #[test]
    fn reset_counts_from_the_start_again() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        mixer.write(id, &tone(10, 0.1));
        mixer.set_running(id, true);
        mixer.render(&mut [[0.0; 2]; 4]);
        mixer.reset(id);
        assert_eq!((mixer.played(id), mixer.queued(id)), (0, 0));
    }

    #[test]
    fn a_process_that_ends_takes_its_streams() {
        let mut mixer = Mixer::new();
        let a = mixer.open(7, RATE, "a");
        let b = mixer.open(8, RATE, "b");
        mixer.close_owner(7);
        assert!(mixer.stream(a).is_none() && mixer.stream(b).is_some());
        mixer.close(b);
        assert!(mixer.streams().is_empty());
    }

    #[test]
    fn without_a_card_the_clock_takes_the_frames() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        mixer.write(id, &tone(RATE as usize, 0.5));
        mixer.set_running(id, true);
        let mut heard = 0;
        mixer.catch_up(1_000_000, |f| heard += f.len());
        assert_eq!(heard, 0, "the clock starts");
        mixer.catch_up(1_250_000, |f| heard += f.len());
        assert_eq!((heard, mixer.played(id)), (12_000, 12_000), "a quarter of a second");
        mixer.catch_up(3_000_000, |f| heard += f.len());
        // What there was to hear (to the end of the last chunk mixed).
        assert!((RATE as usize..RATE as usize + 1024).contains(&heard), "{heard}");
        assert!(mixer.drained(id));
        // With a card the clock leaves the frames to it.
        mixer.attach_hardware("HD Audio");
        mixer.write(id, &tone(10, 0.5));
        mixer.catch_up(9_000_000, |_| panic!("the card takes them"));
        assert_eq!(mixer.queued(id), 10);
    }

    #[test]
    fn the_card_gets_16_bit_samples() {
        let mut mixer = Mixer::new();
        let id = mixer.open(1, RATE, "a");
        mixer.write(id, &[[0.5, -1.0], [2.0, 0.0]]);
        mixer.set_running(id, true);
        let mut out = [0i16; 6];
        mixer.render_i16(&mut out);
        assert_eq!(out, [16384, -32767, 32767, 0, 0, 0]);
    }

    #[test]
    fn each_output_has_its_own_master_volume_and_streams_go_on_playing_when_it_changes() {
        use crate::audio::outputs::{Kind, Output};
        let mut mixer = Mixer::new();
        mixer.add_output(Output::new("spk", "Speakers", "HD Audio", Kind::Speakers, true));
        mixer.add_output(Output::new("hp", "Headphones", "HD Audio", Kind::Headphones, false));
        mixer.set_master(0.9, false);
        let id = mixer.open(1, RATE, "a");
        mixer.write(id, &tone(8, 0.5));
        mixer.set_running(id, true);
        mixer.render(&mut [[0.0; 2]; 2]);
        // Headphones in: they play, at their own (first) level, then
        // turned down; the stream plays on, from where it was.
        let generation = mixer.generation;
        assert!(mixer.plug("hp", true));
        assert_ne!(mixer.generation, generation, "the controls see it");
        assert_eq!((mixer.volume, mixer.muted), (1.0, false));
        mixer.set_master(0.25, false);
        let mut out = [[0.0f32; 2]; 2];
        mixer.render(&mut out);
        assert_eq!(out[0], [0.125, -0.125]);
        assert_eq!(mixer.played(id), 4);
        // Out again: the speakers, at theirs.
        assert!(mixer.plug("hp", false));
        assert_eq!(mixer.volume, 0.9);
        assert!(mixer.stream(id).unwrap().running, "nothing paused");
        // Chosen by the user: the same.
        mixer.plug("hp", true);
        assert_eq!(mixer.volume, 0.25);
        assert!(mixer.choose_output("spk"));
        assert_eq!(mixer.volume, 0.9);
        assert!(!mixer.choose_output("usb"));
        assert_eq!(mixer.outputs.level("hp"), (0.25, false));
    }

    #[test]
    fn levels_and_the_choice_kept_from_before_a_restart_come_back() {
        use crate::audio::outputs::{Kind, Output};
        let mut mixer = Mixer::new();
        mixer.add_output(Output::new("spk", "Speakers", "HD Audio", Kind::Speakers, true));
        mixer.add_output(Output::new("out", "Line out", "HD Audio", Kind::LineOut, true));
        mixer.restore_outputs(&[("spk".into(), 0.3, true), ("out".into(), 0.6, false), ("gone".into(), 0.1, false)], Some("out"));
        assert_eq!(mixer.outputs.current_id(), Some("out"));
        assert_eq!((mixer.volume, mixer.muted), (0.6, false));
        mixer.choose_output("spk");
        assert_eq!((mixer.volume, mixer.muted), (0.3, true));
        assert_eq!(mixer.outputs.level("gone"), (0.1, false), "kept for when it comes");
    }

    #[test]
    fn the_volume_control_sees_each_stream() {
        let mut mixer = Mixer::new();
        let id = mixer.open(3, RATE, "Firefox");
        mixer.stream_mut(id).unwrap().volume = [0.2, 0.4];
        let info = &mixer.streams()[0];
        assert_eq!((info.owner, info.name.as_str(), info.volume, info.playing), (3, "Firefox", 0.4, false));
        mixer.write(id, &tone(1, 0.0));
        mixer.set_running(id, true);
        assert!(mixer.streams()[0].playing && mixer.active());
    }
}
