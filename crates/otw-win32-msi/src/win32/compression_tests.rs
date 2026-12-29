//! CABINET's compression functions against what Windows answered
//! (nana2588.cpp's `compress1` and `compress2`, runs 52407262925 and
//! 52408905041, Server 2025 and 2022, x64 and x86 alike), in a 64-bit
//! process and in a 32-bit one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{x64, x86, Sparse};

const TEXT: &[u8] = b"The quick brown fox jumps over the lazy dog. The quick brown dog jumps over the lazy fox. ";
const MSZIP: u32 = 2;
const XPRESS: u32 = 3;
const HUFF: u32 = 4;

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text.chars().filter_map(|c| c.to_digit(16)).collect();
    digits.chunks(2).map(|pair| (pair[0] << 4 | pair[1]) as u8).collect()
}

/// The probe's inputs by their numbers.
fn input(n: usize) -> Vec<u8> {
    let made = |size: usize, byte: &dyn Fn(usize, u32) -> u8| {
        let mut seed = 2588u32;
        (0..size)
            .map(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                byte(i, seed)
            })
            .collect()
    };
    let text = |i: usize, seed: u32| TEXT[(i + (seed >> 28) as usize) % TEXT.len()];
    match n {
        1 => b"a".to_vec(),
        2 => b"abc".repeat(8),
        3 => TEXT.to_vec(),
        4 => vec![0; 1000],
        5 => made(300, &|_, seed| (seed >> 16) as u8),
        6 => vec![b'x'; 70_000],
        7 => made(5000, &text),
        8 => made(200_000, &text),
        _ => Vec::new(),
    }
}

/// A process with a buffer to read from, one to write to and a SIZE_T.
struct Process {
    ctx: ApiContext,
    memory: Sparse,
    wide: bool,
}

const IN: u64 = 0x10_0000;
const OUT: u64 = 0x80_0000;
const SIZE: u64 = 0x1000;

impl Process {
    fn new(wide: bool) -> Self {
        let (ctx, memory) = if wide { x64() } else { x86() };
        Process { ctx, memory, wide }
    }

    /// `name` as an import calls it: 0, or the error.
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = ImportName::ByName(name.into());
        self.ctx.shared.borrow_mut().last_error = 0xBAD;
        let ok = if self.wide {
            let count = crate::win32::x64::arg_count(&self.ctx, "Cabinet.dll", &import);
            assert_eq!(count, Some(args.len()), "{name}");
            let done = crate::win32::x64::call(&self.ctx, &mut self.memory, "Cabinet.dll", &import, &Args::from_wide(args, true), 0);
            done.and_then(|done| done.wide).expect("an answer")
        } else {
            let args: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
            assert_eq!(SystemCalls::arg_count(&self.ctx, "Cabinet.dll", &import), Some(args.len()), "{name}");
            SystemCalls::call(&self.ctx, &mut self.memory, "Cabinet.dll", &import, &Args::narrow(&args), 0).expect("an answer").value.into()
        };
        if ok != 0 { 0 } else { self.ctx.shared.borrow().last_error }
    }

    fn size(&mut self) -> u64 {
        self.memory.read_ptr_at(SIZE).unwrap()
    }

    fn create(&mut self, name: &str, algorithm: u32) -> Result<u64, u32> {
        self.memory.write_ptr_at(SIZE, 0x77).unwrap();
        match self.call(name, &[algorithm.into(), 0, SIZE]) {
            0 => Ok(self.size()),
            error => {
                assert_eq!(self.size(), 0x77, "the handle as it was");
                Err(error)
            }
        }
    }

    /// Compress or Decompress with `room` for the answer: the error, the
    /// size written and what was.
    fn run(&mut self, name: &str, algorithm: u32, data: &[u8], room: u64) -> (u32, u64, Vec<u8>) {
        let kind = name.to_lowercase();
        let (create, close) = if kind == "compress" { ("CreateCompressor", "CloseCompressor") } else { ("CreateDecompressor", "CloseDecompressor") };
        let handle = self.create(create, algorithm).expect("a handle");
        self.memory.write_bytes_at(IN, data).unwrap();
        self.memory.write_ptr_at(SIZE, 0x77).unwrap();
        let error = self.call(name, &[handle, IN, data.len() as u64, if room == 0 { 0 } else { OUT }, room, SIZE]);
        let size = self.size();
        let out = if error == 0 { self.memory.read_bytes_at(OUT, size as usize).unwrap() } else { Vec::new() };
        assert_eq!(self.call(close, &[handle]), 0);
        (error, size, out)
    }

    fn pack(&mut self, algorithm: u32, data: &[u8]) -> Vec<u8> {
        let (error, _, packed) = self.run("Compress", algorithm, data, 1 << 20);
        assert_eq!(error, 0, "{algorithm:x}: {} bytes", data.len());
        packed
    }

    /// Decompress's error and size.
    fn unpack(&mut self, algorithm: u32, data: &[u8], room: usize) -> (u32, u64) {
        let (error, size, _) = self.run("Decompress", algorithm, data, room as u64);
        (error, size)
    }
}

