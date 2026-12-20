//! Tests of registry transactions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::testing::{Calls, DATA, HKCU, NAME, OUT, VALUE, drive, user};

// ── Transactions ──

/// The process the transactions below are made in.
const PID: u32 = 0x77;

impl Calls {
    /// A registry function as process `PID` calls it.
    fn tx(&mut self, name: &str, args: &[u32]) -> u32 {
        call_transacted(&mut self.memory, &self.token, PID, name, false, args)
    }
    /// RegCreateKeyTransacted(root, path, ..., transaction).
    fn create_in(&mut self, transaction: u32, root: u32, path: &str) -> Result<u32, u32> {
        self.put(NAME, path);
        let status = self.tx("RegCreateKeyTransacted", &[root, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0, transaction, 0]);
        if status == SUCCESS { Ok(self.memory.read_u32(OUT).unwrap()) } else { Err(status) }
    }
    fn set_in(&mut self, key: u32, value: &str, data: &str) -> u32 {
        self.put(VALUE, value);
        self.put(DATA, data);
        self.tx("RegSetValueEx", &[key, VALUE, 0, REG_SZ, DATA, data.len() as u32 + 1])
    }
    fn get_in(&mut self, key: u32, value: &str) -> Option<String> {
        self.put(VALUE, value);
        let _ = self.memory.write_u32(0x20, 0x80);
        let status = self.tx("RegQueryValueEx", &[key, VALUE, 0, 0, 0x400, 0x20]);
        (status == SUCCESS).then(|| String::from_utf8_lossy(&read_cstr(&mut self.memory, 0x400)).into_owned())
    }
}

fn string(path: &str, value: &str) -> Option<String> {
    query(path, value).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
}

const USER_CHOICE: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice";

