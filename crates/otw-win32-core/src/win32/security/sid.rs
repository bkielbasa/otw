//! Security identifiers: `S-1-5-21-…-1000` for an account, and the
//! well-known groups programs ask about (Administrators, Users,
//! Everyone, …), as text and in the binary layout Windows programs read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Sid {
    /// The identifier authority (48 bits): 1 world, 5 NT, 16 mandatory label.
    pub authority: u64,
    pub sub: Vec<u32>,
}

/// `BUILTIN\Administrators`.
pub const ADMINISTRATORS: &str = "S-1-5-32-544";
/// `BUILTIN\Users`.
pub const USERS: &str = "S-1-5-32-545";
pub const EVERYONE: &str = "S-1-1-0";
pub const AUTHENTICATED_USERS: &str = "S-1-5-11";
pub const INTERACTIVE: &str = "S-1-5-4";
pub const LOCAL_SYSTEM: &str = "S-1-5-18";
/// Integrity levels: what an unelevated program runs at, and an elevated one.
pub const MEDIUM_INTEGRITY: &str = "S-1-16-8192";
pub const HIGH_INTEGRITY: &str = "S-1-16-12288";
/// The lower integrity levels a sandbox runs its processes at.
pub const UNTRUSTED_INTEGRITY: &str = "S-1-16-0";
pub const LOW_INTEGRITY: &str = "S-1-16-4096";
pub const SYSTEM_INTEGRITY: &str = "S-1-16-16384";
/// `NT AUTHORITY\RESTRICTED`: what a restricted token's restricting list
/// names for "restricted code".
pub const RESTRICTED: &str = "S-1-5-12";
/// The NULL SID: no one. A lockdown token's only restricting SID.
pub const NULL: &str = "S-1-0-0";
/// `APPLICATION PACKAGE AUTHORITY\ALL APPLICATION PACKAGES`: every
/// AppContainer but a less privileged one (LPAC).
pub const ALL_APP_PACKAGES: &str = "S-1-15-2-1";
/// `APPLICATION PACKAGE AUTHORITY\ALL RESTRICTED APPLICATION PACKAGES`:
/// every AppContainer, LPACs too.
pub const ALL_RESTRICTED_APP_PACKAGES: &str = "S-1-15-2-2";

/// Well-known SIDs and the (domain, name, SID_NAME_USE) LookupAccountSid
/// gives for them: 4 is a well-known group, 5 an alias (a built-in group).
pub const WELL_KNOWN: &[(&str, &str, &str, u32)] = &[
    (ADMINISTRATORS, "BUILTIN", "Administrators", 4),
    (USERS, "BUILTIN", "Users", 4),
    (EVERYONE, "", "Everyone", 5),
    (AUTHENTICATED_USERS, "NT AUTHORITY", "Authenticated Users", 5),
    (INTERACTIVE, "NT AUTHORITY", "INTERACTIVE", 5),
    (LOCAL_SYSTEM, "NT AUTHORITY", "SYSTEM", 5),
    (MEDIUM_INTEGRITY, "Mandatory Label", "Medium Mandatory Level", 10),
    (HIGH_INTEGRITY, "Mandatory Label", "High Mandatory Level", 10),
    (UNTRUSTED_INTEGRITY, "Mandatory Label", "Untrusted Mandatory Level", 10),
    (LOW_INTEGRITY, "Mandatory Label", "Low Mandatory Level", 10),
    (SYSTEM_INTEGRITY, "Mandatory Label", "System Mandatory Level", 10),
    (RESTRICTED, "NT AUTHORITY", "RESTRICTED", 5),
    (NULL, "", "NULL SID", 5),
    (ALL_APP_PACKAGES, "APPLICATION PACKAGE AUTHORITY", "ALL APPLICATION PACKAGES", 5),
    (ALL_RESTRICTED_APP_PACKAGES, "APPLICATION PACKAGE AUTHORITY", "ALL RESTRICTED APPLICATION PACKAGES", 5),
    // As LookupAccountSidW and LsaLookupSids named them (`lsa2079.c`,
    // #2079): a token's other groups, the service accounts, and the
    // domains themselves (SidTypeDomain, 3).
    ("S-1-5-32-546", "BUILTIN", "Guests", 4),
    ("S-1-5-19", "NT AUTHORITY", "LOCAL SERVICE", 5),
    ("S-1-5-20", "NT AUTHORITY", "NETWORK SERVICE", 5),
    ("S-1-5-15", "NT AUTHORITY", "This Organization", 5),
    ("S-1-5-113", "NT AUTHORITY", "Local account", 5),
    ("S-1-5-114", "NT AUTHORITY", "Local account and member of Administrators group", 5),
    ("S-1-5-64-10", "NT AUTHORITY", "NTLM Authentication", 5),
    ("S-1-2-0", "", "LOCAL", 5),
    ("S-1-2-1", "", "CONSOLE LOGON", 5),
    ("S-1-3-0", "", "CREATOR OWNER", 5),
    ("S-1-5-80-0", "NT SERVICE", "ALL SERVICES", 5),
    ("S-1-5-32", "BUILTIN", "BUILTIN", 3),
    ("S-1-5", "NT Pseudo Domain", "NT Pseudo Domain", 3),
    ("S-1-16", "Mandatory Label", "Mandatory Label", 3),
];

