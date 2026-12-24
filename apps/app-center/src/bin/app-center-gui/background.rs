//! `app-center-gui --background`: the daily check for app updates, out of
//! sight (the rules are `app_center::update_check`'s).
//!
//! It starts at log-on from the user's Run key, which the App Center's
//! window adds ([`register_at_logon`]). One runs per user (a named
//! mutex). A hidden window keeps a timer; when a check is due and the
//! computer is on mains power, a thread reads the index, the uninstall
//! registry and the App Center's state and finds the updates. When some
//! are new, an icon appears in the notification area with a balloon
//! ("3 apps can be updated"); clicking either opens the App Center on its
//! Updates page (`--updates`) and takes the icon away. Nothing is ever
//! installed from here.

use crate::shell::wide;
use app_center::source::{default_cache_dir, Http, Source, DEFAULT_SOURCE};
use app_center::update_check::{
    self, find_updates, Conditions, Decision, Notice, Record, RUN_VALUE, UPDATES_ARG,
};
use app_center::upgrade::{self, State};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO,
    NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, KillTimer, LoadIconW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, TranslateMessage, IDI_APPLICATION,
    MSG, SW_SHOWNORMAL, WM_APP, WM_DESTROY, WM_TIMER, WNDCLASSEXW,
};

/// The notification area's callback message.
const WM_TRAY: u32 = WM_APP + 10;
/// A check's result is waiting in the channel.
const WM_CHECKED: u32 = WM_APP + 11;
const TIMER_CHECK: usize = 1;
const TRAY_ID: u32 = 1;
/// The longest a timer waits before the rules are asked again (a sleeping
/// computer's timers fall behind the clock).
const MAX_WAIT_SECS: u64 = 60 * 60;
/// After log-on, a moment for the network and the desktop to settle.
const FIRST_WAIT_SECS: u64 = 20;
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn exe_path() -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: buf has its length of room; 0 means the current program.
    let n = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// Adds the background check to the user's Run key, unless a value is
/// there already (the user may have switched it off in Startup apps,
/// which keeps the value and notes the switch elsewhere).
pub fn register_at_logon() {
    let Some(exe) = exe_path() else {
        return;
    };
    let command = wide(&update_check::run_command(std::path::Path::new(&exe)));
    let (path, name) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut key: HKEY = 0;
    // SAFETY: strings are NUL-terminated and outlive the calls; key is
    // closed below.
    unsafe {
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            path.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        ) != 0
        {
            return;
        }
        let exists = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0;
        if !exists {
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                command.as_ptr() as *const u8,
                (command.len() * 2) as u32,
            );
        }
        RegCloseKey(key);
    }
}

/// The App Center saw these updates (its own check, in the window): the
/// background check does not announce them again.
pub fn note_seen(updates: &[upgrade::Available]) {
    let path = update_check::default_record_file();
    let mut record = Record::load(&path);
    let before = record.clone();
    record.seen(updates);
    if record != before {
        let _ = record.save(&path);
    }
}

fn conditions() -> Conditions {
    // SAFETY: the structure is written on success.
    unsafe {
        let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut status) == 0 {
            return Conditions::default();
        }
        Conditions::from_power(status.ACLineStatus, status.SystemStatusFlag).with_hint(connectivity_hint())
    }
}

/// IP Helper's `GetNetworkConnectivityHint` (Windows 10 2004 and later,
/// and OTW, #574): the connection's cost. Looked up, so that the App
/// Center still starts where it is missing.
fn connectivity_hint() -> Option<[u8; 12]> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type Hint = unsafe extern "system" fn(*mut [u8; 12]) -> u32;
    let name: Vec<u16> = "iphlpapi.dll\0".encode_utf16().collect();
    // SAFETY: the function, if there, has this signature (NTSTATUS
    // GetNetworkConnectivityHint(NL_NETWORK_CONNECTIVITY_HINT *)), and
    // writes the 12-byte structure.
    unsafe {
        let module = LoadLibraryW(name.as_ptr());
        if module == 0 {
            return None;
        }
        let function = GetProcAddress(module, b"GetNetworkConnectivityHint\0".as_ptr())?;
        let function: Hint = std::mem::transmute(function);
        let mut hint = [0u8; 12];
        (function(&mut hint) == 0).then_some(hint)
    }
}

struct Background {
    hwnd: HWND,
    tx: Sender<Result<Vec<upgrade::Available>, String>>,
    rx: Receiver<Result<Vec<upgrade::Available>, String>>,
    checking: bool,
    icon_shown: bool,
}

thread_local! {
    static BG: std::cell::RefCell<Option<Background>> = const { std::cell::RefCell::new(None) };
}

fn copy_into(dst: &mut [u16], s: &str) {
    let units: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..units.len()].copy_from_slice(&units);
    dst[units.len()] = 0;
}

impl Background {
    fn wait(&self, secs: u64) {
        let secs = secs.clamp(1, MAX_WAIT_SECS);
        // SAFETY: plain call; the same id restarts the timer.
        unsafe {
            SetTimer(self.hwnd, TIMER_CHECK, (secs * 1000) as u32, None);
        }
    }

    /// Asks the rules what to do, and does it.
    fn tick(&mut self) {
        if self.checking {
            return;
        }
        let record = Record::load(&update_check::default_record_file());
        match record.decide(now(), conditions()) {
            Decision::Check => self.start_check(),
            Decision::Wait(secs) => self.wait(secs),
            Decision::Postpone { secs, .. } => self.wait(secs),
        }
    }

