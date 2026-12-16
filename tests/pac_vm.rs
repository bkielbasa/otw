//! Proxy auto-config (#42) for a real program, in the headless runner:
//! `PAC.EXE` and `PAC32.EXE` (scripts/guests/pac.c, built by
//! scripts/build-pac-guest.sh) ask WinHTTP which proxy a script served
//! over HTTP picks for a page (WinHttpGetProxyForUrl, as Qt's system
//! proxy does), then fetch the page with WinINet and the user's settings,
//! whose AutoConfigURL is the same script: the request must reach the
//! proxy the script named, as a proxy request for the whole URL.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
};

const PAC_EXE: &[u8] = include_bytes!("../binaries/guests/PAC.EXE");
const PAC32_EXE: &[u8] = include_bytes!("../binaries/guests/PAC32.EXE");

/// Serve every connection on `listener` with `answer(request line)`, and
/// keep the request lines.
fn serve(listener: TcpListener, seen: Arc<Mutex<Vec<String>>>, answer: impl Fn(&str) -> String + Send + 'static) {
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            // The rest of the head.
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).map_or(true, |n| n == 0) || header == "\r\n" {
                    break;
                }
            }
            let line = line.trim_end().to_string();
            seen.lock().unwrap().push(line.clone());
            let body = answer(&line);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
}

#[test]
fn programs_get_the_proxy_a_script_picks_and_go_through_it() {
    // The proxy: answers with the request line it got.
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    let proxied = Arc::new(Mutex::new(Vec::new()));
    serve(proxy, proxied.clone(), |line| format!("via proxy: {line}"));
    // The script's server.
    let scripts = TcpListener::bind("127.0.0.1:0").unwrap();
    let script_url = format!("http://127.0.0.1:{}/proxy.pac", scripts.local_addr().unwrap().port());
    let fetched = Arc::new(Mutex::new(Vec::new()));
    let script = format!(
        "function FindProxyForURL(url, host) {{\n\
         \x20 if (isPlainHostName(host) || isInNet(host, '10.0.0.0', '255.0.0.0')) return 'DIRECT';\n\
         \x20 if (dnsDomainIs(host, '.pac-test.example') && shExpMatch(url, 'http://*/page*'))\n\
         \x20   return 'PROXY 127.0.0.1:{proxy_port}; DIRECT';\n\
         \x20 return 'DIRECT';\n}}\n"
    );
    serve(scripts, fetched.clone(), move |_| script.clone());

    let drive = std::env::temp_dir().join(format!("otw-pac-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW/PAC.EXE"), PAC_EXE).unwrap();
    std::fs::write(drive.join("OTW/PAC32.EXE"), PAC32_EXE).unwrap();
    // The page's name, for isInNet (which resolves it): the hosts file's.
    let etc = drive.join("WINDOWS/System32/drivers/etc");
    std::fs::create_dir_all(&etc).unwrap();
    std::fs::write(etc.join("hosts"), "127.0.0.1 localhost\n192.0.2.10 www.pac-test.example\n").unwrap();
    // The user's settings: the script, no proxy named. (The runner's
    // user is the legacy one, `.DEFAULT`.)
    std::env::set_var("OTW_DRIVE_C", &drive);
    let settings = otw_vm::win32::netcfg::proxy::ProxySettings { enabled: false, server: None, bypass: None, autoconfig: Some(script_url.clone()) };
    settings.save_user("HKEY_USERS\\.DEFAULT");

    let page = "http://www.pac-test.example/page";
    for exe in ["PAC.EXE", "PAC32.EXE"] {
        proxied.lock().unwrap().clear();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .arg("--args")
            .arg(format!("{script_url} {page}"))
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
        assert!(stdout.contains(&format!("ie: autoconfig={script_url}")), "{context}");
        // WinHTTP: the script's proxy, the list ended at DIRECT.
        assert!(stdout.contains(&format!("winhttp: access=3 proxy=127.0.0.1:{proxy_port}")), "{context}");
        // WinINet: through that proxy, with the whole URL.
        assert!(stdout.contains(&format!("wininet: via proxy: GET {page} HTTP/1.1")), "{context}");
        assert_eq!(*proxied.lock().unwrap(), [format!("GET {page} HTTP/1.1")], "{context}");
        assert!(fetched.lock().unwrap().iter().all(|line| line == "GET /proxy.pac HTTP/1.1"), "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
    let _ = std::fs::remove_dir_all(&drive);
}
