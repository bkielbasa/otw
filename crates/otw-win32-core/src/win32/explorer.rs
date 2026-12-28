//! What programs ask the shell to show: a folder window (`ShellExecute`
//! of a folder, `SHOpenFolderAndSelectItems`), a Settings page
//! (`ms-settings:` links) or a picture in the shell's picture viewer
//! (`ShellExecute` of a picture nothing usable opens, #1031).
//!
//! On Windows these go to Explorer, the shell's own process: shell32 in
//! the calling program finds Explorer's window and asks it to open the
//! folder (or starts `explorer.exe` when none runs). OTW's shell is no
//! process: its folder window and Settings belong to the desktop
//! (OTW's `Shell`), which runs in the kernel on bare metal. So a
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
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, PoisonError,
    },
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
    /// A URL nothing opens for the user yet (no choice made, no class of
    /// its protocol's own) that applications registered for its protocol
    /// could: the shell asks which of them opens it ("How do you want to
    /// open this?", #593).
    OpenUrl(String),
    /// A file (its full path) or a link that the user is to choose a
    /// program for: the shell's Open with picker (#2441). `exec`: the one
    /// chosen opens it too (`ShellExecute` of what no class knows,
    /// `OpenAs_RunDLL`, `SHOpenWithDialog` with OAIF_EXEC).
    OpenWith { file: String, exec: bool },
    /// The same, `exec`, for a program that waits for the answer
    /// (`OpenWith.exe FILE`, #2463).
    OpenWithFor { file: String, asker: Asker },
    /// A picture (`C:\My Documents\a.png`) no program that is there is
    /// associated with: the shell's picture viewer shows it (#1031).
    Picture(String),
    /// One of [`SHELL_PROGRAMS`] started by its name, with its arguments
    /// (#2400).
    Program { name: &'static str, arguments: String },
}

/// Who waits for the Open with picker: the program asking keeps one copy,
/// the request, then the picker shown, the other. The picker is closed,
/// however it went, once its copy is gone.
#[derive(Clone, Debug, Default)]
pub struct Asker(std::sync::Arc<AtomicBool>);

impl Asker {
    /// The picker's: the user chose a program.
    pub fn chosen(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// The asking program's: whether a program was chosen, None while the
    /// picker is (or waits to be) shown.
    pub fn answer(&mut self) -> Option<bool> {
        std::sync::Arc::get_mut(&mut self.0).map(|chosen| *chosen.get_mut())
    }
}

/// Two askers are the same only when it is one program asking once.
impl PartialEq for Asker {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Asker {}

/// Windows' programs that OTW's shell is itself: no file on the drive, the
/// shell opens its own window for each (the launcher's command for it).
pub const SHELL_PROGRAMS: [&str; 3] = ["explorer", "taskmgr", "control"];

/// The one of [`SHELL_PROGRAMS`] that bare name `name` (`taskmgr`,
/// `Explorer.exe`) is.
pub fn shell_program(name: &str) -> Option<&'static str> {
    let name = name.trim().trim_matches('"').to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    SHELL_PROGRAMS.into_iter().find(|program| *program == stem)
}

/// What `explorer.exe` is asked to show by its command line: the path
/// (empty: none named), and whether it is to be selected in its folder
/// (`/select,C:\a.txt`; `/e,`, `/n,` and `/root,` only change the window).
pub fn explorer_arguments(arguments: &str) -> (bool, String) {
    let mut rest = arguments.trim();
    let mut select = false;
    while rest.starts_with('/') {
        let (switch, after) = rest.split_once(',').unwrap_or((rest, ""));
        select |= switch.trim().eq_ignore_ascii_case("/select");
        rest = after.trim();
    }
    (select, rest.trim_matches('"').to_string())
}

/// `ShellExecute(Ex)` "open" of one of [`SHELL_PROGRAMS`] by its bare name,
/// after the lookup (`assoc::for_shell_execute`) found no such file
/// (`resolved` is the name itself): the shell is asked to open its own,
/// and the call succeeds (#2400). False when it is none, or no shell is
/// there to ask (the call fails as for any file that is not there). A path
/// given to Explorer is made full here, in the program's `directory`.
pub fn open_shell_program(ctx: &ApiContext, verb: &[u8], file: &[u8], directory: &[u8], resolved: &[u8], parameters: &[u8]) -> bool {
    if resolved != file || !(verb.is_empty() || verb.eq_ignore_ascii_case(b"open")) {
        return false;
    }
    let Some(name) = shell_program(&String::from_utf8_lossy(file)) else { return false };
    let mut arguments = String::from_utf8_lossy(parameters).trim().to_string();
    if name == "explorer" {
        let (select, path) = explorer_arguments(&arguments);
        let full = if path.is_empty() || crate::win32::assoc::url_scheme(&path).is_some() { path } else { String::from_utf8_lossy(&full_path(ctx, path.as_bytes(), directory)).into_owned() };
        arguments = if select { format!("/select,{full}") } else { full };
    }
    ask(Request::Program { name, arguments })
}

static REQUESTS: Mutex<VecDeque<Request>> = Mutex::new(VecDeque::new());
// Unit tests run in parallel: each thread its own (as `prompt`'s host).
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_REQUESTS: Mutex<VecDeque<Request>> = const { Mutex::new(VecDeque::new()) };
}

