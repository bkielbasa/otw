//! Users and their separation: accounts with password hashes, the
//! logged-on session, process tokens, per-user profiles, and the access
//! decisions the file layer and the registry enforce; DPAPI and the
//! Credential Manager over each user's own keys (`dpapi`, `credman`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod access;
pub mod app_container;
pub mod object_acl;
pub mod acl;
pub mod elevation;
pub mod handles;
pub mod kept;
/// The journal of their changes (#3047).
pub mod kept_log;
#[cfg(test)]
mod kept_log_tests;
/// When the changes go to the drive (#3047).
pub mod kept_writer;
#[cfg(test)]
mod kept_writer_tests;
pub mod lsa;
pub mod lsa_lookup;
pub mod netapi;
pub mod accounts;
pub mod api;
pub mod credman;
pub mod dpapi;
pub mod descriptor;
pub mod migrate;
pub mod private;
pub mod profile;
pub mod sha256;
pub mod sid;
pub mod store;
pub mod token;
/// The access of a token's handle (#2335).
pub mod tokaccess;

pub use access::{Decision, FileOp, RegOp};
pub use accounts::{Account, AccountError, AccountType, Accounts};
pub use sid::Sid;
pub use token::Token;
