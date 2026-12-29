//! OTW's network redirector (#479): an SMB2/3 client, so that
//! `\\server\share\...` paths and drive letters mapped to shares work in
//! the file functions (`win32::netfs`), the WNet functions (MPR.DLL:
//! WNetAddConnection2, WNetCancelConnection2, WNetGetConnection) and
//! CMD's `pushd \\server\share` and `net use`.
//!
//! - [`proto`]: SMB2's messages ([MS-SMB2] 2.2) and their framing;
//! - [`signing`]: HMAC-SHA256 (2.0.2, 2.1) and AES-CMAC (3.0, 3.0.2)
//!   signatures, the SP800-108 key derivation;
//! - [`client`]: a connection: dialect, NTLM logon in SPNEGO (the same
//!   NTLM WinHTTP uses, `inet::ntlm`), the requests;
//! - [`redirector`]: the connections a machine has, the drive letters
//!   mapped, and what the file functions ask of them (`netfs::Redirector`);
//! - [`wnet`]: MPR's functions.
//!
//! What Windows does was measured on Windows Server 2025 sharing a
//! folder to itself (`scripts/windows-oracle/smb479.c`, `smb479.py`, run
//! 50527619026): its server requires signing (SecurityMode 3) even where
//! its configuration says it does not, so a client that cannot sign
//! reaches no share of it. The exchange recorded there is
//! `testdata/smb479-windows.txt`.
//!
//! Not done: SMB 3.1.1 (pre-authentication integrity, negotiate
//! contexts), encryption, Kerberos, DFS referrals, opportunistic locks
//! and leases, anonymous logons, multi-credit transfers (a READ or WRITE
//! moves 64 KiB at most).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod client;
pub mod proto;
pub mod redirector;
pub mod signing;
pub mod wnet;
pub mod wnet_enum;
pub mod wnet_names;

#[cfg(test)]
pub mod testserver;

#[cfg(test)]
mod tests;

use crate::win32::netfs::errors;
use proto::status;

/// The Win32 error for a server's NTSTATUS, as Windows' file functions
/// give them for a share (measured where the probe saw them).
pub fn win32_error(code: u32) -> u32 {
    match code {
        status::SUCCESS => 0,
        status::OBJECT_NAME_NOT_FOUND | status::NO_SUCH_FILE => errors::FILE_NOT_FOUND,
        status::OBJECT_PATH_NOT_FOUND => errors::PATH_NOT_FOUND,
        status::ACCESS_DENIED | status::FILE_IS_A_DIRECTORY | status::CANNOT_DELETE | status::DELETE_PENDING => errors::ACCESS_DENIED,
        status::OBJECT_NAME_COLLISION => errors::ALREADY_EXISTS,
        status::DIRECTORY_NOT_EMPTY => 145,
        status::NOT_A_DIRECTORY => 267,
        status::SHARING_VIOLATION => 32,
        status::OBJECT_NAME_INVALID => 123,
        status::BAD_NETWORK_NAME => errors::BAD_NET_NAME,
        status::BAD_NETWORK_PATH => errors::BAD_NETPATH,
        status::LOGON_FAILURE => errors::LOGON_FAILURE,
        status::ACCOUNT_RESTRICTION => 1327,
        status::PASSWORD_EXPIRED => 1330,
        status::ACCOUNT_DISABLED => 1331,
        status::DISK_FULL => 112,
        status::MEDIA_WRITE_PROTECTED => 19,
        status::NOT_SUPPORTED => errors::NOT_SUPPORTED,
        status::INVALID_PARAMETER => errors::INVALID_PARAMETER,
        // ERROR_NETNAME_DELETED.
        status::NETWORK_NAME_DELETED | status::USER_SESSION_DELETED => 64,
        _ => errors::UNEXP_NET_ERR,
    }
}

/// The Win32 error for a client error.
pub fn error_code(error: client::Error) -> u32 {
    match error {
        client::Error::Status(code) => win32_error(code),
        // The server could not be reached, or went away.
        client::Error::Wire(_) => errors::BAD_NETPATH,
        client::Error::Protocol => errors::UNEXP_NET_ERR,
    }
}
