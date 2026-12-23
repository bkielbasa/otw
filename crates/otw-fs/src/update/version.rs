//! Versions of OTW's parts ("0.1.0", "v0.2.0", "1.0.0-rc.1",
//! "0.5.0+dev.520.gabc1234") and which is newer.
//!
//! The order (#1769), in turn:
//! 1. the numbers (major, minor, patch), numerically;
//! 2. the pre-release, as Semantic Versioning orders it (a release is
//!    newer than its pre-releases);
//! 3. a development build's commit count: build metadata `dev.N...`
//!    (build.rs: N commits after the release tag the build names) is
//!    newer the higher N is; a release, other build metadata, and "+dev"
//!    without a count are N = 0. The commit hash is not compared.
//!
//! So `0.5.0 < 0.5.0+dev.516 < 0.5.0+dev.520 < 0.5.1-rc.1 < 0.5.1`, and
//! `0.5.0+dev.0.gabc1234` (built at the tag) is the release itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Major, minor, patch (and any more numbers).
    pub numbers: Vec<u64>,
    /// What follows '-' (a pre-release), split at the dots.
    pub pre: Vec<String>,
    /// A development build's commit count ("+dev.N..."), 0 otherwise.
    pub dev: u64,
}

impl Version {
    /// "1.2.3", "v1.2", "1.2.3-rc.1+build": `None` unless it starts with
    /// numbers.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let (text, build) = text.split_once('+').unwrap_or((text, ""));
        let mut build = build.split('.');
        let dev = match (build.next(), build.next()) {
            (Some("dev"), Some(n)) => n.parse().unwrap_or(0),
            _ => 0,
        };
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let numbers = core.split('.').map(|n| if n.bytes().all(|b| b.is_ascii_digit()) { n.parse().ok() } else { None }).collect::<Option<Vec<u64>>>()?;
        if numbers.is_empty() || numbers.len() > 4 {
            return None;
        }
        let pre: Vec<String> = match pre {
            Some(pre) if pre.is_empty() || pre.split('.').any(str::is_empty) => return None,
            Some(pre) => pre.split('.').map(String::from).collect(),
            None => Vec::new(),
        };
        Some(Self { numbers, pre, dev })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let length = self.numbers.len().max(other.numbers.len());
        for i in 0..length {
            let (a, b) = (self.numbers.get(i).copied().unwrap_or(0), other.numbers.get(i).copied().unwrap_or(0));
            if a != b {
                return a.cmp(&b);
            }
        }
        self.cmp_pre(other).then(self.dev.cmp(&other.dev))
    }
}

