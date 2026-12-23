//! sa1609.c round ar1633 replayed line for line (`testdata/
//! sa1609-ar1633-windows.txt`, the 64-bit lines that differ in
//! `sa1609-ar1633-x64-windows.txt`; run 51319864037, Windows Server 2025,
//! its 2022 runner alike): each VarDec*, VarCy*, VarR8Round, VarR8Pow,
//! VarR4CmpR8, VarBstrCat and VarBstrCmp call with its arguments as the
//! probe printed them, called as a 32- and a 64-bit program calls it. Not
//! kept: DECIMALs with a scale above 28 or a sign byte other than 0 and
//! 0x80 (32- and 64-bit Windows disagree on them), and the calls that
//! crashed on Windows (a NULL result pointer). Skipped: the Swedish
//! order of "ä" and "ae" (#1650).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{call, context, parse_value, show, Probe};
use super::value::*;

/// The kept lines for a process of `ptr` bytes' pointers.
fn kept(ptr: u32) -> Vec<String> {
    let mut lines: Vec<String> = include_str!("testdata/sa1609-ar1633-windows.txt").lines().map(str::to_string).collect();
    if ptr == 8 {
        for line in include_str!("testdata/sa1609-ar1633-x64-windows.txt").lines() {
            let (at, text) = line.strip_prefix('@').and_then(|l| l.split_once(' ')).unwrap();
            lines[at.parse::<usize>().unwrap() - 1] = text.to_string();
        }
    }
    lines
}

/// The functions whose HRESULT is the answer (no result pointer).
fn compares(name: &str) -> bool {
    name.contains("Cmp")
}

/// The first argument of `text` as the program passes it (a DECIMAL or a
/// BSTR made in guest memory and its pointer, noted in `made`; anything
/// else its bits), and the text after it.
fn argument<'t>(probe: &mut Probe, text: &'t str, made: &mut Vec<(u64, bool)>) -> (u64, &'t str) {
    let mut mem = probe.mem();
    let (token, after) = text.split_once(' ').unwrap_or((text, ""));
    let (kind, v) = token.split_once(':').unwrap();
    let raw = match kind {
        "I4" => v.parse::<i32>().unwrap() as u32 as u64,
        "I8" => v.parse::<i64>().unwrap() as u64,
        "UI4" => v.parse::<u32>().unwrap().into(),
        "S" if v == "NULL" => 0,
        _ => {
            let (value, rest) = parse_value(text);
            let raw = match value {
                Value::Dec(d) => {
                    let at = mem.alloc(16);
                    let mut bytes = [0u8; 16];
                    bytes[2..].copy_from_slice(&d.to_bytes());
                    mem.write(at, &bytes);
                    made.push((at, false));
                    at
                }
                Value::Str(None) => 0,
                Value::Str(Some(units)) => {
                    let at = mem.alloc_bstr(&units);
                    made.push((at, true));
                    at
                }
                Value::Cy(c) => c as u64,
                Value::R8(x) => x.to_bits(),
                Value::R4(x) => u64::from(x.to_bits()),
                other => panic!("argument {other:?}"),
            };
            return (raw, rest);
        }
    };
    (raw, after)
}

/// What the call gives back, as the probe prints it.
fn result(probe: &mut Probe, name: &str, out: u64) -> String {
    let mut mem = probe.mem();
    if name.starts_with("VarDec") {
        let bytes = mem.read(out, 16);
        return show(&Value::Dec(Decimal::from_bytes(&bytes)));
    }
    if name.starts_with("VarCy") {
        return show(&Value::Cy(mem.u64(out) as i64));
    }
    if name == "VarBstrCat" {
        let at = mem.ptr_at(out);
        let text = show(&Value::Str(mem.bstr(at)));
        let bytes = mem.u32(at - 4);
        mem.free_bstr(at);
        return format!("{text} B:{bytes}");
    }
    show(&Value::R8(f64::from_bits(mem.u64(out))))
}

fn replay(ptr: u32) {
    let ctx = context(ptr);
    let mut probe = Probe::new(&ctx, ptr);
    let out = probe.mem().alloc(16);
    let (mut bad, mut total) = (Vec::new(), 0);
    for line in kept(ptr) {
        // OTW's collation has no Swedish tailoring yet (#1650).
        if line.contains("UI4:1053 ") && line.contains(r#"S:"\u00E4" S:"ae""#) {
            continue;
        }
        total += 1;
        let (call_text, want) = line.split_once(" -> ").unwrap();
        let got = if let Some(rest) = call_text.strip_prefix("ar odd VarBstrCat ") {
            // BSTRs of 3 and 2 bytes (SysAllocStringByteLen).
            let mut args = Vec::new();
            for token in rest.split(' ') {
                let n: u32 = token.strip_prefix("B:").unwrap().parse().unwrap();
                let mut mem = probe.mem();
                let at = mem.alloc(n + 6) + 4;
                mem.put_u32(at - 4, n);
                mem.write(at, &vec![b'a'; n as usize]);
                args.push(at);
            }
            args.push(out);
            let hr = call(&mut probe, "VarBstrCat", &args) as u32;
            let mut mem = probe.mem();
            let at = mem.ptr_at(out);
            format!("{hr:08x} B:{}", mem.u32(at - 4))
        } else {
            let rest = call_text.strip_prefix("ar ").unwrap();
            let (name, mut text) = rest.split_once(' ').unwrap();
            let (mut args, mut made) = (Vec::new(), Vec::new());
            while !text.is_empty() {
                let (raw, rest) = argument(&mut probe, text, &mut made);
                args.push(raw);
                text = rest.trim_start();
            }
            if !compares(name) {
                probe.mem().write(out, &[0; 16]);
                args.push(out);
            }
            let hr = call(&mut probe, name, &args) as u32;
            let got = if hr & 0x8000_0000 != 0 || compares(name) { format!("{hr:08x} -") } else { format!("{hr:08x} {}", result(&mut probe, name, out)) };
            let mut mem = probe.mem();
            for (at, bstr) in made {
                if bstr {
                    mem.free_bstr(at);
                } else {
                    mem.free(at);
                }
            }
            got
        };
        if got != want {
            bad.push(format!("{line}\n    got {got}"));
        }
    }
    assert!(total > 4000, "{total} lines");
    assert!(bad.is_empty(), "ptr {ptr}: {} of {total} lines differ:\n{}", bad.len(), bad.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn arithmetic_answers_as_windows_does_32() {
    replay(4);
}

#[test]
fn arithmetic_answers_as_windows_does_64() {
    replay(8);
}
