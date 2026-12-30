//! The table of OTW_STATS (#2860): a call's own time is without the calls
//! made from inside it.

use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn a_calls_own_time_leaves_out_the_calls_made_from_inside_it() {
    let mut table = Table::default();
    // SendMessageW calls the window procedure, which makes two calls, one
    // of them with a call of its own inside.
    let send = table.begin();
    let first = table.begin();
    table.end(first, "GetDC", ms(2));
    let second = table.begin();
    let inner = table.begin();
    table.end(inner, "GetDC", ms(1));
    table.end(second, "BeginPaint", ms(5));
    table.end(send, "SendMessageW", ms(10));

    let rows = table.sorted(Order::All, 10);
    assert_eq!(rows[0], ("SendMessageW", Row { calls: 1, all: ms(10), own: ms(3) }));
    assert_eq!(rows[1], ("BeginPaint", Row { calls: 1, all: ms(5), own: ms(4) }));
    assert_eq!(rows[2], ("GetDC", Row { calls: 2, all: ms(3), own: ms(3) }));
    assert_eq!(table.calls(), 4);
    // The own times add up to the outermost call's whole time.
    let own: Duration = rows.iter().map(|(_, row)| row.own).sum();
    assert_eq!(own, ms(10));
}

#[test]
fn a_call_that_never_ended_is_dropped_with_the_call_around_it() {
    let mut table = Table::default();
    let outer = table.begin();
    // (ExitThread inside a callback: no end.)
    let _lost = table.begin();
    table.end(outer, "DispatchMessageW", ms(4));
    // The next call is the outermost again and nothing is taken from it.
    let next = table.begin();
    assert_eq!(next, 0);
    table.end(next, "Sleep", ms(1));
    assert_eq!(table.sorted(Order::Own, 10), [("DispatchMessageW", Row { calls: 1, all: ms(4), own: ms(4) }), ("Sleep", Row { calls: 1, all: ms(1), own: ms(1) })]);
}

#[test]
fn a_call_not_made_after_all_is_not_counted_and_leaves_nothing_behind() {
    let mut table = Table::default();
    for _ in 0..1000 {
        // (Not answered without the lock: made the long way next.)
        let short = table.begin();
        table.forget(short);
        let long = table.begin();
        assert_eq!(long, 0, "the calls under way do not pile up");
        table.end(long, "GetTickCount", ms(1));
    }
    assert_eq!(table.sorted(Order::Own, 10), [("GetTickCount", Row { calls: 1000, all: ms(1000), own: ms(1000) })]);
}

#[test]
fn the_locks_holds_of_every_report_add_up_and_the_longest_come_first() {
    let mut holds = Holds::default();
    let stats = |taken, held_us, contended, waited_us| crate::lock::LockStats { taken, held_us, contended, waited_us, slept: 1, beaten: 0 };
    holds.add(vec![("CreateFontIndirectW", 2, 9_000), ("malloc", 100, 400)], stats(102, 9_400, 3, 5_000));
    // (Another thread's report, later.)
    holds.add(vec![("malloc", 900, 3_600), ("(not said)", 1, 20_000)], stats(901, 23_600, 7, 1_000));
    assert_eq!(holds.longest(10), [("(not said)", 1, 20_000), ("CreateFontIndirectW", 2, 9_000), ("malloc", 1000, 4_000)]);
    assert_eq!(holds.longest(1), [("(not said)", 1, 20_000)]);
    assert_eq!(holds.stats, stats(1003, 33_000, 10, 6_000).with_slept(2));
}

trait WithSlept {
    fn with_slept(self, slept: u64) -> Self;
}

impl WithSlept for crate::lock::LockStats {
    fn with_slept(mut self, slept: u64) -> Self {
        self.slept = slept;
        self
    }
}

#[test]
fn a_name_is_kept_once_for_a_thread() {
    let first = tag("user32.dll!GetMessageW");
    assert_eq!(*first, "user32.dll!GetMessageW");
    assert!(std::ptr::eq(first, tag("user32.dll!GetMessageW")));
    assert!(!std::ptr::eq(first, tag("user32.dll!PeekMessageW")));
}

#[test]
fn a_table_is_sorted_by_own_time_whole_time_or_calls_and_cut_to_its_rows() {
    let mut table = Table::default();
    for _ in 0..3 {
        let call = table.begin();
        table.end(call, "MulDiv", ms(1));
    }
    let outer = table.begin();
    let inner = table.begin();
    table.end(inner, "CreateWindowExW", ms(7));
    table.end(outer, "DialogBoxParamW", ms(9));

    let names = |order, shown| table.sorted(order, shown).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
    assert_eq!(names(Order::Own, 10), ["CreateWindowExW", "MulDiv", "DialogBoxParamW"]);
    assert_eq!(names(Order::All, 10), ["DialogBoxParamW", "CreateWindowExW", "MulDiv"]);
    assert_eq!(names(Order::Calls, 10), ["MulDiv", "CreateWindowExW", "DialogBoxParamW"]);
    assert_eq!(names(Order::Own, 1), ["CreateWindowExW"]);
}
