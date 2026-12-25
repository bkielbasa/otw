//! Scripted input given back to the headless runner's first program,
//! whose id is no longer 1 (#1931) and which no process table has
//! (#2034).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::spawn::Script;

fn script(command: &str) -> Script {
    Script { commands: [command.to_string()].into(), wait: 0, until: None }
}

/// #2034: LibreOffice's msiexec lent its input to a process it started;
/// as that one ended, the rest of the input went nowhere (the kernel
/// looked for "process 1"), and msiexec's "was installed." message box
/// never got its Enter. It goes to the first program, whatever its id.
#[test]
fn a_child_gives_its_input_back_to_the_first_program() {
    let first = crate::win32::tid::first_program();
    assert!(first != 1 && first > 0x1000 && first % 4 == 0, "the first program's id is one of the counter's: {first:#x}");
    let mut k = Kernel::default();
    let child = k.new_pid(first, false);
    k.give_back_script(child, script("k 13"));
    let given = k.scripts.get(&first).expect("the first program has it back");
    assert_eq!(given.commands, VecDeque::from(["k 13".to_string()]));
    assert!(k.take_woken().contains(&(first, KEY_MESSAGES)), "its waits for messages are woken");
    assert!(!k.scripts.contains_key(&1), "process 1 is no process");
}

/// A grandchild whose parent has ended gives it to the first program too.
#[test]
fn an_orphans_input_goes_on_to_the_first_program() {
    let first = crate::win32::tid::first_program();
    let mut k = Kernel::default();
    let child = k.new_pid(first, false);
    let grandchild = k.new_pid(child, false);
    k.end(child, 0);
    k.give_back_script(grandchild, script("x"));
    assert_eq!(k.scripts.get(&first).map(|s| s.commands.clone()), Some(VecDeque::from(["x".to_string()])));
    assert!(!k.scripts.contains_key(&child));
}

/// #87 with #1786: the first program lent its input to a program it
/// started (and that one to its own), then ended, and is among the
/// processes as one that ended (`spawn::top_program_ended`). They still
/// hold the input, so the headless runner waits for them; once they have
/// ended, nobody does. (The walk up to the first program went past its
/// entry to its parent, 0: nobody held the input and the run ended with
/// the script unplayed.)
#[test]
fn the_first_program_ended_and_the_one_it_lent_the_input_still_holds_it() {
    let first = crate::win32::tid::first_program();
    let mut k = Kernel::default();
    let child = k.new_pid(first, false);
    let grandchild = k.new_pid(child, false);
    k.script_holders.insert(child);
    assert!(k.script_held(), "held while the first program runs (no entry of its own)");
    // The first program ended: what `top_program_ended` leaves of it.
    // (Not `end`: that lets go of what other tests' process 1 has.)
    let entry = k.processes.entry(first).or_default();
    entry.exit = Some(0);
    entry.released = true;
    assert!(!k.running(first));
    assert!(k.script_held(), "the child still holds it");
    // Handed on to the grandchild, whose parent then ends.
    k.script_holders.remove(&child);
    k.script_holders.insert(grandchild);
    k.end(child, 0);
    assert!(k.script_held(), "the grandchild holds it");
    k.end(grandchild, 0);
    assert!(!k.script_held(), "nobody is left to play it");
    // The first program is no holder of what it lent, nor is a program
    // nobody of its family started.
    k.script_holders.insert(first);
    let stranger = k.new_pid(0, false);
    k.script_holders.insert(stranger);
    assert!(!k.script_held());
}

/// A process whose parent no table has and which is not the first
/// program (process 1 among them, or the first program's id with its low
/// bits set) drops it.
#[test]
fn input_given_to_no_process_is_dropped() {
    let first = crate::win32::tid::first_program();
    for parent in [1, first | 1, first + 4 * 0x10_0000] {
        let mut k = Kernel::default();
        let child = k.new_pid(parent, false);
        k.give_back_script(child, script("x"));
        assert!(k.scripts.is_empty(), "parent {parent:#x}: {:?}", k.scripts.keys().collect::<Vec<_>>());
    }
}
