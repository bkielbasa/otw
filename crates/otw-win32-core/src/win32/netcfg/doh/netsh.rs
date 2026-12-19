//! NETSH.EXE, built in, for its DNS-over-HTTPS commands (#526): `netsh
//! dns add|set encryption [server=]<address> [dohtemplate=]<template>
//! [[autoupgrade=]yes|no] [[udpfallback=]yes|no]`, `netsh dns delete
//! encryption [server=]<address> [[protocol=]doh|dot]`, `netsh dns show
//! encryption [[server=]<address>]`, `netsh dns add|set global
//! [doh=]yes|no|auto` and `netsh dns show global`. Other contexts and
//! commands are not there.
//!
//! What each writes and prints was measured (`scripts/windows-oracle/
//! doh526.ps1`, testdata `doh526-windows.txt`): the listing's layout and
//! order, the error lines and exit codes (a syntax error exits 0, a bad
//! value 1), `add` over an entry replacing it, `set` of a server not
//! listed adding it, flags not given set to no. The DoH-only commands are
//! Windows Server 2022's (no DoT, which OTW does not have); the help OTW
//! prints is its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::IpAddr;

use super::{Entry, Global};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const SYNTAX: &str = "The syntax supplied for this command is not valid. Check help for the correct syntax.\r\n";
const MISSING: &str = "One or more essential parameters were not entered.\r\nVerify the required parameters, and reenter them.\r\n";

/// OTW's own help for each command.
const ADD_USAGE: &str = "Usage: add encryption [server=]<IP address> [dohtemplate=]<string> [[autoupgrade=]yes|no] [[udpfallback=]yes|no]\r\n\r\n    Lists a DNS server's DNS-over-HTTPS template; with autoupgrade=yes its\r\n    lookups go over HTTPS, with udpfallback=yes in plain text when HTTPS fails.\r\n\r\n";
const SET_USAGE: &str = "Usage: set encryption [server=]<IP address> [dohtemplate=]<string> [[autoupgrade=]yes|no] [[udpfallback=]yes|no]\r\n\r\n    Changes a DNS server's DNS-over-HTTPS template and switches.\r\n\r\n";
const DELETE_USAGE: &str = "Usage: delete encryption [server=]<IP address> [[protocol=]doh|dot]\r\n\r\n    Takes a DNS server off the DNS-over-HTTPS list.\r\n\r\n";
const SHOW_USAGE: &str = "Usage: show encryption [[server=]<IP address>]\r\n\r\n    Shows the DNS-over-HTTPS list, or one server of it.\r\n\r\n";
const GLOBAL_USAGE: &str = "Usage: add global [[doh=]yes|no|auto]\r\n\r\n    no: never DNS over HTTPS; yes: where a server or a network card says so;\r\n    auto: every listed server over HTTPS only.\r\n\r\n";
const DNS_HELP: &str = "\r\nCommands in this context (OTW):\r\nadd encryption    - Lists a DNS server's DNS-over-HTTPS template.\r\nadd global        - Sets the computer's DNS-over-HTTPS switch.\r\ndelete encryption - Takes a DNS server off the DNS-over-HTTPS list.\r\nset encryption    - Changes a DNS server's DNS-over-HTTPS template.\r\nset global        - Sets the computer's DNS-over-HTTPS switch.\r\nshow encryption   - Shows the DNS-over-HTTPS list.\r\nshow global       - Shows the computer's DNS-over-HTTPS switch.\r\n";

/// A failure netsh tells by its system message: the text, two blank
/// lines, exit code 1.
fn failed(code: u32) -> (String, u32) {
    let text = crate::win32::misc::system_message(code).unwrap_or("");
    (format!("{text}\r\n\r\n\r\n"), 1)
}

fn syntax(lead: &str, usage: &str) -> (String, u32) {
    (format!("{lead}{SYNTAX}\r\n{usage}"), 0)
}

