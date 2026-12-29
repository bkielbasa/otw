//! Telling programs when the network changes (#577): IP Helper's
//! `NotifyAddrChange` (an event, set once at the next change of address),
//! `NotifyIpInterfaceChange` and its kin (a callback at each change of
//! address) and `NotifyNetworkConnectivityHintChange` (a callback with
//! the new hint), and the Network List Manager's event sinks
//! (`INetworkListManagerEvents::ConnectivityChanged`,
//! `INetworkCostManagerEvents::CostChanged`, ...).
//!
//! Each is a [`Listener`] of one [`Topic`]: what it last saw of it is
//! kept, and when the network ([`status::now`], the cards' addresses)
//! says otherwise it is told. One thread of the process
//! (`OTW_NetWatch`, started with the first listener, ending with the
//! last) looks about once a second and tells them: it goes on in each
//! callback as its own code (`own_code`), which returns into it, so a
//! callback that waits for a lock another thread holds comes off the CPU
//! like any thread's code.
//!
//! What is due is pure ([`due`]), and tested alone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::status::{self, Status};
use crate::kernel::pe::ImportName;
use crate::win32::{own_code, ApiContext, GuestMemory, GuestMemoryAt};

/// The thread's entry.
pub const THREAD: &str = "OTW_NetWatch";
/// How long the thread waits between looks.
pub const POLL_MS: u32 = 1000;

/// What a listener waits for a change of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    /// The cards' addresses (`NotifyAddrChange`).
    Addresses,
    /// `NLM_CONNECTIVITY`.
    Connectivity,
    /// `NLM_CONNECTION_COST`.
    Cost,
    /// `NL_NETWORK_CONNECTIVITY_HINT`.
    Hint,
}

/// How a listener is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// An event is set, and an `OVERLAPPED` (if any) completed, once: the
    /// listener is then gone. (The `OVERLAPPED` whole: a 64-bit program's
    /// may be above 4 GiB, #2024.)
    Event { event: u32, overlapped: u64 },
    /// `callback(context, NL_NETWORK_CONNECTIVITY_HINT)`, the structure by
    /// value: in three stack words for a 32-bit program, as a pointer to
    /// a copy (at `copy`) for a 64-bit one.
    Hint { callback: u64, context: u64, copy: u32 },
    /// `function(args)`, the same each time (IP Helper's
    /// `NotifyIpInterfaceChange` callbacks: context, a row, the kind).
    Call { function: u64, args: Vec<u64> },
    /// A COM sink's method `index` (`this` first): `(guid,)? value,
    /// (NULL)?`, the topic's value; a network's GUID by value (four stack
    /// words for a 32-bit program, a pointer to a copy at `copy` for a
    /// 64-bit one), and a trailing NULL (the destination address of
    /// `CostChanged`).
    Sink { sink: u64, index: u32, guid: Option<([u8; 16], u32)>, null: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub topic: Topic,
    pub target: Target,
    /// The topic's value it was last told (or found at the start).
    pub seen: String,
    /// Who registered it (a COM connection point's cookie, an
    /// `OVERLAPPED`'s address, a handle), to find it again.
    pub owner: u64,
}

/// The process's listeners.
#[derive(Debug, Default)]
pub struct Watch {
    pub listeners: BTreeMap<u32, Listener>,
    next: u32,
    /// The thread runs.
    pub thread: bool,
}

/// A topic's value, as kept.
pub fn value(topic: Topic, status: &Status, addresses: &str) -> String {
    match topic {
        Topic::Addresses => addresses.to_owned(),
        Topic::Connectivity => format!("{:#x}", status.nlm_connectivity()),
        Topic::Cost => format!("{:#x}", status.nlm_cost()),
        Topic::Hint => format!("{:?}", status.hint()),
    }
}

/// What to do for one listener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    Set { event: u32, overlapped: u64 },
    /// `copy`: bytes to write first (a structure a 64-bit callee gets a
    /// pointer to).
    Call { function: Callee, args: Vec<u64>, copy: Option<(u32, Vec<u8>)> },
}

/// Who is called: a function, or a sink's method (read from its vtable
/// at the call).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Function(u64),
    Method { sink: u64, index: u32 },
}