/// The first `count` little-endian DWORDs of the SHA-256 of `text` in
/// UTF-16LE.
fn hashed(text: &str, count: usize) -> Vec<u32> {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let digest = super::sha256::sha256(&bytes);
    digest.chunks_exact(4).take(count).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// An AppContainer's SID, as USERENV's
/// DeriveAppContainerSidFromAppContainerName makes it from its name
/// (package family name or moniker): `S-1-15-2-` and the first seven
/// DWORDs of the SHA-256 of the name in lower case.
pub fn app_container(name: &str) -> Sid {
    Sid::new(15, &[&[2][..], &hashed(&name.to_lowercase(), 7)].concat())
}

/// A named capability's SIDs, as DeriveCapabilitySidsFromName makes them:
/// the capability's own, `S-1-15-3-1024-` and the SHA-256 of the name in
/// upper case (eight DWORDs), and its group's, `S-1-5-32-` and the same.
pub fn capability(name: &str) -> (Sid, Sid) {
    let hash = hashed(&name.to_uppercase(), 8);
    (Sid::new(15, &[&[3, 1024][..], &hash].concat()), Sid::new(5, &[&[32][..], &hash].concat()))
}

impl Sid {
    pub fn new(authority: u64, sub: &[u32]) -> Self {
        Self { authority, sub: sub.to_vec() }
    }

    /// Parse `S-1-<authority>-<sub>-…`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split('-');
        if !parts.next()?.eq_ignore_ascii_case("S") || parts.next()? != "1" {
            return None;
        }
        let authority_text = parts.next()?;
        let authority = match authority_text.strip_prefix("0x").or_else(|| authority_text.strip_prefix("0X")) {
            Some(hex) => u64::from_str_radix(hex, 16).ok()?,
            None => authority_text.parse().ok()?,
        };
        if authority >= 1 << 48 {
            return None;
        }
        let sub = parts.map(|p| p.parse::<u32>().ok()).collect::<Option<Vec<u32>>>()?;
        (sub.len() <= 15).then_some(Self { authority, sub })
    }

    /// The binary SID: revision 1, the count, the authority (big-endian,
    /// 6 bytes), then each sub-authority (little-endian).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![1, self.sub.len() as u8];
        out.extend_from_slice(&self.authority.to_be_bytes()[2..]);
        for sub in &self.sub {
            out.extend_from_slice(&sub.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 8 || bytes[0] != 1 || bytes[1] > 15 {
            return None;
        }
        let count = bytes[1] as usize;
        if bytes.len() < 8 + 4 * count {
            return None;
        }
        let mut authority = [0u8; 8];
        authority[2..].copy_from_slice(&bytes[2..8]);
        let sub = (0..count)
            .map(|i| u32::from_le_bytes(bytes[8 + 4 * i..12 + 4 * i].try_into().expect("four bytes")))
            .collect();
        Some(Self { authority: u64::from_be_bytes(authority), sub })
    }

    /// The length of a binary SID with `count` sub-authorities.
    pub fn length(count: usize) -> usize {
        8 + 4 * count
    }

    /// The last sub-authority: an account's relative id.
    pub fn rid(&self) -> Option<u32> {
        self.sub.last().copied()
    }
}

impl std::fmt::Display for Sid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.authority < 1 << 32 {
            write!(f, "S-1-{}", self.authority)?;
        } else {
            write!(f, "S-1-0x{:012X}", self.authority)?;
        }
        for sub in &self.sub {
            write!(f, "-{sub}")?;
        }
        Ok(())
    }
}

