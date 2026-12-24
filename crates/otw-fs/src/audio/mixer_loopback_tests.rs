//! The mixer's loopback taps (#1966), as Windows' loopback capture
//! behaves (loop1966.cpp, round loop).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn a_tap_takes_the_mix_before_the_master_volume_and_mute() {
    // A tone at 0.5 looped back at 0.5 with the endpoint at 1.0, at 0.5
    // and muted.
    for (volume, muted) in [(1.0, false), (0.5, false), (1.0, true)] {
        let mut mixer = Mixer::new();
        mixer.set_master(volume, muted);
        let stream = mixer.open(1, RATE, "tone");
        mixer.write(stream, &[[0.5, -0.5]; 480]);
        mixer.set_running(stream, true);
        let tap = mixer.open_tap(2, RATE, 1056);
        mixer.set_running(tap, true);
        let mut out = vec![[0.0f32; 2]; 480];
        mixer.render(&mut out);
        assert_eq!(mixer.tap(tap).unwrap().peek(480), vec![[0.5, -0.5]; 480], "{volume} {muted}");
        let heard = if muted { 0.0 } else { 0.5 * volume };
        assert_eq!(out[0], [heard, -heard], "what plays is scaled");
    }
}

#[test]
fn a_streams_own_volume_and_mute_reach_the_tap() {
    let mut mixer = Mixer::new();
    let a = mixer.open(1, RATE, "a");
    let b = mixer.open(1, RATE, "b");
    mixer.write(a, &[[0.5, 0.5]; 4]);
    mixer.write(b, &[[0.25, 0.25]; 4]);
    mixer.stream_mut(a).unwrap().volume = [0.5, 0.5];
    mixer.stream_mut(b).unwrap().muted = true;
    mixer.set_running(a, true);
    mixer.set_running(b, true);
    let tap = mixer.open_tap(2, RATE, 100);
    mixer.set_running(tap, true);
    mixer.render(&mut [[0.0; 2]; 4]);
    assert_eq!(mixer.tap(tap).unwrap().peek(4), vec![[0.25, 0.25]; 4]);
}

#[test]
fn with_nothing_playing_the_clock_gives_taps_silence() {
    let mut mixer = Mixer::new();
    let tap = mixer.open_tap(2, RATE, 1056);
    mixer.set_running(tap, true);
    mixer.catch_up(1_000_000, |_| panic!("nothing plays"));
    mixer.catch_up(1_010_000, |_| panic!("nothing plays"));
    let tap = mixer.tap(tap).unwrap();
    assert_eq!(tap.position(), 480, "10 ms at 48 kHz");
    assert_eq!(tap.next_packet(480).map(|p| (p.position, p.frames, p.discontinuity)), Some((0, 480, true)));
    assert!(tap.peek(480).iter().all(|f| *f == [0.0; 2]));
}

#[test]
fn with_a_card_the_clock_gives_nothing() {
    let mut mixer = Mixer::new();
    mixer.attach_hardware("card");
    let tap = mixer.open_tap(2, RATE, 1056);
    mixer.set_running(tap, true);
    mixer.catch_up(1_000_000, |_| {});
    mixer.catch_up(2_000_000, |_| {});
    assert_eq!(mixer.tap(tap).unwrap().position(), 0, "the card's renders feed it");
    mixer.render(&mut [[0.0; 2]; 96]);
    assert_eq!(mixer.tap(tap).unwrap().position(), 96);
}

#[test]
fn taps_share_the_streams_ids_and_close_with_them() {
    let mut mixer = Mixer::new();
    let stream = mixer.open(1, RATE, "a");
    let tap = mixer.open_tap(1, RATE, 100);
    let other = mixer.open_tap(3, RATE, 100);
    assert!(stream != tap && tap != other);
    assert!(mixer.stream(tap).is_none() && mixer.tap(stream).is_none());
    mixer.set_running(tap, true);
    mixer.render(&mut [[0.0; 2]; 10]);
    assert_eq!(mixer.played(tap), 10, "a tap's position");
    mixer.reset(tap);
    assert_eq!((mixer.played(tap), mixer.tap(tap).unwrap().queued()), (10, 0), "what it held goes, the position stays");
    mixer.close_owner(1);
    assert!(mixer.tap(tap).is_none() && mixer.stream(stream).is_none());
    mixer.close(other);
    assert!(mixer.tap(other).is_none());
}
