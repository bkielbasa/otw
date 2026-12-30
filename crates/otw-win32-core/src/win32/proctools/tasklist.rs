//! TASKLIST.EXE, built in (#3053): the processes that run, as a table
//! (the default), a list or CSV, with `/fi` filters, `/nh` (no header),
//! `/v` (status, user, CPU time, window title), `/svc` (services) and `/m
//! [module]` (the modules, and the processes that have the module).
//!
//! The layouts were measured (`scripts/windows-oracle/proctools3053.c`,
//! kept as testdata/proctools3053-windows.txt): the table's columns and
//! their widths (the names cut to them, numbers right aligned, every cell
//! padded, the blank line before the table), the list's labels at column
//! 14 with a blank line between records, the modules' wrapping at 44
//! columns with 35 columns of indent, and the INFO line when nothing
//! matches (exit 0). The wording of errors is OTW's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::filter::{self, Filter, Row};
use crate::win32::procs::Info;
use crate::win32::security::{token::COMPUTER, Sid};

/// The line when no process matches (tasklist's exit code is 0 then).
pub const NONE_MATCH: &str = "INFO: No tasks are running which match the specified criteria.";

/// The usage text (`/?`).
pub const USAGE: &str = "Lists the processes that run.\r\n\r\nTASKLIST [/fi filter]... [/fo table|list|csv] [/nh] [/v | /svc | /m [module]]\r\n\r\n  /fi filter     Shows only the processes the filter holds for. Names:\r\n                 STATUS (eq, ne: RUNNING, NOT RESPONDING, UNKNOWN),\r\n                 IMAGENAME, USERNAME, MODULES, SERVICES, WINDOWTITLE\r\n                 (eq, ne), PID, SESSION, MEMUSAGE (KB), CPUTIME (hh:mm:ss)\r\n                 (eq, ne, gt, lt, ge, le for the numbers). A * ends a text\r\n                 value: IMAGENAME eq tkc*. Filters of one command all hold.\r\n  /fo format     table (the default), list or csv.\r\n  /nh            No header line (table and csv).\r\n  /v             Status, user name, CPU time and window title.\r\n  /svc           The services each process hosts.\r\n  /m [module]    The modules of each process; with a module, only the\r\n                 processes that have it, and only that module.\r\n  /?             This help.\r\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Table,
    List,
    Csv,
}

/// What one command asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub filters: Vec<Filter>,
    pub format: Format,
    pub header: bool,
    pub verbose: bool,
    pub services: bool,
    /// `/m` was given, with the module's name when one followed.
    pub modules: bool,
    pub module: Option<String>,
    pub help: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { filters: Vec::new(), format: Format::Table, header: true, verbose: false, services: false, modules: false, module: None, help: false }
    }
}

/// Read the options of a command line (its words after the program's name).
/// The error text is what to print, with exit code 1.
pub fn parse(words: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut i = 0;
    while i < words.len() {
        let word = filter::option(&words[i]);
        match word.as_str() {
            "/?" => options.help = true,
            "/nh" => options.header = false,
            "/v" => options.verbose = true,
            "/svc" => options.services = true,
            "/m" => {
                options.modules = true;
                if let Some(next) = words.get(i + 1).filter(|w| !w.starts_with(['/', '-'])) {
                    options.module = Some(next.clone());
                    i += 1;
                }
            }
            "/fi" => {
                let value = words.get(i + 1).ok_or_else(|| "ERROR: /fi needs a filter.\r\n".to_string())?;
                let filter = filter::parse(value).ok_or_else(|| format!("ERROR: The filter \"{value}\" cannot be recognized.\r\n"))?;
                options.filters.push(filter);
                i += 1;
            }
            "/fo" => {
                let value = words.get(i + 1).ok_or_else(|| "ERROR: /fo needs table, list or csv.\r\n".to_string())?;
                options.format = match value.to_ascii_lowercase().as_str() {
                    "table" => Format::Table,
                    "list" => Format::List,
                    "csv" => Format::Csv,
                    _ => return Err(format!("ERROR: The format \"{value}\" is not table, list or csv.\r\n")),
                };
                i += 1;
            }
            _ => return Err(format!("ERROR: Unknown option '{}'.\r\nType \"TASKLIST /?\" for usage.\r\n", words[i])),
        }
        i += 1;
    }
    if options.verbose && options.services {
        return Err("ERROR: /v and /svc cannot be given together.\r\n".to_string());
    }
    if (options.verbose || options.services) && options.modules {
        return Err("ERROR: /m cannot be given with /v or /svc.\r\n".to_string());
    }
    Ok(options)
}

