//! Firefox's notification helper keeps a WebSocket to the push service
//! through OTW's WinHTTP (#640).
//!
//! `notification-helper.exe --profile DIR` (in Firefox's program folder)
//! reads the profile's `prefs.js` (`dom.push.userAgentID`,
//! `dom.push.serverURL`) and, while Firefox is not running, opens a
//! WebSocket to the push server with WinHTTP (a session with the user's
//! proxy, a GET with WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET,
//! WinHttpWebSocketCompleteUpgrade), sends Mozilla's push protocol's
//! `hello` (WinHttpWebSocketSend, UTF-8) and waits for messages
//! (WinHttpWebSocketReceive); a `notification` makes it close the socket
//! (WinHttpWebSocketClose) and start `firefox.exe --receive-push-messages
//! --profile DIR`. No internet is used: the profile names a local wss
//! server (a certificate of a test authority the drive trusts) that
//! answers the hello and sends a notification, and "firefox.exe" is one
//! of OTW's test programs.
//!
//! Firefox is not distributed with OTW. Put its program folder in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// What stands in for firefox.exe: one of OTW's test programs (it prints
/// its usage when started with Firefox's arguments).
const FAKE_FIREFOX: &[u8] = include_bytes!("../binaries/guests/WINHTTP.EXE");
const UAID: &str = "0123456789abcdef0123456789abcdef";

fn firefox_dir() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .find(|dir| dir.join("notification-helper.exe").is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's notification-helper.exe is not present");
    }
    found
}

fn read_head(stream: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => bytes.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The push server: the handshake, the hello answered, a notification
/// sent; what it got kept as text ("request: ...", "text: ...",
/// "close: ...").
fn push_server(seen: Arc<Mutex<Vec<String>>>) -> u16 {
    use otw_vm::win32::inet::websocket::{accept_for, decode, encode, parse_close, CLOSE, TEXT};
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let certificate = CertificateDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/server.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/server.key.der").to_vec()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let (config, seen) = (config.clone(), seen.clone());
            std::thread::spawn(move || {
                let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream);
                let head = read_head(&mut tls);
                seen.lock().unwrap().push(format!("request: {}", head.lines().next().unwrap_or("")));
                let key = head.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap_or("").trim().to_string();
                let _ = write!(tls, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_for(&key));
                let _ = tls.flush();
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    while let Ok(Some((frame, used))) = decode(&bytes) {
                        bytes.drain(..used);
                        if frame.opcode == CLOSE {
                            let (status, _) = parse_close(&frame.payload);
                            seen.lock().unwrap().push(format!("close: {status}"));
                            let _ = tls.write_all(&encode(true, CLOSE, &frame.payload, None));
                            let _ = tls.flush();
                            return;
                        }
                        let text = String::from_utf8_lossy(&frame.payload).into_owned();
                        seen.lock().unwrap().push(format!("text: {text}"));
                        if text.contains("\"messageType\":\"hello\"") {
                            let hello = format!("{{\"messageType\":\"hello\",\"uaid\":\"{UAID}\",\"status\":200,\"use_webpush\":true,\"broadcasts\":{{}}}}");
                            let notification = "{\"messageType\":\"notification\",\"channelID\":\"6f6b6f6b-6f6b-4f6b-8f6b-6f6b6f6b6f6b\",\"version\":\"1\",\"data\":\"\"}";
                            let _ = tls.write_all(&encode(true, TEXT, hello.as_bytes(), None));
                            let _ = tls.write_all(&encode(true, TEXT, notification.as_bytes(), None));
                            let _ = tls.flush();
                        }
                    }
                    match tls.read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => bytes.extend_from_slice(&buffer[..count]),
                    }
                }
            });
        }
    });
    port
}

#[test]
#[ignore = "runs Firefox's notification helper (a real program); `make test-real`"]
fn the_notification_helper_says_hello_over_a_websocket_and_starts_firefox_on_a_notification() {
    let Some(firefox) = firefox_dir() else { return };
    let drive = std::env::temp_dir().join(format!("otw-notification-helper-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    let program = drive.join("Program Files/Mozilla Firefox");
    std::fs::create_dir_all(&program).unwrap();
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/ca.pem")).unwrap();
    for entry in std::fs::read_dir(&firefox).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name == "notification-helper.exe" || name.starts_with("vcruntime140") || name.starts_with("msvcp140") {
            std::fs::copy(entry.path(), program.join(entry.file_name())).unwrap();
        }
    }
    std::fs::write(program.join("firefox.exe"), FAKE_FIREFOX).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = push_server(seen.clone());
    // The profile: Firefox's folder, the push service's user and server.
    let profile = drive.join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("compatibility.ini"), "[Compatibility]\r\nLastVersion=0\r\nLastPlatformDir=C:\\Program Files\\Mozilla Firefox\r\nLastAppDir=C:\\Program Files\\Mozilla Firefox\\browser\r\n").unwrap();
    std::fs::write(
        profile.join("prefs.js"),
        format!("// Mozilla User Preferences\r\nuser_pref(\"dom.push.serverURL\", \"wss://localhost:{port}/\");\r\nuser_pref(\"dom.push.userAgentID\", \"{UAID}\");\r\n"),
    )
    .unwrap();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(program.join("notification-helper.exe"))
        .arg("--args")
        .arg("--profile C:\\profile")
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_TRACE_NET", "1")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("otw-vm runs");
    let collect = |mut from: Box<dyn Read + Send>| {
        let text = Arc::new(Mutex::new(String::new()));
        let kept = text.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(count) = from.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                kept.lock().unwrap().push_str(&String::from_utf8_lossy(&buffer[..count]));
            }
        });
        text
    };
    let stdout = collect(Box::new(child.stdout.take().unwrap()));
    let stderr = collect(Box::new(child.stderr.take().unwrap()));
    // The helper goes on waiting for its stop event: it is stopped once
    // Firefox was started (or after a minute).
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        if stdout.lock().unwrap().contains("starting Firefox") && seen.lock().unwrap().iter().any(|s| s.starts_with("close: ")) {
            std::thread::sleep(Duration::from_secs(3));
            break;
        }
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = child.kill();
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(300));
    let stdout = stdout.lock().unwrap().clone();
    let stderr = stderr.lock().unwrap().clone();
    let got = seen.lock().unwrap().clone();
    let context = format!("server: {got:#?}\nstdout:\n{stdout}\nstderr:\n{}", stderr.lines().rev().take(200).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
    println!("server: {got:#?}\nstdout:\n{stdout}");
    // The upgrade, the hello with the profile's user, the notification
    // taken, a normal close, and Firefox started for the profile.
    assert!(got.first().is_some_and(|r| r.starts_with("request: GET / HTTP/1.1")), "{context}");
    assert!(got.iter().any(|r| r.starts_with("text: ") && r.contains("\"messageType\":\"hello\"") && r.contains(UAID)), "{context}");
    assert!(got.iter().any(|r| r == "close: 1000"), "{context}");
    assert!(stdout.contains("Notification received - starting Firefox"), "{context}");
    // "firefox.exe" (OTW's test program) started: its usage, for
    // Firefox's arguments.
    assert!(stdout.contains("usage: WINHTTP.EXE"), "{context}");
    let _ = std::fs::remove_dir_all(&drive);
}
