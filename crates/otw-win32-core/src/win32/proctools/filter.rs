//! The `/fi` filters of TASKLIST.EXE and TASKKILL.EXE (#3053): `NAME op
//! value`, the names and operators of Windows' filter table. Measured on
//! Windows Server 2025 and 2022 (`scripts/windows-oracle/proctools3053.c`,
//! kept as testdata/proctools3053-windows.txt): IMAGENAME and WINDOWTITLE
//! compare without case; a `*` is a wildcard only at the end of a text
//! value (`tkc*` matches, `tkchi*.exe` is a syntax error); STATUS takes
//! RUNNING, NOT RESPONDING or UNKNOWN; a numeric value that is not a number
//! is a syntax error; filters of one command all have to match.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The columns a filter can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Status,
    ImageName,
    Pid,
    Session,
    MemUsage,
    CpuTime,
    UserName,
    Modules,
    Services,
    WindowTitle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Lt,
    Ge,
    Le,
}

/// One `/fi` filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub column: Column,
    pub op: Op,
    pub value: String,
}

/// What a filter is compared with: one process, as the commands show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub image: String,
    pub pid: u32,
    pub session: u32,
    /// Working set, in kilobytes.
    pub mem_kb: u64,
    pub status: &'static str,
    pub user: String,
    /// CPU time, in seconds.
    pub cpu_secs: u64,
    /// The main window's title, empty when it has none.
    pub title: String,
    pub modules: Vec<String>,
    pub services: Vec<String>,
}

/// The status words a STATUS filter takes (the windows' state, as the
/// listing shows it).
pub const STATUS_WORDS: [&str; 3] = ["running", "not responding", "unknown"];

/// Parse a filter given as `NAME op value` (the value is the rest of the
/// text; names and operators are not case sensitive). None when it is not
/// one Windows would take.
pub fn parse(text: &str) -> Option<Filter> {
    let text = text.trim();
    let (name, rest) = split_word(text)?;
    let (op, value) = split_word(rest)?;
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let column = match name.to_ascii_uppercase().as_str() {
        "STATUS" => Column::Status,
        "IMAGENAME" => Column::ImageName,
        "PID" => Column::Pid,
        "SESSION" => Column::Session,
        "MEMUSAGE" => Column::MemUsage,
        "CPUTIME" => Column::CpuTime,
        "USERNAME" => Column::UserName,
        "MODULES" => Column::Modules,
        "SERVICES" => Column::Services,
        "WINDOWTITLE" => Column::WindowTitle,
        _ => return None,
    };
    let op = match op.to_ascii_lowercase().as_str() {
        "eq" => Op::Eq,
        "ne" => Op::Ne,
        "gt" => Op::Gt,
        "lt" => Op::Lt,
        "ge" => Op::Ge,
        "le" => Op::Le,
        _ => return None,
    };
    let numeric = matches!(column, Column::Pid | Column::Session | Column::MemUsage | Column::CpuTime);
    if !numeric && !matches!(op, Op::Eq | Op::Ne) {
        return None;
    }
    match column {
        Column::Status => {
            if !STATUS_WORDS.iter().any(|word| word.eq_ignore_ascii_case(value)) {
                return None;
            }
        }
        Column::Pid | Column::Session | Column::MemUsage => {
            value.parse::<u64>().ok()?;
        }
        Column::CpuTime => {
            cpu_seconds(value)?;
        }
        _ => {
            // A `*` only at the end, after some text: `tkc*` (not `*`,
            // not `*Notepad`, not `tkchi*.exe`).
            if let Some(at) = value.find('*') {
                if at + 1 != value.len() || at == 0 {
                    return None;
                }
            }
        }
    }
    Some(Filter { column, op, value: value.to_string() })
}

/// The first word of `text` and the text after it.
fn split_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    match text.find(char::is_whitespace) {
        Some(at) => Some((&text[..at], &text[at..])),
        None => None,
    }
}

/// `hh:mm:ss` as seconds (CPUTIME's value).
pub fn cpu_seconds(text: &str) -> Option<u64> {
    let mut parts = text.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (h, m, s): (u64, u64, u64) = (h.parse().ok()?, m.parse().ok()?, s.parse().ok()?);
    if m > 59 || s > 59 {
        return None;
    }
    Some(h * 3600 + m * 60 + s)
}

/// Whether `filters` (all of them) hold for `row`.
pub fn all_match(filters: &[Filter], row: &Row) -> bool {
    filters.iter().all(|filter| matches(filter, row))
}

/// Whether one filter holds for `row`.
pub fn matches(filter: &Filter, row: &Row) -> bool {
    match filter.column {
        Column::Pid => number(filter, u64::from(row.pid)),
        Column::Session => number(filter, u64::from(row.session)),
        Column::MemUsage => number(filter, row.mem_kb),
        Column::CpuTime => number(filter, row.cpu_secs),
        Column::Status => text_eq(filter, row.status),
        Column::ImageName => text_eq(filter, &row.image),
        Column::UserName => text_eq(filter, &row.user),
        Column::WindowTitle => text_eq(filter, &row.title),
        Column::Modules => any_text(filter, &row.modules),
        Column::Services => any_text(filter, &row.services),
    }
}

fn number(filter: &Filter, actual: u64) -> bool {
    let wanted = match filter.column {
        Column::CpuTime => cpu_seconds(&filter.value).unwrap_or(0),
        _ => filter.value.parse::<u64>().unwrap_or(0),
    };
    match filter.op {
        Op::Eq => actual == wanted,
        Op::Ne => actual != wanted,
        Op::Gt => actual > wanted,
        Op::Lt => actual < wanted,
        Op::Ge => actual >= wanted,
        Op::Le => actual <= wanted,
    }
}

fn text_eq(filter: &Filter, actual: &str) -> bool {
    let same = wild_equal(&filter.value, actual);
    match filter.op {
        Op::Ne => !same,
        _ => same,
    }
}

/// Modules and services: `eq` holds when one of them is the value; `ne`
/// when none is.
fn any_text(filter: &Filter, actual: &[String]) -> bool {
    let any = actual.iter().any(|name| wild_equal(&filter.value, name));
    match filter.op {
        Op::Ne => !any,
        _ => any,
    }
}

/// Case-insensitive equality, with a trailing `*` matching any rest.
pub fn wild_equal(pattern: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    match pattern.strip_suffix('*') {
        Some(prefix) => text.starts_with(prefix.to_lowercase().as_str()),
        None => text == pattern.to_lowercase(),
    }
}

/// An option of a command line in lower case, a `-` before it taken for
/// the `/` (both start one: `taskkill -f -im x.exe`).
pub fn option(word: &str) -> String {
    match word.strip_prefix('-') {
        Some(rest) => format!("/{}", rest.to_ascii_lowercase()),
        None => word.to_ascii_lowercase(),
    }
}