/// The processes as the listing shows them, `now` being the heartbeat
/// clock's ([`crate::win32::procs::now`]).
pub fn rows(infos: &[Info], now: u64) -> Vec<Row> {
    infos.iter().map(|info| row(info, now)).collect()
}

/// One process as a row.
pub fn row(info: &Info, now: u64) -> Row {
    let windowed = info.windows.iter().any(|w| w.visible);
    let status = if info.hung(now) {
        "not responding"
    } else if windowed {
        "running"
    } else {
        "unknown"
    };
    // (In 100 ns units.)
    let (user, kernel) = crate::win32::procs::api::times(info);
    Row {
        image: info.name().to_string(),
        pid: info.pid,
        session: session_of(info),
        mem_kb: info.working_set / 1024,
        status,
        user: user_of(info),
        cpu_secs: (user + kernel) / 10_000_000,
        title: info.title().unwrap_or("").to_string(),
        modules: info.modules.iter().map(|m| m.name.clone()).collect(),
        services: crate::win32::services::services_of(info.pid),
    }
}

/// Session 0 for SYSTEM's processes (Services), session 1 for the others
/// (Console).
fn session_of(info: &Info) -> u32 {
    if info.token.user.sid == system_sid() {
        0
    } else {
        1
    }
}

fn session_name(session: u32) -> &'static str {
    if session == 0 {
        "Services"
    } else {
        "Console"
    }
}

/// `NT AUTHORITY\SYSTEM` for SYSTEM's, else COMPUTER\name.
fn user_of(info: &Info) -> String {
    if info.token.user.sid == system_sid() {
        "NT AUTHORITY\\SYSTEM".to_string()
    } else {
        format!("{COMPUTER}\\{}", info.token.user.name)
    }
}

pub fn system_sid() -> Sid {
    Sid::new(5, &[18])
}

/// The processes that match, in the order given, and the text to print.
/// The exit code is 0.
pub fn run(options: &Options, infos: &[Info], now: u64) -> String {
    if options.help {
        return USAGE.to_string();
    }
    let mut list: Vec<Row> = rows(infos, now).into_iter().filter(|row| filter::all_match(&options.filters, row)).collect();
    if let Some(module) = &options.module {
        // Only the processes that have the module, and only that module.
        list.retain(|row| row.modules.iter().any(|m| filter::wild_equal(module, m)));
        for row in &mut list {
            row.modules.retain(|m| filter::wild_equal(module, m));
        }
    }
    if list.is_empty() {
        return format!("{NONE_MATCH}\r\n");
    }
    render(&list, options)
}

/// One output column: its title, width and whether it is right aligned.
struct Col {
    title: &'static str,
    width: usize,
    right: bool,
}

fn columns(options: &Options) -> Vec<Col> {
    let mut cols = vec![Col { title: "Image Name", width: 25, right: false }, Col { title: "PID", width: 8, right: true }];
    if options.verbose {
        cols.extend([
            Col { title: "Session Name", width: 16, right: false },
            Col { title: "Session#", width: 11, right: true },
            Col { title: "Mem Usage", width: 12, right: true },
            Col { title: "Status", width: 15, right: false },
            Col { title: "User Name", width: 50, right: false },
            Col { title: "CPU Time", width: 12, right: true },
            Col { title: "Window Title", width: 72, right: false },
        ]);
    } else if options.services {
        cols.push(Col { title: "Services", width: 44, right: false });
    } else if options.modules {
        cols.push(Col { title: "Modules", width: 44, right: false });
    } else {
        cols.extend([
            Col { title: "Session Name", width: 16, right: false },
            Col { title: "Session#", width: 11, right: true },
            Col { title: "Mem Usage", width: 12, right: true },
        ]);
    }
    cols
}

