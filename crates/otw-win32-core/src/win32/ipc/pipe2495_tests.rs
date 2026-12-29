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
