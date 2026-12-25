//! A 64-bit program's SysLink (#2028): LM_GETITEM, LM_SETITEM,
//! LM_HITTEST and LM_GETIDEALHEIGHT read and write the LITEM,
//! LHITTESTINFO and SIZE where the program has them, above 4 GiB as
//! below; nothing lands in the low 64 KiB.
//!
//! x64 layouts relied on: LITEM (mask 0, iLink 4, state 8, stateMask
//! 12, szID 16 (48 WCHARs), szUrl 112; no pointers), LHITTESTINFO (pt
//! 0, its LITEM 8).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::commctrl::bars_high_tests::{ints, low_and_high, send, structure, Proc};
use crate::win32::nt6::testing::High;

const LITEM_SIZE: usize = 16 + 2 * (ID_LENGTH + URL_LENGTH) as usize;

fn wide(m: &mut High, at: u64, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &bytes).unwrap();
}

fn text(m: &mut High, at: u64) -> Vec<i64> {
    crate::win32::unicode::read_wstr_at(m, at).into_iter().map(i64::from).collect()
}

#[test]
fn a_syslinks_items_hit_test_and_ideal_size_above_4_gib_are_whole() {
    let sl: Proc = syslink_proc;
    let answers = low_and_high("SysLink", 0x5000_0000, (300, 40), |ctx, m, link, base| {
        let markup: Vec<u16> = "Go <a id=\"one\" href=\"http://a/\">here</a> or <a href=\"http://b/\">there</a>".encode_utf16().collect();
        with_link(ctx, link, |l| *l = SysLink::new(&markup));
        let mut out = Vec::new();
        // LM_SETITEM: item 1's id and url; LM_GETITEM back.
        let set = structure(m, base, LITEM_SIZE, &[(0, u64::from(LIF_ITEMINDEX | LIF_ITEMID | LIF_URL), 4), (4, 1, 4)]);
        wide(m, set + 16, "two");
        wide(m, set + 16 + u64::from(ID_LENGTH * 2), "http://c/");
        out.push(i64::from(send(ctx, m, sl, link, LM_SETITEM, 0, set)));
        let get = structure(m, base + 0x1000, LITEM_SIZE, &[(0, u64::from(LIF_ITEMINDEX | LIF_ITEMID | LIF_URL), 4), (4, 1, 4)]);
        out.push(i64::from(send(ctx, m, sl, link, LM_GETITEM, 0, get)));
        out.extend(text(m, get + 16));
        out.extend(text(m, get + 16 + u64::from(ID_LENGTH * 2)));
        // LM_GETIDEALHEIGHT: the height, the SIZE up there.
        let size = structure(m, base + 0x2000, 8, &[]);
        out.push(i64::from(send(ctx, m, sl, link, LM_GETIDEALHEIGHT, 0, size)));
        out.extend(ints(m, size, 2).into_iter().map(i64::from));
        // LM_HITTEST along the line: the first point on a link gives its
        // LITEM (index and id).
        let hit = base + 0x3000;
        for x in (0..300u64).step_by(2) {
            structure(m, hit, 8 + LITEM_SIZE, &[(0, x, 4), (4, 4, 4)]);
            if send(ctx, m, sl, link, LM_HITTEST, 0, hit) == 1 {
                out.push(x as i64);
                out.push(i64::from(ints(m, hit + 12, 1)[0]));
                out.extend(text(m, hit + 8 + 16));
                break;
            }
        }
        out
    });
    let units = |s: &str| s.encode_utf16().map(i64::from).collect::<Vec<_>>();
    let mut item = vec![1, 1];
    item.extend(units("two"));
    item.extend(units("http://c/"));
    assert_eq!(answers[..item.len()], item[..], "LM_SETITEM, LM_GETITEM");
    let rest = &answers[item.len()..];
    assert!(rest[0] > 0 && rest[1] > 0 && rest[2] == rest[0], "LM_GETIDEALHEIGHT: {rest:?}");
    let mut first = vec![0];
    first.extend(units("one"));
    assert_eq!(rest[4..], first[..], "LM_HITTEST: the first link");
}