/// The arguments for `target` told `topic`'s new value; `wide`: a 64-bit
/// program. (Copies to write before the call are the caller's.)
pub fn arguments(target: &Target, topic: Topic, status: &Status, wide: bool) -> Vec<u64> {
    let value = match topic {
        Topic::Connectivity => status.nlm_connectivity(),
        Topic::Cost => status.nlm_cost(),
        _ => 0,
    };
    match target {
        Target::Event { .. } => Vec::new(),
        Target::Call { args, .. } => args.clone(),
        Target::Hint { context, copy, .. } => {
            if wide {
                vec![*context, u64::from(*copy)]
            } else {
                let mut args = vec![*context];
                args.extend(status.hint().words().map(u64::from));
                args
            }
        }
        Target::Sink { sink, guid, null, .. } => {
            let mut args = vec![*sink];
            if let Some((guid, copy)) = guid {
                if wide {
                    args.push(u64::from(*copy));
                } else {
                    args.extend(guid.chunks_exact(4).map(|w| u64::from(u32::from_le_bytes([w[0], w[1], w[2], w[3]]))));
                }
            }
            args.push(u64::from(value));
            if *null {
                args.push(0);
            }
            args
        }
    }
}

/// The next listener to tell, if one's topic changed: its value is noted
/// as seen, and a one-time listener (an event) is gone.
pub fn due(watch: &mut Watch, status: &Status, addresses: &str, wide: bool) -> Option<Delivery> {
    let (&id, listener) = watch.listeners.iter_mut().find(|(_, l)| value(l.topic, status, addresses) != l.seen)?;
    listener.seen = value(listener.topic, status, addresses);
    let args = arguments(&listener.target, listener.topic, status, wide);
    let delivery = match listener.target.clone() {
        Target::Event { event, overlapped } => {
            watch.listeners.remove(&id);
            Delivery::Set { event, overlapped }
        }
        Target::Call { function, .. } => Delivery::Call { function: Callee::Function(function), args, copy: None },
        Target::Hint { callback, copy, .. } => {
            Delivery::Call { function: Callee::Function(callback), args, copy: wide.then(|| (copy, status.hint().bytes().to_vec())) }
        }
        Target::Sink { sink, index, guid, .. } => {
            let copy = guid.filter(|_| wide).map(|(guid, copy)| (copy, guid.to_vec()));
            Delivery::Call { function: Callee::Method { sink, index }, args, copy }
        }
    };
    Some(delivery)
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
}

/// What the network is now: its status and its addresses.
fn look() -> (Status, String) {
    let cards = super::cards();
    (status::now(), status::addresses(&cards))
}

/// Start listening: told of the first change after now, or (`initial`)
/// at once of how it is. Returns its id (to [`remove`] it by).
pub fn add(ctx: &ApiContext, memory: &mut dyn GuestMemory, topic: Topic, target: Target, owner: u64, initial: bool) -> u32 {
    let (status, addresses) = look();
    let seen = if initial { String::from("(initial)") } else { value(topic, &status, &addresses) };
    // An event to set: its value stays out of use until it is set or the
    // listener goes, even if the program closes it meanwhile (#1480).
    if let Target::Event { event, .. } = target {
        crate::win32::handle_values::pin(ctx, event);
    }
    let (id, start) = {
        let mut shared = ctx.shared.borrow_mut();
        let watch = shared.ext.get_mut::<Watch>();
        watch.next += 1;
        let id = watch.next;
        watch.listeners.insert(id, Listener { topic, target, seen, owner });
        let start = !watch.thread;
        watch.thread = true;
        (id, start)
    };
    if start {
        let entry = ctx.builtin_proc(THREAD);
        if entry == 0 || crate::win32::callback_stacks::thread(ctx, memory, entry, 0).is_none() {
            ctx.shared.borrow_mut().ext.get_mut::<Watch>().thread = false;
        }
    }
    id
}

/// Stop the listeners `owner` registered (of `topic`, if given); whether
/// there were any.
pub fn remove(ctx: &ApiContext, owner: u64, topic: Option<Topic>) -> Vec<Listener> {
    let removed: Vec<Listener> = {
        let mut shared = ctx.shared.borrow_mut();
        let watch = shared.ext.get_mut::<Watch>();
        let ids: Vec<u32> = watch.listeners.iter().filter(|(_, l)| l.owner == owner && topic.is_none_or(|t| l.topic == t)).map(|(&id, _)| id).collect();
        ids.iter().filter_map(|id| watch.listeners.remove(id)).collect()
    };
    // (Their events' values, pinned by `add`, #1480.)
    for listener in &removed {
        if let Target::Event { event, .. } = listener.target {
            crate::win32::handle_values::unpin(ctx, event);
        }
    }
    removed
}

