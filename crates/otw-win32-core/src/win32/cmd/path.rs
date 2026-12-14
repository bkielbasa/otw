//! Windows paths as the interpreter handles them: normalising, joining,
//! splitting into parts, and matching `*` and `?` wildcards.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Whether `c` separates path components.
pub fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// The drive letter (upper case) a path starts with (`C:...`).
pub fn drive_of(path: &str) -> Option<char> {
    let mut chars = path.chars();
    let letter = chars.next()?;
    (letter.is_ascii_alphabetic() && chars.next() == Some(':')).then(|| letter.to_ascii_uppercase())
}

/// Collapse a full path (`C:\a\..\b\.`): one backslash between
/// components, `.` and `..` resolved, no trailing backslash except after
/// the drive, trailing dots and spaces of components dropped as Windows
/// does. `\\server\share\...` keeps its two leading backslashes.
pub fn normalize(path: &str) -> String {
    let path = path.replace('/', "\\");
    let (root, rest) = if let Some(stripped) = path.strip_prefix("\\\\") {
        let mut parts = stripped.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        (format!("\\\\{server}\\{share}"), parts.next().unwrap_or("").to_string())
    } else if let Some(drive) = drive_of(&path) {
        (format!("{drive}:"), path[2..].to_string())
    } else {
        (String::new(), path.clone())
    };
    let mut out: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => {
                let trimmed = part.trim_end_matches([' ', '.']);
                if !trimmed.is_empty() {
                    out.push(trimmed);
                }
            }
        }
    }
    let mut result = root;
    if out.is_empty() {
        result.push('\\');
    }
    for part in out {
        result.push('\\');
        result.push_str(part);
    }
    result
}

/// `dir` and `name` joined with one backslash.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

/// The last component of a path.
pub fn file_name(path: &str) -> &str {
    match path.rfind(['\\', '/', ':']) {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// The directory a full path is in (`C:\a\b` -> `C:\a`, `C:\a` -> `C:\`).
/// A root is its own parent.
pub fn parent(path: &str) -> String {
    match path.rfind('\\') {
        Some(i) if i <= 2 && drive_of(path).is_some() => path[..i + 1].to_string(),
        Some(i) => path[..i].to_string(),
        None => path.to_string(),
    }
}

/// Whether a full path is the root of its drive (`C:\`).
pub fn is_root(path: &str) -> bool {
    drive_of(path).is_some() && path.len() == 3
}

/// A file name split into its stem and its extension (with the dot):
/// `a.b.txt` -> (`a.b`, `.txt`); `.profile` has no stem.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) => (&name[..i], &name[i..]),
        None => (name, ""),
    }
}

/// Whether the text has `*` or `?` in it.
pub fn has_wildcards(text: &str) -> bool {
    text.contains(['*', '?'])
}

/// Whether a file name matches a wildcard pattern, the way Windows does:
/// case-insensitively, `*` any run of characters, `?` one, and `x.*`
/// also matching `x` and `*.` only names without an extension.
pub fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().flat_map(char::to_lowercase).collect();
    let n: Vec<char> = name.chars().flat_map(char::to_lowercase).collect();
    if glob(&p, &n) {
        return true;
    }
    if let Some(stem) = pattern.strip_suffix(".*") {
        if !name.contains('.') || stem.ends_with('*') {
            return matches(stem, name);
        }
    }
    if let Some(stem) = pattern.strip_suffix('.') {
        if !stem.is_empty() && !name.contains('.') {
            return matches(stem, name);
        }
    }
    false
}

fn glob(p: &[char], n: &[char]) -> bool {
    // Iterative matching with backtracking to the last star.
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// The text without the double quotes in it (`"a b"` -> `a b`).
pub fn unquote(text: &str) -> String {
    text.replace('"', "")
}

/// Whether a name is one of the devices NUL or CON (optionally with a
/// colon or an extension, anywhere): which one.
pub fn device(path: &str) -> Option<&'static str> {
    let name = file_name(path.trim_end_matches(':'));
    let stem = split_ext(name).0.trim_end();
    if stem.eq_ignore_ascii_case("nul") {
        Some("NUL")
    } else if stem.eq_ignore_ascii_case("con") {
        Some("CON")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn normalize_collapses_dots_and_separators() {
        assert_eq!(normalize("C:\\a\\..\\b\\.\\c"), "C:\\b\\c");
        assert_eq!(normalize("c:/x//y/"), "C:\\x\\y");
        assert_eq!(normalize("C:\\"), "C:\\");
        assert_eq!(normalize("C:\\a\\..\\.."), "C:\\");
        assert_eq!(normalize("C:\\dir.\\file. "), "C:\\dir\\file");
        assert_eq!(normalize("\\\\srv\\share\\a\\..\\b"), "\\\\srv\\share\\b");
    }

    #[test]
    fn parts_of_paths() {
        assert_eq!(parent("C:\\a\\b"), "C:\\a");
        assert_eq!(parent("C:\\a"), "C:\\");
        assert_eq!(parent("C:\\"), "C:\\");
        assert_eq!(file_name("C:\\a\\b.txt"), "b.txt");
        assert_eq!(file_name("C:b.txt"), "b.txt");
        assert_eq!(split_ext("a.b.txt"), ("a.b", ".txt"));
        assert_eq!(split_ext("readme"), ("readme", ""));
        assert_eq!(join("C:\\", "x"), "C:\\x");
        assert_eq!(join("C:\\d", "x"), "C:\\d\\x");
        assert_eq!(drive_of("d:\\x"), Some('D'));
        assert_eq!(drive_of("\\x"), None);
        assert!(is_root("C:\\"));
        assert!(!is_root("C:\\x"));
    }

    #[test]
    fn wildcards_match_like_windows() {
        assert!(matches("*.txt", "A.TXT"));
        assert!(!matches("*.txt", "a.txt.bak"));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
        assert!(matches("*.*", "readme"));
        assert!(matches("*", ".profile"));
        assert!(matches("read*.*", "readme"));
        assert!(matches("*.", "readme"));
        assert!(!matches("*.", "readme.txt"));
        assert!(matches("*a*b*", "xxaYYbzz"));
        assert!(!matches("*a*b", "xxaYYbzz"));
    }

    #[test]
    fn devices_are_recognised() {
        assert_eq!(device("nul"), Some("NUL"));
        assert_eq!(device("NUL:"), Some("NUL"));
        assert_eq!(device("C:\\dir\\nul"), Some("NUL"));
        assert_eq!(device("con"), Some("CON"));
        assert_eq!(device("null"), None);
    }
}
