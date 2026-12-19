//! SPNEGO against Windows' tokens (`testdata/spnego-windows.txt`,
//! `scripts/windows-oracle/auth1005.cpp`).

use super::*;
use crate::win32::inet::handshake::base64_decode;
use crate::win32::inet::ntlm;

/// The file's tokens: Windows' NegTokenInit, the server's NegTokenResp,
/// Windows' two NegTokenResps.
fn tokens() -> Vec<Vec<u8>> {
    include_str!("testdata/spnego-windows.txt").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(|l| base64_decode(l).unwrap()).collect()
}

const PASSWORD: &str = "Otw-1006-pass!x";

fn identity() -> ntlm::Identity {
    ntlm::Identity { user: "otw1006".into(), domain: "runnervm8z2it".into(), nt_hash: ntlm::nt_hash(PASSWORD) }
}

fn challenge_of(token: &[u8]) -> Vec<u8> {
    parse_response(token).unwrap().token.unwrap()
}

fn field(message: &[u8], index: usize) -> Vec<u8> {
    ntlm::field(message, 12 + 8 * index).unwrap().to_vec()
}

#[test]
fn the_first_token_is_windows_byte_for_byte() {
    let negotiate = ntlm::negotiate_default("runnervm8z2it", ntlm::WORKGROUP);
    // The NEGOTIATE message alone, as WinHTTP and WinINet send it under
    // NTLM with default credentials (measured, auth651.c and
    // auth1005.cpp): the computer, then its workgroup.
    assert_eq!(crate::win32::hash::base64(&negotiate), "TlRMTVNTUAABAAAAl7II4gkACQA1AAAADQANACgAAAAKAPRlAAAAD1JVTk5FUlZNOFoySVRXT1JLR1JPVVA=");
    assert_eq!(init_token(&negotiate), tokens()[0]);
}

#[test]
fn the_servers_response_is_read() {
    let response = parse_response(&tokens()[1]).unwrap();
    assert_eq!(response.state, Some(ACCEPT_INCOMPLETE));
    assert_eq!(response.mech.as_deref(), Some(NTLM));
    let challenge = ntlm::Challenge::parse(&response.token.unwrap()).unwrap();
    assert_eq!(challenge.server_challenge, [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
    assert_eq!(response.mic, None);
    // The tests' servers answer as the probe's did.
    assert_eq!(response_for_tests(&challenge_of(&tokens()[1])), tokens()[1]);
    // The final accept-completed (the probe's), and things that are not
    // a NegTokenResp.
    assert_eq!(parse_response(&[0xa1, 0x07, 0x30, 0x05, 0xa0, 0x03, 0x0a, 0x01, 0x00]), Some(Response { state: Some(ACCEPT_COMPLETED), ..Response::default() }));
    assert_eq!(parse_response(b"NTLMSSP\0\x02\0\0\0"), None);
    assert_eq!(parse_response(&tokens()[0]), None);
    assert_eq!(parse_response(&[0xa1, 0x82, 0x01]), None, "cut short");
}

#[test]
fn windows_answer_is_framed_and_signed_as_otw_frames_and_signs_it() {
    let negotiate = ntlm::negotiate_default("runnervm8z2it", ntlm::WORKGROUP);
    let challenge = parse_response(&tokens()[1]).unwrap().token.unwrap();
    for windows in &tokens()[2..] {
        let response = parse_response(windows).unwrap();
        assert_eq!(response.state, Some(ACCEPT_INCOMPLETE));
        assert_eq!(response.mech, None);
        let authenticate = response.token.unwrap();
        let mic = response.mic.unwrap();
        // The framing, byte for byte.
        assert_eq!(&response_token(&authenticate, &mic), windows);
        // The session key Windows chose, from the password.
        let id = identity();
        let key = ntlm::ntowf_v2(&id.nt_hash, &id.user, &id.domain);
        let nt = field(&authenticate, 1);
        let base = ntlm::hmac_md5(&key, &[&nt[..16]]);
        let exported: [u8; 16] = ntlm::rc4(&base, &field(&authenticate, 5)).try_into().unwrap();
        // OTW's AUTHENTICATE with Windows' random numbers: the same
        // fields and the same MIC check; its mechListMIC is Windows'.
        let context = ntlm::Context {
            client_challenge: nt[32..40].try_into().unwrap(),
            exported_session_key: exported,
            now: 0,
            workstation: "runnervm8z2it".into(),
            target_name: "HTTP/runnervm8z2it".into(),
            channel_bindings: [0; 16],
            single_host: single_host_of(&nt),
        };
        let (ours, session) = ntlm::authenticate_keyed(&negotiate, &challenge, &id, &context).unwrap();
        // With MsvAvSingleHost (#1024): Windows' message byte for byte.
        assert_eq!(ours, authenticate);
        assert_eq!(session.exported_session_key, exported);
        assert_eq!(session.client_signature(&mech_type_list(), 0).to_vec(), mic);
        // Windows' own AUTHENTICATE MIC is over the NEGOTIATE OTW sends.
        let mut zeroed = authenticate.clone();
        zeroed[72..88].fill(0);
        assert_eq!(ntlm::hmac_md5(&exported, &[&negotiate, &challenge, &zeroed])[..], authenticate[72..88]);
    }
}

/// MsvAvSingleHost's value in an NT response's blob.
fn single_host_of(nt: &[u8]) -> Vec<u8> {
    ntlm::Challenge { flags: 0, server_challenge: [0; 8], target_info: nt[44..].to_vec() }.pairs().into_iter().find(|(id, _)| *id == 8).unwrap().1
}

#[test]
fn lengths_take_the_shortest_form() {
    assert_eq!(der(0x04, &[7; 3])[..2], [0x04, 3]);
    assert_eq!(der(0x04, &[7; 0x80])[..3], [0x04, 0x81, 0x80]);
    assert_eq!(der(0x04, &[7; 0x1ba])[..4], [0x04, 0x82, 0x01, 0xba]);
}

#[test]
fn a_servers_mechlistmic_is_signed_with_the_server_to_client_keys() {
    // The probe server's MIC (auth1021t.c's, from the password), which
    // WinHTTP took; OTW's server-to-client signature is the same.
    let lines: Vec<Vec<u8>> = include_str!("testdata/spnego-mic-windows.txt").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(|l| base64_decode(l).unwrap()).collect();
    for pair in lines.chunks(2) {
        let client = parse_response(&pair[0]).unwrap();
        let server = parse_response(&pair[1]).unwrap();
        assert_eq!((server.state, server.token.as_ref()), (Some(ACCEPT_COMPLETED), None));
        let authenticate = client.token.unwrap();
        let id = identity();
        let key = ntlm::ntowf_v2(&id.nt_hash, &id.user, &id.domain);
        let nt = field(&authenticate, 1);
        let base = ntlm::hmac_md5(&key, &[&nt[..16]]);
        let exported: [u8; 16] = ntlm::rc4(&base, &field(&authenticate, 5)).try_into().unwrap();
        let flags = u32::from_le_bytes(authenticate[60..64].try_into().unwrap());
        let session = ntlm::Session { flags, exported_session_key: exported };
        assert_eq!(session.client_signature(&mech_type_list(), 0).to_vec(), client.mic.unwrap());
        assert_eq!(session.server_signature(&mech_type_list(), 0).to_vec(), server.mic.unwrap());
    }
}
