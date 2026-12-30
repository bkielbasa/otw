//! The headless runner's script types Alt+N (`kd 18; k 78; ku 18`) and
//! the program ends on N's press: the keys it never took are let go on
//! the keyboard, so the program started next has none held (#3007).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::parent;
use super::*;
use crate::win32::keystate::held;
use crate::win32::RawInput;

/// Forgets the test's keyboard when it ends, however it ends.
struct Keyboard;

impl Drop for Keyboard {
    fn drop(&mut self) {
        held::forget();
    }
}

/// A program with the script's Alt+N, `fed` steps of it fed; it took
/// Alt's and N's presses and ended. The keys down on the keyboard then.
fn alt_n_ends_the_program(fed: usize) -> Vec<usize> {
    held::forget();
    let _keyboard = Keyboard;
    let (ctx, _) = parent(|_, _| 0);
    ctx.shared.borrow_mut().gui.script = Some(["kd 18", "k 78", "ku 18"].map(String::from).into());
    held::fed_by_script();
    let mut taken = Vec::new();
    for step in 0..fed {
        assert!(crate::win32::user::feed_script(&ctx));
        // (It takes each press as it comes, and no release.)
        if step < 2 {
            taken.push(crate::win32::user::take_input(&ctx));
        }
    }
    let key = |vk, down| Some(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    assert_eq!(taken, [key(18, true), key(78, true)]);
    let down = || {
        let keys = held::now().unwrap().keys;
        (0..256).filter(|&vk| keys[vk] & 0x80 != 0).collect::<Vec<usize>>()
    };
    assert_eq!(down(), [0x12, 0x4E, 0xA4], "Alt and N are down as the program ends");
    ended(&ctx.shared, 0);
    down()
}

#[test]
fn a_program_ended_by_a_scripts_key_leaves_no_key_it_never_took_held() {
    // `ku 18` was fed already: N's and Alt's releases waited in its input.
    assert_eq!(alt_n_ends_the_program(3), [] as [usize; 0]);
    // Not fed yet: N is let go; Alt is still held, until the step is fed
    // to whoever has the script next.
    assert_eq!(alt_n_ends_the_program(2), [0x12, 0xA4]);
}
