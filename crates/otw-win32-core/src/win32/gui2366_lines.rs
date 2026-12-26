//! What the tests of #2366, #2367 and #2368 share: Windows' answers to
//! `scripts/windows-oracle/gui2366.c` (testdata/gui2366-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

const WINDOWS: &str = include_str!("testdata/gui2366-windows.txt");

/// What the probe printed after `case: `.
pub fn windows(case: &str) -> &'static str {
    let prefix = format!("{case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
}

/// The kept lines that start with `prefix`, without it.
pub fn starting(prefix: &'static str) -> impl Iterator<Item = &'static str> {
    WINDOWS.lines().filter_map(move |line| line.strip_prefix(prefix))
}

/// The lines a case of several lines printed between its heading
/// (`section case:`) and its result (`section case: result`), each
/// without the section's name and indent; and the result.
pub fn block(section: &str, case: &str) -> (Vec<&'static str>, &'static str) {
    let heading = format!("{section} {case}:");
    let result = format!("{section} {case}: ");
    let inner = format!("{section}   ");
    let mut lines = WINDOWS.lines().skip_while(|line| *line != heading).skip(1);
    let mut body = Vec::new();
    for line in lines.by_ref() {
        if let Some(rest) = line.strip_prefix(result.as_str()) {
            return (body, rest);
        }
        body.push(line.strip_prefix(inner.as_str()).unwrap_or_else(|| panic!("{case}: {line}")));
    }
    panic!("{case}")
}

/// The headings of a section's cases of several lines.
pub fn cases(section: &'static str) -> impl Iterator<Item = &'static str> {
    WINDOWS.lines().filter_map(move |line| line.strip_prefix(section)?.strip_prefix(' ')?.strip_suffix(':')).filter(|case| !case.starts_with(' '))
}
