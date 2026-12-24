//! Loopback capture (#1966): what the mixer plays, kept for a program
//! that records it (a WASAPI client opened on a render endpoint with
//! `AUDCLNT_STREAMFLAGS_LOOPBACK`; OBS Studio's desktop audio).
//!
//! As Windows' audio engine does it (measured, `scripts/windows-oracle/
//! loop1966.cpp`, round loop, with VB-CABLE's endpoints):
//! - A tap takes the mix as it is played, by the device's clock (the card
//!   taking frames, or the mixer's clock without one), before the master
//!   volume and mute: a tone played at 0.5 loops back at 0.5 with the
//!   endpoint at 1.0, at 0.5, and muted.
//! - With nothing playing it takes silence: packets of zeros, without
//!   `AUDCLNT_BUFFERFLAGS_SILENT`.
//! - Its device position counts the frames from its first start; the
//!   first packet says `AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY`. Stopped,
//!   it takes nothing; started again, it goes on where it stopped, without
//!   a discontinuity (Server 2025; 2022 counted the time stopped and said
//!   DATA_DISCONTINUITY). Reset drops what it holds and keeps the
//!   position, again without a discontinuity.
//! - It holds at most its buffer: when the program reads too slowly, the
//!   frames that come while it is full are dropped (the oldest kept), the
//!   device position goes on counting them, and the packet after the gap
//!   says DATA_DISCONTINUITY (after half a second unread, a 1056-frame
//!   buffer gave packets of 480, 480 and 96 frames, then the gap).
//! - A packet is a device period of frames, or what is left before a
//!   gap.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::mixer::RATE;

/// Frames held one after another: the device position of the first, how
/// many, and whether they follow a gap (or the start).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Run {
    position: u64,
    len: usize,
    discontinuity: bool,
}

/// The next packet a tap gives: its first frame's device position, its
/// frames, and whether it follows a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub position: u64,
    pub frames: usize,
    pub discontinuity: bool,
}

#[derive(Clone, Debug)]
pub struct Tap {
    pub id: u32,
    /// The process that records it (its taps go when it ends).
    pub owner: u32,
    pub running: bool,
    /// The client's rate (frames a second) and buffer (frames).
    rate: u32,
    capacity: usize,
    frames: VecDeque<[f32; 2]>,
    runs: VecDeque<Run>,
    /// The device position of the next frame (at the client's rate,
    /// dropped frames counted).
    next: u64,
    /// The next frame follows a gap (or the start).
    gap: bool,
    /// Resampling to another rate: where between the last frame and the
    /// next one the next frame out is, and the last frame.
    phase: f64,
    last: [f32; 2],
}

impl Tap {
    /// A stopped tap for a client at `rate` holding `capacity` frames.
    pub fn new(id: u32, owner: u32, rate: u32, capacity: usize) -> Self {
        Self {
            id,
            owner,
            running: false,
            rate: rate.max(1),
            capacity: capacity.max(1),
            frames: VecDeque::new(),
            runs: VecDeque::new(),
            next: 0,
            gap: true,
            phase: 0.0,
            last: [0.0; 2],
        }
    }

    /// Start or stop it (what comes after the first start follows a gap;
    /// after a restart it goes on).
    pub fn set_running(&mut self, running: bool) {
        self.running = running;
    }

    /// One frame at the client's rate: held, or dropped while full.
    fn push(&mut self, frame: [f32; 2]) {
        if self.frames.len() >= self.capacity {
            self.gap = true;
        } else {
            match self.runs.back_mut() {
                Some(run) if !self.gap => run.len += 1,
                _ => self.runs.push_back(Run { position: self.next, len: 1, discontinuity: self.gap }),
            }
            self.gap = false;
            self.frames.push_back(frame);
        }
        self.next += 1;
    }

    /// The mixer played `played` (at [`RATE`]); a stopped tap takes none.
    pub fn take(&mut self, played: &[[f32; 2]]) {
        if !self.running {
            return;
        }
        if self.rate == RATE {
            for &frame in played {
                self.push(frame);
            }
            return;
        }
        // Linear interpolation, `step` of the mixer's frames a frame.
        let step = RATE as f64 / self.rate as f64;
        for &frame in played {
            while self.phase < 1.0 {
                let t = self.phase as f32;
                let out = [self.last[0] + (frame[0] - self.last[0]) * t, self.last[1] + (frame[1] - self.last[1]) * t];
                self.push(out);
                self.phase += step;
            }
            self.phase -= 1.0;
            self.last = frame;
        }
    }

    /// The mixer played `count` frames (at [`RATE`]) of silence: what fits
    /// is held as zeros, the rest is counted as dropped, without a frame
    /// each.
    pub fn take_silence(&mut self, count: u64) {
        if !self.running || count == 0 {
            return;
        }
        let at_rate = if self.rate == RATE {
            count
        } else {
            let exact = self.phase + count as f64 * self.rate as f64 / RATE as f64;
            self.last = [0.0; 2];
            self.phase = 0.0;
            exact as u64
        };
        let room = (self.capacity - self.frames.len().min(self.capacity)) as u64;
        for _ in 0..at_rate.min(room) {
            self.push([0.0; 2]);
        }
        let dropped = at_rate.saturating_sub(room);
        if dropped > 0 {
            self.gap = true;
            self.next += dropped;
        }
    }

    /// The next packet, a device period (`period` frames) at most: none
    /// until a whole period is held, unless a gap (frames dropped) ends it
    /// sooner.
    pub fn next_packet(&self, period: usize) -> Option<Packet> {
        let run = self.runs.front()?;
        let frames = if run.len >= period {
            period
        } else if self.runs.len() > 1 || self.gap {
            run.len
        } else {
            return None;
        };
        Some(Packet { position: run.position, frames, discontinuity: run.discontinuity })
    }

    /// The first `count` frames held.
    pub fn peek(&self, count: usize) -> Vec<[f32; 2]> {
        self.frames.iter().take(count).copied().collect()
    }

    /// The program read the first `count` frames.
    pub fn release(&mut self, count: usize) {
        let mut left = count.min(self.frames.len());
        self.frames.drain(..left);
        while left > 0 {
            let Some(run) = self.runs.front_mut() else { break };
            let n = left.min(run.len);
            run.len -= n;
            run.position += n as u64;
            run.discontinuity = false;
            left -= n;
            if run.len == 0 {
                self.runs.pop_front();
            }
        }
    }

    /// Frames held (GetCurrentPadding).
    pub fn queued(&self) -> usize {
        self.frames.len()
    }

    /// The device position: frames taken since its start, dropped ones
    /// too.
    pub fn position(&self) -> u64 {
        self.next
    }

    /// Drop what is held (IAudioClient::Reset); the position goes on.
    pub fn reset(&mut self) {
        self.frames.clear();
        self.runs.clear();
        self.phase = 0.0;
        self.last = [0.0; 2];
    }
}

#[cfg(test)]
#[path = "loopback_tests.rs"]
mod tests;