/// The arguments by tag: `tag=value` or, in order, plain values; an
/// unknown tag or more values than tags is an error.
fn tagged(words: &[String], tags: &[&str]) -> Result<Vec<Option<String>>, String> {
    let mut values = vec![None; tags.len()];
    let mut next = 0;
    for word in words {
        let (tag, value) = match word.split_once('=') {
            Some((tag, value)) => match tags.iter().position(|t| t.eq_ignore_ascii_case(tag)) {
                Some(index) => (index, value.to_string()),
                None => return Err(format!("'{tag}' is not a valid argument for this command.\r\n")),
            },
            None if next < tags.len() => (next, word.clone()),
            None => return Err(String::new()),
        };
        values[tag] = Some(value);
        next = tag + 1;
    }
    Ok(values)
}

fn yes_no(value: Option<&str>) -> Result<bool, (String, u32)> {
    match value.map(str::to_ascii_lowercase).as_deref() {
        None | Some("no") => Ok(false),
        Some("yes") => Ok(true),
        Some(_) => Err(failed(ERROR_NOT_FOUND)),
    }
}

const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOT_FOUND: u32 = 1168;

fn address(text: &str) -> Result<IpAddr, (String, u32)> {
    text.parse::<IpAddr>().map_err(|_| failed(ERROR_INVALID_PARAMETER))
}

/// A template netsh takes: an http or https URL with a host (Windows
/// keeps `http://` ones too).
fn template_ok(template: &str) -> bool {
    let lower = template.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
}

/// One server's settings, as `show encryption` lists them.
pub fn listing(entry: &Entry) -> String {
    let word = |on: bool| if on { "yes" } else { "no" };
    format!(
        "Encryption settings for {} \r\n{}\r\nDNS-over-HTTPS template     : {}\r\nAuto-upgrade                : {}\r\nUDP-fallback                : {}\r\n\r\n",
        entry.server,
        "-".repeat(70),
        entry.template,
        word(entry.auto_upgrade),
        word(entry.udp_fallback)
    )
}

/// Whether a command changes the settings (an administrator's).
pub fn changes(words: &[String]) -> bool {
    let lower: Vec<String> = words.iter().take(3).map(|w| w.to_ascii_lowercase()).collect();
    lower.first().is_some_and(|c| c == "dns") && matches!(lower.get(1).map(String::as_str), Some("add" | "set" | "delete")) && lower.len() == 3
}

