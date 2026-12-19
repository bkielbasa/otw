//! What the kernel tells when it stops (#28): the crash screen and the
//! report kept for the next start.
//!
//! - [`unwind`]: the stack walk (x64 unwind data; ARM64 frame records);
//! - [`Symbols`]: function names for its addresses, from the symbol file
//!   the image carries (`EFI\OTW\KERNEL.SYM`, made from the linker's map
//!   by `otw-disk symbols`; after an update the one it brought, and
//!   `PREVIOUS.SYM` for the kernel before), when it is this build's;
//! - [`LogRing`]: the last lines of the kernel's log, kept in memory;
//! - [`Report`]: the report itself, as text for the file and as lines for
//!   the screen;
//! - [`saved`]: the report's file on the EFI system partition;
//! - [`short`]: the report's short form, for the crash screen's QR code
//!   ([`qr`]) and the line under it (#485).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::fmt::Write;

pub mod demangle;
pub mod qr;
pub mod saved;
pub mod short;
pub mod unwind;

/// The function names of one kernel build: (RVA, name), sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Symbols {
    /// The image's COFF TimeDateStamp the names are for.
    pub timestamp: u32,
    pub entries: Vec<(u32, String)>,
}

impl Symbols {
    /// A symbol file: `OTW-SYMBOLS <timestamp, hex>`, then `<RVA, hex>
    /// <name>` lines.
    pub fn parse(text: &str) -> Option<Symbols> {
        let mut lines = text.lines();
        let timestamp = u32::from_str_radix(lines.next()?.strip_prefix("OTW-SYMBOLS ")?.trim(), 16).ok()?;
        let mut entries: Vec<(u32, String)> = lines
            .filter_map(|line| {
                let (rva, name) = line.split_once(' ')?;
                Some((u32::from_str_radix(rva, 16).ok()?, String::from(name.trim())))
            })
            .collect();
        entries.sort_by_key(|&(rva, _)| rva);
        Some(Symbols { timestamp, entries })
    }

    /// The code symbols of a kernel image from lld-link's map (`/MAP`):
    /// its timestamp line, its preferred load address, and each symbol
    /// in the first section (the code) at its `Rva+Base`, demangled.
    pub fn from_map(map: &str) -> Option<Symbols> {
        let mut timestamp = None;
        let mut preferred = None;
        let mut entries = Vec::new();
        for line in map.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("Timestamp is ") {
                timestamp = rest.split_whitespace().next().and_then(|t| u32::from_str_radix(t, 16).ok());
            } else if let Some(rest) = line.strip_prefix("Preferred load address is ") {
                preferred = u64::from_str_radix(rest.trim(), 16).ok();
            } else if line.starts_with("0001:") {
                let mut fields = line.split_whitespace();
                let (Some(_), Some(name), Some(address)) = (fields.next(), fields.next(), fields.next()) else { continue };
                let (Ok(address), Some(base)) = (u64::from_str_radix(address, 16), preferred) else { continue };
                let Some(rva) = address.checked_sub(base).and_then(|rva| u32::try_from(rva).ok()) else { continue };
                entries.push((rva, demangle::demangle(name)));
            }
        }
        entries.sort();
        entries.dedup_by_key(|(rva, _)| *rva);
        Some(Symbols { timestamp: timestamp?, entries })
    }

    /// As a symbol file ([`Symbols::parse`] reads it).
    pub fn text(&self) -> String {
        let mut out = format!("OTW-SYMBOLS {:08x}\n", self.timestamp);
        for (rva, name) in &self.entries {
            let _ = writeln!(out, "{rva:x} {name}");
        }
        out
    }

    /// The symbol file among `files` that is the build `timestamp`'s (the
    /// running image's). A kernel and its symbol file are written one
    /// after the other (an update, #486), so nothing else pairs them:
    /// another build's file would name every frame wrongly.
    /// Read one at a time, until it is found.
    pub fn own<B: AsRef<[u8]>>(timestamp: u32, files: impl IntoIterator<Item = B>) -> Option<Symbols> {
        files
            .into_iter()
            .filter_map(|bytes| Symbols::parse(core::str::from_utf8(bytes.as_ref()).ok()?))
            .find(|symbols| symbols.timestamp == timestamp)
    }

    /// The function `rva` is in, and how far into it.
    pub fn find(&self, rva: u32) -> Option<(&str, u32)> {
        let index = self.entries.partition_point(|&(at, _)| at <= rva).checked_sub(1)?;
        let (at, name) = &self.entries[index];
        Some((name.as_str(), rva - at))
    }
}

