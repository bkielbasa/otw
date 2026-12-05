//! What programs ask the shell to show: a folder window (`ShellExecute`
//! of a folder, `SHOpenFolderAndSelectItems`) or a Settings page
//! (`ms-settings:` links).
//!
//! On Windows these go to Explorer, the shell's own process: shell32 in
//! the calling program finds Explorer's window and asks it to open the
//! folder (or starts `explorer.exe` when none runs). OTW's shell is no
//! process: its folder window and Settings belong to the desktop
//! (`crate::shell::Shell`), which runs in the kernel on bare metal. So a
//! program posts a [`Request`] here and goes on, as with system prompts
//! (`prompt`); the desktop takes the requests on its next step and shows
//! them (`Shell::poll_prompts`).
//!
//! Without a shell (the headless runner) nobody takes them: the request
//! is logged (`[shell] folder window ...`) and the call succeeds, as it
//! does on a Windows whose Explorer opens the window, so a program goes
//! on as it would there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use crate::win32::{prompt, ApiContext};

/// Something a program asked the shell to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// A folder window on `path` (`C:\WINDOWS`), with the items named in
    /// `select` (names in that folder) selected.
    Folder { path: String, select: Vec<String> },
    /// Settings, on the page an `ms-settings:` link names (`defaultapps`;
    /// empty: its first page).
    Settings(String),
}

#[cfg(not(test))]
static REQUESTS: Mutex<VecDeque<Request>> = Mutex::new(VecDeque::new());
// Tests run in parallel: each thread its own (as `prompt`'s host).
#[cfg(test)]
thread_local! {
    static REQUESTS: Mutex<VecDeque<Request>> = const { Mutex::new(VecDeque::new()) };
}

#[cfg(not(test))]
fn with_requests<T>(f: impl FnOnce(&mut VecDeque<Request>) -> T) -> T {
    f(&mut REQUESTS.lock().unwrap_or_else(PoisonError::into_inner))
}

#[cfg(test)]
fn with_requests<T>(f: impl FnOnce(&mut VecDeque<Request>) -> T) -> T {
    REQUESTS.with(|r| f(&mut r.lock().unwrap_or_else(PoisonError::into_inner)))
}

/// Ask the shell to show `request`. Whether a shell is there to take it
/// (without one, it is only logged).
pub fn ask(request: Request) -> bool {
    if !prompt::host_attached() {
        match &request {
            Request::Folder { path, select } if select.is_empty() => eprintln!("[shell] folder window {path} (no desktop shell to show it)"),
            Request::Folder { path, select } => eprintln!("[shell] folder window {path}, selecting {} (no desktop shell to show it)", select.join(", ")),
            Request::Settings(page) => eprintln!("[shell] Settings, page {page:?} (no desktop shell to show it)"),
        }
        return false;
    }
    with_requests(|r| {
        // The same window asked for twice before the shell looked: once.
        if r.back() != Some(&request) {
            r.push_back(request);
        }
    });
    true
}

/// For the shell: the next request, oldest first.
pub fn take_next() -> Option<Request> {
    with_requests(|r| r.pop_front())
}

/// Whether `verb` opens a folder (its `Folder`/`Directory` class's
/// verbs): none (the default verb), `open`, `explore`, `opennew`.
pub fn opens_folder(verb: &[u8]) -> bool {
    let verb = String::from_utf8_lossy(verb).to_ascii_lowercase();
    matches!(verb.as_str(), "" | "open" | "explore" | "opennew")
}

/// The page of an `ms-settings:` link (`ms-settings:defaultapps`:
/// `defaultapps`), None for anything else.
pub fn settings_page(file: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(file);
    let text = text.trim().trim_matches('"');
    let (scheme, page) = text.split_once(':')?;
    scheme.eq_ignore_ascii_case("ms-settings").then(|| page.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase())
}

/// The full path of `file` for `ShellExecute`: as it is when absolute,
/// else in `directory` (`lpDirectory`) when given, else in the process's
/// current directory.
pub fn full_path(ctx: &ApiContext, file: &[u8], directory: &[u8]) -> Vec<u8> {
    let file: Vec<u8> = String::from_utf8_lossy(file).trim().trim_matches('"').as_bytes().to_vec();
    let absolute = file.get(1) == Some(&b':') || file.starts_with(b"\\");
    if absolute || directory.is_empty() {
        return crate::win32::crt::absolute(ctx, &file);
    }
    let mut joined = directory.to_vec();
    if !joined.ends_with(b"\\") {
        joined.push(b'\\');
    }
    joined.extend_from_slice(&file);
    crate::win32::crt::absolute(ctx, &joined)
}

/// `ShellExecute(Ex)` of `file` with `verb`: when it is a folder that
/// verb opens, or an `ms-settings:` link, the shell is asked to show it.
/// Whether it was one of those (the call succeeds).
pub fn shell_execute(ctx: &ApiContext, verb: &[u8], file: &[u8], directory: &[u8]) -> bool {
    if let Some(page) = settings_page(file) {
        ask(Request::Settings(page));
        return true;
    }
    if file.is_empty() || !opens_folder(verb) || crate::win32::assoc::url_scheme(&String::from_utf8_lossy(file)).is_some() {
        return false;
    }
    let path = full_path(ctx, file, directory);
    let error = ctx.shared.borrow().last_error;
    let is_dir = crate::win32::crt::host_path_in(ctx, &path).is_some_and(|p| p.is_dir());
    // (Looking is no failure of the caller's.)
    ctx.shared.borrow_mut().last_error = error;
    if !is_dir {
        return false;
    }
    ask(Request::Folder { path: String::from_utf8_lossy(&path).into_owned(), select: Vec::new() });
    true
}

