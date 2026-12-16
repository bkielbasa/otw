//! Proxy auto-config scripts fetched and run for the client (#42): a
//! script's address (`AutoConfigURL`, a program's own, or WPAD's) to its
//! text, kept a few minutes as Windows' WinHTTP auto-proxy service keeps
//! it, then its answer for a URL (`pac`). WinHTTP's
//! WinHttpGetProxyForUrl and WinINet's sessions with the user's settings
//! both come here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::time::Duration;

use super::client::{self, Proxy, Settings};
use super::http::Headers;
use super::url::HttpUrl;
use crate::win32::pac;

/// WinHTTP's errors for auto-proxy.
pub const ERROR_BAD_AUTO_PROXY_SCRIPT: u32 = 12166;
pub const ERROR_UNABLE_TO_DOWNLOAD_SCRIPT: u32 = 12167;
pub const ERROR_AUTODETECTION_FAILED: u32 = 12180;

/// How long a script is kept (seconds), and the most of one read.
const KEEP_SECS: i64 = 300;
const SCRIPT_LIMIT: usize = 1 << 20;

/// Scripts fetched: address to (text, until when).
static SCRIPTS: std::sync::Mutex<BTreeMap<String, (String, i64)>> = std::sync::Mutex::new(BTreeMap::new());

fn scripts() -> std::sync::MutexGuard<'static, BTreeMap<String, (String, i64)>> {
    SCRIPTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Forget the scripts kept (WinHttpResetAutoProxy).
pub fn forget() {
    scripts().clear();
}

/// A script's text: kept, or fetched from `url` (http, https or file).
pub fn script(url: &str, program: &str, timeout: Duration) -> Result<String, u32> {
    let now = crate::win32::clock::now_secs();
    if let Some((text, until)) = scripts().get(url) {
        if *until > now {
            return Ok(text.clone());
        }
    }
    let text = download(url, program, timeout)?;
    scripts().insert(url.to_string(), (text.clone(), now + KEEP_SECS));
    Ok(text)
}

fn download(url: &str, program: &str, timeout: Duration) -> Result<String, u32> {
    let trace = std::env::var_os("OTW_TRACE_NET").is_some();
    if let Some(path) = url.strip_prefix("file://") {
        // file:///C:/proxy.pac, file://C:/proxy.pac
        let path = path.trim_start_matches('/').replace('/', "\\");
        let host = crate::win32::crt::host_path(path.as_bytes()).ok_or(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT)?;
        let bytes = std::fs::read(&host).map_err(|_| ERROR_UNABLE_TO_DOWNLOAD_SCRIPT)?;
        return Ok(String::from_utf8_lossy(&bytes[..bytes.len().min(SCRIPT_LIMIT)]).into_owned());
    }
    let parsed = HttpUrl::parse(url).map_err(|_| ERROR_UNABLE_TO_DOWNLOAD_SCRIPT)?;
    let mut headers = Headers::default();
    headers.set("User-Agent", "Mozilla/4.0 (compatible; Win32; WinHttp.AutoProxy.1)");
    headers.set("Accept", "*/*");
    let request = client::Request { verb: "GET".into(), url: parsed, version: "HTTP/1.1".into(), headers, body: Vec::new() };
    // The script is fetched directly, never through a proxy it names.
    let settings = Settings { proxy: Proxy::Direct, connect_timeout: timeout, receive_timeout: timeout, program: program.into(), ..Settings::default() };
    let mut response = client::exchange(request, &settings).map_err(|code| {
        if trace {
            eprintln!("[pac] {url}: failed ({code})");
        }
        ERROR_UNABLE_TO_DOWNLOAD_SCRIPT
    })?;
    if response.head.status / 100 != 2 {
        if trace {
            eprintln!("[pac] {url}: {}", response.head.status);
        }
        return Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT);
    }
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        let count = response.body.read(&mut buffer).map_err(|_| ERROR_UNABLE_TO_DOWNLOAD_SCRIPT)?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > SCRIPT_LIMIT {
            return Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT);
        }
    }
    if trace {
        eprintln!("[pac] {url}: {} bytes", bytes.len());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The script at `script_url` run for `url`: WinHTTP's proxy list
/// (`pac::proxy_list`), None to go directly; a WinHTTP error when the
/// script cannot be fetched or run.
pub fn proxy_list_for(script_url: &str, url: &str, program: &str, timeout: Duration) -> Result<Option<String>, u32> {
    proxy_list_with(script_url, url, false, program, timeout)
}

/// The same, the host given to the script in lower case when `lowercase`
/// (WINHTTP_AUTOPROXY_HOST_LOWERCASE).
pub fn proxy_list_with(script_url: &str, url: &str, lowercase: bool, program: &str, timeout: Duration) -> Result<Option<String>, u32> {
    let text = script(script_url, program, timeout)?;
    let host = pac::url_host(url).unwrap_or_default();
    let host = if lowercase { host.to_lowercase() } else { host };
    match pac::find_proxy(&text, url, &host, &pac::System) {
        Ok(answer) => {
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[pac] FindProxyForURL({url}, {host}) = {answer}");
            }
            Ok(pac::proxy_list(&answer))
        }
        Err(error) => {
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[pac] {script_url}: {error}");
            }
            Err(ERROR_BAD_AUTO_PROXY_SCRIPT)
        }
    }
}