/// The last bytes of the log, in a ring of `N` bytes. No allocation: the
/// kernel keeps one in a static and adds each line as it is written.
pub struct LogRing<const N: usize> {
    bytes: [u8; N],
    /// Bytes written ever.
    written: u64,
}

impl<const N: usize> LogRing<N> {
    pub const fn new() -> Self {
        Self { bytes: [0; N], written: 0 }
    }

    pub fn push(&mut self, data: &[u8]) {
        // Only the last N bytes of a long piece matter.
        let data = &data[data.len().saturating_sub(N)..];
        for &b in data {
            self.bytes[(self.written % N as u64) as usize] = b;
            self.written += 1;
        }
    }

    /// The last `lines` whole lines (a partial first one left out), oldest
    /// first.
    pub fn tail(&self, lines: usize) -> Vec<String> {
        let kept = self.written.min(N as u64) as usize;
        let start = (self.written - kept as u64) as usize;
        let ordered: Vec<u8> = (0..kept).map(|i| self.bytes[(start + i) % N]).collect();
        let text = String::from_utf8_lossy(&ordered);
        let mut all: Vec<&str> = text.split('\n').collect();
        // The piece before the first newline was cut by the ring (unless
        // nothing was lost).
        if self.written > N as u64 && !all.is_empty() {
            all.remove(0);
        }
        if all.last() == Some(&"") {
            all.pop();
        }
        all[all.len().saturating_sub(lines)..].iter().map(|line| String::from(line.trim_end_matches('\r'))).collect()
    }
}

impl<const N: usize> Default for LogRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// What the kernel knows when it stops.
#[derive(Clone, Debug, Default)]
pub struct Report {
    /// Why: the panic's message and place, or the CPU exception.
    pub reason: String,
    pub cpu: usize,
    pub version: String,
    /// Milliseconds since the start.
    pub uptime_ms: u64,
    /// The registers when it stopped, by name (none for a panic: the
    /// stack says where).
    pub registers: Vec<(&'static str, u64)>,
    /// The stack, innermost first: each address with its function, if
    /// the symbols are known.
    pub frames: Vec<(u64, Option<(String, u32)>)>,
    /// Where the image is, to give addresses without a name as offsets.
    pub image_base: u64,
    pub log: Vec<String>,
}

impl Report {
    /// The frames named from `symbols` (when they are this image's).
    pub fn name_frames(addresses: &[u64], image_base: u64, symbols: Option<&Symbols>) -> Vec<(u64, Option<(String, u32)>)> {
        addresses
            .iter()
            .map(|&address| {
                let rva = address.checked_sub(image_base).and_then(|rva| u32::try_from(rva).ok());
                let named = rva.and_then(|rva| symbols?.find(rva)).map(|(name, offset)| (String::from(name), offset));
                (address, named)
            })
            .collect()
    }

    fn frame_line(&self, index: usize, address: u64, named: &Option<(String, u32)>) -> String {
        match named {
            Some((name, offset)) => format!("#{index:<2} {address:#018x} {name}+{offset:#x}"),
            None if address >= self.image_base => format!("#{index:<2} {address:#018x} otw-kernel.efi+{:#x}", address - self.image_base),
            None => format!("#{index:<2} {address:#018x}"),
        }
    }

    fn register_lines(&self, per_line: usize) -> Vec<String> {
        self.registers
            .chunks(per_line.max(1))
            .map(|chunk| chunk.iter().map(|(name, value)| format!("{name:>3} {value:016x}")).collect::<Vec<_>>().join("  "))
            .collect()
    }

