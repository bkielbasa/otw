//! Every argument count OTW gives a Win32 function against the Win32
//! metadata's (#2127): a 32-bit stdcall function pops its arguments'
//! stack dwords, so a count that is not the metadata's moves the
//! program's stack pointer and corrupts its frame; a 64-bit call reads
//! one register or stack slot per argument. The tables are
//! `scripts/win32-metadata/x64-args.txt` (one letter per argument) and
//! `x86-args.txt` (the x86 calls that are not one stdcall dword per
//! argument); `arg-counts-allowed.txt` lists the differences that stay,
//! each with its reason, and `scripts/arg-counts.py` turns the counts
//! this test writes (`OTW_ARG_COUNTS_OUT=FILE`) into the list of
//! differences.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::SystemCalls;
use crate::win32::ApiContext;

const X64_ARGS: &str = include_str!("../../scripts/win32-metadata/x64-args.txt");
const X86_ARGS: &str = include_str!("../../scripts/win32-metadata/x86-args.txt");
const ALLOWED: &str = include_str!("../../scripts/win32-metadata/arg-counts-allowed.txt");

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter(|line| !line.starts_with('#') && !line.trim().is_empty()).map(|line| line.split_whitespace().collect())
}

/// What the metadata says of one function: its x64 arguments (None: x64
/// has no such function), its x86 dwords and convention (None: x86 has
/// none).
struct Expected {
    dll: String,
    name: String,
    x64: Option<usize>,
    x86: Option<(usize, char)>,
}

fn expected() -> Vec<Expected> {
    let mut found: Vec<Expected> = Vec::new();
    let mut at = std::collections::HashMap::new();
    for row in rows(X64_ARGS) {
        let count = if row[2] == "." { 0 } else { row[2].len() };
        at.insert((row[0].to_string(), row[1].to_string()), found.len());
        found.push(Expected { dll: row[0].into(), name: row[1].into(), x64: Some(count), x86: Some((count, 's')) });
    }
    for row in rows(X86_ARGS) {
        let x86 = if row[2] == "-" { None } else { Some((row[2].parse().expect("a count"), row[3].chars().next().expect("a convention"))) };
        let key = (row[0].to_string(), row[1].to_string());
        match at.get(&key) {
            Some(&i) => found[i].x86 = x86,
            None => found.push(Expected { dll: key.0, name: key.1, x64: None, x86 }),
        }
    }
    found
}

/// The allowed differences: (arch, dll, name, OTW's count).
fn allowed() -> Vec<(String, String, String, usize)> {
    rows(ALLOWED).map(|row| (row[0].to_string(), row[1].to_string(), row[2].to_string(), row[3].parse().expect("a count"))).collect()
}

#[test]
fn every_argument_count_is_the_win32_metadatas() {
    let ctx32 = ApiContext::default();
    let ctx64 = ApiContext::default();
    ctx64.shared.borrow_mut().x64 = true;
    let allowed = allowed();
    let is_allowed = |arch: &str, dll: &str, name: &str, count: usize| {
        allowed.iter().any(|(a, d, n, c)| a == arch && d == dll && n == name && *c == count)
    };
    let mut dump = String::new();
    let mut wrong = Vec::new();
    for function in expected() {
        let import = ImportName::ByName(function.name.clone());
        let otw32 = function.x86.and_then(|_| ctx32.arg_count(&function.dll, &import));
        let otw64 = function.x64.and_then(|_| ctx64.arg_count64(&function.dll, &import));
        if otw32.is_none() && otw64.is_none() {
            continue;
        }
        let shown = |count: Option<usize>| count.map_or("-".to_string(), |c| c.to_string());
        dump += &format!("{} {} {} {}\n", function.dll, function.name, shown(otw32), shown(otw64));
        // A cdecl or varargs function pops nothing: its count is only
        // what OTW reads.
        if let (Some(count), Some((dwords, 's'))) = (otw32, function.x86) {
            if count != dwords && !is_allowed("x86", &function.dll, &function.name, count) {
                wrong.push(format!("x86 {} {} {count} (metadata {dwords})", function.dll, function.name));
            }
        }
        if let (Some(count), Some(args), Some((_, convention))) = (otw64, function.x64, function.x86.or(Some((0, 's')))) {
            if convention != 'v' && count != args && !is_allowed("x64", &function.dll, &function.name, count) {
                wrong.push(format!("x64 {} {} {count} (metadata {args})", function.dll, function.name));
            }
        }
    }
    if let Some(path) = std::env::var_os("OTW_ARG_COUNTS_OUT") {
        std::fs::write(path, dump).expect("the counts written");
    }
    assert!(wrong.is_empty(), "{} argument counts are not the metadata's (scripts/arg-counts.py lists them):\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_allowed_difference_is_one_and_has_its_reason() {
    for row in rows(ALLOWED) {
        assert!(row.len() > 4, "{row:?} has no reason");
        assert!(row[0] == "x86" || row[0] == "x64", "{row:?}");
    }
}
