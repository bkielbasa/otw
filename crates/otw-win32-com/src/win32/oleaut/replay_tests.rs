//! The probe's conversions replayed line for line: each `ct` line (a
//! VARIANT, a locale, flags and a type for VariantChangeTypeEx), each
//! `fn` line (a Var*From* function) and each `ord` line (an export's
//! ordinal) of `testdata/sa1609-windows.txt`, as Windows Server 2025 and
//! 2022 printed them in 32- and 64-bit processes (sa1609.c rounds ct, fn,
//! ord, r3 and r4; runs 51309562041, 51310168241 and 51316178339). The dates without a
//! year were read in 2026, which the replay takes for the clock's year.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{call, context, kept, parse_value, show, Probe};
use super::value::*;
use super::variant::FixedYear;

/// The lines that did not come out as on Windows, as `got` against
/// `want`, for an assertion that names the first few.
fn check(name: &str, mismatches: &[String], total: usize) {
    assert!(total > 0, "{name}: no lines");
    assert!(mismatches.is_empty(), "{name}: {} of {total} lines differ:\n{}", mismatches.len(), mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

fn setup(ptr: u32) -> crate::win32::ApiContext {
    let ctx = context(ptr);
    ctx.shared.borrow_mut().ext.get_mut::<FixedYear>().0 = Some(2026);
    ctx
}

/// The value a VARIANT holds after the call, as the probe prints it.
fn result_of(probe: &mut Probe, at: u64) -> String {
    let mut mem = probe.mem();
    let (vt, value) = read_variant(&mut mem, at);
    value.map_or_else(|| format!("VT:{vt}"), |v| show(&v))
}

fn ct_lines(ptr: u32) {
    let ctx = setup(ptr);
    let mut probe = Probe::new(&ctx, ptr);
    let size = variant_size(ptr);
    let (src, dst) = {
        let mut mem = probe.mem();
        (mem.alloc(size), mem.alloc(size))
    };
    let mut bad = Vec::new();
    let mut total = 0;
    for line in kept(ptr).iter().filter(|l| l.starts_with("ct ")) {
        total += 1;
        let rest = &line[3..];
        let lcid = u32::from_str_radix(&rest[..4], 16).unwrap();
        let flags = u64::from_str_radix(&rest[5..7], 16).unwrap();
        let (value, rest) = parse_value(&rest[8..]);
        let (to, rest) = rest.split_once(" -> ").unwrap();
        let to: u64 = to.parse().unwrap();
        {
            let mut mem = probe.mem();
            write_variant(&mut mem, src, &value);
            mem.put_u16(dst, VT_EMPTY);
        }
        let hr = call(&mut probe, "VariantChangeTypeEx", &[dst, src, u64::from(lcid), flags, to]) as u32;
        let got = format!("{hr:08x} {}", if hr & 0x8000_0000 == 0 { result_of(&mut probe, dst) } else { "-".into() });
        if got != rest {
            bad.push(format!("{line}\n    got {got}"));
        }
        let mut mem = probe.mem();
        super::variant::clear(&mut mem, dst);
        super::variant::clear(&mut mem, src);
    }
    check(&format!("ct ptr {ptr}"), &bad, total);
}

#[test]
fn variant_change_type_ex_converts_as_windows_does_32() {
    ct_lines(4);
}

#[test]
fn variant_change_type_ex_converts_as_windows_does_64() {
    ct_lines(8);
}

/// What a Var*From* function's result is, by the type it gives.
fn out_type(name: &str) -> u16 {
    super::conversion(name).unwrap().0
}

fn fn_lines(ptr: u32) {
    let ctx = setup(ptr);
    let mut probe = Probe::new(&ctx, ptr);
    let (out, text) = {
        let mut mem = probe.mem();
        (mem.alloc(16), mem.alloc(256))
    };
    let mut bad = Vec::new();
    let mut total = 0;
    for line in kept(ptr).iter().filter(|l| l.starts_with("fn ")) {
        total += 1;
        let mut parts = line[3..].splitn(4, ' ');
        let name = parts.next().unwrap();
        let lcid = u64::from_str_radix(parts.next().unwrap(), 16).unwrap();
        let flags = u64::from_str_radix(parts.next().unwrap(), 16).unwrap();
        let (value, rest) = parse_value(parts.next().unwrap());
        let want = rest.strip_prefix("-> ").unwrap();
        let (to, from) = super::conversion(name).unwrap();
        let first = {
            let mut mem = probe.mem();
            mem.write(out, &[0; 16]);
            match &value {
                Value::Str(Some(units)) => {
                    let mut bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                    bytes.extend([0, 0]);
                    mem.write(text, &bytes);
                    text
                }
                Value::Dec(d) => {
                    let mut bytes = [0u8; 16];
                    bytes[2..].copy_from_slice(&d.to_bytes());
                    mem.write(text, &bytes);
                    text
                }
                other => {
                    let bytes = scalar_bytes(other, &mut mem);
                    let mut eight = [0u8; 8];
                    eight[..bytes.len()].copy_from_slice(&bytes);
                    u64::from_le_bytes(eight)
                }
            }
        };
        let args: Vec<u64> = if from == VT_BSTR || to == VT_BSTR { vec![first, lcid, flags, out] } else { vec![first, out] };
        let hr = call(&mut probe, name, &args) as u32;
        let got = if hr & 0x8000_0000 != 0 {
            format!("{hr:08x} -")
        } else {
            let mut mem = probe.mem();
            let result = match out_type(name) {
                VT_DECIMAL => {
                    let bytes = mem.read(out, 16);
                    Value::Dec(Decimal::from_bytes(&bytes))
                }
                vt => {
                    let bytes = mem.read(out, 8);
                    scalar_from(vt, &bytes, &mut mem).unwrap()
                }
            };
            if let Value::Str(_) = result {
                let at = mem.ptr_at(out);
                mem.free_bstr(at);
            }
            format!("{hr:08x} {}", show(&result))
        };
        if got != want {
            bad.push(format!("{line}\n    got {got}"));
        }
    }
    check(&format!("fn ptr {ptr}"), &bad, total);
}

#[test]
fn var_from_functions_convert_as_windows_does_32() {
    fn_lines(4);
}

#[test]
fn var_from_functions_convert_as_windows_does_64() {
    fn_lines(8);
}

#[test]
fn exports_have_windows_ordinals() {
    for ptr in [4, 8] {
        let mut total = 0;
        for line in kept(ptr).iter().filter(|l| l.starts_with("ord ")) {
            let mut parts = line[4..].split(' ');
            let (name, ordinal) = (parts.next().unwrap(), parts.next().unwrap().parse::<u16>().unwrap());
            if let Some(&(at, _)) = super::ordinals::ORDINALS.iter().find(|(_, n)| *n == name) {
                assert_eq!(at, ordinal, "{name} (ptr {ptr})");
                total += 1;
            }
        }
        assert!(total > 200, "{total} ordinals checked");
    }
}

#[test]
fn every_ordinal_here_is_an_export_of_windows() {
    let lines = kept(4);
    for (ordinal, name) in super::ordinals::ORDINALS {
        assert!(lines.iter().any(|l| *l == format!("ord {name} {ordinal}")), "{name} {ordinal}");
    }
}
