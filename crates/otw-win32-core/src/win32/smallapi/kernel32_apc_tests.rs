//! QueueUserAPC2 against what Windows printed for `kern2260 apc` (the
//! 64-bit and the 32-bit build, run 52394652215, #2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::apc::{APC_RETURN, WAIT_IO_COMPLETION};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync::Object;
use crate::win32::{ApiContext, ApiOutcome};

const RETURN: u32 = 0x7000_0430;
const CALLER: u64 = 0x0040_2000;
const SP: u32 = 0x6AD0_FF38;
const ROUTINE: u64 = 0x0040_1000;
const CURRENT_THREAD: u64 = 0xFFFF_FFFF_FFFF_FFFE;
const SPECIAL: u64 = 1;

fn process(wide: bool) -> (ApiContext, Noting) {
    let ctx = ApiContext { builtin: std::rc::Rc::new([(APC_RETURN.to_string(), RETURN)].into_iter().collect()), ..ApiContext::default() };
    ctx.shared.borrow_mut().x64 = wide;
    let mut memory = Noting::new(wide);
    memory.thread = ctx.new_thread_id(1);
    (ctx, memory)
}

/// The program calls `name(args)` from `CALLER`.
fn program(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u64]) -> ApiOutcome {
    memory.at_entry(SP, CALLER);
    entered(ctx, memory, name, args)
}

fn entered(ctx: &ApiContext, memory: &mut Noting, name: &str, args: &[u64]) -> ApiOutcome {
    let args = if memory.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    memory.resumed = None;
    memory.resumed_full = None;
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"))
}

/// The call's answer: "1 error 48879".
fn queued(ctx: &ApiContext, memory: &mut Noting, routine: u64, thread: u64, data: u64, flags: u64) -> String {
    let wide = memory.wide;
    ctx.set_thread_error(memory, wide, 0xBEEF);
    let value = program(ctx, memory, "QueueUserAPC2", &[routine, thread, data, flags]).value;
    format!("{value} error {}", ctx.shared.borrow().last_error)
}

#[test]
fn a_special_call_to_itself_is_made_on_the_way_out_before_the_ones_that_wait() {
    // "apc self 1: 1 error 48879 ran 1", "apc order 2 1 3": the first and
    // the third queued without the flag, the second with it.
    let (ctx, mut memory) = process(true);
    assert_eq!(queued(&ctx, &mut memory, ROUTINE, CURRENT_THREAD, 1, 0), "1 error 48879");
    assert!(memory.resumed_full.is_none(), "an ordinary one waits");
    assert_eq!(queued(&ctx, &mut memory, ROUTINE + 0x20, CURRENT_THREAD, 0x2_0000_0002, SPECIAL), "1 error 48879");
    assert!(memory.calls.is_empty(), "nothing called from inside the call");
    let went = memory.resumed_full.clone().expect("the thread goes on in it");
    assert_eq!((went.rip, went.gpr[1]), (ROUTINE + 0x20, 0x2_0000_0002));
    memory.returned(0);
    entered(&ctx, &mut memory, APC_RETURN, &[]);
    // Back at the caller with TRUE: the ordinary one is still waiting.
    let back = memory.resumed_full.clone().expect("the call returns");
    assert_eq!((back.rip, back.gpr[4], back.gpr[0]), (CALLER, u64::from(SP) + 8, 1));
    assert_eq!(queued(&ctx, &mut memory, ROUTINE, CURRENT_THREAD, 3, 0), "1 error 48879");
    assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 0]).value, 0);
    assert!(memory.resumed_full.is_none(), "no alertable wait");
    assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
    for data in [1, 3] {
        assert_eq!(memory.resumed_full.as_ref().map(|r| (r.rip, r.gpr[1])), Some((ROUTINE, data)));
        memory.returned(0);
        entered(&ctx, &mut memory, APC_RETURN, &[]);
    }
    assert_eq!(memory.resumed_full.as_ref().map(|r| r.gpr[0]), Some(u64::from(WAIT_IO_COMPLETION)));
}

#[test]
fn a_special_call_is_made_even_where_the_runner_cannot_say_where_the_thread_is() {
    let (ctx, mut memory) = process(true);
    memory.full = None;
    assert_eq!(entered(&ctx, &mut memory, "QueueUserAPC2", &[ROUTINE, CURRENT_THREAD, 5, SPECIAL]).value, 1);
    assert_eq!(memory.calls, [(ROUTINE as u32, vec![5])]);
}

#[test]
fn a_32_bit_process_has_no_special_calls() {
    let (ctx, mut memory) = process(false);
    // "apc self 1: 0 error 50", "apc ended thread special 0 error 50",
    // "apc badhandle 0 error 50".
    for thread in [CURRENT_THREAD, 0x1234, 0] {
        assert_eq!(queued(&ctx, &mut memory, ROUTINE, thread, 0, SPECIAL), "0 error 50", "{thread:#x}");
    }
    assert_eq!(queued(&ctx, &mut memory, ROUTINE, CURRENT_THREAD, 7, 0), "1 error 48879");
    assert_eq!(program(&ctx, &mut memory, "SleepEx", &[0, 1]).value, WAIT_IO_COMPLETION);
    assert_eq!(memory.resumed.map(|r| r.eip), Some(ROUTINE as u32));
}

#[test]
fn what_cannot_be_queued_is_refused() {
    for wide in [true, false] {
        let (ctx, mut memory) = process(wide);
        for flags in [2, 3, 0x2_0000, 0x8000_0000] {
            assert_eq!(queued(&ctx, &mut memory, ROUTINE, CURRENT_THREAD, 0, flags), "0 error 87", "{flags:#x}");
        }
        let (other, ended, event) = (0x5000_0008, 0x5000_000C, program(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).value);
        ctx.shared.borrow_mut().sync.objects.insert(other, Object::Thread { id: 9, exit: None });
        ctx.shared.borrow_mut().sync.objects.insert(ended, Object::Thread { id: 10, exit: Some(0) });
        assert_eq!(queued(&ctx, &mut memory, ROUTINE, u64::from(ended), 0, 0), "0 error 31");
        for handle in [u64::from(event), 0, 0x1234] {
            assert_eq!(queued(&ctx, &mut memory, ROUTINE, handle, 0, 0), "0 error 6", "{handle:#x}");
        }
        assert_eq!(queued(&ctx, &mut memory, ROUTINE, u64::from(other), 0, 0), "1 error 48879");
        assert!(ctx.shared.borrow().sync.apcs.pending(9, 0));
        // "apc noroutine 1 error 48879"
        assert_eq!(queued(&ctx, &mut memory, 0, u64::from(other), 0, 0), "1 error 48879");
        // Not done here: another thread stopped wherever it is, and the
        // registers for the routine.
        assert_eq!(queued(&ctx, &mut memory, ROUTINE, u64::from(other), 0, SPECIAL), "0 error 50");
        assert_eq!(queued(&ctx, &mut memory, ROUTINE, CURRENT_THREAD, 0, 0x1_0000), "0 error 50");
    }
}
