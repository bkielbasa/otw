//! What the test bridge sends (#1787), as pure code: the log kept for it
//! (a ring that tells where each byte was in the whole log, so that
//! `log --follow` asks for what came after what it has), the screen as
//! run-length coded rows, and the process table of `stats`.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// The last `N` bytes of the log, and how many were ever written.
pub struct Ring<const N: usize> {
    bytes: [u8; N],
    written: u64,
}

impl<const N: usize> Ring<N> {
    pub const fn new() -> Self {
        Self { bytes: [0; N], written: 0 }
    }

    pub fn push(&mut self, data: &[u8]) {
        // Only the last N bytes of a long piece stay; all count.
        let skipped = data.len().saturating_sub(N);
        self.written += skipped as u64;
        for &b in &data[skipped..] {
            self.bytes[(self.written % N as u64) as usize] = b;
            self.written += 1;
        }
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    /// The bytes from offset `since` of the whole log on, at most `max`:
    /// where they start (later than `since` when those before are gone,
    /// or the oldest kept when `since` is past the end: another boot's
    /// offset), the bytes, and the offset after them.
    pub fn since(&self, since: u64, max: usize) -> (u64, Vec<u8>, u64) {
        let oldest = self.written - self.written.min(N as u64);
        let start = if since > self.written { oldest } else { since.max(oldest) };
        let take = ((self.written - start) as usize).min(max);
        let bytes = (0..take as u64).map(|i| self.bytes[((start + i) % N as u64) as usize]).collect();
        (start, bytes, start + take as u64)
    }
}

impl<const N: usize> Default for Ring<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// `/log`'s answer: `otw-log <start> <next>`, a new line, the bytes.
pub fn log_answer(start: u64, bytes: &[u8], next: u64) -> Vec<u8> {
    let mut out = format!("otw-log {start} {next}\n").into_bytes();
    out.extend_from_slice(bytes);
    out
}

/// Pixels (0x00RRGGBB) as runs of 3-byte RGB: a byte `n` below 0x80 is
/// followed by `n + 1` pixels as they are; a byte `n` of 0x80 and above
/// by one pixel that repeats `n - 0x7F` times. Rows are not marked: the
/// image's width says where each ends.
pub fn runs(pixels: &[u32], out: &mut Vec<u8>) {
    let rgb = |p: u32| [(p >> 16) as u8, (p >> 8) as u8, p as u8];
    let mut i = 0;
    while i < pixels.len() {
        let mut same = 1;
        while i + same < pixels.len() && same < 128 && pixels[i + same] & 0xFF_FFFF == pixels[i] & 0xFF_FFFF {
            same += 1;
        }
        if same >= 3 {
            out.push(0x7F + same as u8);
            out.extend_from_slice(&rgb(pixels[i]));
            i += same;
            continue;
        }
        // Pixels as they are, up to where a run of three begins.
        let start = i;
        while i < pixels.len() && i - start < 128 {
            let p = pixels[i] & 0xFF_FFFF;
            if i + 2 < pixels.len() && pixels[i + 1] & 0xFF_FFFF == p && pixels[i + 2] & 0xFF_FFFF == p {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        for &p in &pixels[start..i] {
            out.extend_from_slice(&rgb(p));
        }
    }
}

/// `/shot`'s answer: `otw-shot <width> <height>`, a new line, the runs.
pub fn shot(width: usize, height: usize, pixels: &[u32]) -> Vec<u8> {
    let mut out = format!("otw-shot {width} {height}\n").into_bytes();
    runs(&pixels[..pixels.len().min(width * height)], &mut out);
    out
}

/// The runs back as pixels (what the script does; for the tests).
#[cfg(test)]
pub fn unrun(mut data: &[u8]) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    let pixel = |d: &[u8]| (u32::from(d[0]) << 16) | (u32::from(d[1]) << 8) | u32::from(d[2]);
    while let Some((&n, rest)) = data.split_first() {
        if n >= 0x80 {
            let p = rest.get(..3)?;
            out.extend(core::iter::repeat(pixel(p)).take(n as usize - 0x7F));
            data = &rest[3..];
        } else {
            let bytes = rest.get(..3 * (n as usize + 1))?;
            out.extend(bytes.chunks(3).map(pixel));
            data = &rest[bytes.len()..];
        }
    }
    Some(out)
}

/// Framebuffer pixels as 0x00RRGGBB: the firmware's BGR format is that
/// already; its RGB one has red in the low byte.
pub fn to_rgb(pixel: u32, bgr: bool) -> u32 {
    if bgr {
        pixel & 0xFF_FFFF
    } else {
        ((pixel & 0xFF) << 16) | (pixel & 0xFF00) | ((pixel >> 16) & 0xFF)
    }
}

/// A process as `stats` lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    /// Microseconds in its own code and in the kernel for it.
    pub user_us: u64,
    pub kernel_us: u64,
    /// System calls (into OTW's Win32) so far; None: its lock was busy.
    pub calls: Option<u64>,
    /// Threads not stopped yet.
    pub threads: u32,
    /// Its address ranges reserved (pages made when touched); None: its
    /// lock was busy.
    pub reserved: Option<u64>,
}

fn seconds(us: u64) -> String {
    format!("{}.{:03}", us / 1_000_000, us / 1000 % 1000)
}

fn mib(bytes: u64) -> String {
    format!("{}.{}", bytes >> 20, (bytes & 0xF_FFFF) * 10 >> 20)
}

/// The process table: a header line, a line each, in pid order.
pub fn process_table(rows: &[ProcessRow]) -> String {
    let mut rows = rows.to_vec();
    rows.sort_by_key(|r| r.pid);
    let mut out = String::from("pid\tname\tuser_s\tkernel_s\tcalls\tthreads\treserved_mib\n");
    for r in &rows {
        let calls = r.calls.map_or(String::from("busy"), |c| format!("{c}"));
        let reserved = r.reserved.map_or(String::from("busy"), mib);
        let name: String = r.name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let _ = writeln!(out, "{:#x}\t{name}\t{}\t{}\t{calls}\t{}\t{reserved}", r.pid, seconds(r.user_us), seconds(r.kernel_us), r.threads);
    }
    out
}

/// Uptime as `1h 02m 03s (3723.456 s)`.
pub fn uptime(us: u64) -> String {
    let s = us / 1_000_000;
    format!("{}h {:02}m {:02}s ({} s)", s / 3600, s / 60 % 60, s % 60, seconds(us))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn the_ring_tells_where_its_bytes_were_in_the_whole_log() {
        let mut ring = Ring::<8>::new();
        assert_eq!(ring.since(0, 100), (0, vec![], 0));
        ring.push(b"abcdef");
        assert_eq!(ring.since(0, 100), (0, b"abcdef".to_vec(), 6));
        assert_eq!(ring.since(2, 3), (2, b"cde".to_vec(), 5));
        ring.push(b"ghij");
        // a and b are gone: from c on.
        assert_eq!(ring.since(0, 100), (2, b"cdefghij".to_vec(), 10));
        assert_eq!(ring.since(9, 100), (9, b"j".to_vec(), 10));
        assert_eq!(ring.since(10, 100), (10, vec![], 10));
        // Past the end (another boot's offset): the oldest kept.
        assert_eq!(ring.since(500, 3), (2, b"cde".to_vec(), 5));
        ring.push(b"0123456789xy");
        assert_eq!(ring.written(), 22);
        assert_eq!(ring.since(0, 100), (14, b"456789xy".to_vec(), 22));
        assert_eq!(log_answer(14, b"45", 16), b"otw-log 14 16\n45".to_vec());
    }

    #[test]
    fn runs_code_the_screen_and_come_back_as_it_was() {
        let mut seed = 99u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 8
        };
        let mut pixels: Vec<u32> = vec![0x00_336699; 1000];
        pixels.extend((0..700).map(|_| noise() & 0xFF_FFFF));
        pixels.extend([1, 1, 2, 2, 2, 3, 1, 1, 1, 1]);
        pixels.extend(vec![0xFF_FFFF; 129]);
        for len in [0, 1, 2, 3, 4, 127, 128, 129, 130, pixels.len()] {
            let mut out = Vec::new();
            runs(&pixels[..len], &mut out);
            assert_eq!(unrun(&out).unwrap(), pixels[..len].to_vec(), "{len} pixels");
        }
        // A flat screen is small.
        let mut out = Vec::new();
        runs(&vec![0x00_102030; 1920 * 1080], &mut out);
        assert!(out.len() < 1920 * 1080 * 4 / 128 + 8, "{}", out.len());
        // The top byte (none, or the framebuffer's) is left out.
        let mut a = Vec::new();
        runs(&[0xFF00_0001, 0x0000_0001, 0x1200_0001], &mut a);
        assert_eq!(a, vec![0x82, 0, 0, 1]);
        let answer = shot(2, 1, &[0x00_FF0000, 0x00_00FF00, 0x00_0000FF]);
        assert!(answer.starts_with(b"otw-shot 2 1\n"));
        assert_eq!(unrun(&answer[13..]).unwrap(), vec![0xFF0000, 0x00FF00]);
        assert_eq!(unrun(&[0x05, 1, 2]), None);
        assert_eq!(unrun(&[0x85, 1]), None);
    }

    #[test]
    fn framebuffer_pixels_become_rgb() {
        assert_eq!(to_rgb(0xAA_112233, true), 0x112233);
        assert_eq!(to_rgb(0xAA_112233, false), 0x332211);
    }

    #[test]
    fn the_process_table_has_a_line_each_in_pid_order() {
        let rows = [
            ProcessRow { pid: 0x1010, name: String::from("firefox.exe"), user_us: 12_345_678, kernel_us: 1_000, calls: Some(4200), threads: 31, reserved: Some(3 << 29) },
            ProcessRow { pid: 0x1004, name: String::from("odd\nname"), user_us: 0, kernel_us: 0, calls: None, threads: 1, reserved: None },
        ];
        let table = process_table(&rows);
        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(lines[0], "pid\tname\tuser_s\tkernel_s\tcalls\tthreads\treserved_mib");
        assert_eq!(lines[1], "0x1004\todd name\t0.000\t0.000\tbusy\t1\tbusy");
        assert_eq!(lines[2], "0x1010\tfirefox.exe\t12.345\t0.001\t4200\t31\t1536.0");
        assert_eq!(lines.len(), 3);
        assert_eq!(uptime(3_723_456_000), "1h 02m 03s (3723.456 s)");
    }
}
