pub mod calls;

pub const STD_INPUT: u32 = -10i32 as u32;
pub const STD_OUTPUT: u32 = -11i32 as u32;
pub const STD_ERROR: u32 = -12i32 as u32;

pub const FIRST_HANDLE: u32 = 0x0CC0_0000;
pub const STD_HANDLES: [u32; 3] = [FIRST_HANDLE + 4, FIRST_HANDLE + 8, FIRST_HANDLE + 0xC];

pub fn std_handle_index(handle: u32) -> Option<usize> {
    STD_HANDLES.iter().position(|&h| h == handle)
}

pub const CTRL_C_EVENT: u32 = 0;
pub const CTRL_BREAK_EVENT: u32 = 1;
pub const CTRL_CLOSE_EVENT: u32 = 2;
pub const CTRL_LOGOFF_EVENT: u32 = 5;
pub const CTRL_SHUTDOWN_EVENT: u32 = 6;

pub fn ends_process(event: u32) -> bool {
    event == CTRL_CLOSE_EVENT || event == CTRL_LOGOFF_EVENT || event == CTRL_SHUTDOWN_EVENT
}

pub const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;
pub const ERROR_OPERATION_ABORTED: u32 = 995;


/// What a wait on a console's input is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    Text,
    Bytes,
    Record,
    Char,
    Signal,
}

impl Wants {
    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::Bytes)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub console: u32,
    pub wants: Wants,
}

const KEY_CONSOLE: u64 = 12 << 56;
pub fn key_of(console: u32) -> u64 {
    KEY_CONSOLE | u64::from(console)
}

pub fn input_came(console: u32) {
    crate::win32::kobj::wake(0, key_of(console));
    crate::win32::kobj::notify();
}

pub fn process_ended(pid: u32) {
    calls::clear_process(pid);
    crate::win32::dlls::registry::console().process_ended(pid);
}

pub fn thread_ended(pid: u32, thread: u32) {
    calls::clear_thread(pid, thread);
    crate::win32::dlls::registry::console().thread_ended(pid, thread);
}
