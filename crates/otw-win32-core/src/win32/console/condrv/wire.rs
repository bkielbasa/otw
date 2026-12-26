//! The console driver's packets, as its server reads and answers them
//! (#2307): the layouts are the driver's interface, documented in the
//! published Windows Terminal source (`dep/Console/condrv.h` for the
//! control codes, `CD_IO_DESCRIPTOR`, `CD_IO_COMPLETE`, `CD_IO_OPERATION`,
//! `CD_CONNECTION_INFORMATION`; `dep/Console/conmsgl1.h` and `conmsgl2.h`
//! for the messages of the console API). These are OTW's own structures
//! for them; a pointer or handle in one is as wide as its program's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{GuestMemory, GuestMemoryAt};

/// `CTL_CODE(FILE_DEVICE_CONSOLE, function, method, FILE_ANY_ACCESS)`.
const fn code(function: u32, method: u32) -> u32 {
    0x50 << 16 | function << 2 | method
}
const METHOD_OUT_DIRECT: u32 = 2;
const METHOD_NEITHER: u32 = 3;

/// The server's next request, after the answer to its last one, if any.
pub const IOCTL_READ_IO: u32 = code(1, METHOD_OUT_DIRECT);
pub const IOCTL_COMPLETE_IO: u32 = code(2, METHOD_NEITHER);
/// What a request's client sent, and what it is to get.
pub const IOCTL_READ_INPUT: u32 = code(3, METHOD_NEITHER);
pub const IOCTL_WRITE_OUTPUT: u32 = code(4, METHOD_NEITHER);
pub const IOCTL_SET_SERVER_INFORMATION: u32 = code(7, METHOD_NEITHER);
pub const IOCTL_ALLOW_VIA_UIACCESS: u32 = code(12, METHOD_NEITHER);

/// `CD_IO_DESCRIPTOR.Function`.
pub const IO_CONNECT: u32 = 1;
pub const IO_DISCONNECT: u32 = 2;
pub const IO_USER_DEFINED: u32 = 7;

/// The console API's numbers (`CONSOLE_FIRST_API_NUMBER(layer)` and on).
pub const API_SET_MODE: u32 = 0x0100_0002;
pub const API_GET_INPUT: u32 = 0x0100_0004;
pub const API_WRITE: u32 = 0x0100_0006;
pub const API_GET_BUFFER_INFO: u32 = 0x0200_0007;

/// `sizeof(CONSOLE_MSG_HEADER)`: the API's number and its message's size.
pub const HEADER: usize = 8;
/// `sizeof(INPUT_RECORD)`.
pub const RECORD: usize = 20;
/// `sizeof(CONSOLE_SERVER_MSG)`.
pub const SERVER_MSG: usize = 1340;
/// `sizeof(CONSOLE_SCREENBUFFERINFO_MSG)`.
pub const BUFFER_INFO: usize = 92;

fn wide(ptr: u32) -> bool {
    ptr == 8
}

/// `CD_IO_DESCRIPTOR`: what the server is told of a request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Descriptor {
    pub id: u64,
    pub process: u64,
    pub object: u64,
    pub function: u32,
    pub input: u32,
    pub output: u32,
}

impl Descriptor {
    pub const fn size(ptr: u32) -> usize {
        if ptr == 8 { 40 } else { 32 }
    }

    pub fn bytes(&self, ptr: u32) -> Vec<u8> {
        let mut out = self.id.to_le_bytes().to_vec();
        for value in [self.process, self.object] {
            if wide(ptr) {
                out.extend(value.to_le_bytes());
            } else {
                out.extend((value as u32).to_le_bytes());
            }
        }
        for value in [self.function, self.input, self.output, 0] {
            out.extend(value.to_le_bytes());
        }
        out
    }
}

/// `CD_IO_BUFFER_DESCRIPTOR`: bytes of the server's, and where in the
/// request's input or output they belong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buffer {
    pub data: u64,
    pub size: u32,
    pub offset: u32,
}

impl Buffer {
    fn read(memory: &mut dyn GuestMemory, at: u64) -> Option<Self> {
        let ptr = u64::from(memory.ptr_size());
        Some(Self { data: memory.read_ptr_at(at)?, size: memory.read_u32_at(at + ptr)?, offset: memory.read_u32_at(at + ptr + 4)? })
    }
}

/// `CD_IO_COMPLETE`: a request's answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Complete {
    pub id: u64,
    pub status: u32,
    pub information: u64,
    pub write: Buffer,
}

