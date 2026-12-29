//! The thread pool's I/O objects (#2705): `scripts/windows-oracle/tpio2705.c`
//! replayed in a 32-bit and a 64-bit process, line for line against what
//! Windows printed (the sockets' lines are the same path, another crate's
//! handles; the raised exception is `waits::refuse_tests`').

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LINES: &str = include_str!("../testdata/tpio2705-windows.txt");
const NOT_REPLAYED: &[&str] = &["#", "socket-", "make-null ", "null-callback "];
const CONTEXT: u64 = 0x1234;

/// The probe's process and the I/O object at hand.
struct Pool {
    me: Me,
    io: u64,
    server: u64,
    client: u64,
    /// The thread of the callback under way (it waits for the probe's gate).
    running: Option<u32>,
}

impl Pool {
    fn new(name: &str, wide: bool) -> Self {
        let mut me = Me::new(wide);
        // Pipes of the test's own (names are the machine's, #1534).
        me.m.write_bytes(PIPE as u32, format!("\\\\.\\pipe\\{name}{}\0", u32::from(wide)).as_bytes()).unwrap();
        Self { me, io: 0, server: 0, client: 0, running: None }
    }

    fn say(&mut self, line: String) {
        self.me.lines.push(line);
    }

    fn make(&mut self, label: &str, handle: u64) -> u64 {
        self.me.set_error(DEAD);
        let done = self.me.done;
        let io = self.me.call("CreateThreadpoolIo", &[handle, done, CONTEXT, 0]);
        let error = self.me.error();
        self.say(format!("{label} ret={} gle={error}", u32::from(io != 0)));
        io
    }

