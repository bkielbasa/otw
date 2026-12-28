//! Default programs (#2440, #2441): the one place that says which program
//! opens a kind of file (`.txt`) or of link (`mailto`), which programs
//! could, and which program is the web browser and the mail program. It
//! stands on `assoc` (files, commands) and `userchoice` (the user's
//! choices, the registered applications); Settings' Default apps, the Open
//! with picker and the calls programs ask Windows (`appassoc`, `assocapi`)
//! all read and write here.
//!
//! Where it is kept, as on Windows:
//!
//! - The user's choice: `HKCU\Software\Microsoft\Windows\CurrentVersion\
//!   Explorer\FileExts\.ext\UserChoice` and `HKCU\Software\Microsoft\
//!   Windows\Shell\Associations\UrlAssociations\scheme\UserChoice`, value
//!   `ProgId`. OTW reads the `ProgId` and does not check the `Hash` beside
//!   it (Windows ignores a choice whose hash does not hold: measured,
//!   `.a46` in testdata/assoc2440-windows.txt); it writes one all the same,
//!   since Firefox checks the hashes of the browser's choices.
//! - The class: `HKCU\Software\Classes` over `HKLM\SOFTWARE\Classes`.
//! - The programs that could: `RegisteredApplications` and each one's
//!   `Capabilities\FileAssociations` and `URLAssociations`, the kind's
//!   `OpenWithProgids` and `OpenWithList`, `Applications\x.exe`, and the
//!   clients of `Clients\StartMenuInternet` and `Clients\Mail` that
//!   registered no capabilities.
//!
//! [`class`] is what Windows answers a program that asks (measured,
//! `assoc2440.c`), and [`opening_class`] the same class where it opens the
//! kind: what `ShellExecute`, the Run box and a double click open with
//! (`assoc::url_opens`, `document_opens`, `open_command`; #2461), and what
//! [`current`] shows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::assoc::{self, Handler};
use crate::win32::userchoice::{self, Browser};
use crate::win32::registry;

/// HRESULT_FROM_WIN32(ERROR_NO_ASSOCIATION).
pub const NO_ASSOCIATION: u32 = 0x8007_0483;
pub const E_INVALIDARG: u32 = 0x8007_0057;

const MACHINE: &str = "HKEY_LOCAL_MACHINE";

fn text(path: &str, value: &str) -> Option<String> {
    let (kind, data) = registry::query(path, value)?;
    matches!(kind, 1 | 2).then(|| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()).filter(|t| !t.is_empty())
}

/// The user's classes, then the machine's.
fn class_roots(hkcu: &str) -> [String; 2] {
    [format!("{hkcu}\\Software\\Classes"), format!("{MACHINE}\\SOFTWARE\\Classes")]
}

/// A class key's value, the user's first.
pub fn class_text(hkcu: &str, key: &str, value: &str) -> Option<String> {
    class_roots(hkcu).iter().find_map(|root| text(&format!("{root}\\{key}"), value))
}

/// Whether `kind` is a kind of link (`mailto`), not of file (`.txt`).
pub fn is_link(kind: &str) -> bool {
    !kind.starts_with('.')
}

/// The kind of what `target` is: a URL's scheme (`mailto`), a file's
/// extension (`.txt`), both in lower case. None for a file without one.
pub fn kind_of(target: &str) -> Option<String> {
    let target = target.trim().trim_matches('"');
    assoc::url_scheme(target).map(|scheme| scheme.to_ascii_lowercase()).or_else(|| assoc::extension(target))
}

/// Whether class `scheme` says it is a protocol's.
pub fn is_protocol(hkcu: &str, scheme: &str) -> bool {
    class_roots(hkcu).iter().any(|root| registry::query(&format!("{root}\\{scheme}"), "URL Protocol").is_some())
}

