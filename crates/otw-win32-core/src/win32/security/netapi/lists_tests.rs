//! The lists of shares, users and groups against what Windows answered
//! (`testdata/lists2646-windows.txt`), asked by a 32-bit program and by a
//! 64-bit one whose names, buffer pointer and counts are above 4 GiB. Not
//! compared: the length of a group's comment (OTW's words are its own).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::security::sid::Sid;
use crate::win32::security::token::Token;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/lists2646-windows.txt");
/// From this offset on: the buffer pointer, the counts, the resume handle,
/// then the names.
const OUT: u64 = 0;
const READ: u64 = 0x10;
const TOTAL: u64 = 0x18;
const RESUME: u64 = 0x20;
const SERVER: u64 = 0x100;
const NAME: u64 = 0x200;

struct Asker {
    ctx: ApiContext,
    m: Box<dyn GuestMemory>,
    base: u64,
}

impl Asker {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let me = Sid::parse("S-1-5-21-7-8-2646-1001").unwrap();
        ctx.shared.borrow_mut().token = Token::user("Tess", me, false, "C:\\Users\\Tess", false);
        let (m, base): (Box<dyn GuestMemory>, u64) = if x64 { (Box::new(High::new()), 0x8_0000_0000) } else { (Box::new(Sparse::new(4)), 0x2000) };
        Self { ctx, m, base }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.base >> 32 != 0 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut *self.m, "NETAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn text(&mut self, at: u64, text: Option<&str>) -> u64 {
        let Some(text) = text else { return 0 };
        crate::win32::nt6::write_text_at(&mut *self.m, self.base + at, text, true);
        self.base + at
    }

    /// A field that points at a text, as the probe's `str` prints it.
    fn field(&mut self, name: &str, block: u64, size: u32, at: u64) -> (String, String) {
        let p = self.m.read_ptr_at(at).unwrap();
        let text = crate::win32::nt6::read_text_at(&mut *self.m, p, true);
        let place = if (block..block + u64::from(size)).contains(&p) { "in" } else { "out" };
        (format!(" {name}={place}:{}", text.encode_utf16().count()), text)
    }

    /// The group at `block`, as the probe's `group_fields` prints it.
    fn group(&mut self, level: u32, block: u64) -> String {
        let ptr = u64::from(self.m.ptr_size());
        let size = self.ctx.shared.borrow().heap.size_of(block as u32).unwrap();
        let (mut line, name) = self.field("name", block, size, block);
        line = format!(" [0]{line}:{name}");
        if level >= 1 {
            line += &self.field("comment", block, size, block + ptr).0;
        }
        if level == 2 {
            let id = self.m.read_u32_at(block + 2 * ptr).unwrap();
            write!(line, " id={id} attributes={:#x}", self.m.read_u32_at(block + 2 * ptr + 4).unwrap()).unwrap();
        }
        if level == 3 {
            let p = self.m.read_ptr_at(block + 2 * ptr).unwrap();
            let subs = self.m.read_bytes_at(p, 2).unwrap()[1];
            let rid = self.m.read_u32_at(p + 8 + 4 * u64::from(subs - 1)).unwrap();
            write!(line, " subs={subs} rid={rid} attributes={:#x}", self.m.read_u32_at(block + 3 * ptr).unwrap()).unwrap();
        }
        line
    }

    /// The probe's call named by the start of its `line`, printed as the
    /// probe did.
    fn replay(&mut self, line: &str) -> Vec<String> {
        let (head, _) = line.split_once(" st=").unwrap();
        let (function, rest) = head.split_once(' ').unwrap();
        let (label, rest) = rest.split_once(" level=").unwrap();
        let mut words = rest.split_whitespace();
        let level: u32 = words.next().unwrap().parse().unwrap();
        let word = |name: &str| words.clone().find_map(|w| w.strip_prefix(name)).map(str::to_owned);
        let filter = word("filter=0x").map(|f| u64::from_str_radix(&f, 16).unwrap());
        let room = word("room=").map(|r| r.parse::<i32>().unwrap() as u32);
        let server = label.starts_with("\\\\").then_some("\\\\nosuchhost-otw1866");
        let server = self.text(SERVER, server);
        let base = self.base;
        self.m.write_ptr_at(base + OUT, 1).unwrap();
        for at in [READ, TOTAL] {
            self.m.write_u32_at(base + at, 0xDEAD).unwrap();
        }
        self.m.write_u64_at(base + RESUME, 0).unwrap();
        let resume = if line.contains(" resume=") { base + RESUME } else { 0 };
        let status = if function == "NetGroupGetInfo" {
            let name = match label {
                "unknown" => Some("NoSuchGroup1866"),
                "a local group" => Some("Users"),
                "a user" => Some("Tess"),
                "empty" => Some(""),
                "NULL name" => None,
                "none" => Some("none"),
                _ => Some("None"),
            };
            let name = self.text(NAME, name);
            self.call(function, &[server, name, u64::from(level), base + OUT])
        } else {
            let mut args = vec![server, u64::from(level)];
            args.extend(filter);
            args.extend([base + OUT, u64::from(room.unwrap()), base + READ, base + TOTAL, resume]);
            self.call(function, &args)
        };
        let block = self.m.read_ptr_at(base + OUT).unwrap();
        let buffer = match block {
            0 => "NULL",
            1 => "untouched",
            _ => "set",
        };
        let mut out = format!("{head} st={status} buf={buffer}");
        if function != "NetGroupGetInfo" {
            write!(out, " read={} total={}", self.m.read_u32_at(base + READ).unwrap(), self.m.read_u32_at(base + TOTAL).unwrap()).unwrap();
        }
        if resume != 0 {
            write!(out, " resume={}", self.m.read_u32_at(resume).unwrap()).unwrap();
        }
        let mut lines = vec![out];
        if block > 1 {
            lines.push(self.group(level, block));
            assert_eq!(self.call("NetApiBufferFree", &[block]), 0);
        }
        lines
    }

    /// NetUserEnum at level 1: its status, the names and flags that came,
    /// what is left with them, the number to go on by.
    fn users(&mut self, filter: u32, room: u32, resume: u32) -> (u32, Vec<(String, u32)>, u32, u32) {
        let base = self.base;
        self.m.write_u32_at(base + RESUME, resume).unwrap();
        let status = self.call("NetUserEnum", &[0, 1, u64::from(filter), base + OUT, u64::from(room), base + READ, base + TOTAL, base + RESUME]);
        let read = self.m.read_u32_at(base + READ).unwrap();
        let block = self.m.read_ptr_at(base + OUT).unwrap();
        assert_eq!(block == 0, read == 0);
        let ptr = u64::from(self.m.ptr_size());
        // (USER_INFO_1: 32 bytes, 56 in a 64-bit program; the flags after
        // the comment.)
        let (size, flags) = if ptr == 8 { (56, 40) } else { (32, 24) };
        let users = (0..u64::from(read))
            .map(|i| {
                let name = self.m.read_ptr_at(block + i * size).unwrap();
                (crate::win32::nt6::read_text_at(&mut *self.m, name, true), self.m.read_u32_at(block + i * size + flags).unwrap())
            })
            .collect();
        (status, users, self.m.read_u32_at(base + TOTAL).unwrap(), self.m.read_u32_at(base + RESUME).unwrap())
    }
}

