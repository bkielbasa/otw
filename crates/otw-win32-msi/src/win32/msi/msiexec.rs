//! MSIEXEC.EXE, built in: `msiexec /i package.msi [PROPERTY=value ...]`,
//! `/x package.msi` or `/x {ProductCode}`, `/f` to install again, with
//! `/q`, `/qn`, `/quiet`, `/passive` and `/qb` for less or no user
//! interface, `/norestart` and `/l* log` taken. The shell opens `.msi`
//! files with it.
//!
//! A per-machine package needs an administrator: an unelevated user is
//! asked first (User Account Control), as Windows Installer's service
//! would. Without `/q`, a progress window shows the install going and the
//! result is shown in a message box (OTW shows none of a package's own
//! dialogs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{api, db::Database};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_COMMAND_LINE: u32 = 1639;
const ERROR_INSTALL_USEREXIT: u32 = 1602;

/// What a command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    /// `i` install, `x` remove, `f` install again.
    pub action: char,
    /// A package's path, or a product code.
    pub target: String,
    pub quiet: bool,
    /// The package's properties, as given.
    pub properties: String,
}

/// The arguments of a command line (quotes kept out).
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    out.push(core::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// Parse msiexec's command line (without the program's own name).
pub fn parse(line: &str) -> Option<Command> {
    let mut command = Command::default();
    let mut properties = Vec::new();
    let words = words(line);
    let mut i = 0;
    while i < words.len() {
        let word = &words[i];
        let lower = word.to_ascii_lowercase();
        if let Some(option) = lower.strip_prefix('/').or_else(|| lower.strip_prefix('-')) {
            match option {
                // `/x{ProductCode}`, as Windows takes it too.
                o if (o.starts_with('x') || o.starts_with('i')) && o[1..].starts_with('{') => {
                    command.action = if o.starts_with('x') { 'x' } else { 'i' };
                    command.target = word[2..].to_string();
                }
                "i" | "package" | "x" | "uninstall" | "f" => {
                    command.action = match option {
                        "x" | "uninstall" => 'x',
                        "f" => 'f',
                        _ => 'i',
                    };
                    i += 1;
                    command.target = words.get(i)?.clone();
                }
                "quiet" => command.quiet = true,
                o if o.starts_with('q') => command.quiet = !matches!(o, "qf" | "qr"),
                "passive" => command.quiet = true,
                "norestart" | "promptrestart" | "forcerestart" => {}
                o if o.starts_with('l') => i += 1,
                // `/fa`, `/fomus`...: repair modes.
                o if o.starts_with('f') => {
                    command.action = 'f';
                    i += 1;
                    command.target = words.get(i)?.clone();
                }
                _ => {}
            }
        } else if word.contains('=') {
            // NAME=value, quoted again if it has spaces.
            let (name, value) = word.split_once('=').unwrap_or((word, ""));
            if value.contains(' ') {
                properties.push(format!("{name}=\"{value}\""));
            } else {
                properties.push(word.clone());
            }
        } else if command.target.is_empty() {
            // `msiexec package.msi`.
            command.action = 'i';
            command.target = word.clone();
        }
        i += 1;
    }
    command.properties = properties.join(" ");
    (command.action != '\0' && !command.target.is_empty()).then_some(command)
}

/// Whether a package installs for all users (ALLUSERS=1, or 2).
fn per_machine(ctx: &ApiContext, package: &str, properties: &str) -> bool {
    let given = api::parse_properties(properties);
    if let Some((_, value)) = given.iter().find(|(n, _)| n == "ALLUSERS") {
        return !value.is_empty();
    }
    let path = package.as_bytes().to_vec();
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|h| std::fs::read(h).ok()) else {
        return false;
    };
    Database::open(bytes)
        .map(|db| db.records("Property").iter().any(|r| r.str("Property") == "ALLUSERS" && !r.str("Value").is_empty()))
        .unwrap_or(false)
}

