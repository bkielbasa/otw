//! Command-line parsing for the `app-center` program.

use crate::error::{Error, Result};
use crate::manifest::Arch;
use std::path::PathBuf;

pub const USAGE: &str = "\
App Center: find and install Windows applications from OTW's catalogue, the
winget community catalogue (off unless switched on) and added repositories.

Usage:
  app-center search <query> [--limit N]
  app-center show <id> [--version V] [--arch x64|x86|arm64] [--versions]
  app-center download <id> [--version V] [--arch x64|x86|arm64] [--dir PATH] [--any-type]
  app-center update
  app-center list
  app-center install <id> [--version V] [--arch A]
  app-center upgrade [<id> | --all]
  app-center pin <id> | unpin <id> | skip <id> [--version V]
  app-center repo list
  app-center repo add <address> <name> [--key HEX]
  app-center repo remove|enable|disable <name or address>

<id> is a package identifier such as 7zip.7zip, or a name or moniker that
only one package has.

Repositories: 'otw' (OTW's catalogue, on), 'community' (winget's, off) and
the added ones, each a base address serving OTW's signed format. 'repo add'
without --key prints the key the repository offers and its fingerprint:
compare it with the publisher's, then add again with --key. Changing the list
needs an administrator.

Options:
  --version V     a specific version (default: the newest)
  --arch A        installer architecture: x64, x86 or arm64 (default: native)
  --dir PATH      where to save the installer (default: the current directory)
  --any-type      also accept MSIX/AppX installers, which OTW cannot install
  --versions      list every version (show)
  --all           upgrade every program that has an update (not pinned or skipped)
  --limit N       number of results (search, default 20)
  --repo R        the repository to take the package from (its name or address;
                  install, show, download, upgrade); upgrades otherwise come
                  from the one a program was installed from
  --source URL    the winget source (default https://cdn.winget.microsoft.com/cache);
                  switches the community catalogue on for this run
  --community     switch the community catalogue on for this run
  --cache DIR     where to keep the index (default: APP_CENTER_CACHE or the user cache)
  --refresh       download the index again even if the cached copy is recent
";

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Search {
        query: String,
        limit: usize,
    },
    Show {
        id: String,
        version: Option<String>,
        arch: Arch,
        all_versions: bool,
    },
    Download {
        id: String,
        version: Option<String>,
        arch: Arch,
        dir: PathBuf,
        any_type: bool,
    },
    Update,
    /// Installed programs and their packages.
    List,
    /// Installs a package silently and records it.
    Install {
        id: String,
        version: Option<String>,
        arch: Arch,
    },
    /// Without an id or --all: lists what can be updated.
    Upgrade {
        id: Option<String>,
        all: bool,
    },
    Pin {
        id: String,
        pinned: bool,
    },
    Skip {
        id: String,
        version: Option<String>,
    },
    /// The list of repositories.
    Repo(RepoCommand),
    /// What a portable program's uninstall entry runs
    /// ([`crate::portable_install::remove`]).
    RemovePortable {
        key: String,
        quiet: bool,
    },
    Help,
}

/// `repo ...`.
#[derive(Debug, Clone, PartialEq)]
pub enum RepoCommand {
    List,
    Add {
        base: String,
        name: String,
        key: Option<String>,
    },
    Remove(String),
    Enable(String),
    Disable(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub command: Command,
    pub source: Option<String>,
    pub cache: Option<PathBuf>,
    pub refresh: bool,
    /// `--repo`: the repository to take packages from.
    pub repo: Option<String>,
    /// The community catalogue switched on for this run (`--community`,
    /// `--source`).
    pub community: bool,
}

fn parse_arch(s: &str) -> Result<Arch> {
    match Arch::parse(s) {
        a @ (Arch::X64 | Arch::X86 | Arch::Arm64) => Ok(a),
        _ => Err(Error::Usage(format!(
            "unknown architecture {s:?}; use x64, x86 or arm64"
        ))),
    }
}

pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Options> {
    let mut positional = Vec::new();
    let mut version = None;
    let mut arch = crate::select::native_arch();
    let mut dir = PathBuf::from(".");
    let mut any_type = false;
    let mut all_versions = false;
    let mut limit = 20;
    let mut source = None;
    let mut cache = None;
    let mut refresh = false;
    let mut help = false;
    let mut all = false;
    let mut repo = None;
    let mut key = None;
    let mut community = false;
    let mut quiet = false;

    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        // Accept both "--opt value" and "--opt=value".
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |what: &str| -> Result<String> {
            inline
                .clone()
                .or_else(|| it.next())
                .ok_or_else(|| Error::Usage(format!("{what} needs a value")))
        };
        match name.as_str() {
            "-h" | "--help" | "help" if positional.is_empty() || name != "help" => help = true,
            "--version" | "-v" => version = Some(value("--version")?),
            "--arch" | "-a" => arch = parse_arch(&value("--arch")?)?,
            "--dir" | "-d" => dir = PathBuf::from(value("--dir")?),
            "--any-type" => any_type = true,
            "--versions" => all_versions = true,
            "--limit" | "-n" => {
                let v = value("--limit")?;
                limit = v
                    .parse()
                    .map_err(|_| Error::Usage(format!("--limit wants a number, not {v:?}")))?;
            }
            "--source" => source = Some(value("--source")?),
            "--cache" => cache = Some(PathBuf::from(value("--cache")?)),
            "--refresh" => refresh = true,
            "--all" => all = true,
            "--repo" => repo = Some(value("--repo")?),
            "--key" => key = Some(value("--key")?),
            "--community" => community = true,
            "--quiet" => quiet = true,
            s if s.starts_with('-') && s.len() > 1 => {
                return Err(Error::Usage(format!("unknown option {s}")));
            }
            _ => positional.push(arg),
        }
    }

