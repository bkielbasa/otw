//! NTLM against MS-NLMP's section 4.2.4 (NTLMv2) examples and against
//! what Windows sent in `scripts/windows-oracle/auth651.c`'s run.

use super::*;
use crate::win32::hash::md4;

fn hex(text: &str) -> Vec<u8> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn md4_is_rfc_1320s() {
    assert_eq!(md4(b"").to_vec(), hex("31d6cfe0d16ae931b73c59d7e0c089c0"));
    assert_eq!(md4(b"abc").to_vec(), hex("a448017aaf21d8525fc10ae87aa6729d"));
    assert_eq!(md4(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890").to_vec(), hex("e33b4ddc9c38f2199c3e7b164fcc0536"));
}

#[test]
fn hmac_md5_is_rfc_2202s() {
    assert_eq!(hmac_md5(&[0x0b; 16], &[b"Hi There"]).to_vec(), hex("9294727a3638bb1c13f48ef8158bfc9d"));
    assert_eq!(hmac_md5(b"Jefe", &[b"what do ya want ", b"for nothing?"]).to_vec(), hex("750c783e6ab0b503eaa86e310a5db738"));
    // A key longer than a block is hashed first.
    assert_eq!(hmac_md5(&[0xaa; 80], &[b"Test Using Larger Than Block-Size Key - Hash Key First"]).to_vec(), hex("6b1ab7fe4bd7bf8f0b62e6ce61b9d0cd"));
}

#[test]
fn rc4_is_the_published_ciphers() {
    // The "Key"/"Plaintext" example of RC4's descriptions.
    assert_eq!(rc4(b"Key", b"Plaintext"), hex("bbf316e8d940af0ad3"));
}

// MS-NLMP 4.2.1's common values: user "User", domain "Domain",
// password "Password", server challenge 0123456789abcdef, client
// challenge aa*8, random session key 55*16, time 0.
const SERVER_CHALLENGE: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
const CLIENT_CHALLENGE: [u8; 8] = [0xaa; 8];

/// MS-NLMP 4.2.4.3's CHALLENGE message.
fn example_challenge() -> Vec<u8> {
    hex("4e544c4d53535000 02000000 0c000c00 38000000 33828ae2 0123456789abcdef 0000000000000000 24002400 44000000
         0600701700 00000f 44006f006d00610069006e00
         02000c0044006f006d00610069006e00 01000c005300650072007600650072000000 0000")
}

#[test]
fn ntlm_v2_hashes_are_ms_nlmps_examples() {
    let identity = Identity::new("Domain\\User", "Password", "host");
    assert_eq!(identity.nt_hash.to_vec(), hex("a4f49c406510bdcab6824ee7c30fd852"));
    // 4.2.4.1.1 NTOWFv2.
    let key = ntowf_v2(&identity.nt_hash, &identity.user, &identity.domain);
    assert_eq!(key.to_vec(), hex("0c868a403bfd7a93a3001ef22ef02e3f"));
    let challenge = Challenge::parse(&example_challenge()).unwrap();
    assert_eq!(challenge.flags, 0xe28a8233);
    assert_eq!(challenge.server_challenge, SERVER_CHALLENGE);
    assert_eq!(challenge.timestamp(), None);
    // 4.2.4.2.1 LMv2.
    assert_eq!(lm_v2_response(&key, &SERVER_CHALLENGE, &CLIENT_CHALLENGE), hex("86c35097ac9cec102554764a57cccc19 aaaaaaaaaaaaaaaa"));
    // 4.2.4.2.2 NTLMv2: NTProofStr over the blob of the server's pairs;
    // 4.2.4.1.2 the session base key; 4.2.4.2.3 the key encrypted.
    let (response, session_base_key) = ntlm_v2_response(&key, &SERVER_CHALLENGE, &CLIENT_CHALLENGE, 0, &challenge.target_info);
    assert_eq!(response[..16].to_vec(), hex("68cd0ab851e51c96aabc927bebef6a1c"));
    assert_eq!(session_base_key.to_vec(), hex("8de40ccadbc14a82f15cb0ad0de95ca3"));
    assert_eq!(rc4(&session_base_key, &[0x55; 16]), hex("c5dad2544fc9799094ce1ce90bc9d03e"));
}

#[test]
fn the_negotiate_message_is_windows_with_a_name_and_password() {
    // Measured: "NTLM TlRMTVNTUAABAAAAl4II4gAAAAAAAAAAAAAAAAAAAAAKAPRlAAAADw==".
    assert_eq!(crate::win32::hash::base64(&negotiate()), "TlRMTVNTUAABAAAAl4II4gAAAAAAAAAAAAAAAAAAAAAKAPRlAAAADw==");
}

fn base64_decode(text: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for c in text.bytes().filter(|&c| c != b'=') {
        bits = bits << 6 | ALPHABET.iter().position(|&a| a == c).unwrap() as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// Windows' three messages of a round of `testdata/ntlm-windows.txt`
/// (`Domain\User` and `SecREt01`): 0, the server's challenge with a
/// timestamp; 1, without.
fn windows_exchange(round: usize) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let text = include_str!("testdata/ntlm-windows.txt");
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).collect();
    let at = 3 * round;
    (base64_decode(lines[at]), base64_decode(lines[at + 1]), base64_decode(lines[at + 2]))
}

fn field_of(message: &[u8], index: usize) -> Vec<u8> {
    super::field(message, 12 + 8 * index).unwrap().to_vec()
}

#[test]
fn windows_authenticate_message_is_proved_and_signed_as_otw_computes() {
    for round in 0..2 {
        windows_message_checks(round);
    }
}

fn windows_message_checks(round: usize) {
    let (negotiate_message, challenge_message, authenticate_message) = windows_exchange(round);
    assert_eq!(negotiate_message, negotiate());
    let identity = Identity::new("Domain\\User", "SecREt01", "host");
    let key = ntowf_v2(&identity.nt_hash, &identity.user, &identity.domain);
    let challenge = Challenge::parse(&challenge_message).unwrap();
    let nt = field_of(&authenticate_message, 1);
    // NTProofStr of Windows' own blob.
    let proof = hmac_md5(&key, &[&challenge.server_challenge, &nt[16..]]);
    assert_eq!(proof.to_vec(), nt[..16].to_vec());
    // The session key, and the MIC over the three messages.
    let session_base_key = hmac_md5(&key, &[&proof]);
    let exported = rc4(&session_base_key, &field_of(&authenticate_message, 5));
    let mut zeroed = authenticate_message.clone();
    zeroed[72..88].fill(0);
    assert_eq!(hmac_md5(&exported, &[&negotiate_message, &challenge_message, &zeroed]).to_vec(), authenticate_message[72..88].to_vec());
}

#[test]
fn otws_authenticate_message_is_laid_out_as_windows() {
    for round in 0..2 {
        otw_message_checks(round);
    }
}

/// The value of pair `id` in an NT response's blob.
fn blob_pair(nt: &[u8], id: u16) -> Option<Vec<u8>> {
    Challenge { flags: 0, server_challenge: [0; 8], target_info: nt[44..].to_vec() }.pairs().into_iter().find(|(i, _)| *i == id).map(|(_, v)| v)
}

/// OTW's AUTHENTICATE answering Windows' exchange with Windows' random
/// numbers (decrypted from its message with `password`), its
/// MsvAvSingleHost and `bindings`.
fn otws_answer(negotiate_message: &[u8], challenge_message: &[u8], windows: &[u8], name: &str, password: &str, target: &str, bindings: [u8; 16]) -> Vec<u8> {
    let nt_windows = field_of(windows, 1);
    let identity = Identity::new(name, password, "host");
    let key = ntowf_v2(&identity.nt_hash, &identity.user, &identity.domain);
    let base = hmac_md5(&key, &[&nt_windows[..16]]);
    let context = Context {
        client_challenge: nt_windows[32..40].try_into().unwrap(),
        exported_session_key: rc4(&base, &field_of(windows, 5)).try_into().unwrap(),
        // Without the server's timestamp, the client's time.
        now: u64::from_le_bytes(nt_windows[24..32].try_into().unwrap()),
        workstation: "runnervm8z2it".into(),
        target_name: target.into(),
        channel_bindings: bindings,
        single_host: blob_pair(&nt_windows, AV_SINGLE_HOST).unwrap(),
    };
    authenticate(negotiate_message, challenge_message, &identity, &context).unwrap()
}

fn otw_message_checks(round: usize) {
    let (negotiate_message, challenge_message, windows) = windows_exchange(round);
    let target = if round == 0 { "HTTP/runnervm8z2it" } else { "HTTP/10.1.0.34" };
    let ours = otws_answer(&negotiate_message, &challenge_message, &windows, "Domain\\User", "SecREt01", target, [0; 16]);
    // The payload from offset 88, no LM response with a timestamp, the
    // blob's pairs (with MsvAvSingleHost, #1024) and EOL: with the same
    // random numbers, Windows' message byte for byte, MIC and all.
    let offset = |m: &[u8], i: usize| u32::from_le_bytes(m[12 + 8 * i + 4..12 + 8 * i + 8].try_into().unwrap());
    assert_eq!(offset(&ours, 2), 88);
    assert_eq!(field_of(&ours, 0), vec![0; 24]);
    let nt_ours = field_of(&ours, 1);
    assert_eq!(nt_ours[nt_ours.len() - 8..], [0; 8], "EOL and the closing zeros");
    assert_eq!(ours, windows);
}

#[test]
fn single_host_data_is_laid_out_as_windows() {
    // Measured (#1024): 80 bytes, the integrity level at 12, the
    // machine's 64 bytes after (the same for both users).
    let lines = https_exchange();
    let elevated = blob_pair(&field_of(&lines[2], 1), AV_SINGLE_HOST).unwrap();
    let medium = blob_pair(&field_of(&lines[4], 1), AV_SINGLE_HOST).unwrap();
    let machine: [u8; 64] = elevated[16..].try_into().unwrap();
    assert_eq!(single_host_data(0x3000, &machine), elevated);
    assert_eq!(single_host_data(0x2000, &machine), medium);
}

/// `testdata/ntlm-https-windows.txt`: NEGOTIATE, CHALLENGE, the
/// elevated runner's AUTHENTICATE and its server's certificate, the
/// Medium child's AUTHENTICATE and its server's certificate.
fn https_exchange() -> Vec<Vec<u8>> {
    include_str!("testdata/ntlm-https-windows.txt").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(base64_decode).collect()
}

#[test]
fn over_https_the_channel_bindings_are_the_server_certificates() {
    let lines = https_exchange();
    for (authenticate_message, certificate) in [(&lines[2], &lines[3]), (&lines[4], &lines[5])] {
        let windows = blob_pair(&field_of(authenticate_message, 1), AV_CHANNEL_BINDINGS).unwrap();
        assert_eq!(channel_bindings(certificate).to_vec(), windows);
        // OTW's message with them: Windows' byte for byte.
        let ours = otws_answer(&lines[0], &lines[1], authenticate_message, "Domain\\User", "SecREt01", "HTTP/runnervm8z2it", channel_bindings(certificate));
        assert_eq!(&ours, authenticate_message);
    }
}

#[test]
fn a_certificate_signed_with_sha384_is_bound_with_sha384() {
    use sha2::Digest;
    // The probe's certificate with its signature algorithm made
    // sha384WithRSAEncryption (both places name it; the second is the
    // one read).
    let mut certificate = https_exchange()[3].clone();
    let sha256 = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b];
    let at = certificate.windows(9).rposition(|w| w == sha256).unwrap();
    certificate[at + 8] = 0x0c;
    assert_eq!(signature_hash(&certificate), Some(384));
    let mut data = vec![0u8; 16];
    let application = [b"tls-server-end-point:".as_slice(), &sha2::Sha384::digest(&certificate)].concat();
    data.extend_from_slice(&(application.len() as u32).to_le_bytes());
    data.extend_from_slice(&application);
    assert_eq!(channel_bindings(&certificate), md5(&[&data]));
    assert_eq!(signature_hash(&https_exchange()[3]), None, "SHA-256");
    assert_eq!(signature_hash(b"\x30\x01"), None, "not a certificate");
}

#[test]
fn names_split_as_windows_splits_them() {
    let identity = Identity::new("CORP\\alice", "x", "host");
    assert_eq!((identity.user.as_str(), identity.domain.as_str()), ("alice", "CORP"));
    // Measured: a bare name goes with the computer's name as its
    // domain, a user principal name whole with none.
    let identity = Identity::new("User", "x", "runnervm8z2it");
    assert_eq!((identity.user.as_str(), identity.domain.as_str()), ("User", "runnervm8z2it"));
    let identity = Identity::new("User@Domain.test", "x", "runnervm8z2it");
    assert_eq!((identity.user.as_str(), identity.domain.as_str()), ("User@Domain.test", ""));
}

#[test]
fn a_challenge_that_is_not_one_is_refused() {
    assert_eq!(Challenge::parse(b"NTLMSSP\0\x01\0\0\0"), None);
    assert_eq!(Challenge::parse(&negotiate()), None);
    let mut short = example_challenge();
    short.truncate(30);
    assert_eq!(Challenge::parse(&short), None);
    // A target information field past the end.
    let mut wrong = example_challenge();
    wrong[44] = 0xff;
    assert_eq!(Challenge::parse(&wrong), None);
}