/// A command line without the program's own name (which goes first).
fn after_program(line: &str) -> &str {
    let line = line.trim_start();
    if let Some(quoted) = line.strip_prefix('"') {
        quoted.split_once('"').map_or("", |(_, rest)| rest)
    } else {
        line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest)
    }
}

/// Whether the package msiexec's `command_line` (its program name first)
/// names, a path relative to `directory`, is a 64-bit one (its summary's
/// platform x64 or Arm64): a program for Windows NT gets the msiexec as
/// wide as the package, whose DLL custom actions run in its process
/// (#535). `None` when there is no package file to read (a product code,
/// no such file, not a package).
pub fn package_is64(command_line: &[u8], directory: &[u8]) -> Option<bool> {
    let line = String::from_utf8_lossy(command_line).into_owned();
    let command = parse(after_program(&line))?;
    if command.target.starts_with('{') {
        return None;
    }
    let path = crate::win32::crt::absolute_in(directory, command.target.as_bytes());
    let bytes = std::fs::read(crate::win32::crt::host_path(&path)?).ok()?;
    let platform = Database::open(bytes).ok()?.summary.platform().to_ascii_lowercase();
    Some(platform.contains("x64") || platform.contains("amd64") || platform.contains("arm64"))
}

/// Run msiexec with the command line (its program name first); the exit
/// code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, line: &str) -> u32 {
    let rest = after_program(line);
    // Windows Installer's custom action server (#660).
    if let Some((id, dll, function)) = super::server::parse(rest) {
        return api::run_server(ctx, memory, id, &dll, &function);
    }
    let Some(command) = parse(rest) else {
        crate::win32::controls::message_box(
            ctx,
            memory,
            0,
            b"Usage: msiexec /i package.msi [PROPERTY=value] | /x package.msi | /x {ProductCode} [/quiet]",
            b"Windows Installer",
            0x40,
        );
        return ERROR_INVALID_COMMAND_LINE;
    };
    let target = if command.target.starts_with('{') {
        command.target.clone()
    } else {
        String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, command.target.as_bytes())).into_owned()
    };
    let package = if target.starts_with('{') {
        let mut sys = api::OtwSystem { ctx };
        super::products::info(&mut sys, &target, "LocalPackage").unwrap_or_default()
    } else {
        target.clone()
    };
    // An administrator's rights for a per-machine package, as the user
    // agrees.
    let token = ctx.shared.borrow().token.clone();
    if !token.elevated && !token.is_legacy() && per_machine(ctx, &package, &command.properties) {
        let pid = ctx.shared.borrow().pid;
        let program = crate::win32::security::elevation::Program { file_name: "msiexec.exe".into(), ..Default::default() };
        let answer = crate::win32::security::elevation::ask(&token, &package, &program, || {
            memory.pump(true);
            !memory.stopping() && !crate::win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
        });
        match answer {
            Ok(elevated) => ctx.shared.borrow_mut().token = elevated,
            Err(_) => return ERROR_INSTALL_USEREXIT,
        }
    }
    let name = package.rsplit('\\').next().unwrap_or(&package).to_string();
    // msiexec's own install; without /q, with a progress window (#482).
    let shown = Some(!command.quiet);
    let code = match command.action {
        'x' => api::remove_product(ctx, memory, &target, &command.properties, shown),
        'f' => api::install_package(ctx, memory, &package, &format!("{} REINSTALL=ALL", command.properties), shown),
        _ => api::install_package(ctx, memory, &package, &command.properties, shown),
    };
    if !command.quiet {
        let text = match (code, command.action) {
            (0 | 3010, 'x') => format!("{name} was removed."),
            (0 | 3010, _) => format!("{name} was installed."),
            (ERROR_INSTALL_USEREXIT, _) => format!("{name}: cancelled."),
            (1619, _) => format!("This installation package could not be opened: {name}."),
            // What stopped it, as Windows Installer says it (#482: "Out of
            // disk space -- Volume: 'C:'; ...").
            (other, _) => match api::take_error(ctx) {
                Some(error) => format!("{name} could not be installed.\n\n{error}"),
                None => format!("{name} could not be installed (error {other})."),
            },
        };
        let icon = if matches!(code, 0 | 3010) { 0x40 } else { 0x10 };
        crate::win32::controls::message_box_text(ctx, memory, 0, &text, "Windows Installer", icon);
    }
    code
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn command_lines_say_what_to_do() {
        let c = parse(r#"/i "C:\My Files\app.msi" /qn INSTALLDIR="C:\Program Files\App" REBOOT=ReallySuppress /l*v "C:\log.txt""#).unwrap();
        assert_eq!((c.action, c.target.as_str(), c.quiet), ('i', "C:\\My Files\\app.msi", true));
        assert_eq!(c.properties, "INSTALLDIR=\"C:\\Program Files\\App\" REBOOT=ReallySuppress");
        let c = parse("/X{43B0D101-A022-48F4-9D04-BA404CEB1D53}").unwrap();
        assert_eq!((c.action, c.target.as_str()), ('x', "{43B0D101-A022-48F4-9D04-BA404CEB1D53}"));
        let c = parse("/x {43B0D101-A022-48F4-9D04-BA404CEB1D53} /passive").unwrap();
        assert_eq!((c.action, c.quiet), ('x', true));
        let c = parse("C:\\app.msi").unwrap();
        assert_eq!((c.action, c.target.as_str(), c.quiet), ('i', "C:\\app.msi", false));
        assert!(parse("/qn").is_none());
        assert!(parse("/i").is_none());
    }

    /// #535: msiexec is as wide as the package it is given (its summary's
    /// platform), found by its full or relative path; a product code or a
    /// missing file says nothing.
    #[test]
    fn a_packages_platform_says_how_wide_msiexec_is() {
        let root = crate::win32::crt::TestDir::drive("msiexec-width").kept();
        std::fs::create_dir_all(root.join("Pkg")).unwrap();
        std::fs::write(root.join("Pkg/x64.msi"), super::super::testing::package_for("{11111111-1111-1111-1111-111111111111}", "1.0", false, true)).unwrap();
        std::fs::write(root.join("Pkg/x86.msi"), super::super::testing::package_for("{22222222-2222-2222-2222-222222222222}", "1.0", false, false)).unwrap();
        assert_eq!(package_is64(br#""C:\WINDOWS\SYSTEM\msiexec.exe" /i "C:\Pkg\x64.msi" /qn"#, b"C:\\"), Some(true));
        assert_eq!(package_is64(b"msiexec /i x86.msi", b"C:\\Pkg"), Some(false));
        assert_eq!(package_is64(b"msiexec /x x64.msi /quiet", b"C:\\Pkg"), Some(true));
        assert_eq!(package_is64(b"msiexec /x {11111111-1111-1111-1111-111111111111}", b"C:\\Pkg"), None);
        assert_eq!(package_is64(b"msiexec /i missing.msi", b"C:\\Pkg"), None);
        assert_eq!(package_is64(b"msiexec", b"C:\\Pkg"), None);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A program's memory whose waits give the desktop its turn
    /// (`on_pump`), as the User Account Control screen gets it while
    /// msiexec waits for the answer.
    struct Waiting<'a> {
        memory: crate::win32::nt6::testing::Sparse,
        on_pump: &'a mut dyn FnMut(),
    }

    impl GuestMemory for Waiting<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn pump(&mut self, _block: bool) {
            (self.on_pump)();
        }
    }

    /// #482, as LibreOffice's package was installed: `msiexec /i` on a
    /// per-machine package from an administrator's unelevated session
    /// asks the user first (User Account Control, for msiexec.exe and the
    /// package). Declined, it ends with ERROR_INSTALL_USEREXIT and nothing
    /// is installed; agreed, msiexec goes on elevated, installs the
    /// package's files, caches the package and registers the product (what
    /// Apps lists), and ends with 0. An elevated msiexec, and a package
    /// asked for per user (ALLUSERS=""), ask nobody.
    #[test]
    fn msiexec_installs_a_per_machine_package_once_the_user_agrees_to_elevate() {
        use super::super::testing::{package, PRODUCT};
        use crate::win32::{
            prompt,
            security::{elevation::Answer, sid::Sid, token::Token},
        };
        let drive = crate::win32::crt::TestDir::drive("msiexec-run");
        std::fs::write(drive.join("app.msi"), package(PRODUCT, "1.0", true)).unwrap();
        prompt::attach_host();
        let admin = |elevated: bool| Token::user("admin", Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, "C:\\Users\\admin", elevated);
        // Run msiexec with `line` as `token`, the user answering `answer`:
        // its exit code, what the user was asked, and the token it ended with.
        let run_as = |token: Token, line: &str, answer: Answer| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().token = token;
            let mut asked = Vec::new();
            let mut on_pump = || {
                if let Some(request) = prompt::take_next() {
                    prompt::answer_elevation(request.id, &answer);
                    asked.push(request);
                }
            };
            let mut memory = Waiting { memory: crate::win32::nt6::testing::Sparse::new(4), on_pump: &mut on_pump };
            let code = run(&ctx, &mut memory, line);
            let token = ctx.shared.borrow().token.clone();
            (code, asked, token)
        };
        let runtime = drive.join("WINDOWS/SYSTEM/runtime.dll");
        let cached = || std::fs::read_dir(drive.join("WINDOWS/Installer")).map(|d| d.flatten().count()).unwrap_or(0);
        let registered = || crate::win32::registry::query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{PRODUCT}"), "DisplayName");

        // Declined: the user's exit, nothing installed.
        let (code, asked, token) = run_as(admin(false), r#"msiexec /i "C:\app.msi""#, Answer::declined());
        assert_eq!(code, ERROR_INSTALL_USEREXIT);
        assert_eq!(asked.len(), 1, "asked once");
        assert_eq!(asked[0].app_path, "C:\\app.msi");
        assert!(matches!(&asked[0].kind, prompt::Kind::Elevation { user, admin: true, .. } if user == "admin"), "{:?}", asked[0].kind);
        assert!(!token.elevated);
        assert!(!runtime.exists() && cached() == 0 && registered().is_none(), "nothing was installed");

        // Agreed: installed by an elevated msiexec.
        let (code, asked, token) = run_as(admin(false), r#"msiexec /i "C:\app.msi""#, Answer::consent());
        assert_eq!((code, asked.len()), (0, 1));
        assert!(token.elevated && !token.virtualized);
        assert_eq!(std::fs::read(&runtime).unwrap(), b"MZ v1.0");
        assert_eq!(cached(), 1, "the package is cached in C:\\WINDOWS\\Installer");
        assert!(registered().is_some(), "the product is registered for Apps");

        // Removed by its product code, elevated already and quietly:
        // nobody is asked.
        let (code, asked, _) = run_as(admin(true), &format!("msiexec /x {PRODUCT} /quiet"), Answer::declined());
        assert_eq!((code, asked.len()), (0, 0));
        assert!(!runtime.exists() && registered().is_none(), "removed");

        // Asked for per user (ALLUSERS=""): no administrator is needed,
        // so nobody is asked.
        let (_, asked, token) = run_as(admin(false), r#"msiexec /i "C:\app.msi" ALLUSERS="" /qn"#, Answer::declined());
        assert!(asked.is_empty() && !token.elevated);

        // No package to install: the usage box, and the error for it.
        assert_eq!(run_as(admin(true), "msiexec /qn", Answer::declined()).0, ERROR_INVALID_COMMAND_LINE);
    }
}
