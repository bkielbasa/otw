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
/// SE_GROUP_LOGON_ID: the logon session's SID.
pub const GROUP_LOGON_ID: u32 = 0xC000_0000;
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
    /// What a sandbox took away (none for the tokens users run with).
    pub limits: Limits,
    /// A logon session of its own: an elevation as another administrator
    /// whose password was typed (over the shoulder). Its token does not
    /// hold the logon SID of the session's interactive logon, which the
    /// session's named objects grant (#438); the logged-on user's own
    /// tokens, elevated or not, do.
    pub separate_logon: bool,
}

/// Integrity levels (the RIDs of their `S-1-16-…` labels).
pub const UNTRUSTED: u32 = 0;
pub const LOW: u32 = 0x1000;
pub const MEDIUM: u32 = 0x2000;
pub const HIGH: u32 = 0x3000;
pub const SYSTEM: u32 = 0x4000;

/// SECURITY_IMPERSONATION_LEVEL.
pub const SECURITY_IDENTIFICATION: u32 = 1;
pub const SECURITY_IMPERSONATION: u32 = 2;

/// What a sandbox (Chromium's, in Firefox) takes away from a token with
/// CreateRestrictedToken and SetTokenInformation, and what the access
/// checks then hold the token to:
/// - a lower integrity level: no writing up (objects are medium unless
///   labelled lower);
/// - restricting SIDs: access must also be granted to one of them (a
///   second check, as Windows makes);
/// - deny-only SIDs: they no longer grant anything;
/// - no privileges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// The integrity level's RID, when it was set; else high when
    /// elevated, medium otherwise.
    pub integrity: Option<u32>,
    /// The restricting SIDs (empty: not a restricted token).
    pub restricting: Vec<Sid>,
    /// SIDs that only deny (the user's own among them, perhaps).
    pub deny_only: Vec<Sid>,
    /// Privileges taken away (DISABLE_MAX_PRIVILEGE, or all removed).
    pub no_privileges: bool,
    /// SeChangeNotifyPrivilege (traversing folders) removed too: a
    /// lockdown token's.
    pub no_traverse: bool,
    /// An impersonation token's SECURITY_IMPERSONATION_LEVEL; `None` for
    /// a primary token.
    pub impersonation: Option<u32>,
    /// The default DACL set on it (an ACL as programs lay it out).
    pub default_dacl: Option<Vec<u8>>,
    /// An AppContainer's (lowbox) token: its package and capabilities.
    pub app_container: Option<AppContainer>,
}

