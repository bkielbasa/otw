//! SC.EXE, built in: the service control manager from the command line,
//! as Windows' `sc` has it: `sc query [name]`, `sc queryex name`,
//! `sc qc name`, `sc start name [arguments]`, `sc stop name`,
//! `sc delete name`, `sc create name binPath= "..." [start= demand|auto|disabled]
//! [DisplayName= "..."]`, `sc config name start= ...` and
//! `sc description name "text"`. It prints what Windows' prints and exits
//! with the error code of what failed (0 when nothing did).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, GuestMemory};

/// The words of a command line (quotes taken off).
pub fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut started) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(core::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// `option= value` pairs (sc's own syntax: the `=` ends the option name,
/// the value is the next word).
pub fn options(words: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if let Some((name, value)) = words[i].split_once('=') {
            if value.is_empty() {
                out.push((name.to_ascii_lowercase(), words.get(i + 1).cloned().unwrap_or_default()));
                i += 2;
                continue;
            }
            out.push((name.to_ascii_lowercase(), value.to_string()));
        }
        i += 1;
    }
    out
}

fn type_name(service_type: u32) -> &'static str {
    match service_type & !SERVICE_INTERACTIVE_PROCESS {
        SERVICE_KERNEL_DRIVER => "KERNEL_DRIVER",
        SERVICE_FILE_SYSTEM_DRIVER => "FILE_SYSTEM_DRIVER",
        SERVICE_WIN32_OWN_PROCESS => "WIN32_OWN_PROCESS",
        SERVICE_WIN32_SHARE_PROCESS => "WIN32_SHARE_PROCESS",
        _ => "USER_SERVICE",
    }
}

pub fn state_name(state: u32) -> &'static str {
    match state {
        SERVICE_STOPPED => "STOPPED",
        SERVICE_START_PENDING => "START_PENDING",
        SERVICE_STOP_PENDING => "STOP_PENDING",
        SERVICE_RUNNING => "RUNNING",
        SERVICE_CONTINUE_PENDING => "CONTINUE_PENDING",
        SERVICE_PAUSE_PENDING => "PAUSE_PENDING",
        SERVICE_PAUSED => "PAUSED",
        _ => "UNKNOWN",
    }
}

fn start_name(start: u32) -> &'static str {
    match start {
        SERVICE_BOOT_START => "BOOT_START",
        SERVICE_SYSTEM_START => "SYSTEM_START",
        SERVICE_AUTO_START => "AUTO_START",
        SERVICE_DEMAND_START => "DEMAND_START",
        _ => "DISABLED",
    }
}

/// What `sc query` prints of a service.
pub fn status_text(name: &str, status: &Status, ex: bool) -> String {
    let mut accepts = Vec::new();
    if status.controls_accepted & SERVICE_ACCEPT_STOP != 0 {
        accepts.push("STOPPABLE");
    } else {
        accepts.push("NOT_STOPPABLE");
    }
    accepts.push(if status.controls_accepted & SERVICE_ACCEPT_PAUSE_CONTINUE != 0 { "PAUSABLE" } else { "NOT_PAUSABLE" });
    accepts.push(if status.controls_accepted & SERVICE_ACCEPT_SHUTDOWN != 0 { "ACCEPTS_SHUTDOWN" } else { "IGNORES_SHUTDOWN" });
    let mut text = format!(
        "\r\nSERVICE_NAME: {name}\r\n        TYPE               : {:x}  {}\r\n        STATE              : {}  {}\r\n                                ({})\r\n        WIN32_EXIT_CODE    : {}  (0x{:x})\r\n        SERVICE_EXIT_CODE  : {}  (0x{:x})\r\n        CHECKPOINT         : 0x{:x}\r\n        WAIT_HINT          : 0x{:x}\r\n",
        status.service_type,
        type_name(status.service_type),
        status.state,
        state_name(status.state),
        accepts.join(", "),
        status.win32_exit_code,
        status.win32_exit_code,
        status.specific_exit_code,
        status.specific_exit_code,
        status.checkpoint,
        status.wait_hint
    );
    if ex {
        text.push_str(&format!("        PID                : {}\r\n        FLAGS              : \r\n", status.pid));
    }
    text
}

/// What `sc qc` prints of a service.
pub fn config_text(config: &Config) -> String {
    format!(
        "[SC] QueryServiceConfig SUCCESS\r\n\r\nSERVICE_NAME: {}\r\n        TYPE               : {:x}  {}\r\n        START_TYPE         : {}   {}\r\n        ERROR_CONTROL      : {}   {}\r\n        BINARY_PATH_NAME   : {}\r\n        LOAD_ORDER_GROUP   : {}\r\n        TAG                : 0\r\n        DISPLAY_NAME       : {}\r\n        DEPENDENCIES       : {}\r\n        SERVICE_START_NAME : {}\r\n",
        config.name,
        config.service_type,
        type_name(config.service_type),
        config.start,
        if config.start == SERVICE_AUTO_START && config.delayed { "AUTO_START  (DELAYED)" } else { start_name(config.start) },
        config.error_control,
        ["IGNORE", "NORMAL", "SEVERE", "CRITICAL"].get(config.error_control as usize).unwrap_or(&"NORMAL"),
        config.image_path,
        config.group,
        config.display_name,
        config.dependencies.join("\r\n                           : "),
        config.account
    )
}