    let command = if help || positional.is_empty() {
        Command::Help
    } else {
        let rest = || positional[1..].join(" ");
        let need = |what: &str| -> Result<String> {
            let r = rest();
            if r.is_empty() {
                Err(Error::Usage(format!("{} needs {what}", positional[0])))
            } else {
                Ok(r)
            }
        };
        match positional[0].as_str() {
            "search" | "find" => Command::Search {
                query: need("a query")?,
                limit,
            },
            "show" | "info" => Command::Show {
                id: need("a package id")?,
                version,
                arch,
                all_versions,
            },
            "download" | "get" => Command::Download {
                id: need("a package id")?,
                version,
                arch,
                dir,
                any_type,
            },
            "update" => Command::Update,
            "list" => Command::List,
            "install" => Command::Install {
                id: need("a package id")?,
                version,
                arch,
            },
            "upgrade" => {
                let r = rest();
                if all && !r.is_empty() {
                    return Err(Error::Usage(
                        "upgrade takes a package id or --all, not both".into(),
                    ));
                }
                Command::Upgrade {
                    id: (!r.is_empty()).then_some(r),
                    all,
                }
            }
            "pin" | "unpin" => Command::Pin {
                id: need("a package id")?,
                pinned: positional[0] == "pin",
            },
            "skip" => Command::Skip {
                id: need("a package id")?,
                version,
            },
            "remove-portable" => Command::RemovePortable {
                key: need("an uninstall entry")?,
                quiet,
            },
            "repo" => {
                let verb = positional.get(1).map(String::as_str).unwrap_or("list");
                let what = || -> Result<String> {
                    let r = positional[2.min(positional.len())..].join(" ");
                    if r.is_empty() {
                        Err(Error::Usage(format!("repo {verb} needs a repository's name or address")))
                    } else {
                        Ok(r)
                    }
                };
                Command::Repo(match verb {
                    "list" => RepoCommand::List,
                    "add" => {
                        let base = positional
                            .get(2)
                            .cloned()
                            .ok_or_else(|| Error::Usage("repo add needs an address and a name".into()))?;
                        let name = positional[3.min(positional.len())..].join(" ");
                        if name.is_empty() {
                            return Err(Error::Usage("repo add needs an address and a name".into()));
                        }
                        RepoCommand::Add { base, name, key: key.clone() }
                    }
                    "remove" => RepoCommand::Remove(what()?),
                    "enable" => RepoCommand::Enable(what()?),
                    "disable" => RepoCommand::Disable(what()?),
                    other => {
                        return Err(Error::Usage(format!(
                            "unknown repo command {other:?}; use list, add, remove, enable or disable"
                        )))
                    }
                })
            }
            other => return Err(Error::Usage(format!("unknown command {other:?}"))),
        }
    };
    Ok(Options {
        community: community || source.is_some(),
        command,
        source,
        cache,
        refresh,
        repo,
    })
}

