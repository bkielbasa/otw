//! WinHTTP's requests (#527) for a real program, in the headless runner:
//! `WINHTTP.EXE` and `WINHTTP32.EXE` (scripts/guests/winhttp.c, built by
//! scripts/build-winhttp-guest.sh) fetch pages synchronously (a GET, a
//! POST whose body is written after the request with WinHttpWriteData,
//! HTTPS with a certificate the drive trusts), through a named proxy and
//! through the proxy a script picks (WinHttpGetProxyForUrl, then
//! WINHTTP_OPTION_PROXY on the request), and asynchronously
//! (WINHTTP_FLAG_ASYNC: each step in the status callback, which calls the
//! next; HANDLE_CLOSING last), over HTTP and HTTPS. They answer a
//! server's 401 and a proxy's 407 with Basic credentials, by
//! WinHttpQueryAuthSchemes and WinHttpSetCredentials, by the options, and
//! from the callback (#641); talk to WebSocket echo servers over ws and
//! wss, synchronously and asynchronously (#640), and over ws through an
//! http proxy's CONNECT tunnel (#652); and ask the asynchronous
//! proxy resolver (WinHttpCreateProxyResolver, WinHttpGetProxyForUrlEx,
//! WinHttpGetProxyResult, #639).

#[path = "common/test_dir.rs"]
mod test_dir;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

const WINHTTP_EXE: &[u8] = include_bytes!("../binaries/guests/WINHTTP.EXE");
const WINHTTP32_EXE: &[u8] = include_bytes!("../binaries/guests/WINHTTP32.EXE");

/// A request's line, headers (one string) and body (by its
/// Content-Length), read a byte at a time (nothing after it is taken).
fn read_request(stream: &mut impl Read) -> Option<(String, String, String)> {
    let mut reader = BufReader::with_capacity(1, stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut length = 0usize;
    let mut head = String::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).map_or(true, |n| n == 0) || header == "\r\n" {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&header);
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    Some((line.trim_end().to_string(), head, String::from_utf8_lossy(&body).into_owned()))
}

fn ok(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// "user:pw" in Basic.
const USER_PW: &str = "Basic dXNlcjpwdw==";

/// Serve every connection on `listener` with `answer(request line,
/// headers, body)`, the whole response, and keep the request lines.
fn serve_raw(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>, answer: impl Fn(&str, &str, &str) -> String + Send + Sync + 'static) {
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (seen, answer) = (seen.clone(), answer.clone());
            std::thread::spawn(move || {
                let Some((line, head, body)) = read_request(&mut stream) else { return };
                seen.lock().unwrap().push(line.clone());
                let _ = stream.write_all(answer(&line, &head, &body).as_bytes());
                let _ = stream.flush();
            });
        }
    });
}

/// The same, answering 200 with `answer(request line, body)`.
fn serve(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>, answer: impl Fn(&str, &str) -> String + Send + Sync + 'static) {
    serve_raw(listener, seen, move |line, _, body| ok(&answer(line, body)));
}

/// A WebSocket echo over `stream`: the handshake, every data frame sent
/// back as it came, the close answered with its own status and reason.
fn echo(mut stream: impl Read + Write) {
    use otw_vm::win32::inet::websocket::{accept_for, decode, encode, CLOSE};
    let Some((_, head, _)) = read_request(&mut stream) else { return };
    let key = head.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap_or("").trim().to_string();
    let _ = write!(stream, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept_for(&key));
    let _ = stream.flush();
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        while let Ok(Some((frame, used))) = decode(&bytes) {
            bytes.drain(..used);
            let _ = stream.write_all(&encode(frame.fin, frame.opcode, &frame.payload, None));
            let _ = stream.flush();
            if frame.opcode == CLOSE {
                return;
            }
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
        }
    }
}

fn serve_ws(listener: TcpListener) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            std::thread::spawn(move || echo(stream));
        }
    });
}

/// An http proxy that only opens CONNECT tunnels (to 127.0.0.1, whatever
/// the name), keeping the CONNECT lines it got.
fn serve_tunnels(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Some((line, _, _)) = read_request(&mut stream) else { return };
                seen.lock().unwrap().push(line.clone());
                let port = line.split_whitespace().nth(1).and_then(|authority| authority.rsplit(':').next()).and_then(|p| p.parse::<u16>().ok());
                let target = match (line.starts_with("CONNECT "), port) {
                    (true, Some(port)) => std::net::TcpStream::connect(("127.0.0.1", port)).ok(),
                    _ => None,
                };
                let Some(target) = target else {
                    let _ = stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\n\r\n");
                    return;
                };
                let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let (mut up_read, mut down_write) = (stream.try_clone().unwrap(), stream);
                let (mut down_read, mut up_write) = (target.try_clone().unwrap(), target);
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut up_read, &mut up_write);
                    let _ = up_write.shutdown(std::net::Shutdown::Write);
                });
                let _ = std::io::copy(&mut down_read, &mut down_write);
                let _ = down_write.shutdown(std::net::Shutdown::Write);
            });
        }
    });
}

fn tls_config() -> Arc<rustls::ServerConfig> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let certificate = CertificateDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/server.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/server.key.der").to_vec()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    Arc::new(config)
}

fn serve_wss(listener: TcpListener) {
    let config = tls_config();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let config = config.clone();
            std::thread::spawn(move || echo(rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream)));
        }
    });
}

