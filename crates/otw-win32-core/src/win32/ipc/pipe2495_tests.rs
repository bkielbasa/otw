//! `pipe2495.c` replayed in a 64-bit and a 32-bit process, line for line
//! against what Windows Server 2025 printed (Server 2022 and the x86 build
//! the same), as `pipe2490_tests` does with its probe's: the steps that
//! are the same are that replay's own, the others are here
//! (`scripts/windows-oracle/notes/pipe2495.md` lists them).
//!
//! A write's bytes are all its letter (`a` the line's first write), so a
//! read's answer says whose bytes it has.

use super::*;

/// What GetLastError says when the call left it alone.
const PRESET: u32 = 57005;

struct Line {
    run: Run,
    writes: u8,
    port: u64,
}

impl Line {
    fn new(cfg: &str, x64: bool) -> Self {
        let mut p = Probe::new(x64, crate::win32::tid::next_id());
        let parts: Vec<&str> = cfg.split('/').collect();
        let flag = |s: &str| if s == "o" { OV } else { 0 };
        let flags = [flag(parts[1]), flag(parts[2])];
        let (out, into) = parts[3].split_once('x').unwrap();
        let (out, into): (u64, u64) = (out.parse().unwrap(), into.parse().unwrap());
        let open: u64 = parts[4].parse().unwrap();
        // `msb`: messages, read as bytes.
        let (messages, message) = (parts[0] != "byte", parts[0] == "msg");
        let ends = if parts[0] == "anon" {
            assert_eq!(p.call("CreatePipe", &[OUTS, OUTS + 8, 0, out]).0, 1);
            [p.m.read_ptr_at(OUTS).unwrap(), p.m.read_ptr_at(OUTS + 8).unwrap(), 0]
        } else {
            let name = format!("\\\\.\\pipe\\otw-2495-test-{}\0", crate::win32::tid::next_id());
            p.m.write_bytes(NAME as u32, name.as_bytes()).unwrap();
            let mode = if messages { 4 } else { 0 } | if message { 2 } else { 0 };
            let s = p.call("CreateNamedPipeA", &[NAME, open | flags[0], mode, 1, out, into, 0, 0]).0;
            assert_ne!(s as u32, u32::MAX, "{cfg}");
            [s, 0, 0]
        };
        let run = Run { p, message, flags, size: 1, ends, file: 0, event: 0, ops: Vec::new(), blks: Vec::new() };
        Self { run, writes: 0, port: 0 }
    }

    /// The call's answer and the last error after it, [`PRESET`] before.
    fn raw(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        self.run.p.call("SetLastError", &[u64::from(PRESET)]);
        let args = Args::new(args.to_vec(), self.run.p.x64);
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.run.p.ctx, &mut self.run.p.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        (outcome.value, self.run.p.ctx.shared.borrow().last_error)
    }

    fn said(&mut self, name: &str, args: &[u64]) -> String {
        let (ret, gle) = self.raw(name, args);
        format!("{ret},{gle}")
    }

    /// `n` bytes at `at`: each letter and how many times running.
    fn bytes(&mut self, at: u64, n: u32) -> String {
        let bytes = self.run.p.m.read_bytes(at as u32, n as usize).unwrap();
        let mut out = String::from(",");
        for piece in bytes.chunk_by(|a, b| a == b) {
            out += &format!("{}{}", piece[0] as char, piece.len());
        }
        out
    }

    /// The next write's bytes at `at`.
    fn fill(&mut self, at: u64, n: u64) {
        self.run.p.m.write_bytes(at as u32, &vec![b'a' + self.writes % 26; n as usize]).unwrap();
        self.writes += 1;
    }

    /// The outs of a call, 77 before it.
    fn outs(&mut self, count: u64) {
        for i in 0..count {
            self.run.p.m.write_u32((OUTS + 4 * i) as u32, 77).unwrap();
        }
    }

