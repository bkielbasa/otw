//! A sound played to its end (`Beep`, `PlaySound` without SND_ASYNC)
//! answers what other processes ask of the program meanwhile (#1545).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{nt6::testing::Sparse, remote};

#[test]
fn a_sound_played_to_its_end_answers_other_processes() {
    let _mixer = TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ctx = ApiContext::default();
    let pid = remote::testing::a_process(&ctx);
    // A stream that does not run: its sound ends when it is closed, as the
    // asker has its answer, or has given up.
    let stream = crate::audio::mixer::with(|m| {
        let id = m.open(pid, crate::audio::mixer::RATE, "Program");
        m.write(id, &[[0.0; 2]; 64]);
        id
    });
    let asked = remote::testing::ask_from_another(pid);
    let closer = std::thread::spawn(move || {
        let answered = asked.wait();
        crate::audio::mixer::with(|m| m.close(stream));
        answered
    });
    wait_drained(&ctx, &mut Sparse::new(4), stream, 60_000);
    assert!(closer.join().unwrap());
    remote::close(pid);
}
