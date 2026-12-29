//! What the manifests of side-by-side assemblies say (#2653): a program's
//! or a DLL's (the assemblies it depends on), an assembly's own (its
//! identity, its files, what it depends on in turn), and the folders an
//! application configuration file names for them (`probing privatePath`).
//! Text only: where the files are looked for is the subsystem's
//! (`win32::sxs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// An `assemblyIdentity` element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub kind: Option<String>,
    pub version: Option<String>,
    pub architecture: Option<String>,
    pub language: Option<String>,
    pub token: Option<String>,
}

/// An assembly a manifest depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub identity: Identity,
    /// `<dependency optional="yes">`.
    pub optional: bool,
}

/// What of a manifest the loader wants.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub identity: Option<Identity>,
    pub dependencies: Vec<Dependency>,
    /// Its `<file name="...">`, as written.
    pub files: Vec<String>,
}

/// A tag of an XML text: an element's name without its prefix, its
/// attributes' text, and what it is.
struct Tag<'a> {
    name: &'a str,
    attributes: &'a str,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Open,
    Close,
    /// `<name/>`
    Whole,
}

/// The tags of `text`, in order; None when the text ends inside one.
/// Comments, declarations and CDATA sections are left out.
fn tags(text: &str) -> Option<Vec<Tag<'_>>> {
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let skipped = [("!--", "-->"), ("![CDATA[", "]]>"), ("?", "?>"), ("!", ">")].into_iter().find(|(start, _)| rest.starts_with(start));
        if let Some((start, end)) = skipped {
            rest = &rest[start.len()..];
            rest = &rest[rest.find(end)? + end.len()..];
            continue;
        }
        // Its end: a `>` in no quotes.
        let mut quote = None;
        let end = rest.char_indices().find(|&(_, c)| match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
                false
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                c == '>'
            }
        })?;
        let inside = &rest[..end.0];
        rest = &rest[end.0 + 1..];
        let (inside, kind) = match (inside.strip_prefix('/'), inside.strip_suffix('/')) {
            (Some(inside), _) => (inside, Kind::Close),
            (None, Some(inside)) => (inside, Kind::Whole),
            _ => (inside, Kind::Open),
        };
        let (name, attributes) = inside.split_at(inside.find(char::is_whitespace).unwrap_or(inside.len()));
        tags.push(Tag { name: name.rsplit(':').next().unwrap_or(name), attributes, kind });
    }
    Some(tags)
}

/// The value of the attribute `name` (as written: XML tells upper from
/// lower case), its entities resolved.
fn attribute(attributes: &str, name: &str) -> Option<String> {
    let mut rest = attributes.trim_start();
    while !rest.is_empty() {
        let equals = rest.find('=')?;
        let found = rest[..equals].trim_end();
        let value = rest[equals + 1..].trim_start();
        let quote = value.chars().next().filter(|&c| c == '"' || c == '\'')?;
        let end = value[1..].find(quote)? + 1;
        if found == name {
            let mut text = value[1..end].to_string();
            for (entity, plain) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")] {
                text = text.replace(entity, plain);
            }
            return Some(text);
        }
        rest = value[end + 1..].trim_start();
    }
    None
}

impl Identity {
    fn of(attributes: &str) -> Identity {
        let of = |name| attribute(attributes, name);
        Identity {
            name: of("name").unwrap_or_default(),
            kind: of("type"),
            version: of("version"),
            architecture: of("processorArchitecture"),
            language: of("language"),
            token: of("publicKeyToken"),
        }
    }
}

/// What the manifest `text` says; None when it is no whole XML document of
/// an `assembly`.
pub fn manifest(text: &str) -> Option<Manifest> {
    let mut manifest = Manifest::default();
    let mut open: Vec<&str> = Vec::new();
    let mut optional = false;
    let mut seen = false;
    for tag in tags(text)? {
        if tag.kind == Kind::Close {
            if open.pop() != Some(tag.name.trim_end()) {
                return None;
            }
            continue;
        }
        match (open.as_slice(), tag.name) {
            ([], "assembly") => seen = true,
            (["assembly"], "assemblyIdentity") => manifest.identity = Some(Identity::of(tag.attributes)),
            (["assembly"], "file") => manifest.files.extend(attribute(tag.attributes, "name")),
            (["assembly"], "dependency") => optional = attribute(tag.attributes, "optional").as_deref() == Some("yes"),
            (["assembly", "dependency", "dependentAssembly"], "assemblyIdentity") => {
                manifest.dependencies.push(Dependency { identity: Identity::of(tag.attributes), optional });
            }
            _ => {}
        }
        if tag.kind == Kind::Open {
            open.push(tag.name);
        }
    }
    (seen && open.is_empty()).then_some(manifest)
}

/// The folders the application configuration file `text` has its private
/// assemblies looked for in as well, as written: those of all its `probing`
/// elements. None when it is no whole XML document.
pub fn probing(text: &str) -> Option<Vec<String>> {
    let mut open: Vec<&str> = Vec::new();
    let mut folders = Vec::new();
    for tag in tags(text)? {
        if tag.kind == Kind::Close {
            if open.pop() != Some(tag.name.trim_end()) {
                return None;
            }
            continue;
        }
        if open == ["configuration", "windows", "assemblyBinding"] && tag.name == "probing" {
            let path = attribute(tag.attributes, "privatePath").unwrap_or_default();
            folders.extend(path.split(';').map(str::to_string));
        }
        if tag.kind == Kind::Open {
            open.push(tag.name);
        }
    }
    open.is_empty().then_some(folders)
}

#[cfg(test)]
#[path = "sxs_tests.rs"]
mod tests;
