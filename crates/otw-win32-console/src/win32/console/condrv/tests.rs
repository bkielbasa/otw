//! The console driver's device (#2307), against what Windows Server 2025
//! printed (`scripts/windows-oracle/condrv2307.c`, run 51915971390;
//! testdata/condrv2307-windows.txt): a host that is a 32-bit program, and
//! a 64-bit one whose buffers are above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::input::{Key, Record};
use super::client::{close_dead, leave};
use super::super::{child_created, child_in_pseudo_console, events_pending, process_ended, process_starting, STD_HANDLES};
use super::{hpcon, node, wire};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::kobj;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../testdata/condrv2307-windows.txt");

/// Where a 64-bit host's buffers are.
const ABOVE: u64 = 0x8_0000_0000;
const NAME: u64 = 0x1_0100;
const US: u64 = 0x1_0300;
const OA: u64 = 0x1_0400;
const HANDLE: u64 = 0x1_0500;
const IO: u64 = 0x1_0600;
const RECORD: u64 = 0x1_0700;
const IN: u64 = 0x1_1000;
const OUT: u64 = 0x1_2000;
const DATA: u64 = 0x1_4000;
/// What the host calls its client, and the client's input and output.
const NAMES: [u64; 3] = [0x1110, 0x2220, 0x3330];

/// Whether Windows printed `line`.
fn windows_has(line: &str) -> bool {
    WINDOWS.lines().any(|printed| printed.trim() == line)
}

#[track_caller]
fn as_windows(line: String) {
    assert!(windows_has(&line), "Windows did not print: {line}");
}

/// The lines Windows printed for its request `number`, the first without
/// its number.
fn request(number: u32) -> Vec<&'static str> {
    let start = format!("request {number}: ");
    let mut lines = WINDOWS.lines().skip_while(|line| !line.starts_with(&start));
    let first = lines.next().unwrap_or_else(|| panic!("request {number}")).strip_prefix(&start).unwrap();
    core::iter::once(first).chain(lines.take_while(|line| line.starts_with("  ")).map(str::trim)).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" ")
}

/// A process and its memory.
struct Process {
    ctx: ApiContext,
    m: Box<dyn GuestMemory>,
    x64: bool,
    base: u64,
}

impl Process {
    fn new(x64: bool, pid: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
        }
        let m: Box<dyn GuestMemory> = if x64 { Box::new(High::new()) } else { Box::new(Sparse::new(4)) };
        Self { ctx, m, x64, base: if x64 { ABOVE } else { 0 } }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn ptr(&self) -> u64 {
        if self.x64 { 8 } else { 4 }
    }

    fn sys(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.sys("KERNEL32.dll", name, args)
    }

    fn pointers(&self, values: &[u64]) -> Vec<u8> {
        values.iter().flat_map(|&value| if self.x64 { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() }).collect()
    }
}

/// A console's host: the process that opened its server.
struct Host {
    p: Process,
    server: u64,
    reference: u64,
}

/// A request as the host read it.
struct Read {
    d: wire::Descriptor,
    /// What came after the descriptor.
    rest: Vec<u8>,
    information: u64,
}

impl Read {
    /// The probe's line for it.
    fn line(&self, ptr: u64) -> String {
        let after = self.information as usize - wire::Descriptor::size(ptr as u32);
        format!("function {} input {} output {} information {} (the descriptor and {after}) process {:#x} object {:#x}", self.d.function, self.d.input, self.d.output, self.information, self.d.process, self.d.object).replace("object 0x0", "object 0")
    }

    fn api(&self) -> String {
        format!("api {:08x} body {}", u32::from_le_bytes(self.rest[..4].try_into().unwrap()), u32::from_le_bytes(self.rest[4..8].try_into().unwrap()))
    }

    fn body(&self) -> &[u8] {
        let size = u32::from_le_bytes(self.rest[4..8].try_into().unwrap()) as usize;
        &self.rest[8..8 + size]
    }
}

impl Host {
    fn new(x64: bool) -> Self {
        let mut host = Self { p: Process::new(x64, kobj::with(|k| k.new_pid(0, false))), server: 0, reference: 0 };
        // (OBJ_INHERIT: the host program is given the handle.)
        let (status, server) = host.open(0, "\\Device\\ConDrv\\Server", 2);
        assert_eq!(status, 0);
        let (status, reference) = host.open(server, "\\Reference", 0);
        assert_eq!(status, 0);
        host.server = server;
        host.reference = reference;
        host
    }

    fn console(&self) -> u32 {
        node(&self.p.ctx, self.server as u32).expect("the server").console
    }