    /// The callback a packet that came has started, if one: its line. It
    /// stays under way with `blocks`, else returns.
    fn callback(&mut self, blocks: bool) -> String {
        let me = &mut self.me;
        crate::win32::ipc::poll(&me.ctx, &mut me.m);
        let mut keys: Vec<u32> = me.ctx.shared.borrow().sync.starts.values().filter(|s| s.0 == POOL_ENTRY).map(|s| s.1 as u32).collect();
        keys.retain(|key| !me.seen.contains(key));
        let [key] = keys[..] else {
            assert!(keys.is_empty(), "one callback at most");
            return "cb none".into();
        };
        me.seen.insert(key);
        me.m.thread = me.ctx.new_thread_id(2);
        let thread = me.m.thread;
        me.m.at_entry(SP, END);
        me.m.resumed = None;
        me.m.resumed_full = None;
        crate::win32::nt::call(&me.ctx, &mut me.m, POOL_CALL, &[u64::from(key)]);
        let (at, args) = if me.wide {
            let full = me.m.resumed_full.clone().expect("the pool's thread goes on in the callback");
            let rsp = full.gpr[4] as u32;
            (full.rip, [full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9], me.m.read_u64(rsp + 0x28).unwrap(), me.m.read_u64(rsp + 0x30).unwrap()])
        } else {
            let resume = me.m.resumed.expect("the pool's thread goes on in the callback");
            (u64::from(resume.eip), std::array::from_fn(|i| u64::from(me.m.read_u32(resume.esp + 4 + 4 * i as u32).unwrap())))
        };
        assert_eq!(at, me.done);
        let [instance, context, overlapped, error, bytes, io] = args;
        me.m.thread = me.main;
        let same = |is: bool| if is { "same" } else { "other" };
        let internal = me.m.read_ptr(O as u32).unwrap();
        let line = format!(
            "cb res={error} bytes={bytes} ov={} io={} ctx={context:x} inst={} pool={} internal={internal:#x}",
            same(overlapped == O),
            same(io == self.io),
            u32::from(instance != 0),
            u32::from(thread != me.main)
        );
        self.running = Some(thread);
        if !blocks {
            self.returns();
        }
        line
    }

    /// The callback under way returns; its thread ends.
    fn returns(&mut self) {
        let me = &mut self.me;
        me.m.thread = self.running.take().expect("a callback under way");
        me.m.returned(0);
        me.m.resumed = None;
        me.m.resumed_full = None;
        crate::win32::nt::call(&me.ctx, &mut me.m, POOL_CALL, &[0]);
        me.m.thread = me.main;
    }

    fn cb(&mut self, label: &str, (ret, error): (u64, u32), blocks: bool) {
        let line = self.callback(blocks);
        self.say(format!("{label} ret={} gle={} {line}", u32::from(ret != 0), if ret != 0 { 0 } else { error }));
    }

    /// The probe's io_call: an I/O announced and started.
    fn io_call(&mut self, name: &str, handle: u64, offset: u32, length: u64) -> (u64, u32) {
        self.me.reset(offset);
        self.me.call("StartThreadpoolIo", &[self.io]);
        self.me.m.write_bytes(BUFFER as u32, b"0123456789").unwrap();
        let ret = self.me.call(name, &[handle, BUFFER, length, 0, O]);
        (ret, self.me.error())
    }

    fn read(&mut self) -> (u64, u32) {
        self.io_call("ReadFile", self.server, 0, 64)
    }

    /// WaitForThreadpoolIoCallbacks on a thread of its own.
    fn wait_starts(&mut self, label: &str, cancel: u64) {
        let me = &mut self.me;
        me.m.thread = me.ctx.new_thread_id(3);
        let waiter = me.m.thread;
        me.m.suspends = true;
        me.call("WaitForThreadpoolIoCallbacks", &[self.io, cancel]);
        me.m.suspends = false;
        me.m.thread = me.main;
        let waits = me.ctx.shared.borrow().sync.waits_for_thread(waiter);
        self.say(format!("{label} cancel={cancel} {}", if waits { "waits" } else { "back" }));
    }

    /// Whether that wait is over: the object's event says so.
    fn wait_ends(&mut self, label: &str) {
        let over = {
            let shared = self.me.ctx.shared.borrow();
            let idle = shared.timer_queues.pool.objects[&(self.io as u32)].idle;
            matches!(shared.sync.objects.get(&idle), Some(crate::win32::sync::Object::Event { signaled: true, .. }))
        };
        self.say(format!("{label} {}", if over { "back" } else { "waits" }));
    }

    fn cancel(&mut self) {
        self.me.call("CancelThreadpoolIo", &[self.io]);
    }

    fn close(&mut self) {
        self.me.call("CloseThreadpoolIo", &[self.io]);
    }

    fn close_handle(&mut self, handle: u64) {
        self.me.call("CloseHandle", &[handle]);
    }

    fn pipe_open(&mut self, label: Option<&str>) {
        self.server = self.me.pipe(0x4000_0003, 6);
        self.client = self.me.client(0);
        self.io = self.make(label.unwrap_or(""), self.server);
        if label.is_none() {
            assert_eq!(self.me.lines.pop().as_deref(), Some(" ret=1 gle=57005"));
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        self.me.write(self.client, bytes);
    }

    /// An object nobody waits for or holds is forgotten.
    fn forgotten(&self) -> bool {
        let shared = self.me.ctx.shared.borrow();
        !shared.timer_queues.pool.objects.contains_key(&(self.io as u32)) && shared.timer_queues.pool.calls.is_empty()
    }
}

fn refusals(p: &mut Pool) {
    p.make("make-invalid", INVALID);
    let event = p.me.call("CreateEventA", &[0, 1, 0, 0]);
    p.make("make-event", event);
    let plain = p.me.open(0);
    p.make("make-plain", plain);
    let ported = p.me.open(0x4000_0000);
    assert_ne!(p.me.call("CreateIoCompletionPort", &[ported, 0, 1, 0]), 0);
    p.make("make-ported", ported);
    let bound = p.me.open(0x4000_0000);
    let done = p.me.done;
    assert_eq!(p.me.call("BindIoCompletionCallback", &[bound, done, 0]), 1);
    p.make("make-bound", bound);
    let file = p.me.open(0x4000_0000);
    p.io = p.make("make", file);
    p.make("make-again", file);
    p.me.port_line("port-after", file);
    p.close();
    assert!(p.forgotten());
    p.make("make-after-close", file);
    for handle in [event, plain, ported, bound, file] {
        p.close_handle(handle);
    }
}