    fn step(&mut self, t: &str, windows: &str) -> String {
        let chars: Vec<char> = t.chars().collect();
        let end = chars.get(1).copied();
        let index = end.and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
        let mut dots = t.split('.').skip(1);
        let (first, second) = (dots.next().unwrap_or(""), dots.next().unwrap_or(""));
        let number: u64 = first.parse().unwrap_or(0);
        let mode = chars[chars.len() - 1];
        let h = match end {
            Some('s') => self.run.ends[0],
            Some('c') => self.run.ends[1],
            Some('d') => self.run.ends[2],
            _ => 0,
        };
        match chars[0] {
            'V' => {
                let (c, gle) = self.run.p.call("CreateFileA", &[NAME, u64::from_str_radix(first, 16).unwrap(), 0, 0, 3, self.run.flags[1], 0]);
                self.run.ends[1] = if c as u32 == u32::MAX { 0 } else { c };
                if c as u32 == u32::MAX {
                    return format!("0,{gle}");
                }
                if self.run.message {
                    self.run.p.m.write_u32(OUTS as u32, 2).unwrap();
                    self.run.p.call("SetNamedPipeHandleState", &[c, OUTS, 0, 0]);
                }
                "1".into()
            }
            'A' => {
                let status = self.run.p.call("NtQueryObject", &[h, 0, PEEK, 0x38, 0]).0 as u32;
                format!("{status:x},{:x}", if status == 0 { self.run.p.u32_at(PEEK + 4) } else { 0 })
            }
            'R' | 'T' => {
                let read = chars[0] == 'R';
                let at = if mode == 's' { 0 } else { self.run.op(h, mode) };
                let buffer = if at == 0 { TEXT } else { at + DATA };
                if !read {
                    self.fill(buffer, number);
                }
                self.outs(1);
                let (ret, gle) = self.raw(if read { "ReadFile" } else { "WriteFile" }, &[h, buffer, number, OUTS, at]);
                let n = self.run.p.u32_at(OUTS);
                let has = read && (ret != 0 || (gle == 234 && at == 0));
                format!("{ret},{gle},{n}{}", if has { self.bytes(buffer, n) } else { String::new() })
            }
            'X' => {
                let at = self.run.op(h, 'e');
                self.fill(TEXT, number);
                self.said("TransactNamedPipe", &[h, TEXT, number, at + DATA, second.parse().unwrap(), OUTS, at])
            }
            'G' => {
                self.outs(1);
                let at = OPS + index as u64 * STRIDE;
                let (ret, gle) = self.raw("GetOverlappedResult", &[self.run.ops[index].0, at, OUTS, 0]);
                let n = self.run.p.u32_at(OUTS);
                // (A read's bytes: the line says so.)
                let has = (ret != 0 || gle == 234) && windows.split(',').count() > 3;
                format!("{ret},{gle},{n}{}", if has { self.bytes(at + DATA, n) } else { String::new() })
            }
            'L' => {
                self.outs(3);
                let said = self.said("PeekNamedPipe", &[h, if number == 0 { 0 } else { PEEK }, number, OUTS, OUTS + 4, OUTS + 8]);
                if said.starts_with('0') {
                    return said;
                }
                let [n, available, left] = [0, 4, 8].map(|i| self.run.p.u32_at(OUTS + i));
                format!("{said},{n},{available},{left}{}", self.bytes(PEEK, n))
            }
            'Q' => {
                if self.port == 0 {
                    let none = if self.run.p.x64 { u64::MAX } else { u64::from(u32::MAX) };
                    self.port = self.run.p.call("CreateIoCompletionPort", &[none, 0, 0, 1]).0;
                }
                u8::from(self.run.p.call("CreateIoCompletionPort", &[h, self.port, end.unwrap() as u64, 0]).0 != 0).to_string()
            }
            'K' => {
                self.outs(8);
                self.run.p.m.write_bytes(OUTS as u32 + 16, &[0; 8]).unwrap();
                let said = self.said("GetQueuedCompletionStatus", &[self.port, OUTS, OUTS + 8, OUTS + 16, 0]);
                match self.run.p.m.read_ptr_at(OUTS + 16).unwrap() {
                    0 => said,
                    ov => format!("{said},{},{},{}", self.run.p.u32_at(OUTS), self.run.p.u32_at(OUTS + 8) as u8 as char, (ov - OPS) / STRIDE),
                }
            }
            'S' => {
                self.run.p.m.write_u32(OUTS as u32, number as u32).unwrap();
                self.said("SetNamedPipeHandleState", &[h, OUTS, 0, 0])
            }
            'J' => {
                self.outs(4);
                self.run.p.m.write_u32(PEEK as u32, 0).unwrap();
                let out = |bit: u64, at: u64| if number & bit != 0 { at } else { 0 };
                let args = [h, out(1, OUTS), out(2, OUTS + 4), out(4, OUTS + 8), out(8, OUTS + 12), out(16, PEEK), out(16, 256)];
                let said = self.said("GetNamedPipeHandleStateA", &args);
                let outs = [0, 4, 8, 12].map(|i| self.run.p.u32_at(OUTS + i).to_string()).join(",");
                let user = self.run.p.m.read_bytes(PEEK as u32, 1).unwrap()[0];
                format!("{said},{outs},{}", u8::from(user != 0))
            }
            'F' => self.said("FlushFileBuffers", &[h]),
            'I' => {
                let at = if mode == 's' { 0 } else { self.run.op(h, mode) };
                self.said("ConnectNamedPipe", &[h, at])
            }
            'o' => self.said("WaitNamedPipeA", &[NAME, 1]),
            'W' => {
                let me = if self.run.p.x64 { u64::MAX } else { u64::from(u32::MAX) };
                self.run.p.m.write_ptr_at(OUTS, 0).unwrap();
                let ret = self.run.p.call("DuplicateHandle", &[me, self.run.ends[0], me, OUTS, u64::from_str_radix(first, 16).unwrap(), 0, 0]).0;
                self.run.ends[2] = self.run.p.m.read_ptr_at(OUTS).unwrap();
                ret.to_string()
            }
            // (A handle that is none: the probe's NULL.)
            'C' if h == 0 => self.run.p.call("CloseHandle", &[0]).0.to_string(),
            _ => self.run.step(t, windows),
        }
    }
}

