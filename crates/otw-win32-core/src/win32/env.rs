//! The process environment: the variables Windows sets up (the Windows
//! folder, the temporary folder, the program files folder, for 64-bit
//! programs the NT ones such as `OS`, and the user's name and folders —
//! `USERNAME`, `USERPROFILE`, `APPDATA`, … — from the token), and those a
//! program sets. Host variables named `OTW_ENV_<NAME>` add `<NAME>`, to
//! pass settings to a guest (e.g. `OTW_ENV_MOZ_CRASHREPORTER_DISABLE=1`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

#[derive(Debug, Default)]
pub struct State {
    vars: Option<Vec<(String, String)>>,
    /// The NT variables a 64-bit process has were added to the ones its
    /// parent gave.
    completed: bool,
}

/// `processors`: what the process is told of (`SharedState::processors`),
/// also as `NUMBER_OF_PROCESSORS` (#435).
fn defaults(x64: bool, token: &crate::win32::security::Token, processors: u32) -> Vec<(String, String)> {
    let mut vars: Vec<(&str, &str)> = vec![
        ("COMSPEC", "C:\\WINDOWS\\SYSTEM\\CMD.EXE"),
        ("PATH", "C:\\WINDOWS\\SYSTEM;C:\\WINDOWS;C:\\WINDOWS\\COMMAND"),
        ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
        ("PROMPT", "$p$g"),
        ("TEMP", "C:\\WINDOWS\\TEMP"),
        ("TMP", "C:\\WINDOWS\\TEMP"),
        ("windir", "C:\\WINDOWS"),
    ];
    if x64 {
        vars.extend([
            ("ALLUSERSPROFILE", "C:\\WINDOWS\\All Users"),
            ("APPDATA", "C:\\WINDOWS\\Application Data"),
            ("COMPUTERNAME", "OTW"),
            ("HOMEDRIVE", "C:"),
            ("HOMEPATH", "\\WINDOWS"),
            ("LOCALAPPDATA", "C:\\WINDOWS\\Local Settings\\Application Data"),
            ("OS", "Windows_NT"),
            ("PROCESSOR_ARCHITECTURE", "AMD64"),
            ("ProgramData", "C:\\WINDOWS\\All Users"),
            ("ProgramFiles", "C:\\Program Files"),
            ("ProgramW6432", "C:\\Program Files"),
            ("CommonProgramFiles", "C:\\Program Files\\Common Files"),
            ("SystemDrive", "C:"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("USERNAME", "User"),
            ("USERPROFILE", "C:\\WINDOWS"),
        ]);
    }
    let mut vars: Vec<(String, String)> = vars.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if x64 {
        vars.push(("NUMBER_OF_PROCESSORS".to_string(), processors.clamp(1, 64).to_string()));
    }
    // A user's own name and folders (the legacy user keeps Windows 95's).
    if let Some(user) = crate::win32::security::profile::environment(token) {
        for (name, value) in user {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
    // An AppContainer's process: its own temporary and local folders.
    app_container_folders(&mut vars, token);
    for (key, value) in std::env::vars() {
        if let Some(name) = key.strip_prefix("OTW_ENV_") {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
    vars
}

/// A process in an AppContainer has `TEMP`, `TMP` and `LOCALAPPDATA` in
/// its package's profile folder, as CreateProcess sets them up for one
/// on Windows (whatever environment its parent gave it).
fn app_container_folders(vars: &mut Vec<(String, String)>, token: &crate::win32::security::Token) {
    let Some(folders) = crate::win32::security::app_container::environment(token) else {
        return;
    };
    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
        let listed: Vec<String> = folders.iter().map(|(name, value)| format!("{name}={value}")).collect();
        eprintln!("[access] AppContainer environment: {}", listed.join(" "));
    }
    for (name, value) in folders {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        vars.push((name.to_string(), value));
    }
}

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut Vec<(String, String)>) -> R) -> R {
    let (x64, token, processors) = {
        let shared = ctx.shared.borrow();
        (shared.x64, shared.token.clone(), shared.processors)
    };
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.env;
    let given = state.vars.is_some();
    let vars = state.vars.get_or_insert_with(|| defaults(x64, &token, processors));
    if x64 && given && !state.completed {
        // A 64-bit program started from a 32-bit one (OTW's command
        // prompt keeps Windows 95's variables) has the NT ones all the
        // same, as every 64-bit process on Windows does: .NET's
        // application host finds the runtime in %ProgramFiles%\dotnet.
        let windows_95: Vec<String> = defaults(false, &token, processors).into_iter().map(|(k, _)| k).collect();
        for (name, value) in defaults(true, &token, processors) {
            let nt_only = !windows_95.iter().any(|k| k.eq_ignore_ascii_case(&name));
            if nt_only && !vars.iter().any(|(k, _)| k.eq_ignore_ascii_case(&name)) {
                vars.push((name, value));
            }
        }
    }
    state.completed = true;
    f(vars)
}

/// A variable's value (names ignore case).
pub fn get(ctx: &ApiContext, name: &str) -> Option<String> {
    with(ctx, |vars| vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()))
}

/// Set a variable, or remove it with `None`.
pub fn set(ctx: &ApiContext, name: &str, value: Option<&str>) {
    with(ctx, |vars| {
        vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        if let Some(value) = value {
            vars.push((name.to_string(), value.to_string()));
        }
    });
    // What `getenv` answered without the process's lock stands no more
    // (#213).
    ctx.shared.borrow().heap.forget_getenv();
}

/// The environment block: `name=value` strings, sorted by name.
pub fn block(ctx: &ApiContext) -> Vec<String> {
    let mut vars = with(ctx, |vars| vars.clone());
    vars.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    vars.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

/// Replace `%NAME%` references with their values.
pub fn expand(ctx: &ApiContext, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        match get(ctx, &after[..end]) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Replace the whole environment (a child given one by its parent),
/// with an AppContainer's own folders for a process in one.
pub fn set_given(state: &mut State, block: &[String], token: &crate::win32::security::Token) {
    set_all(state, block);
    if let Some(vars) = &mut state.vars {
        app_container_folders(vars, token);
    }
}

/// Replace the whole environment (a child given one by its parent).
pub fn set_all(state: &mut State, block: &[String]) {
    let vars = block
        .iter()
        .filter_map(|entry| {
            // Entries such as `=C:=C:\` start with the separator.
            let split = entry.char_indices().skip(1).find(|&(_, c)| c == '=').map(|(i, _)| i)?;
            Some((entry[..split].to_string(), entry[split + 1..].to_string()))
        })
        .collect();
    state.vars = Some(vars);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::{Sid, Token};

    #[test]
    fn number_of_processors_is_the_count_the_process_is_told_of() {
        // As GetSystemInfo tells it (#435): .NET and others size their
        // pools by the variable.
        for (processors, told) in [(1, "1"), (8, "8"), (200, "64")] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            ctx.shared.borrow_mut().processors = processors;
            assert_eq!(get(&ctx, "NUMBER_OF_PROCESSORS").as_deref(), Some(told));
            assert!(block(&ctx).contains(&format!("NUMBER_OF_PROCESSORS={told}")));
        }
        // A 64-bit program started from a 32-bit one gets it too.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().processors = 4;
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "NUMBER_OF_PROCESSORS").as_deref(), Some("4"));
    }

    #[test]
    fn a_user_gets_their_own_names_and_folders() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        assert_eq!(get(&ctx, "username").as_deref(), Some("Alice"));
        assert_eq!(get(&ctx, "USERPROFILE").as_deref(), Some("C:\\Users\\Alice"));
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"));
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Temp"));
        assert_eq!(expand(&ctx, "%HOMEDRIVE%%HOMEPATH%"), "C:\\Users\\Alice");
        // Windows 95's own variables stay.
        assert_eq!(get(&ctx, "windir").as_deref(), Some("C:\\WINDOWS"));
    }

    #[test]
    fn a_64_bit_program_started_from_a_32_bit_one_has_the_nt_variables() {
        // dotnet's application host (GHelper.exe) started from the
        // command prompt: it looks for the runtime in %ProgramFiles%.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string(), "ProgramData=D:\\Data".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles").as_deref(), Some("C:\\Program Files"));
        assert_eq!(get(&ctx, "OS").as_deref(), Some("Windows_NT"));
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\TOOLS"), "what it was given stays");
        assert_eq!(get(&ctx, "ProgramData").as_deref(), Some("D:\\Data"));
        assert_eq!(get(&ctx, "PATHEXT"), None, "Windows 95's own are not put back");
        // A variable it removes stays removed.
        set(&ctx, "ProgramFiles", None);
        assert_eq!(get(&ctx, "ProgramFiles"), None);
        // A 32-bit program keeps what it was given.
        let ctx = ApiContext::default();
        set_all(&mut ctx.shared.borrow_mut().env, &["PATH=C:\\TOOLS".to_string()]);
        assert_eq!(get(&ctx, "ProgramFiles"), None);
    }

    #[test]
    fn an_app_containers_process_has_its_temporary_folder_in_its_profile() {
        // #396: Firefox's CDM process (and the files it makes in %TEMP%)
        // lives in its package's AC folder, whether its parent gave it an
        // environment or not.
        use crate::win32::security::{app_container, sid, token::AppContainer};
        let moniker = "fx.sb.cdm.otw396env";
        let package = sid::app_container(moniker);
        app_container::register(&package, moniker);
        let alice = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Alice", false);
        let lowbox = alice.lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let ac = format!("C:\\Users\\Alice\\AppData\\Local\\Packages\\{moniker}\\AC");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = lowbox.clone();
        assert_eq!(get(&ctx, "TEMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "TMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "LOCALAPPDATA"), Some(ac.clone()));
        assert_eq!(get(&ctx, "APPDATA").as_deref(), Some("C:\\Users\\Alice\\AppData\\Roaming"), "the rest stays");
        // Given its parent's environment.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = lowbox.clone();
        set_given(&mut ctx.shared.borrow_mut().env, &["TEMP=C:\\Users\\Alice\\AppData\\Local\\Temp".to_string(), "PATH=C:\\X".to_string()], &lowbox);
        assert_eq!(get(&ctx, "TEMP"), Some(format!("{ac}\\Temp")));
        assert_eq!(get(&ctx, "PATH").as_deref(), Some("C:\\X"));
        // The user's own process keeps the user's.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice;
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\Users\\Alice\\AppData\\Local\\Temp"));
        app_container::unregister(&package);
    }

    #[test]
    fn the_legacy_user_keeps_windows_95s_environment() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::legacy();
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\WINDOWS\\TEMP"));
        assert_eq!(get(&ctx, "USERPROFILE"), None);
    }
}