    /// NtOpenFile of `name` under `root`: the status, the handle.
    fn open(&mut self, root: u64, name: &str, attributes: u32) -> (u32, u64) {
        let (p, b) = (self.p.ptr(), self.p.base);
        let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let m = &mut *self.p.m;
        m.write_bytes_at(b + NAME, &wide).unwrap();
        m.write_bytes_at(b + US, &[0; 16]).unwrap();
        m.write_bytes_at(b + US, &(wide.len() as u16).to_le_bytes()).unwrap();
        m.write_bytes_at(b + US + 2, &(wide.len() as u16).to_le_bytes()).unwrap();
        m.write_ptr_at(b + US + p, b + NAME).unwrap();
        m.write_bytes_at(b + OA, &[0; 48]).unwrap();
        m.write_u32_at(b + OA, 6 * p as u32).unwrap();
        m.write_ptr_at(b + OA + p, root).unwrap();
        m.write_ptr_at(b + OA + 2 * p, b + US).unwrap();
        m.write_u32_at(b + OA + 3 * p, attributes).unwrap();
        m.write_ptr_at(b + HANDLE, 0).unwrap();
        let status = self.p.sys("ntdll.dll", "NtOpenFile", &[b + HANDLE, 0x1000_0000, b + OA, b + IO, 7, 0]) as u32;
        (status, self.p.m.read_ptr_at(b + HANDLE).unwrap())
    }

    /// NtDeviceIoControlFile: the status, and the block's count.
    fn control(&mut self, handle: u64, code: u32, input: &[u8], room: u32) -> (u32, u64) {
        let b = self.p.base;
        if !input.is_empty() {
            self.p.m.write_bytes_at(b + IN, input).unwrap();
        }
        self.p.m.write_bytes_at(b + IO, &[0; 16]).unwrap();
        let args = [handle, 0, 0, 0, b + IO, u64::from(code), if input.is_empty() { 0 } else { b + IN }, input.len() as u64, if room == 0 { 0 } else { b + OUT }, u64::from(room)];
        let status = self.p.sys("ntdll.dll", "NtDeviceIoControlFile", &args) as u32;
        (status, self.p.m.read_ptr_at(b + IO + self.p.ptr()).unwrap())
    }

    /// A CD_IO_COMPLETE that writes `body` back.
    fn completion(&mut self, id: u64, status: u32, information: u64, body: &[u8]) -> Vec<u8> {
        let b = self.p.base;
        if !body.is_empty() {
            self.p.m.write_bytes_at(b + DATA, body).unwrap();
        }
        let mut out = id.to_le_bytes().to_vec();
        out.extend(self.p.pointers(&[u64::from(status), information, b + DATA]));
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out
    }