impl Complete {
    pub const fn size(ptr: u32) -> usize {
        if ptr == 8 { 40 } else { 28 }
    }

    pub fn read(memory: &mut dyn GuestMemory, at: u64) -> Option<Self> {
        let ptr = u64::from(memory.ptr_size());
        Some(Self { id: memory.read_u64_at(at)?, status: memory.read_u32_at(at + 8)?, information: memory.read_ptr_at(at + 8 + ptr)?, write: Buffer::read(memory, at + 8 + 2 * ptr)? })
    }
}

/// `CD_IO_OPERATION`: a piece of a request's input to read, or of its
/// output to write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Operation {
    pub id: u64,
    pub buffer: Buffer,
}

impl Operation {
    pub const fn size(ptr: u32) -> usize {
        if ptr == 8 { 24 } else { 20 }
    }

    pub fn read(memory: &mut dyn GuestMemory, at: u64) -> Option<Self> {
        Some(Self { id: memory.read_u64_at(at)?, buffer: Buffer::read(memory, at + 8)? })
    }
}

/// `CD_CONNECTION_INFORMATION`: what the server calls a client it took,
/// and that client's input and output; its later requests name them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    pub process: u64,
    pub input: u64,
    pub output: u64,
}

impl Connection {
    pub const fn size(ptr: u32) -> usize {
        3 * ptr as usize
    }

    pub fn from_bytes(bytes: &[u8], ptr: u32) -> Option<Self> {
        let at = |i: usize| -> Option<u64> {
            let start = i * ptr as usize;
            Some(if wide(ptr) { u64::from_le_bytes(bytes.get(start..start + 8)?.try_into().ok()?) } else { u64::from(u32::from_le_bytes(bytes.get(start..start + 4)?.try_into().ok()?)) })
        };
        Some(Self { process: at(0)?, input: at(1)?, output: at(2)? })
    }
}

/// `CONSOLE_SERVER_MSG`: what a program that connects tells the server of
/// itself. As a program started with no window settings tells it on
/// Windows (`condrv2307.c`): a console program with a visible window in
/// group `group`, `title` its window's and `application` its file's name,
/// the rest zero. (Its folder, which Windows tells too, is left empty.)
pub fn server_msg(group: u32, title: &[u16], application: &[u16]) -> Vec<u8> {
    let mut out = vec![0u8; SERVER_MSG];
    let text = |out: &mut [u8], length_at: usize, room: usize, units: &[u16]| {
        let units = &units[..units.len().min(room - 1)];
        out[length_at..length_at + 2].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
        for (i, unit) in units.iter().enumerate() {
            out[length_at + 2 + 2 * i..length_at + 4 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
    };
    out[28..32].copy_from_slice(&group.to_le_bytes());
    // ConsoleApp, WindowVisible.
    out[32] = 1;
    out[33] = 1;
    text(&mut out, 34, 261, title);
    text(&mut out, 558, 128, application);
    out
}

/// A console API message's input: its number, its body (`CONSOLE_*_MSG`)
/// and what follows it.
pub fn message(api: u32, body: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut out = api.to_le_bytes().to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out.extend(payload);
    out
}

/// `CONSOLE_MODE_MSG`.
pub fn mode_msg(mode: u32) -> Vec<u8> {
    mode.to_le_bytes().to_vec()
}

/// `CONSOLE_WRITECONSOLE_MSG` for UTF-16 text.
pub fn write_msg() -> Vec<u8> {
    vec![0, 0, 0, 0, 1, 0, 0, 0]
}

/// `CONSOLE_GETCONSOLEINPUT_MSG`: records taken out of the input, waited
/// for, their characters UTF-16.
pub fn input_msg() -> Vec<u8> {
    vec![0, 0, 0, 0, 0, 0, 1, 0]
}

/// The window of a `CONSOLE_SCREENBUFFERINFO_MSG`, in cells: its
/// `CurrentWindowSize` (a server that answers 79 x 24 there gives the
/// program a window of columns 0 to 78 and rows 0 to 23, `condrv2307.c`).
pub fn window_of(info: &[u8]) -> Option<(i32, i32)> {
    let at = |i: usize| info.get(i..i + 2).map(|b| i32::from(i16::from_le_bytes([b[0], b[1]])));
    Some((at(14)?, at(16)?)).filter(|&(columns, lines)| columns > 0 && lines > 0)
}
