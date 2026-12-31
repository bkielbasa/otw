//! reg.exe's process: its command line, streams and files for
//! `registry::reg_exe` (#2848).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cmd::host::{Handle, Host, OpenMode};
use crate::win32::console::cmdhost::Win32Host;
use crate::win32::registry::reg_exe::{self, Io, Who};
use crate::win32::{ApiContext, GuestMemory};

/// `.reg` files are far smaller; a longer one is not read.
const LARGEST_FILE: usize = 64 << 20;

struct Process<'a> {
    host: Win32Host<'a>,
}

impl Process<'_> {
    fn write(&mut self, stream: usize, text: &str) {
        let handle = self.host.std_handles()[stream];
        let _ = self.host.write(handle, &crate::win32::unicode::string_to_ansi(text));
    }
}

impl Io for Process<'_> {
    fn out(&mut self, text: &str) {
        self.write(1, text);
    }

    fn err(&mut self, text: &str) {
        self.write(2, text);
    }

    fn line(&mut self) -> Option<String> {
        let input: Handle = self.host.std_handles()[0];
        self.host.read_line(input).ok().flatten()
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, u32> {
        let handle = self.host.open(path, OpenMode::Read).map_err(|e| e.code())?;
        let mut bytes = Vec::new();
        let mut part = vec![0; 0x8000];
        let result = loop {
            match self.host.read(handle, &mut part) {
                Ok(0) => break Ok(()),
                Ok(n) if bytes.len() + n <= LARGEST_FILE => bytes.extend_from_slice(&part[..n]),
                Ok(_) => break Err(8), // ERROR_NOT_ENOUGH_MEMORY
                Err(error) => break Err(error.code()),
            }
        };
        self.host.close(handle);
        result.map(|()| bytes)
    }

    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), u32> {
        let handle = self.host.open(path, OpenMode::Write).map_err(|e| e.code())?;
        let result = self.host.write(handle, bytes).map_err(|e| e.code());
        self.host.close(handle);
        result
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.host.metadata(path).is_ok()
    }
}

/// reg.exe's run: the exit code.
pub(super) fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let line: Vec<u16> = crate::win32::command_line_wide(ctx, memory);
    let words: Vec<String> = crate::win32::crt_base::split_command_line(&line).iter().skip(1).map(|w| String::from_utf16_lossy(w)).collect();
    let who = Who {
        token: crate::win32::security::handles::effective(ctx),
        x86: crate::win32::wow64(ctx),
        computer: crate::win32::netcfg::computer_name(),
    };
    let code = reg_exe::run(&mut Process { host: Win32Host::new(ctx, memory) }, &who, &words);
    crate::win32::registry::flush();
    code
}
