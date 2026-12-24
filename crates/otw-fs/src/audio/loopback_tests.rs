//! A tap as Windows' loopback capture behaves (loop1966.cpp, round loop).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Windows' mix period and its smallest loopback buffer at 48 kHz.
const PERIOD: usize = 480;
const BUFFER: usize = 1056;

fn running(rate: u32, capacity: usize) -> Tap {
    let mut tap = Tap::new(1, 7, rate, capacity);
    tap.set_running(true);
    tap
}

fn ramp(n: usize) -> Vec<[f32; 2]> {
    (0..n).map(|i| [i as f32, -(i as f32)]).collect()
}

#[test]
fn a_stopped_tap_takes_nothing() {
    let mut tap = Tap::new(1, 7, RATE, BUFFER);
    tap.take(&ramp(PERIOD));
    tap.take_silence(PERIOD as u64);
    assert_eq!((tap.queued(), tap.position()), (0, 0));
    assert_eq!(tap.next_packet(PERIOD), None);
}

#[test]
fn packets_are_a_period_the_first_after_start_a_discontinuity_at_0() {
    let mut tap = running(RATE, BUFFER);
    tap.take(&ramp(PERIOD - 1));
    assert_eq!(tap.next_packet(PERIOD), None, "not a whole period yet");
    tap.take(&ramp(2));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 0, frames: PERIOD, discontinuity: true }));
    assert_eq!(tap.peek(3), ramp(3));
    tap.release(PERIOD);
    assert_eq!(tap.queued(), 1);
    tap.take(&ramp(PERIOD));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: PERIOD as u64, frames: PERIOD, discontinuity: false }));
}

#[test]
fn silence_is_zeros_and_counts_the_device_position() {
    let mut tap = running(RATE, BUFFER);
    tap.take_silence(PERIOD as u64);
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 0, frames: PERIOD, discontinuity: true }));
    assert!(tap.peek(PERIOD).iter().all(|f| *f == [0.0; 2]));
    assert_eq!(tap.position(), PERIOD as u64);
}

#[test]
fn a_full_buffer_keeps_the_oldest_then_a_short_packet_and_a_gap() {
    // Half a second unread with a 1056-frame buffer: 480, 480, 96, then
    // a packet after the gap that says DATA_DISCONTINUITY, its position
    // past the frames dropped.
    let mut tap = running(RATE, BUFFER);
    tap.take(&ramp(PERIOD));
    tap.release(PERIOD);
    tap.take_silence(24_000);
    assert_eq!(tap.queued(), BUFFER);
    let mut sizes = Vec::new();
    for _ in 0..3 {
        let packet = tap.next_packet(PERIOD);
        sizes.push(packet.map(|p| p.frames));
        assert!(!packet.unwrap().discontinuity);
        tap.release(packet.unwrap().frames);
    }
    assert_eq!(sizes, vec![Some(480), Some(480), Some(96)]);
    let after = PERIOD as u64 + 24_000;
    tap.take(&ramp(PERIOD));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: after, frames: PERIOD, discontinuity: true }));
    assert_eq!(tap.position(), after + PERIOD as u64);
}

#[test]
fn the_held_run_before_a_gap_is_a_packet_of_its_own() {
    let mut tap = running(RATE, 600);
    tap.take(&ramp(700));
    // 600 held, 100 dropped: 480 then the 120 left, which the gap ends.
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 0, frames: PERIOD, discontinuity: true }));
    tap.release(480);
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 480, frames: 120, discontinuity: false }));
    tap.release(120);
    assert_eq!((tap.next_packet(PERIOD), tap.queued()), (None, 0));
    tap.take(&ramp(PERIOD));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 700, frames: PERIOD, discontinuity: true }));
}

#[test]
fn a_restart_goes_on_where_it_stopped_and_reset_keeps_the_position() {
    // Server 2025: started again, the first packet where it stopped, no
    // DATA_DISCONTINUITY; after Reset neither 0 nor a discontinuity.
    let mut tap = running(RATE, BUFFER);
    tap.take(&ramp(PERIOD));
    tap.release(PERIOD);
    tap.set_running(false);
    tap.take(&ramp(PERIOD));
    tap.take_silence(PERIOD as u64);
    assert_eq!(tap.position(), PERIOD as u64, "stopped, it takes nothing");
    tap.set_running(true);
    tap.take(&ramp(PERIOD));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: PERIOD as u64, frames: PERIOD, discontinuity: false }));
    tap.set_running(false);
    tap.reset();
    assert_eq!((tap.queued(), tap.position()), (0, 2 * PERIOD as u64));
    tap.set_running(true);
    tap.take(&ramp(PERIOD));
    assert_eq!(tap.next_packet(PERIOD), Some(Packet { position: 2 * PERIOD as u64, frames: PERIOD, discontinuity: false }));
}

#[test]
fn another_rate_is_resampled() {
    // 24 kHz from 48 kHz: one frame for two.
    let mut tap = running(24_000, 4800);
    tap.take(&ramp(960));
    assert_eq!(tap.queued(), 480);
    assert_eq!(tap.peek(3), vec![[0.0, 0.0], [1.0, -1.0], [3.0, -3.0]]);
    tap.take_silence(960);
    assert_eq!(tap.position(), 960);
}
