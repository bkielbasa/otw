//! Why a request failed, told apart (#1698): the name lookup, the
//! connection (refused, no route, timed out), the TLS handshake and its
//! certificate, the server's answer. What the user is told says which,
//! and for a certificate refused as expired or not yet valid, the date
//! this computer's clock says (a wrong clock fails every TLS check).

use std::error::Error as StdError;
use std::io;

/// Where a request stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The server's name could not be looked up (no name servers, none
    /// answering, or no network at all to ask over).
    NoName,
    /// The server refused the connection.
    Refused,
    /// No route to the server (no address yet, no gateway).
    NoRoute,
    /// The server did not answer in time (connecting or reading).
    TimedOut,
    /// The server's certificate was refused.
    Certificate(CertProblem),
    /// The TLS handshake failed otherwise.
    Tls,
    /// The connection broke off.
    Broken,
    /// The server answered with an HTTP error.
    Status(u16),
    /// Anything else.
    Other,
}

/// What was wrong with a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertProblem {
    /// Expired: or the clock is ahead.
    Expired,
    /// Not valid yet: or the clock is behind.
    NotValidYet,
    /// Not issued by a trusted authority, or for another name.
    Untrusted,
}

/// The reason in an error chain: the first `io::Error` (its kind, and a
/// `rustls::Error` inside it) or `rustls::Error` found. `dns`: the HTTP
/// library said the name lookup failed.
pub fn classify(error: &(dyn StdError + 'static), dns: bool) -> Reason {
    if dns {
        return Reason::NoName;
    }
    let mut next: Option<&(dyn StdError + 'static)> = Some(error);
    while let Some(e) = next {
        if let Some(tls) = e.downcast_ref::<rustls::Error>() {
            return of_tls(tls);
        }
        if let Some(io) = e.downcast_ref::<io::Error>() {
            if let Some(tls) = io.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
                return of_tls(tls);
            }
            return of_io(io.kind());
        }
        next = e.source();
    }
    Reason::Other
}

fn of_tls(e: &rustls::Error) -> Reason {
    use rustls::CertificateError as C;
    match e {
        rustls::Error::InvalidCertificate(C::Expired) | rustls::Error::InvalidCertificate(C::ExpiredContext { .. }) => {
            Reason::Certificate(CertProblem::Expired)
        }
        rustls::Error::InvalidCertificate(C::NotValidYet) | rustls::Error::InvalidCertificate(C::NotValidYetContext { .. }) => {
            Reason::Certificate(CertProblem::NotValidYet)
        }
        rustls::Error::InvalidCertificate(_) => Reason::Certificate(CertProblem::Untrusted),
        _ => Reason::Tls,
    }
}

fn of_io(kind: io::ErrorKind) -> Reason {
    use io::ErrorKind as K;
    match kind {
        K::ConnectionRefused => Reason::Refused,
        K::TimedOut | K::WouldBlock => Reason::TimedOut,
        K::NetworkUnreachable | K::HostUnreachable | K::AddrNotAvailable | K::NetworkDown => Reason::NoRoute,
        K::ConnectionReset | K::ConnectionAborted | K::UnexpectedEof | K::BrokenPipe => Reason::Broken,
        _ => Reason::Other,
    }
}

/// The host of `url` (`https://host:port/path` → `host`).
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map_or(host, |(_, h)| h).split(':').next().unwrap_or(host)
}

/// A Unix time as a date people read ("23 December 2026").
pub fn date_text(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December",
    ];
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}

/// The title and the explanation for a failed request to `host`, the
/// clock saying `now_unix`.
pub fn explain(reason: Reason, host: &str, now_unix: u64) -> (String, String) {
    let (title, detail) = match reason {
        Reason::NoName => (
            "No answer from the name servers".to_string(),
            format!(
                "The address of {host} could not be looked up. Check that the network cable is in and that \
                 Settings → Network shows an address and name servers, then select Try again."
            ),
        ),
        Reason::Refused => ("The server refused the connection".into(), format!("{host} refused the connection. Try again later.")),
        Reason::NoRoute => (
            "No way to the internet".into(),
            format!(
                "{host} cannot be reached from this network: there is no address or no route out. Check \
                 Settings → Network, then select Try again."
            ),
        ),
        Reason::TimedOut => (
            "The server did not answer".into(),
            format!("{host} did not answer in time. The network may be slow or blocked; select Try again."),
        ),
        Reason::Certificate(problem) => {
            let date = date_text(now_unix);
            let clock = match problem {
                CertProblem::Expired => format!(
                    " The certificate looks expired: this computer's clock says {date}. If that is not today, \
                     set the date in Settings → Date and time."
                ),
                CertProblem::NotValidYet => format!(
                    " The certificate is not valid yet: this computer's clock says {date}. If that is not today, \
                     set the date in Settings → Date and time."
                ),
                CertProblem::Untrusted => " It is not issued by an authority this computer trusts, or not for this name: \
                                           a network in between (a proxy or a sign-in page) may be answering instead."
                    .to_string(),
            };
            ("The server's certificate was refused".into(), format!("The secure connection to {host} was refused.{clock}"))
        }
        Reason::Tls => (
            "The secure connection failed".into(),
            format!("The secure connection to {host} could not be set up. Try again later."),
        ),
        Reason::Broken => (
            "The connection broke off".into(),
            format!("The connection to {host} broke off. Select Try again."),
        ),
        Reason::Status(code) => ("The server answered with an error".into(), format!("{host} answered HTTP {code}. Try again later.")),
        Reason::Other => ("Can't reach the internet".into(), "Check the network connection and try again.".into()),
    };
    (title, detail)
}

#[cfg(test)]
#[path = "net_failure_tests.rs"]
mod tests;