/// Whether the protocol's own class can open a link: it has `URL
/// Protocol` and a command (measured, #2413).
fn protocol_class(hkcu: &str, scheme: &str) -> bool {
    is_protocol(hkcu, scheme) && assoc::command(scheme, "open", hkcu).is_some()
}

/// The class Windows says opens `kind` for the user (measured,
/// testdata/assoc2440-windows.txt): the user's choice; for a kind of
/// file the class its extension names, else one its `OpenWithProgids`
/// names (`.a43`); for a protocol that has a key, the class the one
/// registered application names for it (`a40link`), else the protocol's
/// own. What a registered application's capabilities name counts for
/// nothing without a key of the kind's own (`.a44`, `a43link`).
pub fn class(kind: &str, hkcu: &str) -> Option<String> {
    let kind = kind.to_ascii_lowercase();
    if let Some(chosen) = userchoice::chosen(hkcu, &kind).filter(|class| assoc::class_exists(hkcu, class)) {
        return Some(chosen);
    }
    if is_link(&kind) {
        if !assoc::class_exists(hkcu, &kind) {
            return None;
        }
        // (Two that name one: not measured, the protocol's own.)
        return match userchoice::registered_for(hkcu, &kind).as_slice() {
            [app] => app.class(&kind).map(str::to_string),
            _ => Some(kind),
        };
    }
    assoc::registered_class(hkcu, &kind).or_else(|| {
        let named = |root: &String| registry::values(&format!("{root}\\{kind}\\OpenWithProgids")).into_iter().map(|(name, ..)| name).filter(|name| !name.is_empty()).collect::<Vec<_>>();
        class_roots(hkcu).iter().flat_map(named).find(|class| assoc::class_exists(hkcu, class))
    })
}

/// The class `kind` opens with (`ShellExecute`, the Run box, a double
/// click): [`class`]'s answer, but for what Windows answers a program that
/// asks and does not open with, and what OTW opens itself:
///
/// - a protocol's own class without its `URL Protocol` (measured, #2413);
/// - a class only `OpenWithProgids` names that has no command to open
///   with (not measured: the picker asks, as for a kind nothing opens), or
///   for a kind that opens without any class: Windows 95's WIN.INI pairs
///   it with a program, or the shell's picture viewer shows it. A program
///   that only offers itself for `.txt` does not take it from Notepad.
///
/// The class may have no command, or not be there.
pub fn opening_class(kind: &str, hkcu: &str) -> Option<String> {
    let kind = kind.to_ascii_lowercase();
    let class = class(&kind, hkcu)?;
    let opens = if is_link(&kind) {
        !class.eq_ignore_ascii_case(&kind) || is_protocol(hkcu, &kind)
    } else {
        assoc::registered_class(hkcu, &kind).is_some() || (assoc::command(&class, "open", hkcu).is_some() && !assoc::is_picture(&kind) && assoc::win_ini(&kind).is_none())
    };
    let chosen = || userchoice::chosen(hkcu, &kind).is_some_and(|chosen| chosen.eq_ignore_ascii_case(&class));
    (opens || chosen()).then_some(class)
}

/// What a program is called to the user: the name of the registered
/// application that names class `prog_id`, else the class's or the
/// program's `FriendlyAppName`, else its file name tidied.
fn shown_name(prog_id: &str, command: &str, hkcu: &str) -> String {
    let registered = userchoice::registered_applications(hkcu).into_iter().find_map(|(app, root, path)| {
        userchoice::capabilities(hkcu, &app).iter().any(|(_, class)| class.eq_ignore_ascii_case(prog_id)).then(|| text(&format!("{root}\\{path}"), "ApplicationName").filter(|name| !name.starts_with('@'))).flatten()
    });
    let program = assoc::split_command(command).0;
    let file = program.rsplit('\\').next().unwrap_or(&program).to_string();
    registered
        .or_else(|| class_text(hkcu, prog_id, "FriendlyAppName"))
        .or_else(|| class_text(hkcu, &format!("Applications\\{file}"), "FriendlyAppName"))
        .unwrap_or_else(|| assoc::friendly(&file))
}

