//! `fread`'s own code over the buffer a `FILE` shows (#2987), run on the
//! x86 interpreter beside the same calls made of a second stream on the
//! same file: every answer, byte and position must be the same.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{on_drive, Sparse};
use super::window;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::placed;
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Seg};
use crate::win32::{msvcrt, ApiContext, GuestMemory};

const CODE: u32 = 0x3_0000;
const HLT: u32 = 0x3_0200;
const STACK: u32 = 0x3_3000;
const NAME: u32 = 0x200;
const MODE: u32 = 0x300;
const IN: u32 = 0x400;
const OUT: u32 = 0x1_0000;
const OTHER: u32 = 0x2_0000;

/// A 32-bit process's memory, and the thread that calls.
struct Process {
    bytes: Sparse,
    thread: u32,
}

impl GuestMemory for Process {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn thread_teb(&self, id: u32) -> Option<u64> {
        Some(u64::from(teb(id)))
    }
}

/// Thread `id`'s information block.
fn teb(id: u32) -> u32 {
    0x4_0000 + id * 0x1000
}

struct Guest<'a>(&'a mut Process);

impl Memory for Guest<'_> {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let bytes = self.0.read_bytes(address as u32, buf.len()).ok_or(Fault { address, access: Access::Read })?;
        buf.copy_from_slice(&bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        self.0.write_bytes(address as u32, data).ok_or(Fault { address, access: Access::Write })
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        self.read(address, buf).map(|()| buf.len()).map_err(|_| Fault { address, access: Access::Execute })
    }
}

struct Program {
    ctx: ApiContext,
    m: Process,
    /// `fread`s the code served without the call.
    served: usize,
}

