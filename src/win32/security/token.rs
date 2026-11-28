//! Access tokens: who a process runs as. Every process has one: the
//! user's SID and account type, and whether it runs elevated. Programs the
//! shell starts get the user's token unelevated, even an administrator's
//! (as with Windows' User Account Control); a child inherits its parent's.
//!
//! Without accounts (the Linux test runner on a drive nobody has logged
//! on to) a process runs with the *legacy* token: Windows 95 without user
//! profiles, elevated, its folders those of `C:\WINDOWS` and its
//! `HKEY_CURRENT_USER` `HKEY_USERS\.DEFAULT`, as OTW always had.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::{self, Sid};

/// The computer's name, the domain of its accounts.
pub const COMPUTER: &str = "OTW";

/// SE_GROUP_* attributes.
pub const GROUP_MANDATORY: u32 = 0x1;
pub const GROUP_ENABLED_BY_DEFAULT: u32 = 0x2;
pub const GROUP_ENABLED: u32 = 0x4;
pub const GROUP_OWNER: u32 = 0x8;
/// A group that only denies: the Administrators group of an
/// administrator who is not elevated (Windows filters it so).
pub const GROUP_USE_FOR_DENY_ONLY: u32 = 0x10;
pub const GROUP_INTEGRITY: u32 = 0x20;
pub const GROUP_INTEGRITY_ENABLED: u32 = 0x40;
const ON: u32 = GROUP_MANDATORY | GROUP_ENABLED_BY_DEFAULT | GROUP_ENABLED;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub sid: Sid,
    /// The account is an administrator.
    pub admin: bool,
    /// The profile folder (`C:\Users\<name>`); `None` for the legacy user,
    /// whose folders are Windows 95's.
    pub profile: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub user: Identity,
    pub elevated: bool,
    /// File and registry writes to protected places go to the user's
    /// virtual store (a 32-bit program, unelevated, with no manifest
    /// asking for an execution level; set when the program is loaded).
    pub virtualized: bool,
}

impl Default for Token {
    fn default() -> Self {
        Self::legacy()
    }
}

/// TOKEN_ELEVATION_TYPE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElevationType {
    /// No split token: a standard user (or nobody to split, the legacy user).
    Default = 1,
    /// An administrator, elevated.
    Full = 2,
    /// An administrator, not elevated (the Administrators group filtered).
    Limited = 3,
}

impl Token {
    /// The user of a drive without accounts.
    pub fn legacy() -> Self {
        Self {
            user: Identity {
                name: COMPUTER.into(),
                sid: Sid::new(5, &[21, 0, 0, 0, 500]),
                admin: true,
                profile: None,
            },
            elevated: true,
            virtualized: false,
        }
    }

    /// A logged-on user's token: unelevated unless asked.
    pub fn user(name: &str, sid: Sid, admin: bool, profile: &str, elevated: bool) -> Self {
        Self {
            user: Identity { name: name.into(), sid, admin, profile: Some(profile.into()) },
            elevated,
            virtualized: false,
        }
    }

    pub fn is_legacy(&self) -> bool {
        self.user.profile.is_none()
    }

    /// Whether the token counts as an administrator for access checks:
    /// an administrator, elevated.
    pub fn is_admin(&self) -> bool {
        self.user.admin && self.elevated
    }

    pub fn elevation_type(&self) -> ElevationType {
        match (self.is_legacy() || !self.user.admin, self.elevated) {
            (true, _) => ElevationType::Default,
            (false, true) => ElevationType::Full,
            (false, false) => ElevationType::Limited,
        }
    }