    fn start_check(&mut self) {
        // A source given (APP_CENTER_SOURCE) switches the community
        // catalogue on, as --source does on the command line.
        fn with_source(mut repos: app_center::repos::Repositories) -> app_center::repos::Repositories {
            if std::env::var_os("APP_CENTER_SOURCE").is_some() {
                repos.community().enabled = true;
            }
            repos
        }
        self.checking = true;
        // SAFETY: plain call.
        unsafe {
            KillTimer(self.hwnd, TIMER_CHECK);
        }
        let (tx, hwnd) = (self.tx.clone(), self.hwnd);
        std::thread::spawn(move || {
            let result = (|| {
                let base =
                    std::env::var("APP_CENTER_SOURCE").unwrap_or_else(|_| DEFAULT_SOURCE.into());
                let source = Source::new(&base, Http::new(), default_cache_dir());
                let state = State::load(&upgrade::default_state_file())?;
                let apps = app_center::winsys::installed_apps();
                let (repos, _) = app_center::repos::load_file(&app_center::repos::list_file());
                find_updates(&source, &with_source(repos), &apps, &state)
            })()
            .map_err(|e| e.to_string());
            if tx.send(result).is_ok() {
                // SAFETY: may be called from any thread.
                unsafe {
                    PostMessageW(hwnd, WM_CHECKED, 0, 0);
                }
            }
        });
    }

    fn checked(&mut self) {
        let Ok(result) = self.rx.try_recv() else {
            return;
        };
        self.checking = false;
        let path = update_check::default_record_file();
        let mut record = Record::load(&path);
        let notice = match result {
            Ok(updates) => record.succeeded(now(), &updates),
            Err(_) => {
                // Quiet: tried again later.
                record.failed(now());
                None
            }
        };
        let _ = record.save(&path);
        if let Some(notice) = notice {
            self.show(&notice);
        }
        self.tick();
    }

    fn show(&mut self, notice: &Notice) {
        // SAFETY: the structure is fully initialised and lives across the
        // call.
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = TRAY_ID;
            data.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_INFO;
            data.uCallbackMessage = WM_TRAY;
            data.hIcon = LoadIconW(0, IDI_APPLICATION);
            copy_into(&mut data.szTip, &format!("App Center: {}", notice.title));
            copy_into(&mut data.szInfoTitle, &notice.title);
            copy_into(&mut data.szInfo, &notice.text);
            data.dwInfoFlags = NIIF_INFO;
            let message = if self.icon_shown { NIM_MODIFY } else { NIM_ADD };
            self.icon_shown = Shell_NotifyIconW(message, &data) != 0 || self.icon_shown;
        }
    }

    fn hide(&mut self) {
        if !self.icon_shown {
            return;
        }
        // SAFETY: as in show.
        unsafe {
            let mut data: NOTIFYICONDATAW = std::mem::zeroed();
            data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            data.hWnd = self.hwnd;
            data.uID = TRAY_ID;
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.icon_shown = false;
    }

    /// Opens the App Center on its Updates page.
    fn open_updates(&mut self) {
        self.hide();
        let Some(exe) = exe_path() else {
            return;
        };
        let (open, file, args) = (wide("open"), wide(&exe), wide(UPDATES_ARG));
        // SAFETY: strings are NUL-terminated and live across the call.
        unsafe {
            ShellExecuteW(
                self.hwnd,
                open.as_ptr(),
                file.as_ptr(),
                args.as_ptr(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let handled = BG.with(|b| {
        // (Not while a call from here sends a message back.)
        let mut b = b.try_borrow_mut().ok()?;
        let bg = b.as_mut()?;
        match msg {
            WM_TIMER if wparam == TIMER_CHECK => bg.tick(),
            WM_CHECKED => bg.checked(),
            WM_TRAY if update_check::opens_updates(lparam as u32) => bg.open_updates(),
            WM_DESTROY => {
                bg.hide();
                PostQuitMessage(0);
            }
            _ => return None,
        }
        Some(0)
    });
    match handled {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run() {
    let mutex = wide("Local\\OTWAppCenterUpdateCheck");
    // SAFETY: plain calls; the mutex lives as long as the process.
    unsafe {
        if CreateMutexW(std::ptr::null(), 0, mutex.as_ptr()) == 0
            || GetLastError() == ERROR_ALREADY_EXISTS
        {
            // Another one is checking already.
            return;
        }
    }
    let class = wide("OTWAppCenterUpdateCheck");
    // SAFETY: standard window class registration, window creation and
    // message loop; the window is never shown.
    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: 0,
        };
        if RegisterClassExW(&wc) == 0 {
            return;
        }
        let title = wide("App Center updates");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            hinstance,
            std::ptr::null(),
        );
        if hwnd == 0 {
            return;
        }
        let (tx, rx) = channel();
        BG.with(|b| {
            let bg = Background {
                hwnd,
                tx,
                rx,
                checking: false,
                icon_shown: false,
            };
            bg.wait(FIRST_WAIT_SECS);
            *b.borrow_mut() = Some(bg);
        });
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        BG.with(|b| {
            if let Some(mut bg) = b.borrow_mut().take() {
                bg.hide();
            }
        });
    }
}
