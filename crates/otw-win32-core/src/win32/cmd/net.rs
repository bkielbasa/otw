//! `net use` (#479): the connections to network shares, as Windows'
//! NET.EXE shows and makes them, through the host's WNet calls. Its
//! texts are Windows' (measured, `scripts/windows-oracle/smb479.py`, run
//! 50527619026); `net session` (#1895). The other `net` commands are not
//! there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exec::split_words;
use super::host::Error;
use super::{Cmd, Io};

const REMEMBERED: &str = "New connections will be remembered.\r\n\r\n";
const DONE: &str = "The command completed successfully.\r\n\r\n";
const NET_SYNTAX: &str = "The syntax of this command is:\r\n\r\nNET\r\n    [ ACCOUNTS | COMPUTER | CONFIG | CONTINUE | FILE | GROUP | HELP |\r\n      HELPMSG | LOCALGROUP | PAUSE | SESSION | SHARE | START |\r\n      STATISTICS | STOP | TIME | USE | USER | VIEW ]\r\n";

/// A `net use` local name: `Z:`, or `*` for the last free letter.
#[derive(Clone, Copy)]
enum Local {
    None,
    Letter(char),
    Any,
}

impl Cmd<'_> {
    /// `net use ...`, `net session ...`; for no word or another, NET's
    /// list of its commands, ERRORLEVEL 1 (mklink1895.cmd, run
    /// 51551537169: the list Windows prints, though OTW has only these).
    pub(super) fn net(&mut self, args: &str, io: Io) -> i32 {
        let words = split_words(args);
        match words.first().map(|w| w.to_ascii_lowercase()) {
            Some(word) if word == "use" => self.net_use(&words[1..], io),
            Some(word) if word == "session" => self.net_session(&words[1..], io),
            _ => {
                self.errln_raw(io, NET_SYNTAX);
                1
            }
        }
    }

    /// `net session` (#1895), which Git for Windows' setup runs to learn
    /// whether the user is an administrator: not elevated, "System error
    /// 5" and ERRORLEVEL 2; elevated, the server's sessions, of which OTW
    /// has none: "There are no entries in the list." (`\\computer`: that
    /// computer has no session, NET HELPMSG 2312), and `/delete` succeeds
    /// (mklink1895.cmd, run 51551537169, as an administrator and as a
    /// standard user).
    fn net_session(&mut self, words: &[String], io: Io) -> i32 {
        if !self.host.elevated() {
            return self.net_error(io, 5);
        }
        let delete = words.iter().any(|w| w.to_ascii_lowercase().starts_with("/d"));
        if words.iter().any(|w| w.starts_with("\\\\")) && !delete {
            self.errln_raw(io, "A session does not exist with that computer name.\r\n\r\nMore help is available by typing NET HELPMSG 2312.\r\n\r\n");
            return 2;
        }
        self.out(io, if delete { DONE } else { "There are no entries in the list.\r\n\r\n" });
        0
    }

    fn net_use(&mut self, words: &[String], io: Io) -> i32 {
        let mut names = Vec::new();
        let mut user = None;
        let mut delete = false;
        for word in words {
            let lower = word.to_ascii_lowercase();
            if let Some(switch) = lower.strip_prefix('/') {
                let (name, value) = switch.split_once(':').unwrap_or((switch, ""));
                match name {
                    "delete" | "d" => delete = true,
                    "user" | "u" => user = Some(word[word.find(':').map_or(word.len(), |i| i + 1)..].to_string()),
                    // Answered: `/y`, `/n`; `/persistent` is remembered
                    // by no one (connections end with the session).
                    "y" | "yes" | "n" | "no" | "persistent" | "p" | "savecred" => {}
                    _ => {
                        let _ = value;
                        self.errln_raw(io, &format!("The option {word} is unknown.\r\n\r\nMore help is available by typing NET HELPMSG 3506.\r\n\r\n"));
                        return 1;
                    }
                }
            } else {
                names.push(word.clone());
            }
        }
        let local = match names.first() {
            Some(name) if name == "*" => Local::Any,
            Some(name) if name.len() == 2 && name.ends_with(':') && name.as_bytes()[0].is_ascii_alphabetic() => Local::Letter(name.as_bytes()[0].to_ascii_uppercase() as char),
            _ => Local::None,
        };
        let rest: Vec<&String> = match local {
            Local::None => names.iter().collect(),
            _ => names.iter().skip(1).collect(),
        };
        let remote = rest.first().filter(|r| r.starts_with("\\\\")).map(|r| r.to_string());
        let password = rest.get(if remote.is_some() { 1 } else { 0 }).map(|p| p.to_string());
        if delete {
            return match (&local, &remote) {
                (Local::Any, _) => self.net_use_delete_all(io),
                (Local::Letter(letter), _) => self.net_use_delete(&format!("{letter}:"), io),
                (Local::None, Some(remote)) => self.net_use_delete(remote, io),
                (Local::None, None) => self.net_error(io, 2250),
            };
        }
        match (local, remote) {
            (Local::None, None) => {
                self.net_use_list(io);
                0
            }
            (Local::Letter(letter), None) => self.net_use_show(letter, io),
            (Local::Any, None) => self.net_error(io, 2250),
            (local, Some(remote)) => {
                let letter = match local {
                    Local::Letter(letter) => Some(letter),
                    Local::Any => match self.host.free_drive() {
                        Some(letter) => Some(letter),
                        None => return self.net_error(io, 85),
                    },
                    Local::None => None,
                };
                match self.host.add_connection(letter, &remote, user.as_deref(), password.as_deref()) {
                    Ok(()) => {
                        if let (Local::Any, Some(letter)) = (local, letter) {
                            self.out(io, &format!("Drive {letter}: is now connected to {remote}.\r\n\r\n"));
                        }
                        self.out(io, DONE);
                        0
                    }
                    Err(error) => self.net_failed(io, error),
                }
            }
        }
    }

    fn net_use_list(&mut self, io: Io) {
        let mut uses = self.host.connections();
        uses.sort();
        let mut text = String::from(REMEMBERED);
        if uses.is_empty() {
            text.push_str("There are no entries in the list.\r\n\r\n");
        } else {
            text.push_str("\r\nStatus       Local     Remote                    Network\r\n\r\n");
            text.push_str(&"-".repeat(79));
            text.push_str("\r\n");
            for (local, remote) in uses {
                let local = local.map(|l| format!("{l}:")).unwrap_or_default();
                text.push_str(&format!("{:<13}{:<10}{:<25} Microsoft Windows Network\r\n", "OK", local, remote));
            }
            text.push_str(DONE);
        }
        self.out(io, &text);
    }

    fn net_use_show(&mut self, letter: char, io: Io) -> i32 {
        let Some((_, remote)) = self.host.connections().into_iter().find(|(l, _)| *l == Some(letter)) else {
            return self.net_error(io, 2250);
        };
        self.out(
            io,
            &format!("Local name        {letter}:\r\nRemote name       {remote}\r\nResource type     Disk\r\nStatus            OK\r\n# Opens           0\r\n# Connections     1\r\n{DONE}"),
        );
        0
    }

    fn net_use_delete(&mut self, name: &str, io: Io) -> i32 {
        match self.host.cancel_connection(name) {
            Ok(()) => {
                self.out(io, &format!("{name} was deleted successfully.\r\n\r\n"));
                0
            }
            Err(error) => self.net_failed(io, error),
        }
    }

    /// `net use * /delete /y`: every connection.
    fn net_use_delete_all(&mut self, io: Io) -> i32 {
        let mut uses = self.host.connections();
        if uses.is_empty() {
            self.out(io, "There are no entries in the list.\r\n\r\n");
            return 0;
        }
        uses.sort();
        let mut text = String::from("You have these remote connections:\r\n\r\n");
        for (local, remote) in &uses {
            let local = local.map(|l| format!("{l}:")).unwrap_or_default();
            text.push_str(&format!("    {local:<16}{remote}\r\n"));
        }
        text.push_str("Continuing will cancel the connections.\r\n\r\n");
        self.out(io, &text);
        for (local, remote) in uses {
            let name = local.map(|l| format!("{l}:")).unwrap_or(remote);
            let _ = self.host.cancel_connection(&name);
        }
        self.out(io, DONE);
        0
    }

    fn net_failed(&mut self, io: Io, error: Error) -> i32 {
        match error {
            Error::System(code, _) => self.net_error(io, code),
            other => {
                let text = format!("{}\r\n\r\n", other.message());
                self.errln_raw(io, &text);
                2
            }
        }
    }

    /// NET's report of an error: its own text for a connection not
    /// found, "System error N has occurred." and Windows' text for the
    /// others (a wrong password as ERROR_INVALID_PASSWORD, as NET says
    /// it); ERRORLEVEL 2.
    fn net_error(&mut self, io: Io, code: u32) -> i32 {
        let text = match code {
            2250 => "The network connection could not be found.\r\n\r\nMore help is available by typing NET HELPMSG 2250.\r\n\r\n".to_string(),
            code => {
                let code = if code == 1326 { 86 } else { code };
                let message = crate::win32::misc::system_message(code).map_or_else(|| format!("Error {code}."), str::to_string);
                format!("System error {code} has occurred.\r\n\r\n{message}\r\n\r\n")
            }
        };
        self.errln_raw(io, &text);
        2
    }
}
