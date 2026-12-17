//! The crash report's short form (#485): what the crash screen's QR code
//! and the line under it carry, for a user to send without copying the
//! screen by hand.
//!
//! `OTW1|<version>|<arch>|<build>|<frames>|<reason>|<checksum>`:
//! - `version`: OTW's version; `arch`: `x64` or `a64`;
//! - `build`: the kernel image's TimeDateStamp, hex (the symbol file and
//!   the linker map of the same build carry it);
//! - `frames`: the stack, innermost first, each the kernel image's RVA in
//!   hex (`-` for an address outside it), joined by `.`; a final `+` when
//!   frames were left out to fit;
//! - `reason`: the panic's message or the CPU exception, printable ASCII
//!   (`|` made `/`, white space a space, anything else `?`), cut to fit;
//! - `checksum`: CRC-32 of everything before it, hex.
//!
//! Nothing in it names the user or the machine: OTW's version and build,
//! the kernel's own code addresses and the reason only. It is at most
//! [`MAX`] bytes, which a version 9 code (53 modules) holds at level M.
//! [`Short::named`] (`otw-disk crash-stack`) turns it back into the
//! named stack with the build's symbols.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::fmt::Write;

use super::{Report, Symbols};

/// The longest short form: what a version 9 QR code holds at level M.
pub const MAX: usize = 180;
/// The most frames it gives.
const MAX_FRAMES: usize = 16;
/// Frames kept before the reason is cut.
const KEPT_FRAMES: usize = 8;
const MAGIC: &str = "OTW1";

/// A short form, read back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Short {
    pub version: String,
    pub arch: String,
    pub build: u32,
    /// Innermost first; None: outside the kernel's image.
    pub frames: Vec<Option<u32>>,
    /// Frames were left out (at the outer end).
    pub cut: bool,
    pub reason: String,
}

/// CRC-32 (IEEE 802.3, reflected, as zip and PNG use).
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

impl Short {
    /// The short form of `report`, from a kernel image of build `build`
    /// (its TimeDateStamp) on `arch`.
    pub fn of(report: &Report, build: u32, arch: &str) -> Short {
        let frames = report
            .frames
            .iter()
            .take(MAX_FRAMES)
            .map(|&(address, _)| address.checked_sub(report.image_base).and_then(|rva| u32::try_from(rva).ok()))
            .collect();
        Short {
            version: report.version.clone(),
            arch: String::from(arch),
            build,
            frames,
            cut: report.frames.len() > MAX_FRAMES,
            reason: report
                .reason
                .chars()
                .map(|c| match c {
                    '|' => '/',
                    // (A panic's message starts on a line of its own.)
                    c if c.is_whitespace() => ' ',
                    ' '..='~' => c,
                    _ => '?',
                })
                .collect(),
        }
    }

    fn body(&self) -> String {
        let mut frames: Vec<String> = self.frames.iter().map(|f| f.map_or(String::from("-"), |rva| format!("{rva:x}"))).collect();
        if self.cut {
            frames.push(String::from("+"));
        }
        format!("{MAGIC}|{}|{}|{:08x}|{}|{}|", self.version, self.arch, self.build, frames.join("."), self.reason)
    }

    /// As text, at most [`MAX`] bytes: frames left out from the outer end
    /// down to a few, then the reason cut, then more frames.
    pub fn text(&self) -> String {
        let mut short = self.clone();
        let fits = |s: &Short| s.body().len() + 8 <= MAX;
        while !fits(&short) && short.frames.len() > KEPT_FRAMES {
            short.frames.pop();
            short.cut = true;
        }
        while !fits(&short) && !short.reason.is_empty() {
            let over = short.body().len() + 8 - MAX;
            let keep = short.reason.len().saturating_sub(over);
            short.reason.truncate(keep);
        }
        while !fits(&short) && !short.frames.is_empty() {
            short.frames.pop();
            short.cut = true;
        }
        let body = short.body();
        format!("{body}{:08x}", crc32(body.as_bytes()))
    }

    /// A short form read back, its checksum right (spaces round it and
    /// line breaks inside it, as one typed or wrapped, left out).
    pub fn parse(text: &str) -> Option<Short> {
        let text: String = text.trim().chars().filter(|&c| c != '\n' && c != '\r').collect();
        let (body, sum) = text.rsplit_once('|')?;
        let body = format!("{body}|");
        if u32::from_str_radix(sum, 16).ok()? != crc32(body.as_bytes()) {
            return None;
        }
        let mut fields = body.splitn(6, '|');
        if fields.next()? != MAGIC {
            return None;
        }
        let version = String::from(fields.next()?);
        let arch = String::from(fields.next()?);
        let build = u32::from_str_radix(fields.next()?, 16).ok()?;
        let mut cut = false;
        let mut frames = Vec::new();
        for frame in fields.next()?.split('.').filter(|f| !f.is_empty()) {
            match frame {
                "+" => cut = true,
                "-" => frames.push(None),
                rva => frames.push(Some(u32::from_str_radix(rva, 16).ok()?)),
            }
        }
        let reason = String::from(fields.next()?.strip_suffix('|')?);
        Some(Short { version, arch, build, frames, cut, reason })
    }

