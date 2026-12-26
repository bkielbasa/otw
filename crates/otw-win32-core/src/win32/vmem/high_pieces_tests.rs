//! A high reservation's decommitted parts (#2341): reserved for a query,
//! outside the working set, told to the memory as a decommit, and
//! committed again as a commit the kernel can charge (or refuse).

use super::super::charge_tests::Counting;
use super::super::*;

const GIB: u64 = 1 << 30;
const P: u64 = PAGE as u64;

/// A reservation of 4 GiB with the megabyte at 16 MiB committed.
fn cage(space: &mut Counting) -> (ApiContext, u64, u64) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let base = reserve_high(&ctx, space, 0, 4 * GIB, MEM_RESERVE, 0x04).unwrap();
    let at = base + 0x100_0000;
    assert_eq!(commit_high(&ctx, space, at, 0x10_0000), Ok(at));
    (ctx, base, at)
}

/// VirtualQuery's size and state at `address`.
fn run(ctx: &ApiContext, address: u64) -> (u64, u32) {
    let values = query_high(ctx, address).unwrap();
    (values[3], values[4] as u32)
}

#[test]
fn a_new_piece_is_a_piece_and_a_decommit_a_decommit() {
    let mut space = Counting::new(true);
    let (ctx, _, at) = cage(&mut space);
    assert_eq!(space.pieces, [(at, 0x10_0000)]);
    assert!(space.committed.is_empty(), "the piece is charged where it is made");
    decommit_high(&ctx, &mut space, at + 0x1_0000, 0x2_0000);
    assert_eq!(space.decommitted, [(at + 0x1_0000, 0x2_0000)]);
    assert!(space.discarded.is_empty(), "a discard would keep the charge");
    assert_eq!(space.written, 0);
    // Decommitted again, and with more around it: only what is still
    // committed is told.
    decommit_high(&ctx, &mut space, at + 0x1_0000, 0x2_0000);
    assert_eq!(space.decommitted.len(), 1);
    decommit_high(&ctx, &mut space, at, 0x4_0000);
    assert_eq!(space.decommitted[1..], [(at, 0x1_0000), (at + 0x3_0000, 0x1_0000)]);
}

#[test]
fn decommitted_pages_are_reserved_for_a_query() {
    let mut space = Counting::new(true);
    let (ctx, base, at) = cage(&mut space);
    assert_eq!(run(&ctx, at), (0x10_0000, MEM_COMMIT));
    decommit_high(&ctx, &mut space, at + 0x1_0000, 0x2_0000);
    // Committed up to the decommitted part, reserved through it,
    // committed after it to the piece's end.
    assert_eq!(run(&ctx, at), (0x1_0000, MEM_COMMIT));
    assert_eq!(run(&ctx, at + 0x1_0000), (0x2_0000, MEM_RESERVE));
    assert_eq!(run(&ctx, at + 0x2_0000), (0x1_0000, MEM_RESERVE));
    assert_eq!(run(&ctx, at + 0x3_0000), (0xD_0000, MEM_COMMIT));
    assert_eq!(query_high(&ctx, at + 0x1_0000).unwrap()[5], 0, "no protection");
    // The piece's end decommitted: reserved on to the reservation's end.
    decommit_high(&ctx, &mut space, at + 0xF_0000, 0x1_0000);
    assert_eq!(run(&ctx, at + 0xF_0000), (base + 4 * GIB - (at + 0xF_0000), MEM_RESERVE));
    // Its start: reserved from before the piece through it.
    decommit_high(&ctx, &mut space, at, 0x1_0000);
    assert_eq!(run(&ctx, base), (at + 0x3_0000 - base, MEM_RESERVE));
    assert_eq!(run(&ctx, at + 0x3_0000), (0xC_0000, MEM_COMMIT));
}