/// The text of one cell (the table wraps `/m`'s modules itself).
fn cell(title: &str, row: &Row) -> String {
    match title {
        "Image Name" => row.image.clone(),
        "PID" => row.pid.to_string(),
        "Session Name" => session_name(row.session).to_string(),
        "Session#" => row.session.to_string(),
        "Mem Usage" => format!("{} K", thousands(row.mem_kb)),
        "Status" => status_word(row.status).to_string(),
        "User Name" => row.user.clone(),
        "CPU Time" => clock(row.cpu_secs),
        "Window Title" => {
            if row.title.is_empty() {
                "N/A".to_string()
            } else {
                row.title.clone()
            }
        }
        "Services" => names(&row.services),
        "Modules" => names(&row.modules),
        _ => String::new(),
    }
}

fn names(list: &[String]) -> String {
    if list.is_empty() {
        "N/A".to_string()
    } else {
        list.join(", ")
    }
}

fn status_word(status: &str) -> &str {
    match status {
        "running" => "Running",
        "not responding" => "Not Responding",
        _ => "Unknown",
    }
}

/// 7784 as "7,784".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Seconds as h:mm:ss.
pub fn clock(secs: u64) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
}

/// The table, list or CSV of the rows (`/fo`, `/nh`, `/v`, `/svc`, `/m`).
pub fn render(rows: &[Row], options: &Options) -> String {
    match options.format {
        Format::Table => table(rows, options),
        Format::List => list(rows, options),
        Format::Csv => csv(rows, options),
    }
}

fn pad(text: &str, width: usize, right: bool) -> String {
    let cut: String = text.chars().take(width).collect();
    let fill = width - cut.chars().count();
    if right {
        format!("{}{cut}", " ".repeat(fill))
    } else {
        format!("{cut}{}", " ".repeat(fill))
    }
}

/// The modules' wrapping: names joined by ", ", a line broken before the
/// name that would pass `width` (the names of a line end in a comma but
/// the last one of all).
pub fn wrap_modules(names: &[String], width: usize) -> Vec<String> {
    if names.is_empty() {
        return vec!["N/A".to_string()];
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    for (i, name) in names.iter().enumerate() {
        let item = if i + 1 == names.len() { name.clone() } else { format!("{name},") };
        if line.is_empty() {
            line = item;
            continue;
        }
        let joined = format!("{line} {item}");
        if joined.chars().count() > width {
            lines.push(std::mem::take(&mut line));
            line = item;
        } else {
            line = joined;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn table(rows: &[Row], options: &Options) -> String {
    let cols = columns(options);
    let mut out = String::from("\r\n");
    let join = |cells: Vec<String>| -> String {
        cells.iter().zip(&cols).map(|(text, col)| pad(text, col.width, col.right)).collect::<Vec<_>>().join(" ")
    };
    if options.header {
        out.push_str(&join(cols.iter().map(|c| c.title.to_string()).collect()));
        out.push_str("\r\n");
        out.push_str(&join(cols.iter().map(|c| "=".repeat(c.width)).collect()));
        out.push_str("\r\n");
    }
    for row in rows {
        let cells: Vec<String> = cols.iter().map(|c| cell(c.title, row)).collect();
        if options.modules {
            // The modules' column wraps; the others are blank after the first line.
            let wrapped = wrap_modules(&row.modules, 44);
            let blank = " ".repeat(35);
            let first: Vec<String> = cols.iter().zip(cells).map(|(c, text)| if c.title == "Modules" { wrapped[0].clone() } else { text }).collect();
            out.push_str(&join(first));
            out.push_str("\r\n");
            for line in wrapped.iter().skip(1) {
                out.push_str(&format!("{blank}{}\r\n", pad(line, 44, false)));
            }
        } else {
            out.push_str(&join(cells));
            out.push_str("\r\n");
        }
    }
    out
}

fn list(rows: &[Row], options: &Options) -> String {
    let cols = columns(options);
    let mut out = String::from("\r\n");
    for (n, row) in rows.iter().enumerate() {
        if n > 0 {
            out.push_str("\r\n");
        }
        for col in &cols {
            let label = format!("{}:", col.title);
            out.push_str(&format!("{label:<14}{}\r\n", cell(col.title, row)));
        }
    }
    out
}

fn csv(rows: &[Row], options: &Options) -> String {
    let cols = columns(options);
    let quote = |text: &str| format!("\"{text}\"");
    let mut out = String::new();
    if options.header {
        out.push_str(&cols.iter().map(|c| quote(c.title)).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    for row in rows {
        let line: Vec<String> = cols.iter().map(|c| quote(&cell(c.title, row))).collect();
        out.push_str(&line.join(","));
        out.push_str("\r\n");
    }
    out
}