fn files(p: &mut Pool) {
    let h = p.me.open(0x4000_0000);
    p.io = p.make("file-make", h);
    for (label, name, offset, length) in
        [("file-write", "WriteFile", 0, 10), ("file-read", "ReadFile", 2, 5), ("file-read-short", "ReadFile", 8, 5), ("file-read-eof", "ReadFile", 100, 5)]
    {
        let said = p.io_call(name, h, offset, length);
        p.cb(label, said, false);
    }
    let lock = p.me.open(0);
    assert_eq!(p.me.call("LockFile", &[lock, 0, 0, 4, 0]), 1);
    let said = p.io_call("ReadFile", h, 0, 3);
    p.cb("file-read-locked", said, false);
    let said = p.io_call("WriteFile", h, 0, 2);
    p.cb("file-write-locked", said, false);
    p.wait_starts("file-write-locked-wait", 0);
    p.cancel();
    p.wait_ends("file-write-locked-cancelled");
    p.me.call("UnlockFile", &[lock, 0, 0, 4, 0]);
    p.close_handle(lock);

    let ret = p.me.call("SetFileCompletionNotificationModes", &[h, 1]);
    p.say(format!("file-skip-mode ret={ret}"));
    let said = p.io_call("WriteFile", h, 0, 10);
    p.cb("file-write-skip", said, false);
    p.wait_starts("file-write-skip-wait", 0);
    p.cancel();
    p.wait_ends("file-write-skip-cancelled");
    for (label, offset) in [("file-read-skip", 0), ("file-read-eof-skip", 100)] {
        let said = p.io_call("ReadFile", h, offset, 10);
        p.cb(label, said, false);
    }
    for cancel in [0, 1] {
        p.wait_starts("file-idle-wait", cancel);
        p.wait_ends("file-idle-wait");
    }
    p.close();
    assert!(p.forgotten());
    p.close_handle(h);
}

fn pipes(p: &mut Pool) {
    p.pipe_open(Some("pipe-make"));
    let said = p.read();
    p.wait_starts("pipe-read-wait", 0);
    p.write(b"abcd");
    p.cb("pipe-read", said, false);
    p.wait_ends("pipe-read-done");

    let said = p.read();
    p.wait_starts("pipe-read-wait", 1);
    p.write(b"abcd");
    p.cb("pipe-read-after-cancelling-wait", said, false);
    p.wait_ends("pipe-read-cancelling-done");
    p.wait_starts("pipe-idle-wait", 0);
    p.wait_ends("pipe-idle-wait");

    p.write(b"0123456789");
    let said = p.io_call("ReadFile", p.server, 0, 4);
    p.cb("pipe-read-more", said, false);
    let said = p.read();
    p.cb("pipe-read-rest", said, false);

    let said = p.read();
    let ret = p.me.call("CancelIoEx", &[p.server, O]);
    p.say(format!("pipe-cancelioex ret={ret}"));
    p.cb("pipe-read-cancelled", said, false);

    for cancel in [0, 1] {
        let said = p.read();
        p.write(b"abcd");
        p.cb("pipe-read-blocked", said, true);
        // Also when the waiter's time slice is up as its call begins.
        crate::win32::sync::use_up_slice(&p.me.ctx);
        p.wait_starts("pipe-blocked-wait", cancel);
        p.returns();
        p.wait_ends("pipe-blocked-done");
    }

    let said = p.read();
    p.close_handle(p.client);
    p.cb("pipe-read-broken", said, false);
    let said = p.read();
    p.cb("pipe-read-after-broken", said, false);
    p.cancel();
    p.close();
    assert!(p.forgotten());
    p.close_handle(p.server);

    p.pipe_open(Some("pipe2-make"));
    let said = p.read();
    p.close_handle(p.server);
    p.cb("pipe2-handle-closed", said, false);
    p.wait_starts("pipe2-wait", 0);
    p.wait_ends("pipe2-wait");
    p.close();
    p.close_handle(p.client);

    p.pipe_open(Some("pipe3-make"));
    p.write(b"abcd");
    p.me.reset(0);
    let event = p.me.call("CreateEventA", &[0, 1, 0, 0]);
    let at = O as u32 + 2 * p.me.ptr() + 8;
    p.me.m.write_ptr(at, event | 1).unwrap();
    p.me.call("StartThreadpoolIo", &[p.io]);
    let ret = p.me.call("ReadFile", &[p.server, BUFFER, 64, 0, O]);
    let error = p.me.error();
    p.cb("pipe3-event-bit", (ret, error), false);
    p.cancel();
    p.close();
    for handle in [event, p.client, p.server] {
        p.close_handle(handle);
    }
}

