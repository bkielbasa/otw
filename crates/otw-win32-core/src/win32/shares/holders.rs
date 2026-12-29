//! Who has a file (#1866): what the Restart Manager names to an installer
//! that cannot replace it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shares {
    /// The processes that have the file at host path `path`, by any of its
    /// names, in the order they opened it: a handle that reads, writes or
    /// deletes it, then the program they run or a DLL they have loaded. As
    /// Windows' Restart Manager counts them (`rm1866.c`), not a handle for
    /// its attributes only, nor a file loaded as data.
    pub fn holders(&self, path: &str) -> Vec<u32> {
        let key = key(path);
        let opens = self.files.get(&key).into_iter().flatten().filter(|open| open.uses != 0).map(|open| open.owner.0);
        let mut pids: Vec<u32> = Vec::new();
        for pid in opens.chain(self.image_loaders(&key)) {
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
        pids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const READ: u32 = 0x8000_0000;
    const ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

    #[test]
    fn those_who_read_it_have_it_not_those_who_look_at_its_attributes() {
        let mut s = Shares::new();
        let file = "/c/app/held.txt";
        s.open(file, (7, 0x10), uses(READ), ALL).unwrap();
        s.open(file, (5, 0x10), uses(READ), ALL).unwrap();
        s.open(file, (7, 0x14), uses(READ), ALL).unwrap();
        s.open(file, (9, 0x10), uses(0x80), ALL).unwrap();
        s.open("/c/app/other.txt", (4, 0x10), uses(READ), ALL).unwrap();
        assert_eq!(s.holders(file), [7, 5], "each once, the first to open it first");
        assert_eq!(s.holders(&file.to_uppercase()), [7, 5]);
        s.release(7, None);
        assert_eq!(s.holders(file), [5]);
        assert!(s.holders("/c/app/none.txt").is_empty());
    }

    #[test]
    fn a_loaded_dll_and_a_running_program_are_held_a_data_file_is_not() {
        let drive = crate::win32::crt::TestDir::drive("holders1866");
        let dll = drive.join("PLUGIN.DLL");
        std::fs::write(&dll, b"MZ").unwrap();
        let path = dll.to_string_lossy().into_owned();
        let mut s = Shares::new();
        s.hold(&path, (3, 0x1000_0000), loaded::Kind::Image);
        s.hold(&path, (4, loaded::PROGRAM), loaded::Kind::Image);
        s.hold(&path, (6, 0x2000_0002), loaded::Kind::Data);
        assert_eq!(s.holders(&path), [3, 4]);
        s.let_go((3, 0x1000_0000));
        assert_eq!(s.holders(&path), [4]);
    }
}