    /// The report as text, for CRASH.TXT and the log.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "OTW has stopped.");
        let _ = writeln!(out);
        let _ = writeln!(out, "Reason: {}", self.reason);
        let _ = writeln!(out, "CPU: {}", self.cpu);
        let _ = writeln!(out, "Version: {}", self.version);
        let _ = writeln!(out, "Running for: {}.{:03} s", self.uptime_ms / 1000, self.uptime_ms % 1000);
        if !self.registers.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "Registers:");
            for line in self.register_lines(4) {
                let _ = writeln!(out, "  {line}");
            }
        }
        let _ = writeln!(out);
        let _ = writeln!(out, "Stack:");
        if self.frames.is_empty() {
            let _ = writeln!(out, "  (could not be followed)");
        }
        for (index, (address, named)) in self.frames.iter().enumerate() {
            let _ = writeln!(out, "  {}", self.frame_line(index, *address, named));
        }
        if !self.log.is_empty() {
            let _ = writeln!(out);
            let _ = writeln!(out, "Last lines of the log:");
            for line in &self.log {
                let _ = writeln!(out, "  {line}");
            }
        }
        out
    }

    /// The crash screen's lines, for a screen of `columns` by `rows`
    /// characters: the reason (wrapped), CPU and version, the registers,
    /// as much of the stack as fits, the log's last lines in what is
    /// left, and `footer` at the bottom.
    pub fn screen_lines(&self, columns: usize, rows: usize, footer: &[String]) -> Vec<String> {
        self.screen_lines_beside(columns, rows, footer, 0)
    }

    /// [`Report::screen_lines`] with `beside` columns on the right kept
    /// free above the footer (the QR code is there, #485): the footer
    /// alone has the whole width.
    pub fn screen_lines_beside(&self, columns: usize, rows: usize, footer: &[String], beside: usize) -> Vec<String> {
        let full = columns.max(20);
        let columns = columns.saturating_sub(beside).max(20);
        let cut = |line: &str| -> String { line.chars().take(columns).collect() };
        let mut head = vec![String::from("OTW has stopped."), String::new()];
        let reason: Vec<char> = self.reason.chars().collect();
        for chunk in reason.chunks(columns).take(6) {
            head.push(chunk.iter().collect());
        }
        head.push(String::new());
        head.push(cut(&format!("CPU {}   {}   running for {}.{:03} s", self.cpu, self.version, self.uptime_ms / 1000, self.uptime_ms % 1000)));
        let per_line = (columns / 22).max(1);
        for line in self.register_lines(per_line) {
            head.push(cut(&line));
        }
        head.push(String::new());
        // The room for the stack and the log, the footer below them.
        let room = rows.saturating_sub(head.len() + footer.len() + 1);
        let stack: Vec<String> = self.frames.iter().enumerate().map(|(i, (a, n))| cut(&self.frame_line(i, *a, n))).collect();
        // The stack first (up to most of the room), the log in the rest.
        let log_room = if self.log.is_empty() { 0 } else { (room / 3).min(self.log.len() + 1) };
        let stack_room = room.saturating_sub(log_room);
        let mut lines = head;
        if stack_room > 0 {
            lines.push(String::from("Stack:"));
            let shown = stack.len().min(stack_room - 1);
            lines.extend(stack.into_iter().take(shown));
            if self.frames.is_empty() {
                lines.push(String::from("(could not be followed)"));
            }
        }
        if log_room > 1 {
            lines.push(String::new());
            lines.push(String::from("Last lines of the log:"));
            let shown = self.log.len().min(log_room.saturating_sub(2));
            lines.extend(self.log[self.log.len() - shown..].iter().map(|line| cut(line)));
        }
        lines.truncate(rows.saturating_sub(footer.len() + 1));
        while lines.len() < rows.saturating_sub(footer.len()) {
            lines.push(String::new());
        }
        lines.extend(footer.iter().map(|line| line.chars().take(full).collect::<String>()));
        lines
    }
}

/// What the desktop asks at the start after a stop: its title, its text
/// (the reason, and where the report is) and the file Yes opens (drive
/// C:'s `OTW\CRASH.TXT`, from the root).
pub fn offer(report: &str) -> (String, String, Vec<String>) {
    let reason = report.lines().find_map(|line| line.strip_prefix("Reason: ")).unwrap_or("unknown");
    let text = format!(
        "OTW stopped unexpectedly the last time it ran.\n\nReason: {reason}\n\nThe report was saved as C:\\OTW\\CRASH.TXT (and EFI\\OTW\\CRASH.TXT on the boot partition). Do you want to see it?"
    );
    (String::from("OTW stopped unexpectedly"), text, vec![String::from("OTW"), String::from("CRASH.TXT")])
}

