//! `mklink` (#1895): symbolic links, hard links and directory junctions,
//! as cmd.exe makes them and says so (measured,
//! `scripts/windows-oracle/mklink1895.cmd`, run 51551537169, Server 2025
//! and 2022 alike; kept as `testdata/mklink1895-windows.txt`):
//!
//! - no argument text at all: the usage; fewer than two names: "The
//!   syntax of the command is incorrect." and the usage; more than two:
//!   that line alone; `/?`: the usage. All on stderr, ERRORLEVEL 1.
//! - `/D`, `/H` and `/J` anywhere among the names (`/H` wins over `/D`);
//!   a quoted switch is a name; another switch is `Invalid switch -
//!   "x".`.
//! - made: `symbolic link created for LINK <<===>> TARGET` (`Hardlink`,
//!   `Junction`), both as typed without their quotes, on stdout,
//!   ERRORLEVEL 0; refused: the system's text for the error on stderr,
//!   ERRORLEVEL 1.
//!
//! A symbolic link's target is kept as typed; a hard link's and a
//! junction's are full paths from the current folder. OTW's file layer
//! has hard links; symbolic links and junctions it refuses
//! (ERROR_NOT_SUPPORTED) for now.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exec::split_words;
use super::host::Error;
use super::{path, Cmd, Io};

pub(super) const USAGE: &str = "Creates a symbolic link.\r\n\r\nMKLINK [[/D] | [/H] | [/J]] Link Target\r\n\r\n        /D      Creates a directory symbolic link.  Default is a file\r\n                symbolic link.\r\n        /H      Creates a hard link instead of a symbolic link.\r\n        /J      Creates a Directory Junction.\r\n        Link    Specifies the new symbolic link name.\r\n        Target  Specifies the path (relative or absolute) that the new link\r\n                refers to.\r\n";

const SYNTAX: &str = "The syntax of the command is incorrect.";

/// What `mklink` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Hard,
    Junction,
}

impl Cmd<'_> {
    /// `mklink [[/D] | [/H] | [/J]] Link Target`.
    pub(super) fn mklink(&mut self, args: &str, io: Io) -> i32 {
        if args.is_empty() {
            self.errln_raw(io, USAGE);
            return 1;
        }
        let (mut directory, mut hard, mut junction) = (false, false, false);
        let mut names = Vec::new();
        for word in split_words(args) {
            let Some(switch) = word.strip_prefix('/') else {
                names.push(path::unquote(&word).to_string());
                continue;
            };
            match switch.to_ascii_lowercase().as_str() {
                "d" => directory = true,
                "h" => hard = true,
                "j" => junction = true,
                "?" => {
                    self.errln_raw(io, USAGE);
                    return 1;
                }
                _ => {
                    self.errln(io, &format!("Invalid switch - \"{switch}\"."));
                    return 1;
                }
            }
        }
        if names.len() != 2 {
            self.errln(io, SYNTAX);
            if names.len() < 2 {
                self.errln_raw(io, USAGE);
            }
            return 1;
        }
        let kind = if hard {
            Kind::Hard
        } else if junction {
            Kind::Junction
        } else if directory {
            Kind::Directory
        } else {
            Kind::File
        };
        let (link, target) = (&names[0], &names[1]);
        let full = self.full_path(link);
        let made = match kind {
            Kind::Hard => {
                let target = self.full_path(target);
                self.host.hard_link(&full, &target)
            }
            Kind::Junction => {
                let target = self.full_path(target);
                self.host.junction(&full, &target)
            }
            Kind::File | Kind::Directory => self.host.symbolic_link(&full, target, kind == Kind::Directory),
        };
        match made {
            Ok(()) => {
                let what = match kind {
                    Kind::Hard => "Hardlink",
                    Kind::Junction => "Junction",
                    Kind::File | Kind::Directory => "symbolic link",
                };
                self.outln(io, &format!("{what} created for {link} <<===>> {target}"));
                0
            }
            Err(error) => {
                let text = match error {
                    Error::System(_, text) => text,
                    other => Error::system(other.code()).message().to_string(),
                };
                self.errln(io, &text);
                1
            }
        }
    }
}

#[cfg(test)]
#[path = "mklink_tests.rs"]
mod tests;
