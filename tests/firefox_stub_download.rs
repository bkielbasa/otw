//! Firefox's stub installer downloads Firefox through OTW's WinINet (#75).
//!
//! The stub's InetBgDL plug-in (32-bit) opens a session with the user's
//! proxy settings (INTERNET_OPEN_TYPE_PRECONFIG) and calls
//! `InternetOpenUrlW("https://download.mozilla.org/?os=win64&...")` with a
//! `Range` header, reads the length (`HttpQueryInfoW(CONTENT_LENGTH |
//! FLAG_NUMBER)`) and the body in a loop. No internet is used: the user's
//! proxy is a local one here, which opens the CONNECT tunnels itself and
//! answers inside them over TLS, as download.mozilla.org (a redirect to
//! the CDN) and the CDN (the full installer, `Firefox Setup.exe`), with a
//! certificate of a test authority the drive trusts
//! (`C:\ProgramData\OTW\ca-certificates.crt`).
//!
//! The installers are not distributed with OTW. Put `Firefox
//! Installer.exe` and `Firefox Setup.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{
    cell::RefCell,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const STUB: &str = "Firefox Installer.exe";
const FULL: &str = "Firefox Setup.exe";
const CDN: &str = "download-installer.cdn.mozilla.net";

fn find(name: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

/// A request's head (up to the blank line).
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

/// What the local proxy saw and served.
#[derive(Default)]
struct Seen {
    requests: Mutex<Vec<String>>,
    served: AtomicU64,
}

/// Answer one request inside a tunnel to `host`.
fn answer(host: &str, stream: &mut impl Write, head: &str, full: &[u8], seen: &Seen) {
    let line = head.lines().next().unwrap_or("").to_string();
    seen.requests.lock().unwrap().push(format!("{host}: {line}"));
    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    if host == "download.mozilla.org" {
        let location = format!("https://{CDN}/pub/firefox/releases/0/win64/en-US/Firefox%20Setup%200.exe");
        let _ = write!(stream, "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n");
    } else if host == CDN {
        let from = header("Range").and_then(|r| r.strip_prefix("bytes=").and_then(|r| r.trim_end_matches('-').parse::<usize>().ok())).unwrap_or(0).min(full.len());
        let body = &full[from..];
        let status = if from > 0 {
            format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}", full.len() - 1, full.len())
        } else {
            "200 OK".to_string()
        };
        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/x-msdos-program\r\nContent-Length: {}\r\n\r\n", body.len());
        for piece in body.chunks(64 * 1024) {
            if stream.write_all(piece).is_err() {
                return;
            }
            seen.served.fetch_add(piece.len() as u64, Ordering::SeqCst);
        }
        let _ = stream.flush();
    } else {
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    }
}

/// The user's proxy: CONNECT tunnels answered here over TLS.
fn proxy(full: Arc<Vec<u8>>, seen: Arc<Seen>) -> u16 {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let certificate = CertificateDer::from(include_bytes!("../src/win32/inet/testdata/mozilla.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("../src/win32/inet/testdata/mozilla.key.der").to_vec()));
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
            let (config, full, seen) = (config.clone(), full.clone(), seen.clone());
            std::thread::spawn(move || {
                let head = read_head(&mut stream);
                let line = head.lines().next().unwrap_or("").to_string();
                let Some(authority) = line.strip_prefix("CONNECT ").and_then(|rest| rest.split(' ').next()) else {
                    seen.requests.lock().unwrap().push(format!("proxy: {line}"));
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    return;
                };
                let host = authority.split(':').next().unwrap_or("").to_string();
                let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let connection = rustls::ServerConnection::new(config).unwrap();
                let mut tls = rustls::StreamOwned::new(connection, stream);
                let head = read_head(&mut tls);
                if head.is_empty() {
                    seen.requests.lock().unwrap().push(format!("{host}: no request (TLS failed?)"));
                    return;
                }
                answer(&host, &mut tls, &head, &full, &seen);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
    port
}

#[test]
#[ignore = "runs Firefox's stub installer and its download (minutes); `make test-real`"]
fn the_stub_installer_downloads_firefox_through_a_proxy_over_tls() {
    let (Some(stub), Some(full)) = (find(STUB), find(FULL)) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    let drive = std::env::temp_dir().join(format!("otw-firefox-stub-dl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::copy(&stub, drive.join(STUB)).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../src/win32/inet/testdata/ca.pem")).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);

    let full = Arc::new(std::fs::read(&full).unwrap());
    let seen = Arc::new(Seen::default());
    let port = proxy(full.clone(), seen.clone());
    let settings = otw_vm::win32::netcfg::proxy::ProxySettings { enabled: true, server: Some(format!("127.0.0.1:{port}")), ..Default::default() };
    settings.save_user("HKEY_USERS\\.DEFAULT");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{STUB}");
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\"").as_bytes(), shared).unwrap();

    // The stub cannot end on its own yet: OTW's WinVerifyTrust rejects the
    // downloaded installer (#141), and after the "couldn't be installed"
    // box the stub hangs (#142). So the test ends from the proxy's side:
    // it passes once both requests were seen and the whole file was
    // served, and fails after 10 minutes without that.
    let (watched, size, drive_dir) = (seen.clone(), full.len() as u64, drive.clone());
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let requests = watched.requests.lock().unwrap().clone();
            let served = watched.served.load(Ordering::SeqCst);
            let asked = requests.iter().any(|r| r.starts_with("download.mozilla.org: GET /?"));
            let followed = requests.iter().any(|r| r.starts_with(&format!("{CDN}: GET /pub/")));
            if asked && followed && served >= size {
                eprintln!("requests: {requests:#?}");
                eprintln!("served {served} of {size} bytes in {:?}", start.elapsed());
                let _ = std::fs::remove_dir_all(&drive_dir);
                std::process::exit(0);
            }
            if start.elapsed() > std::time::Duration::from_secs(600) {
                eprintln!("requests: {requests:#?}");
                eprintln!("FAILED after 10 minutes: asked {asked}, redirect followed {followed}, served {served} of {size} bytes");
                std::process::exit(1);
            }
        }
    });
    let result = vm.run().expect("exits cleanly");
    panic!(
        "the stub ended (exit code {}) before its download was served: {:#?}",
        result.exit_code,
        seen.requests.lock().unwrap()
    );
}