/// Class `prog_id` as a program that opens things (None: it has no
/// command).
pub fn handler(prog_id: &str, hkcu: &str) -> Option<Handler> {
    let command = assoc::command(prog_id, "open", hkcu)?;
    Some(Handler { prog_id: prog_id.to_string(), name: shown_name(prog_id, &command, hkcu), command })
}

/// The program that opens `kind` for the user now, as `ShellExecute`, the
/// Run box and a double click open it: [`opening_class`]'s, else for a file
/// Windows 95's WIN.INI.
pub fn current(kind: &str, hkcu: &str) -> Option<Handler> {
    let kind = kind.to_ascii_lowercase();
    if !is_link(&kind) {
        return assoc::default_handler(&kind, hkcu);
    }
    handler(&opening_class(&kind, hkcu)?, hkcu)
}

/// The class a client of `Clients\Mail` or `Clients\StartMenuInternet`
/// that registered no capabilities gets when the user chooses it for
/// `scheme`.
fn client_class(client: &str, scheme: &str) -> String {
    let name: String = client.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
    format!("{name}.Url.{scheme}")
}

/// The clients under `Clients\KIND` (`Mail`, `StartMenuInternet`), the
/// user's and the machine's: name, what it is called, and its command for
/// a link of `scheme` (`Protocols\scheme\shell\open\command`, else for a
/// browser its own `shell\open\command` with the link after it).
fn clients(hkcu: &str, client_kind: &str, scheme: &str) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for root in [hkcu, MACHINE] {
        let base = format!("{root}\\Software\\Clients\\{client_kind}");
        for client in registry::subkeys(&base) {
            if out.iter().any(|(name, ..)| name.eq_ignore_ascii_case(&client)) {
                continue;
            }
            let key = format!("{base}\\{client}");
            let own = || text(&format!("{key}\\shell\\open\\command"), "").filter(|_| client_kind == "StartMenuInternet").map(|command| format!("\"{}\" \"%1\"", assoc::split_command(&command).0));
            let Some(command) = text(&format!("{key}\\Protocols\\{scheme}\\shell\\open\\command"), "").or_else(own) else { continue };
            let called = text(&key, "").filter(|name| !name.starts_with('@')).unwrap_or_else(|| client.clone());
            out.push((client, called, command));
        }
    }
    out
}

fn add(out: &mut Vec<Handler>, handler: Handler) {
    let program = handler.program();
    // (The shell's picture viewer has no program.)
    if program.is_empty() && !handler.prog_id.eq_ignore_ascii_case(assoc::PICTURE_VIEWER) {
        return;
    }
    if !out.iter().any(|have| have.program().eq_ignore_ascii_case(&program)) {
        out.push(handler);
    }
}

/// The programs registered for `kind`, each once, the one that opens it
/// now first: for a kind of file its class, `OpenWithProgids` and
/// `OpenWithList` (`assoc::handlers`); the classes registered
/// applications name for it; for a protocol its own class, and the mail
/// programs and browsers that registered as clients only.
pub fn registered(kind: &str, hkcu: &str) -> Vec<Handler> {
    let kind = kind.to_ascii_lowercase();
    let mut out: Vec<Handler> = Vec::new();
    if let Some(now) = current(&kind, hkcu) {
        add(&mut out, now);
    }
    if !is_link(&kind) {
        for handler in assoc::handlers(&kind, hkcu) {
            add(&mut out, handler);
        }
    }
    for app in userchoice::registered_for(hkcu, &kind) {
        let Some(class) = app.class(&kind).map(str::to_string) else { continue };
        add(&mut out, Handler { prog_id: class, name: app.name, command: app.command });
    }
    if is_link(&kind) {
        if protocol_class(hkcu, &kind) {
            if let Some(own) = handler(&kind, hkcu) {
                add(&mut out, own);
            }
        }
        let client_kind = match kind.as_str() {
            "mailto" => Some("Mail"),
            "http" | "https" => Some("StartMenuInternet"),
            _ => None,
        };
        for (client, called, command) in client_kind.map(|client_kind| clients(hkcu, client_kind, &kind)).unwrap_or_default() {
            add(&mut out, Handler { prog_id: client_class(&client, &kind), name: called, command });
        }
    }
    out
}