/// Input 3 packed by Windows with each algorithm.
fn windows(algorithm: u32) -> Vec<u8> {
    hex(match algorithm {
        MSZIP => {
            "0a51e5c0180056025a000000000000005a000000000000003a000000434b0bc9\
             4855282ccd4cce56482aca2fcf5348cbaf50c82acd2d2856c82f4b2d5228014a\
             e72456552aa4e4a7eb29a02b060a62550c34444f0100"
        }
        XPRESS => {
            "0a51e5c0180015035a000000000000005a000000000000005800000000000000\
             54686520717569636b2062726f776e20666f78206a756d7073206f7665722074\
             00001080f0006c617a7920646f672e20670106646f67206a756d7073206f7665\
             7220746865206cffff7f00617a7920666f782e20"
        }
        _ => {
            "0a51e5c018005e045a000000000000005a000000000000005a00000054686520\
             717569636b2062726f776e20666f78206a756d7073206f76657220746865206c\
             617a7920646f672e2054686520717569636b2062726f776e20646f67206a756d\
             7073206f76657220746865206c617a7920666f782e20"
        }
    })
}

#[test]
fn what_is_packed_unpacks_in_both_widths() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [MSZIP, XPRESS, HUFF] {
            for raw in [0, RAW] {
                for data in (1..9).map(input).filter(|data| (algorithm | raw) != (MSZIP | RAW) || data.len() <= 0x8000) {
                    let packed = p.pack(algorithm | raw, &data);
                    let (error, size, back) = p.run("Decompress", algorithm | raw, &packed, data.len() as u64);
                    assert_eq!((error, size), (0, data.len() as u64), "{algorithm} raw={raw:x}");
                    assert!(back == data, "{algorithm} raw={raw:x}: {} bytes", data.len());
                }
            }
        }
    }
}

#[test]
fn what_windows_packed_unpacks() {
    // (And 70,000 bytes in three blocks, each reaching into the last.)
    let three = hex(
        "0a51e5c018002a027011010000000000008000000000000030000000434bedc1\
         01010000008090dbcdef08020000000000000000000000000000000000000000\
         00000000000000000000001a32000000434bedd081000000008020edf1172984\
         0c00000000000000000000000000000000000000000000000000000000000000\
         400d18000000434bedd0b100000000c0207feb49ec2c841400000000bc02",
    );
    let one = hex("0a51e5c01800d403701101000000000070110100000000000f000000ffffff7f7807000fff00006c110100");
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [MSZIP, XPRESS, HUFF] {
            assert_eq!(p.run("Decompress", algorithm, &windows(algorithm), 90), (0, 90, TEXT.to_vec()));
        }
        for (algorithm, packed) in [(MSZIP, &three), (XPRESS, &one)] {
            let (error, size, back) = p.run("Decompress", algorithm, packed, 70_000);
            assert_eq!((error, size), (0, 70_000), "{algorithm}");
            assert!(back == input(6), "{algorithm}");
        }
    }
}

#[test]
fn the_header_is_windows() {
    let mut p = Process::new(true);
    for algorithm in [MSZIP, XPRESS, HUFF] {
        assert_eq!(p.pack(algorithm, TEXT)[..24], windows(algorithm)[..24], "{algorithm}");
    }
    // (Nothing gained: as it was, like Windows'.)
    assert_eq!(p.pack(HUFF, TEXT), windows(HUFF));
}

#[test]
fn only_the_documented_algorithms_make_a_handle() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for create in ["CreateCompressor", "CreateDecompressor"] {
            // (5 is LZMS, which Windows has.)
            for algorithm in [0, 5, 6, 7, 0x4000_0003, 0x8000_0003, RAW, RAW | 6] {
                assert_eq!(p.create(create, algorithm), Err(ERROR_INVALID_PARAMETER), "{create} {algorithm:x}");
            }
            assert_eq!(p.call(create, &[3, 0, 0]), ERROR_INVALID_PARAMETER);
        }
        let compressor = p.create("CreateCompressor", XPRESS).unwrap();
        assert_eq!(p.call("CloseDecompressor", &[compressor]), ERROR_INVALID_HANDLE, "the other kind");
        assert_eq!(p.call("ResetCompressor", &[compressor]), 0);
        assert_eq!(p.call("CloseCompressor", &[compressor]), 0);
        assert_eq!(p.call("CloseCompressor", &[compressor]), ERROR_INVALID_HANDLE, "closed");
        for close in ["CloseCompressor", "CloseDecompressor"] {
            assert_eq!(p.call(close, &[0]), ERROR_INVALID_HANDLE);
        }
    }
}