/// The probe's `alone` cases that do not raise.
fn alone(p: &mut Pool) {
    // Closed with a read under way, which then ends.
    p.pipe_open(None);
    let said = p.read();
    p.close();
    p.say("close-pending back".into());
    assert!(!p.forgotten(), "the read is still to call back");
    p.write(b"abcd");
    p.cb("close-pending-read", said, false);
    assert!(p.forgotten());
    p.close_handle(p.client);
    p.close_handle(p.server);

    p.pipe_open(None);
    let said = p.read();
    p.close();
    p.me.call("CancelIoEx", &[p.server, O]);
    p.cb("close-pending-cancel", said, false);
    assert!(p.forgotten());
    p.close_handle(p.client);
    p.close_handle(p.server);

    // Closed with its callback under way.
    p.pipe_open(None);
    let said = p.read();
    p.write(b"abcd");
    p.cb("close-running", said, true);
    p.close();
    p.say("close-running back calls=1".into());
    assert!(!p.forgotten());
    p.returns();
    p.say("close-running then calls=2".into());
    assert!(p.forgotten());
    p.close_handle(p.client);
    p.close_handle(p.server);

    // I/O nobody announced.
    p.pipe_open(None);
    p.write(b"abcd");
    p.me.reset(0);
    let ret = p.me.call("ReadFile", &[p.server, BUFFER, 64, 0, O]);
    let error = p.me.error();
    p.cb("no-start", (ret, error), false);

    // An announcement of no I/O.
    p.me.call("StartThreadpoolIo", &[p.io]);
    p.wait_starts("extra-start-wait", 0);
    p.cancel();
    p.wait_ends("extra-start-cancelled");
    p.me.call("StartThreadpoolIo", &[p.io]);
    let said = p.read();
    p.write(b"abcd");
    p.cb("two-starts-read", said, false);
    p.wait_starts("two-starts-wait", 0);
    p.cancel();
    p.wait_ends("two-starts-cancelled");
    p.me.call("StartThreadpoolIo", &[p.io]);
    p.wait_starts("wait-cancel-start", 1);
    // One more cancelled than there are: nothing.
    p.cancel();
    p.wait_ends("wait-cancel-start-cancelled");
    p.close();
    p.close_handle(p.client);
    p.close_handle(p.server);
}

fn replays(wide: bool) {
    let mut p = Pool::new("tpio2705", wide);
    refusals(&mut p);
    files(&mut p);
    pipes(&mut p);
    alone(&mut p);
    let windows: Vec<&str> = LINES.lines().filter(|line| !NOT_REPLAYED.iter().any(|start| line.starts_with(start))).collect();
    let bits = p.me.ptr() * 8;
    for (ours, theirs) in p.me.lines.iter().zip(&windows) {
        assert_eq!(ours, theirs, "{bits} bits");
    }
    assert_eq!(p.me.lines.len(), windows.len(), "{bits} bits");
}

#[test]
fn an_io_object_calls_back_as_on_windows_32_bit() {
    replays(false);
}

/// The same with a callback above 4 GiB, called whole.
#[test]
fn an_io_object_calls_back_as_on_windows_64_bit() {
    replays(true);
}

/// The functions reach both kinds of program with their stack slots.
#[test]
fn the_io_functions_are_there_for_both_kinds_of_program() {
    for (name, count) in
        [("CreateThreadpoolIo", 4), ("StartThreadpoolIo", 1), ("CancelThreadpoolIo", 1), ("WaitForThreadpoolIoCallbacks", 2), ("CloseThreadpoolIo", 1)]
    {
        let import = crate::win32::ImportName::ByName(name.into());
        for wide in [false, true] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = wide;
            let has = if wide { ctx.arg_count64("KERNEL32.dll", &import) } else { SystemCalls::arg_count(&ctx, "KERNEL32.dll", &import) };
            assert_eq!(has, Some(count), "{name}, 64-bit {wide}");
        }
        // NULL or no object: nothing happens.
        if name != "CreateThreadpoolIo" {
            let mut me = Me::new(true);
            me.call(name, &[0x1234, 0]);
        }
    }
}