/// `SHOpenFolderAndSelectItems`: the folder `folder` (a full path) and
/// the items to select (`items`: each a full path, or a name in the
/// folder). With no items, `folder` is itself the item: its parent opens
/// with it selected. The request: the folder and the names selected.
pub fn select_items(folder: &str, items: &[String]) -> Request {
    let folder = folder.trim_end_matches('\\');
    if items.is_empty() {
        return match folder.rsplit_once('\\') {
            Some((parent, name)) if !name.is_empty() && !parent.is_empty() => {
                let parent = if parent.len() == 2 && parent.ends_with(':') { format!("{parent}\\") } else { parent.to_string() };
                Request::Folder { path: parent, select: vec![name.to_string()] }
            }
            // A drive's root: the drive itself.
            _ => Request::Folder { path: format!("{folder}\\"), select: Vec::new() },
        };
    }
    let select = items
        .iter()
        .map(|item| {
            let item = item.trim_end_matches('\\');
            match item.rsplit_once('\\') {
                Some((_, name)) => name.to_string(),
                None => item.to_string(),
            }
        })
        .filter(|name| !name.is_empty())
        .collect();
    let path = if folder.len() == 2 && folder.ends_with(':') { format!("{folder}\\") } else { folder.to_string() };
    Request::Folder { path, select }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("otw-explorer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS").join("SYSTEM")).unwrap();
        std::fs::write(root.join("WINDOWS").join("WIN.INI"), b"[windows]\r\n").unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        root
    }

    #[test]
    fn requests_wait_for_the_shell_and_without_one_are_only_logged() {
        let folder = Request::Folder { path: "C:\\WINDOWS".into(), select: Vec::new() };
        // The headless runner: nobody shows it.
        assert!(!ask(folder.clone()));
        assert_eq!(take_next(), None);
        prompt::attach_host();
        assert!(ask(folder.clone()));
        // Asked twice in a row: one window.
        assert!(ask(folder.clone()));
        assert!(ask(Request::Settings("defaultapps".into())));
        assert_eq!(take_next(), Some(folder));
        assert_eq!(take_next(), Some(Request::Settings("defaultapps".into())));
        assert_eq!(take_next(), None);
    }

    #[test]
    fn folders_open_with_their_verbs_only() {
        for verb in ["", "open", "OPEN", "explore", "opennew"] {
            assert!(opens_folder(verb.as_bytes()), "{verb}");
        }
        for verb in ["edit", "print", "runas", "find", "properties"] {
            assert!(!opens_folder(verb.as_bytes()), "{verb}");
        }
    }

    #[test]
    fn shell_execute_of_a_folder_asks_the_shell_for_a_folder_window() {
        let root = drive("execute");
        prompt::attach_host();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"C:\\WINDOWS".to_vec();
        // `start C:\WINDOWS` in cmd: ShellExecuteEx(NULL verb).
        assert!(shell_execute(&ctx, b"", b"C:\\WINDOWS", b""));
        assert!(matches!(take_next(), Some(Request::Folder { path, select }) if path.eq_ignore_ascii_case("C:\\WINDOWS") && select.is_empty()));
        // Relative: in lpDirectory, else in the current directory.
        assert!(shell_execute(&ctx, b"explore", b"SYSTEM", b"C:\\WINDOWS"));
        assert!(matches!(take_next(), Some(Request::Folder { path, .. }) if path.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM")));
        assert!(shell_execute(&ctx, b"open", b"\"SYSTEM\"", b""));
        assert!(matches!(take_next(), Some(Request::Folder { path, .. }) if path.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM")));
        // Not a folder, not a folder's verb, not there: not the shell's.
        assert!(!shell_execute(&ctx, b"open", b"C:\\WINDOWS\\WIN.INI", b""));
        assert!(!shell_execute(&ctx, b"print", b"C:\\WINDOWS", b""));
        assert!(!shell_execute(&ctx, b"open", b"C:\\NOWHERE", b""));
        assert!(!shell_execute(&ctx, b"open", b"https://example.com/", b""));
        assert_eq!(take_next(), None);
        // A Settings page.
        assert!(shell_execute(&ctx, b"open", b"ms-settings:defaultapps", b""));
        assert_eq!(take_next(), Some(Request::Settings("defaultapps".into())));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn settings_links_name_their_page() {
        assert_eq!(settings_page(b"ms-settings:defaultapps").as_deref(), Some("defaultapps"));
        assert_eq!(settings_page(b"MS-SETTINGS:DefaultApps?registeredAppUser=Firefox").as_deref(), Some("defaultapps"));
        assert_eq!(settings_page(b"ms-settings:").as_deref(), Some(""));
        assert_eq!(settings_page(b"C:\\WINDOWS"), None);
        assert_eq!(settings_page(b"https://example.com"), None);
    }

    #[test]
    fn open_folder_and_select_items_opens_the_parent_of_a_single_item() {
        // cidl 0: the item itself (Firefox's "Show in Folder").
        assert_eq!(select_items("C:\\Users\\ann\\Downloads\\setup.exe", &[]), Request::Folder { path: "C:\\Users\\ann\\Downloads".into(), select: vec!["setup.exe".into()] });
        assert_eq!(select_items("C:\\WINDOWS", &[]), Request::Folder { path: "C:\\".into(), select: vec!["WINDOWS".into()] });
        assert_eq!(select_items("C:\\", &[]), Request::Folder { path: "C:\\".into(), select: Vec::new() });
        // Items in the folder, by full path or by name.
        let items = ["C:\\WINDOWS\\WIN.INI".to_string(), "NOTEPAD.EXE".to_string()];
        assert_eq!(select_items("C:\\WINDOWS\\", &items), Request::Folder { path: "C:\\WINDOWS".into(), select: vec!["WIN.INI".into(), "NOTEPAD.EXE".into()] });
    }
}
