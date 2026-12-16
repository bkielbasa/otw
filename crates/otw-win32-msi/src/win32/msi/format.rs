//! Formatted text (MsiFormatRecord): `[Property]`, `[#File]` and `[!File]`
//! (an installed file's path), `[$Component]` (its folder), `[%NAME]` (the
//! environment), `[1]` (a record field), `[\x]` (the character x), `[~]`
//! (a NUL). Brackets nest (`[[Indirect]]`); a `{...}` group disappears when
//! something inside it was not set, and one with no reference in it stays
//! as it is, braces and all (`CLSID\{...}`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Expand `text`; `resolve` gives what a bracket's contents stand for
/// (None: nothing, which empties a `{}` group around it).
pub fn format(text: &str, resolve: &dyn Fn(&str) -> Option<String>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let (out, _) = expand(&chars, 0, resolve, None);
    out
}

/// Expand from `at` up to the `end` character (or the end). Returns the
/// text and whether every reference in it was set.
fn expand(chars: &[char], mut at: usize, resolve: &dyn Fn(&str) -> Option<String>, end: Option<char>) -> (String, bool) {
    let mut out = String::new();
    let mut complete = true;
    while at < chars.len() {
        let c = chars[at];
        if Some(c) == end {
            break;
        }
        match c {
            '[' => {
                // An escaped character: [\x].
                if chars.get(at + 1) == Some(&'\\') && chars.get(at + 3) == Some(&']') {
                    out.push(chars[at + 2]);
                    at += 4;
                    continue;
                }
                // The matching bracket, counting nested ones.
                let mut depth = 0;
                let mut close = None;
                for (i, &d) in chars.iter().enumerate().skip(at) {
                    match d {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(i);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(close) = close else {
                    out.extend(&chars[at..]);
                    break;
                };
                let inner: String = chars[at + 1..close].iter().collect();
                if let Some(escaped) = inner.strip_prefix('\\') {
                    out.push_str(escaped);
                } else if inner == "~" {
                    out.push('\0');
                } else {
                    // Nested brackets name the property to look up.
                    let name = if inner.contains('[') { format(&inner, resolve) } else { inner };
                    match resolve(&name) {
                        Some(value) => out.push_str(&value),
                        None => complete = false,
                    }
                }
                at = close + 1;
            }
            '{' if chars.get(at + 1) != Some(&'{') => {
                let mut depth = 0;
                let close = chars.iter().enumerate().skip(at).find_map(|(i, &d)| {
                    match d {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(i);
                            }
                        }
                        _ => {}
                    }
                    None
                });
                let Some(close) = close else {
                    out.extend(&chars[at..]);
                    break;
                };
                // A group with no reference in it stays as it is, braces
                // and all (a class ID: `CLSID\{...}`).
                if !chars[at + 1..close].contains(&'[') {
                    out.extend(&chars[at..=close]);
                    at = close + 1;
                    continue;
                }
                let (group, group_complete) = expand(&chars[..close], at + 1, resolve, None);
                if group_complete {
                    out.push_str(&group);
                }
                at = close + 1;
            }
            _ => {
                out.push(c);
                at += 1;
            }
        }
    }
    (out, complete)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn resolve(name: &str) -> Option<String> {
        match name {
            "ProductName" => Some("Visual C++".into()),
            "ProductVersion" => Some("14.44".into()),
            "Indirect" => Some("ProductName".into()),
            "#vcruntime" => Some("C:\\WINDOWS\\SYSTEM\\vcruntime140.dll".into()),
            "Empty" => Some(String::new()),
            _ => None,
        }
    }

    #[test]
    fn expands_references_escapes_and_groups() {
        assert_eq!(format("A later version of [ProductName] is installed.", &resolve), "A later version of Visual C++ is installed.");
        assert_eq!(format("SOFTWARE\\Microsoft\\Updates\\[ProductName]", &resolve), "SOFTWARE\\Microsoft\\Updates\\Visual C++");
        assert_eq!(format("[[Indirect]] [ProductVersion]", &resolve), "Visual C++ 14.44");
        assert_eq!(format("\"[#vcruntime]\"", &resolve), "\"C:\\WINDOWS\\SYSTEM\\vcruntime140.dll\"");
        assert_eq!(format("[\\[]x[\\]]", &resolve), "[x]");
        assert_eq!(format("a[~]b", &resolve), "a\0b");
        assert_eq!(format("x{ and [Missing]}y{ - [ProductVersion]}", &resolve), "xy - 14.44");
        assert_eq!(format("[Missing]", &resolve), "");
        assert_eq!(format("unclosed [bracket", &resolve), "unclosed [bracket");
        assert_eq!(format("#1", &resolve), "#1");
        // A group with nothing to expand keeps its braces: the class IDs
        // of a package's COM registrations (#483).
        assert_eq!(format("CLSID\\{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}\\InprocServer32", &resolve), "CLSID\\{0E5C4C4A-1B2B-4C3D-8E9F-A0B1C2D3E4F5}\\InprocServer32");
        assert_eq!(format("{x}{ [ProductVersion]}", &resolve), "{x} 14.44");
    }
}