/// A well-known SID's (domain, name, use).
/// A user's primary group: the domain's "None" group (RID 513) for a local
/// account (S-1-5-21-...), the user itself otherwise.
pub fn primary_group(user: &Sid) -> Sid {
    if user.authority == 5 && user.sub.first() == Some(&21) && user.sub.len() == 5 {
        let mut group = user.clone();
        group.sub[4] = 513;
        group
    } else {
        user.clone()
    }
}

pub fn well_known(sid: &Sid) -> Option<(&'static str, &'static str, u32)> {
    let text = sid.to_string();
    WELL_KNOWN.iter().find(|(s, ..)| *s == text).map(|&(_, domain, name, kind)| (domain, name, kind))
}

/// A well-known SID by name (`Administrators`, `BUILTIN\Users`, …).
pub fn well_known_named(name: &str) -> Option<(Sid, &'static str, &'static str, u32)> {
    let (domain, short) = match name.split_once('\\') {
        Some((domain, short)) => (Some(domain), short),
        None => (None, name),
    };
    WELL_KNOWN
        .iter()
        .find(|(_, d, n, _)| n.eq_ignore_ascii_case(short) && domain.is_none_or(|want| want.eq_ignore_ascii_case(d)))
        .map(|&(s, d, n, k)| (Sid::parse(s).expect("well-known SIDs parse"), d, n, k))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn an_app_containers_sid_is_its_names_hash() {
        // Windows' own: the Calculator's package family name.
        let calculator = app_container("Microsoft.WindowsCalculator_8wekyb3d8bbwe");
        assert_eq!(calculator.to_string(), "S-1-15-2-466767348-3739614953-2700836392-1801644223-4227750657-1087833535-2488631167");
        assert_eq!(app_container("microsoft.windowscalculator_8wekyb3d8bbwe"), calculator);
    }

    #[test]
    fn local_users_belong_to_the_none_group() {
        let user = Sid::parse("S-1-5-21-111-222-333-1001").unwrap();
        assert_eq!(primary_group(&user), Sid::parse("S-1-5-21-111-222-333-513").unwrap());
        let system = Sid::parse(LOCAL_SYSTEM).unwrap();
        assert_eq!(primary_group(&system), system);
    }

    #[test]
    fn sids_round_trip_through_text_and_bytes() {
        let sid = Sid::parse("S-1-5-21-1004336348-1177238915-682003330-1000").unwrap();
        assert_eq!(sid.authority, 5);
        assert_eq!(sid.sub, vec![21, 1004336348, 1177238915, 682003330, 1000]);
        assert_eq!(sid.rid(), Some(1000));
        assert_eq!(sid.to_string(), "S-1-5-21-1004336348-1177238915-682003330-1000");
        let bytes = sid.to_bytes();
        assert_eq!(bytes.len(), Sid::length(5));
        assert_eq!(&bytes[..8], &[1, 5, 0, 0, 0, 0, 0, 5]);
        assert_eq!(&bytes[8..12], &21u32.to_le_bytes());
        assert_eq!(Sid::from_bytes(&bytes).unwrap(), sid);
    }

    #[test]
    fn administrators_has_the_windows_layout() {
        let admins = Sid::parse(ADMINISTRATORS).unwrap();
        assert_eq!(admins.to_bytes(), vec![1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0]);
        assert_eq!(well_known(&admins), Some(("BUILTIN", "Administrators", 4)));
        assert_eq!(well_known_named("builtin\\administrators").unwrap().0, admins);
        assert_eq!(well_known_named("Everyone").unwrap().0.to_string(), EVERYONE);
        assert!(well_known_named("NT AUTHORITY\\Administrators").is_none());
    }

    #[test]
    fn bad_sids_are_refused() {
        for text in ["", "S-2-5", "X-1-5", "S-1-x", "S-1-5-abc", "S-1-281474976710656"] {
            assert!(Sid::parse(text).is_none(), "{text}");
        }
        assert!(Sid::from_bytes(&[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0]).is_none());
        assert!(Sid::from_bytes(&[2, 0, 0, 0, 0, 0, 0, 5]).is_none());
        assert_eq!(Sid::parse("S-1-0x0000000000AB-1").unwrap().authority, 0xAB);
    }
}
