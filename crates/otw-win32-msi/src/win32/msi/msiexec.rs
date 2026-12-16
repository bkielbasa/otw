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
    let path = crate::win32::unicode::wide_to_ansi(&package.encode_utf16().collect::<Vec<_>>());
    let Some(bytes) = crate::win32::crt::host_path_in(ctx, &path).and_then(|h| std::fs::read(h).ok()) else {
        return false;
    };
    Database::open(bytes)
        .map(|db| db.records("Property").iter().any(|r| r.str("Property") == "ALLUSERS" && !r.str("Value").is_empty()))
        .unwrap_or(false)
}

/// Run msiexec with the command line (its program name first); the exit
/// code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory, line: &str) -> u32 {
    // The program's own name goes first.
    let rest = {
        let line = line.trim_start();
        if let Some(quoted) = line.strip_prefix('"') {
            quoted.split_once('"').map_or("", |(_, rest)| rest)
        } else {
            line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest)
        }
    };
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
        crate::win32::controls::message_box(ctx, memory, 0, text.as_bytes(), b"Windows Installer", icon);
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
}
