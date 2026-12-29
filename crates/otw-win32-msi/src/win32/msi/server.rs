//! Windows Installer's custom action server (#660): a DLL custom action
//! whose DLL is not as wide as the process that installs runs in a
//! process of its own of the DLL's width, as Windows' msiexec runs one in
//! `msiexec.exe -Embedding` (System32's for a 64-bit DLL, SysWOW64's for
//! a 32-bit one).
//!
//! The server is the built-in MSIEXEC.EXE, started as
//! `msiexec.exe -Embedding ID "DLL" FUNCTION`: it loads the DLL, calls the
//! function with a session handle of its own and ends with what the
//! function returned. The session stays in the installing process: what
//! the action asks of its handle (`MsiGetProperty`, `MsiSetProperty`,
//! `MsiProcessMessage`, ...) goes to it as a [`Request`] on the board of
//! channel `ID`, and the installing process, which waits for the server
//! to end, answers each ([`serve`]), as Windows' server makes its calls
//! into the install session.
//!
//! The 64-bit LibreOffice package's DLL actions (all ten x86-64 DLLs) ran
//! in the 32-bit msiexec the runner and Windows 95 programs start, where
//! they could not load: each failed (1603), ignored or not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard, OnceLock},
};

use super::api::Field;
use crate::win32::{kobj, ApiContext, GuestMemory};

/// What a custom action in the server asks of the install session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// `MsiGetProperty`: the property's value.
    Property(String),
    /// `MsiSetProperty` (an empty value removes it).
    SetProperty(String, String),
    /// `MsiGetMode`.
    Mode(u32),
    /// `MsiGetTargetPath`, `MsiGetSourcePath`: the folder's path.
    TargetPath(String),
    /// `MsiEvaluateCondition`: 1 true, 0 false, 3 an error.
    Condition(String),
    /// `MsiFormatRecord`: the record's fields (its template at 0),
    /// formatted with the session's properties.
    Format(Vec<Field>),
    /// `MsiProcessMessage` of this type with this record: to the log.
    Message(u32, Vec<Field>),
    /// `MsiDatabaseOpenView` on the session's database: whether the
    /// query can be run (0, or ERROR_BAD_QUERY_SYNTAX), #667.
    Check(String),
    /// `MsiViewExecute`: the query's rows, with these parameters.
    Query(String, Vec<Field>),
    /// `MsiGetFeatureState`: the feature's installed state and action.
    FeatureState(String),
    /// `MsiGetComponentState`: the component's.
    ComponentState(String),
    /// `MsiSetFeatureState`.
    SetFeatureState(String, i32),
    /// `MsiSetComponentState`.
    SetComponentState(String, i32),
}

/// The session's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    Number(u32),
    /// A view's columns and rows.
    Rows(super::sql::Rows),
    /// A feature's or component's installed state and action.
    States(i32, i32),
}

impl Reply {
    pub fn text(self) -> String {
        match self {
            Reply::Text(text) => text,
            Reply::Number(number) => number.to_string(),
            Reply::Rows(_) | Reply::States(..) => String::new(),
        }
    }

    pub fn number(&self) -> u32 {
        match self {
            Reply::Number(number) => *number,
            Reply::Text(_) | Reply::Rows(_) | Reply::States(..) => 0,
        }
    }
}

#[derive(Debug, Default)]
struct Channel {
    requests: VecDeque<(u64, Request)>,
    replies: HashMap<u64, Reply>,
}

#[derive(Debug, Default)]
struct Board {
    next: u64,
    channels: HashMap<u64, Channel>,
}

fn board() -> MutexGuard<'static, Board> {
    static BOARD: OnceLock<Mutex<Board>> = OnceLock::new();
    BOARD.get_or_init(|| Mutex::new(Board::default())).lock().unwrap_or_else(|p| p.into_inner())
}

/// A channel for a server to come: its number.
pub fn open() -> u64 {
    let mut board = board();
    board.next += 1;
    let id = board.next;
    board.channels.insert(id, Channel::default());
    id
}

/// The channel is done with: a server still asking gets no answer.
pub fn close(id: u64) {
    board().channels.remove(&id);
    kobj::notify();
}