/// Every line of `kept` replayed: how many, those that differ in the
/// panic, all of them.
fn replay(kept: &str, x64: bool) -> usize {
    let (mut lines, mut wrong) = (0, Vec::new());
    for text in kept.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        lines += 1;
        let mut words = text.split(' ').skip(1);
        let mut line = Line::new(words.next().unwrap(), x64);
        for word in words {
            let (step, windows) = word.split_once('=').unwrap();
            let got = line.step(step, windows);
            if got != windows {
                wrong.push(format!("{text}\n    {step}: {got}, Windows {windows}"));
                break;
            }
        }
        line.run.finish();
    }
    assert!(wrong.is_empty(), "x64 {x64}: {} of {lines} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    lines
}

const DATA_LINES: &str = include_str!("../testdata/pipe2495-data-windows.txt");
const PORT_LINES: &str = include_str!("../testdata/pipe2495-port-windows.txt");
const ACCESS_LINES: &str = include_str!("../testdata/pipe2495-acc-windows.txt");
const ERROR_LINES: &str = include_str!("../testdata/pipe2495-err-windows.txt");

#[test]
fn a_64_bit_programs_reads_have_the_bytes_they_have_on_windows() {
    assert_eq!(replay(DATA_LINES, true), 51);
}

#[test]
fn a_32_bit_programs_reads_have_the_bytes_they_have_on_windows() {
    assert_eq!(replay(DATA_LINES, false), 51);
}