fn with_requests<T>(f: impl FnOnce(&mut VecDeque<Request>) -> T) -> T {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_REQUESTS.with(|r| f(&mut r.lock().unwrap_or_else(PoisonError::into_inner)));
    }
    f(&mut REQUESTS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Ask the shell to show `request`. Whether a shell is there to take it
/// (without one, it is only logged).
pub fn ask(request: Request) -> bool {
    if !prompt::host_attached() {
        match &request {
            Request::Folder { path, select } if select.is_empty() => eprintln!("[shell] folder window {path} (no desktop shell to show it)"),
            Request::Folder { path, select } => eprintln!("[shell] folder window {path}, selecting {} (no desktop shell to show it)", select.join(", ")),
            Request::Settings(page) => eprintln!("[shell] Settings, page {page:?} (no desktop shell to show it)"),
            Request::OpenUrl(url) => eprintln!("[shell] which program opens {url}? (no desktop shell to ask)"),
            Request::OpenWith { file, .. } | Request::OpenWithFor { file, .. } => eprintln!("[shell] Open with: which program opens {file}? (no desktop shell to ask)"),
            Request::Picture(path) => eprintln!("[shell] picture viewer {path} (no desktop shell to show it)"),
            Request::Program { name, arguments } => eprintln!("[shell] {name} {arguments} (no desktop shell to open it)"),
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

/// `ShellExecute(Ex)` of a URL `file` that nothing opens for the user
/// (no choice made, no class of its protocol's own) while applications
/// registered for its protocol (`userchoice::registered_for`): as Windows
/// shows "How do you want to open this?", the shell is asked which of
/// them opens it, and the call succeeds. False when it is no such URL,
/// the verb is not `open`, none is registered, or no shell is there to
/// ask (the call fails with SE_ERR_NOASSOC, as before).
pub fn offer_url_choice(ctx: &ApiContext, verb: &[u8], file: &[u8]) -> bool {
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    url_choice_request(&hkcu, verb, file).is_some_and(ask)
}

/// The request `offer_url_choice` makes for user `hkcu`, if any.
pub fn url_choice_request(hkcu: &str, verb: &[u8], file: &[u8]) -> Option<Request> {
    if !(verb.is_empty() || verb.eq_ignore_ascii_case(b"open")) {
        return None;
    }
    let url = String::from_utf8_lossy(file).trim().trim_matches('"').to_string();
    let scheme = crate::win32::assoc::url_scheme(&url)?;
    if crate::win32::assoc::open_command(&url, "open", "", hkcu).is_some() || crate::win32::userchoice::registered_for(hkcu, scheme).is_empty() {
        return None;
    }
    Some(Request::OpenUrl(url))
}

/// `ShellExecute(Ex)` "open" (or no verb) of a picture (`file`, in
/// `directory` when relative) that, after the association lookup
/// (`assoc::for_shell_execute`), became `resolved`: when nothing is
/// associated with it (`resolved` is the file itself, or the user chose
/// the shell's viewer) or the program associated with it is not there,
/// the shell's picture viewer is asked to show it, and the call succeeds.
/// False when it is no such picture, a program that is there opens it, or
/// no shell is there to ask (the call goes on as before).
pub fn open_picture(ctx: &ApiContext, verb: &[u8], file: &[u8], directory: &[u8], resolved: &[u8]) -> bool {
    let text = String::from_utf8_lossy(file).trim().trim_matches('"').to_string();
    if !(verb.is_empty() || verb.eq_ignore_ascii_case(b"open")) || crate::win32::assoc::url_scheme(&text).is_some() || !crate::win32::assoc::is_picture(&text) {
        return false;
    }
    let path = full_path(ctx, file, directory);
    let error = ctx.shared.borrow().last_error;
    let there = |path: &[u8]| crate::win32::crt::host_path_in(ctx, path).is_some_and(|p| p.is_file());
    let is_file = there(&path);
    // (A bare name the lookup found in the current folder is the picture
    // itself, no program.)
    let program = (resolved != file && crate::win32::sync::is_program(resolved)).then(|| String::from_utf8_lossy(resolved).into_owned());
    // A program named in full that is not on the drive (uninstalled, its
    // class left behind) opens nothing; a bare name is looked for later.
    let usable = program.as_deref().is_some_and(|program| !(program.get(1..2) == Some(":") || program.starts_with('\\')) || there(program.as_bytes()));
    // (Looking is no failure of the caller's.)
    ctx.shared.borrow_mut().last_error = error;
    picture_request(&String::from_utf8_lossy(&path), is_file, usable).is_some_and(ask)
}

/// The request `open_picture` makes for picture `path` (a file there or
/// not) that a program that is there opens (`usable`) or not.
pub fn picture_request(path: &str, is_file: bool, usable: bool) -> Option<Request> {
    (is_file && !usable && crate::win32::assoc::is_picture(path)).then(|| Request::Picture(path.to_string()))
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
        let root = crate::win32::crt::TestDir::drive(&format!("explorer-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS").join("SYSTEM")).unwrap();
        std::fs::write(root.join("WINDOWS").join("WIN.INI"), b"[windows]\r\n").unwrap();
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
    fn shell_execute_of_a_url_no_program_is_chosen_for_asks_which_registered_one_opens_it() {
        // #593: after Firefox's silent install no UserChoice names a
        // browser and there is no `https` class; Firefox registered itself.
        use crate::win32::registry;
        let root = drive("url-choice");
        let ctx = ApiContext::default();
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        let url = b"https://example.com/";
        // Nothing registered: no question, ShellExecute fails as before.
        prompt::attach_host();
        assert!(!offer_url_choice(&ctx, b"open", url));
        let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Firefox-1", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "https", b"FirefoxURL-1");
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-1\\shell\\open\\command", "", b"\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
        // Registered: the shell is asked, for `open` (or no verb) only.
        assert!(offer_url_choice(&ctx, b"", b"\"https://example.com/\""));
        assert_eq!(take_next(), Some(Request::OpenUrl("https://example.com/".into())));
        assert!(!offer_url_choice(&ctx, b"print", url));
        assert_eq!(url_choice_request(&hkcu, b"open", b"ftp://example.com/"), None, "nothing registered for ftp");
        assert_eq!(url_choice_request(&hkcu, b"open", b"C:\\WINDOWS\\WIN.INI"), None, "no URL");
        // Once the user chose Firefox, it opens without a question.
        crate::win32::userchoice::choose(&hkcu, "https", "FirefoxURL-1");
        assert_eq!(url_choice_request(&hkcu, b"open", url), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shell_execute_of_a_picture_nothing_usable_opens_asks_the_shells_viewer() {
        // #1031: a program's ShellExecute("open", "a.png") with nothing
        // registered failed with SE_ERR_NOASSOC while a double click
        // opened the shell's viewer (#616).
        use crate::win32::registry;
        let root = drive("picture");
        std::fs::create_dir_all(root.join("PICS")).unwrap();
        std::fs::write(root.join("PICS").join("a.png"), b"png").unwrap();
        std::fs::write(root.join("PICS").join("notes.txt"), b"x").unwrap();
        prompt::attach_host();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"C:\\PICS".to_vec();
        let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
        let open = |verb: &[u8], file: &[u8], directory: &[u8]| {
            let (resolved, _) = crate::win32::assoc::for_shell_execute(&ctx, verb, file, b"", directory);
            open_picture(&ctx, verb, file, directory, &resolved)
        };
        // Nothing registered: the viewer, for `open` or no verb, by a
        // full path, in lpDirectory or the current folder.
        assert!(open(b"open", b"C:\\PICS\\a.png", b""));
        assert!(matches!(take_next(), Some(Request::Picture(path)) if path.eq_ignore_ascii_case("C:\\PICS\\a.png")));
        assert!(open(b"", b"\"a.png\"", b"C:\\PICS"));
        assert!(matches!(take_next(), Some(Request::Picture(path)) if path.eq_ignore_ascii_case("C:\\PICS\\a.png")));
        assert!(open(b"open", b"a.png", b""));
        assert!(matches!(take_next(), Some(Request::Picture(path)) if path.eq_ignore_ascii_case("C:\\PICS\\a.png")));
        // Not a picture, not there, another verb, a URL: not the viewer's.
        assert!(!open(b"open", b"C:\\PICS\\notes.txt", b""));
        assert!(!open(b"open", b"C:\\PICS\\gone.png", b""));
        assert!(!open(b"print", b"C:\\PICS\\a.png", b""));
        assert!(!open(b"edit", b"C:\\PICS\\a.png", b""));
        assert!(!open(b"open", b"https://example.com/a.png", b""));
        assert_eq!(take_next(), None);
        // A program registered for .png that is there wins.
        let program = "C:\\IrfanView\\i_view32.exe";
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png", "", b"IrfanView.png");
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\IrfanView.png\\shell\\open\\command", "", format!("\"{program}\" \"%1\"").as_bytes());
        std::fs::create_dir_all(root.join("IrfanView")).unwrap();
        std::fs::write(root.join("IrfanView").join("i_view32.exe"), b"MZ").unwrap();
        assert!(!open(b"open", b"C:\\PICS\\a.png", b""));
        assert_eq!(take_next(), None);
        // Uninstalled, its class left behind: the viewer again.
        std::fs::remove_file(root.join("IrfanView").join("i_view32.exe")).unwrap();
        assert!(open(b"open", b"C:\\PICS\\a.png", b""));
        assert!(matches!(take_next(), Some(Request::Picture(_))));
        // The user chose the viewer in Default apps over a program there.
        std::fs::write(root.join("IrfanView").join("i_view32.exe"), b"MZ").unwrap();
        crate::win32::assoc::choose(".png", &crate::win32::assoc::picture_viewer(), &hkcu);
        assert!(crate::win32::assoc::viewer_chosen(".PNG", &hkcu));
        assert!(open(b"open", b"C:\\PICS\\a.png", b""));
        assert!(matches!(take_next(), Some(Request::Picture(_))));
        // The request's own rule.
        assert_eq!(picture_request("C:\\a.jpg", true, false), Some(Request::Picture("C:\\a.jpg".into())));
        assert_eq!(picture_request("C:\\a.jpg", true, true), None);
        assert_eq!(picture_request("C:\\a.jpg", false, false), None);
        assert_eq!(picture_request("C:\\a.tif", true, false), None);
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