    /// A CD_IO_OPERATION on the bytes at DATA.
    fn operation(&self, id: u64, size: u32, offset: u32) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend(self.p.pointers(&[self.p.base + DATA]));
        out.extend(size.to_le_bytes());
        out.extend(offset.to_le_bytes());
        out
    }

    fn read_input(&mut self, id: u64, offset: u32, size: u32) -> (u32, Vec<u8>) {
        let b = self.p.base;
        self.p.m.write_bytes_at(b + DATA, &vec![0xCC; size.max(1) as usize]).unwrap();
        let operation = self.operation(id, size, offset);
        let (status, _) = self.control(self.server, wire::IOCTL_READ_INPUT, &operation, 0);
        (status, self.p.m.read_bytes_at(b + DATA, size as usize).unwrap())
    }

    fn write_output(&mut self, id: u64, offset: u32, bytes: &[u8]) -> u32 {
        self.p.m.write_bytes_at(self.p.base + DATA, bytes).unwrap();
        let operation = self.operation(id, bytes.len() as u32, offset);
        self.control(self.server, wire::IOCTL_WRITE_OUTPUT, &operation, 0).0
    }

    fn complete(&mut self, id: u64, status: u32, information: u64, body: &[u8]) -> u32 {
        let completion = self.completion(id, status, information, body);
        self.control(self.server, wire::IOCTL_COMPLETE_IO, &completion, 0).0
    }

    /// IOCTL_CONDRV_READ_IO, with the answer to the request before.
    fn read_io(&mut self, answer: Option<(u64, u32, u64, &[u8])>) -> Read {
        let input = answer.map(|(id, status, information, body)| self.completion(id, status, information, body)).unwrap_or_default();
        let (status, information) = self.control(self.server, wire::IOCTL_READ_IO, &input, 2088);
        assert_eq!(status, 0);
        let bytes = self.p.m.read_bytes_at(self.p.base + OUT, information as usize).unwrap();
        let p = self.p.ptr() as usize;
        let pointer = |at: usize| if p == 8 { u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) } else { u64::from(u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())) };
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let d = wire::Descriptor { id: u64::from_le_bytes(bytes[..8].try_into().unwrap()), process: pointer(8), object: pointer(8 + p), function: word(8 + 2 * p), input: word(12 + 2 * p), output: word(16 + 2 * p) };
        Read { d, rest: bytes[wire::Descriptor::size(p as u32)..].to_vec(), information }
    }

    /// A program started in the console as node-pty starts a shell: with
    /// PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE naming conpty.dll's record of a
    /// signal pipe, the reference and the host's process. Its start
    /// waits for the host, so it is another thread's.
    fn start(&mut self, title: &'static str) -> (u32, ::std::thread::JoinHandle<()>) {
        let (p, b) = (self.p.ptr(), self.p.base);
        self.p.m.write_ptr_at(b + RECORD, 0x44).unwrap();
        self.p.m.write_ptr_at(b + RECORD + p, self.reference).unwrap();
        self.p.m.write_ptr_at(b + RECORD + 2 * p, 0x48).unwrap();
        let console = hpcon(&self.p.ctx, &mut *self.p.m, b + RECORD).expect("the record's console");
        assert_eq!(console, 0x7C00_0000 | u64::from(self.console()));
        let parent = self.p.pid();
        let child = kobj::with(|k| k.new_pid(parent, false));
        child_created(parent, child, 0x8_0400, false, None);
        child_in_pseudo_console(child, console);
        let thread = ::std::thread::spawn(move || {
            let program = ApiContext::default();
            program.shared.borrow_mut().pid = child;
            process_starting(&program, true, title);
        });
        (child, thread)
    }

    /// The host takes the program in: it answers the connect, the two
    /// modes and the window's size (80 x 25), after which the program
    /// starts. The read of input left under way.
    fn take_in(&mut self, connect: Read, thread: ::std::thread::JoinHandle<()>) -> Read {
        let names = self.p.pointers(&NAMES);
        assert_eq!(self.complete(connect.d.id, 0, names.len() as u64, &names), 0);
        let output_mode = self.read_io(None);
        let body = output_mode.body().to_vec();
        let input_mode = self.read_io(Some((output_mode.d.id, 0, 0, &body)));
        let body = input_mode.body().to_vec();
        let window = self.read_io(Some((input_mode.d.id, 0, 0, &body)));
        let mut info = [0u8; wire::BUFFER_INFO];
        for (at, value) in [(0, 80u16), (2, 25), (14, 80), (16, 25)] {
            info[at..at + 2].copy_from_slice(&value.to_le_bytes());
        }
        let input = self.read_io(Some((window.d.id, 0, 0, &info)));
        thread.join().unwrap();
        input
    }

    /// The same from the start: the program's id, the read of input.
    fn started(&mut self) -> (u32, Read) {
        let (child, thread) = self.start("C:\\bin\\prog.exe");
        let connect = self.read_io(None);
        let input = self.take_in(connect, thread);
        // (Its first words: the screen cleared, the title.)
        let first = self.read_io(None);
        assert_eq!(first.api(), "api 01000006 body 8");
        (child, self.read_io_answering(&first, input))
    }

    /// The text request `text` answered; `input` is still under way.
    fn read_io_answering(&mut self, text: &Read, input: Read) -> Read {
        assert_eq!(self.complete(text.d.id, 0, 0, text.body()), 0);
        input
    }

    /// The UTF-16 text of the next request, which is console text; it is
    /// answered.
    fn text(&mut self) -> String {
        let read = self.read_io(None);
        assert_eq!(read.api(), "api 01000006 body 8");
        let (status, bytes) = self.read_input(read.d.id, 16, read.d.input - 16);
        assert_eq!(status, 0);
        assert_eq!(self.complete(read.d.id, 0, 0, read.body()), 0);
        String::from_utf16(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap()
    }
}

fn size_of(console: u32) -> (i32, i32) {
    super::super::with(|s| s.consoles[&console].screen().size())
}

fn key(vk: u8, ch: u8, down: bool, state: u32) -> [u8; 20] {
    Record::Key(Key { down, repeat: 1, vk: u16::from(vk), scan: 0, ch: u16::from(ch), state }).to_bytes(|unit| unit)
}

