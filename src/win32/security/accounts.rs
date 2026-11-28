//! User accounts: names, ids, Administrator or Standard, and salted,
//! iterated password hashes (PBKDF2-HMAC-SHA256). The pure rules live
//! here (creating, verifying, renaming, deleting; the last administrator
//! stays one); [`super::store`] keeps them on drive C: where only the
//! kernel can reach them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sha256;
use super::sid::Sid;

/// PBKDF2 rounds for new passwords. Each costs two SHA-256 blocks; this
/// keeps a log-in well under a second on the kernel while making each
/// guess at a stolen hash cost the same.
pub const ITERATIONS: u32 = 60_000;
/// The longest account name (as Windows allows).
pub const MAX_NAME: usize = 20;
const SALT_LEN: usize = 16;
/// The first account's relative id (Windows starts user accounts at 1000).
const FIRST_RID: u32 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountType {
    Administrator,
    Standard,
}

impl AccountType {
    fn tag(self) -> &'static str {
        match self {
            Self::Administrator => "administrator",
            Self::Standard => "standard",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "administrator" => Some(Self::Administrator),
            "standard" => Some(Self::Standard),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PasswordHash {
    pub iterations: u32,
    pub salt: Vec<u8>,
    pub hash: Vec<u8>,
}

impl PasswordHash {
    pub fn new(password: &str, salt: &[u8], iterations: u32) -> Self {
        Self { iterations, salt: salt.to_vec(), hash: sha256::pbkdf2(password.as_bytes(), salt, iterations, 32) }
    }

    pub fn matches(&self, password: &str) -> bool {
        sha256::equal(&sha256::pbkdf2(password.as_bytes(), &self.salt, self.iterations, self.hash.len()), &self.hash)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub rid: u32,
    pub kind: AccountType,
    pub password: PasswordHash,
    /// The profile folder's name under `C:\Users` (the name the account
    /// was created with: renaming an account keeps its folder, as on
    /// Windows).
    pub profile: String,
    /// The password is empty (kept so the shell can say so without
    /// trying it).
    pub empty_password: bool,
}

impl Account {
    pub fn is_admin(&self) -> bool {
        self.kind == AccountType::Administrator
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountError {
    InvalidName(String),
    Exists,
    NotFound,
    /// The only administrator cannot be deleted or made a standard user.
    LastAdministrator,
    Corrupt(String),
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidName(why) => f.write_str(why),
            Self::Exists => f.write_str("An account with that name already exists."),
            Self::NotFound => f.write_str("There is no such account."),
            Self::LastAdministrator => f.write_str("This is the only administrator account. Make another account an administrator first."),
            Self::Corrupt(why) => write!(f, "The account store is damaged: {why}"),
        }
    }
}

/// Names that are folders of their own under `C:\Users`.
const RESERVED: &[&str] = &["Public", "Default", "Default User", "All Users", "SYSTEM", "Administrators", "Users", "Everyone"];

/// Check an account name the way Windows does: 1 to 20 characters, none
/// of `"/\[]:;|=,+*?<>@`, not only dots and spaces, not a reserved name.
pub fn validate_name(name: &str) -> Result<String, AccountError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AccountError::InvalidName("Type a user name.".into()));
    }
    if name.chars().count() > MAX_NAME {
        return Err(AccountError::InvalidName(format!("A user name can have at most {MAX_NAME} characters.")));
    }
    if let Some(bad) = name.chars().find(|c| "\"/\\[]:;|=,+*?<>@".contains(*c) || c.is_control()) {
        return Err(AccountError::InvalidName(format!("A user name cannot contain {}.", if bad.is_control() { "control characters".to_string() } else { format!("'{bad}'") })));
    }
    if name.chars().all(|c| c == '.' || c == ' ') || name.ends_with('.') {
        return Err(AccountError::InvalidName("A user name cannot end with a period.".into()));
    }
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(name)) {
        return Err(AccountError::InvalidName(format!("'{name}' is reserved; choose another name.")));
    }
    Ok(name.to_string())
}

/// The accounts of this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accounts {
    /// The computer's own part of every account SID
    /// (`S-1-5-21-a-b-c-<rid>`), random per installation.
    pub machine: [u32; 3],
    next_rid: u32,
    accounts: Vec<Account>,
    /// PBKDF2 rounds for passwords set from now on.
    pub iterations: u32,
}

