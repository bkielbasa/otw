//! WinHTTP's requests (#527) for a real program, in the headless runner:
//! `WINHTTP.EXE` and `WINHTTP32.EXE` (scripts/guests/winhttp.c, built by
//! scripts/build-winhttp-guest.sh) fetch pages synchronously (a GET, a
//! POST whose body is written after the request with WinHttpWriteData,
//! HTTPS with a certificate the drive trusts), through a named proxy and
//! through the proxy a script picks (WinHttpGetProxyForUrl, then
//! WINHTTP_OPTION_PROXY on the request), and asynchronously
//! (WINHTTP_FLAG_ASYNC: each step in the status callback, which calls the
//! next; HANDLE_CLOSING last), over HTTP and HTTPS.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

const WINHTTP_EXE: &[u8] = include_bytes!("../binaries/guests/WINHTTP.EXE");
const WINHTTP32_EXE: &[u8] = include_bytes!("../binaries/guests/WINHTTP32.EXE");

/// A request's line, head and body (by its Content-Length).
fn read_request(stream: &mut impl Read) -> Option<(String, String)> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).map_or(true, |n| n == 0) || header == "\r\n" {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some((line.trim_end().to_string(), String::from_utf8_lossy(&body).into_owned()))
}

fn respond(stream: &mut impl Write, body: &str) {
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = stream.flush();
}

/// Serve every connection on `listener` with `answer(request line, body)`,
/// and keep the request lines.
fn serve(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>, answer: impl Fn(&str, &str) -> String + Send + Sync + 'static) {
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (seen, answer) = (seen.clone(), answer.clone());
            std::thread::spawn(move || {
                let Some((line, body)) = read_request(&mut stream) else { return };
                seen.lock().unwrap().push(line.clone());
                respond(&mut stream, &answer(&line, &body));
            });
        }
    });
}

/// An HTTPS server (the test authority's certificate for localhost)
/// answering every request with `body`.
fn serve_tls(listener: TcpListener, body: &'static str) {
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
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let config = config.clone();
            std::thread::spawn(move || {
                let connection = rustls::ServerConnection::new(config).unwrap();
                let mut tls = rustls::StreamOwned::new(connection, stream);
                if read_request(&mut tls).is_none() {
                    return;
                }
                respond(&mut tls, body);
                tls.conn.send_close_notify();
                let _ = tls.flush();
            });
        }
    });
}

#[test]
fn a_program_fetches_pages_synchronously_and_asynchronously_directly_and_through_proxies() {
    let http = TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = http.local_addr().unwrap().port();
    let direct = Arc::new(Mutex::new(Vec::new()));
    serve(http, direct.clone(), |line, body| if line.starts_with("POST /echo ") { format!("echo: {body}") } else { "hello from OTW".into() });
    let https = TcpListener::bind("127.0.0.1:0").unwrap();
    let https_port = https.local_addr().unwrap().port();
    serve_tls(https, "secret over TLS");
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    let proxied = Arc::new(Mutex::new(Vec::new()));
    serve(proxy, proxied.clone(), |line, _| format!("via proxy: {line}"));
    let scripts = TcpListener::bind("127.0.0.1:0").unwrap();
    let script_url = format!("http://127.0.0.1:{}/proxy.pac", scripts.local_addr().unwrap().port());
    let script = format!("function FindProxyForURL(url, host) {{ return host == 'www.winhttp-test.example' ? 'PROXY 127.0.0.1:{proxy_port}' : 'DIRECT'; }}");
    serve(scripts, Arc::new(Mutex::new(Vec::new())), move |_, _| script.clone());

    let drive = std::env::temp_dir().join(format!("otw-winhttp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/ca.pem")).unwrap();
    std::fs::write(drive.join("OTW/WINHTTP.EXE"), WINHTTP_EXE).unwrap();
    std::fs::write(drive.join("OTW/WINHTTP32.EXE"), WINHTTP32_EXE).unwrap();
    for exe in ["WINHTTP.EXE", "WINHTTP32.EXE"] {
        proxied.lock().unwrap().clear();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg(format!("{http_port} {https_port} {proxy_port} {script_url}"))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_TRACE_NET", "1")
            .env_remove("OTW_IDLE_EXIT")
            .env_remove("OTW_INPUT")
            .output()
            .expect("otw-vm runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{stderr}");
        for line in [
            "sync http: 200 hello from OTW".to_string(),
            "sync post: 200 echo: posted through WinHTTP".to_string(),
            "sync https: 200 secret over TLS".to_string(),
            "named proxy: 200 via proxy: GET http://www.winhttp-test.example/page HTTP/1.1".to_string(),
            "script proxy: 200 via proxy: GET http://www.winhttp-test.example/page HTTP/1.1".to_string(),
            "async http: 200 hello from OTW".to_string(),
            "async http order: sent headers data read data closing".to_string(),
            "async https: 200 secret over TLS".to_string(),
            "async https order: sent headers data read data closing".to_string(),
        ] {
            assert!(stdout.lines().any(|l| l == line), "{line}\n{context}");
        }
        assert_eq!(proxied.lock().unwrap().len(), 2, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
    assert!(direct.lock().unwrap().iter().any(|line| line == "POST /echo HTTP/1.1"));
    let _ = std::fs::remove_dir_all(&drive);
}