/// The packet of an operation that ended, whichever handle it was started
/// with, and a transaction that cannot be.
#[test]
fn a_64_bit_programs_operations_end_as_on_windows() {
    assert_eq!(replay(PORT_LINES, true), 20);
}

#[test]
fn a_32_bit_programs_operations_end_as_on_windows() {
    assert_eq!(replay(PORT_LINES, false), 20);
}

/// What NtQueryObject says each end, client and copy was granted, and
/// every pipe call without the right it needs.
#[test]
fn a_64_bit_programs_pipe_handles_may_do_what_they_may_on_windows() {
    assert_eq!(replay(ACCESS_LINES, true), 19);
}

#[test]
fn a_32_bit_programs_pipe_handles_may_do_what_they_may_on_windows() {
    assert_eq!(replay(ACCESS_LINES, false), 19);
}

/// Error codes, last errors and counts.
#[test]
fn a_64_bit_programs_pipe_calls_fail_as_on_windows() {
    assert_eq!(replay(ERROR_LINES, true), 14);
}

#[test]
fn a_32_bit_programs_pipe_calls_fail_as_on_windows() {
    assert_eq!(replay(ERROR_LINES, false), 14);
}

/// Once something of the client was read, GetNamedPipeHandleState gives
/// its user name, after it closed too.
#[test]
fn a_server_is_told_its_clients_user_name_once_it_read_something() {
    for x64 in [true, false] {
        let mut line = Line::new("byte/y/y/64x64/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("Js.16", ""), "0,1368,77,77,77,77,0");
        assert_eq!(line.step("Rs.5.s", ""), "1,57005,5,a5");
        assert_eq!(line.step("Cc", ""), "1");
        assert!(line.step("Js.16", "").starts_with("1,"));
        let name = line.run.p.ctx.shared.borrow().token.user.name.clone();
        let mut told = name.clone().into_bytes();
        told.push(0);
        assert_eq!(line.run.p.m.read_bytes(PEEK as u32, told.len()).unwrap(), told);
        let server = line.run.ends[0];
        assert_eq!(line.raw("GetNamedPipeHandleStateW", &[server, 0, 0, 0, 0, PEEK, 256]).0, 1);
        let told: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        assert_eq!(line.run.p.m.read_bytes(PEEK as u32, told.len()).unwrap(), told);
        line.run.finish();
    }
}

/// Another processor writes while a read looks: every byte is had once,
/// in order, at whatever moment the write comes.
#[test]
fn a_write_made_while_a_read_looks_loses_nothing() {
    const WRITES: u32 = 4000;
    let mut line = Line::new("byte/y/y/0x0/3", true);
    assert_eq!(line.step("V.c0000000", ""), "1");
    let (pipe, side) = pipe_end(&line.run.p.ctx, line.run.ends[0] as u32).unwrap();
    let push = move |n: u32| kobj::with(|k| k.pipes.get_mut(&pipe).unwrap().push(side, &n.to_le_bytes()));
    let writer = ::std::thread::spawn(move || (0..WRITES).for_each(push));
    let reader = (line.run.p.pid, crate::win32::tid::next_id());
    let mut got = Vec::new();
    loop {
        let over = writer.is_finished();
        match handed::take_for(pipe, side, 4, reader) {
            Some(taken) => got.extend(taken.unwrap().bytes),
            None if over => break,
            None => ::std::hint::spin_loop(),
        }
    }
    writer.join().unwrap();
    let numbers: Vec<u32> = got.chunks(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
    assert_eq!(numbers.len(), WRITES as usize, "every write is read");
    assert!(numbers.iter().copied().eq(0..WRITES), "in order");
    line.run.finish();
}

/// A read is given up only while no write has done it.
#[test]
fn a_read_that_is_done_is_not_forgotten() {
    let mut line = Line::new("byte/y/y/64x64/3", true);
    assert_eq!(line.step("V.c0000000", ""), "1");
    let (pipe, side) = pipe_end(&line.run.p.ctx, line.run.ends[0] as u32).unwrap();
    let reader = (line.run.p.pid, crate::win32::tid::next_id());
    assert!(handed::take_for(pipe, side, 4, reader).is_none(), "nothing there: it waits");
    assert!(handed::forget(pipe, side, reader));
    assert!(handed::take_for(pipe, side, 4, reader).is_none());
    assert_eq!(line.step("Tc.6.s", ""), "1,57005,6");
    assert!(!handed::forget(pipe, side, reader), "done by the write");
    assert_eq!(handed::take_for(pipe, side, 4, reader).unwrap().unwrap().bytes, b"aaaa");
    line.run.finish();
}

/// A blocking read has taken what a write gave it and its thread is about
/// to return: it is over, for the replay's look (`waits`, which said `io`
/// now and then, #2640) and for a cancel, which finds nothing, as of any
/// read a write has done (`notes/pipe2495.md`).
#[test]
fn no_cancel_finds_a_blocking_read_that_has_its_bytes() {
    for x64 in [true, false] {
        for (cfg, write) in [("byte/y/y/64x64/3", "Ts.5.s"), ("msb/y/y/16x16/3", "Ts.0.s")] {
            let mut line = Line::new(cfg, x64);
            assert_eq!(line.step("V.c0000000", ""), "1");
            let client = line.run.ends[1];
            let (pipe, side) = pipe_end(&line.run.p.ctx, client as u32).unwrap();
            // The steps of `read_end` on a thread of its own, one at a time.
            let mut reading = Probe::new(x64, line.run.p.pid);
            let reader = (reading.pid, reading.m.thread);
            assert!(handed::take_blocking(pipe, side, 10, reader).is_none(), "nothing there: it waits");
            cancel::block(&reading.ctx, &reading.m, client as u32);
            let (_tx, rx) = ::std::sync::mpsc::channel();
            let blk = Blk { rx, thread: reader.1, handle: client, call: 'r', result: None };
            assert!(line.run.waits(&blk), "{cfg}: it waits");
            assert!(line.step(write, "").starts_with("1,"));
            assert!(!line.run.waits(&blk), "{cfg}: done by the write");
            assert!(!cancel::cancel(&line.run.p.ctx, None, Some(reader.1)), "{cfg}: done by the write");
            assert!(handed::take_blocking(pipe, side, 10, reader).unwrap().is_ok());
            assert!(!line.run.waits(&blk), "{cfg}: about to return");
            assert!(!cancel::cancel(&line.run.p.ctx, None, Some(reader.1)), "{cfg}: CancelSynchronousIo");
            assert!(!cancel::cancel(&line.run.p.ctx, Some(client as u32), None), "{cfg}: CancelIoEx");
            cancel::unblock(&reading.ctx, &reading.m);
            // Its next read waits, and is cancelled as any.
            assert!(handed::take_blocking(pipe, side, 10, reader).is_none());
            cancel::block(&reading.ctx, &reading.m, client as u32);
            assert!(line.run.waits(&blk), "{cfg}: the next one waits");
            assert!(cancel::cancel(&line.run.p.ctx, None, Some(reader.1)), "{cfg}: the next one is cancelled");
            assert_eq!(reading.blocking('r', client, 10), "0,995,0");
            line.run.finish();
        }
    }
}

/// A thread that ended (TerminateThread) in its blocking read reads no
/// more: what is written after it is the next read's.
#[test]
fn a_read_whose_thread_has_ended_takes_nothing() {
    for x64 in [true, false] {
        let mut line = Line::new("byte/y/o/64x64/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        let end = pipe_end(&line.run.p.ctx, line.run.ends[0] as u32).unwrap();
        let thread = crate::win32::tid::new_thread(line.run.p.pid);
        handed::expect(end.0, end.1, (line.run.p.pid, thread), 10);
        crate::win32::tid::thread_ended(thread);
        assert_eq!(line.step("Tc.10.e", ""), "1,57005,10");
        assert_eq!(line.step("Rs.10.s", ""), "1,57005,10,a10");
        line.run.finish();
    }
}

/// On a pipe end bound to a completion port, the OVERLAPPED of an
/// operation that pended and has no event stays STATUS_PENDING (and
/// GetOverlappedResult without waiting answers ERROR_IO_INCOMPLETE, the
/// count untouched) until its packet is taken (#2611).
#[test]
fn a_pended_operation_on_a_port_bound_pipe_without_an_event_waits_for_its_packet() {
    for x64 in [true, false] {
        // Two reads pend without events; one is cancelled and the other
        // fed by a write: both stay pending until GetQueuedCompletionStatus.
        let mut line = Line::new("byte/o/o/50x60/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("Qs", ""), "1");
        assert_eq!(line.step("Rs.30.n", ""), "0,997,0");
        assert_eq!(line.step("Rs.50.n", ""), "0,997,0");
        assert_eq!(line.step("Y1", ""), "1,0");
        assert_eq!(line.step("Tc.30.e", ""), "1,57005,30");
        assert_eq!(line.step("G0", "0,996,77"), "0,996,77", "x64 {x64}");
        assert_eq!(line.step("G1", ""), "0,996,77", "x64 {x64}");
        assert_eq!(line.step("i0", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("i1", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "0,995,0,s,1", "x64 {x64}");
        assert_eq!(line.step("G1", ""), "0,995,0", "x64 {x64}");
        assert_eq!(line.step("i1", ""), "c0000120,0", "x64 {x64}");
        assert_eq!(line.step("G0", "0,996,77"), "0,996,77", "x64 {x64}: op 0's packet still queued");
        assert_eq!(line.step("K", ""), "1,57005,30,s,0", "x64 {x64}");
        assert_eq!(line.step("G0", "1,0,30,a30"), "1,0,30,a30", "x64 {x64}");
        assert_eq!(line.step("i0", ""), "0,1e", "x64 {x64}");
        assert_eq!(line.step("K", ""), "0,258", "x64 {x64}");
        line.run.finish();

        // ConnectNamedPipe, a write past the quota, a partial message read,
        // a broken end, a disconnect, and a read bound after it pended.
        let mut line = Line::new("msg/o/y/64x64/3", x64);
        assert_eq!(line.step("Qs", ""), "1");
        assert_eq!(line.step("Is.n", ""), "0,997");
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("G0", ""), "0,996,77", "x64 {x64}: connect");
        assert_eq!(line.step("i0", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "1,57005,0,s,0", "x64 {x64}");
        assert_eq!(line.step("G0", ""), "1,0,0", "x64 {x64}");
        assert_eq!(line.step("Ts.99.n", ""), "0,997,0");
        assert_eq!(line.step("Rc.200.s", ""), "1,57005,99,a99");
        assert_eq!(line.step("G1", ""), "0,996,77", "x64 {x64}: write past quota");
        assert_eq!(line.step("i1", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "1,57005,99,s,1", "x64 {x64}");
        assert_eq!(line.step("G1", ""), "1,0,99", "x64 {x64}");
        assert_eq!(line.step("Rs.4.n", ""), "0,997,0");
        assert_eq!(line.step("Tc.10.s", ""), "1,57005,10");
        assert_eq!(line.step("G2", "0,996,77"), "0,996,77", "x64 {x64}: overflow read");
        assert_eq!(line.step("K", ""), "0,234,4,s,2", "x64 {x64}");
        assert_eq!(line.step("G2", "0,234,4,b4"), "0,234,4,b4", "x64 {x64}");
        assert_eq!(line.step("Rs.64.n", ""), "1,57005,6,b6", "x64 {x64}: rest done at once");
        assert_eq!(line.step("G3", "1,0,6,b6"), "1,0,6,b6", "x64 {x64}: done at once writes OVERLAPPED");
        assert_eq!(line.step("K", ""), "1,57005,6,s,3", "x64 {x64}");
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("D", ""), "1,0");
        assert_eq!(line.step("G4", ""), "0,996,77", "x64 {x64}: disconnected");
        assert_eq!(line.step("K", ""), "0,233,0,s,4", "x64 {x64}");
        assert_eq!(line.step("G4", ""), "0,233,0", "x64 {x64}");
        line.run.finish();

        // Bound after the read pended; broken by the other end closing.
        let mut line = Line::new("byte/o/o/64x64/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Qs", ""), "1");
        assert_eq!(line.step("Cc", ""), "1");
        assert_eq!(line.step("G0", ""), "0,996,77", "x64 {x64}: broken");
        assert_eq!(line.step("i0", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "0,109,0,s,0", "x64 {x64}");
        assert_eq!(line.step("G0", ""), "0,109,0", "x64 {x64}");
        line.run.finish();
    }
}

/// With an event, with hEvent's low bit set, or when the operation
/// finishes in the call, a port-bound pipe writes the OVERLAPPED at once;
/// GetQueuedCompletionStatusEx and NtRemoveIoCompletion write a deferred
/// one as they take its packet (#2611).
#[test]
fn pipe_overlapped_writes_at_once_with_an_event_or_when_batch_and_native_calls_take_it() {
    for x64 in [true, false] {
        let ptr = if x64 { 8 } else { 4 };
        let mut line = Line::new("msg/o/y/64x64/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("Qs", ""), "1");
        // Pended with an event: written as the operation ends, before K.
        assert_eq!(line.step("Rs.5.e", ""), "0,997,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G0", "1,0,5,a5"), "1,0,5,a5", "x64 {x64}: has event");
        assert_eq!(line.step("e0", ""), "0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "1,57005,5,s,0", "x64 {x64}");
        // Pended with low bit 1 (no event, no packet): written at end.
        let low_at = line.run.op(line.run.ends[0], 'n');
        line.run.p.m.write_ptr_at(low_at + 2 * ptr + 8, 1).unwrap();
        assert_eq!(line.raw("ReadFile", &[line.run.ends[0], low_at + DATA, 5, OUTS, low_at]), (0, 997));
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G1", "1,0,5,b5"), "1,0,5,b5", "x64 {x64}: low bit 1");
        assert_eq!(line.step("K", ""), "0,258", "x64 {x64}: no packet for low bit 1");
        // Done in the call without an event (write, then message overflow):
        // written in the call.
        assert_eq!(line.step("Ts.5.n", ""), "1,57005,5");
        assert_eq!(line.step("G2", ""), "1,0,5", "x64 {x64}: write done in call");
        assert_eq!(line.step("K", ""), "1,57005,5,s,2", "x64 {x64}");
        assert_eq!(line.step("Rc.5.s", ""), "1,57005,5,c5");
        assert_eq!(line.step("Tc.10.s", ""), "1,57005,10");
        assert_eq!(line.step("Rs.4.n", ""), "0,997,0");
        assert_eq!(line.step("i3", ""), "80000005,4", "x64 {x64}: overflow in call");
        assert_eq!(line.step("K", ""), "0,234,4,s,3", "x64 {x64}");
        assert_eq!(line.step("Rs.64.n", ""), "1,57005,6,d6");
        assert_eq!(line.step("K", ""), "1,57005,6,s,4", "x64 {x64}");

        // A pended read fed before a write done in the call posts first;
        // GetQueuedCompletionStatusEx takes two deferred packets at once.
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Y6", ""), "1,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G5", "0,996,77"), "0,996,77", "x64 {x64}");
        assert_eq!(line.step("G6", ""), "0,996,77", "x64 {x64}");
        let entries = PEEK;
        assert_eq!(line.run.p.call("GetQueuedCompletionStatusEx", &[line.port, entries, 4, OUTS, 0, 0]).0, 1);
        assert_eq!(line.run.p.u32_at(OUTS), 2, "x64 {x64}");
        let stride = 4 * ptr;
        assert_eq!(line.run.p.m.read_ptr_at(entries + 2 * ptr).unwrap() as u32, 0xC000_0120, "x64 {x64}");
        assert_eq!(line.run.p.m.read_ptr_at(entries + stride + 2 * ptr).unwrap(), 0, "x64 {x64}");
        assert_eq!(line.step("G5", "1,0,5,e5"), "1,0,5,e5", "x64 {x64}");
        assert_eq!(line.step("G6", ""), "0,995,0", "x64 {x64}");

        // NtRemoveIoCompletion takes a deferred packet and writes OVERLAPPED.
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G7", "0,996,77"), "0,996,77", "x64 {x64}");
        line.run.p.m.write_bytes(IOSB as u32 + 64, &[0; 8]).unwrap();
        let status = line.run.p.call("NtRemoveIoCompletion", &[line.port, OUTS, OUTS + 8, IOSB, IOSB + 64]).0;
        assert_eq!(status, 0, "x64 {x64}");
        assert_eq!(line.step("G7", "1,0,5,f5"), "1,0,5,f5", "x64 {x64}");
        line.run.finish();

        // A pended read fed before a write done in the call posts first;
        // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS skips only what ends in the call.
        let mut line = Line::new("msg/o/y/64x64/3", x64);
        assert_eq!(line.step("V.c0000000", ""), "1");
        assert_eq!(line.step("Qs", ""), "1");
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("Ts.3.n", ""), "1,57005,3");
        assert_eq!(line.step("G0", "0,996,77"), "0,996,77", "x64 {x64}");
        assert_eq!(line.step("G1", ""), "1,0,3", "x64 {x64}");
        assert_eq!(line.step("K", ""), "1,57005,5,s,0", "x64 {x64}: pended read first");
        assert_eq!(line.step("K", ""), "1,57005,3,s,1", "x64 {x64}: write second");
        assert_eq!(line.step("Rc.3.s", ""), "1,57005,3,b3");
        assert_eq!(line.step("Ms.1", ""), "1");
        assert_eq!(line.step("Ts.5.n", ""), "1,57005,5");
        assert_eq!(line.step("K", ""), "0,258", "x64 {x64}: skipped");
        assert_eq!(line.step("Rc.5.s", ""), "1,57005,5,c5");
        assert_eq!(line.step("Ts.99.n", ""), "0,997,0");
        assert_eq!(line.step("Rc.200.s", ""), "1,57005,99,d99");
        assert_eq!(line.step("G3", ""), "0,996,77", "x64 {x64}: pended write still defers");
        assert_eq!(line.step("i3", ""), "103,0", "x64 {x64}");
        assert_eq!(line.step("K", ""), "1,57005,99,s,3", "x64 {x64}");
        assert_eq!(line.step("G3", ""), "1,0,99", "x64 {x64}");
        assert_eq!(line.step("i3", ""), "0,63", "x64 {x64}");

        // Closing the port drops a deferred packet cleanly.
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G4", "0,996,77"), "0,996,77", "x64 {x64}");
        let port = std::mem::take(&mut line.port);
        assert_eq!(line.run.p.call("CloseHandle", &[port]).0, 1);
        // After the port is closed, a pended read with no event writes its
        // OVERLAPPED when it ends (no port will take a packet).
        assert_eq!(line.step("Rs.5.n", ""), "0,997,0");
        assert_eq!(line.step("Tc.5.s", ""), "1,57005,5");
        assert_eq!(line.step("G5", "1,0,5,f5"), "1,0,5,f5", "x64 {x64}");
        line.run.finish();
    }
}
