//! DNS over HTTPS's way to its server (#526): the core's resolver
//! (`netcfg::doh`) gives the question and the server; this sends it over
//! a TCP connection to the server's own address (never a name: a DoH
//! server's name must not need a lookup), TLS with the certificate
//! checked against the template's host name (as WinINet checks one, no
//! lenience), in HTTP/1.1, and reads back the answer's body. No proxy:
//! the DNS Client does not use the user's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

use super::client::Tcp;
use super::http::{self, Framing, Headers};
use super::tls::{Lenience, TlsStream};
use super::{errors, Wire};
use crate::win32::netcfg::doh::{Request, Template, Transport};

/// The most an answer may have (a DNS message is at most 65535 bytes).
const LIMIT: usize = 65535;
const DNS_MESSAGE: &str = "application/dns-message";

pub struct Https;

/// The transport the network leaf registers.
pub static TRANSPORT: Https = Https;

/// The HTTP/1.1 request for `request` to `template`'s server (RFC 8484
/// 4.1's examples, in HTTP/1.1).
pub fn request_bytes(template: &Template, request: &Request) -> Vec<u8> {
    let mut headers = Headers::default();
    let host = if template.host.contains(':') { format!("[{}]", template.host) } else { template.host.clone() };
    headers.set("Host", &if template.port == 443 { host } else { format!("{host}:{}", template.port) });
    headers.set("Accept", DNS_MESSAGE);
    if request.get {
        http::request_bytes("GET", &request.target, "HTTP/1.1", &headers, &[])
    } else {
        headers.set("Content-Type", DNS_MESSAGE);
        headers.set("Content-Length", &request.body.len().to_string());
        http::request_bytes("POST", &request.target, "HTTP/1.1", &headers, &request.body)
    }
}

/// A WinINet error code, said for the trace.
fn said(code: u32) -> String {
    match code {
        errors::TIMEOUT => "timed out".into(),
        errors::CANNOT_CONNECT => "cannot connect".into(),
        errors::INVALID_CA => "the certificate's authority is not trusted".into(),
        errors::SEC_CERT_CN_INVALID => "the certificate is for another name".into(),
        errors::SEC_CERT_DATE_INVALID => "the certificate has expired or is not yet valid".into(),
        errors::SEC_CERT_REVOKED | errors::SEC_INVALID_CERT => "the certificate is not valid".into(),
        errors::SECURITY_CHANNEL_ERROR => "TLS failed".into(),
        errors::CONNECTION_RESET | errors::CONNECTION_ABORTED => "the connection was closed".into(),
        code => format!("error {code}"),
    }
}

/// The body of the answer read from `wire` after the request was sent:
/// a 200 of type application/dns-message.
pub fn read_answer(wire: &mut dyn Wire) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let end = loop {
        if let Some(end) = http::head_end(&bytes) {
            break end;
        }
        if bytes.len() > LIMIT {
            return Err("the answer's head is too long".into());
        }
        let count = wire.receive(&mut buffer).map_err(said)?;
        if count == 0 {
            return Err("the server closed the connection without an answer".into());
        }
        bytes.extend_from_slice(&buffer[..count]);
    };
    let head = http::parse_head(&bytes[..end]).ok_or_else(|| "not an HTTP answer".to_string())?;
    if head.status != 200 {
        return Err(format!("HTTP {} {}", head.status, head.reason.trim()));
    }
    let kind = head.headers.get("Content-Type").unwrap_or("");
    if !kind.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case(DNS_MESSAGE) {
        return Err(format!("not a DNS message ({kind:?})"));
    }
    let mut raw: Vec<u8> = bytes[end..].to_vec();
    let mut body = VecDeque::new();
    let mut framing = Framing::of("POST", &head);
    loop {
        match &mut framing {
            Framing::Length(length) => {
                let length = *length as usize;
                if length > LIMIT {
                    return Err("the answer is too long".into());
                }
                if raw.len() >= length {
                    raw.truncate(length);
                    return Ok(raw);
                }
            }
            Framing::Chunked(chunked) => {
                let used = chunked.feed(&raw, &mut body).map_err(|()| "bad chunks".to_string())?;
                raw.drain(..used);
                if chunked.done() {
                    return Ok(body.into_iter().collect());
                }
                if body.len() > LIMIT {
                    return Err("the answer is too long".into());
                }
            }
            Framing::UntilClose => {
                if raw.len() > LIMIT {
                    return Err("the answer is too long".into());
                }
            }
        }
        let count = wire.receive(&mut buffer).map_err(said)?;
        if count == 0 {
            return match framing {
                Framing::UntilClose => Ok(raw),
                _ => Err("the answer was cut short".into()),
            };
        }
        raw.extend_from_slice(&buffer[..count]);
    }
}

impl Transport for Https {
    fn exchange(&self, server: IpAddr, template: &Template, request: &Request, timeout: Duration) -> Result<Vec<u8>, String> {
        let address = SocketAddr::new(server, template.port);
        let stream = TcpStream::connect_timeout(&address, timeout).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => "timed out connecting".to_string(),
            _ => "cannot connect".to_string(),
        })?;
        let _ = stream.set_nodelay(true);
        let mut wire = Tcp(stream);
        wire.set_timeout(Some(timeout));
        let mut tls = TlsStream::connect(wire, &template.host, Lenience::default()).map_err(said)?;
        tls.send(&request_bytes(template, request)).map_err(said)?;
        read_answer(&mut tls)
    }
}

#[cfg(test)]
#[path = "doh_tests.rs"]
mod tests;
