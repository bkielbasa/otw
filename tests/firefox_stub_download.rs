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
//! Then the stub checks the download's Authenticode signature
//! (WinVerifyTrust and its CertCheck plug-in's signer names, #141) and
//! runs it: the full installer installs Firefox.
//!
//! The installers are not distributed with OTW. Put `Firefox
//! Installer.exe` and `Firefox Setup.exe` in the repository root or in
//! `binaries/apps/` (or in the folder of the `Firefox Setup.exe` that
//! `OTW_FIREFOX_SETUP` names) to run this test.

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
    // Or next to the full installer `OTW_FIREFOX_SETUP` names.
    let beside = std::env::var_os("OTW_FIREFOX_SETUP").and_then(|setup| PathBuf::from(setup).parent().map(|dir| dir.join(name)));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().chain(beside).find(|path| path.is_file());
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

/// Files named `name` under `dir`, outside the program folders (the
/// stub downloads into its `$PLUGINSDIR`, in the user's TEMP).
fn find_on_drive(dir: &std::path::Path, name: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if entry.file_name() != "Program Files" && entry.file_name() != "Program Files (x86)" {
                find_on_drive(&path, name, out);
            }
        } else if entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            out.push(path);
        }
    }
}

/// End the test binary from the watcher thread: the stub's VM runs on the
/// test's own thread and cannot be stopped, so the watcher exits the
/// process. libtest never gets to print its lines then, so this prints
/// them, past its output capture (which would drop what is printed with
/// `eprintln!` here when the process exits): a full check that looks for
/// `test ... ok` and `test result:` would otherwise see the binary end
/// with neither and take it for a hang or a crash (#386).
fn end_test(passed: bool, details: &str) -> ! {
    let verdict = if passed { "ok" } else { "FAILED" };
    let mut out = std::io::stdout().lock();
    let _ = write!(
        out,
        "{details}\ntest the_stub_installer_downloads_verifies_and_installs_firefox ... {verdict}\n\ntest result: {verdict}. {} passed; {} failed; 0 ignored; 0 measured; 0 filtered out (ended by its watcher)\n\n",
        passed as u8,
        !passed as u8
    );
    let _ = out.flush();
    std::process::exit(if passed { 0 } else { 1 });
}

#[test]
#[ignore = "runs Firefox's stub installer, its download and the full installer (many minutes); `make test-real`"]
fn the_stub_installer_downloads_verifies_and_installs_firefox() {
    let (Some(stub), Some(full)) = (find(STUB), find(FULL)) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    let drive = std::env::temp_dir().join(format!("otw-firefox-stub-dl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::copy(&stub, drive.join(STUB)).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/ca.pem")).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    // WinVerifyTrust says what it found (#141).
    std::env::set_var("OTW_TRACE_TRUST", "1");

    let full = Arc::new(std::fs::read(&full).unwrap());
    let seen = Arc::new(Seen::default());
    let port = proxy(full.clone(), seen.clone());
    let settings = otw_vm::win32::netcfg::proxy::ProxySettings { enabled: true, server: Some(format!("127.0.0.1:{port}")), ..Default::default() };
    settings.save_user("HKEY_USERS\\.DEFAULT");

    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{STUB}");
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\"").as_bytes(), shared).unwrap();

    // The stub downloads the full installer into its plug-ins folder
    // (`download.exe`), checks its signature (WinVerifyTrust: Mozilla's,
    // through DigiCert, to a root OTW trusts for code signing, #141) and
    // its signer's names (CertCheck), and only then writes `config.ini`
    // and runs it (`/LaunchedFromStub /INI=...`). The full installer
    // installs Firefox where config.ini says and writes `install.log`
    // there when it is done. The test passes once that install is
    // finished (Firefox's files and its install.log in the folder the
    // stub chose) and the stub saw it finish: it deleted the download.
    // Had the signature check failed, the stub would have said "couldn't
    // be installed" without running it.
    //
    // The stub itself waits 240 s (2400 ticks of its 100 ms timer) for
    // that install.log. The full installer's 7-Zip self-extractor used to
    // unpack for about four minutes under this runner, and the stub gave
    // up just before the install was done; since #147 it takes under a
    // minute (`firefox_sfx_speed.rs`).
    let (watched, size, drive_dir) = (seen.clone(), full.len() as u64, drive.clone());
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut downloaded_to: Option<PathBuf> = None;
        let mut installed_at: Option<std::time::Duration> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let requests = watched.requests.lock().unwrap().clone();
            let served = watched.served.load(Ordering::SeqCst);
            let asked = requests.iter().any(|r| r.starts_with("download.mozilla.org: GET /?"));
            let followed = requests.iter().any(|r| r.starts_with(&format!("{CDN}: GET /pub/")));
            if downloaded_to.is_none() {
                let mut found = Vec::new();
                find_on_drive(&drive_dir, "download.exe", &mut found);
                downloaded_to = found.into_iter().next();
            }
            // The install folder is config.ini's InstallDirectoryPath (per
            // user or per machine, as the stub decided).
            let mut logs = Vec::new();
            find_on_drive(&drive_dir, "install.log", &mut logs);
            find_on_drive(&drive_dir.join("Program Files"), "install.log", &mut logs);
            let installed = logs.into_iter().find(|log| log.parent().is_some_and(|dir| dir.join("firefox.exe").is_file() && dir.join("xul.dll").is_file()));
            if asked && followed && served >= size {
                if let Some(log) = &installed {
                    // The stub's own verdict: it deletes the download once
                    // it saw the install finish (#147). Given up waiting,
                    // it cannot: the installer still runs from that file.
                    let stub_done = downloaded_to.as_ref().is_some_and(|path| !path.exists());
                    let at = *installed_at.get_or_insert_with(|| start.elapsed());
                    if stub_done || start.elapsed() > at + std::time::Duration::from_secs(120) {
                        let details = format!("requests: {requests:#?}\nserved {served} of {size} bytes; Firefox installed ({}) after {at:?}; the stub saw it: {stub_done}", log.display());
                        let _ = std::fs::remove_dir_all(&drive_dir);
                        end_test(stub_done, &details);
                    }
                }
            }
            if start.elapsed() > std::time::Duration::from_secs(1800) {
                end_test(false, &format!("requests: {requests:#?}\nFAILED after 30 minutes: asked {asked}, redirect followed {followed}, served {served} of {size} bytes, downloaded to {downloaded_to:?}, installed {installed:?}"));
            }
        }
    });
    let result = vm.run().expect("exits cleanly");
    // The watcher ends the test, either way. The stub may end first: when
    // it gave up waiting (and said so in its box, answered OK headless,
    // #142), the installer it started goes on in processes of its own.
    eprintln!("the stub ended (exit code {}); the installer it started goes on", result.exit_code);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