#[test]
fn a_commit_of_decommitted_pages_is_told_once_and_makes_no_new_piece() {
    let mut space = Counting::new(true);
    let (ctx, _, at) = cage(&mut space);
    decommit_high(&ctx, &mut space, at + 0x1_0000, 0x4_0000);
    // Part of them, with committed pages before.
    assert_eq!(commit_high(&ctx, &mut space, at, 0x2_0000), Ok(at));
    assert_eq!(space.committed, [(at + 0x1_0000, 0x1_0000)]);
    assert_eq!(space.pieces.len(), 1, "the piece is there");
    assert_eq!(run(&ctx, at), (0x2_0000, MEM_COMMIT));
    assert_eq!(run(&ctx, at + 0x2_0000), (0x3_0000, MEM_RESERVE));
    // The same again: nothing to charge.
    assert_eq!(commit_high(&ctx, &mut space, at, 0x2_0000), Ok(at));
    assert_eq!(space.committed.len(), 1);
    // The rest and fresh pages past the piece: the rest is told, the
    // fresh pages are a new piece.
    assert_eq!(commit_high(&ctx, &mut space, at + 0x2_0000, 0x10_0000), Ok(at + 0x2_0000));
    assert_eq!(space.committed[1..], [(at + 0x2_0000, 0x3_0000)]);
    assert_eq!(space.pieces[1..], [(at + 0x10_0000, 0x2_0000)]);
    assert_eq!(run(&ctx, at), (0x12_0000, MEM_COMMIT));
}

#[test]
fn a_commit_the_machine_has_no_memory_for_fails_and_leaves_the_pages_reserved() {
    let mut space = Counting::new(true);
    let (ctx, _, at) = cage(&mut space);
    decommit_high(&ctx, &mut space, at, 0x10_0000);
    space.full = true;
    assert_eq!(commit_high(&ctx, &mut space, at, 0x1_0000), Err(8));
    assert_eq!(run(&ctx, at).1, MEM_RESERVE);
    space.full = false;
    assert_eq!(commit_high(&ctx, &mut space, at, 0x1_0000), Ok(at));
    assert_eq!(run(&ctx, at), (0x1_0000, MEM_COMMIT));
}

#[test]
fn decommitted_pages_leave_the_working_set() {
    let mut space = Counting::new(true);
    let (ctx, _, at) = cage(&mut space);
    let (before, private_before) = working_set_size(&ctx, &mut space);
    decommit_high(&ctx, &mut space, at + 0x1_0000, 0x4_0000);
    let (after, private_after) = working_set_size(&ctx, &mut space);
    assert_eq!(before - after, 0x4_0000);
    assert_eq!(private_before - private_after, 0x4_0000);
    // The list of pages too.
    let listed = working_set(&ctx, &mut space, false);
    assert!(listed.iter().any(|page| page.page == at));
    assert!(!listed.iter().any(|page| page.page == at + 0x1_0000));
    assert!(listed.iter().any(|page| page.page == at + 0x5_0000));
    assert_eq!(listed.len() as u64 * P, after);
    // Committed again they are back.
    commit_high(&ctx, &mut space, at + 0x1_0000, 0x4_0000).unwrap();
    assert_eq!(working_set_size(&ctx, &mut space).0, before);
}

#[test]
fn memory_that_cannot_be_given_back_is_written_with_zeros_and_decommitted_all_the_same() {
    let mut space = Counting::new(false);
    let (ctx, _, at) = cage(&mut space);
    decommit_high(&ctx, &mut space, at, 0x2000);
    assert_eq!(space.decommitted, [(at, 0x2000)]);
    assert_eq!(space.written, 0x2000);
    assert_eq!(run(&ctx, at), (0x2000, MEM_RESERVE));
}

#[test]
fn a_release_takes_the_pieces_decommitted_or_not() {
    let mut space = Counting::new(true);
    let (ctx, base, at) = cage(&mut space);
    decommit_high(&ctx, &mut space, at, 0x10_0000);
    assert_eq!(release_high(&ctx, &mut space, base), Ok(()));
    assert!(query_high(&ctx, at).is_none());
    // Reserved anew there, nothing is remembered as decommitted.
    let again = reserve_high(&ctx, &mut space, base, 4 * GIB, MEM_RESERVE, 0x04).unwrap();
    assert_eq!(again, base);
    assert_eq!(commit_high(&ctx, &mut space, at, 0x1000), Ok(at));
    assert_eq!(space.pieces.last(), Some(&(at, 0x1000)));
}