    /// The report it came from, as far as it goes: the reason and the
    /// stack, named from `symbols` (when they are this build's: else the
    /// frames are offsets in the image, and a line says so).
    pub fn named(&self, symbols: Option<&Symbols>) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "OTW {} ({}, kernel build {:08x}) stopped.", self.version, self.arch, self.build);
        let _ = writeln!(out, "Reason: {}", self.reason);
        let symbols = match symbols {
            Some(s) if s.timestamp == self.build => Some(s),
            Some(s) => {
                let _ = writeln!(out, "(The symbols are build {:08x}'s, not this one's: frames are not named.)", s.timestamp);
                None
            }
            None => None,
        };
        let _ = writeln!(out, "Stack:");
        for (index, frame) in self.frames.iter().enumerate() {
            match (frame, symbols.and_then(|s| s.find((*frame)?))) {
                (Some(rva), Some((name, offset))) => _ = writeln!(out, "  #{index:<2} otw-kernel.efi+{rva:#x} {name}+{offset:#x}"),
                (Some(rva), None) => _ = writeln!(out, "  #{index:<2} otw-kernel.efi+{rva:#x}"),
                (None, _) => _ = writeln!(out, "  #{index:<2} (outside the kernel's image)"),
            }
        }
        if self.cut {
            let _ = writeln!(out, "  (more frames were left out)");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(frames: usize, reason: &str) -> Report {
        let base = 0x1_4000_0000u64;
        let mut addresses: Vec<u64> = (0..frames as u64).map(|i| base + 0x1000 + i * 0x123).collect();
        if frames > 2 {
            addresses[2] = 0x5000;
        }
        Report {
            reason: String::from(reason),
            version: String::from("0.4.0"),
            frames: Report::name_frames(&addresses, base, None),
            image_base: base,
            ..Report::default()
        }
    }

    #[test]
    fn crc32_is_the_standard_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn the_short_form_reads_back_as_it_was() {
        let short = Short::of(&report(4, "panicked at baremetal/src/crash.rs:10:5: forced | by OTW_TEST_PANIC"), 0x12CE_A600, "x64");
        let text = short.text();
        assert!(text.starts_with("OTW1|0.4.0|x64|12cea600|1000.1123.-.1369|panicked at baremetal/src/crash.rs:10:5: forced / by OTW_TEST_PANIC|"), "{text}");
        assert_eq!(text.len(), text.rsplit_once('|').unwrap().0.len() + 9);
        let back = Short::parse(&text).unwrap();
        assert_eq!(back, short);
        // Typed with a line break where the screen wrapped it.
        let (a, b) = text.split_at(40);
        assert_eq!(Short::parse(&format!("  {a}\n{b}\n")), Some(short));
    }

    #[test]
    fn a_wrong_checksum_or_magic_is_not_read() {
        let text = Short::of(&report(2, "x"), 1, "a64").text();
        let mut broken = text.clone().into_bytes();
        broken[20] ^= 1;
        assert_eq!(Short::parse(&String::from_utf8(broken).unwrap()), None);
        assert_eq!(Short::parse("OTW2|0.4.0|x64|1||x|00000000"), None);
        assert_eq!(Short::parse("nothing"), None);
    }

    #[test]
    fn a_long_report_is_cut_to_the_limit_frames_first_then_the_reason() {
        // Many frames: the outer ones go, marked.
        let short = Short::of(&report(40, "short reason"), 7, "x64");
        let text = short.text();
        assert!(text.len() <= MAX, "{}", text.len());
        let back = Short::parse(&text).unwrap();
        assert!(back.cut);
        assert_eq!(back.reason, "short reason");
        assert_eq!(&back.frames[..], &short.frames[..back.frames.len()]);
        assert!(back.frames.len() >= KEPT_FRAMES);
        // A long reason too: some frames stay, the reason is cut.
        let long = "x".repeat(500);
        let text = Short::of(&report(40, &long), 7, "x64").text();
        assert_eq!(text.len(), MAX);
        let back = Short::parse(&text).unwrap();
        assert_eq!(back.frames.len(), KEPT_FRAMES);
        assert!(back.reason.len() > 40 && long.starts_with(&back.reason));
        // Non-ASCII in the reason: a question mark each.
        assert_eq!(Short::of(&report(1, "zażółć"), 1, "x64").reason, "za????");
        assert_eq!(Short::of(&report(1, "panicked at x.rs:1:5:\nforced\t!"), 1, "x64").reason, "panicked at x.rs:1:5: forced !");
    }

    #[test]
    fn it_fits_a_version_9_code_at_level_m() {
        let text = Short::of(&report(40, &"y".repeat(500)), 7, "x64").text();
        let code = super::super::qr::QrCode::encode(text.as_bytes(), super::super::qr::Ecc::Medium).unwrap();
        assert!(code.version <= 9, "{}", code.version);
    }

    #[test]
    fn the_named_stack_comes_back_with_this_build_s_symbols() {
        let short = Short::parse(&Short::of(&report(4, "forced"), 0x12CE_A600, "x64").text()).unwrap();
        let symbols = Symbols::parse("OTW-SYMBOLS 12cea600\n1000 otw_baremetal::crash::force\n1300 core::panicking::panic\n").unwrap();
        let named = short.named(Some(&symbols));
        assert_eq!(
            named,
            "OTW 0.4.0 (x64, kernel build 12cea600) stopped.\nReason: forced\nStack:\n  #0  otw-kernel.efi+0x1000 otw_baremetal::crash::force+0x0\n  #1  otw-kernel.efi+0x1123 otw_baremetal::crash::force+0x123\n  #2  (outside the kernel's image)\n  #3  otw-kernel.efi+0x1369 core::panicking::panic+0x69\n"
        );
        // Another build's symbols name nothing.
        let other = Symbols { timestamp: 1, ..symbols };
        let named = short.named(Some(&other));
        assert!(named.contains("not this one's") && named.contains("#0  otw-kernel.efi+0x1000\n"), "{named}");
    }
}
