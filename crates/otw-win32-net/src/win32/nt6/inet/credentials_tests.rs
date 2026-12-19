//! WinINet's choice of credentials, as `auth1005.cpp` measured it.

use super::*;
use crate::win32::inet::challenges;

fn named(user: &str) -> Credentials {
    Credentials { user: user.into(), password: "SecREt01".into(), scheme: None }
}

fn identity() -> ntlm::Identity {
    ntlm::Identity::new("me", "pw", "otwhost")
}

#[test]
fn only_names_without_dots_are_logged_on_to() {
    // Measured: localhost and the computer's name (zone 1, Local
    // intranet) yes; 127.0.0.1, the computer's address and its dotted
    // name (zone 3, Internet) no.
    for host in ["localhost", "runnervm8z2it", "intranet"] {
        assert!(intranet(host), "{host}");
    }
    for host in ["127.0.0.1", "10.1.0.34", "runnervm8z2it.", "example.test", "::1", ""] {
        assert!(!intranet(host), "{host}");
    }
    let given = |host: &str| Given { credentials: None, last_challenges: None, host: host.into() };
    assert!(side(given("localhost"), None, Some(identity()), false, "otwhost").default_identity.is_some());
    assert!(side(given("127.0.0.1"), None, Some(identity()), false, "otwhost").default_identity.is_none());
    // A proxy is logged on to wherever it is (127.0.0.1 measured).
    let proxy = side(given("127.0.0.1"), None, Some(identity()), true, "otwhost");
    assert!(proxy.default_identity.is_some());
    assert!(!proxy.spnego, "raw NTLM under Negotiate to a proxy");
    assert!(side(given("localhost"), None, None, false, "otwhost").spnego);
}

#[test]
fn a_request_sent_again_answers_its_last_challenge_at_once() {
    let challenges = challenges::parse(&["NTLM", "Basic realm=\"x\""]);
    let side = side(Given { credentials: Some(named("Domain\\User")), last_challenges: Some(challenges.clone()), host: "h".into() }, None, None, false, "otwhost");
    assert_eq!(side.credentials.unwrap().scheme, Some(SCHEME_NTLM));
    assert_eq!(resend_scheme(&challenges::parse(&["Basic realm=\"x\""])), Some(SCHEME_BASIC));
    assert_eq!(resend_scheme(&challenges::parse(&["Bearer x"])), None);
    // Sent the first time: when challenged.
    let first = super::side(Given { credentials: Some(named("Domain\\User")), last_challenges: None, host: "h".into() }, None, None, false, "otwhost");
    assert_eq!(first.credentials.unwrap().scheme, None);
}

#[test]
fn credentials_that_worked_are_kept_for_the_process() {
    let mut kept = Kept::default();
    assert!(kept.server("localhost", 80, "/dir/a").is_none());
    kept.keep_server("localhost", 80, "/dir/a", &named("Domain\\User"), SCHEME_BASIC);
    // Measured: Basic at once below /dir/, after the 401 elsewhere.
    assert_eq!(kept.server("LOCALHOST", 80, "/dir/b?x=1").unwrap().scheme, Some(SCHEME_BASIC));
    assert_eq!(kept.server("localhost", 80, "/other").unwrap().scheme, None);
    assert!(kept.server("localhost", 81, "/dir/a").is_none());
    // NTLM: answered when challenged.
    kept.keep_server("localhost", 80, "/d6", &named("Domain\\User"), SCHEME_NTLM);
    assert_eq!(kept.server("localhost", 80, "/d6").unwrap().scheme, None);
    kept.keep_proxy("127.0.0.1:8080", &named("Domain\\User"), SCHEME_BASIC);
    assert_eq!(kept.proxy("127.0.0.1:8080").unwrap().scheme, Some(SCHEME_BASIC));
    assert!(kept.proxy("127.0.0.1:8081").is_none());
    // What the program gives comes first.
    let side = side(Given { credentials: Some(named("Other")), last_challenges: None, host: "localhost".into() }, kept.server("localhost", 80, "/d6"), None, false, "otwhost");
    assert_eq!(side.credentials.unwrap().user, "Other");
}

#[test]
fn folders_end_at_the_last_slash() {
    assert_eq!(folder_of("/dir/a"), "/dir/");
    assert_eq!(folder_of("/dir/"), "/dir/");
    assert_eq!(folder_of("/a?x=/y"), "/");
    assert_eq!(folder_of(""), "/");
}