#[test]
fn what_a_transaction_writes_appears_when_it_commits() {
    // Firefox: CreateTransaction, RegCreateKeyTransactedW(UserChoice),
    // RegSetValueExW (ProgId, Hash), CommitTransaction.
    let root = drive("txn-commit");
    let mut firefox = Calls::new(user(1000, false));
    let transaction = 0x900;
    create_transaction(PID, transaction);
    let key = firefox.create_in(transaction, HKCU, "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice").unwrap();
    assert_eq!(firefox.set_in(key, "ProgId", "FirefoxURL-308046B0AF4A39CB"), SUCCESS);
    assert_eq!(firefox.set_in(key, "Hash", "abc="), SUCCESS);
    // The transaction sees its own writes; nobody else does yet.
    assert_eq!(firefox.get_in(key, "ProgId").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
    assert!(!key_exists(USER_CHOICE));
    assert_eq!(commit_transaction(PID, transaction), Ok(()));
    assert_eq!(string(USER_CHOICE, "ProgId").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
    assert_eq!(string(USER_CHOICE, "Hash").as_deref(), Some("abc="));
    // Its keys can only be closed now.
    assert_eq!(firefox.set_in(key, "Hash", "x"), TRANSACTION_NOT_ACTIVE);
    assert_eq!(commit_transaction(PID, transaction), Err(TRANSACTION_NOT_ACTIVE));
    assert_eq!(firefox.tx("RegCloseKey", &[key]), SUCCESS);
    transaction_closed(PID, transaction);
    assert_eq!(commit_transaction(PID, transaction), Err(BAD_HANDLE));
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_transaction_rolled_back_or_closed_leaves_nothing() {
    let root = drive("txn-rollback");
    let mut app = Calls::new(user(1000, false));
    for close in [false, true] {
        let transaction = 0x904;
        create_transaction(PID, transaction);
        let key = app.create_in(transaction, HKCU, "Software\\Undone").unwrap();
        assert_eq!(app.set_in(key, "A", "1"), SUCCESS);
        if close {
            // Closing a transaction not committed rolls it back.
            transaction_closed(PID, transaction);
        } else {
            assert_eq!(rollback_transaction(PID, transaction), Ok(()));
            assert_eq!(rollback_transaction(PID, transaction), Err(TRANSACTION_NOT_ACTIVE));
            transaction_closed(PID, transaction);
        }
        assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Undone"));
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_commit_keeps_what_others_changed_meanwhile() {
    let root = drive("txn-merge");
    let mut app = Calls::new(user(1000, false));
    let plain = app.create(HKCU, "Software\\App").unwrap();
    assert_eq!(app.set(plain, "Kept", "old"), SUCCESS);
    assert_eq!(app.set(plain, "Gone", "x"), SUCCESS);
    let transaction = 0x908;
    create_transaction(PID, transaction);
    let key = app.create_in(transaction, HKCU, "Software\\App").unwrap();
    // Keys opened under a transacted key are in the transaction too.
    app.put(NAME, "Sub");
    assert_eq!(app.tx("RegCreateKeyEx", &[key, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0]), SUCCESS);
    let sub = app.memory.read_u32(OUT).unwrap();
    assert_eq!(app.set_in(sub, "New", "1"), SUCCESS);
    app.put(VALUE, "Gone");
    assert_eq!(app.tx("RegDeleteValue", &[key, VALUE]), SUCCESS);
    // Meanwhile, outside the transaction.
    assert_eq!(app.set(plain, "Kept", "changed"), SUCCESS);
    assert_eq!(app.set(plain, "Other", "y"), SUCCESS);
    assert_eq!(app.get(plain, "Gone").as_deref(), Some("x"));
    // The transaction does not see that.
    assert_eq!(app.get_in(key, "Kept").as_deref(), Some("old"));
    assert_eq!(commit_transaction(PID, transaction), Ok(()));
    let path = "HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\App";
    assert_eq!(string(path, "Kept").as_deref(), Some("changed"));
    assert_eq!(string(path, "Other").as_deref(), Some("y"));
    assert_eq!(string(path, "Gone"), None);
    assert_eq!(string(&format!("{path}\\Sub"), "New").as_deref(), Some("1"));
    transaction_closed(PID, transaction);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn keys_deleted_in_a_transaction_go_when_it_commits() {
    let root = drive("txn-delete");
    let mut app = Calls::new(user(1000, false));
    app.create(HKCU, "Software\\Old\\Child").unwrap();
    let transaction = 0x90C;
    create_transaction(PID, transaction);
    app.put(NAME, "Software\\Old\\Child");
    assert_eq!(app.tx("RegDeleteKeyTransacted", &[HKCU, NAME, 0, 0, transaction, 0]), SUCCESS);
    assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old\\Child"));
    assert_eq!(commit_transaction(PID, transaction), Ok(()));
    assert!(!key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old\\Child"));
    assert!(key_exists("HKEY_USERS\\S-1-5-21-1-2-3-1000\\Software\\Old"));
    transaction_closed(PID, transaction);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_transaction_that_is_not_there_is_a_bad_handle() {
    let root = drive("txn-bad");
    let mut app = Calls::new(user(1000, false));
    assert_eq!(app.create_in(0x1234, HKCU, "Software\\X"), Err(BAD_HANDLE));
    app.put(NAME, "Software");
    assert_eq!(app.tx("RegOpenKeyTransacted", &[HKCU, NAME, 0, 1, OUT, 0x1234, 0]), BAD_HANDLE);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_transacted_functions_have_their_arguments_counted() {
    assert_eq!(arg_count("RegCreateKeyTransactedW"), Some(11));
    assert_eq!(arg_count("RegOpenKeyTransactedW"), Some(7));
    assert_eq!(arg_count("RegDeleteKeyTransactedW"), Some(6));
    let import = |name: &str| crate::kernel::pe::ImportName::ByName(name.into());
    for name in ["CreateTransaction", "CommitTransaction", "RollbackTransaction"] {
        assert!(crate::win32::has_implementation("ktmw32.dll", &import(name)), "{name}");
    }
    assert!(crate::win32::has_implementation("ADVAPI32.dll", &import("RegCreateKeyTransactedW")));
}