/// An HTTPS server (the test authority's certificate for localhost)
/// answering every request with `body`.
fn serve_tls(listener: TcpListener, body: &'static str) {
    let config = tls_config();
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
                let _ = tls.write_all(ok(body).as_bytes());
                let _ = tls.flush();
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
    serve_raw(http, direct.clone(), |line, head, body| {
        if line.starts_with("GET /auth ") {
            if head.contains(&format!("Authorization: {USER_PW}\r\n")) {
                ok("welcome user")
            } else {
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Negotiate\r\nWWW-Authenticate: Basic realm=\"otw\"\r\nContent-Length: 0\r\n\r\n".into()
            }
        } else if line.starts_with("POST /echo ") {
            ok(&format!("echo: {body}"))
        } else {
            ok("hello from OTW")
        }
    });
    let https = TcpListener::bind("127.0.0.1:0").unwrap();
    let https_port = https.local_addr().unwrap().port();
    serve_tls(https, "secret over TLS");
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    let proxied = Arc::new(Mutex::new(Vec::new()));
    serve(proxy, proxied.clone(), |line, _| format!("via proxy: {line}"));
    let auth_proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let auth_proxy_port = auth_proxy.local_addr().unwrap().port();
    serve_raw(auth_proxy, Arc::new(Mutex::new(Vec::new())), |line, head, _| {
        if head.contains(&format!("Proxy-Authorization: {USER_PW}\r\n")) {
            ok(&format!("via auth proxy: {line}"))
        } else {
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\nContent-Length: 0\r\n\r\n".into()
        }
    });
    let ws = TcpListener::bind("127.0.0.1:0").unwrap();
    let ws_port = ws.local_addr().unwrap().port();
    serve_ws(ws);
    let wss = TcpListener::bind("127.0.0.1:0").unwrap();
    let wss_port = wss.local_addr().unwrap().port();
    serve_wss(wss);
    let tunnels = TcpListener::bind("127.0.0.1:0").unwrap();
    let tunnel_port = tunnels.local_addr().unwrap().port();
    let tunnelled = Arc::new(Mutex::new(Vec::new()));
    serve_tunnels(tunnels, tunnelled.clone());
    let scripts = TcpListener::bind("127.0.0.1:0").unwrap();
    let script_url = format!("http://127.0.0.1:{}/proxy.pac", scripts.local_addr().unwrap().port());
    let script = format!("function FindProxyForURL(url, host) {{ return host == 'www.winhttp-test.example' ? 'PROXY 127.0.0.1:{proxy_port}; DIRECT' : 'DIRECT'; }}");
    serve(scripts, Arc::new(Mutex::new(Vec::new())), move |_, _| script.clone());

    let drive = test_dir::TestDir::new("winhttp");
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::create_dir_all(drive.join("ProgramData/OTW")).unwrap();
    std::fs::write(drive.join("ProgramData/OTW/ca-certificates.crt"), include_bytes!("../crates/otw-win32-net/src/win32/inet/testdata/ca.pem")).unwrap();
    std::fs::write(drive.join("OTW/WINHTTP.EXE"), WINHTTP_EXE).unwrap();
    std::fs::write(drive.join("OTW/WINHTTP32.EXE"), WINHTTP32_EXE).unwrap();
    for exe in ["WINHTTP.EXE", "WINHTTP32.EXE"] {
        proxied.lock().unwrap().clear();
        tunnelled.lock().unwrap().clear();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg(format!("{http_port} {https_port} {proxy_port} {script_url} {auth_proxy_port} {ws_port} {wss_port} {tunnel_port}"))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_TRACE_NET", "1")
            .env_remove("OTW_IDLE_EXIT")
            .env_remove("OTW_INPUT")
            .output_in_time();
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
            // #651: the server offers Negotiate before Basic; Windows lists both
            // and names Negotiate first.
            "server auth schemes: 401 17 16 0".to_string(),
            "server auth: 200 welcome user".to_string(),
            "option auth: 200 welcome user".to_string(),
            "proxy auth schemes: 407 1 1 1".to_string(),
            "proxy auth: 200 via auth proxy: GET http://www.winhttp-test.example/page HTTP/1.1".to_string(),
            "async auth: 200 welcome user".to_string(),
            "async auth order: sent 401 sent headers data read data closing".to_string(),
            "ws sync: text hello we(3) bsocket(2) binary 3(0) close 1000 bye".to_string(),
            "wss sync: text hello we(3) bsocket(2) binary 3(0) close 1000 bye".to_string(),
            // #652: ws:// through an http proxy, in its CONNECT tunnel.
            "ws proxy: text hello we(3) bsocket(2) binary 3(0) close 1000 bye".to_string(),
            format!("resolver: scheme 1 127.0.0.1:{proxy_port}; DIRECT"),
        ] {
            assert!(stdout.lines().any(|l| l == line), "{line}\n{context}");
        }
        // The receive and the send complete on their own threads, in
        // either order.
        let ws_async = stdout.lines().find(|l| l.starts_with("ws async: ")).unwrap_or("");
        assert!(ws_async.starts_with("ws async: 11 async hello(2) order: sent headers "), "{context}");
        assert!(ws_async.contains("written ") && ws_async.contains("read ") && ws_async.ends_with("closed "), "{context}");
        assert!(!stdout.contains("(not freed!)"), "{context}");
        assert_eq!(proxied.lock().unwrap().len(), 2, "{context}");
        assert_eq!(*tunnelled.lock().unwrap(), [format!("CONNECT ws.winhttp-test.example:{ws_port} HTTP/1.1")], "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
    assert!(direct.lock().unwrap().iter().any(|line| line == "POST /echo HTTP/1.1"));
    let _ = std::fs::remove_dir_all(&drive);
}