/// What may open `kind`: the programs registered for it, then for a kind
/// of file the other programs installed (`Applications\x.exe`, App Paths,
/// the uninstall entries). A link is opened only by a program that
/// registered for its protocol, as on Windows.
pub fn candidates(kind: &str, hkcu: &str) -> Vec<Handler> {
    let mut out = registered(kind, hkcu);
    if !is_link(kind) {
        for handler in assoc::applications(hkcu).into_iter().chain(assoc::installed_programs(hkcu)) {
            add(&mut out, handler);
        }
    }
    out
}

/// The user chose `handler` for `kind` (Default apps, the picker's
/// "Always"): their choice from now on. A program that has no class of
/// its own for the kind yet gets one in the user's classes first.
pub fn choose(kind: &str, handler: &Handler, hkcu: &str) {
    let kind = kind.to_ascii_lowercase();
    if !is_link(&kind) {
        return assoc::choose(&kind, handler, hkcu);
    }
    if assoc::command(&handler.prog_id, "open", hkcu).is_none() {
        let key = format!("{hkcu}\\Software\\Classes\\{}", handler.prog_id);
        registry::set_string(&key, "", format!("URL:{kind}").as_bytes());
        registry::set_string(&key, "URL Protocol", b"");
        registry::set_string(&key, "FriendlyAppName", handler.name.as_bytes());
        registry::set_string(&format!("{key}\\shell\\open\\command"), "", handler.command.as_bytes());
    }
    userchoice::choose(hkcu, &kind, &handler.prog_id);
}

/// The kinds of link some program opens or registered for, with `http`,
/// `https` and `mailto` whatever opens them, sorted.
pub fn link_kinds(hkcu: &str) -> Vec<String> {
    let mut out: Vec<String> = ["http", "https", "mailto"].map(String::from).to_vec();
    let mut add = |name: &str| {
        let name = name.to_ascii_lowercase();
        if !name.is_empty() && !name.starts_with('.') && !out.contains(&name) {
            out.push(name);
        }
    };
    for root in class_roots(hkcu) {
        for key in registry::subkeys(&root) {
            if !key.starts_with('.') && registry::query(&format!("{root}\\{key}"), "URL Protocol").is_some() && assoc::command(&key, "open", hkcu).is_some() {
                add(&key);
            }
        }
    }
    for (app, ..) in userchoice::registered_applications(hkcu) {
        for (name, _) in userchoice::capabilities(hkcu, &app) {
            add(&name);
        }
    }
    for key in registry::subkeys(&format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations")) {
        if current(&key, hkcu).is_some() {
            add(&key);
        }
    }
    out.sort();
    out
}

/// The kinds of file some program opens or registered for, sorted.
pub fn file_kinds(hkcu: &str) -> Vec<String> {
    let mut out = assoc::extensions(hkcu);
    for (app, ..) in userchoice::registered_applications(hkcu) {
        for (name, class) in userchoice::capabilities(hkcu, &app) {
            let name = name.to_ascii_lowercase();
            if name.starts_with('.') && !out.contains(&name) && assoc::command(&class, "open", hkcu).is_some() {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

// ── The web browser and the mail program ─────────────────────────────────

/// What a program is the default of as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Browser,
    Mail,
}

pub const ROLES: [Role; 2] = [Role::Browser, Role::Mail];

impl Role {
    /// What Default apps calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Browser => "Web browser",
            Self::Mail => "Mail program",
        }
    }

    /// The kinds that make it up; the first is the one asked about.
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Self::Browser => &userchoice::BROWSER,
            Self::Mail => &["mailto"],
        }
    }

    /// Its key under `Clients`.
    fn client_kind(self) -> &'static str {
        match self {
            Self::Browser => "StartMenuInternet",
            Self::Mail => "Mail",
        }
    }
}