/// Where the crash screen draws its QR code (#485), in pixels: the top
/// right corner, `module` pixels a module, with the four-module light
/// border the code needs; and how many text columns (of 6 * `scale`
/// pixels) that leaves free beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QrPlace {
    /// The light square's top left corner and its side.
    pub x: usize,
    pub y: usize,
    pub side: usize,
    pub module: usize,
    /// Text columns the square and a gap take.
    pub columns: usize,
}

/// The QR code's place on a crash screen of `width` by `height` pixels
/// at `scale` (`margin` unscaled pixels round the text), for a code of
/// `size` modules: 3 pixels a module at scale 1, 6 at scale 2 (a phone
/// reads it off the screen; a screenshot decodes). None when it would
/// leave less than 60 columns of text beside it or not fit down.
pub fn qr_place(width: usize, height: usize, scale: usize, margin: usize, size: usize) -> Option<QrPlace> {
    let module = 3 * scale.max(1);
    let side = (size + 8) * module;
    let x = width.checked_sub(margin * scale + side)?;
    let y = margin * scale;
    if y + side > height {
        return None;
    }
    let column = 6 * scale.max(1);
    let columns = (side + 2 * column).div_ceil(column);
    let text_columns = (width / scale.max(1)).saturating_sub(2 * margin) / 6;
    (text_columns >= columns + 60).then_some(QrPlace { x, y, side, module, columns })
}

/// The lines under the crash screen's text that give the short form
/// (`short`, #485) to type when the QR code cannot be read, wrapped at
/// `columns`.
pub fn short_lines(short: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(20);
    let mut lines = vec![String::from("To report it: scan the code, or send this line (github.com/bkielbasa/otw/issues):")];
    let chars: Vec<char> = short.chars().collect();
    lines.extend(chars.chunks(columns).map(|chunk| chunk.iter().collect::<String>()));
    lines
}

