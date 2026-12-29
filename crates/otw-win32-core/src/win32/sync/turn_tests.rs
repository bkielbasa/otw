//! Who has a lock made of an event next (#2762). The rules on numbers;
//! then two threads that run at once, one asleep in its wait: what is
//! checked is who has gone on when SetEvent returns, not how long it took
//! (`LETS_GO_FIRST_MS` is a minute here).

use super::*;
use crate::kernel::lock::{BigLock, Hold};

const OWNER: u32 = 4;
const WAITER: u32 = 8;
const EVENT: u32 = 0x40;

/// `WAITER`'s wait for `EVENT` ended at 1000 microseconds.
fn released() -> Turns {
    let mut turns = Turns::default();
    turns.begins(WAITER, Some(EVENT), 0);
    turns.ends(WAITER, Some(EVENT), 1000);
    turns
}

fn lets_go_first(turns: &mut Turns) -> bool {
    turns.sets(OWNER, EVENT, Some(WAITER)).is_some()
}

#[test]
fn a_thread_back_for_the_event_that_released_it_found_the_lock_taken() {
    let mut turns = released();
    assert!(!lets_go_first(&mut turns), "released once, it may have the lock");
    turns.begins(WAITER, Some(EVENT), 1000 + BEATEN_US);
    assert!(lets_go_first(&mut turns), "back at once: beaten");
    assert!(turns.sets(OWNER, EVENT, None).is_none(), "nobody was released");
    assert!(turns.sets(WAITER, EVENT, Some(WAITER)).is_none(), "not itself");
    assert!(turns.sets(OWNER, EVENT + 4, Some(WAITER)).is_none(), "another event");
}

#[test]
fn a_thread_that_did_something_since_its_release_was_not_beaten() {
    type Since = fn(&mut Turns);
    let since: [(&str, Since); 5] = [
        ("worked a while", |t| t.begins(WAITER, Some(EVENT), 1001 + BEATEN_US)),
        ("waited for something else", |t| {
            t.begins(WAITER, None, 1001);
            t.ends(WAITER, None, 1002);
            t.begins(WAITER, Some(EVENT), 1003);
        }),
        ("waited for another event", |t| t.begins(WAITER, Some(EVENT + 4), 1001)),
        ("had the lock and gave it back", |t| {
            t.sets(WAITER, EVENT, None);
            t.begins(WAITER, Some(EVENT), 1002);
        }),
        ("ended, and its id is another's", |t| {
            t.ended(WAITER);
            t.begins(WAITER, Some(EVENT), 1002);
        }),
    ];
    for (what, act) in since {
        let mut turns = released();
        act(&mut turns);
        assert!(!lets_go_first(&mut turns), "{what}");
    }
}

#[test]
fn a_closed_events_value_is_no_lock_any_more() {
    let mut turns = released();
    turns.begins(WAITER, Some(EVENT), 1001);
    turns.closed(EVENT);
    assert!(!lets_go_first(&mut turns));
}

#[test]
fn who_lets_a_thread_go_first_goes_on_with_its_wait_or_its_end() {
    let ends: [fn(&mut Turns); 2] = [|t| t.ends(WAITER, Some(EVENT), 2000), |t| t.ended(WAITER)];
    for end in ends {
        let mut turns = released();
        turns.begins(WAITER, Some(EVENT), 1001);
        let gone = turns.sets(OWNER, EVENT, Some(WAITER)).expect("a lock");
        assert!(!*gone.went.lock().unwrap());
        end(&mut turns);
        assert!(*gone.went.lock().unwrap());
        assert!(turns.expected.is_empty());
    }
}