/// The programs that can be the user's `role`: the registered
/// applications with a class for its link (`http` or `https`; `mailto`),
/// then the clients of `Clients\StartMenuInternet` or `Clients\Mail` that
/// registered no capabilities (their `classes` are the ones a choice of
/// them makes), by name.
pub fn programs(role: Role, hkcu: &str) -> Vec<Browser> {
    let links: Vec<&str> = role.kinds().iter().copied().filter(|kind| is_link(kind)).collect();
    let mut out = match role {
        Role::Browser => userchoice::browsers(hkcu),
        Role::Mail => userchoice::registered_for(hkcu, "mailto"),
    };
    for (client, called, command) in clients(hkcu, role.client_kind(), links[0]) {
        let program = assoc::split_command(&command).0;
        if out.iter().any(|have| assoc::split_command(&have.command).0.eq_ignore_ascii_case(&program)) {
            continue;
        }
        let classes = links.iter().map(|link| (link.to_string(), client_class(&client, link))).collect();
        out.push(Browser { app: client, name: called, command, classes });
    }
    crate::win32::collate::sort_by_name(&mut out, |program| &program.name);
    out
}

/// The program that is the user's `role` now: the one of [`programs`]
/// whose class, or whose program, opens the role's link.
pub fn default_program(role: Role, hkcu: &str) -> Option<Browser> {
    let now = current(role.kinds()[0], hkcu)?;
    let all = programs(role, hkcu);
    let by_class = all.iter().position(|program| program.classes.iter().any(|(_, class)| class.eq_ignore_ascii_case(&now.prog_id)));
    let by_program = || all.iter().position(|program| assoc::split_command(&program.command).0.eq_ignore_ascii_case(&now.program()));
    by_class.or_else(by_program).map(|at| all[at].clone())
}

/// The user chose `program` as their `role`: their choice for each of the
/// role's kinds the program has a class for, and the `Clients` default.
pub fn choose_role(role: Role, program: &Browser, hkcu: &str) {
    for kind in role.kinds() {
        let Some(class) = program.class(kind) else { continue };
        if is_link(kind) {
            let handler = handler(class, hkcu).unwrap_or_else(|| Handler { prog_id: class.to_string(), name: program.name.clone(), command: program.command.clone() });
            choose(kind, &handler, hkcu);
        } else {
            userchoice::choose(hkcu, kind, class);
            // Among the kind's programs from now on.
            registry::set(&format!("{hkcu}\\Software\\Classes\\{kind}\\OpenWithProgids"), class, 0, &[]);
        }
    }
    let base = format!("Software\\Clients\\{}", role.client_kind());
    let is_client = [hkcu, MACHINE].iter().any(|root| registry::key_exists(&format!("{root}\\{base}\\{}", program.app)));
    let named = userchoice::registered_applications(hkcu).into_iter().find(|(app, ..)| app.eq_ignore_ascii_case(&program.app)).and_then(|(_, _, path)| {
        let lower = path.to_ascii_lowercase();
        let rest = lower.strip_prefix(&format!("{}\\", base.to_ascii_lowercase()))?;
        let length = rest.find('\\')?;
        Some(path[base.len() + 1..base.len() + 1 + length].to_string())
    });
    if let Some(client) = named.or_else(|| is_client.then(|| program.app.clone())) {
        registry::set_string(&format!("{hkcu}\\{base}"), "", client.as_bytes());
    }
}

/// Where the user is told once of each browser and mail program.
const OFFERED: &str = "Software\\OTW\\DefaultApps\\Offered";

