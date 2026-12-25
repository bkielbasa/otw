//! A 64-bit program's pointers to the mailslot calls take them whole
//! (#2103): the name (a W or an A string above 4 GiB, its low half
//! often 0, which a cut argument read as NULL), the attributes, the
//! GetMailslotInfo outs and the ReadFile / WriteFile buffers and counts.
//! Nothing is read or written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{kobj, nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const A: u64 = 0x9_0000_0000;
const B: u64 = 0xA_0000_0000;
const C: u64 = 0xB_0000_0000;
const D: u64 = 0xC_0000_0000;
const E: u64 = 0xD_0000_0000;
const F: u64 = 0xE_0000_0000;
const G: u64 = 0xF_0000_0000;

const GENERIC_WRITE: u64 = 0x4000_0000;
const OPEN_EXISTING: u64 = 3;
const FILE_SHARE_READ: u64 = 1;
const INVALID: u64 = u64::MAX;
const MAILSLOT_NO_MESSAGE: u32 = u32::MAX;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn attributes(m: &mut High, at: u64, inherit: bool) {
    let _ = m.write_bytes_at(at, &[0; 24]);
    let _ = m.write_u32_at(at, 24);
    let _ = m.write_u32_at(at + 16, u32::from(inherit));
}

fn inheritable(ctx: &ApiContext, handle: u64) -> bool {
    let me = ctx.shared.borrow().pid;
    kobj::with(|k| k.inheritable(me).contains(&(handle as u32)))
}

fn fill(m: &mut High, at: u64) {
    let _ = m.write_u32_at(at, 0xAAAA_AAAA);
}

#[test]
fn a_mailslot_is_created_opened_and_asked_about_through_pointers_above_4_gib() {
    let (ctx, mut m) = x64();
    // A W name at 0x9_0000_0000: its low half is 0, as NULL.
    let name: Vec<u16> = "\\\\.\\mailslot\\otw2103w".encode_utf16().collect();
    unicode::write_wide_at(&mut m, A, &name, true);
    attributes(&mut m, B, true);
    let slot = call(&ctx, &mut m, "CreateMailslotW", &[A, 64, 0, B]);
    assert_ne!(slot, INVALID, "error {}", error(&ctx));
    assert!(inheritable(&ctx, slot), "the attributes at the whole address");
    // The same name again: it exists.
    assert_eq!(call(&ctx, &mut m, "CreateMailslotW", &[A, 64, 0, 0]), INVALID);
    assert_eq!(error(&ctx), 183);
    // An A name, a plain slot.
    let mut ansi = b"\\\\.\\mailslot\\otw2103a".to_vec();
    ansi.push(0);
    let _ = m.write_bytes_at(C, &ansi);
    let plain = call(&ctx, &mut m, "CreateMailslotA", &[C, 0, 0, 0]);
    assert_ne!(plain, INVALID, "error {}", error(&ctx));
    assert!(!inheritable(&ctx, plain));
    // Opened to write by the A name (low half 0), and by the W name,
    // with attributes.
    let writer = call(&ctx, &mut m, "CreateFileA", &[C, GENERIC_WRITE, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0]);
    assert_ne!(writer, INVALID, "error {}", error(&ctx));
    assert!(!inheritable(&ctx, writer));
    let wide_writer = call(&ctx, &mut m, "CreateFileW", &[A, GENERIC_WRITE, FILE_SHARE_READ, B, OPEN_EXISTING, 0, 0]);
    assert_ne!(wide_writer, INVALID, "error {}", error(&ctx));
    assert!(inheritable(&ctx, wide_writer), "the writer's attributes");
    // The name of a mailslot nobody made.
    let mut missing = b"\\\\.\\mailslot\\otw2103none".to_vec();
    missing.push(0);
    let _ = m.write_bytes_at(D, &missing);
    assert_eq!(call(&ctx, &mut m, "CreateFileA", &[D, GENERIC_WRITE, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0]), INVALID);
    assert_eq!(error(&ctx), 2);
    // A NULL name is the whole value: a CreateMailslot of one is not found.
    assert_eq!(call(&ctx, &mut m, "CreateMailslotW", &[0, 0, 0, 0]), INVALID);
    assert_eq!(error(&ctx), 3);
    // GetMailslotInfo: nothing waiting; the four outs, each with a low half
    // of 0, written whole.
    for at in [E, F, G, HEAP + 0x1_0000_0000] {
        fill(&mut m, at);
    }
    assert_eq!(call(&ctx, &mut m, "GetMailslotInfo", &[plain, E, F, G, HEAP + 0x1_0000_0000]), 1);
    assert_eq!(m.read_u32_at(E), Some(0));
    assert_eq!(m.read_u32_at(F), Some(MAILSLOT_NO_MESSAGE));
    assert_eq!(m.read_u32_at(G), Some(0));
    assert_eq!(m.read_u32_at(HEAP + 0x1_0000_0000), Some(0));
    // A message written through a buffer and a count above 4 GiB.
    let _ = m.write_bytes_at(HEAP + 0x2_0000_0000, b"slot!");
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[writer, HEAP + 0x2_0000_0000, 5, D, 0]), 1);
    assert_eq!(m.read_u32_at(D), Some(5));
    for at in [F, G] {
        fill(&mut m, at);
    }
    assert_eq!(call(&ctx, &mut m, "GetMailslotInfo", &[plain, 0, F, G, 0]), 1);
    assert_eq!(m.read_u32_at(F), Some(5), "the next message's size");
    assert_eq!(m.read_u32_at(G), Some(1), "one message");
    // Read through a buffer and a count above 4 GiB.
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[plain, HEAP + 0x3_0000_0000, 16, D, 0]), 1, "error {}", error(&ctx));
    assert_eq!(m.read_bytes_at(HEAP + 0x3_0000_0000, 5).unwrap(), b"slot!");
    assert_eq!(m.read_u32_at(D), Some(5));
    // A write to a read handle at once fails, its count whole zero.
    fill(&mut m, D);
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[plain, HEAP + 0x2_0000_0000, 5, D, 0]), 0);
    assert_eq!(m.read_u32_at(D), Some(0));
    low_half_untouched(&m);
}