#[test]
fn the_packets_are_as_wide_as_their_program() {
    assert_eq!([wire::IOCTL_READ_IO, wire::IOCTL_COMPLETE_IO, wire::IOCTL_READ_INPUT, wire::IOCTL_WRITE_OUTPUT], [0x50_0006, 0x50_000B, 0x50_000F, 0x50_0013]);
    assert_eq!([wire::IOCTL_SET_SERVER_INFORMATION, wire::IOCTL_ALLOW_VIA_UIACCESS], [0x50_001F, 0x50_0033]);
    let d = wire::Descriptor { id: 0x1_0000_0002, process: 0x1110, object: 0x2220, function: 7, input: 12, output: 4 };
    assert_eq!(hex(&d.bytes(4)), "02 00 00 00 01 00 00 00 10 11 00 00 20 22 00 00 07 00 00 00 0c 00 00 00 04 00 00 00 00 00 00 00");
    assert_eq!(hex(&d.bytes(8)), "02 00 00 00 01 00 00 00 10 11 00 00 00 00 00 00 20 22 00 00 00 00 00 00 07 00 00 00 0c 00 00 00 04 00 00 00 00 00 00 00");
    assert_eq!((wire::Descriptor::size(4), wire::Complete::size(4), wire::Operation::size(4), wire::Connection::size(4)), (32, 28, 20, 12));
    assert_eq!((wire::Descriptor::size(8), wire::Complete::size(8), wire::Operation::size(8), wire::Connection::size(8)), (40, 40, 24, 24));
    // What Windows' own client sends for the calls OTW makes of the
    // server: WriteConsoleW (request 8), SetConsoleMode (12),
    // ReadConsoleInputW (13) and GetConsoleScreenBufferInfo (11).
    let api = |message: &[u8]| format!("api {:08x} body {}", u32::from_le_bytes(message[..4].try_into().unwrap()), u32::from_le_bytes(message[4..8].try_into().unwrap()));
    let text = wire::message(wire::API_WRITE, &wire::write_msg(), &[0x77, 0, 0x69, 0, 0x64, 0, 0x65, 0]);
    assert_eq!([api(&text), format!("body: {}", hex(&text[8..16]))], request(8)[1..3]);
    assert_eq!(text.len(), 24);
    let mode = wire::message(wire::API_SET_MODE, &wire::mode_msg(0x1f0), &[]);
    assert_eq!([api(&mode), format!("body: {}", hex(&mode[8..]))], request(12)[1..3]);
    let input = wire::message(wire::API_GET_INPUT, &wire::input_msg(), &[]);
    assert_eq!([api(&input), format!("body: {}", hex(&input[8..]))], request(13)[1..3]);
    let info = wire::message(wire::API_GET_BUFFER_INFO, &[0; wire::BUFFER_INFO], &[]);
    assert_eq!([api(&info), format!("body: {}", hex(&info[8..48]))], request(11)[1..3]);
    assert_eq!(info.len(), 100);
    // (A server that answers 79 x 24 gives its program columns 0 to 78.)
    let mut answer = [0u8; wire::BUFFER_INFO];
    answer[14] = 79;
    answer[16] = 24;
    assert_eq!(wire::window_of(&answer), Some((79, 24)));
    assert!(windows_has("GetConsoleScreenBufferInfo: 1 size 80x25 window 0,0-78,23 largest 80x25 attributes 0x7"));
}

#[test]
fn the_server_and_a_reference_open_by_name() {
    for x64 in [false, true] {
        let mut host = Host::new(x64);
        let (server, reference) = (host.server, host.reference);
        as_windows(format!("open \\Device\\ConDrv\\Server: {:08x} file type {}", 0, host.p.k32("GetFileType", &[server])));
        as_windows(format!("open \\Reference under the server: {:08x} file type {}", 0, host.p.k32("GetFileType", &[reference])));
        // What OpenConsole.exe asks of the server handle it is given
        // before it serves it (FileFsDeviceInformation): the console's
        // device.
        for (which, handle) in [("server", server), ("reference", reference)] {
            let b = host.p.base;
            host.p.m.write_bytes_at(b + OUT, &[0xCC; 8]).unwrap();
            let status = host.p.sys("ntdll.dll", "NtQueryVolumeInformationFile", &[handle, b + IO, b + OUT, 8, 4]) as u32;
            let (device, characteristics) = (host.p.m.read_u32_at(b + OUT).unwrap(), host.p.m.read_u32_at(b + OUT + 4).unwrap());
            as_windows(format!("the {which}'s device: {status:08x} type {device:#x} characteristics {characteristics:#x}"));
        }
        as_windows(format!("open \\Reference under the reference: {:08x}", host.open(reference, "\\Reference", 0).0));
        as_windows(format!("open \\Other under the server: {:08x}", host.open(server, "\\Other", 0).0));
        // The server's handle is inherited when asked (the host program
        // gets it so), the reference's not. Each open of the server is
        // another console's.
        let me = host.p.pid();
        assert_eq!(kobj::with(|k| k.inheritable(me)).into_iter().collect::<Vec<_>>(), [server as u32]);
        let (status, other) = host.open(0, "\\Device\\ConDrv\\Server", 0);
        assert_eq!(status, 0);
        assert_ne!(node(&host.p.ctx, other as u32).unwrap().console, host.console(), "a console of its own");
        // Each is a handle like another: closed, it is none.
        assert_eq!(host.p.k32("CloseHandle", &[reference]), 1);
        assert!(node(&host.p.ctx, reference as u32).is_none(), "x64 {x64}");
    }
}

