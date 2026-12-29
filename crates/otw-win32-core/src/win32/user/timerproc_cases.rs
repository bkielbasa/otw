//! What `timer2625.c` printed on Windows (#2625), read for the tests that
//! replay it with a 32-bit program (`timerproc_tests`) and a 64-bit one
//! (`seh64::timerproc_tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const X86: &str = include_str!("../testdata/timer2625-x86-windows.txt");
pub const X64: &str = include_str!("../testdata/timer2625-x64-windows.txt");

/// The probe's own exception codes: the timer's procedure's, and the inner
/// timer's or a `__finally`'s.
pub const OWN: u32 = 0xE000_2625;
pub const OWN2: u32 = 0xE001_2625;

/// The last error the probe set before each call.
pub const MARK: u32 = 0x1234;

/// One run of the probe.
pub struct Case {
    /// What the procedure does.
    pub what: &'static str,
    /// No `__try`/`__except` round DispatchMessage.
    pub bare: bool,
    /// The suppression turned off.
    pub off: bool,
    pub lines: Vec<&'static str>,
    pub exit: u32,
}

/// What a run of a case gave: its line, and the code the process ended
/// with (0: it went on).
pub type Ran = (String, u32);

/// The cases of `text`, `uoi` left out.
pub fn cases(text: &'static str) -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        if let Some(name) = line.strip_prefix("== ") {
            let words: Vec<&str> = name.split(' ').collect();
            cases.push(Case { what: words[0], bare: words.contains(&"bare"), off: words.contains(&"off"), lines: Vec::new(), exit: 0 });
        } else if let Some(exit) = line.strip_prefix("exit ") {
            cases.last_mut().unwrap().exit = u32::from_str_radix(exit.split_once('=').unwrap().1, 16).unwrap();
        } else {
            cases.last_mut().unwrap().lines.push(line);
        }
    }
    cases.retain(|case| case.what != "uoi");
    cases
}

/// The exception the procedure of case `what` raises: its code, and
/// whether as noncontinuable. Whether the processor raises it.
pub fn raises(what: &str) -> (u32, bool, bool) {
    match what {
        "access" => (0xC000_0005, false, true),
        "divide" => (0xC000_0094, false, true),
        "break" => (0x8000_0003, false, true),
        "illegal" => (0xC000_001D, false, true),
        "overflow" => (0xC000_00FD, false, true),
        "noncontinuable" => (OWN, true, false),
        _ => (OWN, false, false),
    }
}

/// The line the probe prints for a run: DispatchMessage's answer (none:
/// the `__except` round it took `caught`), the trail, or the top-level
/// filter's line for a process that ended there.
pub fn line(what: &str, ret: Option<u32>, caught: u32, chain_kept: bool, error: u32, trail: &str) -> String {
    if let Some(end) = trail.find(" u:") {
        return format!("{what}: top-level filter, trail{}", &trail[..end + " u:00000000".len()]);
    }
    let ret = ret.map_or(-1, |ret| ret as i32);
    let between = if what == "window" { String::new() } else { format!(" chain {} err {error}", if chain_kept { "same" } else { "other" }) };
    format!("{what}: ret {ret} caught {caught:08x}{between} trail{trail}")
}

/// Each case of `text`, run by `run`, prints Windows' line.
pub fn replay(text: &'static str, run: &mut dyn FnMut(&Case) -> Ran) {
    let cases = cases(text);
    assert_eq!(cases.len(), 17);
    for case in &cases {
        let (said, exit) = run(case);
        let name = (case.what, case.bare, case.off);
        assert_eq!([said.as_str()], case.lines[..], "{name:?}");
        assert_eq!(exit, case.exit, "{name:?}");
    }
}