/// Formats a byte count for people.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Options> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn search() {
        let o = p(&["search", "notepad++"]).unwrap();
        assert_eq!(
            o.command,
            Command::Search {
                query: "notepad++".into(),
                limit: 20
            }
        );
        let o = p(&["search", "visual", "studio", "--limit", "5"]).unwrap();
        assert_eq!(
            o.command,
            Command::Search {
                query: "visual studio".into(),
                limit: 5
            }
        );
        assert!(p(&["search"]).is_err());
        assert!(p(&["search", "x", "--limit", "many"]).is_err());
    }

    #[test]
    fn download_with_options() {
        let o = p(&[
            "download",
            "7zip.7zip",
            "--version=24.09",
            "--arch",
            "x86",
            "--dir",
            "/tmp/x",
            "--any-type",
        ])
        .unwrap();
        assert_eq!(
            o.command,
            Command::Download {
                id: "7zip.7zip".into(),
                version: Some("24.09".into()),
                arch: Arch::X86,
                dir: "/tmp/x".into(),
                any_type: true,
            }
        );
    }

    #[test]
    fn show_defaults() {
        let o = p(&["show", "7zip.7zip"]).unwrap();
        assert_eq!(
            o.command,
            Command::Show {
                id: "7zip.7zip".into(),
                version: None,
                arch: crate::select::native_arch(),
                all_versions: false
            }
        );
        assert!(!o.refresh);
        assert_eq!(o.source, None);
        let o_arm64 = p(&["show", "7zip.7zip", "--arch", "arm64"]).unwrap();
        assert_eq!(
            o_arm64.command,
            Command::Show {
                id: "7zip.7zip".into(),
                version: None,
                arch: Arch::Arm64,
                all_versions: false
            }
        );
    }

    #[test]
    fn global_options() {
        let o = p(&[
            "--source",
            "https://x/cache",
            "--cache",
            "/c",
            "--refresh",
            "update",
        ])
        .unwrap();
        assert_eq!(o.command, Command::Update);
        assert_eq!(o.source.as_deref(), Some("https://x/cache"));
        assert_eq!(o.cache, Some(PathBuf::from("/c")));
        assert!(o.refresh);
    }

    #[test]
    fn help_and_errors() {
        assert_eq!(p(&[]).unwrap().command, Command::Help);
        assert_eq!(p(&["--help"]).unwrap().command, Command::Help);
        assert_eq!(p(&["help"]).unwrap().command, Command::Help);
        assert!(p(&["frobnicate"]).is_err());
        assert!(p(&["show", "x", "--bogus"]).is_err());
        assert!(p(&["download", "x", "--arch", "mips"]).is_err());
        assert!(p(&["download", "x", "--dir"]).is_err());
    }

    #[test]
    fn updating_commands() {
        assert_eq!(p(&["list"]).unwrap().command, Command::List);
        assert_eq!(
            p(&["upgrade"]).unwrap().command,
            Command::Upgrade {
                id: None,
                all: false
            }
        );
        assert_eq!(
            p(&["upgrade", "--all"]).unwrap().command,
            Command::Upgrade {
                id: None,
                all: true
            }
        );
        assert_eq!(
            p(&["upgrade", "notepad++"]).unwrap().command,
            Command::Upgrade {
                id: Some("notepad++".into()),
                all: false
            }
        );
        assert!(p(&["upgrade", "x", "--all"]).is_err());
        assert_eq!(
            p(&["install", "notepad++", "--version", "8.9.8"])
                .unwrap()
                .command,
            Command::Install {
                id: "notepad++".into(),
                version: Some("8.9.8".into()),
                arch: crate::select::native_arch()
            }
        );
        assert!(p(&["install"]).is_err());
        assert_eq!(
            p(&["unpin", "A.B"]).unwrap().command,
            Command::Pin {
                id: "A.B".into(),
                pinned: false
            }
        );
        assert_eq!(
            p(&["pin", "A.B"]).unwrap().command,
            Command::Pin {
                id: "A.B".into(),
                pinned: true
            }
        );
        assert_eq!(
            p(&["skip", "A.B", "--version", "2"]).unwrap().command,
            Command::Skip {
                id: "A.B".into(),
                version: Some("2".into())
            }
        );
    }

    #[test]
    fn repository_verbs() {
        let repo = |args: &[&str]| match p(args).unwrap().command {
            Command::Repo(r) => r,
            other => panic!("{other:?}"),
        };
        assert_eq!(repo(&["repo"]), RepoCommand::List);
        assert_eq!(repo(&["repo", "list"]), RepoCommand::List);
        assert_eq!(
            repo(&["repo", "add", "http://192.168.1.3:8766", "Dev", "PC", "--key", "ab12"]),
            RepoCommand::Add {
                base: "http://192.168.1.3:8766".into(),
                name: "Dev PC".into(),
                key: Some("ab12".into())
            }
        );
        assert_eq!(
            repo(&["repo", "add", "http://x", "X"]),
            RepoCommand::Add { base: "http://x".into(), name: "X".into(), key: None }
        );
        assert_eq!(repo(&["repo", "remove", "Dev", "PC"]), RepoCommand::Remove("Dev PC".into()));
        assert_eq!(repo(&["repo", "enable", "community"]), RepoCommand::Enable("community".into()));
        assert_eq!(repo(&["repo", "disable", "otw"]), RepoCommand::Disable("otw".into()));
        assert!(p(&["repo", "add", "http://x"]).is_err());
        assert!(p(&["repo", "remove"]).is_err());
        assert!(p(&["repo", "drop", "x"]).is_err());
        // --repo picks the repository; --source and --community switch the
        // community catalogue on (it is off by default, #1804).
        let o = p(&["install", "Hello", "--repo", "Dev PC"]).unwrap();
        assert_eq!((o.repo.as_deref(), o.community), (Some("Dev PC"), false));
        assert!(p(&["search", "x", "--community"]).unwrap().community);
        assert!(p(&["search", "x", "--source", "https://s.test/cache"]).unwrap().community);
        assert!(!p(&["search", "x"]).unwrap().community);
        assert_eq!(
            p(&["remove-portable", "AppCenter.Hello", "--quiet"]).unwrap().command,
            Command::RemovePortable { key: "AppCenter.Hello".into(), quiet: true }
        );
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(1_610_612_736), "1.5 GiB");
    }
}