/// WPAD by DNS, with the machine's DNS suffix and OTW's resolver.
pub fn detect() -> Option<String> {
    pac::detect(&crate::win32::netcfg::dns_suffix(), &|name| crate::win32::netcfg::resolver::resolve(name))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A server that answers every request with `status` and `body`, and
    /// counts them.
    fn serve(status: &'static str, body: &'static str) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (port, count)
    }

    #[test]
    fn a_script_is_fetched_once_and_run_for_each_url() {
        let (port, count) = serve("200 OK", "function FindProxyForURL(url, host) { return host == 'via.example' ? 'PROXY p.example:3128; DIRECT' : 'DIRECT'; }");
        let url = format!("http://127.0.0.1:{port}/a.pac");
        let timeout = Duration::from_secs(5);
        assert_eq!(proxy_list_for(&url, "http://via.example/x", "", timeout), Ok(Some("p.example:3128".into())));
        assert_eq!(proxy_list_for(&url, "http://other.example/", "", timeout), Ok(None));
        assert_eq!(count.load(Ordering::SeqCst), 1, "kept, not fetched again");
        forget();
        assert_eq!(proxy_list_for(&url, "http://other.example/", "", timeout), Ok(None));
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_script_that_cannot_be_fetched_or_run_is_winhttps_error() {
        let (port, _) = serve("404 Not Found", "nothing here");
        let timeout = Duration::from_secs(5);
        assert_eq!(proxy_list_for(&format!("http://127.0.0.1:{port}/b.pac"), "http://a/", "", timeout), Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT));
        let (port, _) = serve("200 OK", "function FindProxyForURL(url, host) { return ");
        assert_eq!(proxy_list_for(&format!("http://127.0.0.1:{port}/c.pac"), "http://a/", "", timeout), Err(ERROR_BAD_AUTO_PROXY_SCRIPT));
        // Nobody listening.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(proxy_list_for(&format!("http://127.0.0.1:{closed}/d.pac"), "http://a/", "", timeout), Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT));
        assert_eq!(proxy_list_for("gopher://x/e.pac", "http://a/", "", timeout), Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT));
    }

    #[test]
    fn wininet_sessions_with_the_users_settings_follow_their_script() {
        use crate::win32::netcfg::proxy::ProxySettings;
        let _drive = crate::win32::netcfg::tests::Drive::new("pac-wininet");
        let (port, _) = serve("200 OK", "function FindProxyForURL(url, host) { if (dnsDomainIs(host, '.via.example')) return 'SOCKS s:1; PROXY p.example:3128'; return 'DIRECT'; }");
        let script = format!("http://127.0.0.1:{port}/w.pac");
        ProxySettings { enabled: true, server: Some("manual.example:8080".into()), bypass: None, autoconfig: Some(script.clone()) }.save_user("HKEY_CURRENT_USER");
        let proxy = Proxy::preconfigured(true);
        assert_eq!(proxy, Proxy::AutoConfig { script: script.clone(), fallback: Box::new(Proxy::Named { list: "manual.example:8080".into(), bypass: String::new() }) });
        let url = |text: &str| HttpUrl::parse(text).unwrap();
        assert_eq!(proxy.for_url(&url("http://www.via.example/")), Some(("p.example".into(), 3128)));
        assert_eq!(proxy.for_url(&url("https://www.via.example/")), Some(("p.example".into(), 3128)));
        assert_eq!(proxy.for_url(&url("http://elsewhere.example/")), None);
        // INTERNET_OPEN_TYPE_PRECONFIG_WITH_NO_AUTOPROXY: the proxy named.
        assert_eq!(Proxy::preconfigured(false), Proxy::Named { list: "manual.example:8080".into(), bypass: String::new() });
        // A script that cannot be had: the proxy named, as WinINet falls back.
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let broken = Proxy::AutoConfig { script: format!("http://127.0.0.1:{closed}/gone.pac"), fallback: Box::new(Proxy::Named { list: "manual.example:8080".into(), bypass: String::new() }) };
        assert_eq!(broken.for_url(&url("http://elsewhere.example/")), Some(("manual.example".into(), 8080)));
    }

    #[test]
    fn a_script_on_the_drive_is_read_from_it() {
        let drive = crate::win32::netcfg::tests::Drive::new("pac-file");
        std::fs::write(drive.0.join("proxy.pac"), "function FindProxyForURL(u, h) { return 'PROXY file.example:8080'; }").unwrap();
        let timeout = Duration::from_secs(5);
        assert_eq!(proxy_list_for("file:///C:/proxy.pac", "http://a/", "", timeout), Ok(Some("file.example:8080".into())));
        assert_eq!(proxy_list_for("file://C:/missing.pac", "http://a/", "", timeout), Err(ERROR_UNABLE_TO_DOWNLOAD_SCRIPT));
    }
}