#[test]
fn requests_that_are_wrong_are_answered_as_on_windows() {
    for x64 in [false, true] {
        let mut host = Host::new(x64);
        let (server, reference) = (host.server, host.reference);
        let event = host.p.pointers(&[0x80]);
        as_windows(format!("SET_SERVER_INFORMATION: {:08x}", host.control(server, wire::IOCTL_SET_SERVER_INFORMATION, &event, 0).0));
        as_windows(format!("SET_SERVER_INFORMATION again: {:08x}", host.control(server, wire::IOCTL_SET_SERVER_INFORMATION, &event, 0).0));
        as_windows(format!("ALLOW_VIA_UIACCESS: {:08x}", host.control(server, wire::IOCTL_ALLOW_VIA_UIACCESS, &[], 0).0));
        as_windows(format!("READ_IO with room for 8 bytes and no request: {:08x}", host.control(server, wire::IOCTL_READ_IO, &[], 8).0));

        let (_, thread) = host.start("C:\\bin\\prog.exe");
        let connect = host.read_io(None);
        let (id, other) = (connect.d.id, connect.d.id + 1000);
        let (input, output) = (connect.d.input, connect.d.output);
        as_windows(format!("READ_INPUT of another identifier: {:08x}", host.read_input(other, 0, 4).0));
        as_windows(format!("READ_INPUT past the input: {:08x}", host.read_input(id, input, 4).0));
        let (status, bytes) = host.read_input(id, input - 2, 4);
        as_windows(format!("READ_INPUT of the last bytes and more: {status:08x}"));
        assert_eq!(bytes, [0, 0, 0xCC, 0xCC], "what there is of it");
        as_windows(format!("READ_INPUT of nothing: {:08x}", host.read_input(id, 0, 0).0));
        as_windows(format!("WRITE_OUTPUT of another identifier: {:08x}", host.write_output(other, 0, &[1; 4])));
        as_windows(format!("WRITE_OUTPUT past the output: {:08x}", host.write_output(id, output, &[1; 4])));
        as_windows(format!("WRITE_OUTPUT of the last bytes and more: {:08x}", host.write_output(id, output - 2, &[1; 4])));
        as_windows(format!("COMPLETE_IO of another identifier: {:08x}", host.complete(other, 0, 0, &[])));
        as_windows(format!("COMPLETE_IO too short: {:08x}", host.control(server, wire::IOCTL_COMPLETE_IO, &[0; 8], 0).0));
        as_windows(format!("READ_INPUT too short: {:08x}", host.control(server, wire::IOCTL_READ_INPUT, &[0; 8], 0).0));
        as_windows(format!("an unknown request: {:08x}", host.control(server, 0x50_00A3, &[], 0).0));
        let (status, information) = host.control(server, 0x50_0023, &[], 4);
        as_windows(format!("GET_SERVER_PID of the server: {status:08x} information {information}"));
        let operation = host.operation(id, 4, 0);
        as_windows(format!("READ_INPUT of the reference: {:08x}", host.control(reference, wire::IOCTL_READ_INPUT, &operation, 0).0));
        as_windows(format!("ALLOW_VIA_UIACCESS of the reference: {:08x}", host.control(reference, wire::IOCTL_ALLOW_VIA_UIACCESS, &[], 0).0));
        // Answered once.
        let names = host.p.pointers(&NAMES);
        as_windows(format!("COMPLETE_IO: {:08x}", host.complete(id, 0, names.len() as u64, &names)));
        as_windows(format!("COMPLETE_IO again: {:08x}", host.complete(id, 0, names.len() as u64, &names)));
        // (The rest of the program's start, to let it go.)
        let output_mode = host.read_io(None);
        let input_mode = host.read_io(Some((output_mode.d.id, 0, 0, &[])));
        let window = host.read_io(Some((input_mode.d.id, 0, 0, &[])));
        host.read_io(Some((window.d.id, 0xC000_0001, 0, &[])));
        thread.join().unwrap();
    }
}