/// `[SC] Call FAILED code:` and Windows' text for it.
pub fn failure_text(call: &str, code: u32) -> String {
    let text = crate::win32::misc::system_message(code).map(str::to_string).unwrap_or_default();
    format!("[SC] {call} FAILED {code}:\r\n\r\n{text}\r\n\r\n")
}

pub const USAGE: &str = "DESCRIPTION:\r\n        SC is a command line program used for communicating with the\r\n        Service Control Manager and services.\r\nUSAGE:\r\n        sc <command> [service name] <option1> <option2>...\r\n\r\n        Commands: query, queryex, qc, start, stop, delete, create,\r\n        config, description.\r\n";

/// Print to the program's standard output.
pub(crate) fn print(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) {
    print_to(ctx, memory, crate::win32::console_base::STD_OUTPUT, text);
}

/// Print to one of the program's standard handles (GetStdHandle's
/// `which`).
pub(crate) fn print_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, which: u32, text: &str) {
    let bytes = crate::win32::unicode::string_to_ansi(text);
    let call = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let out = call(memory, "GetStdHandle", &[which]);
    // The console's handles are the console layer's (a console window on
    // the desktop); a file or a pipe it was given is written as one.
    if crate::win32::dlls::registry::console().is_console(ctx, out) {
        crate::win32::dlls::registry::console().write_bytes(ctx, memory, out, &bytes);
        return;
    }
    // A pipe's write waits for room in the reader's buffer here: a
    // WriteFile that has to wait comes off the CPU to be made again, which
    // this call is not, so the end of a long text was lost (#3053).
    if crate::win32::ipc::runtime_write::write_waiting(ctx, memory, out, &bytes).is_some() {
        return;
    }
    let buffer = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32 + 8).unwrap_or(0);
    if buffer == 0 {
        return;
    }
    let _ = memory.write_bytes(buffer, &bytes);
    call(memory, "WriteFile", &[out, buffer, bytes.len() as u32, buffer + bytes.len() as u32, 0]);
    ctx.shared.borrow_mut().heap.free(buffer);
}

/// Run sc with the command line (its program name first); the exit code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, line: &str) -> u32 {
    let mut words = words(line);
    if !words.is_empty() {
        words.remove(0);
    }
    // `sc \\server ...`: this machine only.
    if words.first().is_some_and(|w| w.starts_with("\\\\")) {
        words.remove(0);
    }
    let (text, code) = command(ctx, memory, &words);
    print(ctx, memory, &text);
    code
}