/// What makes a token an AppContainer's (NtCreateLowBoxToken, or
/// CreateProcess with SECURITY_CAPABILITIES): access checks hold it to
/// what objects grant its package, one of its capabilities, or all
/// application packages, besides what they grant its user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppContainer {
    /// The package's SID (`S-1-15-2-…`).
    pub package: Sid,
    /// The capability SIDs it holds (`S-1-15-3-…`).
    pub capabilities: Vec<Sid>,
    /// A less privileged AppContainer (LPAC): not one of ALL APPLICATION
    /// PACKAGES, only of ALL RESTRICTED APPLICATION PACKAGES.
    pub lpac: bool,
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
            limits: Limits::default(),
            separate_logon: false,
        }
    }

    /// A logged-on user's token: unelevated unless asked.
    pub fn user(name: &str, sid: Sid, admin: bool, profile: &str, elevated: bool) -> Self {
        Self {
            user: Identity { name: name.into(), sid, admin, profile: Some(profile.into()) },
            elevated,
            virtualized: false,
            limits: Limits::default(),
            separate_logon: false,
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
            (self.logon_sid(), ON | GROUP_LOGON_ID),
        ]);
        for (group, attributes) in &mut groups {
            if self.limits.deny_only.contains(group) {
                *attributes = GROUP_USE_FOR_DENY_ONLY;
            }
        }
        groups.push((self.integrity(), GROUP_INTEGRITY | GROUP_INTEGRITY_ENABLED));
        groups
    }

    /// The SID of the token's logon session (`S-1-5-5-0-n`), one of its
    /// groups (SE_GROUP_LOGON_ID) and what TokenLogonSid gives: the
    /// session's interactive logon's for the logged-on user's tokens,
    /// elevated or not (`object_acl::logon_sid`), which the session's
    /// named objects grant (#438, #441); another for a logon of its own.
    pub fn logon_sid(&self) -> Sid {
        if self.separate_logon {
            Sid::new(5, &[5, 0, 0x0001_0439])
        } else {
            super::object_acl::logon_sid()
        }
    }

    /// The integrity level's RID: as set, or high when elevated, else
    /// medium.
    pub fn integrity_rid(&self) -> u32 {
        self.limits.integrity.unwrap_or(if self.elevated { HIGH } else { MEDIUM })
    }

    /// The integrity level, as its label SID.
    pub fn integrity(&self) -> Sid {
        Sid::new(16, &[self.integrity_rid()])
    }

    /// Whether the user's own SID only denies (a sandbox's lockdown).
    pub fn user_deny_only(&self) -> bool {
        self.limits.deny_only.contains(&self.user.sid)
    }

    /// A restricted token (CreateRestrictedToken with restricting SIDs).
    pub fn is_restricted(&self) -> bool {
        !self.limits.restricting.is_empty()
    }

    /// Whether a sandbox limited the token in a way access checks must
    /// look at.
    pub fn is_limited(&self) -> bool {
        self.is_restricted() || !self.limits.deny_only.is_empty() || self.integrity_rid() < MEDIUM || self.limits.app_container.is_some()
    }

    /// NtCreateLowBoxToken: the token as an AppContainer's, at low
    /// integrity (or lower, if it is already).
    pub fn lowbox(&self, app_container: AppContainer) -> Token {
        let mut new = self.clone();
        new.limits.app_container = Some(app_container);
        let _ = new.set_integrity(LOW);
        new
    }

    /// The SIDs that grant access: the user's and the enabled groups'
    /// (deny-only ones grant nothing).
    pub fn granting_sids(&self) -> Vec<Sid> {
        let mut sids = Vec::new();
        if !self.user_deny_only() {
            sids.push(self.user.sid.clone());
        }
        sids.extend(
            self.groups()
                .into_iter()
                .filter(|(_, attributes)| attributes & GROUP_ENABLED != 0 && attributes & GROUP_INTEGRITY == 0)
                .map(|(sid, _)| sid),
        );
        sids
    }

    /// Whether access an object grants to `granted` is this token's: one
    /// of its granting SIDs is there and, for a restricted token, one of
    /// its restricting SIDs too (Windows' second check).
    pub fn granted_by(&self, granted: &[Sid]) -> bool {
        self.user_granted_by(granted) && self.package_granted(granted)
    }

    /// The first passes of [`granted_by`](Self::granted_by): as the user
    /// and its groups, and as the restricting SIDs (a restricted token).
    pub fn user_granted_by(&self, granted: &[Sid]) -> bool {
        let normal = self.granting_sids().iter().any(|sid| granted.contains(sid));
        let restricted = !self.is_restricted() || self.limits.restricting.iter().any(|sid| granted.contains(sid));
        normal && restricted
    }

    /// An AppContainer's third check: the object grants its package, one
    /// of its capabilities, or the application packages it is one of.
    pub fn package_granted(&self, granted: &[Sid]) -> bool {
        let Some(app_container) = &self.limits.app_container else {
            return true;
        };
        let all = |text: &str| Sid::parse(text).is_some_and(|sid| granted.contains(&sid));
        granted.contains(&app_container.package)
            || app_container.capabilities.iter().any(|sid| granted.contains(sid))
            || all(sid::ALL_RESTRICTED_APP_PACKAGES)
            || (!app_container.lpac && all(sid::ALL_APP_PACKAGES))
    }

    /// CreateRestrictedToken: a new primary token with `deny_only` made
    /// deny-only (the user's SID or groups'; others are ignored),
    /// privileges taken when asked, and `restricting` added (a token that
    /// was restricted already keeps only the SIDs both lists name).
    pub fn restricted(&self, deny_only: &[Sid], no_privileges: bool, restricting: &[Sid]) -> Token {
        let mut new = self.clone();
        let known: Vec<Sid> = self.groups().into_iter().map(|(sid, _)| sid).collect();
        for sid in deny_only {
            if (*sid == self.user.sid || known.contains(sid)) && !new.limits.deny_only.contains(sid) {
                new.limits.deny_only.push(sid.clone());
            }
        }
        new.limits.no_privileges |= no_privileges;
        if !restricting.is_empty() {
            new.limits.restricting = if self.is_restricted() {
                self.limits.restricting.iter().filter(|sid| restricting.contains(sid)).cloned().collect()
            } else {
                let mut list: Vec<Sid> = Vec::new();
                for sid in restricting {
                    if !list.contains(sid) {
                        list.push(sid.clone());
                    }
                }
                list
            };
            if new.limits.restricting.is_empty() {
                // Nothing in common: no one (the NULL SID).
                new.limits.restricting.push(Sid::new(0, &[0]));
            }
        }
        new.limits.impersonation = None;
        new
    }

    /// SetTokenInformation(TokenIntegrityLevel): a token may be lowered,
    /// never raised above what it has.
    pub fn set_integrity(&mut self, rid: u32) -> bool {
        if rid > self.integrity_rid() {
            return false;
        }
        self.limits.integrity = Some(rid);
        true
    }

    /// CheckTokenMembership: the user, or an enabled group (a deny-only
    /// group is not a membership).
    pub fn is_member(&self, sid: &Sid) -> bool {
        (*sid == self.user.sid && !self.user_deny_only())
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
