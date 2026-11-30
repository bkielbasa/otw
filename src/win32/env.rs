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
}

fn defaults(x64: bool, token: &crate::win32::security::Token) -> Vec<(String, String)> {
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
            ("NUMBER_OF_PROCESSORS", "1"),
            ("OS", "Windows_NT"),
            ("PROCESSOR_ARCHITECTURE", "AMD64"),
            ("ProgramData", "C:\\WINDOWS\\All Users"),
            ("ProgramFiles", "C:\\Program Files"),
            ("SystemDrive", "C:"),
            ("SystemRoot", "C:\\WINDOWS"),
            ("USERNAME", "User"),
            ("USERPROFILE", "C:\\WINDOWS"),
        ]);
    }
    let mut vars: Vec<(String, String)> = vars.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    // A user's own name and folders (the legacy user keeps Windows 95's).
    if let Some(user) = crate::win32::security::profile::environment(token) {
        for (name, value) in user {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
    for (key, value) in std::env::vars() {
        if let Some(name) = key.strip_prefix("OTW_ENV_") {
            vars.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
            vars.push((name.to_string(), value));
        }
    }
    vars
}

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut Vec<(String, String)>) -> R) -> R {
    let (x64, token) = {
        let shared = ctx.shared.borrow();
        (shared.x64, shared.token.clone())
    };
    let mut shared = ctx.shared.borrow_mut();
    let vars = shared.env.vars.get_or_insert_with(|| defaults(x64, &token));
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
    fn the_legacy_user_keeps_windows_95s_environment() {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::legacy();
        assert_eq!(get(&ctx, "TEMP").as_deref(), Some("C:\\WINDOWS\\TEMP"));
        assert_eq!(get(&ctx, "USERPROFILE"), None);
    }
}