impl Program {
    fn new(drive: &str, text: &[u8]) -> Self {
        let (ctx, bytes) = on_drive(drive);
        let m = Process { bytes, thread: 1 };
        let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
        for name in ["DATA.BIN", "TWIN.BIN"] {
            std::fs::write(root.join(name), text).unwrap();
        }
        Self { ctx, m, served: 0 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        msvcrt::call(&self.ctx, &mut self.m, &import, args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn open(&mut self, name: &[u8], mode: &[u8]) -> u32 {
        self.m.write_bytes(NAME, name).unwrap();
        self.m.write_bytes(MODE, mode).unwrap();
        let file = self.call("fopen", &[NAME, MODE]);
        assert_ne!(file, 0);
        file
    }

    /// `fread` as the import makes it: the code, and the call where the
    /// code jumps to it.
    fn fread(&mut self, buffer: u32, size: u32, count: u32, file: u32) -> u32 {
        let native = msvcrt::leaf_native("msvcrt.dll", "fread").unwrap();
        self.m.write_bytes(CODE, &placed(native, CODE.into(), HLT.into())).unwrap();
        self.m.write_bytes(HLT, &[0xF4]).unwrap();
        // (Its own address at 0x18 and, as for a program told it runs on
        // Windows 9x, no thread id at 0x24.)
        let block = teb(self.m.thread);
        self.m.write_u32(block + 0x18, block).unwrap();
        for (index, value) in [HLT + 0x10, buffer, size, count, file].into_iter().enumerate() {
            self.m.write_u32(STACK + 4 * index as u32, value).unwrap();
        }
        self.m.write_bytes(HLT + 0x10, &[0xF4]).unwrap();
        let mut cpu = Cpu::new();
        cpu.base[Seg::Fs as usize] = block.into();
        cpu.gpr[reg::ESP] = STACK.into();
        cpu.gpr[reg::ESI] = 0x1234;
        cpu.gpr[reg::EDI] = 0x5678;
        cpu.rip = CODE.into();
        assert_eq!(cpu.run(&mut Guest(&mut self.m), 100_000), Exit::Halt);
        assert_eq!((cpu.gpr[reg::ESI], cpu.gpr[reg::EDI]), (0x1234, 0x5678));
        if [HLT, HLT + 1].map(u64::from).contains(&cpu.rip) {
            return self.call("fread", &[buffer, size, count, file]);
        }
        self.served += 1;
        assert_eq!(cpu.gpr[reg::ESP], u64::from(STACK) + 4);
        cpu.gpr[reg::EAX] as u32
    }
}

/// 20,000 bytes with line ends and no Ctrl+Z.
const DATA: &[u8] = b"C:\\DATA.BIN\0";
const TWIN: &[u8] = b"C:\\TWIN.BIN\0";

fn text() -> Vec<u8> {
    (0..20_000u32).map(|i| if i % 37 == 36 { b'\n' } else if i % 37 == 35 { b'\r' } else { b'A' + (i % 26) as u8 }).collect()
}

/// Reads, positions, bytes put back and (`writes`) writes, in an order
/// from a fixed seed, on two streams: `fread` by its code on the first, by
/// the call on the second, each stream's file its own.
fn beside_the_calls(mode: &[u8], drive: &str, writes: bool) {
    let mut p = Program::new(drive, &text());
    let (file, other) = (p.open(DATA, mode), p.open(TWIN, mode));
    p.m.write_bytes(IN, b"written\nhere").unwrap();
    let mut seed = 1u32;
    for step in 0..800 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
        let what = (seed >> 16) % if writes { 16 } else { 12 };
        let value = (seed >> 4) % 6_000;
        let both = |p: &mut Program, name: &str, before: &[u32]| {
            let of = |file: u32| before.iter().copied().chain([file]).collect::<Vec<_>>();
            (p.call(name, &of(file)), p.call(name, &of(other)))
        };
        let (one, two) = match what {
            0 => (p.call("fseek", &[file, value * 3, 0]), p.call("fseek", &[other, value * 3, 0])),
            1 => (p.call("fseek", &[file, value % 50, 1]), p.call("fseek", &[other, value % 50, 1])),
            2 => both(&mut p, "fgetc", &[]),
            3 => both(&mut p, "ungetc", &[b'!'.into()]),
            4 => both(&mut p, "feof", &[]),
            12 => both(&mut p, "fwrite", &[IN, 1, 1 + value % 12]),
            13 => both(&mut p, "fputc", &[b'?'.into()]),
            14 => both(&mut p, "fflush", &[]),
            _ => {
                let (size, count) = match what {
                    5 => (1, value),
                    6 => (value % 9, 3),
                    _ => (1 + value % 4, 1 + value % 5),
                };
                let one = p.fread(OUT, size, count, file);
                let two = p.call("fread", &[OTHER, size, count, other]);
                let length = (size * two) as usize;
                assert_eq!(p.m.read_bytes(OUT, length), p.m.read_bytes(OTHER, length), "{drive} step {step}: {size}x{count}");
                (one, two)
            }
        };
        assert_eq!(one, two, "{drive} step {step}: operation {what} {value}");
        assert_eq!(p.call("ftell", &[file]), p.call("ftell", &[other]), "{drive} step {step}: after {what} {value}");
    }
    // Many small reads are the code's own.
    assert!(p.served > 50, "{drive}: {}", p.served);
    p.call("fclose", &[file]);
    p.call("fclose", &[other]);
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    assert_eq!(std::fs::read(root.join("DATA.BIN")).unwrap(), std::fs::read(root.join("TWIN.BIN")).unwrap(), "{drive}");
}

#[test]
fn fread_of_the_shown_buffer_is_the_calls_fread() {
    beside_the_calls(b"rb\0", "window-rb", false);
    beside_the_calls(b"r\0", "window-r", false);
}

#[test]
fn a_stream_open_for_update_reads_and_writes_as_without_the_code() {
    beside_the_calls(b"r+b\0", "window-r+b", true);
    beside_the_calls(b"r+\0", "window-r+", true);
    beside_the_calls(b"a+b\0", "window-a+b", true);
}

#[test]
fn the_file_shows_the_buffer_to_one_thread_of_a_stream() {
    let data = text();
    let mut p = Program::new("window-who", &data);
    let shown = |p: &mut Program, file: u32| (p.m.read_u32(file + 4).unwrap(), p.m.read_u32(file + window::OWNER).unwrap());
    let file = p.open(DATA, b"rb\0");
    assert_eq!(shown(&mut p, file), (0, 0), "nothing is read yet");
    // Before any fill, a byte put back waits in front: nothing is shown.
    p.call("ungetc", &[b'@'.into(), file]);
    assert_eq!(shown(&mut p, file), (0, 0));
    assert_eq!(p.fread(OUT, 1, 5, file), 5);
    assert_eq!(p.m.read_bytes(OUT, 5).unwrap(), [&b"@"[..], &data[..4]].concat());
    assert_eq!(shown(&mut p, file), (4092, teb(1)));
    assert_eq!(p.fread(OUT, 1, 4, file), 4);
    assert_eq!((shown(&mut p, file).0, p.served), (4088, 1));
    assert_eq!(p.m.read_bytes(OUT, 4).unwrap(), data[4..8]);
    // A byte put back into a fill updates the shown buffer in place.
    p.call("ungetc", &[b'!'.into(), file]);
    assert_eq!(shown(&mut p, file), (4089, teb(1)));
    assert_eq!((p.fread(OUT, 1, 2, file), p.served), (2, 2));
    assert_eq!(p.m.read_bytes(OUT, 2).unwrap(), [b'!', data[8]]);
    // Positioned inside the binary fill: kept; past it: the old fill is gone.
    p.call("fseek", &[file, 100, 0]);
    assert_eq!(shown(&mut p, file), (3996, teb(1)));
    assert_eq!((p.fread(OUT, 1, 3, file), p.served), (3, 3));
    assert_eq!(p.m.read_bytes(OUT, 3).unwrap(), data[100..103]);
    p.call("fseek", &[file, 5000, 0]);
    assert_eq!(shown(&mut p, file), (0, 0));
    assert_eq!(p.fread(OUT, 1, 3, file), 3);
    assert_eq!(p.m.read_bytes(OUT, 3).unwrap(), data[5000..5003]);
    // Another thread's call: shown no more, to either.
    p.m.thread = 77;
    assert_eq!(p.fread(OUT, 1, 3, file), 3);
    assert_eq!(p.m.read_bytes(OUT, 3).unwrap(), data[5003..5006]);
    assert_eq!(shown(&mut p, file), (0, 0));
    p.m.thread = 1;
    assert_eq!(p.fread(OUT, 1, 3, file), 3);
    assert_eq!(p.m.read_bytes(OUT, 3).unwrap(), data[5006..5009]);
    assert_eq!(shown(&mut p, file), (0, 0));
    p.call("fclose", &[file]);
    // A stream open for update: shown after a read, not with bytes waiting.
    let file = p.open(DATA, b"r+b\0");
    assert_eq!(p.fread(OUT, 1, 4, file), 4);
    assert_eq!(shown(&mut p, file).0, 4092);
    p.call("fseek", &[file, 0, 1]);
    p.m.write_bytes(IN, b"zz").unwrap();
    p.call("fwrite", &[IN, 1, 2, file]);
    assert_eq!(shown(&mut p, file), (0, 0));
    p.call("fclose", &[file]);
}