/// The browsers and mail programs that registered since the user was last
/// told, and are not the default already: each is offered once (noted
/// under `HKCU\Software\OTW\DefaultApps\Offered`). A browser that also
/// takes `mailto` is offered as a browser only.
pub fn newly_registered(hkcu: &str) -> Vec<(Role, Browser)> {
    let key = format!("{hkcu}\\{OFFERED}");
    let mut out: Vec<(Role, Browser)> = Vec::new();
    let browsers = programs(Role::Browser, hkcu);
    for role in ROLES {
        let now = default_program(role, hkcu);
        for program in programs(role, hkcu) {
            let name = format!("{}:{}", role.client_kind(), program.app);
            if registry::query(&key, &name).is_some() {
                continue;
            }
            registry::set_string(&key, &name, b"1");
            let is_default = now.as_ref().is_some_and(|now| now.app.eq_ignore_ascii_case(&program.app));
            let as_browser = role == Role::Mail && browsers.iter().any(|browser| browser.app.eq_ignore_ascii_case(&program.app));
            if !is_default && !as_browser {
                out.push((role, program));
            }
        }
    }
    out
}

// ── What Windows answers a program ───────────────────────────────────────

/// `IApplicationAssociationRegistration::QueryCurrentDefault` (measured,
/// testdata/assoc2440-windows.txt): the class that opens `query` at
/// `level`, or the HRESULT. The machine's level is the machine's classes
/// alone, the user's level their choice alone; an extension without its
/// dot is an invalid argument at those two, and nothing at the effective
/// one, where `kind` does not count (`.a40` asked as a protocol is its
/// class).
pub fn current_default(hkcu: &str, query: &str, kind: u32, level: u32) -> Result<String, u32> {
    use userchoice::{AL_MACHINE, AL_USER, AT_FILEEXTENSION, AT_MIMETYPE, AT_STARTMENUCLIENT, AT_URLPROTOCOL};
    match kind {
        AT_FILEEXTENSION | AT_URLPROTOCOL => {
            let lower = query.to_ascii_lowercase();
            if kind == AT_FILEEXTENSION && !lower.starts_with('.') && matches!(level, AL_MACHINE | AL_USER) {
                return Err(E_INVALIDARG);
            }
            let found = match level {
                AL_USER => userchoice::chosen(hkcu, &lower),
                AL_MACHINE if lower.starts_with('.') => text(&format!("{MACHINE}\\SOFTWARE\\Classes\\{lower}"), ""),
                AL_MACHINE => registry::key_exists(&format!("{MACHINE}\\SOFTWARE\\Classes\\{lower}")).then(|| lower.clone()),
                _ => class(&lower, hkcu),
            };
            found.ok_or(NO_ASSOCIATION)
        }
        AT_STARTMENUCLIENT => {
            let user = || text(&format!("{hkcu}\\Software\\Clients\\{query}"), "");
            let machine = || text(&format!("{MACHINE}\\SOFTWARE\\Clients\\{query}"), "");
            match level {
                AL_USER => user(),
                AL_MACHINE => machine(),
                _ => user().or_else(machine),
            }
            .ok_or(NO_ASSOCIATION)
        }
        AT_MIMETYPE => {
            let ext = text(&format!("{MACHINE}\\SOFTWARE\\Classes\\MIME\\Database\\Content Type\\{query}"), "Extension").ok_or(NO_ASSOCIATION)?;
            current_default(hkcu, &ext, AT_FILEEXTENSION, level)
        }
        _ => Err(NO_ASSOCIATION),
    }
}

/// Whether `app` is one of `RegisteredApplications`.
pub fn is_registered(hkcu: &str, app: &str) -> bool {
    userchoice::registered_applications(hkcu).iter().any(|(name, ..)| name.eq_ignore_ascii_case(app))
}

#[cfg(test)]
#[path = "assoc_defaults_tests.rs"]
mod tests;