#[test]
fn device_io_control_is_the_same_request() {
    for x64 in [false, true] {
        let mut host = Host::new(x64);
        let b = host.p.base;
        let event = host.p.pointers(&[0x80]);
        host.p.m.write_bytes_at(b + IN, &event).unwrap();
        host.p.m.write_u32_at(b + IO, 0xCCCC).unwrap();
        let args = [host.server, u64::from(wire::IOCTL_SET_SERVER_INFORMATION), b + IN, event.len() as u64, 0, 0, b + IO, 0];
        assert_eq!(host.p.k32("DeviceIoControl", &args), 1);
        assert_eq!(host.p.m.read_u32_at(b + IO), Some(0), "bytes returned");
        assert_eq!(host.p.k32("DeviceIoControl", &args), 0);
        assert_eq!(host.p.ctx.shared.borrow().last_error, crate::win32::nt::dos_error(0xC000_0184));
        // A request read through it: the descriptor and what came with it.
        let (child, thread) = host.start("C:\\bin\\prog.exe");
        let args = [host.server, u64::from(wire::IOCTL_READ_IO), 0, 0, b + OUT, 2088, b + IO, 0];
        assert_eq!(host.p.k32("DeviceIoControl", &args), 1);
        let returned = host.p.m.read_u32_at(b + IO).unwrap();
        assert_eq!(returned as usize, wire::Descriptor::size(host.p.ptr() as u32) + wire::SERVER_MSG);
        let bytes = host.p.m.read_bytes_at(b + OUT, 16 + 2 * host.p.ptr() as usize).unwrap();
        assert_eq!(bytes[8..12], child.to_le_bytes(), "the program's id");
        let id = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        // Refused, the program starts with a console that says nothing.
        assert_eq!(host.complete(id, 0xC000_0001, 0, &[]), 0);
        thread.join().unwrap();
        assert!(super::write(host.console(), "unseen"));
        assert_eq!(super::with(host.console(), |d| (d.stage, d.queue.len(), d.read.len())), Some((super::Stage::Over, 0, 0)));
    }
}

#[test]
fn a_program_started_in_it_connects_and_starts_once_the_host_answered() {
    for x64 in [false, true] {
        let mut host = Host::new(x64);
        let ptr = host.p.ptr();
        let console = host.console();
        let (child, thread) = host.start("C:\\bin\\prog.exe");
        // The connect: the program's id, and what it tells of itself after
        // the descriptor, whole.
        let connect = host.read_io(None);
        assert_eq!((connect.d.function, connect.d.input, connect.d.process), (wire::IO_CONNECT, 1340, u64::from(child)));
        assert_eq!((u64::from(connect.d.output), connect.information), (3 * ptr, wire::Descriptor::size(ptr as u32) as u64 + 1340));
        if x64 {
            // (Windows tells the program's thread too; OTW's is 0.)
            let line = connect.line(ptr);
            assert!(request(1)[0].starts_with(line.split(" process ").next().unwrap()), "{line}");
        }
        let (status, told) = host.read_input(connect.d.id, 0, 1340);
        assert_eq!(status, 0);
        assert_eq!(told, connect.rest);
        // As Windows' own client tells it, but the flags of the program's
        // STARTUPINFO (byte 9) and the group, which is the program's own.
        let windows = request(1)[3].strip_prefix("its first 36 bytes: ").unwrap();
        let mut first = told[..36].to_vec();
        first[9] = 1;
        first[28..32].copy_from_slice(&[0x48, 0x03, 0, 0]);
        first[34] = 100;
        assert_eq!(hex(&first), windows);
        assert_eq!(told[28..32], child.to_le_bytes());
        let text = |at: usize| String::from_utf16(&told[at + 2..at + 2 + usize::from(u16::from_le_bytes([told[at], told[at + 1]]))].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).unwrap();
        assert_eq!((text(34), text(558), text(816)), ("C:\\bin\\prog.exe".to_string(), "prog.exe".to_string(), String::new()));
        assert_eq!(super::with(console, |d| d.ready), Some(false));

        let names = host.p.pointers(&NAMES);
        assert_eq!(host.complete(connect.d.id, 0, names.len() as u64, &names), 0);
        // Its modes: the output's takes text and sequences, the input's
        // is the console's without what the console does itself.
        let output_mode = host.read_io(None);
        assert_eq!((output_mode.api(), hex(output_mode.body()), output_mode.d.object), ("api 01000002 body 4".to_string(), "0f 00 00 00".to_string(), NAMES[2]));
        let input_mode = host.read_io(Some((output_mode.d.id, 0, 0, &[])));
        if x64 {
            assert_eq!([input_mode.line(ptr), input_mode.api()], request(12)[..2]);
        }
        // (0xF7, the mode a console of OTW's starts with, without its 7.)
        assert_eq!((input_mode.d.process, input_mode.d.object, hex(input_mode.body())), (NAMES[0], NAMES[1], "f0 00 00 00".to_string()));
        // The window's size, then the read of input records.
        let window = host.read_io(Some((input_mode.d.id, 0, 0, &[])));
        if x64 {
            assert_eq!([window.line(ptr), window.api()], request(11)[..2]);
        }
        assert_eq!(size_of(console), (super::super::DEFAULT_COLUMNS, super::super::DEFAULT_LINES));
        let mut info = [0u8; wire::BUFFER_INFO];
        info[14] = 100;
        info[16] = 40;
        let input = host.read_io(Some((window.d.id, 0, 0, &info)));
        assert_eq!((input.api(), format!("body: {}", hex(input.body())), input.d.object), (request(13)[1].to_string(), request(13)[2].to_string(), NAMES[1]));
        assert_eq!(input.d.output, 8 + 64 * 20);
        // Now the program starts, in a buffer as large as that window,
        // with no size event; its first words go to the host as text.
        thread.join().unwrap();
        assert_eq!(size_of(console), (100, 40));
        assert!(super::super::with(|s| s.consoles[&console].input.is_empty()));
        assert_eq!(host.text(), "\x1b[2J\x1b[m\x1b[H\x1b]0;C:\\bin\\prog.exe\x07\x1b[?25h");
        // A second program in it connects no more.
        let (_, second) = host.start("C:\\bin\\other.exe");
        second.join().unwrap();
        assert_eq!(super::with(console, |d| d.queue.len()), Some(0));
    }
}

