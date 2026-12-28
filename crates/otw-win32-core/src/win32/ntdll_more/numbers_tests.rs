//! Seconds, CRC-32C, bits and LZNT1 against Windows' answers to
//! `ntdll2255 num`, as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, status, Sparse, ROUND2};
use crate::win32::{GuestMemory, GuestMemoryAt};

const A: u64 = 0x1_0000;
const PACKED: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const GOT: u64 = 0x5_0000;

fn hexes(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count).unwrap().iter().map(|b| format!("{b:02X}")).collect()
}

#[test]
fn seconds_are_counted_from_1970_and_1980() {
    let times = [
        0i64, 116_444_735_999_999_999, 116_444_736_000_000_000, 116_444_736_010_000_001, 159_393_432_950_000_000, 159_393_408_960_000_000,
        119_600_063_999_999_999, 119_600_064_000_000_000, 162_548_737_000_000_000, -1,
    ];
    for (ctx, mut m, _) in both() {
        for (index, time) in times.iter().enumerate() {
            m.write_u64_at(A, *time as u64).unwrap();
            let mut since = |year: &str| {
                m.write_u32_at(GOT, 77).unwrap();
                let there = status(&ctx, &mut m, &format!("RtlTimeToSecondsSince{year}"), &[A, GOT]) & 0xFF;
                format!("{there} {}", m.read_u32_at(GOT).unwrap())
            };
            assert_eq!(format!("{} {}", since("1970"), since("1980")), answer(ROUND2, &format!("num seconds {index}")));
        }
        for (index, seconds) in [0, 1, 0xFFFF_FFFF].into_iter().enumerate() {
            let mut time = |year: &str| {
                status(&ctx, &mut m, &format!("RtlSecondsSince{year}ToTime"), &[seconds, A]);
                m.read_u64_at(A).unwrap()
            };
            assert_eq!(format!("{} {}", time("1970"), time("1980")), answer(ROUND2, &format!("num time {index}")));
        }
        // Local time and the system's: there and back.
        m.write_u64_at(A, 116_444_736_010_000_000).unwrap();
        assert_eq!(status(&ctx, &mut m, "RtlLocalTimeToSystemTime", &[A, A + 8]), 0);
        crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("FileTimeToLocalFileTime".into()), &[A as u32 + 8, A as u32 + 16], 0).unwrap();
        assert_eq!(m.read_u64_at(A + 16), Some(116_444_736_010_000_000));
    }
}

#[test]
fn crcs_and_bits() {
    for (ctx, mut m, _) in both() {
        m.write_bytes_at(A, b"123456789").unwrap();
        let mut crc = |at: u64, count: u64, initial: u32| status(&ctx, &mut m, "RtlCrc32", &[at, count, initial.into()]);
        let half = crc(A, 4, 0);
        assert_eq!(format!("{:08X} {:08X} {:08X}", crc(A, 9, 0), crc(A + 4, 5, half), crc(A, 0, 5)), answer(ROUND2, "num RtlCrc32"));
        assert_eq!(status(&ctx, &mut m, "RtlNumberOfSetBitsUlongPtr", &[0xF0F1]), 9);

        // RTL_BITMAP: 40 bits at A + 32.
        m.write_bytes_at(A, &[0; 64]).unwrap();
        m.write_u32_at(A, 40).unwrap();
        m.write_ptr_at(A + u64::from(m.1), A + 32).unwrap();
        for bit in [3, 4, 5, 33, 34] {
            status(&ctx, &mut m, "RtlSetBit", &[A, bit]);
        }
        status(&ctx, &mut m, "RtlClearBit", &[A, 3]);
        let mut test = |bit| status(&ctx, &mut m, "RtlTestBit", &[A, bit]) & 0xFF;
        let tested = format!("test {} {}", test(4), test(3));
        assert_eq!(format!("{:08X} {:08X} {tested}", m.read_u32_at(A + 32).unwrap(), m.read_u32_at(A + 36).unwrap()), answer(ROUND2, "num bits"));
        let found: Vec<String> = [(2, 0), (2, 10), (3, 0), (1, 35), (0, 9)].iter().map(|&(count, hint)| format!("{:X}", status(&ctx, &mut m, "RtlFindSetBits", &[A, count, hint]))).collect();
        assert_eq!(found.join(" "), answer(ROUND2, "num RtlFindSetBits"));
        for from in [39u64, 34, 32, 5, 2] {
            let length = status(&ctx, &mut m, "RtlFindLastBackwardRunClear", &[A, from, GOT]);
            assert_eq!(format!("{length} {}", m.read_u32_at(GOT).unwrap()), answer(ROUND2, &format!("num RtlFindLastBackwardRunClear {from}")));
        }
        // The seed is replaced; a workstation.
        m.write_u32_at(A, 1).unwrap();
        let number = status(&ctx, &mut m, "RtlRandomEx", &[A]);
        assert!(number <= 0x7FFF_FFFF && m.read_u32_at(A) != Some(1));
        assert_eq!(status(&ctx, &mut m, "RtlGetNtProductType", &[A]) & 0xFF, 1);
        assert_eq!(m.read_u32_at(A), Some(1));
    }
}