/// Carry out one sc command: what it prints and its exit code.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, words: &[String]) -> (String, u32) {
    let Some(verb) = words.first().map(|w| w.to_ascii_lowercase()) else {
        return (USAGE.to_string(), 0);
    };
    let name = words.get(1).cloned().unwrap_or_default();
    let token = crate::win32::security::handles::effective(ctx);
    let manager = |access: u32| manager_access(&token, access).map_err(|code| failure_text("OpenSCManager", code));
    let open = |access: u32| -> Result<String, String> {
        let service = find(&name).ok_or_else(|| failure_text("OpenService", ERROR_SERVICE_DOES_NOT_EXIST))?;
        service_access(&service, &token, access).map_err(|code| failure_text("OpenService", code))?;
        Ok(service)
    };
    let result: Result<String, (String, u32)> = (|| {
        let fail = |text: String| {
            let code = text.split_whitespace().nth(3).and_then(|c| c.trim_end_matches(':').parse().ok()).unwrap_or(1);
            (text, code)
        };
        match verb.as_str() {
            "query" | "queryex" => {
                manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE).map_err(fail)?;
                let ex = verb == "queryex";
                if name.is_empty() {
                    // The services that run.
                    let mut text = String::new();
                    for service in names() {
                        let status = status(&service);
                        if status.state != SERVICE_STOPPED {
                            text.push_str(&status_text(&service, &status, ex));
                        }
                    }
                    return Ok(text);
                }
                let service = open(SERVICE_QUERY_STATUS).map_err(fail)?;
                Ok(status_text(&service, &status(&service), ex))
            }
            "qc" => {
                manager(SC_MANAGER_CONNECT).map_err(fail)?;
                let service = open(SERVICE_QUERY_CONFIG).map_err(fail)?;
                Ok(config_text(&config(&service).unwrap_or_default()))
            }
            "start" => {
                manager(SC_MANAGER_CONNECT).map_err(fail)?;
                let service = open(SERVICE_START | SERVICE_QUERY_STATUS).map_err(fail)?;
                loop {
                    match api::start_service(ctx, memory, &service, &words[2..]) {
                        Ok(true) => break,
                        Ok(false) => continue,
                        Err(code) => return Err(fail(failure_text("StartService", code))),
                    }
                }
                Ok(status_text(&service, &status(&service), true))
            }
            "stop" => {
                manager(SC_MANAGER_CONNECT).map_err(fail)?;
                let service = open(SERVICE_STOP | SERVICE_QUERY_STATUS).map_err(fail)?;
                let number = send_control(&service, SERVICE_CONTROL_STOP).map_err(|code| fail(failure_text("ControlService", code)))?;
                let began = std::time::Instant::now();
                while !control_handled(&service, number) && (began.elapsed().as_millis() as u64) < WAIT_MS {
                    crate::win32::sync::pause(ctx, memory, 20);
                }
                Ok(status_text(&service, &status(&service), false))
            }
            "delete" => {
                manager(SC_MANAGER_CONNECT).map_err(fail)?;
                let service = open(DELETE).map_err(fail)?;
                delete(&service).map_err(|code| fail(failure_text("DeleteService", code)))?;
                Ok("[SC] DeleteService SUCCESS\r\n".to_string())
            }
            "description" => {
                manager(SC_MANAGER_CONNECT).map_err(fail)?;
                let service = open(SERVICE_CHANGE_CONFIG).map_err(fail)?;
                set_description(&service, &words[2..].join(" ")).map_err(|code| fail(failure_text("ChangeServiceConfig2", code)))?;
                Ok("[SC] ChangeServiceConfig2 SUCCESS\r\n".to_string())
            }
            "create" | "config" => {
                let options = options(&words[2..]);
                let get = |key: &str| options.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
                let start = match get("start").map(|s| s.to_ascii_lowercase()).as_deref() {
                    None => None,
                    Some("boot") => Some(SERVICE_BOOT_START),
                    Some("system") => Some(SERVICE_SYSTEM_START),
                    Some("auto") | Some("delayed-auto") => Some(SERVICE_AUTO_START),
                    Some("demand") => Some(SERVICE_DEMAND_START),
                    Some("disabled") => Some(SERVICE_DISABLED),
                    Some(_) => return Err(fail(failure_text("ChangeServiceConfig", ERROR_INVALID_PARAMETER))),
                };
                // `start= delayed-auto`: automatic, after the others.
                let delayed = get("start").map(|s| s.eq_ignore_ascii_case("delayed-auto"));
                let service_type = match get("type").map(|s| s.to_ascii_lowercase()).as_deref() {
                    None => None,
                    Some("own") => Some(SERVICE_WIN32_OWN_PROCESS),
                    Some("share") => Some(SERVICE_WIN32_SHARE_PROCESS),
                    Some("kernel") => Some(SERVICE_KERNEL_DRIVER),
                    Some("filesys") => Some(SERVICE_FILE_SYSTEM_DRIVER),
                    Some(_) => return Err(fail(failure_text("ChangeServiceConfig", ERROR_INVALID_PARAMETER))),
                };
                if verb == "create" {
                    manager(SC_MANAGER_CREATE_SERVICE).map_err(fail)?;
                    let config = Config {
                        name: name.clone(),
                        service_type: service_type.unwrap_or(SERVICE_WIN32_OWN_PROCESS),
                        start: start.unwrap_or(SERVICE_DEMAND_START),
                        error_control: 1,
                        image_path: get("binpath").unwrap_or_default(),
                        display_name: get("displayname").unwrap_or_default(),
                        account: get("obj").unwrap_or_default(),
                        dependencies: get("depend").map(|d| d.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
                        delayed: delayed.unwrap_or(false),
                        ..Config::default()
                    };
                    create(&config).map_err(|code| fail(failure_text("CreateService", code)))?;
                    Ok("[SC] CreateService SUCCESS\r\n".to_string())
                } else {
                    manager(SC_MANAGER_CONNECT).map_err(fail)?;
                    let service = open(SERVICE_CHANGE_CONFIG).map_err(fail)?;
                    let dependencies = get("depend").map(|d| d.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect());
                    let change = Change { service_type, start, image_path: get("binpath"), display_name: get("displayname"), account: get("obj"), dependencies, ..Change::default() };
                    super::change(&service, &change).map_err(|code| fail(failure_text("ChangeServiceConfig", code)))?;
                    if let Some(delayed) = delayed {
                        set_delayed(&service, delayed).map_err(|code| fail(failure_text("ChangeServiceConfig2", code)))?;
                    }
                    Ok("[SC] ChangeServiceConfig SUCCESS\r\n".to_string())
                }
            }
            _ => Err((USAGE.to_string(), ERROR_INVALID_PARAMETER)),
        }
    })();
    match result {
        Ok(text) => (text, 0),
        Err((text, code)) => (text, code),
    }
}