/// Ask the session behind channel `id` (from the server, `ctx` its
/// process) and wait for its answer; `None` when there is none to ask
/// (the channel is closed: the install is over).
pub fn ask(ctx: &ApiContext, id: u64, request: Request) -> Option<Reply> {
    let number = {
        let mut board = board();
        board.next += 1;
        let number = board.next;
        board.channels.get_mut(&id)?.requests.push_back((number, request));
        number
    };
    kobj::notify();
    loop {
        let since = kobj::generation();
        {
            let mut board = board();
            let channel = board.channels.get_mut(&id)?;
            if let Some(reply) = channel.replies.remove(&number) {
                return Some(reply);
            }
        }
        crate::win32::slow::blocking(ctx, move || kobj::wait_change(since, std::time::Duration::from_millis(20)));
    }
}

/// Answer what the server on channel `id` asks with `perform` until
/// `ended` says it has ended (its exit code), from the installing process
/// (`ctx`, `memory`), which waits for it meanwhile and answers what other
/// processes ask of its memory (a custom action may run for minutes,
/// #1545). The channel is closed after.
pub fn serve(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, ended: impl Fn() -> Option<u32>, mut perform: impl FnMut(Request) -> Reply) -> u32 {
    loop {
        let since = kobj::generation();
        let asked: Vec<(u64, Request)> = board().channels.get_mut(&id).map(|c| c.requests.drain(..).collect()).unwrap_or_default();
        if !asked.is_empty() {
            for (number, request) in asked {
                if std::env::var_os("OTW_TRACE_MSI").is_some() {
                    eprintln!("[msi] custom action server {id} asks {request:?}");
                }
                let reply = perform(request);
                if let Some(channel) = board().channels.get_mut(&id) {
                    channel.replies.insert(number, reply);
                }
            }
            kobj::notify();
            continue;
        }
        if let Some(code) = ended() {
            close(id);
            return code;
        }
        // (One posted after this look changes the generation.)
        crate::win32::remote::serve_synced(ctx, memory);
        crate::win32::slow::blocking(ctx, move || kobj::wait_change(since, std::time::Duration::from_millis(20)));
    }
}

/// The server's command line: `"PROGRAM" -Embedding ID "DLL" FUNCTION`.
pub fn command_line(program: &str, id: u64, dll: &str, function: &str) -> String {
    format!("\"{program}\" -Embedding {id} \"{dll}\" {function}")
}

/// The server's program for a DLL of this width: System32's msiexec
/// (OTW's `SYSTEM`) for a 64-bit DLL, SysWOW64's for a 32-bit one, as
/// Windows starts them (`spawn::builtin_is64` makes System32's a 64-bit
/// process for any caller).
pub fn program(dll64: bool) -> &'static str {
    if dll64 { "C:\\WINDOWS\\SYSTEM\\msiexec.exe" } else { "C:\\WINDOWS\\SysWOW64\\msiexec.exe" }
}

/// What msiexec's arguments (without its own name) ask of it as a
/// server: the channel, the DLL and its function.
pub fn parse(arguments: &str) -> Option<(u64, String, String)> {
    let rest = arguments.trim_start();
    let rest = rest.get(..10).filter(|word| word.eq_ignore_ascii_case("-Embedding")).map(|_| &rest[10..])?;
    let rest = rest.trim_start();
    let (id, rest) = rest.split_once(char::is_whitespace)?;
    let id = id.parse().ok()?;
    let rest = rest.trim_start();
    let (dll, function) = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => rest.split_once(char::is_whitespace)?,
    };
    let function = function.trim();
    (!dll.is_empty() && !function.is_empty()).then(|| (id, dll.to_string(), function.to_string()))
}