#[test]
fn what_programs_write_goes_to_the_host_and_what_it_reads_is_typed() {
    for x64 in [false, true] {
        let mut host = Host::new(x64);
        let console = host.console();
        let (child, input) = host.started();
        let mut program = Process::new(x64, child);
        let b = program.base;
        let out = u64::from(STD_HANDLES[1]);
        let wide: Vec<u8> = "dir\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        program.m.write_bytes_at(b + DATA, &wide).unwrap();
        assert_eq!(program.k32("WriteConsoleW", &[out, b + DATA, 5, b + IO, 0]), 1);
        assert_eq!(program.m.read_u32_at(b + IO), Some(5));
        assert_eq!(host.text(), "dir\r\n");

        // Keys the host read from its terminal: an x.
        let mut records = key(b'X', b'x', true, 0).to_vec();
        records.extend(key(b'X', b'x', false, 0));
        assert_eq!(host.write_output(input.d.id, 8, &records), 0);
        let again = host.read_io(Some((input.d.id, 0, records.len() as u64, &[2, 0, 0, 0, 0, 0, 1, 0])));
        assert_eq!((again.api(), again.d.object), ("api 01000004 body 8".to_string(), NAMES[1]), "the next read of input");
        let typed = super::super::with(|s| s.consoles[&console].input.iter().copied().collect::<Vec<_>>());
        assert_eq!(typed.len(), 2);
        assert!(matches!(typed[0], Record::Key(Key { down: true, ch: 0x78, .. })));

        // A new size of the terminal: the buffer's, and a size record;
        // the screen drawn again goes to the host.
        let size = Record::Size(120, 50).to_bytes(|unit| unit);
        assert_eq!(host.write_output(again.d.id, 8, &size), 0);
        let third = host.read_io(Some((again.d.id, 0, 20, &[1, 0, 0, 0, 0, 0, 1, 0])));
        assert_eq!(size_of(console), (120, 50));
        assert_eq!(super::super::with(|s| s.consoles[&console].input.back().copied()), Some(Record::Size(120, 50)));
        // (The redraw came before the next read of input was asked.)
        assert_eq!(third.api(), "api 01000006 body 8");
        assert_eq!(host.complete(third.d.id, 0, 0, third.body()), 0);
        let input = host.read_io(None);
        assert_eq!(input.api(), "api 01000004 body 8");

        // The console's input mode, when a program changes it: told
        // without the bits OTW's console acts on itself.
        let inp = u64::from(STD_HANDLES[0]);
        assert_eq!(program.k32("SetConsoleMode", &[inp, 0x1f7]), 1);
        let mode = host.read_io(None);
        assert_eq!((mode.api(), hex(mode.body()), mode.d.object), ("api 01000002 body 4".to_string(), "f0 01 00 00".to_string(), NAMES[1]));
        assert_eq!(format!("body: {}", hex(mode.body())), request(12)[2], "as Windows' client tells that mode");
        assert_eq!(host.complete(mode.d.id, 0, 0, mode.body()), 0);
        assert_eq!(program.k32("SetConsoleMode", &[inp, 0x1f7]), 1);
        assert_eq!(super::with(console, |d| d.queue.len()), Some(0), "told once");

        // Ctrl+C is the programs' event and no record.
        let before = super::super::with(|s| s.consoles[&console].input.len());
        assert!(!events_pending(&program.ctx));
        assert_eq!(host.write_output(input.d.id, 8, &key(b'C', 3, true, 8)), 0);
        let input = host.read_io(Some((input.d.id, 0, 20, &[1, 0, 0, 0, 0, 0, 1, 0])));
        assert!(events_pending(&program.ctx));
        assert_eq!(super::super::with(|s| s.consoles[&console].input.len()), before);

        // A read of input that failed asks no more.
        assert_eq!(host.complete(input.d.id, 0xC000_0001, 0, &[]), 0);
        assert_eq!(super::with(console, |d| (d.queue.len(), d.read.len())), Some((0, 0)));
    }
}

