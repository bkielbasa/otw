//! OTW's WinINet client (#75): HTTP and HTTPS requests for the programs
//! that make them through WININET.dll — installers that send a ping or
//! download their payload (Firefox's installer and its stub installer),
//! updaters.
//!
//! - [`url`]: URLs taken apart (`InternetCrackUrl`) and redirects joined;
//! - [`http`]: headers, the request, the response's head and its body's
//!   framing;
//! - [`tls`]: TLS (rustls, without std) over a connection;
//! - [`client`]: connections (directly, or through the user's proxy: a
//!   request line with the whole URL for http, a CONNECT tunnel for
//!   https), the exchange of a request for a response, redirects, and
//!   the body as it is read;
//! - [`autoproxy`]: proxy auto-config scripts fetched, kept and run
//!   (`win32::pac`) for WinHTTP and for sessions with the user's settings;
//! - [`challenges`], [`handshake`], [`ntlm`], [`digest`]: a 401's and a
//!   407's challenges answered (Basic, Digest, NTLM, Negotiate as NTLM;
//!   #641, #651), for WinHTTP and WinINet alike;
//! - [`websocket`]: WebSocket frames over an upgraded connection
//!   (WinHTTP's, #640);
//! - [`handles`]: the program's HINTERNETs (sessions, connections,
//!   requests); the API itself is `nt6::inet`.
//!
//! The network is OTW's (`platform::net`: the host's sockets under
//! Linux, the kernel's TCP/IP on bare metal), names are resolved as
//! WinSock resolves them (`netcfg::resolver`), and the firewall's rules
//! for the program apply. A call that waits for the network does so
//! without the process's lock (`slow::blocking`), so the program's other
//! threads go on.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod autoproxy;
pub mod challenges;
pub mod client;
pub mod digest;
pub mod doh;
pub mod handshake;
pub mod handles;
pub mod http;
pub mod ntlm;
pub mod spnego;
pub mod tls;
pub mod url;
pub mod websocket;

/// WinINet's error codes.
pub mod errors {
    pub const TIMEOUT: u32 = 12002;
    pub const INTERNAL_ERROR: u32 = 12004;
    pub const INVALID_URL: u32 = 12005;
    pub const UNRECOGNIZED_SCHEME: u32 = 12006;
    pub const NAME_NOT_RESOLVED: u32 = 12007;
    pub const INVALID_OPTION: u32 = 12009;
    pub const BAD_OPTION_LENGTH: u32 = 12010;
    pub const OPTION_NOT_SETTABLE: u32 = 12011;
    pub const OPERATION_CANCELLED: u32 = 12017;
    pub const INCORRECT_HANDLE_TYPE: u32 = 12018;
    pub const INCORRECT_HANDLE_STATE: u32 = 12019;
    pub const CANNOT_CONNECT: u32 = 12029;
    pub const CONNECTION_ABORTED: u32 = 12030;
    pub const CONNECTION_RESET: u32 = 12031;
    pub const SEC_CERT_DATE_INVALID: u32 = 12037;
    pub const SEC_CERT_CN_INVALID: u32 = 12038;
    pub const INVALID_CA: u32 = 12045;
    pub const HEADER_NOT_FOUND: u32 = 12150;
    pub const INVALID_SERVER_RESPONSE: u32 = 12152;
    pub const HEADER_ALREADY_EXISTS: u32 = 12155;
    pub const REDIRECT_FAILED: u32 = 12156;
    pub const SECURITY_CHANNEL_ERROR: u32 = 12157;
    pub const SEC_INVALID_CERT: u32 = 12169;
    pub const SEC_CERT_REVOKED: u32 = 12170;
}

/// A byte stream to a server: a TCP connection, or TLS over one.
/// Failures are WinINet error codes.
pub trait Wire: Send {
    fn send(&mut self, data: &[u8]) -> Result<(), u32>;
    /// Bytes received; 0 at the end of the stream.
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32>;
    fn set_timeout(&mut self, timeout: Option<core::time::Duration>);
    /// The server's certificate (DER) when this is TLS to it: NTLM's
    /// channel bindings (#1024).
    fn server_certificate(&self) -> Option<Vec<u8>> {
        None
    }
}

impl Wire for Box<dyn Wire> {
    fn send(&mut self, data: &[u8]) -> Result<(), u32> {
        (**self).send(data)
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32> {
        (**self).receive(buffer)
    }

    fn set_timeout(&mut self, timeout: Option<core::time::Duration>) {
        (**self).set_timeout(timeout)
    }

    fn server_certificate(&self) -> Option<Vec<u8>> {
        (**self).server_certificate()
    }
}
