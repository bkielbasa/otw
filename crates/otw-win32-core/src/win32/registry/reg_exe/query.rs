//! `reg query`: a key's values and subkeys, and the search (`/f`, `/t`,
//! `/s /v`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What one query asks for.
struct Query {
    subkeys: bool,
    name: Option<String>,
    kinds: Option<Vec<u32>>,
    /// `/f`'s pattern, folded to upper case without `/c`.
    pattern: Option<Vec<char>>,
    exact: bool,
    cased: bool,
    /// What `/f` looks at.
    keys: bool,
    names: bool,
    data: bool,
    separator: String,
    numbers: bool,
}

impl Query {
    /// Whether only what matches is printed, and counted at the end.
    fn search(&self) -> bool {
        self.pattern.is_some() || self.kinds.is_some() || (self.subkeys && self.name.is_some())
    }

    /// Whether `text` matches `/f`'s pattern (`*` and `?`; without `/e`
    /// anywhere in it).
    fn matches(&self, text: &str) -> bool {
        self.matches_as(text, self.exact)
    }

    fn matches_data(&self, value: &Value) -> bool {
        let (text, number) = data::searched(value);
        self.matches_as(&text, self.exact || number)
    }

    fn matches_as(&self, text: &str, exact: bool) -> bool {
        let Some(pattern) = &self.pattern else { return false };
        let text: Vec<char> = text.chars().map(|c| self.fold(c)).collect();
        let mut whole = pattern.clone();
        if !exact {
            whole.insert(0, '*');
            whole.push('*');
        }
        wildcard(&whole, &text)
    }

    fn fold(&self, c: char) -> char {
        if self.cased {
            c
        } else {
            c.to_uppercase().next().unwrap_or(c)
        }
    }

    /// The values of a key it prints.
    fn wanted(&self, values: &[Value]) -> Vec<Value> {
        values
            .iter()
            .filter(|v| self.name.as_ref().is_none_or(|name| same_name(&v.name, name)))
            .filter(|v| self.kinds.as_ref().is_none_or(|kinds| kinds.contains(&v.kind)))
            .filter(|v| {
                self.pattern.is_none()
                    // (The default value's name is not searched.)
                    || (self.names && !v.name.is_empty() && self.matches(&v.name))
                    || (self.data && self.matches_data(v))
            })
            .cloned()
            .collect()
    }

    fn line(&self, name: &str, value: &Value) -> String {
        let number = if self.numbers { format!(" ({})", value.kind) } else { String::new() };
        format!("    {}    {}{number}    {}\r\n", data::shown_name(name), data::type_name(value.kind), data::show(value, &self.separator))
    }

    /// A key's header and values; a search for key names alone leaves no
    /// blank line after them.
    fn block(&self, key: &str, values: &[Value]) -> String {
        let mut text = format!("{key}\r\n");
        for value in values {
            // (`/v`: the name as the command line writes it.)
            let name = self.name.as_deref().unwrap_or(&value.name);
            text.push_str(&self.line(name, value));
        }
        if !(self.pattern.is_some() && self.keys && !self.names && !self.data) {
            text.push_str("\r\n");
        }
        text
    }
}

fn wildcard(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if c == '?' || c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match &mut star {
                Some((from, matched)) => {
                    p = *from + 1;
                    *matched += 1;
                    t = *matched;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

pub(super) fn run(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 1, &["s", "ve", "k", "d", "c", "e", "z"], &["v", "t", "f", "se"])?;
    let finding = found.find.is_some();
    // (`/v` without a name searches the value names, with `/f`.)
    let nameless = matches!(found.value, Some(None));
    if !finding && (nameless || ["k", "d", "c", "e"].iter().any(|f| found.flag(f))) {
        return Err(Failure::Syntax);
    }
    let separator = match &found.separator {
        None => "\\0".to_owned(),
        Some(text) if text.chars().count() == 1 => text.clone(),
        Some(_) => return Err(Failure::Syntax),
    };
    let kinds = match &found.kind {
        None => None,
        Some(list) => Some(list.split(',').map(data::type_named).collect::<Option<Vec<_>>>().ok_or(Failure::Syntax)?),
    };
    let all = !found.flag("k") && !found.flag("d") && !nameless;
    let cased = found.flag("c");
    let mut query = Query {
        subkeys: found.flag("s"),
        name: found.named().map(str::to_owned),
        kinds,
        pattern: None,
        exact: found.flag("e"),
        cased,
        keys: all || found.flag("k"),
        names: all || nameless,
        data: all || found.flag("d"),
        separator,
        numbers: found.flag("z"),
    };
    query.pattern = found.find.as_ref().map(|text| text.chars().map(|c| query.fold(c)).collect());
    let key = target(who, found.view, &found.names[0])?;
    let (values, subkeys) = key.read(who).map_err(Failure::Code)?;
    io.out("\r\n");
    if query.search() {
        let mut count = 0;
        search(io, who, &query, found.view, &key, (values, subkeys), true, &mut count);
        io.out(&format!("End of search: {count} match(es) found.\r\n"));
        return Ok(u32::from(count == 0));
    }
    if let Some(name) = &query.name {
        if !query.subkeys {
            let mut shown = query.wanted(&values);
            if shown.is_empty() && name.is_empty() {
                let unset = Value { name: String::new(), kind: REG_SZ, data: sz(b"(value not set)") };
                shown.push(unset);
            }
            if shown.is_empty() {
                io.out("\r\n");
                return Err(Failure::Code(NOT_FOUND));
            }
            io.out(&query.block(&key.shown, &shown));
            return Ok(0);
        }
    }
    if !values.is_empty() {
        io.out(&query.block(&key.shown, &values));
    }
    for name in subkeys {
        let child = key.child(who, found.view, &name);
        if query.subkeys {
            everything(io, who, &query, found.view, &child, 1);
        } else {
            io.out(&format!("{}\\{name}\r\n", key.shown));
        }
    }
    Ok(0)
}

/// Windows keys go no deeper than this.
const DEPTH: u32 = 512;

/// `/s` without a filter: each key below, with a header even when empty.
fn everything(io: &mut dyn Io, who: &Who, query: &Query, view: u32, key: &Target, depth: u32) {
    let Ok((values, subkeys)) = key.read(who) else { return };
    io.out(&query.block(&key.shown, &values));
    if depth < DEPTH {
        for name in subkeys {
            everything(io, who, query, view, &key.child(who, view, &name), depth + 1);
        }
    }
}

/// The keys with something that matches, and (by name) the keys that do.
#[allow(clippy::too_many_arguments)]
fn search(io: &mut dyn Io, who: &Who, query: &Query, view: u32, key: &Target, (values, subkeys): (Vec<Value>, Vec<String>), root: bool, count: &mut usize) {
    let by_name = !root && query.keys && query.kinds.is_none() && query.name.is_none() && query.matches(key.shown.rsplit('\\').next().unwrap_or_default());
    let shown = query.wanted(&values);
    if by_name || !shown.is_empty() {
        *count += shown.len() + usize::from(by_name);
        io.out(&query.block(&key.shown, &shown));
    }
    for name in subkeys {
        let child = key.child(who, view, &name);
        if query.subkeys {
            if child.path.len() < DEPTH as usize {
                if let Ok(read) = child.read(who) {
                    search(io, who, query, view, &child, read, false, count);
                }
            }
        } else if query.keys && query.kinds.is_none() && query.name.is_none() && query.matches(&name) {
            *count += 1;
            io.out(&query.block(&child.shown, &[]));
        }
    }
}
