//! `reg add`, `delete`, `copy` and `compare`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn add(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 1, &["ve", "f"], &["v", "t", "d", "s"])?;
    if matches!(found.value, Some(None)) {
        return Err(Failure::Syntax);
    }
    // Without /v it is the default value, set empty without /d.
    let name = found.named().unwrap_or("");
    let kind = match &found.kind {
        Some(text) => data::type_named(text).ok_or(Failure::Syntax)?,
        None => REG_SZ,
    };
    let separator = found.separator.as_deref().unwrap_or("\\0");
    if found.separator.is_some() && separator.chars().count() != 1 && separator != "\\0" {
        return Err(Failure::Syntax);
    }
    let bytes = data::parse(kind, found.data.as_deref().unwrap_or(""), separator).map_err(Failure::Usage)?;
    let key = target(who, found.view, &found.names[0])?;
    let there = key.read(who).is_ok_and(|(values, _)| values.iter().any(|v| same_name(&v.name, name)));
    if there && !found.flag("f") {
        let question = format!("The value {} exists. Overwrite (Yes/No)? ", data::shown_name(name));
        if ask(io, &question, false) == Answer::No {
            io.out(CANCELED);
            return Ok(0);
        }
    }
    set_value(&who.token, &key.path, name, kind, bytes).map_err(Failure::Code)?;
    io.out(DONE);
    Ok(0)
}

pub(super) fn delete(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 1, &["ve", "va", "f"], &["v"])?;
    if matches!(found.value, Some(None)) || (found.flag("va") && found.named().is_some()) {
        return Err(Failure::Syntax);
    }
    let key = target(who, found.view, &found.names[0])?;
    let (values, _) = key.read(who).map_err(Failure::Code)?;
    let sure = |io: &mut dyn Io, question: String| found.flag("f") || ask(io, &question, false) == Answer::Yes;
    let status = if found.flag("va") {
        if !sure(io, format!("Delete all values of {} (Yes/No)? ", key.shown)) {
            io.out(CANCELED);
            return Ok(1);
        }
        values.iter().map(|v| delete_value(who, &key.path, &v.name)).find(|&s| s != SUCCESS).unwrap_or(SUCCESS)
    } else if let Some(name) = found.named() {
        if !values.iter().any(|v| same_name(&v.name, name)) {
            return Err(Failure::Code(NOT_FOUND));
        }
        if !sure(io, format!("Delete the value {} (Yes/No)? ", data::shown_name(name))) {
            io.out(CANCELED);
            return Ok(1);
        }
        delete_value(who, &key.path, name)
    } else {
        if !sure(io, format!("Delete the key {} and all in it (Yes/No)? ", key.shown)) {
            io.out(CANCELED);
            return Ok(0);
        }
        if key.is_root() {
            // What is under a root goes; the root itself stays.
            let _ = clear_key_at(&who.token, &key.path);
            return Err(Failure::Message("The key was only partly deleted."));
        }
        delete_tree(who, &key.path)
    };
    if status != SUCCESS {
        return Err(Failure::Code(status));
    }
    io.out(DONE);
    Ok(0)
}

/// Delete one value; a 32-bit program's from before its view was its own.
fn delete_value(who: &Who, path: &[String], name: &str) -> u32 {
    let status = delete_value_at(&who.token, path, name);
    match wow64_fallback(path) {
        Some(native) if status == NOT_FOUND && who.x86 => delete_value_at(&who.token, &native, name),
        _ => status,
    }
}

/// A key as it was when the copy began.
struct Copied {
    /// Its path below the copied key.
    below: Vec<String>,
    values: Vec<Value>,
}

fn snapshot(who: &Who, view: u32, key: &Target, below: Vec<String>, subkeys: bool, into: &mut Vec<Copied>) -> Result<(), u32> {
    let (values, names) = key.read(who)?;
    into.push(Copied { below: below.clone(), values });
    if subkeys && below.len() < 512 {
        for name in names {
            let mut deeper = below.clone();
            deeper.push(name.clone());
            snapshot(who, view, &key.child(who, view, &name), deeper, true, into)?;
        }
    }
    Ok(())
}

pub(super) fn copy(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 2, &["s", "f"], &[])?;
    let from = target(who, found.view, &found.names[0])?;
    let to = target(who, found.view, &found.names[1])?;
    if same_name(&from.path.join("\\"), &to.path.join("\\")) {
        return Err(Failure::Usage("A key cannot be copied onto itself."));
    }
    let mut keys = Vec::new();
    snapshot(who, found.view, &from, Vec::new(), found.flag("s"), &mut keys).map_err(Failure::Code)?;
    let mut all = found.flag("f");
    for key in keys {
        let mut into = to.clone();
        for name in &key.below {
            into = into.child(who, found.view, name);
        }
        make_key(&who.token, &into.path).map_err(Failure::Code)?;
        for value in key.values {
            let there = into.read(who).is_ok_and(|(values, _)| values.iter().any(|v| same_name(&v.name, &value.name)));
            if there && !all {
                let mut shown = vec![from.below_root()];
                shown.extend(key.below.iter().map(String::as_str));
                shown.push(data::shown_name(&value.name));
                let question = format!("The value {} exists. Overwrite (Yes/No/All)? ", shown.join("\\"));
                match ask(io, &question, true) {
                    Answer::No => continue,
                    Answer::All => all = true,
                    Answer::Yes => {}
                }
            }
            set_value(&who.token, &into.path, &value.name, value.kind, value.data).map_err(Failure::Code)?;
        }
    }
    io.out(DONE);
    Ok(0)
}

