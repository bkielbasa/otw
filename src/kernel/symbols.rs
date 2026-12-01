//! Addresses in a module named after its exports, for the profiler
//! (`OTW_PROFILE`'s "places").
//!
//! The profiler used to copy every module's export table, sorted, for
//! every report, with the program's lock held: for Firefox's xul.dll, tens
//! of thousands of names, that held the lock for about a second each time
//! (#91), so the program stopped answering while it was measured. Now it
//! copies only the modules' names and places with the lock, and comes
//! back for the names of the exports nearest the addresses it sampled:
//! one pass over a module's exports, keeping only those names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// For each of `rvas` (offsets in a module), the export at or before it,
/// as (its offset, its name): `exports` are (offset, name), in any order.
/// Of exports at one offset, the name last in alphabetical order.
pub fn nearest<'a>(exports: impl IntoIterator<Item = (u32, &'a str)>, rvas: &[u32]) -> Vec<Option<(u32, String)>> {
    let mut sorted: Vec<u32> = rvas.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    // best[i]: first the greatest export after sorted[i - 1] and at or
    // before sorted[i]; then, carried forward, the greatest at or before
    // sorted[i].
    let mut best: Vec<Option<(u32, &str)>> = vec![None; sorted.len()];
    for (rva, name) in exports {
        let index = sorted.partition_point(|&r| r < rva);
        if let Some(slot) = best.get_mut(index) {
            *slot = (*slot).max(Some((rva, name)));
        }
    }
    for index in 1..best.len() {
        best[index] = best[index].max(best[index - 1]);
    }
    rvas.iter()
        .map(|rva| {
            let index = sorted.binary_search(rva).ok()?;
            best[index].map(|(at, name)| (at, name.to_string()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn each_address_gets_the_export_at_or_before_it() {
        let exports = [(0x3000, "Third"), (0x1000, "First"), (0x2000, "Second"), (0x2000, "SecondAlias")];
        let found = nearest(exports, &[0x2500, 0x0800, 0x1000, 0x9000, 0x2500]);
        assert_eq!(
            found,
            [
                Some((0x2000, "SecondAlias".to_string())),
                None,
                Some((0x1000, "First".to_string())),
                Some((0x3000, "Third".to_string())),
                Some((0x2000, "SecondAlias".to_string())),
            ]
        );
        assert!(nearest(exports, &[]).is_empty());
        assert_eq!(nearest([], &[5]), [None]);
    }

    #[test]
    fn as_a_sorted_copy_of_every_export_would_say() {
        // What the profiler did before (#91): every export copied and
        // sorted, then searched backwards for each address.
        let exports: Vec<(u32, String)> = (0..2000u32).map(|i| ((i * 7919) % 50_000, format!("f{i}"))).collect();
        let rvas: Vec<u32> = (0..300u32).map(|i| (i * 1237) % 52_000).collect();
        let mut sorted: Vec<(u32, String)> = exports.clone();
        sorted.sort();
        let expected: Vec<Option<(u32, String)>> = rvas.iter().map(|&rva| sorted.iter().rev().find(|(e, _)| *e <= rva).cloned()).collect();
        assert_eq!(nearest(exports.iter().map(|(rva, name)| (*rva, name.as_str())), &rvas), expected);
    }
}