impl Version {
    /// The pre-releases' order (Semantic Versioning's).
    fn cmp_pre(&self, other: &Self) -> Ordering {
        // A release is newer than its pre-releases.
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            _ => {}
        }
        for (a, b) in self.pre.iter().zip(&other.pre) {
            let order = match (a.parse::<u64>(), b.parse::<u64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                (Ok(_), Err(_)) => Ordering::Less,
                (Err(_), Ok(_)) => Ordering::Greater,
                (Err(_), Err(_)) => a.cmp(b),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        self.pre.len().cmp(&other.pre.len())
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `offered` is newer than `installed`. An installed version that
/// cannot be read is older than anything readable; an offered one that
/// cannot be read is never newer.
pub fn is_newer(offered: &str, installed: Option<&str>) -> bool {
    let Some(offered) = Version::parse(offered) else {
        return false;
    };
    match installed.and_then(Version::parse) {
        Some(installed) => offered > installed,
        None => true,
    }
}

/// Whether `version` names a development build: its build metadata
/// starts with "dev" ("0.2.0+dev.15.gabc1234", "0.1.0+dev"); a release's
/// has none.
pub fn is_development(version: &str) -> bool {
    version.split_once('+').is_some_and(|(_, build)| build.split('.').next() == Some("dev"))
}

/// The longest version written in a marker, a notice or the refused
/// list: `STAGED.TXT` is read at boot into 256 bytes, and with a version
/// this long all its fields (version, size, sha256, symbols) still fit.
pub const MAX_VERSION: usize = 64;

/// Whether `text` is safe to keep as a version in OTW's update files
/// (`STAGED.TXT`, `REFUSED.TXT`, `NOTICE.TXT`): SemVer's characters
/// (ASCII letters and digits, '.', '-', and one '+' before build
/// metadata such as a development build's "+dev.15.gabc1234"), '_' as
/// before, at most [`MAX_VERSION`] bytes. Nothing that ends a line,
/// separates a field ('=', spaces) or a path ('/', '\\', ':') gets
/// through. Allocates nothing (the boot path reads markers before the
/// kernel has a heap); whether it is a version at all is
/// [`Version::parse`]'s question.
pub fn safe_version(text: &str) -> bool {
    let (release, build) = match text.split_once('+') {
        Some((release, build)) => (release, Some(build)),
        None => (text, None),
    };
    let allowed = |part: &str| part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    !release.is_empty()
        && text.len() <= MAX_VERSION
        && !text.starts_with('.')
        && allowed(release)
        && build.is_none_or(|build| !build.is_empty() && allowed(build))
}

/// Whether a development build knows the release it was made from:
/// build.rs writes "+dev.<commits since>.<commit>" when it found the last
/// release tag, only "+dev" when it found none.
fn knows_its_release(version: &str) -> bool {
    version.split_once('+').is_some_and(|(_, build)| build.split('.').nth(1).is_some_and(|n| n.parse::<u64>().is_ok()))
}

/// Whether version `offered` is offered to an OTW of version `installed`:
/// when it is newer, in the module's order. A development build is newer
/// than the release it was made from, so a build of master made after
/// v0.2.0 is not offered v0.2.0, and a newer development build is (from
/// a repository that has one, #1769); one that does not know its release
/// ("+dev" without a count) is offered any version only when someone asks
/// (`explicit`: Settings' check), never by itself.
pub fn is_offered(offered: &str, installed: &str, explicit: bool) -> bool {
    if is_development(installed) && !knows_its_release(installed) {
        return explicit && Version::parse(offered).is_some();
    }
    is_newer(offered, Some(installed))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_order_as_semver_does() {
        assert!(v("0.1.1") > v("0.1.0"));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert_eq!(v("v0.2.0"), v("0.2.0"));
        assert_eq!(v("0.2").cmp(&v("0.2.0")), Ordering::Equal);
        assert!(v("1.0.0") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-rc.2") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-rc.10") > v("1.0.0-rc.9"));
        assert!(v("1.0.0-beta") > v("1.0.0-alpha.1"));
        assert!(v("1.0.0-alpha.1") > v("1.0.0-alpha"));
        assert_eq!(v("1.2.3+build.5"), v("1.2.3"));
    }

    #[test]
    fn development_builds_order_by_their_commits_between_the_releases() {
        // #1769: builds served from a developer's repository.
        assert!(v("0.5.0+dev.520.gabc1234") > v("0.5.0+dev.516.g0123456"));
        assert!(v("0.5.0+dev.17.gaaaaaaa") > v("0.5.0+dev.9.gbbbbbbb"), "numerically, not as text");
        assert!(v("0.5.0+dev.1.gabc1234") > v("0.5.0"));
        assert!(v("0.5.0+dev.520.gabc1234") < v("0.5.1"));
        assert!(v("0.5.0+dev.520.gabc1234") < v("0.6.0"));
        assert!(v("0.5.0+dev.520.gabc1234") < v("0.5.1-rc.1"));
        assert!(v("1.0.0-rc.1+dev.3.gabc1234") > v("1.0.0-rc.1") && v("1.0.0-rc.1+dev.3.gabc1234") < v("1.0.0"));
        // The hash is not compared; built at the tag, it is the release.
        assert_eq!(v("0.5.0+dev.7.gabc1234").cmp(&v("0.5.0+dev.7.gdef5678")), Ordering::Equal);
        assert_eq!(v("0.5.0+dev.0.gabc1234").cmp(&v("0.5.0")), Ordering::Equal);
        // No count, or other build metadata: the release.
        assert_eq!(v("0.5.0+dev").cmp(&v("0.5.0")), Ordering::Equal);
        assert_eq!(v("0.5.0+build.9").cmp(&v("0.5.0")), Ordering::Equal);
        // What is offered over what.
        assert!(is_offered("0.5.0+dev.520.gabc1234", "0.5.0+dev.516.g0123456", false));
        assert!(!is_offered("0.5.0+dev.516.g0123456", "0.5.0+dev.520.gabc1234", true));
        assert!(!is_offered("0.5.0+dev.520.gabc1234", "0.5.0+dev.520.gabc1234", true));
        assert!(is_offered("0.5.0+dev.3.gabc1234", "0.5.0", false));
        assert!(is_offered("0.5.1", "0.5.0+dev.520.gabc1234", false));
        // A release is never offered over a newer development build of the
        // same or a later version, asked or not.
        for explicit in [false, true] {
            assert!(!is_offered("0.5.0", "0.5.0+dev.520.gabc1234", explicit));
            assert!(!is_offered("0.4.9", "0.5.0+dev.520.gabc1234", explicit));
            assert!(!is_offered("0.5.0", "0.6.0+dev.2.gabc1234", explicit));
        }
    }

    #[test]
    fn nonsense_is_not_a_version() {
        for bad in ["", "v", "abc", "1..2", "1.2.x", "1.2.3-", "1.2.3-a..b", "-1.2", "1.2.3.4.5"] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn newer_than_installed() {
        assert!(is_newer("0.2.0", Some("0.1.0")));
        assert!(!is_newer("0.1.0", Some("0.1.0")));
        assert!(!is_newer("0.1.0", Some("0.2.0")));
        // Nothing (or nothing readable) installed: anything is newer.
        assert!(is_newer("0.1.0", None));
        assert!(is_newer("0.1.0", Some("unknown")));
        // An offer that is not a version is never taken.
        assert!(!is_newer("latest", Some("0.1.0")));
    }

    #[test]
    fn development_builds_know_they_are_not_releases() {
        assert!(is_development("0.2.0+dev.15.gabc1234"));
        assert!(is_development("0.1.0+dev"));
        assert!(!is_development("0.2.0"));
        assert!(!is_development("1.0.0-rc.1"));
        assert!(!is_development("1.2.3+build.5"));
        assert!(!is_development("0.2.0+devel"));
    }

    #[test]
    fn a_development_build_is_offered_only_releases_newer_than_its_own() {
        // A build of master after v0.2.0 (issue #98): not v0.2.0 again,
        // nor older ones; the next release, yes.
        let master = "0.2.0+dev.15.gabc1234";
        for explicit in [false, true] {
            assert!(!is_offered("0.2.0", master, explicit));
            assert!(!is_offered("0.1.0", master, explicit));
            assert!(is_offered("0.2.1", master, explicit));
            assert!(is_offered("0.3.0-rc.1", master, explicit));
        }
        // Built at the tag itself, it is that release.
        assert!(!is_offered("0.2.0", "0.2.0+dev.0.g0123456", false));
        // Without git it does not know its release: offered one only when
        // someone asks.
        assert!(!is_offered("0.2.0", "0.1.0+dev", false));
        assert!(is_offered("0.2.0", "0.1.0+dev", true));
        assert!(!is_offered("latest", "0.1.0+dev", true));
        // Releases compare as before.
        assert!(is_offered("0.2.0", "0.1.0", false));
        assert!(!is_offered("0.2.0", "0.2.0", true));
    }

    #[test]
    fn versions_safe_in_update_files() {
        for good in ["0.2.0", "v0.1.0", "1.0.0-rc.1", "0.4.0+dev.15.gabc1234", "0.1.0+dev", "1.2.3-rc.1+build.5", "a_b", &"1".repeat(MAX_VERSION)] {
            assert!(safe_version(good), "{good:?}");
        }
        for bad in [
            "", ".", "..", ".1.0", "../x", "0.1/x", "0.1\\x", "c:0.1", "0.1 x", "0.1\tx", "0.1=x", "0.1\nsize=1", "0.1\r", "0.1+", "+dev",
            "0.1++dev", "0.1+dev+x", "0.1+dev/x", "0.1+de=v", "0.1.0+dév", &"1".repeat(MAX_VERSION + 1),
        ] {
            assert!(!safe_version(bad), "{bad:?}");
        }
        // This build's own version (a development build's has '+') can be
        // staged and named.
        assert!(safe_version(crate::update::VERSION), "{}", crate::update::VERSION);
    }

    #[test]
    fn this_build_has_a_readable_version() {
        assert!(Version::parse(crate::update::VERSION).is_some(), "{}", crate::update::VERSION);
    }
}