    /// The token's groups with their SE_GROUP_* attributes, as
    /// GetTokenInformation(TokenGroups) lists them.
    pub fn groups(&self) -> Vec<(Sid, u32)> {
        let parse = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
        let mut groups = vec![(parse(sid::EVERYONE), ON)];
        if self.user.admin {
            let attributes = if self.elevated { ON | GROUP_OWNER } else { GROUP_USE_FOR_DENY_ONLY };
            groups.push((parse(sid::ADMINISTRATORS), attributes));
        }
        groups.extend([
            (parse(sid::USERS), ON),
            (parse(sid::INTERACTIVE), ON),
            (parse(sid::AUTHENTICATED_USERS), ON),
            (self.integrity(), GROUP_INTEGRITY | GROUP_INTEGRITY_ENABLED),
        ]);
        groups
    }

    /// The integrity level: high when elevated, else medium.
    pub fn integrity(&self) -> Sid {
        Sid::parse(if self.elevated { sid::HIGH_INTEGRITY } else { sid::MEDIUM_INTEGRITY }).expect("well-known SIDs parse")
    }

    /// CheckTokenMembership: the user, or an enabled group (a deny-only
    /// group is not a membership).
    pub fn is_member(&self, sid: &Sid) -> bool {
        *sid == self.user.sid
            || self.groups().iter().any(|(group, attributes)| group == sid && attributes & GROUP_ENABLED != 0 && attributes & GROUP_INTEGRITY == 0)
    }

    /// The key `HKEY_CURRENT_USER` is, as a path under the registry root.
    pub fn hkcu(&self) -> Vec<String> {
        let user = if self.is_legacy() { ".DEFAULT".to_string() } else { self.user.sid.to_string() };
        vec!["HKEY_USERS".into(), user]
    }

    /// `COMPUTER\name`.
    pub fn sam_name(&self) -> String {
        format!("{COMPUTER}\\{}", self.user.name)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn admin(elevated: bool) -> Token {
        Token::user("Alice", Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
    }

    fn standard() -> Token {
        Token::user("Bob", Sid::parse("S-1-5-21-1-2-3-1001").unwrap(), false, "C:\\Users\\Bob", false)
    }

    #[test]
    fn an_unelevated_administrator_is_not_an_administrator() {
        let administrators = Sid::parse(sid::ADMINISTRATORS).unwrap();
        let limited = admin(false);
        assert!(!limited.is_admin());
        assert!(!limited.is_member(&administrators));
        assert_eq!(limited.elevation_type(), ElevationType::Limited);
        let (_, attributes) = limited.groups().into_iter().find(|(s, _)| *s == administrators).unwrap();
        assert_eq!(attributes, GROUP_USE_FOR_DENY_ONLY);
        assert_eq!(limited.integrity().to_string(), sid::MEDIUM_INTEGRITY);

        let full = admin(true);
        assert!(full.is_admin());
        assert!(full.is_member(&administrators));
        assert_eq!(full.elevation_type(), ElevationType::Full);
        assert_eq!(full.integrity().to_string(), sid::HIGH_INTEGRITY);
    }

    #[test]
    fn standard_users_have_no_administrators_group() {
        let bob = standard();
        let administrators = Sid::parse(sid::ADMINISTRATORS).unwrap();
        assert!(!bob.groups().iter().any(|(s, _)| *s == administrators));
        assert!(bob.is_member(&Sid::parse(sid::USERS).unwrap()));
        assert!(bob.is_member(&Sid::parse(sid::EVERYONE).unwrap()));
        assert!(bob.is_member(&bob.user.sid));
        assert!(!bob.is_member(&admin(false).user.sid));
        // The integrity label is not a group one is a member of.
        assert!(!bob.is_member(&bob.integrity()));
        assert_eq!(bob.elevation_type(), ElevationType::Default);
    }

    #[test]
    fn hkcu_is_the_users_own_key() {
        assert_eq!(standard().hkcu(), vec!["HKEY_USERS", "S-1-5-21-1-2-3-1001"]);
        assert_eq!(Token::legacy().hkcu(), vec!["HKEY_USERS", ".DEFAULT"]);
        assert_eq!(standard().sam_name(), "OTW\\Bob");
        let legacy = Token::legacy();
        assert!(legacy.is_legacy() && legacy.is_admin());
        assert_eq!(legacy.elevation_type(), ElevationType::Default);
    }
}