impl Accounts {
    pub fn new(machine: [u32; 3]) -> Self {
        Self { machine, next_rid: FIRST_RID, accounts: Vec::new(), iterations: ITERATIONS }
    }

    pub fn is_empty(&self) -> bool {
        self.accounts.is_empty()
    }

    pub fn list(&self) -> &[Account] {
        &self.accounts
    }

    pub fn find(&self, name: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.name.eq_ignore_ascii_case(name.trim()))
    }

    pub fn by_rid(&self, rid: u32) -> Option<&Account> {
        self.accounts.iter().find(|a| a.rid == rid)
    }

    pub fn sid(&self, account: &Account) -> Sid {
        Sid::new(5, &[21, self.machine[0], self.machine[1], self.machine[2], account.rid])
    }

    /// The account a SID names, if it is one of this computer's.
    pub fn by_sid(&self, sid: &Sid) -> Option<&Account> {
        let ours = sid.authority == 5 && sid.sub.len() == 5 && sid.sub[0] == 21 && sid.sub[1..4] == self.machine;
        ours.then(|| self.by_rid(sid.sub[4])).flatten()
    }

    fn administrators(&self) -> usize {
        self.accounts.iter().filter(|a| a.is_admin()).count()
    }

    /// Make an account. The first one is always an administrator. `salt`
    /// should be fresh random bytes.
    pub fn create(&mut self, name: &str, password: &str, kind: AccountType, salt: &[u8]) -> Result<&Account, AccountError> {
        let name = validate_name(name)?;
        if self.find(&name).is_some() {
            return Err(AccountError::Exists);
        }
        let kind = if self.accounts.is_empty() { AccountType::Administrator } else { kind };
        // A folder name no other account's profile has.
        let mut profile = name.clone();
        let mut n = 1;
        while self.accounts.iter().any(|a| a.profile.eq_ignore_ascii_case(&profile)) {
            n += 1;
            profile = format!("{name}.{n}");
        }
        let rid = self.next_rid;
        self.next_rid += 1;
        self.accounts.push(Account {
            name,
            rid,
            kind,
            password: PasswordHash::new(password, &salt[..salt.len().min(SALT_LEN)], self.iterations),
            profile,
            empty_password: password.is_empty(),
        });
        Ok(self.accounts.last().expect("just added"))
    }

    /// The account, if `password` is its password.
    pub fn verify(&self, name: &str, password: &str) -> Option<&Account> {
        self.find(name).filter(|a| a.password.matches(password))
    }

    pub fn rename(&mut self, name: &str, new_name: &str) -> Result<(), AccountError> {
        let new_name = validate_name(new_name)?;
        let index = self.index(name)?;
        if self.find(&new_name).is_some_and(|other| other.rid != self.accounts[index].rid) {
            return Err(AccountError::Exists);
        }
        self.accounts[index].name = new_name;
        Ok(())
    }

    pub fn set_password(&mut self, name: &str, password: &str, salt: &[u8]) -> Result<(), AccountError> {
        let index = self.index(name)?;
        let account = &mut self.accounts[index];
        account.password = PasswordHash::new(password, &salt[..salt.len().min(SALT_LEN)], self.iterations);
        account.empty_password = password.is_empty();
        Ok(())
    }

    pub fn set_type(&mut self, name: &str, kind: AccountType) -> Result<(), AccountError> {
        let index = self.index(name)?;
        if kind == AccountType::Standard && self.accounts[index].is_admin() && self.administrators() == 1 {
            return Err(AccountError::LastAdministrator);
        }
        self.accounts[index].kind = kind;
        Ok(())
    }

    pub fn delete(&mut self, name: &str) -> Result<Account, AccountError> {
        let index = self.index(name)?;
        if self.accounts[index].is_admin() && self.administrators() == 1 {
            return Err(AccountError::LastAdministrator);
        }
        Ok(self.accounts.remove(index))
    }

    fn index(&self, name: &str) -> Result<usize, AccountError> {
        self.accounts.iter().position(|a| a.name.eq_ignore_ascii_case(name.trim())).ok_or(AccountError::NotFound)
    }

    /// The store's text: a header, the machine id, then one account per
    /// line, fields separated by tabs (names cannot hold tabs).
    pub fn serialize(&self) -> String {
        let mut out = format!("OTW-SAM 1\nmachine\t{}\t{}\t{}\nnext\t{}\n", self.machine[0], self.machine[1], self.machine[2], self.next_rid);
        for a in &self.accounts {
            out.push_str(&format!(
                "user\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                a.rid,
                a.kind.tag(),
                a.password.iterations,
                sha256::hex(&a.password.salt),
                sha256::hex(&a.password.hash),
                u8::from(a.empty_password),
                a.profile,
                a.name
            ));
        }
        out
    }

    pub fn parse(text: &str) -> Result<Self, AccountError> {
        let corrupt = |why: &str| AccountError::Corrupt(why.to_string());
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some("OTW-SAM 1") {
            return Err(corrupt("unknown format"));
        }
        let mut accounts = Self::new([0; 3]);
        let mut machine = None;
        for line in lines.filter(|l| !l.trim().is_empty()) {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                ["machine", a, b, c] => {
                    machine = Some([a, b, c].map(|v| v.parse::<u32>()));
                }
                ["next", rid] => accounts.next_rid = rid.parse().map_err(|_| corrupt("bad next id"))?,
                ["user", rid, kind, iterations, salt, hash, empty, profile, name] => {
                    let account = Account {
                        name: name.to_string(),
                        rid: rid.parse().map_err(|_| corrupt("bad account id"))?,
                        kind: AccountType::from_tag(kind).ok_or_else(|| corrupt("bad account type"))?,
                        password: PasswordHash {
                            iterations: iterations.parse().map_err(|_| corrupt("bad iteration count"))?,
                            salt: sha256::unhex(salt).ok_or_else(|| corrupt("bad salt"))?,
                            hash: sha256::unhex(hash).ok_or_else(|| corrupt("bad hash"))?,
                        },
                        profile: profile.to_string(),
                        empty_password: *empty == "1",
                    };
                    accounts.next_rid = accounts.next_rid.max(account.rid + 1);
                    accounts.accounts.push(account);
                }
                _ => return Err(corrupt("unknown line")),
            }
        }
        match machine {
            Some([Ok(a), Ok(b), Ok(c)]) => accounts.machine = [a, b, c],
            _ => return Err(corrupt("no machine id")),
        }
        Ok(accounts)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn store() -> Accounts {
        let mut accounts = Accounts::new([11, 22, 33]);
        // Few rounds: the tests are about the rules, not the cost.
        accounts.iterations = 3;
        accounts
    }

    #[test]
    fn the_first_account_is_an_administrator() {
        let mut accounts = store();
        assert!(accounts.is_empty());
        let first = accounts.create("Alice", "secret", AccountType::Standard, b"salt-one").unwrap();
        assert_eq!(first.kind, AccountType::Administrator);
        assert_eq!(first.rid, 1000);
        let second = accounts.create("Bob", "", AccountType::Standard, b"salt-two").unwrap();
        assert_eq!(second.kind, AccountType::Standard);
        assert!(second.empty_password);
        assert_eq!(accounts.sid(accounts.find("bob").unwrap()).to_string(), "S-1-5-21-11-22-33-1001");
        assert_eq!(accounts.list().len(), 2);
    }

    #[test]
    fn passwords_are_salted_hashes_that_verify() {
        let mut accounts = store();
        accounts.create("Alice", "secret", AccountType::Administrator, b"0123456789abcdef").unwrap();
        accounts.create("Bob", "secret", AccountType::Standard, b"fedcba9876543210").unwrap();
        assert!(accounts.verify("alice", "secret").is_some());
        assert!(accounts.verify("Alice", "Secret").is_none());
        assert!(accounts.verify("Carol", "secret").is_none());
        let (a, b) = (&accounts.find("Alice").unwrap().password, &accounts.find("Bob").unwrap().password);
        // The same password, different salts: different hashes; no
        // password text is kept.
        assert_ne!(a.hash, b.hash);
        assert!(!accounts.serialize().contains("secret"));
        // An empty password verifies only as empty.
        accounts.create("Guest", "", AccountType::Standard, b"salt").unwrap();
        assert!(accounts.verify("Guest", "").is_some());
        assert!(accounts.verify("Guest", " ").is_none());
    }

    #[test]
    fn names_are_checked_like_windows() {
        assert_eq!(validate_name("  Alice  ").unwrap(), "Alice");
        for bad in ["", "   ", "a/b", "a\\b", "a:b", "x*", "who?", "<me>", "a@b", "tab\there", "ends.", "...", "Public", "all users", "abcdefghijklmnopqrstu"] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
        let mut accounts = store();
        accounts.create("Alice", "", AccountType::Administrator, b"s").unwrap();
        assert_eq!(accounts.create("ALICE", "", AccountType::Standard, b"s"), Err(AccountError::Exists));
    }

    #[test]
    fn renaming_keeps_the_id_and_the_profile_folder() {
        let mut accounts = store();
        accounts.create("Alice", "pw", AccountType::Administrator, b"s").unwrap();
        accounts.create("Bob", "", AccountType::Standard, b"s").unwrap();
        accounts.rename("alice", "Alicia").unwrap();
        let alicia = accounts.find("Alicia").unwrap();
        assert_eq!((alicia.rid, alicia.profile.as_str()), (1000, "Alice"));
        assert!(accounts.verify("Alicia", "pw").is_some());
        assert_eq!(accounts.rename("Alicia", "bob"), Err(AccountError::Exists));
        // A case change of one's own name is fine.
        accounts.rename("Alicia", "ALICIA").unwrap();
        assert_eq!(accounts.rename("Nobody", "X"), Err(AccountError::NotFound));
        // A new account whose name is an old profile folder's gets another folder.
        accounts.create("Alice", "", AccountType::Standard, b"s").unwrap();
        assert_eq!(accounts.find("Alice").unwrap().profile, "Alice.2");
    }

    #[test]
    fn the_last_administrator_cannot_be_deleted_or_demoted() {
        let mut accounts = store();
        accounts.create("Alice", "", AccountType::Administrator, b"s").unwrap();
        accounts.create("Bob", "", AccountType::Standard, b"s").unwrap();
        assert_eq!(accounts.delete("Alice"), Err(AccountError::LastAdministrator));
        assert_eq!(accounts.set_type("Alice", AccountType::Standard), Err(AccountError::LastAdministrator));
        accounts.set_type("Bob", AccountType::Administrator).unwrap();
        accounts.set_type("Alice", AccountType::Standard).unwrap();
        assert_eq!(accounts.delete("Bob"), Err(AccountError::LastAdministrator));
        assert_eq!(accounts.delete("Alice").unwrap().name, "Alice");
        assert_eq!(accounts.delete("Alice"), Err(AccountError::NotFound));
        // Ids are not reused.
        assert_eq!(accounts.create("Carol", "", AccountType::Standard, b"s").unwrap().rid, 1002);
    }

    #[test]
    fn passwords_can_be_changed() {
        let mut accounts = store();
        accounts.create("Alice", "old", AccountType::Administrator, b"s").unwrap();
        accounts.set_password("Alice", "new", b"t").unwrap();
        assert!(accounts.verify("Alice", "old").is_none());
        assert!(accounts.verify("Alice", "new").is_some());
        assert!(!accounts.find("Alice").unwrap().empty_password);
    }

    #[test]
    fn the_store_round_trips_and_rejects_damage() {
        let mut accounts = store();
        accounts.create("Alice Smith", "pw", AccountType::Administrator, b"salt").unwrap();
        accounts.create("Bob", "", AccountType::Standard, b"salt2").unwrap();
        accounts.delete("Bob").unwrap();
        let text = accounts.serialize();
        let back = Accounts::parse(&text).unwrap();
        assert_eq!(back.list(), accounts.list());
        assert_eq!(back.machine, [11, 22, 33]);
        assert!(back.verify("alice smith", "pw").is_some());
        let mut again = back.clone();
        assert_eq!(again.create("Carol", "", AccountType::Standard, b"s").unwrap().rid, 1002);
        let sid = again.sid(again.find("Carol").unwrap());
        assert_eq!(again.by_sid(&sid).unwrap().name, "Carol");
        assert!(again.by_sid(&Sid::parse("S-1-5-21-1-2-3-1002").unwrap()).is_none());
        for bad in ["", "OTW-SAM 2\n", "OTW-SAM 1\nnext\t5\n", "OTW-SAM 1\nmachine\t1\t2\t3\nuser\tx\n"] {
            assert!(Accounts::parse(bad).is_err(), "{bad:?}");
        }
    }
}
