//! A response's authentication challenges (RFC 7235 section 4.1):
//! `WWW-Authenticate` and `Proxy-Authenticate`, each a list of
//! challenges, each a scheme and either a token (NTLM's and Negotiate's
//! messages, base64) or parameters (`realm="x", nonce="..."`). Windows
//! reads several challenges from one header as from several headers
//! (`Basic realm="x", NTLM` offers both; measured, #651).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// One challenge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Challenge {
    pub scheme: String,
    /// The token68 after the scheme (NTLM's CHALLENGE message), if any.
    pub token: Option<String>,
    /// The parameters, their names as given, quoted values unquoted.
    pub params: Vec<(String, String)>,
}

impl Challenge {
    /// A parameter's value, its name in any case.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn is(&self, scheme: &str) -> bool {
        self.scheme.eq_ignore_ascii_case(scheme)
    }
}

fn is_tchar(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&c)
}

fn is_token68(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-._~+/".contains(&c)
}

struct Reader<'a> {
    s: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    fn token(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(is_tchar) {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.at]).into_owned()
    }

    /// Whether what follows (spaces skipped) ends the item: the end or a
    /// comma.
    fn at_item_end(&self) -> bool {
        let mut at = self.at;
        while matches!(self.s.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        matches!(self.s.get(at), None | Some(b','))
    }

    /// A token68 ending the item, else nothing read.
    fn token68(&mut self) -> Option<String> {
        let start = self.at;
        while self.peek().is_some_and(is_token68) {
            self.at += 1;
        }
        if self.at == start {
            return None;
        }
        while self.peek() == Some(b'=') {
            self.at += 1;
        }
        if self.at_item_end() {
            return Some(String::from_utf8_lossy(&self.s[start..self.at]).into_owned());
        }
        self.at = start;
        None
    }

    fn value(&mut self) -> String {
        if self.peek() != Some(b'"') {
            return self.token();
        }
        self.at += 1;
        let mut value = Vec::new();
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    if let Some(next) = self.peek() {
                        value.push(next);
                        self.at += 1;
                    }
                }
                _ => value.push(c),
            }
        }
        String::from_utf8_lossy(&value).into_owned()
    }

    /// Whether a parameter (`name =`) starts here, spaces and commas
    /// skipped.
    fn param_follows(&self) -> bool {
        let mut at = self.at;
        while matches!(self.s.get(at), Some(b' ' | b'\t' | b',')) {
            at += 1;
        }
        let start = at;
        while self.s.get(at).is_some_and(|&c| is_tchar(c)) {
            at += 1;
        }
        if at == start {
            return false;
        }
        while matches!(self.s.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        self.s.get(at) == Some(&b'=')
    }
}

/// The challenges of a header's values, in their order.
pub fn parse(values: &[&str]) -> Vec<Challenge> {
    let mut challenges = Vec::new();
    for value in values {
        let mut r = Reader { s: value.as_bytes(), at: 0 };
        loop {
            while matches!(r.peek(), Some(b' ' | b'\t' | b',')) {
                r.at += 1;
            }
            if r.peek().is_none() {
                break;
            }
            let scheme = r.token();
            if scheme.is_empty() {
                // Not a challenge: skip to the next comma.
                while r.peek().is_some_and(|c| c != b',') {
                    r.at += 1;
                }
                continue;
            }
            let mut challenge = Challenge { scheme, ..Default::default() };
            r.spaces();
            if let Some(token) = r.token68() {
                challenge.token = Some(token);
                challenges.push(challenge);
                continue;
            }
            while r.param_follows() {
                while matches!(r.peek(), Some(b' ' | b'\t' | b',')) {
                    r.at += 1;
                }
                let name = r.token();
                r.spaces();
                r.at += 1; // '='
                r.spaces();
                let value = r.value();
                challenge.params.push((name, value));
                r.spaces();
            }
            challenges.push(challenge);
        }
    }
    challenges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schemes(values: &[&str]) -> Vec<String> {
        parse(values).into_iter().map(|c| c.scheme).collect()
    }

    #[test]
    fn challenges_in_several_headers_and_in_one() {
        assert_eq!(schemes(&["Basic realm=\"x\"", "NTLM", "Negotiate"]), ["Basic", "NTLM", "Negotiate"]);
        // One header, as Windows reads it (measured: Basic and NTLM).
        assert_eq!(schemes(&["Basic realm=\"x\", NTLM"]), ["Basic", "NTLM"]);
        assert_eq!(schemes(&["Negotiate, NTLM"]), ["Negotiate", "NTLM"]);
        assert_eq!(schemes(&["Digest realm=\"a, b\", nonce=\"n\", Basic realm=\"x\""]), ["Digest", "Basic"]);
    }

    #[test]
    fn tokens_and_parameters() {
        let parsed = parse(&["NTLM TlRMTVNTUAACAAAA==, Negotiate"]);
        assert_eq!(parsed[0].token.as_deref(), Some("TlRMTVNTUAACAAAA=="));
        assert!(parsed[1].is("negotiate") && parsed[1].token.is_none());
        let digest = &parse(&["Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm=SHA-256, nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe\\\"x\""])[0];
        assert_eq!(digest.param("REALM"), Some("http-auth@example.org"));
        assert_eq!(digest.param("qop"), Some("auth, auth-int"));
        assert_eq!(digest.param("algorithm"), Some("SHA-256"));
        assert_eq!(digest.param("opaque"), Some("FQhe\"x"));
        assert_eq!(digest.token, None);
    }

    #[test]
    fn junk_is_skipped() {
        assert_eq!(schemes(&["", " , ", "=x, Basic"]), ["Basic"]);
    }
}