#[test]
fn only_a_wait_for_one_auto_reset_event_alone_is_for_a_lock() {
    let ctx = ApiContext::default();
    let auto = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let manual = create(&ctx, None, Object::Event { manual: true, signaled: false });
    let semaphore = create(&ctx, None, Object::Semaphore { count: 0, max: 1 });
    let on = |handles: &[u32]| Wait { handles: handles.to_vec(), ..Wait::default() };
    let shared = ctx.shared.borrow();
    assert_eq!(lone_event(&shared.sync, &on(&[auto])), Some(auto));
    for (what, wait) in [
        ("a manual-reset event", on(&[manual])),
        ("a semaphore", on(&[semaphore])),
        ("two events", on(&[auto, auto])),
        ("nothing", on(&[])),
        ("a closed or unknown handle", on(&[0x7770])),
        ("messages too", Wait { messages: true, ..on(&[auto]) }),
        ("completion routines too", Wait { alertable: true, ..on(&[auto]) }),
    ] {
        assert_eq!(lone_event(&shared.sync, &wait), None, "{what}");
    }
}

/// A process whose state goes to host threads of its threads' own, and is
/// touched, counted and dropped only with the process's lock held.
struct Program(ApiContext, Arc<BigLock>);
// SAFETY: see above.
unsafe impl Send for Program {}

impl Program {
    fn another(&self) -> Program {
        let _hold = Hold::new(&self.1);
        Program(self.0.clone(), self.1.clone())
    }

    fn call(&self, thread: OnItsCpu, name: &str, args: &[u32]) -> u32 {
        let mut thread = thread;
        dispatch(&self.0, &mut thread, name, args).expect("a call").value
    }

    /// Come back when `WAITER` is in a wait nothing ended yet, asleep or on
    /// its way to it (it gave the lock up).
    fn once_it_waits(&self) {
        loop {
            {
                let _hold = Hold::new(&self.1);
                if self.in_a_wait(false) {
                    return;
                }
            }
            ::std::thread::yield_now();
        }
    }

    /// Whether `WAITER` is in a wait that is `over`, or not. (With the
    /// lock.)
    fn in_a_wait(&self, over: bool) -> bool {
        self.0.shared.borrow().sync.active.iter().any(|(thread, active)| thread == WAITER && active.over() == over)
    }

    fn ends(self) {
        let Program(ctx, lock) = self;
        let _hold = Hold::new(&lock);
        drop(ctx);
    }
}

/// A thread; `true`: others run at the same time.
struct OnItsCpu(u32, bool);

impl GuestMemory for OnItsCpu {
    fn read_bytes(&mut self, _: u32, _: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _: u32, _: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _: u32, _: u32) -> Option<()> {
        None
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.0
    }
    fn is_worker(&self) -> bool {
        self.1
    }
    fn others_running(&self) -> bool {
        self.1
    }
}

/// The owner sets the event `sets` times, each time with the waiter asleep
/// for it; whether the waiter had gone on when each SetEvent returned.
/// `at_once`: the owner says that its process's threads run at once.
fn turns_had(sets: usize, at_once: bool) -> Vec<bool> {
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let program = Program(ctx, BigLock::new());
    let waiters = program.another();
    let waiter = ::std::thread::spawn(move || {
        // (Its clock stands: however late it is run, it is back at once.)
        crate::win32::clock::hold_uptime();
        for _ in 0..sets {
            let _hold = Hold::new(&waiters.1);
            assert_eq!(waiters.call(OnItsCpu(WAITER, true), "WaitForSingleObject", &[event, INFINITE]), 0);
        }
        waiters.ends();
    });
    let mut went = Vec::new();
    for _ in 0..sets {
        program.once_it_waits();
        let _hold = Hold::new(&program.1);
        assert_eq!(program.call(OnItsCpu(OWNER, at_once), "SetEvent", &[event]), 1);
        // (Its next wait may have begun already: nothing ended that one.)
        went.push(!program.in_a_wait(true));
    }
    waiter.join().unwrap();
    program.ends();
    went
}

#[test]
fn a_thread_beaten_to_a_lock_has_gone_on_when_the_next_set_event_returns() {
    assert_eq!(turns_had(4, true), [false, true, true, true], "the first time nothing says that it is a lock");
}

#[test]
fn a_thread_whose_process_takes_turns_waits_for_no_one() {
    assert_eq!(turns_had(3, false), [false, false, false]);
}