/// Whether `owner` has a listener.
pub fn listens(ctx: &ApiContext, owner: u64) -> bool {
    ctx.shared.borrow().ext.find::<Watch>().is_some_and(|w| w.listeners.values().any(|l| l.owner == owner))
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == THREAD).then_some(1)
}

/// `OTW_NetWatch`: the process's thread that tells the listeners. It
/// goes on in each callback, which returns into it; it waits
/// [`POLL_MS`] between looks, and ends with the last listener.
pub fn thread(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let thread = memory.current_thread();
    let start = own_code::running(ctx, thread).map(|r| r.start).or_else(|| own_code::start(memory));
    if let Some(start) = start {
        own_code::keep(ctx, thread, own_code::Running { start, state: [0, 0] });
    }
    let back = u64::from(ctx.builtin_proc(THREAD));
    let wide = memory.ptr_size() == 8;
    loop {
        let stop = crate::win32::sync::ending(ctx, memory) || ctx.shared.borrow().ext.find::<Watch>().is_none_or(|w| w.listeners.is_empty());
        if stop {
            ctx.shared.borrow_mut().ext.get_mut::<Watch>().thread = false;
            if let Some(start) = start {
                own_code::forget(ctx, thread);
                own_code::finish(memory, start, 0);
            }
            return 0;
        }
        let (status, addresses) = look();
        let next = due(ctx.shared.borrow_mut().ext.get_mut::<Watch>(), &status, &addresses, wide);
        match next {
            Some(Delivery::Set { event, overlapped }) => {
                if overlapped != 0 {
                    // Internal (STATUS_SUCCESS), InternalHigh (no bytes).
                    let _ = memory.write_ptr_at(overlapped, 0);
                    let _ = memory.write_ptr_at(overlapped + u64::from(memory.ptr_size()), 0);
                }
                win32(ctx, memory, "SetEvent", &[event]);
                // (Set: the listener is gone, and its event's value let go,
                // #1480.)
                crate::win32::handle_values::unpin(ctx, event);
            }
            Some(Delivery::Call { function, args, copy }) => {
                if let Some((at, bytes)) = copy {
                    let _ = memory.write_bytes(at, &bytes);
                }
                let function = match function {
                    Callee::Function(f) => f,
                    // The sink's vtable and method whole: a 64-bit
                    // program's may be above 4 GiB (#1653).
                    Callee::Method { sink, index } => {
                        use crate::win32::nt6::typeinfo::read_ptr;
                        let vtable = read_ptr(memory, sink);
                        if vtable == 0 {
                            0
                        } else {
                            let size = u64::from(memory.ptr_size());
                            read_ptr(memory, vtable + u64::from(index) * size)
                        }
                    }
                };
                if function == 0 {
                    continue;
                }
                if std::env::var_os("OTW_TRACE_NET").is_some() {
                    eprintln!("[net] telling {function:#x}{args:x?}");
                }
                if let Some(start) = start {
                    if back != 0 && own_code::enter(memory, start, function, &args, back) {
                        return 0;
                    }
                }
                let _ = memory.call_guest_at(function, &args);
            }
            None => {
                // A wait the thread may come off the CPU for: this call
                // is then made again when it is over.
                win32(ctx, memory, "Sleep", &[POLL_MS]);
                if ctx.shared.borrow().sync.waits_for_thread(thread) {
                    return 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::netcfg::ncsi::{Connectivity, Limit};

    fn status(connectivity: Connectivity, metered: bool) -> Status {
        Status { connectivity, on_network: true, metered }
    }

    fn listen(watch: &mut Watch, topic: Topic, target: Target, now: &Status, addresses: &str) {
        watch.next += 1;
        let seen = value(topic, now, addresses);
        watch.listeners.insert(watch.next, Listener { topic, target, seen, owner: 0 });
    }

    #[test]
    fn a_listener_is_told_once_per_change_of_its_topic() {
        let online = status(Connectivity::Internet, false);
        let mut watch = Watch::default();
        let hint = Target::Hint { callback: 0x4000, context: 0x77, copy: 0x9000 };
        listen(&mut watch, Topic::Hint, hint, &online, "a");
        listen(&mut watch, Topic::Connectivity, Target::Sink { sink: 0x5000, index: 3, guid: None, null: false }, &online, "a");
        assert_eq!(due(&mut watch, &online, "a", true), None, "nothing changed");
        // The cable out: both are told, each once.
        let off = Status { connectivity: Connectivity::NoNetwork, on_network: false, metered: false };
        assert_eq!(due(&mut watch, &off, "", true), Some(Delivery::Call { function: Callee::Function(0x4000), args: vec![0x77, 0x9000], copy: Some((0x9000, off.hint().bytes().to_vec())) }));
        assert_eq!(due(&mut watch, &off, "", true), Some(Delivery::Call { function: Callee::Method { sink: 0x5000, index: 3 }, args: vec![0x5000, 0], copy: None }));
        assert_eq!(due(&mut watch, &off, "", true), None);
        // Metered: the hint changes (its cost), NLM's connectivity does not.
        let metered = status(Connectivity::Internet, true);
        let _ = due(&mut watch, &online, "a", true);
        let _ = due(&mut watch, &online, "a", true);
        assert_eq!(due(&mut watch, &metered, "a", false), Some(Delivery::Call { function: Callee::Function(0x4000), args: vec![0x77, 3, 2, 0], copy: None }), "a 32-bit callback: the hint in three words");
        assert_eq!(due(&mut watch, &metered, "a", false), None);
    }

    #[test]
    fn an_address_change_sets_the_event_once_and_forgets_it() {
        let online = status(Connectivity::Internet, false);
        let mut watch = Watch::default();
        listen(&mut watch, Topic::Addresses, Target::Event { event: 0x20c, overlapped: 0x3000 }, &online, "card 10.0.2.15");
        // The internet check's answer is not an address change.
        assert_eq!(due(&mut watch, &status(Connectivity::Local(Limit::NoWayOut), false), "card 10.0.2.15", true), None);
        assert_eq!(due(&mut watch, &online, "", true), Some(Delivery::Set { event: 0x20c, overlapped: 0x3000 }));
        assert!(watch.listeners.is_empty(), "NotifyAddrChange tells once");
    }

    #[test]
    fn sinks_get_the_network_guid_by_value_and_cost_changed_a_null_address() {
        let guid: [u8; 16] = core::array::from_fn(|i| i as u8 + 1);
        let metered = status(Connectivity::Internet, true);
        let cost = Target::Sink { sink: 0x5000, index: 3, guid: None, null: true };
        assert_eq!(arguments(&cost, Topic::Cost, &metered, true), [0x5000, 2, 0]);
        let connection = Target::Sink { sink: 0x6000, index: 3, guid: Some((guid, 0x7000)), null: false };
        assert_eq!(arguments(&connection, Topic::Connectivity, &metered, true), [0x6000, 0x7000, 0x40]);
        assert_eq!(arguments(&connection, Topic::Connectivity, &metered, false), [0x6000, 0x0403_0201, 0x0807_0605, 0x0c0b_0a09, 0x100f_0e0d, 0x40]);
    }

    fn with_thread() -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.builtin = std::rc::Rc::new([(THREAD.to_string(), 0x7000_0400)].into_iter().collect());
        let card = crate::win32::netcfg::CardStatus { link: true, address: Some(([10, 0, 2, 15].into(), 24)), ..Default::default() };
        crate::win32::netcfg::set_test_cards(Some(vec![card]));
        // The shell said "not metered" (this thread's word, as the cards
        // are this thread's): what the network is does not come from the
        // registry of the drive every test of the process shares, which
        // another test may write meanwhile (#876).
        status::set_metered(false);
        ctx
    }

    #[test]
    fn the_thread_goes_on_in_a_due_callback_and_ends_with_the_last_listener() {
        // NotifyNetworkConnectivityHintChange's callback, 64-bit: (context,
        // a pointer to the hint), the hint written there first; it
        // returns into the thread's entry.
        use crate::win32::own_code::testing::Noting;
        let ctx = with_thread();
        let mut memory = Noting::new(true);
        let target = Target::Hint { callback: 0x40_1000, context: 0x77, copy: 0x9000 };
        let id = add(&ctx, &mut memory, Topic::Hint, target, 5, true);
        assert_eq!(memory.threads, [(0x7000_0400, 0)], "the thread starts with the first listener");
        add(&ctx, &mut memory, Topic::Cost, Target::Call { function: 0x40_2000, args: vec![1] }, 6, false);
        assert_eq!(memory.threads.len(), 1, "one thread");
        memory.at_entry(0x6ad0_ff38, 0x7000_0010);
        assert_eq!(thread(&ctx, &mut memory), 0);
        let full = memory.resumed_full.clone().unwrap();
        assert_eq!((full.rip, full.gpr[1], full.gpr[2]), (0x40_1000, 0x77, 0x9000));
        assert_eq!(memory.read_u64(full.gpr[4] as u32), Some(0x7000_0400), "returns into the thread");
        assert_eq!(memory.read_bytes(0x9000, 12).unwrap(), status::now().hint().bytes());
        assert!(memory.calls.is_empty(), "nothing called from inside");
        // Back from it; the listeners gone: the thread ends where it began.
        memory.returned(0);
        let _ = remove(&ctx, 5, None);
        let _ = remove(&ctx, 6, Some(Topic::Cost));
        assert!(!listens(&ctx, 5));
        assert_eq!(thread(&ctx, &mut memory), 0);
        assert_eq!(memory.resumed_full.clone().unwrap().rip, 0x7000_0010);
        assert!(!ctx.shared.borrow().ext.get::<Watch>().thread);
        let _ = id;
    }

    #[test]
    fn a_32_bit_sink_gets_the_guid_in_four_stack_words() {
        // INetworkConnectionEvents::NetworkConnectionConnectivityChanged
        // (this, GUID, NLM_CONNECTIVITY), stdcall: six stack words.
        use crate::win32::own_code::testing::Noting;
        let ctx = with_thread();
        let mut memory = Noting::new(false);
        let _ = memory.write_u32(0x5000, 0x5100);
        let _ = memory.write_u32(0x5100 + 12, 0x40_3000);
        let guid: [u8; 16] = core::array::from_fn(|i| i as u8);
        let target = Target::Sink { sink: 0x5000, index: 3, guid: Some((guid, 0x9000)), null: false };
        add(&ctx, &mut memory, Topic::Connectivity, target, 7, true);
        memory.at_entry(0x1000_fff0, 0x7000_0010);
        thread(&ctx, &mut memory);
        let resume = memory.resumed.unwrap();
        assert_eq!(resume.eip, 0x40_3000, "the sink's method 3");
        let words: Vec<u32> = (0..6).map(|i| memory.read_u32(resume.esp + 4 + 4 * i).unwrap()).collect();
        assert_eq!(words, [0x5000, 0x0302_0100, 0x0706_0504, 0x0b0a_0908, 0x0f0e_0d0c, status::NLM_CONNECTIVITY_IPV4_INTERNET]);
        let _ = remove(&ctx, 7, None);
    }

    #[test]
    fn an_initial_notification_is_due_at_once() {
        let mut watch = Watch::default();
        watch.listeners.insert(1, Listener { topic: Topic::Hint, target: Target::Hint { callback: 1, context: 2, copy: 3 }, seen: "(initial)".into(), owner: 0 });
        assert!(due(&mut watch, &status(Connectivity::Internet, false), "", true).is_some());
    }

    /// A NotifyAddrChange's event the program closes before the change
    /// keeps its value until the listener goes (#1480): set later, it is
    /// the closed event's, never another object's.
    #[test]
    fn a_watched_event_closed_early_keeps_its_value_until_the_listener_goes() {
        fn k32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
            crate::win32::sync::dispatch(ctx, memory, name, args).or_else(|| crate::win32::kernel32::dispatch(ctx, memory, name, args)).unwrap().value
        }
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let event = k32(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
        add(&ctx, &mut memory, Topic::Addresses, Target::Event { event, overlapped: 0 }, 0x77, false);
        assert_eq!(k32(&ctx, &mut memory, "CloseHandle", &[event]), 1);
        for _ in 0..5_000 {
            let other = k32(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]);
            assert_ne!(other, event, "the watch's event, another object's");
            k32(&ctx, &mut memory, "CloseHandle", &[other]);
        }
        assert!(!ctx.shared.borrow().kernel_handles.is_back(event));
        assert_eq!(remove(&ctx, 0x77, None).len(), 1);
        assert!(ctx.shared.borrow().kernel_handles.is_back(event), "let go with its listener");
    }
}