#[test]
fn too_little_room_says_how_much() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for (algorithm, most) in [(MSZIP, 142), (XPRESS, 130), (HUFF, 130)] {
            for room in [0, 30] {
                let (error, size, _) = p.run("Compress", algorithm, TEXT, room);
                assert_eq!((error, size), (ERROR_INSUFFICIENT_BUFFER, most), "{algorithm}");
            }
            // (As much is enough, whatever the data.)
            let (error, size, _) = p.run("Compress", algorithm, &input(5), 300 + most - 90);
            assert!(error == 0 && size <= 300 + most - 90, "{algorithm}: {error} {size}");
            assert_eq!(p.run("Compress", algorithm, &[], 1000).0, ERROR_INVALID_PARAMETER);
            let packed = windows(algorithm);
            for room in [0, 89] {
                assert_eq!(p.unpack(algorithm, &packed, room), (ERROR_INSUFFICIENT_BUFFER, 90), "{algorithm}");
            }
            assert_eq!(p.unpack(algorithm, &packed, 190), (0, 90));
            assert_eq!(p.unpack(algorithm, &[], 90).0, ERROR_INSUFFICIENT_BUFFER);
        }
        // A raw MSZIP block is 32 KiB at most.
        assert_eq!(p.run("Compress", MSZIP | RAW, &input(6), 1 << 20), (ERROR_BUFFER_OVERFLOW, 0x8000, Vec::new()));
    }
}

#[test]
fn damaged_data_is_refused_and_the_size_left() {
    const BAD: (u32, u64) = (ERROR_BAD_COMPRESSION_BUFFER, 0x77);
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [MSZIP, XPRESS, HUFF] {
            let packed = windows(algorithm);
            for length in [10, 24, packed.len() - 1] {
                assert_eq!(p.unpack(algorithm, &packed[..length], 90), BAD, "{algorithm} cut to {length}");
            }
            for at in 0..25 {
                let mut packed = packed.clone();
                packed[at] ^= 1;
                assert_eq!(p.unpack(algorithm, &packed, 90), BAD, "{algorithm} byte {at}");
            }
            assert_eq!(p.unpack(if algorithm == HUFF { MSZIP } else { algorithm + 1 }, &packed, 90), BAD);
            // A byte after the end is let be.
            assert_eq!(p.unpack(algorithm, &[packed, vec![0]].concat(), 90), (0, 90));
        }
    }
}

#[test]
fn raw_data_wants_the_exact_room() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [MSZIP, XPRESS, HUFF] {
            let raw = algorithm | RAW;
            let packed = &windows(algorithm)[28..];
            assert_eq!(p.run("Decompress", raw, packed, 90), (0, 90, TEXT.to_vec()));
            assert_eq!(p.unpack(raw, packed, 190).0, ERROR_BAD_COMPRESSION_BUFFER, "{algorithm}");
            // (MSZIP gives what there is room for.)
            let less = p.run("Decompress", raw, packed, 89);
            if algorithm == MSZIP {
                assert_eq!(less, (0, 89, TEXT[..89].to_vec()));
            } else {
                assert_eq!(less.0, ERROR_BAD_COMPRESSION_BUFFER, "{algorithm}");
            }
            assert_eq!(p.unpack(raw, packed, 0), (ERROR_INVALID_PARAMETER, 0x77));
        }
    }
}

#[test]
fn only_xpress_compressors_have_a_level() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [MSZIP, XPRESS, HUFF] {
            for (kind, compressor) in [("Compressor", true), ("Decompressor", false)] {
                let handle = p.create(&format!("Create{kind}"), algorithm).unwrap();
                for class in 0..6 {
                    p.memory.write_ptr_at(SIZE, 0x77).unwrap();
                    let level = compressor && class == 2 && algorithm != MSZIP;
                    let error = p.call(&format!("Query{kind}Information"), &[handle, class, SIZE, 4]);
                    let expected = if level { (0, 0) } else { (ERROR_UNSUPPORTED_TYPE, 0x77) };
                    assert_eq!((error, p.size()), expected, "{kind} {algorithm} class {class}");
                    p.memory.write_ptr_at(SIZE, 65_536).unwrap();
                    let error = p.call(&format!("Set{kind}Information"), &[handle, class, SIZE, 4]);
                    assert_eq!(error, if level { ERROR_INVALID_DATA } else { ERROR_UNSUPPORTED_TYPE }, "{kind} {algorithm} class {class}");
                }
            }
        }
    }
}

