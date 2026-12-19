//! HTTP Digest authentication (RFC 7616; RFC 2617 without `qop`), the
//! client's side, for WinHTTP and WinINet (#651).
//!
//! The response is KD(H(A1), nonce:nc:cnonce:qop:H(A2)) with A1 =
//! user:realm:password (for an algorithm `-sess`, H(A1):nonce:cnonce)
//! and A2 = method:uri, or KD(H(A1), nonce:H(A2)) for a challenge with
//! no `qop`. MD5 and SHA-256 are computed; which challenges a client
//! answers is its choice (`answerable`).
//!
//! Windows' answer (measured, `scripts/windows-oracle/auth651.c`, runs
//! 50504222517 and 50504752242): the first Digest challenge only, and
//! only with MD5 or MD5-sess or no algorithm, and with `qop` absent or
//! offering `auth` (a challenge of SHA-256 or of `auth-int` alone goes
//! unanswered, as does a second challenge behind one); its header is
//! `Digest username="..",realm="..",nonce="..",uri="..",cnonce="..",
//! nc=00000001,algorithm=..,response="..",qop="auth",opaque=".."` with
//! no spaces, `algorithm` only when the challenge named one, `opaque`
//! only when it had one, a cnonce of 32 hexadecimal digits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::challenges::Challenge;
use crate::win32::hash::Md5;
use crate::win32::security::sha256;

/// A Digest algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Md5,
    Sha256,
}

/// A challenge's algorithm and whether it is a `-sess` one; None for
/// one OTW does not know.
pub fn algorithm(name: Option<&str>) -> Option<(Algorithm, bool)> {
    let name = name.unwrap_or("MD5");
    let (base, session) = match name.len().checked_sub(5).filter(|&at| name.is_char_boundary(at)).map(|at| name.split_at(at)) {
        Some((base, tail)) if tail.eq_ignore_ascii_case("-sess") => (base, true),
        _ => (name, false),
    };
    if base.eq_ignore_ascii_case("MD5") {
        Some((Algorithm::Md5, session))
    } else if base.eq_ignore_ascii_case("SHA-256") {
        Some((Algorithm::Sha256, session))
    } else {
        None
    }
}

fn hash(algorithm: Algorithm, text: &str) -> String {
    let bytes: Vec<u8> = match algorithm {
        Algorithm::Md5 => {
            let mut md5 = Md5::default();
            md5.update(text.as_bytes());
            md5.finish().to_vec()
        }
        Algorithm::Sha256 => sha256::sha256(text.as_bytes()).to_vec(),
    };
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What answers a challenge besides it: who, the request, and the
/// client's nonce and count.
pub struct Answer<'a> {
    pub user: &'a str,
    pub password: &'a str,
    pub method: &'a str,
    pub uri: &'a str,
    pub cnonce: &'a str,
    pub nc: u32,
}

/// The `response` value.
pub fn response(algorithm: Algorithm, session: bool, realm: &str, nonce: &str, qop: Option<&str>, answer: &Answer) -> String {
    let mut a1 = hash(algorithm, &format!("{}:{realm}:{}", answer.user, answer.password));
    if session {
        a1 = hash(algorithm, &format!("{a1}:{nonce}:{}", answer.cnonce));
    }
    let a2 = hash(algorithm, &format!("{}:{}", answer.method, answer.uri));
    match qop {
        Some(qop) => hash(algorithm, &format!("{a1}:{nonce}:{:08x}:{}:{qop}:{a2}", answer.nc, answer.cnonce)),
        None => hash(algorithm, &format!("{a1}:{nonce}:{a2}")),
    }
}

/// Whether Windows answers `challenge` (see the module's notes):
/// MD5 or MD5-sess, with no `qop` or one offering `auth`.
pub fn answerable(challenge: &Challenge) -> bool {
    let known = matches!(algorithm(challenge.param("algorithm")), Some((Algorithm::Md5, _)));
    let qop = challenge.param("qop").map_or(true, |qop| qop.split(',').any(|q| q.trim().eq_ignore_ascii_case("auth")));
    known && qop && challenge.param("nonce").is_some()
}

/// The `Authorization` (or `Proxy-Authorization`) value answering
/// `challenge`, as Windows writes it; None for a challenge not answered.
pub fn authorization(challenge: &Challenge, answer: &Answer) -> Option<String> {
    let (algorithm_used, session) = algorithm(challenge.param("algorithm"))?;
    let realm = challenge.param("realm").unwrap_or("");
    let nonce = challenge.param("nonce")?;
    let qop = match challenge.param("qop") {
        Some(offered) => Some(offered.split(',').map(str::trim).find(|q| q.eq_ignore_ascii_case("auth"))?),
        None => None,
    };
    let value = response(algorithm_used, session, realm, nonce, qop.map(|_| "auth"), answer);
    let mut header = format!("Digest username=\"{}\",realm=\"{realm}\",nonce=\"{nonce}\",uri=\"{}\"", answer.user, answer.uri);
    if qop.is_some() {
        header.push_str(&format!(",cnonce=\"{}\",nc={:08x}", answer.cnonce, answer.nc));
    }
    if let Some(name) = challenge.param("algorithm") {
        header.push_str(&format!(",algorithm={name}"));
    }
    header.push_str(&format!(",response=\"{value}\""));
    if qop.is_some() {
        header.push_str(",qop=\"auth\"");
    }
    if let Some(opaque) = challenge.param("opaque") {
        header.push_str(&format!(",opaque=\"{opaque}\""));
    }
    Some(header)
}

