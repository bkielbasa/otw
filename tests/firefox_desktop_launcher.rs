//! Firefox's desktop launcher downloads and starts the stub installer
//! through OTW's WinHTTP (#527).
//!
//! `desktop-launcher\desktop-launcher.exe` (in Firefox's program folder)
//! looks for an installed Firefox (`SOFTWARE\Mozilla\Mozilla Firefox`) and,
//! finding none, fetches
//! `https://download.mozilla.org/?os=win64&lang=en-US&product=firefox-stub`
//! with WinHTTP: a session with WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY and
//! WINHTTP_FLAG_SECURE_DEFAULTS (asynchronous), the request's steps made
//! from its status callback (SENDREQUEST_COMPLETE, HEADERS_AVAILABLE,
//! DATA_AVAILABLE, READ_COMPLETE), the body written to `%TEMP%\fx....exe`,
//! which it then starts (ShellExecuteEx). No internet is used: the user's
//! proxy is a local one that answers inside its CONNECT tunnels over TLS,
//! as download.mozilla.org (a redirect to the CDN) and the CDN (a small
//! program of OTW's as "the installer"), with a certificate of a test
//! authority the drive trusts.
//!
//! Firefox is not distributed with OTW. Put its program folder in
//! `binaries/apps/`, or name it in `OTW_FIREFOX_DIR`, to run this test.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// What the CDN serves as the installer: one of OTW's test programs.
const PAYLOAD: &[u8] = include_bytes!("../binaries/guests/WINHTTP32.EXE");
const CDN: &str = "download-installer.cdn.mozilla.net";

fn launcher() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = std::env::var_os("OTW_FIREFOX_DIR")
        .map(PathBuf::from)
        .into_iter()
        .chain([root.join("binaries/apps/Mozilla Firefox"), root.join("Mozilla Firefox")])
        .map(|dir| dir.join("desktop-launcher").join("desktop-launcher.exe"))
        .find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: Firefox's desktop-launcher\\desktop-launcher.exe is not present");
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

/// The user's proxy: CONNECT tunnels answered here over TLS.
fn proxy(seen: Arc<Mutex<Vec<String>>>) -> u16 {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let certificate = CertificateDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/mozilla.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/mozilla.key.der").to_vec()));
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
            let Ok(mut stream): Result<TcpStream, _> = stream else { break };
            let (config, seen) = (config.clone(), seen.clone());
            std::thread::spawn(move || {
                let head = read_head(&mut stream);
                let line = head.lines().next().unwrap_or("").to_string();
                let Some(authority) = line.strip_prefix("CONNECT ").and_then(|rest| rest.split(' ').next()) else {
                    seen.lock().unwrap().push(format!("proxy: {line}"));
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    return;
                };
                let host = authority.split(':').next().unwrap_or("").to_string();
                let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream);
                let head = read_head(&mut tls);
                let line = head.lines().next().unwrap_or("").to_string();
                seen.lock().unwrap().push(format!("{host}: {line}"));
                if host == "download.mozilla.org" {
                    let location = format!("https://{CDN}/pub/firefox/releases/0/win32/en-US/Firefox%20Installer.exe");
                    let _ = write!(tls, "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n");
                } else {
                    let _ = write!(tls, "HTTP/1.1 200 OK\r\nContent-Type: application/x-msdos-program\r\nContent-Length: {}\r\n\r\n", PAYLOAD.len());
                    let _ = tls.write_all(PAYLOAD);
                }
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    port
}

#[test]
#[ignore = "runs Firefox's desktop launcher (a real program); `make test-real`"]
fn the_desktop_launcher_downloads_the_installer_asynchronously_and_starts_it() {
    let Some(launcher) = launcher() else { return };
    let drive = std::env::temp_dir().join(format!("otw-desktop-launcher-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::copy(&launcher, drive.join("OTW/desktop-launcher.exe")).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/ca.pem")).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let port = proxy(seen.clone());
    // The user's proxy (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY reads it).
    std::env::set_var("OTW_DRIVE_C", &drive);
    let settings = otw_vm::win32::netcfg::proxy::ProxySettings { enabled: true, server: Some(format!("127.0.0.1:{port}")), ..Default::default() };
    settings.save_user("HKEY_USERS\\.DEFAULT");
    settings.save_user("HKEY_CURRENT_USER");

    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/desktop-launcher.exe"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_TRACE_NET", "1")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT")
        .output()
        .expect("otw-vm runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let requests = seen.lock().unwrap().clone();
    let context = format!("requests: {requests:#?}\nstdout:\n{stdout}\nstderr:\n{stderr}");
    // Through the proxy: the stub's address, then the CDN it redirects to.
    assert!(requests.iter().any(|r| r.starts_with("download.mozilla.org: GET /?") && r.contains("product=firefox-stub")), "{context}");
    assert!(requests.iter().any(|r| r.starts_with(&format!("{CDN}: GET /pub/"))), "{context}");
    // The download, whole, in TEMP, and started.
    let mut downloads: Vec<PathBuf> = std::fs::read_dir(drive.join("TEMP"))
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))).collect())
        .unwrap_or_default();
    assert_eq!(downloads.len(), 1, "{context}");
    assert_eq!(std::fs::read(downloads.pop().unwrap()).unwrap(), PAYLOAD, "{context}");
    assert!(stdout.contains("Firefox installer successfully downloaded"), "{context}");
    assert!(stdout.contains("Firefox installer launched"), "{context}");
    // Every step through the status callback, none failing.
    assert!(!stderr.contains("status 0x200000"), "a REQUEST_ERROR: {context}");
    assert!(stderr.contains("status 0x20000\n"), "HEADERS_AVAILABLE: {context}");
    assert!(stderr.contains("status 0x40000 (0)"), "the body's end: DATA_AVAILABLE with 0: {context}");
    let _ = std::fs::remove_dir_all(&drive);
}