/// Processes end each under a lock of its own, so two may look for a gone
/// host's console at once (#2524): whichever returns, the console is
/// closed, and its programs are told once.
#[test]
fn a_gone_host_has_its_console_closed_when_any_process_end_returns() {
    let mut host = Host::new(false);
    let console = host.console();
    let (child, _input) = host.started();
    let me = host.p.pid();
    kobj::with(|k| k.close_all(me));
    let closed = || super::super::with(|s| s.consoles[&console].closed && s.consoles[&console].pseudo.is_none());
    // Another process's end has found it when the host's comes. (Another
    // test's may have closed it before either.)
    close_dead(|dead| {
        if dead == console {
            process_ended(me);
            assert!(closed());
        }
    });
    assert!(closed());
    assert_eq!(super::super::with(|s| s.processes[&child].events.len()), 1, "told once");
}

/// A program that starts after another process's end saw the console
/// without one is not disconnected (#2524).
#[test]
fn a_program_starting_as_another_process_ends_stays_connected() {
    let mut host = Host::new(false);
    let console = host.console();
    let mut starting = None;
    let asked = leave(console, || {
        let (_, thread) = host.start("C:\\bin\\prog.exe");
        // (Read, so the program has asked to connect.)
        starting = Some((host.read_io(None), thread));
    });
    assert!(!asked);
    let (connect, thread) = starting.expect("the program started");
    host.take_in(connect, thread);
    assert_eq!(host.read_io(None).d.function, wire::IO_USER_DEFINED, "its first words, no disconnect");
}

#[test]
fn the_last_program_gone_disconnects_and_the_host_gone_closes_the_console() {
    for x64 in [false, true] {
        // The program ends: the host is told, as Windows tells it.
        let mut host = Host::new(x64);
        let console = host.console();
        let (child, _input) = host.started();
        process_ended(child);
        let gone = host.read_io(None);
        if x64 {
            assert_eq!(gone.line(8), request(16)[0]);
        }
        assert_eq!((gone.d.function, gone.d.process, gone.d.input, gone.d.output), (wire::IO_DISCONNECT, NAMES[0], 0, 0));
        assert_eq!(host.complete(gone.d.id, 0, 0, &[]), 0);
        assert_eq!(super::with(console, |d| d.stage), Some(super::Stage::Over));
        assert!(super::write(console, "to no one"));
        assert_eq!(super::with(console, |d| d.queue.len()), Some(0));
        // With no program and no reference left (node-pty lets
        // conpty.dll's go once the shell runs), the server's next read
        // fails, which ends the host; a reference may be opened again, and
        // a program started through it connects anew.
        let server = host.server;
        assert_eq!(host.p.k32("CloseHandle", &[host.reference]), 1);
        let (status, information) = host.control(server, wire::IOCTL_READ_IO, &[], 2088);
        as_windows(format!("READ_IO with the program gone and no reference: status {status:08x} information {information}"));
        let (status, information) = host.control(server, wire::IOCTL_READ_IO, &[], 2088);
        as_windows(format!("READ_IO again: status {status:08x} information {information}"));
        let (status, reference) = host.open(server, "\\Reference", 0);
        as_windows(format!("open \\Reference under the server then: {status:08x}"));
        host.reference = reference;
        let (again, thread) = host.start("C:\\bin\\next.exe");
        let connect = host.read_io(None);
        assert_eq!((connect.d.function, connect.d.process), (wire::IO_CONNECT, u64::from(again)));
        host.take_in(connect, thread);

        // The host ends with a program in the console: the program is
        // told to close, and the console is served no more.
        let mut host = Host::new(x64);
        let console = host.console();
        let (child, _input) = host.started();
        let program = Process::new(x64, child);
        let me = host.p.pid();
        kobj::with(|k| k.close_all(me));
        process_ended(me);
        assert!(super::with(console, |_| ()).is_none());
        assert!(super::super::with(|s| s.consoles[&console].closed && s.consoles[&console].pseudo.is_none()));
        assert!(events_pending(&program.ctx));

        // A host gone before its program started: the program starts.
        let mut host = Host::new(x64);
        let (_, thread) = host.start("C:\\bin\\prog.exe");
        let me = host.p.pid();
        kobj::with(|k| k.close_all(me));
        process_ended(me);
        thread.join().unwrap();
    }
}