/// A new client nonce: 16 random bytes in hexadecimal.
pub fn new_cnonce() -> String {
    let mut bytes = [0u8; 16];
    crate::win32::nt::fill_random(&mut bytes, 0x4447);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::super::challenges;
    use super::*;

    const RFC7616: &str = "realm=\"http-auth@example.org\", qop=\"auth, auth-int\", nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\"";

    fn mufasa<'a>(cnonce: &'a str) -> Answer<'a> {
        Answer { user: "Mufasa", password: "Circle of Life", method: "GET", uri: "/dir/index.html", cnonce, nc: 1 }
    }

    #[test]
    fn responses_are_rfc_7616s_examples() {
        // RFC 7616 section 3.9.1, MD5 and SHA-256.
        let cnonce = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
        let nonce = "7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v";
        assert_eq!(response(Algorithm::Md5, false, "http-auth@example.org", nonce, Some("auth"), &mufasa(cnonce)), "8ca523f5e9506fed4657c9700eebdbec");
        assert_eq!(response(Algorithm::Sha256, false, "http-auth@example.org", nonce, Some("auth"), &mufasa(cnonce)), "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1");
    }

    /// Windows' headers for RFC 7616's challenge, its cnonce taken (run
    /// 50504222517): the same bytes.
    #[test]
    fn headers_are_windows() {
        let header = |extra: &str, cnonce: &str| {
            let challenge = &challenges::parse(&[&format!("Digest {RFC7616}{extra}")])[0];
            authorization(challenge, &mufasa(cnonce)).unwrap()
        };
        let opaque = ",opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\"";
        let start = "Digest username=\"Mufasa\",realm=\"http-auth@example.org\",nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\",uri=\"/dir/index.html\"";
        assert_eq!(
            header(", algorithm=MD5", "2f3d7d9d9e71bf9961f0192b729b19fa"),
            format!("{start},cnonce=\"2f3d7d9d9e71bf9961f0192b729b19fa\",nc=00000001,algorithm=MD5,response=\"cfe85bcb4fad1c0638691d6dd9269dd3\",qop=\"auth\"{opaque}")
        );
        assert_eq!(
            header("", "f49fc653cb67ce1ee055461a9c08752f"),
            format!("{start},cnonce=\"f49fc653cb67ce1ee055461a9c08752f\",nc=00000001,response=\"71bd7500c4ff352e0ff807e0598fe945\",qop=\"auth\"{opaque}")
        );
        assert_eq!(
            header(", algorithm=MD5-sess", "5bc82b88667c8063ba1e0ed134b91fd9"),
            format!("{start},cnonce=\"5bc82b88667c8063ba1e0ed134b91fd9\",nc=00000001,algorithm=MD5-sess,response=\"24057e95f0ccf1c5819b0829e0e8ac7f\",qop=\"auth\"{opaque}")
        );
        // No qop: RFC 2069's response.
        let challenge = &challenges::parse(&["Digest realm=\"r\", nonce=\"abc\""])[0];
        assert_eq!(
            authorization(challenge, &mufasa("unused")).unwrap(),
            "Digest username=\"Mufasa\",realm=\"r\",nonce=\"abc\",uri=\"/dir/index.html\",response=\"130acfa761253504e2c813be0fd3bee7\""
        );
    }

    #[test]
    fn windows_answers_md5_with_auth_only() {
        let answers = |value: &str| answerable(&challenges::parse(&[value])[0]);
        assert!(answers(&format!("Digest {RFC7616}")));
        assert!(answers(&format!("Digest {RFC7616}, algorithm=MD5-sess")));
        assert!(answers("Digest realm=\"r\", nonce=\"abc\""));
        // Measured: SHA-256, and qop="auth-int" alone, go unanswered.
        assert!(!answers(&format!("Digest {RFC7616}, algorithm=SHA-256")));
        assert!(!answers("Digest realm=\"r\", nonce=\"abc\", qop=\"auth-int\""));
        assert!(!answers("Digest realm=\"r\""));
    }

    #[test]
    fn algorithms_by_name() {
        assert_eq!(algorithm(None), Some((Algorithm::Md5, false)));
        assert_eq!(algorithm(Some("md5-sess")), Some((Algorithm::Md5, true)));
        assert_eq!(algorithm(Some("SHA-256-sess")), Some((Algorithm::Sha256, true)));
        assert_eq!(algorithm(Some("SHA-512-256")), None);
        assert_eq!(new_cnonce().len(), 32);
    }
}