/// Whether the DLL at guest path `dll` must run in a custom action
/// server, and of which width (`Some(true)`: 64-bit): a DLL not as wide
/// as the process (`process64`); or, in a 32-bit process told Windows 95
/// (`windows95`: OTW's 32-bit msiexec a Windows 95 program or the runner
/// starts), a 32-bit DLL built for Windows NT (`unicode::needs_nt`, #689),
/// which on Windows runs in SysWOW64's server, under WOW64: there it is
/// told Windows 10 and its registry writes go to the 32-bit view. `None`
/// when it loads in the process (or is no DLL to read).
pub fn server_width(ctx: &ApiContext, dll: &str, process64: bool, windows95: bool) -> Option<bool> {
    let path = dll.as_bytes().to_vec();
    let host = crate::win32::crt::resolve_unredirected(ctx, &path, crate::win32::security::FileOp::Read).ok()?;
    let bytes = std::fs::read(host).ok()?;
    let dll64 = crate::win32::spawn::headers_are_64bit(&bytes)?;
    if dll64 != process64 {
        return Some(dll64);
    }
    let for_nt = || crate::kernel::pe::PeImage::parse(bytes).is_ok_and(|image| crate::win32::unicode::needs_nt(&image));
    (!process64 && windows95 && for_nt()).then_some(false)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_servers_command_line_names_its_channel_dll_and_function() {
        let line = command_line(program(false), 7, "C:\\WINDOWS\\TEMP\\MSI1.tmp", "Entry");
        assert_eq!(line, "\"C:\\WINDOWS\\SysWOW64\\msiexec.exe\" -Embedding 7 \"C:\\WINDOWS\\TEMP\\MSI1.tmp\" Entry");
        assert_eq!(parse("-Embedding 7 \"C:\\WINDOWS\\TEMP\\MSI1.tmp\" Entry"), Some((7, "C:\\WINDOWS\\TEMP\\MSI1.tmp".into(), "Entry".into())));
        assert_eq!(parse(" -embedding 12 C:\\A.DLL _Fn@4 "), Some((12, "C:\\A.DLL".into(), "_Fn@4".into())));
        assert_eq!(program(true), "C:\\WINDOWS\\SYSTEM\\msiexec.exe");
        for other in ["/i x.msi", "-Embedding", "-Embedding x \"a\" b", "-Embedding 3 \"a\"", "-EmbeddingX 3 a b"] {
            assert_eq!(parse(other), None, "{other}");
        }
        // The command line spawn reads as a server's: System32's is 64-bit.
        let line64 = command_line(program(true), 1, "C:\\A.DLL", "F");
        assert!(crate::win32::spawn::is_custom_action_server(line64.as_bytes()));
        assert!(!crate::win32::spawn::is_custom_action_server(b"msiexec /i x.msi"));
    }

    /// #1545: the installing process waits as long as the custom action
    /// runs, and answers what other processes ask of it meanwhile.
    #[test]
    fn the_installing_process_answers_other_processes_while_an_action_runs() {
        let ctx = ApiContext::default();
        let pid = crate::win32::remote::testing::a_process(&ctx);
        let asked = crate::win32::remote::testing::ask_from_another(pid);
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        // The action ends once the asker has its answer, or has given up.
        let code = serve(&ctx, &mut memory, open(), || asked.answered().map(u32::from), |_| Reply::Number(0));
        assert_eq!(code, 1, "answered");
        crate::win32::remote::close(pid);
    }

    /// The board: a server's requests reach the installing process, which
    /// answers each in turn while it waits for the server to end; a
    /// closed channel answers nothing.
    #[test]
    fn requests_reach_the_session_and_answers_come_back() {
        let id = open();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let server = {
            let done = done.clone();
            std::thread::spawn(move || {
                let ctx = ApiContext::default();
                let a = ask(&ctx, id, Request::Property("A".into()));
                let set = ask(&ctx, id, Request::SetProperty("A".into(), "2".into()));
                let b = ask(&ctx, id, Request::Property("A".into()));
                done.store(true, std::sync::atomic::Ordering::SeqCst);
                (a, set, b)
            })
        };
        let ctx = ApiContext::default();
        let mut value = String::from("1");
        let mut asked = Vec::new();
        let code = serve(
            &ctx,
            &mut crate::win32::nt6::testing::Sparse::new(4),
            id,
            || done.load(std::sync::atomic::Ordering::SeqCst).then_some(42),
            |request| {
                asked.push(request.clone());
                match request {
                    Request::Property(_) => Reply::Text(value.clone()),
                    Request::SetProperty(_, new) => {
                        value = new;
                        Reply::Number(0)
                    }
                    _ => Reply::Number(0),
                }
            },
        );
        assert_eq!(code, 42);
        let (a, set, b) = server.join().unwrap();
        assert_eq!((a, set, b), (Some(Reply::Text("1".into())), Some(Reply::Number(0)), Some(Reply::Text("2".into()))));
        assert_eq!(asked.len(), 3);
        assert_eq!(ask(&ctx, id, Request::Property("A".into())), None, "closed");
    }
}
