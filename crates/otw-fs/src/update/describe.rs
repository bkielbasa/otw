//! A development build's version from `git describe` (shared with
//! build.rs, which includes this file: core only, no OTW imports).

/// `git describe --tags --long` output ("v0.2.0-15-gabc1234") split into
/// the release tag's version, the commits since it and the commit
/// ("0.2.0", "15", "gabc1234"); `None` for anything else.
pub fn split(describe: &str) -> Option<(&str, &str, &str)> {
    let rest = describe.trim().strip_prefix('v')?;
    let (rest, hash) = rest.rsplit_once('-')?;
    let (tag, commits) = rest.rsplit_once('-')?;
    let numbers = !tag.is_empty() && tag.split('.').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let commits_ok = !commits.is_empty() && commits.bytes().all(|b| b.is_ascii_digit());
    let hash_ok = hash.len() > 1 && hash.starts_with('g') && hash[1..].bytes().all(|b| b.is_ascii_hexdigit());
    (numbers && commits_ok && hash_ok).then_some((tag, commits, hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_output_splits_into_tag_distance_and_commit() {
        assert_eq!(split("v0.2.0-15-gabc1234"), Some(("0.2.0", "15", "gabc1234")));
        assert_eq!(split("v1.0-0-g0123456789abcdef\n"), Some(("1.0", "0", "g0123456789abcdef")));
        // Pre-release tags, tags without "v" and short forms are not ours.
        for other in ["v1.0.0-rc.1-3-gabc", "0.2.0-15-gabc1234", "v0.2.0", "abc1234", "v0.2.0-x-gabc", "v0.2.0-1-zabc", "v0.2.0-1-g", ""] {
            assert_eq!(split(other), None, "{other:?}");
        }
    }
}
