//! The error type shared by the whole library.

use std::fmt;

#[derive(Debug)]
pub enum Error {
    /// Reading or writing a local file failed.
    Io(std::io::Error),
    /// A network request failed.
    Http(String),
    /// A network request failed, and where it stopped is known (#1698).
    Network {
        reason: crate::net_failure::Reason,
        url: String,
        detail: String,
    },
    /// Data from the source was not in the expected format.
    Format(String),
    /// A package, version or installer was not found.
    NotFound(String),
    /// A downloaded file did not have the expected SHA-256 hash.
    HashMismatch {
        what: String,
        expected: String,
        actual: String,
    },
    /// The command line was wrong.
    Usage(String),
    /// The user stopped the operation.
    Cancelled,
    /// An installer ran and ended with an exit code that means it failed.
    Installer { name: String, code: u32 },
    /// The user said no when asked for an administrator's rights.
    Declined,
    /// A program could not be started.
    Launch(String),
    /// What the App Center cannot do unattended (an installer without a
    /// silent switch, an installer type it cannot run).
    Unsupported(String),
    /// What the elevated helper would not trust: a plan that names more
    /// than packages, an installer that is not the one its manifest names.
    Untrusted(String),
    /// A file of the program being updated is in use (the program is
    /// running): nothing was changed.
    InUse(String),
    /// A downloaded program is made for a processor OTW on this computer
    /// cannot run (an ARM64 installer on x64); it was not started.
    OtherProcessor {
        program: String,
        made_for: String,
        on: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn format(msg: impl Into<String>) -> Error {
        Error::Format(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Http(e) => write!(f, "network error: {e}"),
            Error::Network { url, detail, .. } => write!(f, "network error: {url}: {detail}"),
            Error::Format(e) => write!(f, "bad data: {e}"),
            Error::NotFound(e) => write!(f, "{e}"),
            Error::HashMismatch {
                what,
                expected,
                actual,
            } => write!(
                f,
                "SHA-256 mismatch for {what}: expected {expected}, got {actual}"
            ),
            Error::Usage(e) => write!(f, "{e}"),
            Error::Cancelled => write!(f, "cancelled"),
            Error::Installer { name, code } => {
                write!(f, "the {name} installer failed (exit code {code})")
            }
            Error::Declined => write!(f, "permission to make changes was not given"),
            Error::Launch(e) => write!(f, "{e}"),
            Error::Unsupported(e) => write!(f, "{e}"),
            Error::Untrusted(e) => write!(f, "{e}"),
            Error::InUse(e) => write!(f, "{e} is in use; close the program and try again"),
            Error::OtherProcessor {
                program,
                made_for,
                on,
            } => write!(
                f,
                "{program} is made for {made_for} processors and cannot run on this {on} computer; it was not started"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    /// A copy, for reporting one failure for several things (an `io::Error`
    /// cannot be cloned: it becomes its message).
    pub fn duplicate(&self) -> Error {
        match self {
            Error::Io(e) => Error::Io(std::io::Error::new(e.kind(), e.to_string())),
            Error::Http(s) => Error::Http(s.clone()),
            Error::Network {
                reason,
                url,
                detail,
            } => Error::Network {
                reason: *reason,
                url: url.clone(),
                detail: detail.clone(),
            },
            Error::Format(s) => Error::Format(s.clone()),
            Error::NotFound(s) => Error::NotFound(s.clone()),
            Error::HashMismatch {
                what,
                expected,
                actual,
            } => Error::HashMismatch {
                what: what.clone(),
                expected: expected.clone(),
                actual: actual.clone(),
            },
            Error::Usage(s) => Error::Usage(s.clone()),
            Error::Cancelled => Error::Cancelled,
            Error::Installer { name, code } => Error::Installer {
                name: name.clone(),
                code: *code,
            },
            Error::Declined => Error::Declined,
            Error::Launch(s) => Error::Launch(s.clone()),
            Error::Unsupported(s) => Error::Unsupported(s.clone()),
            Error::Untrusted(s) => Error::Untrusted(s.clone()),
            Error::InUse(s) => Error::InUse(s.clone()),
            Error::OtherProcessor {
                program,
                made_for,
                on,
            } => Error::OtherProcessor {
                program: program.clone(),
                made_for: made_for.clone(),
                on: on.clone(),
            },
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}
