//! Users and their separation: accounts with password hashes, the
//! logged-on session, process tokens, per-user profiles, and the access
//! decisions the file layer and the registry enforce.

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
pub mod accounts;
pub mod api;
pub mod descriptor;
pub mod migrate;
pub mod private;
pub mod profile;
pub mod sha256;
pub mod sid;
pub mod store;
pub mod token;

pub use access::{Decision, FileOp, RegOp};
pub use accounts::{Account, AccountError, AccountType, Accounts};
pub use sid::Sid;
pub use token::Token;