/// Two keys compared: what is printed and whether they differ.
struct Comparison {
    /// The value of `/v` or `/ve`, the only one compared.
    name: Option<String>,
    subkeys: bool,
    same: bool,
    differences: bool,
    different: bool,
}

impl Comparison {
    fn value(&mut self, io: &mut dyn Io, sign: char, key: &Target, value: &Value) {
        self.different |= sign != '=';
        if if sign == '=' { self.same } else { self.differences } {
            io.out(&format!("{sign} Value: {}  {} {} {}\r\n", key.shown, data::shown_name(&value.name), data::type_name(value.kind), data::show(value, "\\0")));
        }
    }

    fn key(&mut self, io: &mut dyn Io, sign: char, key: &Target) {
        self.different |= sign != '=';
        if if sign == '=' { self.same } else { self.differences } {
            io.out(&format!("{sign} Key: {}\r\n", key.shown));
        }
    }

    /// The values both have (the same or not), then the first's own, then
    /// the second's; then in the same way the subkeys.
    fn keys(&mut self, io: &mut dyn Io, who: &Who, view: u32, one: &Target, two: &Target, depth: u32) -> Result<(), u32> {
        let (mut first, first_keys) = one.read(who)?;
        let (mut second, second_keys) = two.read(who)?;
        if let Some(name) = &self.name {
            first.retain(|v| same_name(&v.name, name));
            second.retain(|v| same_name(&v.name, name));
        }
        let find = |values: &[Value], name: &str| values.iter().find(|v| same_name(&v.name, name)).cloned();
        for value in &first {
            let Some(other) = find(&second, &value.name) else { continue };
            if value.kind == other.kind && value.data == other.data {
                self.value(io, '=', one, value);
            } else {
                self.value(io, '<', one, value);
                self.value(io, '>', two, &other);
            }
        }
        for value in first.iter().filter(|v| find(&second, &v.name).is_none()) {
            self.value(io, '<', one, value);
        }
        for value in second.iter().filter(|v| find(&first, &v.name).is_none()) {
            self.value(io, '>', two, value);
        }
        if !self.subkeys || depth >= 512 {
            return Ok(());
        }
        let has = |keys: &[String], name: &str| keys.iter().any(|k| same_name(k, name));
        for name in first_keys.iter().filter(|n| has(&second_keys, n)) {
            let child = one.child(who, view, name);
            self.key(io, '=', &child);
            self.keys(io, who, view, &child, &two.child(who, view, name), depth + 1)?;
        }
        for name in first_keys.iter().filter(|n| !has(&second_keys, n)) {
            self.key(io, '<', &one.child(who, view, name));
        }
        for name in second_keys.iter().filter(|n| !has(&first_keys, n)) {
            self.key(io, '>', &two.child(who, view, name));
        }
        Ok(())
    }
}

pub(super) fn compare(io: &mut dyn Io, who: &Who, words: &[String]) -> Outcome {
    let found = options(words, 2, &["ve", "s", "oa", "od", "os", "on"], &["v"])?;
    let output: Vec<&str> = ["oa", "od", "os", "on"].into_iter().filter(|o| found.flag(o)).collect();
    if matches!(found.value, Some(None)) || output.len() > 1 {
        return Err(Failure::Syntax);
    }
    let output = output.first().copied().unwrap_or("od");
    let one = target(who, found.view, &found.names[0])?;
    let two = target(who, found.view, &found.names[1])?;
    if same_name(&one.path.join("\\"), &two.path.join("\\")) {
        return Err(Failure::Message("A key cannot be compared with itself."));
    }
    let (first, _) = one.read(who).map_err(Failure::Code)?;
    let (second, _) = two.read(who).map_err(Failure::Code)?;
    if let Some(name) = found.named() {
        if !first.iter().chain(&second).any(|v| same_name(&v.name, name)) {
            return Err(Failure::Code(NOT_FOUND));
        }
    }
    let mut comparison = Comparison {
        name: found.named().map(str::to_owned),
        subkeys: found.flag("s"),
        same: matches!(output, "oa" | "os"),
        differences: matches!(output, "oa" | "od"),
        different: false,
    };
    comparison.keys(io, who, found.view, &one, &two, 0).map_err(Failure::Code)?;
    let result = if comparison.different { "Different" } else { "Identical" };
    io.out(&format!("\r\nResult Compared:  {result}\r\n"));
    io.out(DONE);
    Ok(if comparison.different { 2 } else { 0 })
}