/// Carry out netsh's command `words` (after the program's name): what it
/// prints and its exit code.
pub fn run(words: &[String]) -> (String, u32) {
    let lower: Vec<String> = words.iter().map(|w| w.to_ascii_lowercase()).collect();
    let not_found = || (format!("The following command was not found: {}.\r\n", words.join(" ")), 1);
    let help = |w: Option<&String>| w.is_some_and(|w| matches!(w.as_str(), "/?" | "?" | "-?" | "help"));
    match lower.first().map(String::as_str) {
        None => return (DNS_HELP.to_string(), 0),
        Some("dns") => {}
        Some(_) => return not_found(),
    }
    let rest = &words[lower.len().min(3)..];
    match (lower.get(1).map(String::as_str), lower.get(2).map(String::as_str)) {
        (None, _) | (Some("/?" | "?" | "-?" | "help"), None) => (DNS_HELP.to_string(), 0),
        (Some("add" | "set" | "delete" | "show"), None) => (DNS_HELP.to_string(), 0),
        (Some(verb @ ("add" | "set")), Some("encryption")) => {
            let usage = if verb == "add" { ADD_USAGE } else { SET_USAGE };
            if help(rest.first()) {
                return (format!("\r\n{usage}"), 0);
            }
            let values = match tagged(rest, &["server", "dohtemplate", "autoupgrade", "udpfallback"]) {
                Ok(values) => values,
                Err(lead) => return syntax(&lead, usage),
            };
            let (Some(server), Some(template)) = (values[0].as_deref(), values[1].as_deref()) else {
                return syntax("", usage);
            };
            let server = match address(server) {
                Ok(server) => server,
                Err(failure) => return failure,
            };
            let (auto_upgrade, udp_fallback) = match (yes_no(values[2].as_deref()), yes_no(values[3].as_deref())) {
                (Ok(a), Ok(u)) => (a, u),
                (Err(failure), _) | (_, Err(failure)) => return failure,
            };
            if !template_ok(template) {
                return ("\r\n".to_string(), 1);
            }
            super::save(&Entry { server, template: template.to_string(), auto_upgrade, udp_fallback });
            ("\r\n".to_string(), 0)
        }
        (Some("delete"), Some("encryption")) => {
            if help(rest.first()) {
                return (format!("\r\n{DELETE_USAGE}"), 0);
            }
            let values = match tagged(rest, &["server", "protocol"]) {
                Ok(values) => values,
                Err(lead) => return syntax(&lead, DELETE_USAGE),
            };
            let Some(server) = values[0].as_deref() else {
                return syntax(MISSING, DELETE_USAGE);
            };
            let server = match address(server) {
                Ok(server) => server,
                Err(failure) => return failure,
            };
            match values[1].as_deref().map(str::to_ascii_lowercase).as_deref() {
                // DoT's settings: OTW keeps none.
                Some("dot") => {}
                None | Some("doh") => super::delete(server),
                Some(_) => return failed(ERROR_NOT_FOUND),
            }
            ("\r\n".to_string(), 0)
        }
        (Some("show"), Some("encryption")) => {
            if help(rest.first()) {
                return (format!("\r\n{SHOW_USAGE}"), 0);
            }
            let values = match tagged(rest, &["server"]) {
                Ok(values) => values,
                Err(lead) => return syntax(&lead, SHOW_USAGE),
            };
            let entries = match values[0].as_deref() {
                Some(server) => match address(server) {
                    Ok(server) => super::entry(server).into_iter().collect(),
                    Err(failure) => return failure,
                },
                None => super::entries(),
            };
            let mut text = String::from("\r\n");
            for entry in &entries {
                text.push_str(&listing(entry));
            }
            (text, 0)
        }
        (Some("add" | "set"), Some("global")) => {
            if help(rest.first()) {
                return (format!("\r\n{GLOBAL_USAGE}"), 0);
            }
            let values = match tagged(rest, &["doh"]) {
                Ok(values) => values,
                Err(lead) => return syntax(&lead, GLOBAL_USAGE),
            };
            let global = match values[0].as_deref().map(str::to_ascii_lowercase).as_deref() {
                None => return syntax("", GLOBAL_USAGE),
                Some("no") => Global::No,
                Some("yes") => Global::Yes,
                Some("auto") => Global::Auto,
                Some(_) => return failed(ERROR_NOT_FOUND),
            };
            super::set_global(global);
            ("\r\n".to_string(), 0)
        }
        (Some("show"), Some("global")) => {
            let state = match super::global() {
                Global::No => "disabled",
                Global::Yes => "enabled",
                Global::Auto => "auto enabled",
            };
            (format!("\r\nDoH settings                : {state}\r\n\r\n"), 0)
        }
        _ => not_found(),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "OTW_Netsh").then_some(0)
}

/// NETSH.EXE's entry: its command line carried out, its text printed,
/// its exit code.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, _args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let line = crate::win32::command_line_text(ctx, memory);
    let mut words = crate::win32::services::sc::words(&line);
    if !words.is_empty() {
        words.remove(0);
    }
    let token = crate::win32::security::handles::effective(ctx);
    let (text, code) = if changes(&words) && !(token.elevated || token.is_legacy()) {
        // The DNS Client's settings are the computer's: an administrator's.
        failed(5)
    } else {
        run(&words)
    };
    crate::win32::services::sc::print(ctx, memory, &text);
    Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
}

#[cfg(test)]
#[path = "netsh_tests.rs"]
mod tests;
