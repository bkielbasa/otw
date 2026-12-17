//! The launcher's preferences besides its shortcut (#589): which site
//! "Search the web" opens (one of [`ENGINES`], or an address of the
//! user's with `{query}` in it), and which parts of the results show.
//! Kept under the user's `Software\OTW\Launcher` as `SearchEngine`,
//! `SearchUrl` and `Hidden`; set on Settings, Launcher.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::model::Kind;

/// The search engines offered: name, and the address with `{query}`.
pub const ENGINES: &[(&str, &str)] = &[
    ("Google", "https://www.google.com/search?q={query}"),
    ("DuckDuckGo", "https://duckduckgo.com/?q={query}"),
    ("Bing", "https://www.bing.com/search?q={query}"),
    ("Brave Search", "https://search.brave.com/search?q={query}"),
    ("Ecosia", "https://www.ecosia.org/search?q={query}"),
    ("Startpage", "https://www.startpage.com/do/search?q={query}"),
];

/// The name of an address of the user's own.
pub const CUSTOM: &str = "Custom";

/// The search engine in use: its name and its address with `{query}`,
/// from what was saved (an unknown name, or Custom without a good
/// address, is Google).
pub fn engine(saved: &str, custom_url: &str) -> (String, String) {
    if saved.eq_ignore_ascii_case(CUSTOM) && check_url(custom_url).is_ok() {
        return (String::from(CUSTOM), custom_url.trim().to_string());
    }
    let (name, url) = ENGINES.iter().find(|(n, _)| n.eq_ignore_ascii_case(saved.trim())).copied().unwrap_or(ENGINES[0]);
    (name.to_string(), url.to_string())
}

/// Whether `url` can be a search address: http or https, with `{query}`
/// where what is typed goes, and no spaces.
pub fn check_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if url.is_empty() {
        return Err(String::from("Type the address of a search, with {query} where the words go."));
    }
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err(String::from("The address starts with https:// (or http://)."));
    }
    if !url.contains("{query}") {
        return Err(String::from("Put {query} where the words you search for go, e.g. https://example.com/search?q={query}"));
    }
    if url.contains(char::is_whitespace) {
        return Err(String::from("An address has no spaces."));
    }
    let host = &url[url.find("://").map_or(0, |at| at + 3)..];
    if host.is_empty() || host.starts_with('/') || host.starts_with('{') {
        return Err(String::from("The address needs a site after https://."));
    }
    Ok(())
}

/// A part of the results that can be hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Programs,
    Files,
    Settings,
    Commands,
    Windows,
    Answers,
    Quicklinks,
    Clipboard,
    Web,
    Recent,
}

/// Every part, in the order the page lists them: its name as saved, its
/// title and what it is.
pub const PARTS: &[(Part, &str, &str, &str)] = &[
    (Part::Programs, "programs", "Programs", "Start menu, desktop and drive C:"),
    (Part::Files, "files", "Files and folders", "In your own folders"),
    (Part::Settings, "settings", "Settings pages", "Found by the words people use"),
    (Part::Commands, "commands", "Commands", "Lock, Sleep, Recycle Bin, Bluetooth..."),
    (Part::Windows, "windows", "Running windows", "Switch to a window by its title"),
    (Part::Answers, "answers", "Answers", "Sums, units, dates, time zones"),
    (Part::Quicklinks, "quicklinks", "Quicklinks", "The addresses you named"),
    (Part::Clipboard, "clipboard", "Clipboard items", "What you copied, as you type"),
    (Part::Web, "web", "Search the web", "The last row, for anything"),
    (Part::Recent, "recent", "Recently used", "With nothing typed yet"),
];

impl Part {
    pub fn title(self) -> &'static str {
        PARTS.iter().find(|p| p.0 == self).map_or("", |p| p.2)
    }

    fn name(self) -> &'static str {
        PARTS.iter().find(|p| p.0 == self).map_or("", |p| p.1)
    }

    /// The part a result of `kind` belongs to (None: always shown).
    pub fn of(kind: Kind) -> Option<Part> {
        Some(match kind {
            Kind::Program => Part::Programs,
            Kind::File | Kind::Folder => Part::Files,
            Kind::Setting => Part::Settings,
            Kind::Command => Part::Commands,
            Kind::Window => Part::Windows,
            Kind::Answer => Part::Answers,
            Kind::Quicklink => Part::Quicklinks,
            Kind::Clipping => Part::Clipboard,
            Kind::Deleted | Kind::Fallback => return None,
        })
    }
}

/// The parts hidden, from what was saved ("files,clipboard").
pub fn hidden(saved: &str) -> Vec<Part> {
    saved.split(',').filter_map(|name| PARTS.iter().find(|p| p.1.eq_ignore_ascii_case(name.trim())).map(|p| p.0)).collect()
}

/// The parts hidden, as saved.
pub fn hidden_text(parts: &[Part]) -> String {
    PARTS.iter().filter(|p| parts.contains(&p.0)).map(|p| p.0.name()).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_engine_from_what_was_saved() {
        assert_eq!(engine("", ""), (String::from("Google"), String::from(ENGINES[0].1)));
        assert_eq!(engine("duckduckgo", "").0, "DuckDuckGo");
        assert_eq!(engine("Ecosia", "").1, "https://www.ecosia.org/search?q={query}");
        assert_eq!(engine("Custom", " https://kagi.com/search?q={query} "), (String::from("Custom"), String::from("https://kagi.com/search?q={query}")));
        assert_eq!(engine("Custom", "kagi.com").0, "Google", "a custom address that is no address");
        assert_eq!(engine("AltaVista", "").0, "Google");
    }

    #[test]
    fn a_custom_address_needs_a_site_and_its_query() {
        assert_eq!(check_url("https://kagi.com/search?q={query}"), Ok(()));
        assert_eq!(check_url("http://intranet/find?term={query}&x=1"), Ok(()));
        assert!(check_url("").unwrap_err().contains("{query}"));
        assert!(check_url("kagi.com/search?q={query}").unwrap_err().contains("https://"));
        assert!(check_url("https://kagi.com/search").unwrap_err().contains("Put {query}"));
        assert!(check_url("https://kagi.com/search?q={query} x").unwrap_err().contains("spaces"));
        assert!(check_url("https://{query}").unwrap_err().contains("site"));
        assert!(check_url("javascript:alert({query})").is_err());
    }

    #[test]
    fn hidden_parts_are_kept_by_name() {
        assert_eq!(hidden(""), Vec::<Part>::new());
        assert_eq!(hidden("files, Clipboard,nonsense"), vec![Part::Files, Part::Clipboard]);
        assert_eq!(hidden_text(&[Part::Clipboard, Part::Files]), "files,clipboard");
        assert_eq!(hidden(&hidden_text(&[Part::Web, Part::Recent])), vec![Part::Web, Part::Recent]);
        assert_eq!(Part::of(Kind::Folder), Some(Part::Files));
        assert_eq!(Part::of(Kind::Fallback), None);
        assert_eq!(Part::Web.title(), "Search the web");
        assert_eq!(PARTS.len(), 10);
    }
}