/// The x64 registers of a CPU exception's frame, by name, for a report.
pub fn x64_registers(gpr: &[u64; 16], rip: u64, rflags: u64, cr2: u64, error: u64) -> Vec<(&'static str, u64)> {
    const NAMES: [&str; 16] = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
    let mut registers = vec![("rip", rip), ("rfl", rflags), ("cr2", cr2), ("err", error)];
    registers.extend(NAMES.iter().zip(gpr.iter()).map(|(&name, &value)| (name, value)));
    registers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_name_the_function_an_address_is_in() {
        let symbols = Symbols::parse("OTW-SYMBOLS 12cea600\n2000 otw_baremetal::fatal\n1000 efi_main\n2400 rust_begin_unwind\nbroken line\n").unwrap();
        assert_eq!(symbols.timestamp, 0x12CE_A600);
        assert_eq!(symbols.find(0x1000), Some(("efi_main", 0)));
        assert_eq!(symbols.find(0x23FF), Some(("otw_baremetal::fatal", 0x3FF)));
        assert_eq!(symbols.find(0x9999), Some(("rust_begin_unwind", 0x7599)));
        assert_eq!(symbols.find(0xFFF), None);
        assert_eq!(Symbols::parse("not a symbol file"), None);
    }

    #[test]
    fn only_the_running_build_s_symbol_file_is_used() {
        // KERNEL.SYM, STAGED.SYM, PREVIOUS.SYM after an update: the old
        // kernel's KERNEL.SYM is left when the power went between the
        // kernel's write and its symbols'.
        let old = b"OTW-SYMBOLS 00000001\n1000 old_kernel::fatal\n".as_slice();
        let new = b"OTW-SYMBOLS 00000002\n1000 new_kernel::fatal\n".as_slice();
        let found = Symbols::own(2, [old, b"garbage".as_slice(), new]).unwrap();
        assert_eq!(found.find(0x1010), Some(("new_kernel::fatal", 0x10)));
        assert_eq!(Symbols::own(1, [old, new]).unwrap().find(0x1000), Some(("old_kernel::fatal", 0)));
        // None of them this build's: addresses only, never another's names.
        assert_eq!(Symbols::own(3, [old, new]), None);
        let report = Report::name_frames(&[0x1_0000_1010], 0x1_0000_0000, Symbols::own(3, [old, new]).as_ref());
        assert_eq!(report, vec![(0x1_0000_1010, None)]);
        let report = Report::name_frames(&[0x1_0000_1010], 0x1_0000_0000, Symbols::own(2, [old, new]).as_ref());
        assert_eq!(report, vec![(0x1_0000_1010, Some((String::from("new_kernel::fatal"), 0x10)))]);
    }

    #[test]
    fn the_linker_map_gives_the_code_symbols_demangled() {
        let map = " otw_kernel\n\n Timestamp is 12cea600 (Tue Jan  1 00:00:00 1980)\n\n Preferred load address is 0000000140000000\n\n Start         Length     Name                   Class\n 0001:00000000 00ca4e87H .text                   CODE\n\n  Address         Publics by Value              Rva+Base               Lib:Object\n\n 0000:00000000       __ImageBase                0000000140000000     <linker-defined>\n 0001:000000e4       otw_vector_0               00000001400010e4     otw_kernel.o\n 0001:0002c500       _RNvCs1zlYC9VdXls_10otw_kernel11kernel_main 000000014002d500     otw_kernel.o\n 0002:00006880       __xmm@7265666675426e6565726353656c6f73 0000000140cf1880     otw_kernel.o\n\n entry point at         0001:000d7d90\n\n Static symbols\n\n 0001:00001000       _RNvCs1zlYC9VdXls_10otw_kernel5fatal 0000000140002000     otw_kernel.o\n";
        let symbols = Symbols::from_map(map).unwrap();
        assert_eq!(symbols.timestamp, 0x12CE_A600);
        assert_eq!(
            symbols.entries,
            vec![(0x10E4, String::from("otw_vector_0")), (0x2000, String::from("otw_kernel::fatal")), (0x2D500, String::from("otw_kernel::kernel_main"))]
        );
        // The file it is written to reads back the same.
        assert_eq!(Symbols::parse(&symbols.text()), Some(symbols));
        assert_eq!(Symbols::from_map("no timestamp"), None);
    }

    #[test]
    fn the_next_start_offers_the_report_with_its_reason() {
        let (title, text, path) = offer(&report().text());
        assert_eq!(title, "OTW stopped unexpectedly");
        assert!(text.contains("Reason: panicked at baremetal/src/desktop.rs:10:5: forced by OTW_TEST_PANIC\n"), "{text}");
        assert!(text.contains("C:\\OTW\\CRASH.TXT"), "{text}");
        assert_eq!(path, vec!["OTW", "CRASH.TXT"]);
        assert!(offer("garbage").1.contains("Reason: unknown"));
    }

    #[test]
    fn the_log_ring_keeps_the_last_whole_lines() {
        let mut ring = LogRing::<64>::new();
        assert!(ring.tail(5).is_empty());
        ring.push(b"first\nsecond\n");
        assert_eq!(ring.tail(5), vec!["first", "second"]);
        for i in 0..20 {
            ring.push(format!("line {i}\n").as_bytes());
        }
        let tail = ring.tail(3);
        assert_eq!(tail, vec!["line 17", "line 18", "line 19"]);
        // Everything kept is whole lines: the one cut by the ring is gone.
        let all = ring.tail(100);
        assert!(all.iter().all(|line| line.starts_with("line ")), "{all:?}");
        // A piece longer than the ring: its end.
        ring.push(&[b'x'; 100]);
        ring.push(b"\nlast\n");
        assert_eq!(ring.tail(1), vec!["last"]);
    }

    fn report() -> Report {
        let symbols = Symbols::parse("OTW-SYMBOLS 1\n1000 otw_baremetal::fatal\n2000 otw_baremetal::desktop::run\n").unwrap();
        Report {
            reason: String::from("panicked at baremetal/src/desktop.rs:10:5: forced by OTW_TEST_PANIC"),
            cpu: 1,
            version: String::from("0.4.0"),
            uptime_ms: 12_345,
            registers: x64_registers(&[0; 16], 0x10_1010, 0x246, 0, 0),
            frames: Report::name_frames(&[0x10_1010, 0x10_2020, 0x10_9000_0000, 0x5000], 0x10_0000, Some(&symbols)),
            image_base: 0x10_0000,
            log: (0..30).map(|i| format!("OTW kernel: line {i}")).collect(),
        }
    }

    #[test]
    fn the_report_text_has_the_reason_cpu_registers_named_stack_and_log() {
        let text = report().text();
        assert!(text.starts_with("OTW has stopped.\n\nReason: panicked at baremetal/src/desktop.rs:10:5: forced by OTW_TEST_PANIC\nCPU: 1\nVersion: 0.4.0\nRunning for: 12.345 s\n"), "{text}");
        assert!(text.contains("rip 0000000000101010  rfl 0000000000000246"), "{text}");
        assert!(text.contains("#0  0x0000000000101010 otw_baremetal::fatal+0x10\n"), "{text}");
        assert!(text.contains("#1  0x0000000000102020 otw_baremetal::desktop::run+0x20\n"), "{text}");
        // Past the image's 4 GiB of RVAs: no name; below it: no offset.
        assert!(text.contains("#2  0x0000001090000000 otw-kernel.efi+0x108ff00000\n"), "{text}");
        assert!(text.contains("#3  0x0000000000005000\n"), "{text}");
        assert!(text.ends_with("  OTW kernel: line 29\n"), "{text}");
    }

    #[test]
    fn frames_without_this_build_s_symbols_are_image_offsets() {
        let frames = Report::name_frames(&[0x10_1010], 0x10_0000, None);
        let report = Report { frames, image_base: 0x10_0000, ..Report::default() };
        assert!(report.text().contains("#0  0x0000000000101010 otw-kernel.efi+0x1010\n"));
        assert!(Report::default().text().contains("Stack:\n  (could not be followed)\n"));
    }

    #[test]
    fn the_screen_fits_the_stack_and_the_log_with_the_footer_at_the_bottom() {
        let footer = vec![String::from("The report was saved."), String::from("Restart the machine to continue.")];
        let lines = report().screen_lines(60, 30, &footer);
        assert_eq!(lines.len(), 30);
        assert!(lines.iter().all(|line| line.chars().count() <= 60));
        assert_eq!(lines[0], "OTW has stopped.");
        assert_eq!(&lines[28..], &footer[..]);
        assert!(lines.iter().any(|line| line.ends_with("otw_baremetal::desktop::run+0x20")));
        let log_at = lines.iter().position(|line| line == "Last lines of the log:").unwrap();
        // The newest log lines, ending just above the footer.
        assert!(lines[log_at + 1..28].iter().filter(|l| !l.is_empty()).all(|l| l.starts_with("OTW kernel: line ")));
        assert!(lines[..28].iter().any(|line| line == "OTW kernel: line 29"));
        // A small screen: still the reason and the footer.
        let small = report().screen_lines(40, 12, &footer);
        assert_eq!(small.len(), 12);
        assert_eq!(small[2], "panicked at baremetal/src/desktop.rs:10:");
        assert_eq!(&small[10..], &footer[..]);
    }

    #[test]
    fn the_qr_code_goes_top_right_and_says_how_many_columns_it_takes() {
        // 1024x768 at scale 1, a version 9 code (53 modules).
        let place = qr_place(1024, 768, 1, 12, 53).unwrap();
        assert_eq!(place, QrPlace { x: 1024 - 12 - 183, y: 12, side: 183, module: 3, columns: 33 });
        // 1920x1080 at scale 2: twice the size, the same columns.
        let place = qr_place(1920, 1080, 2, 12, 53).unwrap();
        assert_eq!((place.x, place.y, place.side, place.module, place.columns), (1920 - 24 - 366, 24, 366, 6, 33));
        // Too narrow or too low a screen: no code.
        assert_eq!(qr_place(500, 768, 1, 12, 53), None);
        assert_eq!(qr_place(1024, 150, 1, 12, 53), None);
    }

    #[test]
    fn the_short_form_is_wrapped_under_a_line_that_says_what_it_is() {
        let lines = short_lines(&"a".repeat(50), 20);
        assert!(lines[0].starts_with("To report it: scan the code"));
        assert_eq!(&lines[1..], &["a".repeat(20), "a".repeat(20), "a".repeat(10)]);
    }

    #[test]
    fn the_columns_beside_the_qr_code_are_left_free_above_the_footer() {
        let footer = vec!["f".repeat(100)];
        let lines = report().screen_lines_beside(100, 30, &footer, 40);
        assert_eq!(lines.len(), 30);
        assert!(lines[..29].iter().all(|line| line.chars().count() <= 60), "{lines:?}");
        // The reason wraps at the narrower width.
        assert_eq!(lines[2], "panicked at baremetal/src/desktop.rs:10:5: forced by OTW_TES");
        assert_eq!(lines[29], footer[0]);
        assert_eq!(report().screen_lines_beside(100, 30, &footer, 0), report().screen_lines(100, 30, &footer));
    }
}