/// The Windows SDK's cabinet.lib binds a program to the functions by
/// ordinal: each is the one of its name, in both widths.
#[test]
fn the_ordinals_are_the_named_functions() {
    let named = |ordinal| ordinal_name("Cabinet.dll", ordinal);
    let functions: Vec<&str> = (0..=60).filter_map(named).collect();
    assert_eq!((functions.len(), named(30), named(43)), (12, Some("CreateCompressor"), Some("Decompress")));
    assert_eq!(ordinal_name("msi.dll", 30), None);
    for wide in [true, false] {
        let p = Process::new(wide);
        for ordinal in (30..=35).chain(40..=45) {
            let count = |import: &ImportName| if wide { crate::win32::x64::arg_count(&p.ctx, "Cabinet.dll", import) } else { crate::win32::arg_count("Cabinet.dll", import) };
            assert_eq!(count(&ImportName::Ordinal(ordinal)), arg_count(named(ordinal).unwrap()), "{ordinal}");
        }
        assert_eq!(p.create_by_ordinal(), Ok(()));
    }
}

impl Process {
    /// CreateDecompressor (40) and CloseDecompressor (45).
    fn create_by_ordinal(mut self) -> Result<(), u32> {
        let mut call = |ordinal: u16, args: &[u64]| {
            let import = ImportName::Ordinal(ordinal);
            let done = if self.wide {
                crate::win32::x64::call(&self.ctx, &mut self.memory, "Cabinet.dll", &import, &Args::from_wide(args, true), 0)
            } else {
                let args: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
                SystemCalls::call(&self.ctx, &mut self.memory, "Cabinet.dll", &import, &Args::narrow(&args), 0)
            };
            match done.expect("an answer").value {
                0 => Err(self.ctx.shared.borrow().last_error),
                _ => Ok(self.memory.read_ptr_at(SIZE).unwrap()),
            }
        };
        let handle = call(40, &[XPRESS.into(), 0, SIZE])?;
        call(45, &[handle]).map(drop)
    }
}

/// `levels`, run 52420323314.
#[test]
fn the_level_is_0_or_1_in_4_bytes() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        for algorithm in [XPRESS, HUFF] {
            let handle = p.create("CreateCompressor", algorithm).unwrap();
            for (value, error, now) in [(0, 0, 0), (1, 0, 1), (2, ERROR_INVALID_DATA, 1), (3, ERROR_INVALID_DATA, 1), (0xFFFF_FFFF, ERROR_INVALID_DATA, 1)] {
                p.memory.write_u32_at(SIZE, value).unwrap();
                assert_eq!(p.call("SetCompressorInformation", &[handle, 2, SIZE, 4]), error, "{value}");
                p.memory.write_u32_at(SIZE, 0x77).unwrap();
                assert_eq!(p.call("QueryCompressorInformation", &[handle, 2, SIZE, 4]), 0);
                assert_eq!(p.memory.read_u32_at(SIZE), Some(now), "{value}");
            }
            for size in 0..9 {
                let error = match size {
                    0 => ERROR_INVALID_PARAMETER,
                    4 => 0,
                    _ => ERROR_BAD_LENGTH,
                };
                p.memory.write_u32_at(SIZE, 0).unwrap();
                assert_eq!(p.call("SetCompressorInformation", &[handle, 2, SIZE, size]), error, "{size}");
                assert_eq!(p.call("QueryCompressorInformation", &[handle, 2, SIZE, size]), error, "{size}");
            }
        }
    }
}

/// The same section: XPRESS wants room for all, its Huffman form gives
/// what there is room for; a byte after the data is let be.
#[test]
fn raw_data_of_more_or_less_than_the_room() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        let data = input(7);
        for algorithm in [XPRESS, HUFF] {
            let mut packed = p.pack(algorithm | RAW, &data);
            for more in [false, true] {
                if more {
                    packed.push(0);
                }
                for less in 0..5 {
                    let (error, _, out) = p.run("Decompress", algorithm | RAW, &packed, (data.len() - less) as u64);
                    if algorithm == XPRESS && less > 0 {
                        assert_eq!(error, ERROR_BAD_COMPRESSION_BUFFER, "{less} less, {more}");
                    } else {
                        assert!(error == 0 && out == data[..data.len() - less], "{algorithm}: {less} less, {more}: {error}");
                    }
                }
            }
        }
    }
}