#[test]
fn data_is_compressed_as_on_windows() {
    for (ctx, mut m, _) in both() {
        for (name, data) in [("abc", &b"abcabcabcabc"[..]), ("noise", b"qwertyuiop"), ("empty", b""), ("one", b"x")] {
            m.write_bytes_at(A, &[data, &[0]].concat()).unwrap();
            m.write_bytes_at(PACKED, &[0x23; 64]).unwrap();
            let got = status(&ctx, &mut m, "RtlCompressBuffer", &[2, A, data.len() as u64, PACKED, 64, 4096, GOT, 0]);
            assert_eq!(format!("{got:08X} {} {}", m.read_u32_at(GOT).unwrap(), hexes(&mut m, PACKED, 24)), answer(ROUND2, &format!("num RtlCompressBuffer {name}")));
        }
        m.write_bytes_at(A, b"abcabcabcabc").unwrap();
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "RtlCompressBuffer", &[2, A, 12, PACKED, 4, 4096, GOT, 0])), answer(ROUND2, "num RtlCompressBuffer small"));
        for format in ["0", "1", "2", "102", "202"] {
            let got = status(&ctx, &mut m, "RtlGetCompressionWorkSpaceSize", &[u64::from_str_radix(format, 16).unwrap(), GOT, GOT + 4]);
            let (buffer, fragment) = (m.read_u32_at(GOT).unwrap(), m.read_u32_at(GOT + 4).unwrap());
            assert_eq!(format!("{got:08X} {} {fragment:X}", u8::from(buffer != 0)), answer(ROUND2, &format!("num RtlGetCompressionWorkSpaceSize {format}")));
        }
        // Xpress, which OTW has not.
        assert_eq!(status(&ctx, &mut m, "RtlCompressBuffer", &[3, A, 12, PACKED, 64, 4096, GOT, 0]), 0xC000_025F);
    }
}

#[test]
fn compressed_data_is_expanded_as_on_windows() {
    let cases: [(&str, &[u8]); 7] = [
        ("known", b"\x05\xB0\x08abc\x06\x20"), ("stored", b"\x02\x30abc"), ("end", b"\x02\x30abc\0\0"), ("before", &[2, 0xB0, 1, 0, 0x10]),
        ("nothing", b""), ("onebyte", &[5]), ("signature", b"\x02\0abc"),
    ];
    for (ctx, mut m, _) in both() {
        for (name, packed) in cases {
            m.write_bytes_at(PACKED, &[packed, &[0]].concat()).unwrap();
            m.write_bytes_at(OUT, &[0x23; 64]).unwrap();
            let got = status(&ctx, &mut m, "RtlDecompressBuffer", &[2, OUT, 64, PACKED, packed.len() as u64, GOT]);
            assert_eq!(format!("{got:08X} {} {}", m.read_u32_at(GOT).unwrap(), hexes(&mut m, OUT, 14)), answer(ROUND2, &format!("num RtlDecompressBuffer {name}")));
        }
        // Two chunks, there and back, whole and in part.
        let data: Vec<u8> = (0..8192usize).map(|i| if i < 4096 { (i / 512) as u8 } else { b'z' }).collect();
        m.write_bytes_at(A, &data).unwrap();
        assert_eq!(status(&ctx, &mut m, "RtlCompressBuffer", &[2, A, 8192, PACKED, 16384, 4096, GOT, 0]), 0);
        let size = u64::from(m.read_u32_at(GOT).unwrap());
        assert_eq!(status(&ctx, &mut m, "RtlDecompressBuffer", &[2, OUT, 16384, PACKED, size, GOT]), 0);
        assert_eq!((m.read_u32_at(GOT), m.read_bytes_at(OUT, 8192).unwrap() == data), (Some(8192), true));
        let got = status(&ctx, &mut m, "RtlDecompressBuffer", &[2, OUT, 5000, PACKED, size, GOT]);
        assert_eq!(format!("{got:08X} {}", m.read_u32_at(GOT).unwrap()), answer(ROUND2, "num RtlDecompressBuffer small"));
        for from in [0usize, 100, 4096] {
            assert_eq!(status(&ctx, &mut m, "RtlDecompressFragment", &[2, OUT, 50, PACKED, size, from as u64, GOT, 0]), 0);
            assert_eq!((m.read_u32_at(GOT), m.read_bytes_at(OUT, 50).unwrap()), (Some(50), data[from..from + 50].to_vec()));
        }
        let got = status(&ctx, &mut m, "RtlDecompressFragment", &[2, OUT, 50, PACKED, size, 9000, GOT, 0]);
        assert_eq!(format!("{got:08X} {} 1", m.read_u32_at(GOT).unwrap()), answer(ROUND2, "num RtlDecompressFragment 9000"));
    }
}