/// `line` without the length of a comment.
fn comparable(line: &str) -> String {
    line.replace("comment=in:14", "comment=in:42")
}

#[test]
fn each_call_answers_as_windows_did() {
    let _drive = crate::win32::crt::TestDir::drive("lists2646");
    for x64 in [false, true] {
        let mut asker = Asker::new(x64);
        let mut lines = WINDOWS.lines().filter(|line| !line.starts_with('#')).peekable();
        let mut calls = 0;
        while let Some(line) = lines.next() {
            let mut windows = vec![comparable(line)];
            while let Some(record) = lines.next_if(|line| line.starts_with(' ')) {
                windows.push(comparable(record));
            }
            assert_eq!(asker.replay(line), windows, "64-bit: {x64}");
            calls += 1;
        }
        assert_eq!(calls, 46);
    }
}

#[test]
fn users_come_by_name_all_at_once_or_one_by_one() {
    let _drive = crate::win32::crt::TestDir::drive("users2646");
    for x64 in [false, true] {
        let mut asker = Asker::new(x64);
        let (guest, tess) = (("Guest".to_string(), 0x10263), ("Tess".to_string(), 0x201));
        let both = vec![guest.clone(), tess.clone()];
        // (0x40 and 0x8000 are no filters: as none.)
        for filter in [0, 2, 0x40, 0x8000] {
            assert_eq!(asker.users(filter, u32::MAX, 0), (0, both.clone(), 2, 0), "{filter:#x}");
        }
        assert_eq!(asker.users(2, 8, 0), (0, both, 2, 0), "from 8 bytes on, all of them");
        for room in [0, 1] {
            assert_eq!(asker.users(2, room, 0), (234, vec![guest.clone()], 2, 1));
            assert_eq!(asker.users(2, room, 1), (234, vec![tess.clone()], 1, 2));
            assert_eq!(asker.users(2, room, 2), (0, vec![], 0, 2));
        }
    }
}

#[test]
fn this_computer_goes_by_each_of_its_names() {
    let mut asker = Asker::new(false);
    for server in ["", "localhost", "\\\\localhost", "\\\\127.0.0.1"] {
        let server = asker.text(SERVER, Some(server));
        let base = asker.base;
        assert_eq!(asker.call("NetShareEnum", &[server, 1, base + OUT, 0xFFFF_FFFF, base + READ, base + TOTAL, 0]), 0);
        assert_eq!(asker.call("NetGroupGetInfo", &[server, server, 1, base + OUT]), 2220);
    }
}
