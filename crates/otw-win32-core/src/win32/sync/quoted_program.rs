//! The command line a program started by CreateProcess reads when it was
//! named by the command line alone, unquoted, in a folder with a space
//! (#2210): Windows, having looked past a space for the program, puts it
//! in quotes for the child. The MSYS2 runtime starts its console helper
//! so (`C:\Program Files\Git\usr\bin\cygwin-console-helper.exe 0x904
//! 0x908`), and the helper reads the events to signal from its argv: with
//! the line as it was given they were "Files\Git\..." and 0x904, the
//! runtime waited for its event for ever and bash gave no prompt.
//!
//! What Windows does is `scripts/windows-oracle/cmdline2210.c`
//! (`testdata/cmdline2210-windows.txt`; Server 2025 and 2022, x64 and x86
//! alike): the words that named the program are quoted as they were
//! given (no extension added), the rest is kept to the blank; a program
//! found before the first space, one already quoted and one named by the
//! application name leave the line alone; the caller's own buffer is
//! never changed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::launch::program_candidates;
use crate::win32::ApiContext;

/// What ends a word of the command line that may name the program.
pub(super) fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// `command_line`, as the child started from `path` gets it.
pub(super) fn for_child(ctx: &ApiContext, application: &[u8], command_line: Vec<u8>, path: &[u8]) -> Vec<u8> {
    let Some(&first) = command_line.first() else {
        return command_line;
    };
    // (A line that starts with a blank was not measured.)
    if !application.is_empty() || first == b'"' || is_blank(first) {
        return command_line;
    }
    let ends = command_line.iter().enumerate().filter(|(_, &b)| is_blank(b)).map(|(at, _)| at).chain([command_line.len()]);
    for end in ends {
        // The first words the program's path comes from are the ones it
        // was found by: `first_program` takes the first place there is.
        let name = &command_line[..end];
        if program_candidates(ctx, name, b"").iter().any(|candidate| candidate == path) {
            if !name.iter().copied().any(is_blank) {
                return command_line;
            }
            return [b"\"".as_slice(), name, b"\"", &command_line[end..]].concat();
        }
    }
    command_line
}

#[cfg(all(test, feature = "std"))]
#[path = "quoted_program_tests.rs"]
mod tests;
